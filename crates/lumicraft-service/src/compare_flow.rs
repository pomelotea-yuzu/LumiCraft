//! C26 D5 · 同图方案并排的只读渲染会话。
//!
//! 两侧各自持有确认快照与侧别意图号；比较期间不改账本、历史或当前方案指针。
//! 帧、IPC 与临时额度都按侧别独立接纳，退出时由最后一个持有者归还。

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::too_many_lines
)]

use std::sync::Arc;
use std::time::Duration;

use super::{
    BudgetKind, EditorService, Lookup, RenderPlan, RenderTarget, ServiceError, Session, SourceKind,
    TaskClass, TaskPriority, VariantEntry, lock,
};
use crate::frame::{COMPARE_FRAME_VERSION, CompareFrameMeta, DisplayTarget, encode_compare};
use crate::{lens::LensTrace, trace::TraceContext};
use lumicraft_core::{ImagingSnapshot, PixelRegion, VerifiedLut};
use lumicraft_io::{AlphaHandling, thumbnail_png_from_verified, to_display_p3_8, to_srgb8};

type CompareTraceInput<'a> = (u64, serde_json::Value, Option<&'a dyn Fn() -> bool>);

/// 比较会话中的一侧：身份与不可变快照在开场时冻结。
#[derive(Debug, Clone)]
pub struct CompareView {
    pub info: VariantEntry,
    /// C22 D2：本侧独立源（同图方案两侧共享，双照片两侧各自准备）。
    pub session: Arc<Session>,
    /// C22 D2/R12：本侧照片 ID 与展示名；开场回执逐侧给出。
    pub photo_id: String,
    pub file_name: String,
    /// 本侧裁后 O 尺寸（100% 平移限位按本侧，不借当前画布）。
    pub o_size: (u32, u32),
    pub snapshot: ImagingSnapshot,
    pub inputs: Vec<Arc<lumicraft_core::BoundInput>>,
    /// 本侧确认快照冻结的 LUT 持有者；不读当前试用或对侧资源。
    pub local_lut: Vec<VerifiedLut>,
    /// 本侧确认快照冻结的人物覆盖；无人物侧恒为 `None`。
    pub person: Option<crate::person::PersonAttachment>,
    /// 本侧确认快照冻结的皮肤精修。
    pub skin: Option<crate::archive::SkinAttachment>,
    pub skin_slot: Option<lumicraft_core::SkinSlot>,
    /// 本侧确认快照冻结的形变与槽。
    pub warp: Option<crate::warp::WarpAttachment>,
    pub warp_slot: Option<lumicraft_core::WarpSlot>,
    /// 本侧确认快照冻结的美妆与轻量槽。
    pub makeup: Option<crate::archive::MakeupAttachment>,
    pub makeup_slot: Option<lumicraft_core::MakeupSlot>,
    /// 本侧确认快照冻结的主体／天空覆盖；两侧互不读取活态槽。
    pub auto: Option<crate::auto_mask::AutoAttachment>,
    /// C22 D2/R11：本侧确认快照冻结的合成附件；两侧互不读取活态栈。
    pub composition: Option<crate::compositing::CompositionAttachment>,
    /// C22 D2/R11：本侧确认快照冻结的景深附件；两侧互不读取活态深度。
    pub lens: Option<crate::lens::LensAttachment>,
    /// 本侧已接纳的最大意图；对侧推进不影响这里。
    pub intent_high: u64,
}

#[derive(Debug)]
pub struct CompareState {
    pub id: u64,
    /// 开场代次：全局单调，退出重进必不同，即使侧别意图值复用也不会让旧帧回盖。
    pub open_generation: u64,
    /// 开场时冻结的原激活；安装会话后原激活失效时旧开场的准备必须作废。
    pub activation_id: u64,
    pub views: [CompareView; 2],
}

/// 开场回执。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareOpen {
    pub session_id: u64,
    pub left: CompareViewInfo,
    pub right: CompareViewInfo,
    pub activation_id: u64,
}

/// C22 双照片比较开场回执：逐侧身份与可用性，任一侧坏不影响另一侧。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparePhotosOpen {
    pub session_id: u64,
    pub left: CompareViewInfo,
    pub right: CompareViewInfo,
    pub activation_id: u64,
    /// 至少一侧可用才安装会话；两侧都不可用为 false。
    pub installed: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareViewInfo {
    pub variant_id: String,
    pub name: String,
    pub revision: u64,
    /// C22 D2/R12：逐侧 photographic 身份与裁后尺寸；不可用侧 reason 有值。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photo_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub o_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub o_height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    /// C22 D2/R12：确认身份（方案 + 修订 token），供「续修」核确切目标。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision_token: Option<String>,
    /// V4-12：画面来源标记（`rawDevelop` 当前确认修订 / `cameraJpeg` 原片基线）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<&'static str>,
}

/// 双照片开场逐侧准备结果：Ok 为可用视图，Err 为（原因，不可用回执）。
type PreparedSide = Result<(CompareView, CompareViewInfo), (&'static str, CompareViewInfo)>;

/// V4-12：直出查看定位工作区条目。文件不可读（已被移走/删除）时仍按规范化父目录
/// 找回原条目，让失败归因落在该侧读取失败而不是「不在工作区」。
fn direct_resolved_path(path: &std::path::Path) -> Option<std::path::PathBuf> {
    path.canonicalize().ok().or_else(|| {
        let name = path.file_name()?;
        let parent = path.parent()?.canonicalize().ok()?;
        Some(parent.join(name))
    })
}

impl EditorService {
    /// 把一个已冻结的 `CompareView` 解析出全部附件（外部输入、LUT、人物、皮肤、
    /// 形变、美妆、主体/天空、合成、景深），并编成该侧完整绑定。C22 D2/R11：
    /// 比较与正式单栏必须用同一份完整绑定，不再漏掉合成与景深。
    fn prepare_view_attachments(&self, view: &mut CompareView) -> Result<(), ServiceError> {
        let inputs = self.prepare_external(&view.snapshot.external_refs)?;
        let local_lut = self.prepare_local_lut(&view.snapshot)?;
        let person = crate::person::resolve_person_attachment(self, &view.snapshot)?;
        let skin = crate::skin::resolve_skin_attachment(
            self,
            &view.snapshot,
            view.skin_slot.as_ref(),
            person.as_ref(),
        )?;
        let warp = crate::warp::resolve_warp_attachment(
            self,
            &view.snapshot,
            view.warp_slot.as_ref(),
            person.as_ref(),
        )?;
        let makeup = crate::makeup::resolve_makeup_attachment(
            self,
            &view.snapshot,
            view.makeup_slot.as_ref(),
            person.as_ref(),
        )?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &view.snapshot)?;
        // 合成绑定：主体消费者复用本侧已解析的自动区，素材按本侧快照绑定。
        let composition = self.resolve_composition_binding(
            &view.snapshot,
            auto.as_ref().map_or(&[][..], |a| a.bindings.as_slice()),
            view.session.source().effective_size,
        )?;
        // 深度绑定：按本侧快照的确认焦点/强度解析，坏档 fail closed。
        let lens = self.resolve_lens_attachment(&view.snapshot)?;
        view.inputs = inputs;
        view.local_lut = local_lut;
        view.person = person;
        view.skin = skin;
        view.warp = warp;
        view.makeup = makeup;
        view.auto = auto;
        view.composition = composition;
        view.lens = lens;
        Ok(())
    }

    /// 开场：两套已存方案必须属于当前同一原片；读档失败时旧会话不变。
    pub fn compare_open(&self, left_id: &str, right_id: &str) -> Result<CompareOpen, ServiceError> {
        if left_id == right_id {
            return Err(ServiceError::Fault("compare.same_variant"));
        }
        let (binding, session, archive, activation, photo_id, file_name) = {
            let state = lock(&self.state)?;
            let group = state.workspace.clone();
            let current = group
                .as_ref()
                .and_then(|g| g.current.clone())
                .unwrap_or_default();
            let name = group
                .as_ref()
                .and_then(|g| g.find(&current))
                .map_or_else(|| current.clone(), |e| e.name.clone());
            (
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?),
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state.activation_id,
                current,
                name,
            )
        };
        let kind: SourceKind = session.source.source_kind();
        let extent = session.source.effective_size;
        let mut views = Vec::with_capacity(2);
        for id in [left_id, right_id] {
            let Lookup::Matched(record) =
                archive.lookup_variant(&binding, Some(id), kind, extent, true)?
            else {
                return Err(ServiceError::Fault("compare.variant_missing"));
            };
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                &record.document,
                record.revision,
            );
            snapshot.validate_params()?;
            // V4-08/4.2：按冻结修订的实际构图求本侧成片边界，不用源尺寸代替。
            let o_size = Self::o_size_of_snapshot(&session.source, &snapshot);
            let info = VariantEntry {
                variant_id: record.variant_id,
                name: record.variant_name,
                revision: record.revision,
                revision_token: record.revision_token,
                current: false,
            };
            views.push(CompareView {
                info,
                session: Arc::clone(&session),
                photo_id: photo_id.clone(),
                file_name: file_name.clone(),
                o_size,
                snapshot: self.capture_external(&snapshot),
                inputs: Vec::new(),
                local_lut: Vec::new(),
                person: None,
                skin: None,
                skin_slot: record.document.skin.clone(),
                warp: None,
                warp_slot: record.document.warp.clone(),
                makeup: None,
                makeup_slot: record.document.makeup.clone(),
                auto: None,
                composition: None,
                lens: None,
                intent_high: 0,
            });
        }
        for view in &mut views {
            self.prepare_view_attachments(view)?;
        }
        let id = self
            .activation_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (left, right) = {
            let mut iter = views.into_iter();
            (iter.next().expect("两侧"), iter.next().expect("两侧"))
        };
        let open = CompareOpen {
            session_id: id,
            left: Self::view_info(&left),
            right: Self::view_info(&right),
            activation_id: activation,
        };
        // 慢准备（读档／解码）期间原激活可能已变；安装前复核开场仍有效。
        let now_activation = {
            let state = lock(&self.state)?;
            state.activation_id
        };
        if now_activation != activation {
            return Err(ServiceError::Stale("compare_activation"));
        }
        *lock(&self.compare)? = Some(CompareState {
            id,
            open_generation: id,
            activation_id: activation,
            views: [left, right],
        });
        Ok(open)
    }

    /// V3-03/2.2：同图「当前 vs 基准」分割对照。
    ///
    /// base="original"：左侧为原图（全局调整清零，保留当前构图与输入解释）；
    /// base="before"：左侧为本次修改前（撤销栈顶文档）；右侧恒为当前确认文档。
    /// 两侧共享同一原片与版本组，只换文档；比较期间不改账本/历史/当前方案指针。
    /// 没有上一步而选 before 时明确拒绝，不用原图冒充上一步。
    ///
    /// # Errors
    ///
    /// 无会话、无上一步、参数非法或附件准备失败。
    pub fn compare_open_self(&self, base: &str) -> Result<CompareOpen, ServiceError> {
        let (
            binding,
            session,
            archive,
            activation,
            photo_id,
            file_name,
            base_doc,
            current_doc,
            base_label,
        ) = {
            let state = lock(&self.state)?;
            let group = state.workspace.clone();
            let current = group
                .as_ref()
                .and_then(|g| g.current.clone())
                .unwrap_or_default();
            let name = group
                .as_ref()
                .and_then(|g| g.find(&current))
                .map_or_else(|| current.clone(), |e| e.name.clone());
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let confirmed = ledger.confirmed().clone();
            let export = ledger.history_export();
            // V4-08/4.1："step:<id>" 供历史步骤临时查看（只读；不改账本与取景）。
            let mut baseline_label = "原图";
            let baseline_doc = if let Some(step_id) = base.strip_prefix("step:") {
                baseline_label = "查看步骤";
                self.history_step_document(step_id)?
            } else {
                match base {
                    "original" => original_compare_document(&confirmed),
                    "before" => {
                        // 本次修改前：撤销栈顶（最近一步之前的确认文档）。
                        let prev = export
                            .undo
                            .last()
                            .ok_or(ServiceError::Fault("compare.no_before"))?;
                        baseline_label = "本次修改前";
                        prev.document.clone()
                    }
                    _ => return Err(ServiceError::Fault("compare.unknown_base")),
                }
            };
            (
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?),
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state.activation_id,
                current,
                name,
                baseline_doc,
                confirmed,
                baseline_label,
            )
        };
        let _ = (&binding, &archive); // 附件准备走 service 绑定，这里仅确保已挂载会话
        let mut views = Vec::with_capacity(2);
        for (doc, rev, name) in [(&base_doc, 0u64, base_label), (&current_doc, 1u64, "当前")] {
            let snapshot = lumicraft_io::snapshot_with_document(&session.source, doc, rev);
            snapshot.validate_params()?;
            // V4-08/4.2：基准与当前各自按冻结构图求成片边界（裁切不同也可区分）。
            let o_size = Self::o_size_of_snapshot(&session.source, &snapshot);
            let info = VariantEntry {
                variant_id: format!("self:{name}"),
                name: name.to_string(),
                revision: rev,
                revision_token: format!("self-{name}-{rev}"),
                current: name == "当前",
            };
            views.push(CompareView {
                info,
                session: Arc::clone(&session),
                photo_id: photo_id.clone(),
                file_name: file_name.clone(),
                o_size,
                snapshot: self.capture_external(&snapshot),
                inputs: Vec::new(),
                local_lut: Vec::new(),
                person: None,
                skin: None,
                skin_slot: doc.skin.clone(),
                warp: None,
                warp_slot: doc.warp.clone(),
                makeup: None,
                makeup_slot: doc.makeup.clone(),
                auto: None,
                composition: None,
                lens: None,
                intent_high: 0,
            });
        }
        for view in &mut views {
            self.prepare_view_attachments(view)?;
        }
        let id = self
            .activation_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (left, right) = {
            let mut iter = views.into_iter();
            (iter.next().expect("两侧"), iter.next().expect("两侧"))
        };
        let now_activation = { lock(&self.state)?.activation_id };
        if now_activation != activation {
            return Err(ServiceError::Stale("compare_activation"));
        }
        let open = CompareOpen {
            session_id: id,
            left: Self::view_info(&left),
            right: Self::view_info(&right),
            activation_id: activation,
        };
        *lock(&self.compare)? = Some(CompareState {
            id,
            open_generation: id,
            activation_id: activation,
            views: [left, right],
        });
        Ok(open)
    }

    /// 本侧裁后 O 尺寸：构图网格 + 裁框算出输出尺寸；非法维度回退到源尺寸。
    pub(crate) fn o_size_of_snapshot(
        source: &lumicraft_io::SourceRef,
        snapshot: &ImagingSnapshot,
    ) -> (u32, u32) {
        let extent = source.effective_size;
        let geometry = lumicraft_core::FrameGeometry::new(
            lumicraft_core::Extent::new(extent.0, extent.1),
            snapshot.framing,
            snapshot.crop,
        );
        geometry.map_or(extent, |g| {
            let output = g.output();
            (output.width, output.height)
        })
    }

    /// 由视图构造逐侧开场信息。
    fn view_info(view: &CompareView) -> CompareViewInfo {
        Self::view_info_origin(view, None)
    }

    fn view_info_origin(view: &CompareView, origin: Option<&'static str>) -> CompareViewInfo {
        CompareViewInfo {
            variant_id: view.info.variant_id.clone(),
            name: view.info.name.clone(),
            revision: view.info.revision,
            photo_id: Some(view.photo_id.clone()),
            file_name: Some(view.file_name.clone()),
            o_width: Some(view.o_size.0),
            o_height: Some(view.o_size.1),
            reason: None,
            revision_token: Some(view.info.revision_token.clone()),
            origin,
        }
    }

    /// 构造一个「不可用侧」的开场信息（R12：一侧坏档不影响另一侧）。
    fn unavailable_view_info(photo_id: &str, name: &str, reason: &'static str) -> CompareViewInfo {
        Self::unavailable_view_info_origin(photo_id, name, reason, None)
    }

    fn unavailable_view_info_origin(
        photo_id: &str,
        name: &str,
        reason: &'static str,
        origin: Option<&'static str>,
    ) -> CompareViewInfo {
        CompareViewInfo {
            variant_id: String::new(),
            name: name.to_string(),
            revision: 0,
            photo_id: Some(photo_id.to_string()),
            file_name: Some(name.to_string()),
            o_width: None,
            o_height: None,
            reason: Some(reason),
            revision_token: None,
            origin,
        }
    }

    /// C22 D2 双照片比较开场：按组内 `photo_id` 定位两张**不同**照片，各自以确认方案
    /// 与资源只读渲染。当前侧从一致的会话快照取真实源与账本；非当前侧走限额验源与
    /// 严格当前指针／修订判定，只有明确正常无档才取基线。任一侧失败不影响另一侧。
    ///
    /// # Errors
    ///
    /// 组不符、两张同 ID、激活事务忙或会话约束不满足时返回稳定错误码。
    pub fn compare_open_photos(
        &self,
        workspace_id: &str,
        left_photo_id: &str,
        right_photo_id: &str,
    ) -> Result<ComparePhotosOpen, ServiceError> {
        if left_photo_id == right_photo_id {
            return Err(ServiceError::Fault("compare.same_photo"));
        }
        // 开场代次在慢准备前登记：关闭／激活／换组使旧准备作废（D2/R13）。
        let open_generation = self
            .activation_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (activation, group, current_session, current_binding, current_variant) = {
            let state = lock(&self.state)?;
            if state
                .workspace
                .as_ref()
                .is_none_or(|g| g.id != workspace_id)
            {
                return Err(ServiceError::Stale("compare.workspace"));
            }
            let can_open = state.session.is_some()
                && !self.sync_occupies(left_photo_id)
                && !self.sync_occupies(right_photo_id);
            if !can_open {
                return Err(ServiceError::Busy("compare.photo"));
            }
            // 当前侧权威来源：会话、绑定、方案身份；账本需在快照里核对。
            state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let variant = state.variant.clone();
            (
                state.activation_id,
                state
                    .workspace
                    .clone()
                    .ok_or(ServiceError::Fault("workspace.none"))?,
                session,
                binding,
                variant,
            )
        };

        let mut prepared: Vec<PreparedSide> = Vec::with_capacity(2);
        for photo_id in [left_photo_id, right_photo_id] {
            let Some(entry) = group.find(photo_id).cloned() else {
                prepared.push(Err((
                    "compare.photo_missing",
                    Self::unavailable_view_info(photo_id, photo_id, "compare.photo_missing"),
                )));
                continue;
            };
            match self.prepare_compare_side(
                &entry,
                photo_id == group.current.as_deref().unwrap_or_default(),
                &current_session,
                &current_binding,
                current_variant.as_ref(),
                open_generation,
            ) {
                Ok(view) => {
                    let info = Self::view_info(&view);
                    prepared.push(Ok((view, info)));
                }
                Err(reason) => {
                    prepared.push(Err((
                        reason,
                        Self::unavailable_view_info(photo_id, &entry.name, reason),
                    )));
                }
            }
        }
        // 慢准备结束后复核：激活／组变化则整次作废，不安装半份会话。
        {
            let state = lock(&self.state)?;
            if state.activation_id != activation
                || state
                    .workspace
                    .as_ref()
                    .is_none_or(|g| g.id != workspace_id)
            {
                return Err(ServiceError::Stale("compare_activation"));
            }
        }
        let left = prepared.remove(0);
        let right = prepared.remove(0);
        // 两侧都不可用不安装会话，直接回执原因。
        let both_unavailable = left.is_err() && right.is_err();
        let session_id = open_generation;
        let info_of = |result: &PreparedSide| match result {
            Ok((_, info)) | Err((_, info)) => info.clone(),
        };
        let left_info = info_of(&left);
        let right_info = info_of(&right);
        if !both_unavailable {
            let mk_view = |result: Result<(CompareView, CompareViewInfo), _>| match result {
                Ok((view, _)) => view,
                Err(_) => Self::placeholder_view(&current_session),
            };
            *lock(&self.compare)? = Some(CompareState {
                id: session_id,
                open_generation,
                activation_id: activation,
                views: [mk_view(left), mk_view(right)],
            });
        }
        Ok(ComparePhotosOpen {
            session_id,
            left: left_info,
            right: right_info,
            activation_id: activation,
            installed: !both_unavailable,
        })
    }

    /// V4-12：临时「看直出」只读比较会话。服务按当前工作区、已确认配对与两侧文件绑定
    /// 解析输入：RAW 侧取当前确认修订，JPEG 侧固定以原文件基线打开（忽略已保存的 JPEG
    /// 编辑）。配对未确认、已解除、成员不在当前工作区或某侧读取失败时，逐侧给出原因；
    /// 不改当前编辑文件、不写历史，退出后仍可继续编辑和按 RAW 修订出片。
    ///
    /// # Errors
    ///
    /// 工作区/当前照片不符、当前源不是 RAW、档库未连接或配对未确认/已解除时返回稳定码。
    pub fn compare_open_direct(
        &self,
        workspace_id: &str,
        raw_photo_id: &str,
    ) -> Result<ComparePhotosOpen, ServiceError> {
        let open_generation = self
            .activation_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (activation, group, current_session, current_binding, current_variant) = {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .as_ref()
                .filter(|group| group.id == workspace_id)
                .cloned()
                .ok_or(ServiceError::Stale("compare.workspace"))?;
            if group.current.as_deref() != Some(raw_photo_id) {
                return Err(ServiceError::Stale("compare.photo"));
            }
            if state.session.is_none() || self.sync_occupies(raw_photo_id) {
                return Err(ServiceError::Busy("compare.photo"));
            }
            state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            if session.source.source_kind() != SourceKind::Raw {
                return Err(ServiceError::Fault("compare.not_raw"));
            }
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            (
                state.activation_id,
                group,
                session,
                binding,
                state.variant.clone(),
            )
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let pair = archive
            .load_pair_by_sha(&current_binding.sha256)
            .map_err(|_| ServiceError::Fault("pair.unreadable"))?
            .filter(|pair| pair.raw == current_binding)
            .ok_or(ServiceError::Fault("compare.pair_missing"))?;
        if archive
            .is_pair_excluded(&pair.raw.sha256, &pair.jpeg.sha256)
            .map_err(|_| ServiceError::Fault("pair.unreadable"))?
        {
            return Err(ServiceError::Fault("compare.pair_missing"));
        }
        let raw_entry = group
            .find(raw_photo_id)
            .cloned()
            .ok_or(ServiceError::Fault("compare.photo_missing"))?;
        let left: PreparedSide = match self.prepare_compare_side(
            &raw_entry,
            true,
            &current_session,
            &current_binding,
            current_variant.as_ref(),
            open_generation,
        ) {
            Ok(view) => {
                let info = Self::view_info_origin(&view, Some("rawDevelop"));
                Ok((view, info))
            }
            Err(reason) => Err((
                reason,
                Self::unavailable_view_info_origin(
                    raw_photo_id,
                    &raw_entry.name,
                    reason,
                    Some("rawDevelop"),
                ),
            )),
        };
        let jpeg_name = pair
            .jpeg
            .canonical_path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().to_string());
        let jpeg_entry = group.entries.iter().find(|entry| {
            direct_resolved_path(&entry.path).is_some_and(|path| path == pair.jpeg.canonical_path)
        });
        let right: PreparedSide = match jpeg_entry {
            None => Err((
                "pair.member_missing",
                Self::unavailable_view_info_origin(
                    "",
                    &jpeg_name,
                    "pair.member_missing",
                    Some("cameraJpeg"),
                ),
            )),
            Some(entry) => match self.prepare_direct_jpeg_side(entry, &pair.jpeg) {
                Ok(view) => {
                    let info = Self::view_info_origin(&view, Some("cameraJpeg"));
                    Ok((view, info))
                }
                Err(reason) => Err((
                    reason,
                    Self::unavailable_view_info_origin(
                        &entry.photo_id,
                        &entry.name,
                        reason,
                        Some("cameraJpeg"),
                    ),
                )),
            },
        };
        {
            let state = lock(&self.state)?;
            if state.activation_id != activation
                || state
                    .workspace
                    .as_ref()
                    .is_none_or(|group| group.id != workspace_id)
            {
                return Err(ServiceError::Stale("compare_activation"));
            }
        }
        let both_unavailable = left.is_err() && right.is_err();
        let session_id = open_generation;
        let info_of = |result: &PreparedSide| match result {
            Ok((_, info)) | Err((_, info)) => info.clone(),
        };
        let left_info = info_of(&left);
        let right_info = info_of(&right);
        if !both_unavailable {
            let mk_view = |result: Result<(CompareView, CompareViewInfo), _>| match result {
                Ok((view, _)) => view,
                Err(_) => Self::placeholder_view(&current_session),
            };
            *lock(&self.compare)? = Some(CompareState {
                id: session_id,
                open_generation,
                activation_id: activation,
                views: [mk_view(left), mk_view(right)],
            });
        }
        Ok(ComparePhotosOpen {
            session_id,
            left: left_info,
            right: right_info,
            activation_id: activation,
            installed: !both_unavailable,
        })
    }

    /// V4-12：直出查看的 JPEG 侧——校验绑定后以**原文件基线**打开，不读取已保存编辑。
    fn prepare_direct_jpeg_side(
        &self,
        entry: &crate::WorkspaceEntry,
        expected: &crate::archive::SourceBinding,
    ) -> Result<CompareView, &'static str> {
        let prepared = match self.prepare_source_expected(&entry.path, Some(expected)) {
            Ok(prepared) => prepared,
            Err(ServiceError::Fault("source.identity_mismatch")) => return Err("pair.stale"),
            Err(_) => return Err("source.unavailable"),
        };
        if prepared.session.source.container != lumicraft_io::Container::Jpeg {
            return Err("pair.invalid");
        }
        let document = lumicraft_core::EditDocument::baseline();
        let snapshot = lumicraft_io::snapshot_with_document(&prepared.session.source, &document, 0);
        snapshot.validate_params().map_err(|_| "compare.invalid")?;
        let o_size = Self::o_size_of_snapshot(prepared.session.source(), &snapshot);
        let mut view = CompareView {
            info: VariantEntry {
                variant_id: String::new(),
                name: String::new(),
                revision: 0,
                revision_token: String::new(),
                current: false,
            },
            session: Arc::clone(&prepared.session),
            photo_id: entry.photo_id.clone(),
            file_name: entry.name.clone(),
            o_size,
            snapshot: self.capture_external(&snapshot),
            inputs: Vec::new(),
            local_lut: Vec::new(),
            person: None,
            skin: None,
            skin_slot: None,
            warp: None,
            warp_slot: None,
            makeup: None,
            makeup_slot: None,
            auto: None,
            composition: None,
            lens: None,
            intent_high: 0,
        };
        self.prepare_view_attachments(&mut view)
            .map_err(|_| "compare.attach")?;
        Ok(view)
    }

    /// 准备一侧：当前侧用会话内真实账本；非当前侧限额验源 + 严格当前指针读档。
    #[allow(clippy::too_many_arguments, reason = "逐侧上下文字段均为只读冻结输入")]
    fn prepare_compare_side(
        &self,
        entry: &crate::WorkspaceEntry,
        is_current: bool,
        current_session: &Arc<Session>,
        current_binding: &crate::archive::SourceBinding,
        current_variant: Option<&crate::VariantIdentity>,
        open_generation: u64,
    ) -> Result<CompareView, &'static str> {
        if is_current {
            let state = lock(&self.state).map_err(|_| "compare.state")?;
            let snapshot = state.committed.clone().ok_or("compare.no_snapshot")?;
            let info = VariantEntry {
                variant_id: current_variant.map_or_else(String::new, |v| v.variant_id.clone()),
                name: current_variant.map_or_else(String::new, |v| v.name.clone()),
                revision: snapshot.revision,
                revision_token: current_variant
                    .map_or_else(String::new, |v| v.revision_token.clone()),
                current: true,
            };
            let o_size = Self::o_size_of_snapshot(current_session.source(), &snapshot);
            drop(state);
            let mut view = CompareView {
                info,
                session: Arc::clone(current_session),
                photo_id: entry.photo_id.clone(),
                file_name: entry.name.clone(),
                o_size,
                snapshot: self.capture_external(&snapshot),
                inputs: Vec::new(),
                local_lut: Vec::new(),
                person: None,
                skin: None,
                skin_slot: None,
                warp: None,
                warp_slot: None,
                makeup: None,
                makeup_slot: None,
                auto: None,
                composition: None,
                lens: None,
                intent_high: 0,
            };
            let _ = (current_binding, open_generation);
            self.prepare_view_attachments(&mut view)
                .map_err(|_| "compare.attach")?;
            return Ok(view);
        }
        // 非当前侧：限额验源 → 严格当前指针 → 严格行读取，只有明确 NoRecord 取基线。
        // C27 D2/R13：项目成员的非当前侧也按预期身份核对实际读取字节。
        let expected = entry.expected_binding.clone();
        let prepared = self
            .prepare_source_expected(&entry.path, expected.as_ref())
            .map_err(|_| "source.unavailable")?;
        let binding = prepared.binding;
        let archive = self.archive_handle().ok_or("archive.detached")?;
        let headers = archive
            .strict_headers(std::slice::from_ref(&binding))
            .map_err(|_| "archive.unreadable")?;
        let header = headers.into_iter().next().ok_or("archive.unreadable")?;
        let (document, revision, info) = match header {
            crate::archive::StrictHeader::NoRecord => (
                lumicraft_core::EditDocument::baseline(),
                0,
                VariantEntry {
                    variant_id: String::new(),
                    name: String::new(),
                    revision: 0,
                    revision_token: String::new(),
                    current: false,
                },
            ),
            crate::archive::StrictHeader::Confirmed {
                variant_id: id,
                variant_name,
                revision: rev,
                revision_token: token,
            } => {
                let kind = prepared.session.source.source_kind();
                let extent = prepared.session.source.effective_size;
                let Lookup::Matched(record) = archive
                    .lookup_variant(&binding, Some(&id), kind, extent, true)
                    .map_err(|_| "archive.unreadable")?
                else {
                    return Err("variant.stale");
                };
                if record.revision_token != token {
                    return Err("variant.stale");
                }
                (
                    record.document,
                    record.revision,
                    VariantEntry {
                        variant_id: id,
                        name: variant_name,
                        revision: rev,
                        revision_token: token,
                        current: false,
                    },
                )
            }
            crate::archive::StrictHeader::Unavailable(code) => return Err(code),
        };
        let snapshot =
            lumicraft_io::snapshot_with_document(&prepared.session.source, &document, revision);
        snapshot.validate_params().map_err(|_| "compare.invalid")?;
        let o_size = Self::o_size_of_snapshot(prepared.session.source(), &snapshot);
        let mut view = CompareView {
            info,
            session: Arc::clone(&prepared.session),
            photo_id: entry.photo_id.clone(),
            file_name: entry.name.clone(),
            o_size,
            snapshot: self.capture_external(&snapshot),
            inputs: Vec::new(),
            local_lut: Vec::new(),
            person: None,
            skin: None,
            skin_slot: document.skin.clone(),
            warp: None,
            warp_slot: document.warp.clone(),
            makeup: None,
            makeup_slot: document.makeup.clone(),
            auto: None,
            composition: None,
            lens: None,
            intent_high: 0,
        };
        let _ = open_generation;
        self.prepare_view_attachments(&mut view)
            .map_err(|_| "compare.attach")?;
        Ok(view)
    }

    /// 不可用侧占位视图：source 复用当前会话，但 `compare_frame` 按无确认身份拒绝取帧。
    fn placeholder_view(session: &Arc<Session>) -> CompareView {
        CompareView {
            info: VariantEntry {
                variant_id: String::new(),
                name: String::new(),
                revision: 0,
                revision_token: String::new(),
                current: false,
            },
            session: Arc::clone(session),
            photo_id: String::new(),
            file_name: String::new(),
            o_size: (0, 0),
            snapshot: lumicraft_io::snapshot_with_document(
                session.source(),
                &lumicraft_core::EditDocument::baseline(),
                0,
            ),
            inputs: Vec::new(),
            local_lut: Vec::new(),
            person: None,
            skin: None,
            skin_slot: None,
            warp: None,
            warp_slot: None,
            makeup: None,
            makeup_slot: None,
            auto: None,
            composition: None,
            lens: None,
            intent_high: 0,
        }
    }

    /// 单侧取片：只有本侧更新的意图能替换本侧上一帧；另一侧不受影响。
    ///
    /// 入场／交付都按「当前会话 + 侧别 + 该侧已接纳意图」判定，完成不回写水位：
    /// 旧意图的迟到帧、作废开场与侧别串位一律拒绝。交付紧凑二进制 RGBA8 帧，
    /// 元数据自带会话／侧别／意图与有效输出区域，逐帧不编码或解码 PNG。
    pub fn compare_frame(
        &self,
        session_id: u64,
        side: usize,
        intent: u64,
        target: RenderTarget,
    ) -> Result<Vec<u8>, ServiceError> {
        self.compare_frame_with_display(session_id, side, intent, target, DisplayTarget::Srgb, 0)
    }

    /// V3-03/3.4：带送显目标与显示代次的比较帧。与 [`Self::compare_frame`] 共用同一
    /// 成像与封包路径，只把末端变换与元数据里的色域/代次换成发起时固定的目标。
    ///
    /// # Errors
    ///
    /// 会话/侧别/意图不合法、计划/预算/解码失败，或帧尺寸与长度不符。
    pub fn compare_frame_with_display(
        &self,
        session_id: u64,
        side: usize,
        intent: u64,
        target: RenderTarget,
        display_target: DisplayTarget,
        display_generation: u64,
    ) -> Result<Vec<u8>, ServiceError> {
        if side > 1 {
            return Err(ServiceError::Fault("compare.side"));
        }
        let (session, view, open_generation) = {
            let slot = lock(&self.compare)?;
            let state = slot
                .as_ref()
                .filter(|state| state.id == session_id)
                .ok_or(ServiceError::Stale("compare_session"))?;
            // 开场冻结的原激活必须仍有效；切图／换方案后旧会话的准备一律作废。
            {
                let service_state = lock(&self.state)?;
                if service_state.activation_id != state.activation_id {
                    return Err(ServiceError::Stale("compare_activation"));
                }
            }
            if intent <= state.views[side].intent_high {
                return Err(ServiceError::Stale("compare_intent"));
            }
            // C22 D2：不可用侧占位视图不得取帧，也不得用对侧/旧帧替代。
            if state.views[side].photo_id.is_empty() {
                return Err(ServiceError::Fault("compare.side_unavailable"));
            }
            // C22 D2：取本侧独立源，不再固定用会话共享 session。
            (
                Arc::clone(&state.views[side].session),
                state.views[side].clone(),
                state.open_generation,
            )
        };
        // C32：并排帧与主画布共用交互工作位（不另配账本）。每侧最新意图作 key，
        // 同侧新意图 Latest 覆盖旧待取；准确帧优先，并排用 Normal 不与主画布冲突。
        let permit = self.admit_task(
            TaskClass::Interactive,
            format!("compare:{session_id}:{side}"),
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        )?;
        let trace_meta = serde_json::json!({"sessionId": session_id, "side": side, "intent": intent,
            "variantId": view.info.variant_id, "revisionToken": view.info.revision_token});
        let obsolete = || {
            !lock(&self.compare).is_ok_and(|slot| {
                slot.as_ref().is_some_and(|s| {
                    s.id == session_id
                        && s.open_generation == open_generation
                        && s.views[side].intent_high < intent
                })
            })
        };
        let rendered = self
            .render_prepared_view(
                &session,
                &view,
                target,
                display_target,
                Some((permit.id().get(), trace_meta, Some(&obsolete))),
            )
            .map_err(|error| match error {
                ServiceError::Cancelled(_) if !self.compare_active(session_id) => {
                    ServiceError::Stale("compare_session")
                }
                ServiceError::Cancelled(_) => ServiceError::Stale("compare_intent"),
                other => other,
            })?;
        // C31/T08：封包在 RGBA 之外还有 4B 头与 JSON 元数据。按可核对上界
        // 先租完整封包（而不是只租像素），分配前覆盖头+元数据+像素的实际长度。
        let expected = u64::from(rendered.width)
            .checked_mul(u64::from(rendered.height))
            .and_then(|value| value.checked_mul(4))
            .ok_or(ServiceError::Fault("frame_size_overflow"))?;
        let packet_bound = expected
            .checked_add(u64::try_from(crate::frame::MAX_META_BYTES).unwrap_or(u64::MAX))
            .and_then(|v| v.checked_add(4))
            .ok_or(ServiceError::Fault("frame_size_overflow"))?;
        // C31/T08：租约不再随函数返回而释放，而是按请求身份登记到待确认表，
        // 前端原始 invoke Promise 收全包后 ack 才归还（D3/R02）。帧格式不变。
        let lease = self.budget.try_acquire(BudgetKind::IpcCopy, packet_bound)?;
        let ack_key = format!("compare:{session_id}:{side}:{intent}");
        let meta = CompareFrameMeta {
            version: COMPARE_FRAME_VERSION,
            session_id,
            side,
            intent,
            plan_id: rendered.plan_id,
            width: rendered.width,
            height: rendered.height,
            color_space: display_target.as_wire().to_string(),
            display_generation,
        };
        let encoded = encode_compare(&meta, &rendered.pixels.rgba)?;
        // 交付前再核一次：仍是同一开场、同一侧、且该侧意图未被更新的接纳覆盖。
        {
            let mut slot = lock(&self.compare)?;
            let state = slot
                .as_mut()
                .filter(|state| state.id == session_id && state.open_generation == open_generation)
                .ok_or(ServiceError::Stale("compare_session"))?;
            if state.views[side].intent_high >= intent {
                return Err(ServiceError::Stale("compare_intent"));
            }
            state.views[side].intent_high = intent;
        }
        // C33 T11（D3）：交付前拒交（会话作废／意图被覆盖）不得遗留待 ACK 租约，
        // 因此登记推迟到全部再核通过之后；拒交路径的租约随作用域归还。
        self.hold_lease(ack_key, lease);
        Ok(encoded)
    }

    /// 共用成像求值：比较会话与无会话浏览比较都走同一份计划编译与 `self.render`，
    /// 只把送显目标、预算租约与过期判据做成参数，不允许两套成像算法。
    fn render_prepared_view(
        &self,
        session: &Arc<Session>,
        view: &CompareView,
        target: RenderTarget,
        display_target: DisplayTarget,
        trace_input: Option<CompareTraceInput<'_>>,
    ) -> Result<RenderedPreview, ServiceError> {
        let bytes = session.verified()?;
        let auto_bindings = view
            .auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        // C22 D2/R11：完整绑定编计划，合成/景深都在内；与 render 内部按同一快照
        // 解析出的绑定一致，避免有效合成时 plan_id 失配或漏掉确认的虚化。
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &view.snapshot,
            session.source.effective_size,
        )?;
        let portrait = self.resolve_portrait_binding(
            view.snapshot.portrait.as_ref(),
            &session.source.identity.as_hex(),
            session.source.effective_size,
        )?;
        let plan = if portrait.is_some() {
            RenderPlan::compile_with_portrait(
                &view.snapshot,
                target,
                &view.inputs,
                view.person.as_ref().map(|attachment| &attachment.binding),
                Some(view.local_lut.as_slice()),
                view.skin.as_ref().map(|attachment| &attachment.binding),
                view.warp.as_ref().map(|attachment| &attachment.binding),
                view.makeup.as_ref().map(|attachment| &attachment.binding),
                portrait.as_ref(),
                auto_bindings,
                view.composition
                    .as_ref()
                    .map(|attachment| &attachment.binding),
                view.lens.as_ref().map(|attachment| &attachment.ops),
                &ranges,
            )?
        } else {
            RenderPlan::compile_with_ranges(
                &view.snapshot,
                target,
                &view.inputs,
                view.person.as_ref().map(|attachment| &attachment.binding),
                Some(view.local_lut.as_slice()),
                view.skin.as_ref().map(|attachment| &attachment.binding),
                view.warp.as_ref().map(|attachment| &attachment.binding),
                view.makeup.as_ref().map(|attachment| &attachment.binding),
                auto_bindings,
                view.composition
                    .as_ref()
                    .map(|attachment| &attachment.binding),
                view.lens.as_ref().map(|attachment| &attachment.ops),
                &ranges,
            )?
        };
        let plan = self.with_generative_binding(plan, &view.snapshot)?;
        let obsolete = trace_input.as_ref().and_then(|(_, _, obsolete)| *obsolete);
        let trace = trace_input.and_then(|(task_id, meta, _)| {
            self.lens_trace(
                TraceContext::source(session.source.log_label()).with_task(task_id),
                "compare",
                &plan.plan_id,
                view.snapshot.revision,
                target,
                || meta,
            )
        });
        let (delivered, core) = LensTrace::capture(trace.as_ref(), || {
            self.render(
                &session.source,
                &bytes,
                &view.snapshot,
                target,
                &plan.plan_id,
                &view.inputs,
                obsolete,
                None,
                Some(view.local_lut.as_slice()),
                view.person.as_ref().map(|attachment| &attachment.binding),
                view.skin.as_ref().map(|attachment| &attachment.binding),
                view.warp.as_ref().map(|attachment| &attachment.binding),
                view.makeup.as_ref().map(|attachment| &attachment.binding),
                portrait.as_ref(),
                view.auto.as_ref(),
                view.lens.as_ref(),
                None,
                &ranges,
                false,
                false,
                None,
                None,
            )
        });
        let mut delivered = delivered?;
        if let Some(trace) = trace {
            let receipt = trace.finish(
                self.trace(),
                view.lens
                    .as_ref()
                    .is_some_and(|lens| lens.ops.is_effective()),
                (delivered.image.width(), delivered.image.height()),
                core,
            );
            receipt.delivered(self.trace(), "lens-accepted");
        }
        let expected = u64::from(delivered.image.width())
            .checked_mul(u64::from(delivered.image.height()))
            .and_then(|value| value.checked_mul(4))
            .ok_or(ServiceError::Fault("frame_size_overflow"))?;
        let _work_rgba = if plan.recipe().has_effective_warp() {
            Some(
                self.budget
                    .try_acquire(BudgetKind::PreviewFrame, expected)?,
            )
        } else {
            None
        };
        if plan.snapshot.hdr.is_some() {
            let color = match display_target {
                DisplayTarget::DisplayP3 => lumicraft_io::OutputColor::DisplayP3,
                DisplayTarget::Srgb => lumicraft_io::OutputColor::Srgb,
            };
            lumicraft_io::map_hdr_output(&mut delivered.image, lumicraft_io::HdrOutput::Sdr(color));
        }
        let pixels = match display_target {
            DisplayTarget::DisplayP3 => to_display_p3_8(&delivered.image, AlphaHandling::Keep),
            DisplayTarget::Srgb => to_srgb8(&delivered.image, AlphaHandling::Keep),
        };
        Ok(RenderedPreview {
            width: pixels.width,
            height: pixels.height,
            plan_id: plan.plan_id,
            pixels,
        })
    }

    /// 退出：丢弃临时快照与输入租约；暖缓存不动。
    pub fn compare_close(&self, session_id: u64) {
        if let Ok(mut slot) = lock(&self.compare)
            && slot.as_ref().is_some_and(|state| state.id == session_id)
        {
            *slot = None;
        }
        if let Some(library) = self.lut_library() {
            library.release_prepared();
        }
    }

    /// 会话是否仍在；切图、换方案或退出后旧请求一律拒绝。
    pub fn compare_active(&self, session_id: u64) -> bool {
        lock(&self.compare).is_ok_and(|slot| slot.as_ref().is_some_and(|s| s.id == session_id))
    }

    /// 比较会话里某一侧的方案身份，供「续修」决定切换目标。
    pub fn compare_variant_id(&self, session_id: u64, side: usize) -> Option<String> {
        lock(&self.compare)
            .ok()?
            .as_ref()
            .filter(|state| state.id == session_id)?
            .views
            .get(side)
            .map(|view| view.info.variant_id.clone())
    }

    /// V4-08/4.4：续修核对——会话仍有效、原激活未变时返回（目标版 ID、实际所见修订 token）。
    pub fn compare_continue_target(
        &self,
        session_id: u64,
        side: usize,
    ) -> Option<(String, String)> {
        if side > 1 {
            return None;
        }
        let slot = lock(&self.compare).ok()?;
        let state = slot.as_ref().filter(|state| state.id == session_id)?;
        let service_state = lock(&self.state).ok()?;
        if service_state.activation_id != state.activation_id {
            return None;
        }
        let view = state.views.get(side)?;
        Some((
            view.info.variant_id.clone(),
            view.info.revision_token.clone(),
        ))
    }
}

impl EditorService {
    /// 仅测试取证：读回两侧已冻结的快照与 LUT 绑定，确认开场后不被当前试用改写。
    #[doc(hidden)]
    pub fn compare_bindings_for_test(
        &self,
        session_id: u64,
    ) -> Option<[Vec<lumicraft_core::VerifiedLut>; 2]> {
        lock(&self.compare)
            .ok()?
            .as_ref()
            .filter(|state| state.id == session_id)
            .map(|state| {
                [
                    state.views[0].local_lut.clone(),
                    state.views[1].local_lut.clone(),
                ]
            })
    }

    /// 仅测试取证：两侧快照的 LUT 引用。
    #[doc(hidden)]
    pub fn compare_slots_for_test(
        &self,
        session_id: u64,
    ) -> Option<[Option<lumicraft_core::LocalLutRef>; 2]> {
        lock(&self.compare)
            .ok()?
            .as_ref()
            .filter(|state| state.id == session_id)
            .map(|state| {
                [
                    state.views[0].snapshot.local_lut.clone(),
                    state.views[1].snapshot.local_lut.clone(),
                ]
            })
    }
}

/// V3-04/3.3：构造「原图」对照基准文档。
///
/// 清空全局调整与显影手调，保留当前构图（crop/framing）、输入解释，以及本版显影**起点**
/// （baseline）。RAW 的逐片初值是打开时锁定的；若退回空段（用系统当前默认值重新显影），
/// 两栏差异会混入起点漂移而非手调本身。这里保留 baseline，只清 overrides/lens。
#[must_use]
fn original_compare_document(
    confirmed: &lumicraft_core::EditDocument,
) -> lumicraft_core::EditDocument {
    let mut d = lumicraft_core::EditDocument::baseline();
    d.crop = confirmed.crop;
    d.framing = confirmed.framing;
    // V3-07：同构图原图对照保留构图扩展段，左右按同一取景对齐。
    d.frame_extras.clone_from(&confirmed.frame_extras);
    d.input_profile = confirmed.input_profile;
    d.hdr = confirmed.hdr.as_ref().map(|hdr| {
        let mut input = hdr.clone();
        input.highlight_ev = 0.0;
        input
    });
    d.raw_develop =
        confirmed
            .raw_develop
            .as_ref()
            .map(|seg| lumicraft_core::raw_develop::RawDevelopSegment {
                version: seg.version,
                baseline: seg.baseline.clone(),
                overrides: lumicraft_core::raw_develop::RawOverrides::default(),
                lens: lumicraft_core::raw_develop::LensManuals::default(),
            });
    d
}

/// V4-07/2.2：共用成像求值的输出（送显像素与计划身份）。
struct RenderedPreview {
    pixels: lumicraft_io::Srgb8,
    plan_id: String,
    width: u32,
    height: u32,
}

/// V4-07/2.2：无活动修图会话的浏览比较帧请求。
/// 绑定实际工作区、绑定代次、实际文件与预期内容身份；版本修订仅作核对，不激活会话。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseCompareFrameReq {
    pub workspace_id: String,
    pub binding_generation: u64,
    pub photo_id: String,
    #[serde(default)]
    pub expected_sha256: Option<String>,
    #[serde(default)]
    pub expected_run_id: Option<u64>,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub revision_token: Option<String>,
    /// "fit" | "full100"；full100 表示一物理像素对一有效画面像素。
    #[serde(default = "default_browse_mode")]
    pub mode: String,
    #[serde(default = "default_center")]
    pub cx: f64,
    #[serde(default = "default_center")]
    pub cy: f64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// 档库受阻时由用户明确临时查看原片，不从档库补齐版本。
    #[serde(default)]
    pub force_original: bool,
}

fn default_browse_mode() -> String {
    "fit".to_string()
}

fn default_center() -> f64 {
    0.5
}

/// V4-07/2.2、2.4：逐格回执的真实画面来源、有效尺寸、取样区与受限原因。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseCompareFrame {
    pub photo_id: String,
    /// `saved_version` | `baseline` | `original_fallback` | `embedded_preview`
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision_token: Option<String>,
    pub effective_width: u32,
    pub effective_height: u32,
    /// 有效画面内的取样矩形 [x, y, w, h]。
    pub sample: [u32; 4],
    pub output_width: u32,
    pub output_height: u32,
    pub original_available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited_reason: Option<String>,
    pub sha256: String,
}

impl EditorService {
    /// V4-07/2.2：浏览上下文中为单个实际文件只读备图。
    /// 不接纳修图会话、不建版本、不改当前编辑指针或最近续修活动；
    /// 只有档库明确 `NoRecord` 时取原始画面/初始 RAW 显影，其余受阻按单格报错。
    ///
    /// # Errors
    ///
    /// 组/绑定代次不符、成员缺失、源字节身份不符、档库受阻、版本修订不符或预算不足。
    pub fn compare_browse_frame(
        &self,
        req: &BrowseCompareFrameReq,
    ) -> Result<(BrowseCompareFrame, Vec<u8>), ServiceError> {
        let group = {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .clone()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if group.id != req.workspace_id || group.binding_generation != req.binding_generation {
                return Err(ServiceError::Stale("compare.workspace"));
            }
            group
        };
        let entry = group
            .find(&req.photo_id)
            .cloned()
            .ok_or(ServiceError::Fault("compare.photo_missing"))?;
        let _permit = self.admit_task(
            TaskClass::Interactive,
            format!("browse-compare:{}", req.photo_id),
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(3),
        )?;
        if let Some(run_id) = req.expected_run_id {
            let runtime = lock(&self.culling)?;
            if runtime.status().is_none_or(|s| s.run_id != run_id) {
                return Err(ServiceError::Stale("culling.review.run"));
            }
            if let Some(cached) = runtime.cached(&req.photo_id)
                && entry
                    .expected_binding
                    .as_ref()
                    .is_some_and(|b| !b.sha256.eq_ignore_ascii_case(&cached.binding.sha256))
            {
                return Err(ServiceError::Stale("culling.review.photo"));
            }
        }
        let expected = expected_binding_for(&entry, req.expected_sha256.as_deref());
        let prepared = self.prepare_source_expected(&entry.path, expected.as_ref())?;
        let binding = prepared.binding.clone();
        let (document, revision, info, source, limited_reason) = if req.force_original {
            (
                lumicraft_core::EditDocument::baseline(),
                0,
                VariantEntry {
                    variant_id: String::new(),
                    name: String::new(),
                    revision: 0,
                    revision_token: String::new(),
                    current: false,
                },
                "original_fallback",
                Some("档库暂不可用，当前临时查看原片".to_string()),
            )
        } else {
            let archive = self
                .archive_handle()
                .ok_or_else(|| ServiceError::External("compare.archive_unavailable".into()))?;
            let headers = archive.strict_headers(std::slice::from_ref(&binding))?;
            let header = headers
                .into_iter()
                .next()
                .ok_or_else(|| ServiceError::External("compare.archive_unavailable".into()))?;
            match header {
                crate::archive::StrictHeader::NoRecord => (
                    lumicraft_core::EditDocument::baseline(),
                    0,
                    VariantEntry {
                        variant_id: String::new(),
                        name: String::new(),
                        revision: 0,
                        revision_token: String::new(),
                        current: false,
                    },
                    "baseline",
                    None,
                ),
                crate::archive::StrictHeader::Confirmed {
                    variant_id: id,
                    variant_name,
                    revision: rev,
                    revision_token: token,
                } => {
                    if let Some(want_id) = req.variant_id.as_deref().filter(|s| !s.is_empty())
                        && want_id != id
                    {
                        return Err(ServiceError::Stale("compare.variant"));
                    }
                    if let Some(want_token) =
                        req.revision_token.as_deref().filter(|s| !s.is_empty())
                        && want_token != token
                    {
                        return Err(ServiceError::Stale("compare.revision"));
                    }
                    let kind = prepared.session.source.source_kind();
                    let extent = prepared.session.source.effective_size;
                    let Lookup::Matched(record) =
                        archive.lookup_variant(&binding, Some(&id), kind, extent, true)?
                    else {
                        return Err(ServiceError::Stale("compare.variant"));
                    };
                    if record.revision_token != token {
                        return Err(ServiceError::Stale("compare.revision"));
                    }
                    (
                        record.document,
                        record.revision,
                        VariantEntry {
                            variant_id: id,
                            name: variant_name,
                            revision: rev,
                            revision_token: token,
                            current: false,
                        },
                        "saved_version",
                        None,
                    )
                }
                crate::archive::StrictHeader::Unavailable(code) => {
                    return Err(ServiceError::External(format!("compare.archive.{code}")));
                }
            }
        };
        let snapshot =
            lumicraft_io::snapshot_with_document(&prepared.session.source, &document, revision);
        snapshot.validate_params()?;
        let o_size = Self::o_size_of_snapshot(prepared.session.source(), &snapshot);
        let mut view = CompareView {
            info,
            session: Arc::clone(&prepared.session),
            photo_id: entry.photo_id.clone(),
            file_name: entry.name.clone(),
            o_size,
            snapshot,
            inputs: Vec::new(),
            local_lut: Vec::new(),
            person: None,
            skin: None,
            skin_slot: document.skin.clone(),
            warp: None,
            warp_slot: document.warp.clone(),
            makeup: None,
            makeup_slot: document.makeup.clone(),
            auto: None,
            composition: None,
            lens: None,
            intent_high: 0,
        };
        self.prepare_view_attachments(&mut view)?;
        let full100 = req.mode == "full100";
        let eff_w = o_size.0.max(1);
        let eff_h = o_size.1.max(1);
        let (target, sample) = if full100 {
            let w = req.width.clamp(1, 1536);
            let h = req.height.clamp(1, 1536);
            let x = center_coord(req.cx, eff_w)
                .saturating_sub(w / 2)
                .min(eff_w.saturating_sub(w));
            let y = center_coord(req.cy, eff_h)
                .saturating_sub(h / 2)
                .min(eff_h.saturating_sub(h));
            (
                RenderTarget::Region(PixelRegion {
                    x,
                    y,
                    width: w,
                    height: h,
                }),
                [x, y, w.min(eff_w), h.min(eff_h)],
            )
        } else {
            (
                RenderTarget::Fit {
                    width: req.width.clamp(1, 2048),
                    height: req.height.clamp(1, 2048),
                },
                [0, 0, eff_w, eff_h],
            )
        };
        let verified = prepared.session.verified()?;
        let (out, final_source, final_reason) = match self.render_prepared_view(
            &prepared.session,
            &view,
            target,
            DisplayTarget::Srgb,
            None,
        ) {
            Ok(out) => (out, source, limited_reason),
            Err(error) if !full100 && lumicraft_io::probe(verified.bytes()).container.is_raw() => {
                // RAW 细节超出预算：同一份已核验字节走 ImageIO 内嵌小图，明确标「内嵌预览」。
                let png = thumbnail_png_from_verified(&verified, &entry.path).map_err(|_| error)?;
                let (w, h) = png_ihdr_size(&png).unwrap_or((0, 0));
                return Ok((
                    BrowseCompareFrame {
                        photo_id: entry.photo_id,
                        source: "embedded_preview",
                        version_name: None,
                        variant_id: None,
                        revision_token: None,
                        effective_width: eff_w,
                        effective_height: eff_h,
                        sample: [0, 0, eff_w, eff_h],
                        output_width: w,
                        output_height: h,
                        original_available: false,
                        limited_reason: Some("细节超出预算，当前显示内嵌预览".to_string()),
                        sha256: binding.sha256,
                    },
                    png,
                ));
            }
            Err(error) => return Err(error),
        };
        let png = lumicraft_io::encode_png(&out.pixels)?;
        let saved = final_source == "saved_version";
        Ok((
            BrowseCompareFrame {
                photo_id: entry.photo_id,
                source: final_source,
                version_name: saved.then(|| view.info.name.clone()),
                variant_id: saved.then(|| view.info.variant_id.clone()),
                revision_token: saved.then(|| view.info.revision_token.clone()),
                effective_width: eff_w,
                effective_height: eff_h,
                sample,
                output_width: out.width,
                output_height: out.height,
                original_available: true,
                limited_reason: final_reason,
                sha256: binding.sha256,
            },
            png,
        ))
    }
}

fn expected_binding_for(
    entry: &crate::WorkspaceEntry,
    want_sha: Option<&str>,
) -> Option<crate::archive::SourceBinding> {
    let base = entry.expected_binding.as_ref();
    match (base, want_sha.filter(|s| !s.is_empty())) {
        (Some(b), Some(sha)) if b.sha256.eq_ignore_ascii_case(sha) => Some(b.clone()),
        (None, Some(sha)) => Some(crate::archive::SourceBinding {
            canonical_path: entry.path.clone(),
            sha256: sha.to_ascii_lowercase(),
        }),
        (Some(b), _) => Some(b.clone()),
        (None, None) => None,
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn center_coord(ratio: f64, extent: u32) -> u32 {
    (ratio.clamp(0.0, 1.0) * f64::from(extent)).round() as u32
}

fn png_ihdr_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" || &png[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::{Domain, ParamKey, ParamValue, raw_develop::*};

    #[test]
    fn v3_07_original_compare_keeps_frame_extras() {
        use lumicraft_core::frame_extras::{BlankPolicy, FrameExtras};
        let mut doc = lumicraft_core::EditDocument::baseline();
        doc.frame_extras = Some(FrameExtras {
            flip_h: true,
            perspective_p_milli: 150,
            blank: BlankPolicy::KeepBlank,
            ..FrameExtras::default()
        });
        let out = original_compare_document(&doc);
        assert_eq!(
            out.frame_extras, doc.frame_extras,
            "同构图原图对照应保留扩展段"
        );
    }

    #[test]
    fn v304_original_compare_keeps_baseline_clears_manuals() {
        // 无 RAW 段时：退化为纯基线 + 构图（既有行为不变）。
        let mut plain = lumicraft_core::EditDocument::baseline();
        plain.crop = Some(lumicraft_core::CropRect {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        });
        plain
            .global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(0.7),
                lumicraft_core::SourceKind::Raw,
            )
            .unwrap();
        let out = original_compare_document(&plain);
        assert_eq!(out.crop, plain.crop, "构图应保留");
        assert_eq!(
            out.global.f32(&ParamKey::new(Domain::Exposure, "ev")),
            0.0,
            "手调曝光应清除"
        );
        assert!(out.raw_develop.is_none());

        // 有 RAW 段时：保留 baseline + version，清空 overrides/lens。
        let seg = RawDevelopSegment {
            version: 3,
            baseline: RawBaseline {
                version: 1,
                decoder_id: "com.apple.raw.8".into(),
                wb_basis: WhiteBalanceBasis::Estimated,
                neutral_temperature: 5500.0,
                neutral_tint: 0.0,
                lens_state: LensCorrectionState::NoData,
                highlight_recovery: true,
                luminance_denoise: 10,
                color_denoise: 20,
                sharpen: 30,
            },
            overrides: RawOverrides {
                sharpen: Some(90),
                color_denoise: Some(0),
                ..Default::default()
            },
            lens: LensManuals {
                vignette: Some(70),
                ..Default::default()
            },
        };
        let mut raw_doc = lumicraft_core::EditDocument::baseline();
        raw_doc.raw_develop = Some(seg.clone());
        let out = original_compare_document(&raw_doc);
        let kept = out.raw_develop.expect("应保留显影段");
        assert_eq!(kept.version, 3);
        assert_eq!(kept.baseline, seg.baseline, "本版起点必须保留");
        assert_eq!(kept.overrides, RawOverrides::default(), "基础手调必须清空");
        assert_eq!(kept.lens, LensManuals::default(), "镜头手调必须清空");
    }
}

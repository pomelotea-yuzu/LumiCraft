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
use crate::frame::{COMPARE_FRAME_VERSION, CompareFrameMeta, encode_compare};
use lumicraft_core::{ImagingSnapshot, VerifiedLut};
use lumicraft_io::{AlphaHandling, to_srgb8};

/// 比较会话中的一侧：身份与不可变快照在开场时冻结。
#[derive(Debug, Clone)]
pub struct CompareView {
    pub info: VariantEntry,
    pub snapshot: ImagingSnapshot,
    pub inputs: Vec<Arc<lumicraft_core::BoundInput>>,
    /// 本侧确认快照冻结的 LUT 持有者；不读当前试用或对侧资源。
    pub local_lut: Option<VerifiedLut>,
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
    pub session: Arc<Session>,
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

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareViewInfo {
    pub variant_id: String,
    pub name: String,
    pub revision: u64,
}

impl EditorService {
    /// 开场：两套已存方案必须属于当前同一原片；读档失败时旧会话不变。
    pub fn compare_open(&self, left_id: &str, right_id: &str) -> Result<CompareOpen, ServiceError> {
        if left_id == right_id {
            return Err(ServiceError::Fault("compare.same_variant"));
        }
        let (binding, session, archive, activation) = {
            let state = lock(&self.state)?;
            (
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?),
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state.activation_id,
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
            let info = VariantEntry {
                variant_id: record.variant_id,
                name: record.variant_name,
                revision: record.revision,
                revision_token: record.revision_token,
                current: false,
            };
            views.push(CompareView {
                info,
                snapshot: self.capture_external(&snapshot),
                inputs: Vec::new(),
                local_lut: None,
                person: None,
                skin: None,
                skin_slot: record.document.skin.clone(),
                warp: None,
                warp_slot: record.document.warp.clone(),
                makeup: None,
                makeup_slot: record.document.makeup.clone(),
                auto: None,
                intent_high: 0,
            });
        }
        let mut prepared = Vec::new();
        for view in &views {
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
            prepared.push((inputs, local_lut, person, skin, warp, makeup, auto));
        }
        for (view, (inputs, local_lut, person, skin, warp, makeup, auto)) in
            views.iter_mut().zip(prepared)
        {
            view.inputs = inputs;
            view.local_lut = local_lut;
            view.person = person;
            view.skin = skin;
            view.warp = warp;
            view.makeup = makeup;
            view.auto = auto;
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
            left: CompareViewInfo {
                variant_id: left.info.variant_id.clone(),
                name: left.info.name.clone(),
                revision: left.info.revision,
            },
            right: CompareViewInfo {
                variant_id: right.info.variant_id.clone(),
                name: right.info.name.clone(),
                revision: right.info.revision,
            },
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
            session,
            views: [left, right],
        });
        Ok(open)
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
            (
                Arc::clone(&state.session),
                state.views[side].clone(),
                state.open_generation,
            )
        };
        let bytes = session.verified()?;
        // C32：并排帧与主画布共用交互工作位（不另配账本）。每侧最新意图作 key，
        // 同侧新意图 Latest 覆盖旧待取；准确帧优先，并排用 Normal 不与主画布冲突。
        let _permit = self.admit_task(
            TaskClass::Interactive,
            format!("compare:{session_id}:{side}"),
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        )?;
        let plan = RenderPlan::compile_with_auto_masks(
            &view.snapshot,
            target,
            &view.inputs,
            view.person.as_ref().map(|attachment| &attachment.binding),
            view.local_lut.as_ref(),
            view.skin.as_ref().map(|attachment| &attachment.binding),
            view.warp.as_ref().map(|attachment| &attachment.binding),
            view.makeup.as_ref().map(|attachment| &attachment.binding),
            view.auto
                .as_ref()
                .map_or(&[][..], |attachment| attachment.bindings.as_slice()),
        )?;
        let delivered = self.render(
            &session.source,
            &bytes,
            &view.snapshot,
            target,
            &plan.plan_id,
            &view.inputs,
            None,
            None,
            view.local_lut.as_ref(),
            view.person.as_ref().map(|attachment| &attachment.binding),
            view.skin.as_ref().map(|attachment| &attachment.binding),
            view.warp.as_ref().map(|attachment| &attachment.binding),
            view.makeup.as_ref().map(|attachment| &attachment.binding),
            view.auto.as_ref(),
            None,
        )?;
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
        let pixels = to_srgb8(&delivered.image, AlphaHandling::Keep);
        drop(delivered);
        // C31/T08：封包在 RGBA 之外还有 4B 头与 JSON 元数据。按可核对上界
        // 先租完整封包（而不是只租像素），分配前覆盖头+元数据+像素的实际长度。
        let packet_bound = expected
            .checked_add(u64::try_from(crate::frame::MAX_META_BYTES).unwrap_or(u64::MAX))
            .and_then(|v| v.checked_add(4))
            .ok_or(ServiceError::Fault("frame_size_overflow"))?;
        // C31/T08：租约不再随函数返回而释放，而是按请求身份登记到待确认表，
        // 前端原始 invoke Promise 收全包后 ack 才归还（D3/R02）。帧格式不变。
        let lease = self.budget.try_acquire(BudgetKind::IpcCopy, packet_bound)?;
        let ack_key = format!("compare:{session_id}:{side}:{intent}");
        self.hold_lease(ack_key, lease);
        let meta = CompareFrameMeta {
            version: COMPARE_FRAME_VERSION,
            session_id,
            side,
            intent,
            plan_id: plan.plan_id.clone(),
            width: pixels.width,
            height: pixels.height,
            color_space: "srgb".to_string(),
        };
        let encoded = encode_compare(&meta, &pixels.rgba)?;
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
        Ok(encoded)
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
}

impl EditorService {
    /// 仅测试取证：读回两侧已冻结的快照与 LUT 绑定，确认开场后不被当前试用改写。
    #[doc(hidden)]
    pub fn compare_bindings_for_test(
        &self,
        session_id: u64,
    ) -> Option<[Option<lumicraft_core::VerifiedLut>; 2]> {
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

//! V3-15 · 按人精修段的服务入口。
//!
//! 文档段的事务写入：新建/换人/开关/单项复位/微调都走同一撤销重做账本（1.1）。
//! 范围绑定与覆盖预览（1.2）：把已确认的 `auto_skin`／冻结覆盖对象按稳定条目 ID 写入，
//! 并用与成像同源的覆盖采样渲染检查图。范围对象本体在档库，文档只存引用。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "显示用网格取样：源尺寸/网格比例有界，权重钳到 0..1，cast 安全"
)]

use lumicraft_core::{BrushStroke, EditDocument, PortraitEntry, PortraitPatch, PortraitSegment};

use crate::archive::StoredRangeObject;
use crate::manual_mask_range::RangeConfirmWire;
use crate::mask_overlay::{MaskOverlay, coverage_overlay};
use crate::{CommitOutcome, EditorService, GestureToken, ServiceError};

fn new_entry_id() -> String {
    crate::archive::new_id("portrait-")
}

impl EditorService {
    /// 3.1：把逐人强度补丁写到目标条目的校验后副本（不提交）。
    ///
    /// 目标条目必须已由调用方在目标照片上重新选人确认；本函数只写强度，
    /// 目标自己的 ID、人物、范围、保护、笔迹与修复引用原样保留。
    ///
    /// # Errors
    /// 目标条目不存在或补丁为空。
    pub fn apply_portrait_patch_to(
        &self,
        segment: &PortraitSegment,
        entry_id: &str,
        patch: &PortraitPatch,
    ) -> Result<PortraitSegment, ServiceError> {
        if patch.is_empty() {
            return Err(ServiceError::Fault("portrait.patch_empty"));
        }
        let mut next = segment.clone();
        let entry = next
            .find_mut(entry_id)
            .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
        patch.apply_to(entry);
        next.validate()
            .map_err(|_| ServiceError::Fault("portrait.patch_invalid"))?;
        Ok(next)
    }

    /// 2.7：开一次连续拖动手势。拖动中只更新草稿，松手才推进一个修订。
    ///
    /// # Errors
    /// 无会话或冻结。
    pub fn begin_portrait_gesture(&self) -> Result<GestureToken, ServiceError> {
        self.begin_gesture()
    }

    /// 拖动中把完整按人段写进草稿，不改变确认修订；迟到草稿按令牌隔离。
    ///
    /// # Errors
    /// 令牌失效或段不合法。
    pub fn draft_portrait(
        &self,
        token: GestureToken,
        segment: PortraitSegment,
    ) -> Result<(), ServiceError> {
        self.draft_apply(token, &[crate::gesture::EditPatch::Portrait(Some(segment))])?;
        Ok(())
    }

    /// 松手提交末值；同值不改变修订。切人/切图后旧令牌的提交按账本失效。
    ///
    /// # Errors
    /// 令牌失效、段不合法或保存失败。
    pub fn commit_portrait_gesture(
        &self,
        token: GestureToken,
    ) -> Result<CommitOutcome, ServiceError> {
        self.draft_commit(token)
    }

    /// 取消未提交的手势：迟到回执与切方案都不写修订。
    ///
    /// # Errors
    /// 令牌不属于当前会话或账本已冻结。
    pub fn cancel_portrait_gesture(&self, token: GestureToken) -> Result<(), ServiceError> {
        self.draft_cancel(token)?;
        Ok(())
    }

    /// 整体替换按人精修段；`None` 表示移除（回到旧精修槽行为）。
    ///
    /// 段内严格校验在补丁落地前完成，空段归一为缺段。一次调用即一笔历史，
    /// 撤销／重开与其他编辑同源。
    ///
    /// # Errors
    /// 令牌失效、段不合法或档库冻结。
    pub fn apply_portrait(
        &self,
        segment: Option<PortraitSegment>,
    ) -> Result<CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::gesture::EditPatch::Portrait(segment)])?;
        self.draft_commit(token)
    }

    /// 2.1–2.3：把当前文档的按人段解析成成像绑定。
    ///
    /// 逐条核对皮肤/保护范围对象与当前源一致；任一生效条目缺对象或损坏即 fail closed，
    /// 不把坏范围静默当空。中性/停用条目不加载对象、不进绑定。
    ///
    /// # Errors
    /// 档库不可用、对象缺失损坏、来源不符或预算不足。
    pub fn resolve_portrait_binding(
        &self,
        doc: &EditDocument,
        source_hex: &str,
        source_size: (u32, u32),
    ) -> Result<Option<lumicraft_core::PortraitBinding>, ServiceError> {
        let Some(segment) = doc.portrait.as_ref() else {
            return Ok(None);
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut bound = Vec::new();
        for entry in &segment.entries {
            if !entry.is_effective() {
                continue;
            }
            let load = |id: &str| -> Result<lumicraft_core::CoverageMap, ServiceError> {
                let stored = archive
                    .load_range_object(id)?
                    .ok_or(ServiceError::Fault("portrait.range_missing"))?;
                let binding = stored
                    .binding()
                    .map_err(|_| ServiceError::Fault("portrait.range_coverage"))?;
                if binding.reference().source_size != source_size
                    || binding.reference().source_hex != source_hex
                {
                    return Err(ServiceError::Fault("portrait.range_source"));
                }
                Ok(binding.coverage().clone())
            };
            let skin = entry
                .skin_object_id
                .as_deref()
                .ok_or(ServiceError::Fault("portrait.range_missing"))?;
            let skin = load(skin)?;
            let protection = entry
                .protection_object_id
                .as_deref()
                .map(load)
                .transpose()?;
            bound.push(
                lumicraft_core::BoundPortraitEntry::new(entry.clone(), skin, protection)
                    .map_err(|_| ServiceError::Fault("portrait.binding"))?,
            );
        }
        if bound.is_empty() {
            return Ok(None);
        }
        Ok(Some(lumicraft_core::PortraitBinding::new(bound)))
    }

    /// 2.6：设置光色肤色保护。`range_object_id` 为空且 `enabled` 为 false 表示关闭；
    /// 启用但范围为空是"待设置"（不阻碍普通调色，需另行绑定范围对象）。
    ///
    /// # Errors
    /// 光色段不合法、令牌失效或档库冻结。
    pub fn set_skin_protection(
        &self,
        enabled: bool,
        range_object_id: String,
    ) -> Result<CommitOutcome, ServiceError> {
        let doc = self.document().ok_or(ServiceError::NoSession)?;
        let mut segment = doc
            .light_color
            .clone()
            .unwrap_or_else(lumicraft_core::LightColorSegment::default);
        segment.skin_protection = Some(lumicraft_core::SkinProtection {
            enabled,
            range_object_id,
        });
        segment
            .validate()
            .map_err(|_| ServiceError::Fault("light_color.skin_protection"))?;
        let token = self.begin_gesture()?;
        self.draft_apply(
            token,
            &[crate::gesture::EditPatch::LightColor(Some(segment))],
        )?;
        self.draft_commit(token)
    }

    /// 当前草稿文档与源身份（hex + 尺寸），供范围绑定核对。
    fn portrait_doc_and_source(&self) -> Result<(EditDocument, String, (u32, u32)), ServiceError> {
        let state = crate::lock(&self.state)?;
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let doc = state
            .ledger
            .as_ref()
            .and_then(|ledger| ledger.draft())
            .or_else(|| {
                state
                    .ledger
                    .as_ref()
                    .map(crate::gesture::EditLedger::confirmed)
            })
            .cloned()
            .ok_or(ServiceError::NoSession)?;
        Ok((
            doc,
            session.source.identity.as_hex(),
            session.source.effective_size,
        ))
    }

    /// 1.2：把已确认的范围对象绑定到某条逐人条目。
    ///
    /// `entry_id` 为空时按 `person_object_id` 新建一条（稳定 ID 由服务生成并返回）；
    /// 否则更新该条目的皮肤或保护范围引用。缺对象、对象与当前源不符或条目不存在都 fail closed。
    ///
    /// # Errors
    /// 档库不可用、对象缺失/损坏、来源不符、条目不存在或令牌失效。
    pub fn bind_portrait_range(
        &self,
        entry_id: &str,
        person_object_id: &str,
        object_id: &str,
        protection: bool,
    ) -> Result<(String, CommitOutcome), ServiceError> {
        let (doc, source_hex, source_size) = self.portrait_doc_and_source()?;
        let stored = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?
            .load_range_object(object_id)?
            .ok_or(ServiceError::Fault("portrait.range_missing"))?;
        let binding = stored
            .binding()
            .map_err(|_| ServiceError::Fault("portrait.range_coverage"))?;
        binding
            .check_source_size(source_size)
            .map_err(|_| ServiceError::Fault("portrait.range_source"))?;
        if binding.reference().source_hex != source_hex {
            return Err(ServiceError::Fault("portrait.range_source"));
        }

        let mut segment = doc
            .portrait
            .clone()
            .unwrap_or_else(PortraitSegment::default);
        let resolved_id = if entry_id.is_empty() {
            let id = new_entry_id();
            let mut entry = PortraitEntry::new(id.clone(), person_object_id.to_string());
            if protection {
                entry.protection_object_id = Some(object_id.to_string());
            } else {
                entry.skin_object_id = Some(object_id.to_string());
            }
            segment.entries.push(entry);
            id
        } else {
            let entry = segment
                .find_mut(entry_id)
                .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
            if !person_object_id.is_empty() && entry.person_object_id != person_object_id {
                return Err(ServiceError::Fault("portrait.person_binding"));
            }
            if protection {
                entry.protection_object_id = Some(object_id.to_string());
            } else {
                entry.skin_object_id = Some(object_id.to_string());
            }
            entry_id.to_string()
        };
        let outcome = self.apply_portrait(Some(segment))?;
        Ok((resolved_id, outcome))
    }

    /// 1.2：渲染某条逐人条目的皮肤范围覆盖（灰度=权重，color=青色叠加）。
    ///
    /// 只采样该条目已绑定的 `skin_object_id`；未绑定时返回全透明图，不报错，
    /// 与现有 `mask_overlay` 的"无蒙版给空图"口径一致。
    ///
    /// # Errors
    /// 无会话、档库对象损坏或来源不符。
    pub fn portrait_overlay(
        &self,
        entry_id: &str,
        mode: &str,
    ) -> Result<MaskOverlay, ServiceError> {
        let (doc, source_hex, source_size) = self.portrait_doc_and_source()?;
        let object_id = doc
            .portrait
            .as_ref()
            .and_then(|seg| seg.find(entry_id))
            .and_then(|entry| entry.skin_object_id.clone());
        let Some(object_id) = object_id else {
            return Ok(crate::mask_overlay::transparent_overlay());
        };
        let stored = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?
            .load_range_object(&object_id)?
            .ok_or(ServiceError::Fault("portrait.range_missing"))?;
        let binding = stored
            .binding()
            .map_err(|_| ServiceError::Fault("portrait.range_coverage"))?;
        if binding.reference().source_size != source_size
            || binding.reference().source_hex != source_hex
        {
            return Err(ServiceError::Fault("portrait.range_source"));
        }
        let coverage = binding.coverage();
        Ok(coverage_overlay(source_size, mode, |x, y| {
            coverage.weight_at(x, y)
        }))
    }

    /// 1.2：按笔迹生成一张冻结覆盖（add/erase 叠加），作为条目皮肤或保护范围。
    ///
    /// 返回可交给 [`Self::bind_portrait_range`] 的对象 ID。用于手绘范围与补擦/保护。
    ///
    /// # Errors
    /// 笔迹非法、无会话、预算不足或档库写失败。
    pub fn paint_portrait_cover(
        &self,
        strokes: &[BrushStroke],
        protection: bool,
    ) -> Result<RangeConfirmWire, ServiceError> {
        for stroke in strokes {
            stroke
                .validate()
                .map_err(|_| ServiceError::Fault("portrait.stroke"))?;
        }
        let (_, source_hex, source_size) = self.portrait_doc_and_source()?;
        let (sw, sh) = source_size;
        let scale = (1024.0 / sw.max(sh) as f32).min(1.0);
        let width = ((sw as f32 * scale).round().max(1.0)) as u32;
        let height = ((sh as f32 * scale).round().max(1.0)) as u32;
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let mut samples = Vec::with_capacity((width * height) as usize);
        for gy in 0..height {
            for gx in 0..width {
                let x = (gx as f32 + 0.5) / width as f32 * sw as f32;
                let y = (gy as f32 + 0.5) / height as f32 * sh as f32;
                let mut weight = 0.0_f32;
                for stroke in strokes {
                    weight = lumicraft_core::local::compose_strokes_from(
                        weight,
                        std::slice::from_ref(stroke),
                        x,
                        y,
                    );
                }
                samples.push(weight.clamp(0.0, 1.0));
            }
        }
        let object_id = crate::archive::new_id(if protection {
            "portrait-protect-"
        } else {
            "portrait-skin-"
        });
        let reference = lumicraft_core::RangeObjectRef {
            object_id: object_id.clone(),
            kind: lumicraft_core::RangeKind::Luminance,
            schema: lumicraft_core::RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: source_hex.clone(),
            source_size,
            rect: lumicraft_core::CoverageRect {
                x0: 0,
                y0: 0,
                x1: sw,
                y1: sh,
            },
            width,
            height,
            content_id: String::new(),
            geometry_interpretation: lumicraft_core::RANGE_GEOMETRY_VERSION,
            object_version: 1,
        };
        let samples: std::sync::Arc<[f32]> = samples.into();
        let coverage =
            lumicraft_core::build_range_coverage(&reference, width, height, samples.clone())
                .map_err(|_| ServiceError::Fault("portrait.coverage"))?;
        let content_id = coverage.content_id().to_string();
        let mut reference = reference;
        reference.content_id.clone_from(&content_id);
        self.archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?
            .put_range_object(&StoredRangeObject { reference, samples })?;
        Ok(RangeConfirmWire {
            object_id,
            develop_prefix: coverage.request().develop_key.clone(),
            content_id,
        })
    }
}

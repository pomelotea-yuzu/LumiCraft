//! V4-18/12 · 旧平铺栈到图层树的显式转换。
//!
//! 一次账本修订内互斥切换旧栈与树：用原栈实际采用的同一份已确认主体覆盖生成显式蒙版，
//! 主体 `subject_cutout` 归零，裁切只执行一次。缺覆盖或身份不符时拒绝并保留旧栈。

use lumicraft_core::{LayerComposition, LayerMaskRef};
use serde::Deserialize;

use crate::{EditorService, error::ServiceError};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertLegacyStackReq {
    pub activation: u64,
    pub expected_revision: u64,
    /// 原栈实际采用的已确认主体覆盖引用（对象 + 内容身份 + 边缘参数）。
    pub cover: Option<LayerMaskRef>,
}

impl EditorService {
    /// 校验覆盖身份后一次确认转换；失败不改动确认文档。
    ///
    /// # Errors
    /// 激活/修订过期、无会话、无有效旧栈、覆盖缺件或身份不符、转换后树非法。
    pub fn convert_legacy_stack(
        &self,
        req: &ConvertLegacyStackReq,
    ) -> Result<LayerComposition, ServiceError> {
        let (base, source_hex, source_size) = {
            let state = crate::lock(&self.state)?;
            if req.activation != state.analysis.activation {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if req.expected_revision != ledger.revision() {
                return Err(ServiceError::Stale("revision"));
            }
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            (
                ledger.confirmed().clone(),
                session.source.identity.as_hex(),
                session.source.effective_size,
            )
        };
        let stack = base
            .composition
            .as_ref()
            .filter(|s| s.enabled && !s.layers.is_empty())
            .ok_or(ServiceError::Fault("legacy_convert.no_stack"))?;
        if base
            .layer_composition
            .as_ref()
            .is_some_and(LayerComposition::is_effective)
        {
            return Err(ServiceError::Fault("layer_composition.legacy_conflict"));
        }
        if let Some(cover) = &req.cover {
            let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
            let stored = archive
                .load_range_object(&cover.object_id)
                .ok()
                .flatten()
                .ok_or(ServiceError::Fault("legacy_convert.cover_missing"))?;
            if stored.reference.content_id != cover.content_id
                || stored.reference.source_hex != source_hex
                || stored.reference.source_size != source_size
            {
                return Err(ServiceError::Fault("legacy_convert.cover_mismatch"));
            }
        }
        let tree = LayerComposition::from_legacy_stack_with_cover(stack, req.cover.clone())
            .map_err(|_| ServiceError::Fault("legacy_convert.cover_missing"))?;
        {
            let mut state = crate::lock(&self.state)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let draft = ledger.apply_implicit(&[
                crate::gesture::EditPatch::Composition(None),
                crate::gesture::EditPatch::LayerComposition(Some(tree.clone())),
            ])?;
            state.draft = draft.global.clone();
        }
        self.commit()?;
        Ok(tree)
    }
}

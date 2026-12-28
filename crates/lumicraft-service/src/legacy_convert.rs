//! V4-18/12 · 旧平铺栈到图层树的显式转换。
//!
//! 一次账本修订内互斥切换旧栈与树：用原栈实际采用的同一份已确认主体覆盖生成显式蒙版，
//! 主体 `subject_cutout` 归零，裁切只执行一次。缺覆盖或身份不符时拒绝并保留旧栈。

use std::sync::Arc;

use lumicraft_core::{
    AutoRegionKind, AutoSelectKind, LayerComposition, LayerMaskRef, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef, RegionGeometry, SubjectCutout,
};
use serde::{Deserialize, Serialize};

use crate::archive::StoredRangeObject;
use crate::confirm::{ConfirmContext, ConfirmReceipt};
use crate::{EditorService, error::ServiceError};

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertLegacyStackReq {
    #[serde(flatten)]
    pub confirm: ConfirmContext,
    /// 原栈实际采用的已确认主体覆盖引用（对象 + 内容身份 + 边缘参数）。
    pub cover: Option<LayerMaskRef>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertLegacyStackOut {
    pub tree: LayerComposition,
    pub confirm: ConfirmReceipt,
}

impl EditorService {
    /// 校验覆盖身份后一次确认转换；失败不改动确认文档。
    ///
    /// # Errors
    /// 激活/修订过期、无会话、无有效旧栈、覆盖缺件或身份不符、转换后树非法。
    pub fn convert_legacy_stack(
        &self,
        req: &ConvertLegacyStackReq,
    ) -> Result<ConvertLegacyStackOut, ServiceError> {
        let payload = serde_json::to_string(req).unwrap_or_default();
        if let Some(receipt) = self.find_confirm_replay(&req.confirm, "legacy_convert", &payload)? {
            let tree = match self.document().and_then(|doc| doc.layer_composition) {
                Some(tree) => tree,
                None => LayerComposition::new(),
            };
            return Ok(ConvertLegacyStackOut {
                tree,
                confirm: receipt,
            });
        }
        let (base, source_hex, source_size, develop_key) = {
            let state = crate::lock(&self.state)?;
            self.validate_confirm_locked(&state, &req.confirm)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (
                ledger.confirmed().clone(),
                session.source.identity.as_hex(),
                session.source.effective_size,
                snapshot.develop_key(),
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
        let cover = if stack.subject_cutout() {
            derive_original_cover(self, &base, &source_hex, source_size, &develop_key)?
        } else {
            None
        };
        let tree = LayerComposition::from_legacy_stack_with_cover(stack, cover)
            .map_err(|_| ServiceError::Fault("legacy_convert.cover_missing"))?;
        self.validate_tree_objects(&tree)?;
        let confirm = self.confirm_patches(
            &req.confirm,
            "legacy_convert",
            &payload,
            &[
                crate::gesture::EditPatch::Composition(None),
                crate::gesture::EditPatch::LayerComposition(Some(tree.clone())),
            ],
            None,
        )?;
        Ok(ConvertLegacyStackOut { tree, confirm })
    }
}

#[allow(
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    reason = "旧栈主体覆盖转换按当前修订自动区、原覆盖与范围对象顺序展开"
)]
fn derive_original_cover(
    service: &EditorService,
    base: &lumicraft_core::EditDocument,
    source_hex: &str,
    source_size: (u32, u32),
    develop_key: &str,
) -> Result<Option<LayerMaskRef>, ServiceError> {
    // 显式消费原栈实际采用的主体覆盖（同修订唯一有效 Subject 自动区），
    // 转换成树可核验的固定范围对象；缺件或身份不符时保留旧栈。
    let region = base
        .local_regions
        .iter()
        .find(|region| {
            region.enabled
                && matches!(
                    region.geometry,
                    RegionGeometry::Auto {
                        auto_kind: AutoRegionKind::Subject,
                        ..
                    }
                )
        })
        .ok_or(ServiceError::Fault("legacy_convert.cover_missing"))?;
    let (object_id, inverted, strokes) = match &region.geometry {
        RegionGeometry::Auto {
            object_id,
            inverted,
            strokes,
            ..
        } => (object_id, *inverted, strokes),
        _ => unreachable!(),
    };
    let archive = service.archive_handle().ok_or(ServiceError::NoSession)?;
    let (stored, _lease) = archive
        .load_auto_mask_metered(object_id, &service.budget)
        .map_err(|_| ServiceError::Fault("legacy_convert.cover_missing"))?
        .ok_or(ServiceError::Fault("legacy_convert.cover_missing"))?;
    if stored.reference.kind != AutoRegionKind::Subject
        || stored.reference.source_hex != source_hex
        || stored.reference.source_size != source_size
        || stored.reference.develop_key != develop_key
    {
        return Err(ServiceError::Fault("legacy_convert.cover_mismatch"));
    }
    let expected = stored.reference.expected_request();
    let binding = stored
        .binding(&expected)
        .map_err(|_| ServiceError::Fault("legacy_convert.cover_missing"))?;
    let cutout = SubjectCutout::new(&binding, inverted, strokes, source_size)
        .map_err(|_| ServiceError::Fault("legacy_convert.cover_missing"))?;
    let width = stored.reference.width;
    let height = stored.reference.height;
    if width == 0 || height == 0 {
        return Err(ServiceError::Fault("legacy_convert.cover_missing"));
    }
    let rect = stored.reference.rect;
    let mut samples = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let sx = rect.x0 as f32 + (x as f32 + 0.5) * rect.width() as f32 / width as f32;
            let sy = rect.y0 as f32 + (y as f32 + 0.5) * rect.height() as f32 / height as f32;
            samples.push(cutout.weight_at(sx, sy).clamp(0.0, 1.0));
        }
    }
    let mut reference = RangeObjectRef {
        object_id: crate::archive::new_id("legacy-cover"),
        kind: RangeKind::Auto(AutoSelectKind::Subject),
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: source_hex.to_string(),
        source_size,
        rect,
        width,
        height,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: 1,
    };
    let coverage = lumicraft_core::build_range_coverage(
        &reference,
        width,
        height,
        Arc::from(samples.into_boxed_slice()),
    )
    .map_err(|_| ServiceError::Fault("legacy_convert.cover_missing"))?;
    reference.content_id = coverage.content_id().to_string();
    let stored_range = StoredRangeObject::new(reference, &coverage);
    archive
        .put_range_object(&stored_range)
        .map_err(ServiceError::Archive)?;

    Ok(Some(LayerMaskRef {
        object_id: stored_range.reference.object_id.clone(),
        content_id: stored_range.reference.content_id.clone(),
        enabled: true,
        inset: 0,
        smooth: 0,
        feather: 0,
        defringe: false,
        detached_transform: None,
        relative_transform: None,
    }))
}

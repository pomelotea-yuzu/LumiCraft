//! V3-23 · 排版素材装配：把冻结行的素材引用装配成求值所需的 `LayoutInputs`。
//!
//! 分工：本模块只做「按确切内容身份定位、解码、重算摘要核对、装配成逐节点场」。
//! 与图层树同口径：Core 不读文件、不自证身份；缺件/损坏/身份不符 fail closed，
//! 绝不拿空素材顶替。文字/题签的光栅结果由上层（Core Text）按目标分辨率装配后
//! 作为同名素材注入，本模块只负责核对形状。

#![allow(clippy::too_many_lines)]

use lumicraft_core::{LayoutInputs, LayoutMaskField, LayoutNodeAsset, digest_bytes};

use crate::compositing::{RawLayerAsset, canonical_rgba_bytes};
use crate::error::ServiceError;
use crate::layout_render::FrozenLayoutRow;

/// 素材提供者：与 V3-22 的 `CompositionAssetProvider` 同口径，按内容身份解码。
pub trait LayoutAssetProvider: std::fmt::Debug + Send + Sync {
    /// 按节点 ID 与确切内容身份解码一份素材；报告实际宽高与非预乘线性 RGBA。
    ///
    /// # Errors
    /// 定位失败、坏文件、超预算或内容摘要不符都用稳定码上报。
    fn load(
        &self,
        node_id: u64,
        content_id: &str,
        object_ref: &str,
    ) -> Result<RawLayerAsset, ServiceError>;
}

/// 从冻结行装配求值输入：逐素材核对身份与形状，缺件/损坏 fail closed。
///
/// 预置的文字/题签光栅素材可用 `extra` 注入（已按目标分辨率生成）。
///
/// # Errors
/// 素材缺件、身份不符、形状非法或预算不足时返回稳定错误。
pub fn assemble_layout_inputs(
    row: &FrozenLayoutRow,
    provider: &dyn LayoutAssetProvider,
    extra: &[LayoutNodeAsset],
) -> Result<LayoutInputs, ServiceError> {
    let mut assets = Vec::with_capacity(row.assets.len() + extra.len());
    for reference in &row.assets {
        let raw = provider.load(
            reference.node_id,
            &reference.content_id,
            &reference.object_ref,
        )?;
        // 重算摘要与引用逐项核对：同摘要异形状也拒。
        let actual = digest_bytes(&canonical_rgba_bytes(&raw.rgba));
        if !actual.eq_ignore_ascii_case(&reference.content_id)
            || raw.width != reference.width
            || raw.height != reference.height
        {
            return Err(ServiceError::Fault("layout_assets.mismatch"));
        }
        if raw.rgba.len() != raw.width as usize * raw.height as usize * 4 {
            return Err(ServiceError::Fault("layout_assets.shape"));
        }
        assets.push(LayoutNodeAsset {
            node_id: reference.node_id,
            width: raw.width,
            height: raw.height,
            samples: raw.rgba.to_vec(),
        });
    }
    // 注入的文字/题签光栅素材只核对形状，不在此重算（来源由调用方保证）。
    for asset in extra {
        if asset.width == 0
            || asset.height == 0
            || asset.samples.len() != asset.width as usize * asset.height as usize * 4
        {
            return Err(ServiceError::Fault("layout_assets.extra_shape"));
        }
        assets.push(asset.clone());
    }
    Ok(LayoutInputs {
        assets,
        masks: Vec::<LayoutMaskField>::new(),
    })
}

/// 带覆盖场的素材装配：在基础装配之上核对并注入前景覆盖掩码。
///
/// 覆盖场由上层（已按覆盖对象与框坐标解析）提供，长度须与求值画布像素数一致；
/// 这里只核对形状，不重新解释覆盖来源。节点 ID 必须对应文档中的前景节点。
///
/// # Errors
/// 素材或覆盖场形状非法、节点 ID 与文档不符时返回稳定错误。
pub fn assemble_layout_inputs_with_masks(
    row: &FrozenLayoutRow,
    provider: &dyn LayoutAssetProvider,
    extra: &[LayoutNodeAsset],
    mask_fields: &[LayoutMaskField],
    target_pixels: usize,
) -> Result<LayoutInputs, ServiceError> {
    let mut inputs = assemble_layout_inputs(row, provider, extra)?;
    let mut fg_nodes = Vec::new();
    collect_foreground_ids(&row.document.root, &mut fg_nodes);
    for field in mask_fields {
        if field.coverage.len() != target_pixels {
            return Err(ServiceError::Fault("layout_assets.mask_length"));
        }
        if !fg_nodes.contains(&field.node_id) {
            return Err(ServiceError::Fault("layout_assets.mask_node"));
        }
        inputs.masks.push(field.clone());
    }
    Ok(inputs)
}

fn collect_foreground_ids(node: &lumicraft_core::LayoutNode, out: &mut Vec<u64>) {
    if node.kind.is_foreground() {
        out.push(node.node_id);
    }
    for child in &node.children {
        collect_foreground_ids(child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout_render::FrozenLayoutAsset;
    use lumicraft_core::{
        FrameFraming, FrameTransform, LayoutDocument, LayoutNode, LayoutNodeKind, PhotoBinding,
    };
    use std::sync::Arc;

    fn solid(_cid: &str, w: u32, h: u32) -> RawLayerAsset {
        let mut rgba = Vec::new();
        for _ in 0..w * h {
            rgba.extend_from_slice(&[0.1_f32, 0.2, 0.3, 1.0]);
        }
        RawLayerAsset {
            width: w,
            height: h,
            rgba: Arc::from(rgba.into_boxed_slice()),
            byte_sha256: String::new(),
            interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
            operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
            source_kind: crate::compositing::COMPOSITION_SOURCE_FILE.to_string(),
            hold: None,
        }
    }

    #[derive(Debug)]
    struct Provider {
        fail: bool,
    }

    impl LayoutAssetProvider for Provider {
        fn load(
            &self,
            _node_id: u64,
            _cid: &str,
            _obj: &str,
        ) -> Result<RawLayerAsset, ServiceError> {
            if self.fail {
                Err(ServiceError::Fault("layout_assets.missing"))
            } else {
                Ok(solid("x", 2, 2))
            }
        }
    }

    fn row(cid: &str, w: u32, h: u32) -> FrozenLayoutRow {
        let mut doc = LayoutDocument::blank(4, 4);
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: Some(PhotoBinding {
                    content_id: cid.to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: w,
                    crop_height: h,
                    input_interpretation: "2:2".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: None,
            },
            transform: FrameTransform {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        let canonical = digest_bytes(&canonical_rgba_bytes(&solid(cid, w, h).rgba));
        FrozenLayoutRow {
            row_id: "r1".to_string(),
            source_content_id: cid.to_string(),
            document: doc,
            assets: vec![FrozenLayoutAsset {
                node_id: 2,
                content_id: canonical,
                object_ref: String::new(),
                width: w,
                height: h,
            }],
            caption_text: Vec::new(),
            width: 4,
            height: 4,
            format: "png".to_string(),
            file_name: "r1.png".to_string(),
            skip_reason: None,
        }
    }

    #[test]
    fn assembles_verified_asset() {
        let r = row("x", 2, 2);
        let inputs = assemble_layout_inputs(&r, &Provider { fail: false }, &[]).unwrap();
        assert_eq!(inputs.assets.len(), 1);
        assert_eq!(inputs.assets[0].node_id, 2);
        assert_eq!(inputs.assets[0].samples.len(), 2 * 2 * 4);
    }

    #[test]
    fn missing_asset_fails_closed() {
        let r = row("x", 2, 2);
        assert_eq!(
            assemble_layout_inputs(&r, &Provider { fail: true }, &[])
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_assets.missing"
        );
    }

    #[test]
    fn mismatched_shape_fails_closed() {
        // 冻结尺寸写成 3×2，provider 仍给 2×2 → 摘要相同但形状不符 → 拒。
        let mut r = row("x", 2, 2);
        r.assets[0].width = 3;
        assert_eq!(
            assemble_layout_inputs(&r, &Provider { fail: false }, &[])
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_assets.mismatch"
        );
    }

    #[test]
    fn mask_fields_require_foreground_node_and_correct_length() {
        let mut r = row("x", 2, 2);
        // 加一个前景节点（源框 node 2）。
        r.document.root.children.push(lumicraft_core::LayoutNode {
            node_id: 10,
            name: "前景".to_string(),
            kind: lumicraft_core::LayoutNodeKind::Foreground(lumicraft_core::ForegroundContent {
                source_frame_id: 2,
                binding: None,
                mask: lumicraft_core::LayoutMaskRef {
                    object_id: "o".to_string(),
                    content_id: "m".to_string(),
                    enabled: true,
                    inset: 0,
                    feather: 0,
                },
                framing: lumicraft_core::FrameFraming::default(),
                inner_pad_permille: 0,
                shadow: None,
            }),
            transform: lumicraft_core::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        let good = LayoutMaskField {
            node_id: 10,
            coverage: vec![0.5; 16],
        };
        let inputs = assemble_layout_inputs_with_masks(
            &r,
            &Provider { fail: false },
            &[],
            std::slice::from_ref(&good),
            16,
        )
        .unwrap();
        assert_eq!(inputs.masks.len(), 1);
        // 长度不符拒绝。
        let bad_len = LayoutMaskField {
            node_id: 10,
            coverage: vec![0.5; 4],
        };
        assert_eq!(
            assemble_layout_inputs_with_masks(&r, &Provider { fail: false }, &[], &[bad_len], 16)
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_assets.mask_length"
        );
        // 非前景节点拒绝。
        let bad_node = LayoutMaskField {
            node_id: 2,
            coverage: vec![0.5; 16],
        };
        assert_eq!(
            assemble_layout_inputs_with_masks(&r, &Provider { fail: false }, &[], &[bad_node], 16)
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_assets.mask_node"
        );
    }

    #[test]
    fn extra_raster_assets_are_shape_checked() {
        let r = row("x", 2, 2);
        let bad = LayoutNodeAsset {
            node_id: 3,
            width: 1,
            height: 1,
            samples: vec![0.0; 3], // 长度不足（应为 4）
        };
        assert_eq!(
            assemble_layout_inputs(&r, &Provider { fail: false }, &[bad])
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_assets.extra_shape"
        );
    }
}

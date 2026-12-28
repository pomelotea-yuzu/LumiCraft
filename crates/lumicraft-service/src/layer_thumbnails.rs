//! V4-18/3 · 图层行小图：内容缩略图与实际蒙版覆盖小图。
//!
//! 与主画布／出片共用同一份确认快照、素材装配与 Core 求值器：
//! 附加照片取已解码 `NodeAsset`，组取子树 `compose_tree_on_o_grid`，
//! 主图取已核对的原片缩略图，蒙版取 `NodeMask.coverage`。
//! 单节点失败只报该节点的错误与占位，不整体失败，也不拿空素材冒充内容。

use lumicraft_core::{
    Extent, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
    layer_composition_eval::compose_tree_on_o_grid,
};
use serde::{Deserialize, Serialize};

use crate::{EditorService, error::ServiceError};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerThumbRequest {
    pub activation: Option<u64>,
    pub revision: Option<u64>,
    pub nodes: Vec<u64>,
    #[serde(default)]
    pub size: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerThumb {
    pub id: u64,
    pub content_png_base64: Option<String>,
    pub mask_png_base64: Option<String>,
    pub error: Option<String>,
}

impl EditorService {
    /// 为可见行生成内容小图与实际蒙版覆盖小图。
    ///
    /// # Errors
    /// 激活代次或修订过期、无会话、快照或素材装配失败时返回稳定错误；
    /// 单个节点缺件或解码失败记在该行的 `error` 字段。
    #[allow(
        clippy::too_many_lines,
        reason = "逐节点只装载该行所需依赖并复用统一蒙版网格解析"
    )]
    pub fn layer_thumbnails(
        &self,
        req: &LayerThumbRequest,
    ) -> Result<Vec<LayerThumb>, ServiceError> {
        let (session_path, session_input, source_size) = {
            let state = crate::lock(&self.state)?;
            if req
                .activation
                .is_some_and(|expected| expected != state.activation_id)
            {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if req
                .revision
                .is_some_and(|expected| expected != ledger.revision())
            {
                return Err(ServiceError::Stale("revision"));
            }
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let size = session.source.effective_size;
            (session.path.clone(), session.input.clone(), size)
        };
        let size = req.size.unwrap_or(36).clamp(16, 64);
        let snapshot = self.snapshot_of_confirmed()?;
        let Some(tree) = snapshot
            .layer_composition
            .as_ref()
            .filter(|t| t.is_effective())
        else {
            return Ok(req
                .nodes
                .iter()
                .map(|&id| LayerThumb {
                    id,
                    content_png_base64: None,
                    mask_png_base64: None,
                    error: Some("layer_thumb.no_tree".to_string()),
                })
                .collect());
        };
        let source_hex = snapshot.source.as_hex().to_string();
        let geometry = snapshot.geometry(Extent::new(source_size.0, source_size.1))?;
        let output = geometry.output();
        let (ow, oh) = (output.width.max(1), output.height.max(1));
        let archive = self.archive_handle();
        let data_dir = archive
            .as_ref()
            .and_then(|archive| self.snapshot_data_root(archive));
        let provider = self
            .composition_provider
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        let mut out = Vec::with_capacity(req.nodes.len().min(64));
        for &id in req.nodes.iter().take(64) {
            let Some((node, owner)) = find_node_with_owner(&tree.root, id, None) else {
                out.push(LayerThumb {
                    id,
                    content_png_base64: None,
                    mask_png_base64: None,
                    error: Some("layer_thumb.node_missing".to_string()),
                });
                continue;
            };
            let mask_owner = if node.kind.is_effect() { owner } else { None };
            let mut mask_error = None;
            let mask_png = match crate::layer_tree::resolve_node_mask_coverage(
                node,
                mask_owner,
                archive.as_deref(),
                &source_hex,
                source_size,
                &geometry,
                ow,
                oh,
            ) {
                Ok(Some(coverage)) => encode_mask(&coverage, ow, oh, size).ok(),
                Ok(None) => None,
                Err(error) => {
                    mask_error = Some(error.reason().to_string());
                    None
                }
            };
            let empty_inputs = lumicraft_core::TreeInputs::default();
            // FIX10：本行装配出的素材租约持有到缩略图求值结束，再随节点结果释放。
            let mut holds: Vec<std::sync::Arc<crate::budget::BudgetLease>> = Vec::new();
            let (inputs, content_error) = match &node.kind {
                LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
                    if let Some(provider) = provider.as_ref() {
                        match crate::layer_tree::load_node_asset(
                            node.id,
                            asset,
                            provider,
                            archive.as_deref(),
                        ) {
                            Ok((asset, lease)) => {
                                if let Some(lease) = lease {
                                    holds.push(lease);
                                }
                                (
                                    lumicraft_core::TreeInputs {
                                        assets: vec![asset],
                                        fields: Vec::new(),
                                        masks: Vec::new(),
                                    },
                                    None,
                                )
                            }
                            Err(error) => (empty_inputs, Some(error.to_string())),
                        }
                    } else {
                        (
                            empty_inputs,
                            Some(
                                crate::error::ServiceError::Fault(
                                    "layer_tree.provider_unavailable",
                                )
                                .to_string(),
                            ),
                        )
                    }
                }
                LayerKind::Photo(PhotoSource::VersionSnapshot {
                    snapshot: reference,
                }) => {
                    let loaded = data_dir
                        .as_deref()
                        .ok_or_else(|| {
                            crate::error::ServiceError::Fault("layer_tree.data_root").to_string()
                        })
                        .and_then(|dir| {
                            crate::version_snapshot::load_version_snapshot(dir, reference)
                                .map_err(|error| error.to_string())
                        });
                    match loaded {
                        Ok(asset) => (
                            lumicraft_core::TreeInputs {
                                assets: vec![asset],
                                fields: Vec::new(),
                                masks: Vec::new(),
                            },
                            None,
                        ),
                        Err(error) => (empty_inputs, Some(error)),
                    }
                }
                LayerKind::Group => {
                    let sub_tree = group_thumb_tree(node, tree.version);
                    let mut sub_snapshot = snapshot.clone();
                    sub_snapshot.layer_composition = Some(sub_tree.clone());
                    match self.resolve_layer_tree_inputs_for_source(&sub_snapshot, source_size) {
                        Ok(resolved) => {
                            holds.extend(resolved.leases);
                            (resolved.inputs, None)
                        }
                        Err(error) => (empty_inputs, Some(error.to_string())),
                    }
                }
                _ => (empty_inputs, None),
            };
            let node_tree = if matches!(node.kind, LayerKind::Group) {
                group_thumb_tree(node, tree.version)
            } else {
                tree.clone()
            };
            let (content_png, content_error) = if let Some(error) = content_error {
                (None, Some(error))
            } else {
                match content_thumb(
                    node,
                    &inputs,
                    &node_tree,
                    ow,
                    oh,
                    size,
                    &session_path,
                    &session_input,
                ) {
                    Ok(png) => (Some(png), None),
                    Err(err) => (None, Some(err.to_string())),
                }
            };
            drop(holds);
            out.push(LayerThumb {
                id,
                content_png_base64: content_png,
                mask_png_base64: mask_png,
                error: content_error.or(mask_error),
            });
        }
        Ok(out)
    }
}

fn find_node_with_owner<'a>(
    node: &'a LayerNode,
    id: u64,
    owner: Option<&'a LayerNode>,
) -> Option<(&'a LayerNode, Option<&'a LayerNode>)> {
    if node.id == id {
        return Some((node, owner));
    }
    for child in &node.children {
        let next_owner = if node.kind == LayerKind::Root {
            None
        } else {
            Some(node)
        };
        if let Some(hit) = find_node_with_owner(child, id, next_owner) {
            return Some(hit);
        }
    }
    None
}

fn group_thumb_tree(node: &LayerNode, version: u32) -> LayerComposition {
    let mut sub = node.clone();
    sub.clip_to = None;
    sub.background_for = None;
    sub.transform = NodeTransform::default();
    for child in &mut sub.children {
        child.clip_to = None;
        child.background_for = None;
    }
    LayerComposition {
        version,
        enabled: true,
        template: String::new(),
        root: LayerNode {
            id: lumicraft_core::ROOT_NODE_ID,
            name: "缩略".to_string(),
            kind: LayerKind::Root,
            visible: true,
            locked: false,
            opacity: 100,
            blend: lumicraft_core::layer_composition::LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: vec![sub],
        },
    }
}

fn encode_png_base64(rgba: &[f32], size: u32) -> Result<String, ServiceError> {
    let mut pixels = Vec::with_capacity(rgba.len());
    let mut opaque = true;
    for at in (0..rgba.len() / 4).map(|i| i * 4) {
        let a = lumicraft_io::icc::encode_u8(rgba[at + 3]);
        if a != 255 {
            opaque = false;
        }
        pixels.extend_from_slice(&[
            lumicraft_io::icc::encode_u8(rgba[at]),
            lumicraft_io::icc::encode_u8(rgba[at + 1]),
            lumicraft_io::icc::encode_u8(rgba[at + 2]),
            a,
        ]);
    }
    let frame = lumicraft_io::Srgb8 {
        width: size,
        height: size,
        rgba: pixels,
        opaque,
    };
    Ok(crate::preset::base64(
        &lumicraft_io::encode_png(&frame).map_err(ServiceError::Io)?,
    ))
}

/// 面积平均降采样一组线性 RGBA 场到 size×size。
fn downsample(samples: &[f32], width: u32, height: u32, size: u32) -> Vec<f32> {
    let mut out = vec![0.0f32; size as usize * size as usize * 4];
    if width == 0 || height == 0 || samples.len() < width as usize * height as usize * 4 {
        return out;
    }
    for y in 0..size {
        let y0 =
            u32::try_from(u64::from(y) * u64::from(height) / u64::from(size)).unwrap_or(height);
        let y1 = u32::try_from(
            ((u64::from(y) + 1) * u64::from(height) / u64::from(size)).max(u64::from(y0) + 1),
        )
        .unwrap_or(height)
        .min(height);
        for x in 0..size {
            let x0 =
                u32::try_from(u64::from(x) * u64::from(width) / u64::from(size)).unwrap_or(width);
            let x1 = u32::try_from(
                ((u64::from(x) + 1) * u64::from(width) / u64::from(size)).max(u64::from(x0) + 1),
            )
            .unwrap_or(width)
            .min(width);
            let mut sum = [0.0f32; 4];
            let mut count = 0.0f32;
            for yy in y0..y1.min(height) {
                for xx in x0..x1.min(width) {
                    let at = (yy as usize * width as usize + xx as usize) * 4;
                    for c in 0..4 {
                        sum[c] += samples[at + c];
                    }
                    count += 1.0;
                }
            }
            let dst = (y as usize * size as usize + x as usize) * 4;
            if count > 0.0 {
                for c in 0..4 {
                    out[dst + c] = sum[c] / count;
                }
            }
        }
    }
    out
}

fn encode_mask(coverage: &[f32], ow: u32, oh: u32, size: u32) -> Result<String, ServiceError> {
    let scalar: Vec<f32> = coverage
        .iter()
        .flat_map(|&w| [1.0f32, 1.0, 1.0, w.clamp(0.0, 1.0)])
        .collect();
    encode_png_base64(&downsample(&scalar, ow, oh, size), size)
}

#[allow(clippy::too_many_arguments)]
fn content_thumb(
    node: &LayerNode,
    inputs: &lumicraft_core::TreeInputs,
    tree: &LayerComposition,
    ow: u32,
    oh: u32,
    size: u32,
    session_path: &std::path::Path,
    session_input: &lumicraft_io::ReadOnlyInput,
) -> Result<String, ServiceError> {
    match &node.kind {
        LayerKind::Solid(solid) => {
            let rgba: Vec<f32> = solid
                .color
                .iter()
                .copied()
                .chain(std::iter::once(1.0f32))
                .cycle()
                .take(size as usize * size as usize * 4)
                .collect();
            encode_png_base64(&rgba, size)
        }
        LayerKind::Photo(PhotoSource::CurrentPhoto { .. }) => {
            let verified = lumicraft_io::VerifiedBytes::establish(session_input.clone());
            let png = lumicraft_io::thumbnail_png_from_verified(&verified, session_path)
                .map_err(|_| ServiceError::Fault("layer_thumb.source_decode"))?;
            Ok(crate::preset::base64(&png))
        }
        LayerKind::Photo(
            PhotoSource::ManagedImage { .. } | PhotoSource::VersionSnapshot { .. },
        ) => {
            let asset = inputs
                .assets
                .iter()
                .find(|a| a.node_id == node.id)
                .ok_or(ServiceError::Fault("layer_thumb.asset_missing"))?;
            encode_png_base64(
                &downsample(&asset.samples, asset.width, asset.height, size),
                size,
            )
        }
        LayerKind::Group => {
            let sub_tree = group_thumb_tree(node, tree.version);
            let mut frame = vec![0.0f32; ow as usize * oh as usize * 4];
            compose_tree_on_o_grid(&mut frame, ow, oh, &sub_tree, inputs)
                .map_err(|_| ServiceError::Fault("layer_thumb.eval"))?;
            encode_png_base64(&downsample(&frame, ow, oh, size), size)
        }
        LayerKind::Adjustment(_) | LayerKind::Repair(_) => {
            // 效果行使用可识别图样，不把未求值的效果冒充成片。
            let rgba: Vec<f32> = (0..size as usize * size as usize)
                .flat_map(|_| [0.42f32, 0.46, 0.52, 1.0])
                .collect();
            encode_png_base64(&rgba, size)
        }
        LayerKind::Root => Err(ServiceError::Fault("layer_thumb.root")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::{
        LayerBlendMode, LayerKind, LayerNode, NodeTransform, TreeInputs,
        layer_composition_eval::NodeAsset,
    };

    #[test]
    fn downsample_keeps_average_and_alpha() {
        let samples = vec![1.0, 0.0, 0.0, 0.5, 0.0, 0.0, 1.0, 1.0];
        let out = downsample(&samples, 2, 1, 1);
        assert!((out[0] - 0.5).abs() < 1e-6);
        assert!((out[2] - 0.5).abs() < 1e-6);
        assert!((out[3] - 0.75).abs() < 1e-6);
    }

    #[test]
    fn mask_thumb_encodes_coverage() {
        let png = encode_mask(&[0.0, 1.0, 0.5, 1.0], 2, 1, 2).expect("encode");
        assert!(png.starts_with("iVBOR"));
    }

    #[test]
    fn content_thumb_for_solid_and_asset() {
        let solid = LayerNode {
            id: 2,
            name: "纯色".to_string(),
            kind: LayerKind::Solid(lumicraft_core::SolidColor {
                color: [1.0, 0.0, 0.0],
                interpretation: 1,
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        };
        let tree = LayerComposition {
            version: 1,
            enabled: true,
            template: String::new(),
            root: LayerNode {
                id: 1,
                name: "根".to_string(),
                kind: LayerKind::Root,
                visible: true,
                locked: false,
                opacity: 100,
                blend: LayerBlendMode::Normal,
                transform: NodeTransform::default(),
                mask: None,
                shadow: None,
                stroke: None,
                clip_to: None,
                background_for: None,
                children: vec![solid.clone()],
            },
        };
        let inputs = TreeInputs {
            assets: vec![NodeAsset {
                node_id: 3,
                width: 2,
                height: 1,
                samples: vec![1.0; 8],
            }],
            fields: Vec::new(),
            masks: Vec::new(),
        };
        let png = content_thumb(
            &solid,
            &inputs,
            &tree,
            2,
            1,
            2,
            std::path::Path::new("x"),
            &lumicraft_io::ReadOnlyInput::from_bytes(vec![]),
        )
        .expect("solid");
        assert!(png.starts_with("iVBOR"));
    }
}

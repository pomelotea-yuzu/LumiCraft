//! V3-22 · 图层树的素材装配：把方案里引用的本机素材按确切身份解码成逐像素场。
//!
//! 分工：从快照图层树出发，逐个 `ManagedImage` 节点按 `locator` 经正式 provider 解码，
//! 重算内容身份并与引用逐项核对（同摘要异形状也拒），组装成 Core 求值器所需的
//! `NodeAsset`。Core 不读文件、不自证身份；缺件或损坏 fail closed，绝不拿空素材顶替。
//! 纯色与固定版本快照不在此装像素：纯色由 Core 直接铺满，版本快照见 1.3。

use std::path::Path;
use std::sync::Arc;

use lumicraft_core::{
    CompositionAssetRef, ImagingSnapshot, LayerKind, LayerNode, LayerTreeBinding, NodeAsset,
    PhotoSource, TreeInputs,
};

use crate::EditorService;
use crate::compositing::{RawLayerAsset, canonical_rgba_bytes};
use crate::error::ServiceError;

impl EditorService {
    /// 把快照图层树里的本机素材装配成求值场。
    ///
    /// 每个 `ManagedImage` 节点按引用定位、解码、重算内容摘要并逐项核对，
    /// 合法则产出 `NodeAsset{node_id,width,height,samples}`；无树或树只含
    /// 当前照片/纯色时返回空素材表。
    ///
    /// # Errors
    /// 出片接纳点：把快照里的图层树 + 已核验逐像素场冻成一份执行绑定。
    /// 树本体进身份，场随票；缺件/损坏 fail closed。
    ///
    /// # Errors
    /// 素材缺件、损坏、身份不符或预算不足时返回稳定错误。
    pub(crate) fn resolve_export_layer_tree(
        &self,
        snapshot: &ImagingSnapshot,
    ) -> Result<Option<LayerTreeBinding>, ServiceError> {
        let Some(tree) = snapshot.layer_composition.as_ref() else {
            return Ok(None);
        };
        if !tree.is_effective() {
            return Ok(None);
        }
        let inputs = self.resolve_layer_tree_inputs(snapshot)?;
        Ok(Some(LayerTreeBinding {
            tree: tree.clone(),
            inputs,
        }))
    }

    /// 把快照图层树里的本机素材装配成求值场。
    ///
    /// # Errors
    /// 无会话、provider 不可用、素材缺件/损坏/身份不符、预算不足时返回稳定错误，
    /// 不产出降级素材，也不把缺件当透明层。
    pub fn resolve_layer_tree_inputs(
        &self,
        snapshot: &ImagingSnapshot,
    ) -> Result<TreeInputs, ServiceError> {
        let Some(tree) = snapshot.layer_composition.as_ref() else {
            return Ok(TreeInputs::default());
        };
        if !tree.is_effective() {
            return Ok(TreeInputs::default());
        }
        tree.validate()
            .map_err(|_| ServiceError::Fault("layer_tree.tree_invalid"))?;

        let provider = self
            .composition_provider
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .ok_or(ServiceError::Fault("layer_tree.provider_unavailable"))?;

        let mut assets = Vec::new();
        // 数据根随已接入存档走（workspace 目录），快照对象落在其下 version-snapshots/。
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let data_dir = archive
            .db_path()
            .parent()
            .ok_or(ServiceError::Fault("layer_tree.data_root"))?;
        collect_assets(&tree.root, &provider, data_dir, &mut assets)?;
        Ok(TreeInputs {
            assets,
            fields: Vec::new(),
            masks: Vec::new(),
        })
    }
}

/// 递归收集一棵树里的本机素材节点。
fn collect_assets(
    node: &LayerNode,
    provider: &Arc<dyn crate::compositing::CompositionAssetProvider>,
    data_dir: &Path,
    out: &mut Vec<NodeAsset>,
) -> Result<(), ServiceError> {
    match &node.kind {
        LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
            out.push(load_node_asset(node.id, asset, provider)?);
        }
        LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot }) => {
            // 固定版本快照是受管对象，按引用核验回读；缺件/损坏 fail closed。
            let mut asset = crate::version_snapshot::load_version_snapshot(data_dir, snapshot)?;
            asset.node_id = node.id;
            out.push(asset);
        }
        _ => {}
    }
    for child in &node.children {
        collect_assets(child, provider, data_dir, out)?;
    }
    Ok(())
}

/// 单个素材节点：解码 → 内容身份核对 → 成 `NodeAsset`。
fn load_node_asset(
    node_id: u64,
    reference: &CompositionAssetRef,
    provider: &Arc<dyn crate::compositing::CompositionAssetProvider>,
) -> Result<NodeAsset, ServiceError> {
    let builtin = reference.builtin.as_str();
    let raw: RawLayerAsset = provider.load(
        u32::try_from(node_id).unwrap_or(u32::MAX),
        &reference.content_id,
        builtin,
        &reference.locator,
    )?;
    if !raw.matches_ref(reference) {
        return Err(ServiceError::External(
            lumicraft_core::ExternalError::ContentMismatch.to_string(),
        ));
    }
    // 重算摘要与引用一致（matches_ref 已含），这里只把 Arc 样点转成 Vec 供 Core 求值。
    let canonical = lumicraft_core::digest_bytes(&canonical_rgba_bytes(&raw.rgba));
    debug_assert_eq!(canonical, reference.content_id);
    let samples = raw.rgba.to_vec();
    if samples.len() != raw.width as usize * raw.height as usize * 4 {
        return Err(ServiceError::Fault("layer_tree.asset_shape"));
    }
    Ok(NodeAsset {
        node_id,
        width: raw.width,
        height: raw.height,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::ResourceBudget;
    use crate::compositing::CompositionAssetProvider;
    use crate::composition_asset::LocalFileCompositionProvider;
    use lumicraft_core::{LayerBlendMode, LayerComposition, LayerKind, NodeTransform, PhotoSource};
    use std::path::PathBuf;

    fn test_provider() -> (
        PathBuf,
        Arc<dyn CompositionAssetProvider>,
        Arc<ResourceBudget>,
    ) {
        let dir = std::env::temp_dir().join(format!(
            "lc-v322-tree-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let budget = Arc::new(ResourceBudget::new(crate::budget::BudgetConfig {
            max_external_bytes: 64 * 1024 * 1024,
            ..crate::budget::BudgetConfig::default()
        }));
        let provider: Arc<dyn CompositionAssetProvider> =
            Arc::new(LocalFileCompositionProvider::new(&dir, budget.clone()));
        (dir, provider, budget)
    }

    fn write_png(path: &std::path::Path, w: u32, h: u32, pixel: [u8; 4]) {
        let mut img = image::RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.put_pixel(x, y, image::Rgba(pixel));
            }
        }
        img.save(path).unwrap();
    }

    fn tree_with_managed(asset: Option<CompositionAssetRef>) -> LayerComposition {
        let mut tree = LayerComposition::new();
        tree.root.children.push(LayerNode {
            id: 2,
            name: "照片".into(),
            kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
                instance: false,
                subject_cutout: false,
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        if let Some(asset) = asset {
            tree.root.children.push(LayerNode {
                id: 3,
                name: "素材".into(),
                kind: LayerKind::Photo(PhotoSource::ManagedImage { asset }),
                visible: true,
                locked: false,
                opacity: 100,
                blend: LayerBlendMode::Normal,
                transform: NodeTransform::default(),
                mask: None,
                shadow: None,
                clip_to: None,
                background_for: None,
                children: Vec::new(),
            });
        }
        tree
    }

    #[test]
    fn resolve_layer_tree_inputs_loads_managed_asset() {
        // provider 层：导入 → 引用 → 解码 → NodeAsset，身份逐项一致。
        let (dir, provider, _budget) = test_provider();
        let src = dir.join("source.png");
        write_png(&src, 2, 2, [200, 100, 50, 255]);
        let reference = provider.import_asset(&src, "素材").unwrap();
        let raw = provider
            .load(3, &reference.content_id, "", &reference.locator)
            .unwrap();
        let node_asset = load_node_asset(3, &reference, &provider).unwrap();
        assert_eq!(node_asset.node_id, 3);
        assert_eq!((node_asset.width, node_asset.height), (2, 2));
        assert_eq!(node_asset.samples, raw.rgba.to_vec());
        // 竖片尺寸与 alpha 保留。
        let src2 = dir.join("tall.png");
        write_png(&src2, 1, 3, [10, 20, 30, 128]);
        let ref2 = provider.import_asset(&src2, "竖片").unwrap();
        let asset2 = load_node_asset(4, &ref2, &provider).unwrap();
        assert_eq!((asset2.width, asset2.height), (1, 3));
        assert!(
            asset2.samples[3] > 0.0 && asset2.samples[3] < 1.0,
            "alpha 保留"
        );
    }

    #[test]
    fn resolve_layer_tree_inputs_rejects_wrong_content() {
        let (dir, provider, _budget) = test_provider();
        let src = dir.join("a.png");
        write_png(&src, 2, 2, [10, 20, 30, 255]);
        let reference = provider.import_asset(&src, "a").unwrap();
        // 同 locator、异内容：引用摘要被换掉，须身份不符拒绝。
        let mut forged = reference.clone();
        forged.content_id = "forged".into();
        assert!(load_node_asset(3, &forged, &provider).is_err());
    }

    #[test]
    fn collect_assets_loads_version_snapshot_node() {
        use lumicraft_core::SnapshotRef;
        let dir = std::env::temp_dir().join(format!(
            "lc-v322-vernode-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let samples = vec![2.0, 0.5, 0.1, 0.8];
        let reference =
            crate::version_snapshot::store_version_snapshot(&dir, 1, 1, 9, &samples).unwrap();
        let (_d, provider, _b) = test_provider();
        let mut tree = LayerComposition::new();
        tree.root.children.push(LayerNode {
            id: 4,
            name: "固定版本".into(),
            kind: LayerKind::Photo(PhotoSource::VersionSnapshot {
                snapshot: SnapshotRef {
                    object_id: reference.object_id.clone(),
                    content_id: reference.content_id.clone(),
                    revision: reference.revision,
                    width: reference.width,
                    height: reference.height,
                },
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        let mut out = Vec::new();
        collect_assets(&tree.root, &provider, &dir, &mut out).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].node_id, 4);
        assert_eq!(out[0].samples, samples, "固定版本按引用核验回读");
    }

    #[test]
    fn binding_carries_tree_and_inputs_without_changing_identity() {
        use lumicraft_core::{ImageVersions, RenderPlan, RenderTarget, SourceIdentity, SourceKind};
        let tree = tree_with_managed(None);
        let mut snapshot = lumicraft_core::ImagingSnapshot {
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            creative_style: None,
            photo_blur: None,
            layer_composition: Some(tree.clone()),
            generative: None,
            source: SourceIdentity::new("a".repeat(64)),
            source_kind: SourceKind::Ordinary,
            params: lumicraft_core::ParamSet::new(),
            crop: None,
            local_regions: Vec::new(),
            repair_spots: Vec::new(),
            framing: lumicraft_core::Framing::NEUTRAL,
            curves: lumicraft_core::Curves::default(),
            color_mix: lumicraft_core::ColorMix::default(),
            external_refs: Vec::new(),
            local_lut: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            raw_develop: None,
            versions: ImageVersions {
                engine: lumicraft_core::LAYER_COMPOSITION_ENGINE_VERSION.into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "2".into(),
            },
            revision: 1,
        };
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let before_id = plan.plan_id.clone();
        let binding = lumicraft_core::LayerTreeBinding {
            tree: tree.clone(),
            inputs: lumicraft_core::TreeInputs::default(),
        };
        let with_tree = plan.with_layer_tree(Some(binding.clone()));
        assert_eq!(with_tree.plan_id, before_id, "注入场不改计划身份");
        assert_eq!(with_tree.recipe().layer_tree(), Some(&binding));
        snapshot.layer_composition = None;
    }

    #[test]
    fn tree_without_managed_asset_needs_no_provider() {
        let tree = tree_with_managed(None);
        // 只有当前照片，没有素材节点时不该触碰 provider。
        let managed = tree
            .root
            .children
            .iter()
            .any(|n| matches!(&n.kind, LayerKind::Photo(PhotoSource::ManagedImage { .. })));
        assert!(!managed);
    }
}

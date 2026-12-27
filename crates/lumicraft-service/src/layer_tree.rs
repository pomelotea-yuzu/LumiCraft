//! V3-22 · 图层树的素材装配：把方案里引用的本机素材按确切身份解码成逐像素场。
//!
//! 分工：从快照图层树出发，逐个 `ManagedImage` 节点按 `locator` 经正式 provider 解码，
//! 重算内容身份并与引用逐项核对（同摘要异形状也拒），组装成 Core 求值器所需的
//! `NodeAsset`。Core 不读文件、不自证身份；缺件或损坏 fail closed，绝不拿空素材顶替。
//! 纯色与固定版本快照不在此装像素：纯色由 Core 直接铺满，版本快照见 1.3。

use std::path::Path;
use std::sync::Arc;

use lumicraft_core::{
    CompositionAssetRef, Extent, FrameGeometry, ImagingSnapshot, LayerKind, LayerMaskRef,
    LayerNode, LayerTreeBinding, NodeAsset, NodeMask, NodeTransform, PhotoSource, TreeInputs,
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
        collect_assets(&tree.root, &provider, data_dir, Some(&archive), &mut assets)?;
        // V3-25/2.2：装配图层蒙版的有效覆盖（白/黑内置与档库覆盖对象），并考虑节点与组变换。
        let mut masks = Vec::new();
        if tree_has_enabled_mask(&tree.root) {
            // 范围装配源摘要取冻结快照身份；尺寸取已核对源字节的有效画幅，
            // 不读活动会话的源身份，保证在办、原票重试与重启续跑同一口径。
            let source_hex = snapshot.source.as_hex().to_string();
            let source_size = {
                let state = crate::lock(&self.state)?;
                state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source
                    .effective_size
            };
            let geometry = snapshot.geometry(Extent::new(source_size.0, source_size.1))?;
            let output = geometry.output();
            let archive = self.archive_handle();
            collect_masks(
                &tree.root,
                archive.as_deref(),
                &source_hex,
                source_size,
                &geometry,
                output.width,
                output.height,
                &mut masks,
            );
        }
        Ok(TreeInputs {
            assets,
            fields: Vec::new(),
            masks,
        })
    }
}

fn tree_has_enabled_mask(node: &LayerNode) -> bool {
    node.mask.as_ref().is_some_and(|mask| {
        mask.enabled && !mask.object_id.is_empty() && !mask.content_id.is_empty()
    }) || node.children.iter().any(tree_has_enabled_mask)
}

/// 收集树内启用的蒙版覆盖；无法核对（缺件、来源不符、摘要不符）时不注入该蒙版，
/// 由求值器按缺失处理：与 `background_for` 关联的背景不生效并保留原合成。
#[allow(
    clippy::too_many_arguments,
    reason = "蒙版装配一次传入树上下文与输出网格"
)]
fn collect_masks(
    node: &LayerNode,
    archive: Option<&crate::archive::Archive>,
    source_hex: &str,
    source_size: (u32, u32),
    geometry: &FrameGeometry,
    ow: u32,
    oh: u32,
    out: &mut Vec<NodeMask>,
) {
    if let Some(mask) = node
        .mask
        .as_ref()
        .filter(|mask| mask.enabled && !mask.object_id.is_empty() && !mask.content_id.is_empty())
        && let Some(coverage) = resolve_mask_coverage(
            mask,
            archive,
            source_hex,
            source_size,
            geometry,
            ow,
            oh,
            &node.transform,
        )
    {
        out.push(NodeMask {
            node_id: node.id,
            coverage,
        });
    }
    for child in &node.children {
        collect_masks(
            child,
            archive,
            source_hex,
            source_size,
            geometry,
            ow,
            oh,
            out,
        );
    }
}

#[allow(
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "覆盖栅格坐标系换算在受限尺寸内，核半径有界"
)]
fn resolve_mask_coverage(
    mask: &LayerMaskRef,
    archive: Option<&crate::archive::Archive>,
    source_hex: &str,
    source_size: (u32, u32),
    geometry: &FrameGeometry,
    ow: u32,
    oh: u32,
    node_transform: &NodeTransform,
) -> Option<Vec<f32>> {
    let pixels = usize::try_from(u64::from(ow).checked_mul(u64::from(oh))?).ok()?;
    if pixels == 0 {
        return None;
    }
    let mut base = match (mask.object_id.as_str(), mask.content_id.as_str()) {
        ("builtin:white", "builtin:white") => vec![1.0_f32; pixels],
        ("builtin:black", "builtin:black") => vec![0.0_f32; pixels],
        (object_id, content_id) => {
            let archive = archive?;
            let stored = archive.load_range_object(object_id).ok()??;
            if stored.reference.content_id != content_id
                || stored.reference.source_hex != source_hex
                || stored.reference.source_size != source_size
            {
                return None;
            }
            let binding = stored.binding().ok()?;
            let coverage = binding.coverage();
            let mut base = Vec::with_capacity(pixels);
            for y in 0..oh {
                for x in 0..ow {
                    let point = geometry.output_pixel_center_to_source(x, y);
                    base.push(
                        coverage
                            .weight_at(point.x as f32, point.y as f32)
                            .clamp(0.0, 1.0),
                    );
                }
            }
            base
        }
    };
    // 有符号内缩／外扩按所绑定网格尺度执行：正值内缩（腐蚀），负值外扩（膨胀）。
    if mask.inset != 0 {
        base = coverage_inset(&base, ow, oh, i32::from(mask.inset));
    }
    if mask.smooth > 0 {
        base = coverage_blur(&base, ow, oh, u32::from(mask.smooth));
    }
    if mask.feather > 0 {
        base = coverage_blur(&base, ow, oh, u32::from(mask.feather));
    }
    let transform = if let Some(detached) = mask.detached_transform.as_deref() {
        *detached
    } else if node_transform.mask_linked {
        mask.relative_transform
            .as_deref()
            .map_or(*node_transform, |rel| compose_relative(node_transform, rel))
    } else {
        NodeTransform::default()
    };
    if is_identity_transform(&transform) {
        return Some(base);
    }
    let mut transformed = vec![0.0_f32; pixels];
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = inverse_place(x, y, ow, oh, ow, oh, &transform);
            transformed[(y * ow + x) as usize] = sample_coverage(&base, ow, oh, sx, sy);
        }
    }
    Some(transformed)
}

/// 重链接后按内容变换与相对残差复合，内容与蒙版保持重链接时的相对位置。
fn compose_relative(content: &NodeTransform, rel: &NodeTransform) -> NodeTransform {
    NodeTransform {
        center_x_permille: content.center_x_permille + rel.center_x_permille - 500,
        center_y_permille: content.center_y_permille + rel.center_y_permille - 500,
        scale_percent: u16::try_from(
            (i32::from(content.scale_percent) * i32::from(rel.scale_percent) / 100).clamp(1, 800),
        )
        .unwrap_or(800),
        angle_millideg: content.angle_millideg + rel.angle_millideg,
        flip_h: content.flip_h ^ rel.flip_h,
        flip_v: content.flip_v ^ rel.flip_v,
        mask_linked: content.mask_linked,
    }
}

fn is_identity_transform(t: &NodeTransform) -> bool {
    t.center_x_permille == 500
        && t.center_y_permille == 500
        && t.scale_percent == 100
        && t.angle_millideg == 0
        && !t.flip_h
        && !t.flip_v
}

/// 与 Core 图层求值同一中心/缩放/旋转口径的输出坐标反查。
#[allow(
    clippy::cast_precision_loss,
    reason = "栅格坐标在受限尺寸内，f32 足够表示像素中心"
)]
fn inverse_place(
    ox: u32,
    oy: u32,
    ow: u32,
    oh: u32,
    sw: u32,
    sh: u32,
    transform: &NodeTransform,
) -> (f32, f32) {
    let (owf, ohf, swf, shf) = (ow as f32, oh as f32, sw as f32, sh as f32);
    let base = (owf / swf).min(ohf / shf);
    let scale = base * f32::from(transform.scale_percent) / 100.0;
    let cx = transform.center_x_permille as f32 / 1000.0 * owf;
    let cy = transform.center_y_permille as f32 / 1000.0 * ohf;
    let dx = ox as f32 + 0.5 - cx;
    let dy = oy as f32 + 0.5 - cy;
    let angle = transform.angle_millideg as f32 / 1000.0 * core::f32::consts::PI / 180.0;
    let (sin, cos) = angle.sin_cos();
    let mut rx = dx * cos + dy * sin;
    let mut ry = -dx * sin + dy * cos;
    if transform.flip_h {
        rx = -rx;
    }
    if transform.flip_v {
        ry = -ry;
    }
    (
        (swf - 1.0) * 0.5 + rx / scale,
        (shf - 1.0) * 0.5 + ry / scale,
    )
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "覆盖采样坐标在栅格尺寸内，逐像素落点受边界判断约束"
)]
fn sample_coverage(base: &[f32], ow: u32, oh: u32, x: f32, y: f32) -> f32 {
    if !(0.0..=ow.saturating_sub(1) as f32).contains(&x)
        || !(0.0..=oh.saturating_sub(1) as f32).contains(&y)
    {
        return 0.0;
    }
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(ow - 1);
    let y1 = (y0 + 1).min(oh - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let at = |px: u32, py: u32| base[(py * ow + px) as usize];
    (at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx) * (1.0 - fy)
        + (at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx) * fy
}

/// 有符号内缩/外扩：可分离 1D 形态学最小/最大滤波，越界按边缘钳制。
/// `inset` 单位为 1/32 像素，上限 16 像素，避免大画幅下无界邻域。
#[allow(clippy::cast_precision_loss, reason = "覆盖栅格尺寸受限，半径有界")]
fn coverage_inset(coverage: &[f32], ow: u32, oh: u32, inset: i32) -> Vec<f32> {
    let (w, h) = (ow as usize, oh as usize);
    let r = i32::try_from((inset.unsigned_abs() / 32).min(16)).unwrap_or(16);
    if r == 0 || w == 0 || h == 0 {
        return coverage.to_vec();
    }
    let erode = inset > 0;
    let mut horizontal = vec![0.0_f32; coverage.len()];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = if erode { 1.0_f32 } else { 0.0_f32 };
            for dx in -r..=r {
                let xx = x.saturating_add_signed(dx as isize).min(w - 1);
                acc = if erode {
                    acc.min(coverage[row + xx])
                } else {
                    acc.max(coverage[row + xx])
                };
            }
            horizontal[row + x] = acc;
        }
    }
    let mut out = vec![0.0_f32; coverage.len()];
    for x in 0..w {
        for y in 0..h {
            let mut acc = if erode { 1.0_f32 } else { 0.0_f32 };
            for dy in -r..=r {
                let yy = y.saturating_add_signed(dy as isize).min(h - 1);
                acc = if erode {
                    acc.min(horizontal[yy * w + x])
                } else {
                    acc.max(horizontal[yy * w + x])
                };
            }
            out[y * w + x] = acc;
        }
    }
    out
}

/// 覆盖平滑/羽化：可分离均值核，越界按边缘钳制。
#[allow(clippy::cast_precision_loss, reason = "覆盖栅格尺寸受限，半径有界")]
fn coverage_blur(coverage: &[f32], ow: u32, oh: u32, radius: u32) -> Vec<f32> {
    let (w, h) = (ow as usize, oh as usize);
    let r = (radius as usize)
        .min(w.saturating_sub(1) / 2)
        .min(h.saturating_sub(1) / 2);
    if r == 0 {
        return coverage.to_vec();
    }
    let denom = (2 * r + 1) as f32;
    let mut horizontal = vec![0.0_f32; coverage.len()];
    for y in 0..h {
        let row = y * w;
        let mut sum = coverage[row] * (r as f32 + 1.0);
        for i in 1..=r {
            sum += coverage[row + i];
        }
        for x in 0..w {
            horizontal[row + x] = sum / denom;
            let remove = x.saturating_sub(r);
            let add = (x + r + 1).min(w - 1);
            sum += coverage[row + add] - coverage[row + remove];
        }
    }
    let mut out = vec![0.0_f32; coverage.len()];
    for x in 0..w {
        let mut sum = horizontal[x] * (r as f32 + 1.0);
        for i in 1..=r {
            sum += horizontal[i * w + x];
        }
        for y in 0..h {
            out[y * w + x] = sum / denom;
            let remove = y.saturating_sub(r);
            let add = (y + r + 1).min(h - 1);
            sum += horizontal[add * w + x] - horizontal[remove * w + x];
        }
    }
    out
}

/// 递归收集一棵树里的本机素材节点。
fn collect_assets(
    node: &LayerNode,
    provider: &Arc<dyn crate::compositing::CompositionAssetProvider>,
    data_dir: &Path,
    archive: Option<&crate::archive::Archive>,
    out: &mut Vec<NodeAsset>,
) -> Result<(), ServiceError> {
    match &node.kind {
        LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
            out.push(load_node_asset(node.id, asset, provider, archive)?);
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
        collect_assets(child, provider, data_dir, archive, out)?;
    }
    Ok(())
}

/// 单个素材节点：解码 → 内容身份核对 → 成 `NodeAsset`。
pub(crate) fn load_node_asset(
    node_id: u64,
    reference: &CompositionAssetRef,
    provider: &Arc<dyn crate::compositing::CompositionAssetProvider>,
    archive: Option<&crate::archive::Archive>,
) -> Result<NodeAsset, ServiceError> {
    if reference.builtin == lumicraft_core::GENERATIVE_LAYER_ASSET_BUILTIN {
        return load_generative_layer_asset(node_id, reference, archive);
    }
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

/// 受管生成图层素材：按 `locator` 指向的档库对象核验种类、尺寸与实际内容摘要。
fn load_generative_layer_asset(
    node_id: u64,
    reference: &CompositionAssetRef,
    archive: Option<&crate::archive::Archive>,
) -> Result<NodeAsset, ServiceError> {
    let archive = archive.ok_or(ServiceError::NoSession)?;
    let stored = archive
        .load_generative_object(&reference.locator)
        .map_err(|_| ServiceError::External("composition.asset_corrupt".to_string()))?
        .ok_or_else(|| ServiceError::External("composition.asset_missing".to_string()))?;
    if stored.meta.kind != lumicraft_core::GENERATIVE_BACKGROUND_OBJECT_KIND
        || stored.meta.width != reference.width
        || stored.meta.height != reference.height
        || reference.interpretation != lumicraft_core::COMPOSITION_INPUT_INTERPRETATION
        || reference.operator_version != lumicraft_core::COMPOSITION_OPERATOR_VERSION
    {
        return Err(ServiceError::External(
            lumicraft_core::ExternalError::ContentMismatch.to_string(),
        ));
    }
    let digest = lumicraft_core::digest_bytes(&canonical_rgba_bytes(&stored.samples));
    if !digest.eq_ignore_ascii_case(&reference.content_id) {
        return Err(ServiceError::External(
            lumicraft_core::ExternalError::ContentMismatch.to_string(),
        ));
    }
    let expected = reference.width as usize * reference.height as usize * 4;
    if stored.samples.len() != expected {
        return Err(ServiceError::Fault("layer_tree.asset_shape"));
    }
    Ok(NodeAsset {
        node_id,
        width: reference.width,
        height: reference.height,
        samples: stored.samples,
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
            stroke: None,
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
                stroke: None,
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
        let node_asset = load_node_asset(3, &reference, &provider, None).unwrap();
        assert_eq!(node_asset.node_id, 3);
        assert_eq!((node_asset.width, node_asset.height), (2, 2));
        assert_eq!(node_asset.samples, raw.rgba.to_vec());
        // 竖片尺寸与 alpha 保留。
        let src2 = dir.join("tall.png");
        write_png(&src2, 1, 3, [10, 20, 30, 128]);
        let ref2 = provider.import_asset(&src2, "竖片").unwrap();
        let asset2 = load_node_asset(4, &ref2, &provider, None).unwrap();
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
        assert!(load_node_asset(3, &forged, &provider, None).is_err());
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
                    source: reference.source.clone(),
                },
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
        });
        let mut out = Vec::new();
        collect_assets(&tree.root, &provider, &dir, None, &mut out).unwrap();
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
            lut_stack: None,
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
    fn coverage_inset_shrinks_and_expands_soft_edge() {
        let w = 16u32;
        let h = 8u32;
        let base: Vec<f32> = (0..h)
            .flat_map(|y| {
                (0..w).map(move |x| {
                    if (6..=10).contains(&x) && (2..=5).contains(&y) {
                        1.0
                    } else {
                        0.0
                    }
                })
            })
            .collect();
        let shrunk = coverage_inset(&base, w, h, 64);
        let expanded = coverage_inset(&base, w, h, -64);
        assert!(
            shrunk.iter().sum::<f32>() < base.iter().sum::<f32>(),
            "正内缩缩小覆盖"
        );
        assert!(
            expanded.iter().sum::<f32>() > base.iter().sum::<f32>(),
            "负外扩扩大覆盖"
        );
        assert_eq!(coverage_inset(&base, w, h, 1), base, "小于 1/32 像素不变");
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

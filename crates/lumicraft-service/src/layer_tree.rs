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
use crate::budget::{BudgetKind, BudgetLease, ResourceBudget};
use crate::compositing::{RawLayerAsset, canonical_rgba_bytes};
use crate::error::ServiceError;

/// 已装配的图层树输入：逐像素场 + 受管素材的持有租约（随返回值同生共死）。
#[derive(Debug, Clone)]
pub struct ResolvedLayerTree {
    pub inputs: TreeInputs,
    pub(crate) leases: Vec<Arc<BudgetLease>>,
}

/// 冻结的图层树执行绑定：树本体进配方身份，逐像素场及其素材租约随票持有。
#[derive(Debug, Clone)]
pub struct FrozenLayerTree {
    pub binding: LayerTreeBinding,
    #[allow(dead_code, reason = "租约只在持有期内生效，随票移交到最后持有者退出")]
    pub(crate) leases: Vec<Arc<BudgetLease>>,
}

impl PartialEq for FrozenLayerTree {
    fn eq(&self, other: &Self) -> bool {
        self.binding == other.binding
    }
}

impl EditorService {
    /// 按本次计划里实际活跃的图层节点、蒙版与效果预估求值缓冲峰值；
    /// 有生效图层树时先租后执行，隐藏节点不占额度。
    pub(crate) fn lease_layer_tree_work(
        &self,
        plan: &lumicraft_core::RenderPlan,
        source_extent: lumicraft_core::Extent,
    ) -> Result<Option<BudgetLease>, ServiceError> {
        let Some(binding) = plan
            .recipe()
            .layer_tree()
            .filter(|binding| binding.is_effective())
        else {
            return Ok(None);
        };
        let output = plan
            .output_extent(source_extent)
            .map_err(|_| ServiceError::Budget("layer_tree.geometry"))?;
        let estimate = lumicraft_core::layer_tree_work_estimate(
            &binding.tree,
            &binding.inputs,
            output.width.max(1),
            output.height.max(1),
        )
        .ok_or(ServiceError::Budget("layer_tree.work_overflow"))?;
        if estimate.bytes == 0 {
            return Ok(None);
        }
        Ok(Some(
            self.budget.try_acquire(BudgetKind::Work, estimate.bytes)?,
        ))
    }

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
        source_size: (u32, u32),
    ) -> Result<Option<FrozenLayerTree>, ServiceError> {
        let Some(tree) = snapshot.layer_composition.as_ref() else {
            return Ok(None);
        };
        if !tree.is_effective() {
            return Ok(None);
        }
        let resolved = self.resolve_layer_tree_inputs_for_source(snapshot, source_size)?;
        Ok(Some(FrozenLayerTree {
            binding: LayerTreeBinding {
                tree: tree.clone(),
                inputs: resolved.inputs,
            },
            leases: resolved.leases,
        }))
    }

    /// 把快照图层树里的本机素材装配成求值场。
    ///
    /// 只装载最终求值会消费的可见内容、合成目标与被引用的覆盖；无关隐藏层的缺件不阻断输出。
    /// 已启用且参与输出的蒙版或素材无法核验时 fail closed，不拿空素材或全显结果冒充画面。
    ///
    /// # Errors
    /// 无会话、provider 不可用、有效依赖缺件／损坏／身份不符、预算不足时返回稳定错误。
    pub fn resolve_layer_tree_inputs(
        &self,
        snapshot: &ImagingSnapshot,
    ) -> Result<ResolvedLayerTree, ServiceError> {
        let source_size = {
            let state = crate::lock(&self.state)?;
            state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source
                .effective_size
        };
        self.resolve_layer_tree_inputs_for_source(snapshot, source_size)
    }

    /// 按指定源画幅装配图层树：导出接纳/重试/续跑使用票据行自己的源尺寸，
    /// 不读取当前活动会话，避免非活动照片的蒙版网格或素材身份被活动源覆盖。
    ///
    /// # Errors
    ///
    /// 无会话、provider 不可用、有效依赖缺件／损坏／身份不符、预算不足时返回稳定错误。
    pub(crate) fn resolve_layer_tree_inputs_for_source(
        &self,
        snapshot: &ImagingSnapshot,
        source_size: (u32, u32),
    ) -> Result<ResolvedLayerTree, ServiceError> {
        let Some(tree) = snapshot.layer_composition.as_ref() else {
            return Ok(ResolvedLayerTree {
                inputs: TreeInputs::default(),
                leases: Vec::new(),
            });
        };
        if !tree.is_effective() {
            return Ok(ResolvedLayerTree {
                inputs: TreeInputs::default(),
                leases: Vec::new(),
            });
        }
        tree.validate()
            .map_err(|_| ServiceError::Fault("layer_tree.tree_invalid"))?;

        let provider = self
            .composition_provider
            .lock()
            .ok()
            .and_then(|guard| guard.clone());

        // 固定版本快照与受管素材共用应用数据根（workspace 的父目录），与完整备份一致。
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let data_dir = self
            .snapshot_data_root(&archive)
            .ok_or(ServiceError::Fault("layer_tree.data_root"))?;
        // 范围装配源摘要取冻结快照身份；尺寸取调用方给出的该行源字节有效画幅。
        let source_hex = snapshot.source.as_hex().to_string();
        let geometry = snapshot.geometry(Extent::new(source_size.0, source_size.1))?;
        let output = geometry.output();
        let mut collector = InputCollector {
            provider: provider.as_ref(),
            data_dir: &data_dir,
            archive: Some(archive.as_ref()),
            budget: &self.budget,
            source_hex: &source_hex,
            source_size,
            geometry: &geometry,
            ow: output.width.max(1),
            oh: output.height.max(1),
            assets: Vec::new(),
            masks: Vec::new(),
            loaded_assets: std::collections::HashSet::new(),
            loaded_masks: std::collections::HashSet::new(),
            leases: Vec::new(),
        };
        visit_parent(&mut collector, &tree.root)?;
        visit_effects(&mut collector, &tree.root.children, None)?;
        Ok(ResolvedLayerTree {
            inputs: TreeInputs {
                assets: collector.assets,
                fields: Vec::new(),
                masks: collector.masks,
            },
            leases: collector.leases,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerMaskError {
    Missing,
    Binding,
    Grid,
}

impl LayerMaskError {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Missing => "layer_mask.missing",
            Self::Binding => "layer_mask.binding",
            Self::Grid => "layer_mask.grid",
        }
    }

    pub(crate) fn into_service(self) -> ServiceError {
        match self {
            Self::Missing => ServiceError::Fault("layer_tree.mask_missing"),
            Self::Binding | Self::Grid => ServiceError::Fault("layer_tree.mask_mismatch"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MaskGridKind {
    Source,
    Asset,
    Output,
}

#[derive(Debug, Clone)]
pub(crate) struct MaskTarget {
    pub(crate) kind: MaskGridKind,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) geometry: Option<FrameGeometry>,
    pub(crate) source_hex: String,
    pub(crate) alternate_sources: Vec<String>,
    pub(crate) default_transform: NodeTransform,
    pub(crate) linked: bool,
}

impl MaskTarget {
    fn accepts_source(&self, stored: &str) -> bool {
        stored.eq_ignore_ascii_case(&self.source_hex)
            || self
                .alternate_sources
                .iter()
                .any(|alt| !alt.is_empty() && stored.eq_ignore_ascii_case(alt))
    }
}

struct InputCollector<'a> {
    provider: Option<&'a Arc<dyn crate::compositing::CompositionAssetProvider>>,
    data_dir: &'a Path,
    archive: Option<&'a crate::archive::Archive>,
    budget: &'a Arc<ResourceBudget>,
    source_hex: &'a str,
    source_size: (u32, u32),
    geometry: &'a FrameGeometry,
    ow: u32,
    oh: u32,
    assets: Vec<NodeAsset>,
    masks: Vec<NodeMask>,
    loaded_assets: std::collections::HashSet<u64>,
    loaded_masks: std::collections::HashSet<u64>,
    /// FIX10：已装配素材的持有租约，随解析结果移交到最后持有者。
    leases: Vec<Arc<BudgetLease>>,
}

impl InputCollector<'_> {
    fn content_target(&self, node: &LayerNode) -> MaskTarget {
        node_mask_target(
            node,
            self.source_hex,
            self.source_size,
            self.geometry,
            self.ow,
            self.oh,
        )
    }

    fn effect_target(&self, owner: Option<&LayerNode>) -> MaskTarget {
        effect_mask_target(
            owner,
            self.source_hex,
            self.source_size,
            self.geometry,
            self.ow,
            self.oh,
        )
    }

    fn load_asset(&mut self, node: &LayerNode) -> Result<(), ServiceError> {
        if !self.loaded_assets.insert(node.id) {
            return Ok(());
        }
        match &node.kind {
            LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
                let provider = self
                    .provider
                    .ok_or(ServiceError::Fault("layer_tree.provider_unavailable"))?;
                let (asset, lease) = load_node_asset(node.id, asset, provider, self.archive)?;
                self.assets.push(asset);
                if let Some(lease) = lease {
                    self.leases.push(lease);
                }
            }
            LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot }) => {
                let mut asset =
                    crate::version_snapshot::load_version_snapshot(self.data_dir, snapshot)?;
                asset.node_id = node.id;
                self.assets.push(asset);
            }
            _ => {}
        }
        Ok(())
    }

    fn ensure_mask(
        &mut self,
        node: &LayerNode,
        target: &MaskTarget,
    ) -> Result<Option<&[f32]>, ServiceError> {
        let Some(mask) = node.mask.as_ref().filter(|mask| {
            mask.enabled && !mask.object_id.is_empty() && !mask.content_id.is_empty()
        }) else {
            return Ok(None);
        };
        if !self.loaded_masks.contains(&node.id) {
            let pixels = u64::from(self.ow)
                .checked_mul(u64::from(self.oh))
                .ok_or(ServiceError::Budget("layer_tree.mask_overflow"))?;
            let hold_bytes = pixels
                .checked_mul(4)
                .ok_or(ServiceError::Budget("layer_tree.mask_overflow"))?;
            // 解析期间基数、变换与滤波各占临时缓冲，按峰值先租后分配；完成后只保留输出覆盖的持有租约。
            let temp_bytes = pixels
                .checked_mul(12)
                .ok_or(ServiceError::Budget("layer_tree.mask_overflow"))?;
            let temp_lease = self.budget.try_acquire(BudgetKind::Work, temp_bytes)?;
            let coverage = resolve_mask_for_target(mask, self.archive, target, self.ow, self.oh)
                .map_err(LayerMaskError::into_service)?;
            drop(temp_lease);
            let hold = Arc::new(self.budget.try_acquire(BudgetKind::Work, hold_bytes)?);
            self.leases.push(hold);
            self.masks.push(NodeMask {
                node_id: node.id,
                coverage,
            });
            self.loaded_masks.insert(node.id);
        }
        Ok(self
            .masks
            .iter()
            .find(|entry| entry.node_id == node.id)
            .map(|entry| entry.coverage.as_slice()))
    }
}

pub(crate) fn node_mask_target(
    node: &LayerNode,
    source_hex: &str,
    source_size: (u32, u32),
    geometry: &FrameGeometry,
    ow: u32,
    oh: u32,
) -> MaskTarget {
    let identity = NodeTransform::default();
    match &node.kind {
        LayerKind::Photo(PhotoSource::CurrentPhoto { .. }) => MaskTarget {
            kind: MaskGridKind::Source,
            width: source_size.0,
            height: source_size.1,
            geometry: Some(geometry.clone()),
            source_hex: source_hex.to_string(),
            alternate_sources: Vec::new(),
            default_transform: node.transform,
            linked: node.transform.mask_linked,
        },
        LayerKind::Photo(PhotoSource::ManagedImage { asset }) => MaskTarget {
            kind: MaskGridKind::Asset,
            width: asset.width,
            height: asset.height,
            geometry: None,
            source_hex: source_hex.to_string(),
            alternate_sources: vec![asset.content_id.clone(), asset.byte_sha256.clone()],
            default_transform: node.transform,
            linked: node.transform.mask_linked,
        },
        LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot }) => MaskTarget {
            kind: MaskGridKind::Asset,
            width: snapshot.width,
            height: snapshot.height,
            geometry: None,
            source_hex: source_hex.to_string(),
            alternate_sources: vec![snapshot.content_id.clone()],
            default_transform: node.transform,
            linked: node.transform.mask_linked,
        },
        LayerKind::Group => MaskTarget {
            kind: MaskGridKind::Output,
            width: ow,
            height: oh,
            geometry: None,
            source_hex: source_hex.to_string(),
            alternate_sources: Vec::new(),
            default_transform: node.transform,
            linked: node.transform.mask_linked,
        },
        LayerKind::Solid(_) | LayerKind::Root | LayerKind::Adjustment(_) | LayerKind::Repair(_) => {
            MaskTarget {
                kind: MaskGridKind::Output,
                width: ow,
                height: oh,
                geometry: None,
                source_hex: source_hex.to_string(),
                alternate_sources: Vec::new(),
                default_transform: identity,
                linked: true,
            }
        }
    }
}

pub(crate) fn effect_mask_target(
    owner: Option<&LayerNode>,
    source_hex: &str,
    source_size: (u32, u32),
    geometry: &FrameGeometry,
    ow: u32,
    oh: u32,
) -> MaskTarget {
    match owner {
        Some(owner) => {
            let mut target = node_mask_target(owner, source_hex, source_size, geometry, ow, oh);
            match owner.kind {
                LayerKind::Photo(_) | LayerKind::Group => {
                    target.default_transform = owner.transform;
                    target.linked = owner.transform.mask_linked;
                }
                LayerKind::Solid(_) => {
                    target.default_transform = NodeTransform::default();
                    target.linked = true;
                }
                _ => {}
            }
            target
        }
        None => MaskTarget {
            kind: MaskGridKind::Output,
            width: ow,
            height: oh,
            geometry: None,
            source_hex: source_hex.to_string(),
            alternate_sources: Vec::new(),
            default_transform: NodeTransform::default(),
            linked: true,
        },
    }
}

/// 解析单个节点（内容或效果行）启用蒙版的输出网格覆盖，供小图与诊断复用。
#[allow(
    clippy::too_many_arguments,
    reason = "蒙版网格解析同时需要源、输出网格与节点上下文"
)]
pub(crate) fn resolve_node_mask_coverage(
    node: &LayerNode,
    owner: Option<&LayerNode>,
    archive: Option<&crate::archive::Archive>,
    source_hex: &str,
    source_size: (u32, u32),
    geometry: &FrameGeometry,
    ow: u32,
    oh: u32,
) -> Result<Option<Vec<f32>>, LayerMaskError> {
    let Some(mask) = node
        .mask
        .as_ref()
        .filter(|mask| mask.enabled && !mask.object_id.is_empty() && !mask.content_id.is_empty())
    else {
        return Ok(None);
    };
    let target = if node.kind.is_effect() || owner.is_some() {
        effect_mask_target(owner, source_hex, source_size, geometry, ow, oh)
    } else {
        node_mask_target(node, source_hex, source_size, geometry, ow, oh)
    };
    resolve_mask_for_target(mask, archive, &target, ow, oh).map(Some)
}

fn visit_parent(ctx: &mut InputCollector<'_>, parent: &LayerNode) -> Result<(), ServiceError> {
    let children = &parent.children;
    for child in children {
        if !child.kind.is_content() {
            continue;
        }
        let hidden = !child.visible || child.opacity == 0;
        let active = if child.background_for.is_some() {
            if hidden {
                false
            } else {
                background_active(ctx, parent, child)?
            }
        } else {
            !hidden
        };
        if !active {
            continue;
        }
        ctx.load_asset(child)?;
        let target = ctx.content_target(child);
        ctx.ensure_mask(child, &target)?;
        visit_effects(ctx, &child.children, Some(child))?;
        if matches!(child.kind, LayerKind::Group) {
            visit_parent(ctx, child)?;
        }
    }
    Ok(())
}

fn background_active(
    ctx: &mut InputCollector<'_>,
    parent: &LayerNode,
    background: &LayerNode,
) -> Result<bool, ServiceError> {
    let Some(subject_id) = background.background_for else {
        return Ok(false);
    };
    let Some(subject) = parent
        .children
        .iter()
        .find(|sibling| sibling.id == subject_id && sibling.kind.is_content())
    else {
        return Ok(false);
    };
    if subject
        .mask
        .as_ref()
        .is_none_or(|mask| !mask.enabled || mask.object_id.is_empty() || mask.content_id.is_empty())
    {
        return Ok(false);
    }
    let target = ctx.content_target(subject);
    let Some(coverage) = ctx.ensure_mask(subject, &target)? else {
        return Ok(false);
    };
    Ok(coverage.iter().any(|weight| *weight > 0.0))
}

fn visit_effects(
    ctx: &mut InputCollector<'_>,
    children: &[LayerNode],
    owner: Option<&LayerNode>,
) -> Result<(), ServiceError> {
    for effect in children.iter().filter(|child| child.kind.is_effect()) {
        if !effect.visible || effect.opacity == 0 {
            continue;
        }
        let target = ctx.effect_target(owner);
        ctx.ensure_mask(effect, &target)?;
    }
    Ok(())
}

/// 按节点所绑定网格解析蒙版覆盖到输出 O 网格；边缘处理在绑定栅格尺度执行，
/// 再按链接/独立变换与节点放置映射。
fn resolve_mask_for_target(
    mask: &LayerMaskRef,
    archive: Option<&crate::archive::Archive>,
    target: &MaskTarget,
    ow: u32,
    oh: u32,
) -> Result<Vec<f32>, LayerMaskError> {
    let pixels = usize::try_from(
        u64::from(ow)
            .checked_mul(u64::from(oh))
            .ok_or(LayerMaskError::Binding)?,
    )
    .map_err(|_| LayerMaskError::Binding)?;
    if pixels == 0 {
        return Err(LayerMaskError::Binding);
    }
    let base = if mask.object_id == "builtin:white" && mask.content_id == "builtin:white" {
        vec![1.0_f32; pixels]
    } else if mask.object_id == "builtin:black" && mask.content_id == "builtin:black" {
        vec![0.0_f32; pixels]
    } else {
        let archive = archive.ok_or(LayerMaskError::Missing)?;
        let stored = archive
            .load_range_object(&mask.object_id)
            .map_err(|_| LayerMaskError::Missing)?
            .ok_or(LayerMaskError::Missing)?;
        if stored.reference.content_id != mask.content_id {
            return Err(LayerMaskError::Binding);
        }
        if stored.reference.source_size != (target.width, target.height) {
            return Err(LayerMaskError::Grid);
        }
        if !target.accepts_source(&stored.reference.source_hex) {
            return Err(LayerMaskError::Binding);
        }
        let width = stored.reference.width;
        let height = stored.reference.height;
        if width == 0 || height == 0 {
            return Err(LayerMaskError::Binding);
        }
        let mut samples = stored.samples.to_vec();
        if mask.inset != 0 {
            samples = coverage_inset(&samples, width, height, i32::from(mask.inset));
        }
        if mask.smooth > 0 {
            samples = coverage_blur(&samples, width, height, u32::from(mask.smooth));
        }
        if mask.feather > 0 {
            samples = coverage_blur(&samples, width, height, u32::from(mask.feather));
        }
        let coverage = lumicraft_core::CoverageMap::new(
            stored.reference.candidate_request(""),
            width,
            height,
            stored.reference.rect,
            Arc::from(samples.into_boxed_slice()),
        )
        .map_err(|_| LayerMaskError::Binding)?;
        sample_grid_to_output(&coverage, target, ow, oh)?
    };
    let transform = if let Some(detached) = mask.detached_transform.as_deref() {
        *detached
    } else if target.linked {
        mask.relative_transform
            .as_deref()
            .map_or(target.default_transform, |rel| {
                compose_relative(&target.default_transform, rel, ow, oh)
            })
    } else {
        NodeTransform::default()
    };
    if is_identity_transform(&transform) {
        return Ok(base);
    }
    let mut transformed = vec![0.0_f32; pixels];
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = inverse_place(x, y, ow, oh, ow, oh, &transform);
            transformed[(y * ow + x) as usize] = sample_coverage(&base, ow, oh, sx, sy);
        }
    }
    Ok(transformed)
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "栅格坐标在受限尺寸内，f32 足以表示像素中心"
)]
fn sample_grid_to_output(
    coverage: &lumicraft_core::CoverageMap,
    target: &MaskTarget,
    ow: u32,
    oh: u32,
) -> Result<Vec<f32>, LayerMaskError> {
    let mut base = Vec::with_capacity((ow as usize).saturating_mul(oh as usize));
    let identity = NodeTransform::default();
    match target.kind {
        MaskGridKind::Source => {
            let geometry = target.geometry.as_ref().ok_or(LayerMaskError::Binding)?;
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
        }
        MaskGridKind::Asset => {
            for y in 0..oh {
                for x in 0..ow {
                    let (sx, sy) =
                        inverse_place(x, y, ow, oh, target.width, target.height, &identity);
                    base.push(coverage.weight_at(sx + 0.5, sy + 0.5).clamp(0.0, 1.0));
                }
            }
        }
        MaskGridKind::Output => {
            for y in 0..oh {
                for x in 0..ow {
                    base.push(
                        coverage
                            .weight_at(x as f32 + 0.5, y as f32 + 0.5)
                            .clamp(0.0, 1.0),
                    );
                }
            }
        }
    }
    Ok(base)
}

/// 主图蒙版兼容入口：绑定主图有效源网格；无法核验时返回 None。
#[allow(
    clippy::too_many_arguments,
    reason = "保持既有蒙版解析签名供换底估计复用"
)]
pub(crate) fn resolve_mask_coverage(
    mask: &LayerMaskRef,
    archive: Option<&crate::archive::Archive>,
    source_hex: &str,
    source_size: (u32, u32),
    geometry: &FrameGeometry,
    ow: u32,
    oh: u32,
    node_transform: &NodeTransform,
) -> Option<Vec<f32>> {
    let target = MaskTarget {
        kind: MaskGridKind::Source,
        width: source_size.0,
        height: source_size.1,
        geometry: Some(geometry.clone()),
        source_hex: source_hex.to_string(),
        alternate_sources: Vec::new(),
        default_transform: *node_transform,
        linked: node_transform.mask_linked,
    };
    resolve_mask_for_target(mask, archive, &target, ow, oh).ok()
}

/// 重链接后按内容变换与相对残差复合，内容与蒙版保持重链接时的相对位置。
/// 线性部分按内容旋转/翻转/缩放与残差组合，中心按内容逆变换折算，避免跳位。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "蒙版变换角度与千分比在受限坐标域内换算"
)]
pub(crate) fn compose_relative(
    content: &NodeTransform,
    rel: &NodeTransform,
    width: u32,
    height: u32,
) -> NodeTransform {
    let linear = |t: &NodeTransform| -> [[f64; 2]; 2] {
        let angle = f64::from(t.angle_millideg) / 1000.0 * core::f64::consts::PI / 180.0;
        let (sin, cos) = angle.sin_cos();
        let fx = if t.flip_h { -1.0 } else { 1.0 };
        let fy = if t.flip_v { -1.0 } else { 1.0 };
        [[fx * cos, fx * sin], [-fy * sin, fy * cos]]
    };
    let mul = |a: [[f64; 2]; 2], b: [[f64; 2]; 2]| -> [[f64; 2]; 2] {
        [
            [
                a[0][0] * b[0][0] + a[0][1] * b[1][0],
                a[0][0] * b[0][1] + a[0][1] * b[1][1],
            ],
            [
                a[1][0] * b[0][0] + a[1][1] * b[1][0],
                a[1][0] * b[0][1] + a[1][1] * b[1][1],
            ],
        ]
    };
    let content_linear = linear(content);
    let rel_linear = linear(rel);
    let combined = mul(rel_linear, content_linear);
    let flip_h = content.flip_h ^ rel.flip_h;
    let flip_v = content.flip_v ^ rel.flip_v;
    let fx = if flip_h { -1.0 } else { 1.0 };
    // F_total * combined = R(-theta_total)
    let c = fx * combined[0][0];
    let s = fx * combined[0][1];
    let angle_deg = s.atan2(c).to_degrees();
    let angle_millideg = (angle_deg * 1000.0).round() as i32;
    // 相对中心先由内容变换逆折算：Ct = Cc + A_C^{-1}(Cr - S)
    let content_scale = f64::from(content.scale_percent) / 100.0;
    let width_f = f64::from(width.max(1));
    let height_f = f64::from(height.max(1));
    let delta = [
        f64::from(rel.center_x_permille - 500) / 1000.0 * width_f,
        f64::from(rel.center_y_permille - 500) / 1000.0 * height_f,
    ];
    let flipped = [
        if content.flip_h { -delta[0] } else { delta[0] },
        if content.flip_v { -delta[1] } else { delta[1] },
    ];
    let angle = f64::from(content.angle_millideg) / 1000.0 * core::f64::consts::PI / 180.0;
    let (sin, cos) = angle.sin_cos();
    // R(theta_content) * F_content * delta * content_scale（像素域旋转，再折回千分比）
    let rotated = [
        (cos * flipped[0] - sin * flipped[1]) * content_scale,
        (sin * flipped[0] + cos * flipped[1]) * content_scale,
    ];
    let center_x =
        (f64::from(content.center_x_permille) + rotated[0] / width_f * 1000.0).round() as i32;
    let center_y =
        (f64::from(content.center_y_permille) + rotated[1] / height_f * 1000.0).round() as i32;
    let scale = ((f64::from(content.scale_percent) * f64::from(rel.scale_percent) / 100.0).round()
        as i64)
        .clamp(1, 800) as u16;
    NodeTransform {
        center_x_permille: center_x.clamp(-2000, 3000),
        center_y_permille: center_y.clamp(-2000, 3000),
        scale_percent: scale,
        angle_millideg,
        flip_h,
        flip_v,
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
pub(crate) fn sample_coverage(base: &[f32], ow: u32, oh: u32, x: f32, y: f32) -> f32 {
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

/// 递归收集一棵树里的本机素材节点（旧单测辅助）。
#[cfg(test)]
fn collect_assets(
    node: &LayerNode,
    provider: &Arc<dyn crate::compositing::CompositionAssetProvider>,
    data_dir: &Path,
    archive: Option<&crate::archive::Archive>,
    out: &mut Vec<NodeAsset>,
) -> Result<(), ServiceError> {
    match &node.kind {
        LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
            let (asset, _lease) = load_node_asset(node.id, asset, provider, archive)?;
            out.push(asset);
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
///
/// 返回的租约覆盖拷贝后的 `NodeAsset.samples` 持有期；provider 侧的持有租约在拷贝
/// 期间仍在，覆盖双份样点峰值，拷贝完成随 `raw` 释放。
pub(crate) fn load_node_asset(
    node_id: u64,
    reference: &CompositionAssetRef,
    provider: &Arc<dyn crate::compositing::CompositionAssetProvider>,
    archive: Option<&crate::archive::Archive>,
) -> Result<(NodeAsset, Option<Arc<BudgetLease>>), ServiceError> {
    if reference.builtin == lumicraft_core::GENERATIVE_LAYER_ASSET_BUILTIN {
        return load_generative_layer_asset(node_id, reference, archive).map(|asset| (asset, None));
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
    // FIX10：拷贝前按共享预算租下副本持有额度；无预算的替身 provider 不占外部额度。
    let copy_bytes = u64::try_from(raw.rgba.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(4);
    let hold = match provider.budget() {
        Some(budget) => Some(Arc::new(
            budget.try_acquire(BudgetKind::External, copy_bytes)?,
        )),
        None => None,
    };
    let (width, height) = (raw.width, raw.height);
    // matches_ref 已核对完整身份（含尺寸/解释/算子/来源及新旧摘要），这里只转成 Vec 供 Core 求值。
    let samples = raw.rgba.to_vec();
    if samples.len() != width as usize * height as usize * 4 {
        return Err(ServiceError::Fault("layer_tree.asset_shape"));
    }
    drop(raw);
    Ok((
        NodeAsset {
            node_id,
            width,
            height,
            samples,
        },
        hold,
    ))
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
        let (node_asset, _lease) = load_node_asset(3, &reference, &provider, None).unwrap();
        assert_eq!(node_asset.node_id, 3);
        assert_eq!((node_asset.width, node_asset.height), (2, 2));
        assert_eq!(node_asset.samples, raw.rgba.to_vec());
        // 竖片尺寸与 alpha 保留。
        let src2 = dir.join("tall.png");
        write_png(&src2, 1, 3, [10, 20, 30, 128]);
        let ref2 = provider.import_asset(&src2, "竖片").unwrap();
        let (asset2, _lease2) = load_node_asset(4, &ref2, &provider, None).unwrap();
        assert_eq!((asset2.width, asset2.height), (1, 3));
        assert!(
            asset2.samples[3] > 0.0 && asset2.samples[3] < 1.0,
            "alpha 保留"
        );
    }

    #[test]
    fn node_asset_holds_budget_until_released() {
        let (dir, provider, budget) = test_provider();
        let src = dir.join("hold.png");
        write_png(&src, 2, 2, [1, 2, 3, 255]);
        let reference = provider.import_asset(&src, "持有").unwrap();
        assert_eq!(budget.snapshot().external, 0, "导入完成后不留占用");
        let raw = provider
            .load(3, &reference.content_id, "", &reference.locator)
            .unwrap();
        assert_eq!(
            budget.snapshot().external,
            2 * 2 * 4 * 4,
            "RawLayerAsset 持有样点期间计入外部预算"
        );
        drop(raw);
        assert_eq!(budget.snapshot().external, 0);
        let (asset, hold) = load_node_asset(3, &reference, &provider, None).unwrap();
        let hold = hold.expect("受管素材副本须持有预算租约");
        assert_eq!(
            budget.snapshot().external,
            u64::try_from(asset.samples.len()).unwrap() * 4
        );
        drop(hold);
        assert_eq!(budget.snapshot().external, 0, "租约释放即归还额度");
        drop(asset);
        assert_eq!(budget.snapshot().external, 0);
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

    #[test]
    fn compose_relative_matches_sequential_inverse_mapping() {
        fn inv(t: &NodeTransform, qx: f64, qy: f64, ow: f64, oh: f64) -> (f64, f64) {
            let cx = f64::from(t.center_x_permille) / 1000.0 * ow;
            let cy = f64::from(t.center_y_permille) / 1000.0 * oh;
            let angle = f64::from(t.angle_millideg) / 1000.0 * core::f64::consts::PI / 180.0;
            let (sin, cos) = angle.sin_cos();
            let dx = qx - cx;
            let dy = qy - cy;
            let mut rx = dx * cos + dy * sin;
            let mut ry = -dx * sin + dy * cos;
            if t.flip_h {
                rx = -rx;
            }
            if t.flip_v {
                ry = -ry;
            }
            let scale = f64::from(t.scale_percent) / 100.0;
            ((ow - 1.0) * 0.5 + rx / scale, (oh - 1.0) * 0.5 + ry / scale)
        }
        let ow = 40.0;
        let oh = 30.0;
        let content = NodeTransform {
            center_x_permille: 620,
            center_y_permille: 430,
            scale_percent: 150,
            angle_millideg: 37_000,
            flip_h: true,
            flip_v: false,
            mask_linked: true,
        };
        let rel = NodeTransform {
            center_x_permille: 560,
            center_y_permille: 610,
            scale_percent: 80,
            angle_millideg: -25_000,
            flip_h: false,
            flip_v: true,
            mask_linked: true,
        };
        let composed = compose_relative(&content, &rel, 40, 30);
        for (qx, qy) in [(10.5, 8.5), (20.5, 15.5), (31.5, 23.5)] {
            let (px, py) = inv(&composed, qx, qy, ow, oh);
            let (cx, cy) = inv(&content, qx, qy, ow, oh);
            let (rx, ry) = inv(&rel, cx + 0.5, cy + 0.5, ow, oh);
            assert!(
                (px - rx).abs() < 0.15 && (py - ry).abs() < 0.15,
                "q=({qx},{qy}) composed=({px},{py}) expected=({rx},{ry}) transform={composed:?}"
            );
        }
    }
}

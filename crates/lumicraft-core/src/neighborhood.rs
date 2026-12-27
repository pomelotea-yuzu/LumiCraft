//! 邻域步骤的源块几何、滑动窗原语与三质感执行（设计 §3–§4）。
//!
//! 邻域在方向校正后的**未裁剪源网格**上执行：块核心以 `(0,0)` 对齐、`256×128`，
//! 输入含各活跃步骤半径之和的 halo（全开 46），逐阶段只向中心核心交付。
//! 窗口用 `f64` 列累计维护乘 alpha 的分子与分母，不逐像素扫描方窗；
//! 源边按实际存在的样本截窗，全透明样本不提供颜色，零权重和输出 0。

use crate::exec::ExecError;
use crate::grid::PixelRegion;
use crate::repair::{
    MAX_DONOR_CANDIDATES, RING_SAMPLES, RepairResolver, donor_color, repair_weight,
};
use crate::work::WorkingImage;

/// 源块核心宽度。
pub const BLOCK_WIDTH: u32 = 256;
/// 源块核心高度。
pub const BLOCK_HEIGHT: u32 = 128;
/// 去雾 32 + 清晰度 12 + 纹理 2 + 降噪 2 + 锐化 1：全开时块输入的单边 halo。
pub const HALO_MAX: u32 = 49;
/// 去雾的窗口半径。
pub const DEHAZE_RADIUS: u32 = 32;
/// 清晰度的最大窗口半径（`B_2` 与 `B_12` 并行，取较大者进 halo）。
pub const CLARITY_RADIUS: u32 = 12;
/// 纹理的窗口半径。
pub const TEXTURE_RADIUS: u32 = 2;
/// 降噪的窗口半径（C08）：固定小窗，强度不改变半径。
pub const DENOISE_RADIUS: u32 = 2;
/// 锐化的窗口半径（C08）：小半径亮度残差。
pub const SHARPEN_RADIUS: u32 = 1;
/// 降噪的亮度相似度带宽（线性工作图）。
pub const DENOISE_SIGMA: f64 = 0.05;
/// 锐化的软阈值：低于此幅度的残差视为噪点，不参与锐化。
pub const SHARPEN_THRESHOLD: f64 = 0.008;
/// 锐化的单侧限幅：抑制边缘过冲。
pub const SHARPEN_LIMIT: f64 = 0.2;

/// 三项质感与两条画质轴的带值配置；零值时该阶段不执行。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NeighborhoodOps {
    pub dehaze: f32,
    pub clarity: f32,
    pub texture: f32,
    /// C08 全图降噪：0…1。
    pub denoise: f32,
    /// C08 全图锐化：0…1。
    pub sharpen: f32,
}

impl NeighborhoodOps {
    #[must_use]
    pub fn is_identity(self) -> bool {
        self.dehaze == 0.0
            && self.clarity == 0.0
            && self.texture == 0.0
            && self.denoise == 0.0
            && self.sharpen == 0.0
    }

    /// 活跃阶段的半径，固定次序：降噪 → 去雾 → 清晰度 → 纹理 → 锐化。
    ///
    /// 半径和就是块输入的单边 halo；执行顺序与 `stages()` 严格一致。
    #[must_use]
    pub fn radii(self) -> Vec<u32> {
        let mut radii = Vec::new();
        if self.denoise != 0.0 {
            radii.push(DENOISE_RADIUS);
        }
        if self.dehaze != 0.0 {
            radii.push(DEHAZE_RADIUS);
        }
        if self.clarity != 0.0 {
            radii.push(CLARITY_RADIUS);
        }
        if self.texture != 0.0 {
            radii.push(TEXTURE_RADIUS);
        }
        if self.sharpen != 0.0 {
            radii.push(SHARPEN_RADIUS);
        }
        radii
    }

    /// 全开时的单边 halo；无活跃阶段为 0。
    #[must_use]
    pub fn total_halo(self) -> u32 {
        self.radii().iter().sum()
    }
}

/// 源块核心网格：与源原点对齐的块，裁到源边界；末行／列可能不满。
#[must_use]
pub fn block_cores(bounds: (u32, u32)) -> Vec<PixelRegion> {
    let mut cores = Vec::new();
    let mut y = 0;
    while y < bounds.1 {
        let height = BLOCK_HEIGHT.min(bounds.1 - y);
        let mut x = 0;
        while x < bounds.0 {
            let width = BLOCK_WIDTH.min(bounds.0 - x);
            cores.push(PixelRegion {
                x,
                y,
                width,
                height,
            });
            x += width;
        }
        y += height;
    }
    cores
}

/// 核心区的邻域输入区：四周加 `halo` 后裁到源边界（源边自然截窗）。
#[must_use]
pub fn padded_region(core: PixelRegion, halo: u32, bounds: (u32, u32)) -> PixelRegion {
    let x0 = core.x.saturating_sub(halo);
    let y0 = core.y.saturating_sub(halo);
    let x1 = core
        .x
        .saturating_add(core.width)
        .saturating_add(halo)
        .min(bounds.0);
    let y1 = core
        .y
        .saturating_add(core.height)
        .saturating_add(halo)
        .min(bounds.1);
    PixelRegion {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

/// 第 `index` 个邻域阶段的输入有效区：核心加**余下步骤**半径之和，再裁到源边。
///
/// 阶段按 `radii` 顺序执行，每完成一步就缩小一次有效区；到最后一个阶段时只剩
/// 核心加自己的半径，因此 halo 总量恰为各半径之和。
#[must_use]
pub fn stage_input_region(
    core: PixelRegion,
    radii: &[u32],
    index: usize,
    bounds: (u32, u32),
) -> PixelRegion {
    let remaining: u32 = radii[index.min(radii.len())..].iter().sum();
    padded_region(core, remaining, bounds)
}

/// 单块源块管线的 scratch 峰值（字节）：无邻域阶段时不分配（返回 0）。
///
/// 全开时是两块最大 halo 的 `RGBAf32`（`348×220×16` 各 1,224,960 B，
/// 复用为输入／输出）加上清晰度两个半径并行的 f64 列累计。
#[must_use]
pub fn block_scratch_bytes(radii: &[u32]) -> u64 {
    if radii.is_empty() {
        return 0;
    }
    let halo: u64 = radii.iter().map(|r| u64::from(*r)).sum();
    let padded_w = u64::from(BLOCK_WIDTH) + 2 * halo;
    let padded_h = u64::from(BLOCK_HEIGHT) + 2 * halo;
    let pixels = padded_w * padded_h;
    pixels * 16 * 2 + padded_w * 16 * 2
}

/// 单次源阶段执行的 scratch 上界（字节）。
///
/// 口径（设计 D3）：**修补点决策表及一组评分暂存 + 峰值在途源块缓冲／核心输出／
/// 列累计**，另加调用方给的**目标执行临时量**。全部用 checked 算式，溢出报
/// [`ExecError::Overflow`]，不绕回成一个小数字。
///
/// `target_temp_bytes` 由调用方按目标形状给：预览给输出图与适窗累加面，导出给
/// 单带输出缓冲。已被帧／编码租约记过的额度不再重复计入。
///
/// # Errors
///
/// 字节数换算溢出。
pub fn source_stage_scratch_bytes(
    ops: NeighborhoodOps,
    spot_count: usize,
    target_temp_bytes: u64,
) -> Result<u64, ExecError> {
    let radii = ops.radii();
    let mut total = target_temp_bytes;
    // 修补：决策表（每点一条）＋一组评分暂存（候选串行，一次只留一份）。
    if spot_count > 0 {
        let entries = u64::try_from(spot_count)
            .ok()
            .and_then(|n| n.checked_mul(DECISION_ENTRY_BYTES))
            .ok_or(ExecError::Overflow)?;
        total = total.checked_add(entries).ok_or(ExecError::Overflow)?;
        total = total
            .checked_add(SCORING_SCRATCH_BYTES)
            .ok_or(ExecError::Overflow)?;
    }
    // 源块路径：两块在途缓冲 ＋ 核心输出；有邻域阶段时另计列累计。
    if !radii.is_empty() || spot_count > 0 {
        let halo = radii.iter().map(|r| u64::from(*r)).sum::<u64>();
        let padded_w = u64::from(BLOCK_WIDTH)
            .checked_add(halo.checked_mul(2).ok_or(ExecError::Overflow)?)
            .ok_or(ExecError::Overflow)?;
        let padded_h = u64::from(BLOCK_HEIGHT)
            .checked_add(halo.checked_mul(2).ok_or(ExecError::Overflow)?)
            .ok_or(ExecError::Overflow)?;
        let block = padded_w
            .checked_mul(padded_h)
            .ok_or(ExecError::Overflow)?
            .checked_mul(16)
            .ok_or(ExecError::Overflow)?
            .checked_mul(2)
            .ok_or(ExecError::Overflow)?;
        total = total.checked_add(block).ok_or(ExecError::Overflow)?;
        let core = u64::from(BLOCK_WIDTH)
            .checked_mul(u64::from(BLOCK_HEIGHT))
            .ok_or(ExecError::Overflow)?
            .checked_mul(16)
            .ok_or(ExecError::Overflow)?;
        total = total.checked_add(core).ok_or(ExecError::Overflow)?;
        if !radii.is_empty() {
            let column = padded_w
                .checked_mul(16)
                .ok_or(ExecError::Overflow)?
                .checked_mul(2)
                .ok_or(ExecError::Overflow)?;
            total = total.checked_add(column).ok_or(ExecError::Overflow)?;
        }
    }
    Ok(total)
}

/// 决策表每条的记账字节：点记录 ＋ 决策 ＋ 哈希表负载余量。
const DECISION_ENTRY_BYTES: u64 = 64;

/// 一组评分暂存：至多 8 个候选 × 16 对环带样本 × 两侧 × 3 通道 × `f32`。
const SCORING_SCRATCH_BYTES: u64 =
    (MAX_DONOR_CANDIDATES * RING_SAMPLES * 2 * 3 * std::mem::size_of::<f32>()) as u64;

/// 对源坐标矩形 `input` 求半径 `radius` 的 **alpha 加权方窗平均**，只写 `core` 区。
///
/// `input` 应是 [`padded_region`] 的结果：窗口不越过 `input`，源边因此按实际
/// 存在的样本截窗。`select` 从像素取被平滑的标量（如 `Y` 或最小通道）。
///
/// # Errors
///
/// 坐标或尺寸换算溢出。
pub fn box_mean_core(
    image: &WorkingImage,
    input: PixelRegion,
    core: PixelRegion,
    radius: u32,
    select: impl Fn([f32; 4]) -> f32,
) -> Result<Vec<f32>, ExecError> {
    box_mean_with(
        input,
        core,
        radius,
        |x, y| image.pixel(x, y).unwrap_or([0.0; 4]),
        select,
    )
}

/// 源阶段的执行配置：邻域算子 + 修补决策表 + 中止检查。
///
/// 修补必须走源块路径（供体直读工作图、跨块可见），因此**只要有修补点**，
/// 即使邻域算子全为零也要建这份配置。决策表在一次执行内复用：PNG 逐带导出时
/// 由调用方建一份 [`RepairResolver`] 传进来，各带共用同一批供体决策。
pub struct SourceStages<'a> {
    /// 活跃的邻域阶段（三质感 + 两画质轴）。
    pub ops: NeighborhoodOps,
    /// 修补决策表；`None` 表示无修补。
    pub repair: Option<RepairResolver<'a>>,
    /// V3-12：取样修复求值表；`None` 表示无新修复段。与 `repair` 共用源阶段。
    pub sampled: Option<crate::sampled_repair::SampledRepairResolver<'a>>,
    /// C15：已核对的确认皮肤输入；只在活跃精修存在时装配。
    pub skin: Option<&'a crate::SkinBinding>,
    /// C17：已核对的美妆输入；只在两项强度非零时装配。
    pub makeup: Option<&'a crate::MakeupBinding>,
    /// V3-15：已核对的逐人精修输入；只在有生效条目时装配。
    pub portrait: Option<&'a crate::PortraitBinding>,
    /// V3-16：已核对的五官/头发/妆容输入；只在有生效部位时装配。
    pub features: Option<&'a crate::FeatureBinding>,
    /// 执行期的中止检查：在源块之间与修补候选之间被查询。
    pub cancel: Option<&'a dyn Fn() -> bool>,
}

impl core::fmt::Debug for SourceStages<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SourceStages")
            .field("ops", &self.ops)
            .field("repair", &self.repair.is_some())
            .field("sampled", &self.sampled.is_some())
            .field("skin", &self.skin.is_some())
            .field("makeup", &self.makeup.is_some())
            .field("portrait", &self.portrait.is_some())
            .field("features", &self.features.is_some())
            .field("cancel", &self.cancel.is_some())
            .finish()
    }
}

impl<'a> SourceStages<'a> {
    /// 无邻域、无修补：走原有逐像素快路。
    #[must_use]
    pub fn none() -> Option<Self> {
        None
    }

    /// 按计划与工作图建一份源阶段配置（预览、整幅导出用这一份）。
    #[must_use]
    pub fn of(
        plan: &'a crate::plan::RenderPlan,
        input: &'a WorkingImage,
    ) -> Option<SourceStages<'a>> {
        Self::of_config(plan.config(), input)
    }

    /// 从编译配置取源阶段：预览与导出只认同一份带值算子与修补点。
    pub(crate) fn of_config(
        config: &'a crate::plan::ImagingConfig,
        input: &'a WorkingImage,
    ) -> Option<SourceStages<'a>> {
        let ops = config.neighborhood().unwrap_or_default();
        let spots = config.repair_spots();
        let skin = config.skin();
        let makeup = config.makeup();
        let portrait = config.portrait();
        let features = config.features();
        let sampled = config.sampled_repairs();
        let has_sampled = sampled.is_some_and(|seg| {
            seg.items
                .iter()
                .any(crate::sampled_repair::RepairEntry::is_effective)
        });
        if ops.is_identity()
            && spots.is_empty()
            && !has_sampled
            && skin.is_none()
            && makeup.is_none()
            && portrait.is_none()
            && features.is_none()
        {
            return None;
        }
        let sampled_resolver = if has_sampled {
            Some(crate::sampled_repair::SampledRepairResolver::new(
                input,
                sampled,
                config.range_bindings(),
            ))
        } else {
            None
        };
        Some(Self {
            ops,
            repair: if spots.is_empty() {
                None
            } else {
                Some(RepairResolver::new(input, spots))
            },
            sampled: sampled_resolver,
            skin,
            makeup,
            portrait,
            features,
            cancel: None,
        })
    }

    /// 这次执行是否已被要求中止。
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|check| check())
            || self
                .sampled
                .as_ref()
                .is_some_and(crate::sampled_repair::SampledRepairResolver::is_cancelled)
    }

    /// 接上中止检查：源块之间与修补候选之间都可停手。
    ///
    /// 修补决策表与源块用同一个判据：候选评分之间停手时，该点按"无供体"旁路，
    /// 不会在半途产出一份与别处不同的供体。
    #[must_use]
    pub fn with_cancel(mut self, cancel: &'a dyn Fn() -> bool) -> Self {
        self.cancel = Some(cancel);
        self.repair = self
            .repair
            .take()
            .map(|resolver| resolver.with_cancel(cancel));
        self.sampled = self
            .sampled
            .take()
            .map(|resolver| resolver.with_cancel(cancel));
        self
    }
}

/// 执行一个源块核心：先逐源像素施加点算子，再按设计顺序跑活跃的源阶段。
///
/// 只读取该块输入区（核心加 [`NeighborhoodOps::total_halo`]）内的源像素；
/// `A=0` 的像素在各阶段后仍归零，非零 alpha 原样保留。
///
/// 修补阶段（C08）例外：它的供体**直读已有工作图**（不铺同宽 halo），且只写与
/// 有效区相交的足迹。供体与评分看的是同一份未修补输入。
///
/// # Errors
///
/// 坐标或尺寸换算溢出。
pub fn process_core(
    image: &WorkingImage,
    core: PixelRegion,
    stages: &SourceStages<'_>,
    apply_point: impl Fn(&mut [f32; 3], u32, u32),
) -> Result<Vec<[f32; 4]>, ExecError> {
    process_core_dyn(image, core, stages, &apply_point)
}

#[allow(
    clippy::too_many_lines,
    reason = "源块按固定顺序跑全部活跃阶段，拆开会打乱依赖次序"
)]
fn process_core_dyn(
    image: &WorkingImage,
    core: PixelRegion,
    stages: &SourceStages<'_>,
    apply_point: &dyn Fn(&mut [f32; 3], u32, u32),
) -> Result<Vec<[f32; 4]>, ExecError> {
    // 块之间可中止：被要求停手时不产出半块像素。
    if stages.is_cancelled() {
        return Err(ExecError::Cancelled);
    }
    let ops = stages.ops;
    let radii = ops.radii();
    // C15/V3-15：柔肤与逐人肤质的小／大半径还要额外读到前序块；不为区域请求物化整图。
    let skin_halo = if stages.skin.is_some() {
        crate::SKIN_HALO
    } else {
        0
    };
    let portrait_halo = if stages.portrait.is_some_and(|binding| {
        binding.entries().iter().any(|bound| {
            let entry = bound.entry();
            entry.enabled && entry.texture_enabled && !entry.texture.is_neutral()
        })
    }) {
        crate::SKIN_HALO
    } else {
        0
    };
    // V3-16：虹膜细节与唇纹在有效邻域取细节残差，与肤质同源扩大边缘（审阅 R5）。
    let features_halo = if stages.features.is_some_and(|binding| {
        binding.items().iter().any(|item| {
            matches!(
                item.params,
                crate::FeatureValues::Eye(crate::EyeParams { iris_detail, .. }) if iris_detail > 0.0
            ) || matches!(
                item.params,
                crate::FeatureValues::Lip(crate::LipParams { wrinkle, .. }) if wrinkle.abs() > 0.0
            )
        })
    }) {
        crate::SKIN_HALO
    } else {
        0
    };
    let smooth_halo = skin_halo.max(portrait_halo).max(features_halo);
    let halo = ops
        .total_halo()
        .saturating_add(skin_halo)
        .saturating_add(portrait_halo)
        .saturating_add(features_halo);
    let bounds = (image.width(), image.height());
    let input_rect = padded_region(core, halo, bounds);
    let mut current = BlockBuffer::load(image, input_rect, &apply_point);
    let mut scratch = BlockBuffer::blank(input_rect);
    let mut current_rect = input_rect;
    // 修补先于降噪与质感：它的输出是后续阶段看到的那份像素。
    if let Some(repair) = &stages.repair {
        apply_repair_stage(image, &mut current, input_rect, repair, &apply_point);
    }
    // V3-12：取样修复与旧圆点共用源阶段。兼容项（在段内）由求值器内的原
    // RepairResolver 处理；两种表示按各自文档互斥，不会在同一文档里累加。
    if let Some(sampled) = &stages.sampled {
        apply_sampled_repair_stage(&mut current, input_rect, sampled, &apply_point);
    }
    for (index, stage) in stage_list(ops).into_iter().enumerate() {
        // 本阶段只交付「核心 + 余下半径」，其窗口恰好落在上一步的有效区内
        let out_rect = if smooth_halo == 0 {
            stage_input_region(core, &radii, index + 1, bounds)
        } else {
            let remaining: u32 = radii[index + 1..].iter().sum();
            padded_region(core, remaining.saturating_add(smooth_halo), bounds)
        };
        apply_stage(&current, current_rect, out_rect, stage, &mut scratch)?;
        std::mem::swap(&mut current, &mut scratch);
        current_rect = out_rect;
    }
    if let Some(skin) = stages.skin {
        apply_skin_stage(
            image,
            &mut current,
            current_rect,
            core,
            skin,
            stages,
            apply_point,
        );
    }
    if let Some(portrait) = stages.portrait {
        apply_portrait_stage(
            image,
            &mut current,
            current_rect,
            core,
            portrait,
            apply_point,
        );
    }
    // V3-16：五官/头发/新妆容在 V3-15 肤质光影之后、旧妆容之前（设计 §3）。
    if let Some(features) = stages.features {
        apply_features_stage(&mut current, current_rect, core, features);
    }
    if let Some(makeup) = stages.makeup {
        for y in core.y..core.y + core.height {
            for x in core.x..core.x + core.width {
                let mut px = current.get(x, y);
                crate::makeup_mix_pixel(makeup, &mut px, x, y);
                current.set(x, y, px);
            }
        }
    }
    let mut out = Vec::with_capacity(area(core));
    for y in core.y..core.y + core.height {
        for x in core.x..core.x + core.width {
            out.push(current.get(x, y));
        }
    }
    Ok(out)
}

/// 修补阶段：按存储顺序羽化合成，重叠点后写的覆盖先写的。
///
/// 供体颜色来自工作图并应用同一套全图点算子；供体像素越界或没有颜色贡献时
/// 该点对这一像素不贡献，原值保留。目标 alpha 全程不动。
#[allow(
    clippy::cast_precision_loss,
    reason = "源尺寸远小于 2^24，u32→f32 精确"
)]
fn apply_repair_stage(
    image: &WorkingImage,
    buffer: &mut BlockBuffer,
    rect: PixelRegion,
    resolver: &RepairResolver<'_>,
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) {
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            let original = buffer.get(x, y);
            let mut rgb = [original[0], original[1], original[2]];
            for spot in resolver.spots() {
                if !resolver.footprint_intersects(spot, &rect) {
                    continue;
                }
                let weight = repair_weight(spot, x as f32 + 0.5, y as f32 + 0.5);
                if weight <= 0.0 {
                    continue;
                }
                let Some(decision) = resolver.decision(spot, apply_point) else {
                    // 无有效供体：该点旁路，原值保留
                    continue;
                };
                let Some(donor) = donor_color(image, spot, &decision, x, y, apply_point) else {
                    continue;
                };
                for channel in 0..3 {
                    rgb[channel] = rgb[channel] * (1.0 - weight) + donor[channel] * weight;
                }
            }
            buffer.set(x, y, finish(rgb, original[3]));
        }
    }
}

/// V3-12 取样修复阶段：按列表顺序合成，单项从修复前画面取样。
/// 与 [`apply_repair_stage`] 共用"供体直读工作图、跨块可见"的语义，目标 alpha 不动。
fn apply_sampled_repair_stage(
    buffer: &mut BlockBuffer,
    rect: PixelRegion,
    resolver: &crate::sampled_repair::SampledRepairResolver<'_>,
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) {
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            if !resolver.footprint_intersects(x, y) {
                continue;
            }
            let original = buffer.get(x, y);
            let rgb = resolver.color_at(x, y, [original[0], original[1], original[2]], apply_point);
            buffer.set(x, y, finish(rgb, original[3]));
        }
    }
}

/// C15 的限域精修阶段：先用「C08 后、C15 前」的同一份输入处理祛瑕点，
/// 再按有效皮肤权重做保纹理柔肤和独立肤色；保护区与该范围外像素不动。
#[allow(
    clippy::too_many_lines,
    clippy::collapsible_if,
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "坐标与半径来自已校验的 S 网格，权重与增益的中间量按设计公式求值"
)]
fn apply_skin_stage(
    image: &WorkingImage,
    buffer: &mut BlockBuffer,
    rect: PixelRegion,
    core: PixelRegion,
    binding: &crate::SkinBinding,
    stages: &SourceStages<'_>,
    apply_point: &dyn Fn(&mut [f32; 3], u32, u32),
) {
    let params = binding.params();
    // 1) 限域点祛瑕：同一不可变输入上按冻结的供体坐标取色，按稳定 ID 顺序叠加。
    for spot in binding.spots() {
        let Some((donor_x, donor_y)) = spot.donor else {
            continue;
        };
        if donor_x < 0.0
            || donor_y < 0.0
            || donor_x >= image.width() as f32
            || donor_y >= image.height() as f32
        {
            continue;
        }
        let donor = post_c08_pixel(image, donor_x as u32, donor_y as u32, stages, apply_point);
        let Some(donor) = donor else { continue };
        let x0 = core.x.max((spot.x - spot.radius).max(0.0) as u32);
        let x1 = (core.x + core.width).min((spot.x + spot.radius) as u32 + 1);
        let y0 = core.y.max((spot.y - spot.radius).max(0.0) as u32);
        let y1 = (core.y + core.height).min((spot.y + spot.radius) as u32 + 1);
        for y in y0..y1.min(image.height()) {
            for x in x0..x1.min(image.width()) {
                let distance = ((x as f32 + 0.5 - spot.x).hypot(y as f32 + 0.5 - spot.y)).abs();
                if distance >= spot.radius {
                    continue;
                }
                let weight = crate::skin_weight_at_pixel(binding, x, y);
                let alpha = (1.0 - distance / spot.radius) * weight;
                if alpha <= 0.0 {
                    continue;
                }
                let px = buffer.get(x, y);
                if px[3] <= 0.0 {
                    continue;
                }
                buffer.set(
                    x,
                    y,
                    [
                        px[0] + (donor[0] - px[0]) * alpha,
                        px[1] + (donor[1] - px[1]) * alpha,
                        px[2] + (donor[2] - px[2]) * alpha,
                        px[3],
                    ],
                );
            }
        }
    }
    if params.smooth <= 0.0 && params.cool_warm == 0.0 && params.reduce_red <= 0.0 {
        return;
    }
    // 2) 保纹理柔肤：以有效皮肤权重作分母，分别求小／大半径亮度均值。
    let width = rect.width as usize;
    let height = rect.height as usize;
    let stride = width + 1;
    let mut sum = vec![0.0f64; stride * (height + 1)];
    let mut weight_sum = vec![0.0f64; stride * (height + 1)];
    for row in 0..height {
        for col in 0..width {
            let x = rect.x + col as u32;
            let y = rect.y + row as u32;
            let weight = crate::skin_weight_at_pixel(binding, x, y);
            let px = buffer.get(x, y);
            let value = if px[3] > 0.0 {
                f64::from(luma(px)) * f64::from(weight)
            } else {
                0.0
            };
            sum[(row + 1) * stride + col + 1] =
                value + sum[row * stride + col + 1] + sum[(row + 1) * stride + col]
                    - sum[row * stride + col];
            weight_sum[(row + 1) * stride + col + 1] = f64::from(weight)
                + weight_sum[row * stride + col + 1]
                + weight_sum[(row + 1) * stride + col]
                - weight_sum[row * stride + col];
        }
    }
    let mean_with = |x: u32, y: u32, radius: u32| -> Option<f64> {
        let col = x.checked_sub(rect.x)? as usize;
        let row = y.checked_sub(rect.y)? as usize;
        if col >= width || row >= height {
            return None;
        }
        let r = radius as usize;
        let x0 = col.saturating_sub(r);
        let y0 = row.saturating_sub(r);
        let x1 = (col + r + 1).min(width);
        let y1 = (row + r + 1).min(height);
        let total = sum[y1 * stride + x1] - sum[y0 * stride + x1] - sum[y1 * stride + x0]
            + sum[y0 * stride + x0];
        let weight = weight_sum[y1 * stride + x1]
            - weight_sum[y0 * stride + x1]
            - weight_sum[y1 * stride + x0]
            + weight_sum[y0 * stride + x0];
        if weight <= 1e-6 {
            None
        } else {
            Some(total / weight)
        }
    };
    for y in core.y..core.y + core.height {
        for x in core.x..core.x + core.width {
            let weight = crate::skin_weight_at_pixel(binding, x, y);
            if weight <= 0.0 {
                continue;
            }
            let px = buffer.get(x, y);
            if px[3] <= 0.0 {
                continue;
            }
            let mut rgb = [px[0], px[1], px[2]];
            if params.smooth > 0.0 {
                if let (Some(small), Some(large)) = (
                    mean_with(x, y, 2),
                    mean_with(x, y, crate::SKIN_SMOOTH_RADIUS),
                ) {
                    let delta =
                        ((large - small) * f64::from(params.smooth) * f64::from(weight)) as f32;
                    let delta = delta.clamp(-0.02, 0.02);
                    for channel in &mut rgb {
                        *channel = (*channel + delta).max(0.0);
                    }
                }
            }
            // 肤色：冷暖与减红按有效权重分别作用，不把肤色拉向固定目标。
            let warm = params.cool_warm * weight;
            let red = params.reduce_red * weight;
            let gain_r = (1.0 + warm * 0.04 - red * 0.10).max(0.5);
            let gain_b = (1.0 - warm * 0.06).max(0.5);
            let gain_g = 1.0 + warm * 0.01 - red * 0.02;
            buffer.set(
                x,
                y,
                [rgb[0] * gain_r, rgb[1] * gain_g, rgb[2] * gain_b, px[3]],
            );
        }
    }
}

/// V3-15 逐人精修阶段：肤质（保纹理平滑 + 恢复）、肤色、光影按固定顺序合成。
/// 同一人按皮肤×(1−保护) 的有效权重作用；软重叠按条目稳定顺序逐人叠加。
#[allow(
    clippy::too_many_lines,
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "坐标与半径来自已校验的 S 网格，权重与增益按设计公式求值"
)]
fn apply_portrait_stage(
    image: &WorkingImage,
    buffer: &mut BlockBuffer,
    rect: PixelRegion,
    core: PixelRegion,
    binding: &crate::PortraitBinding,
    apply_point: &dyn Fn(&mut [f32; 3], u32, u32),
) {
    let _ = (image, apply_point); // 恢复笔迹在 2.1 的绑定阶段已烘焙进覆盖；此处只求值。
    // 1) 肤质：对每个有平滑的条目做双尺度积分表，压低斑驳、保留细纹理残差。
    let width = rect.width as usize;
    let height = rect.height as usize;
    for bound in binding.entries() {
        let entry = bound.entry();
        if !entry.enabled || !entry.texture_enabled || entry.texture.is_neutral() {
            continue;
        }
        let smooth = entry.texture.smooth;
        let stride = width + 1;
        let mut sum = vec![0.0f64; stride * (height + 1)];
        let mut weight_sum = vec![0.0f64; stride * (height + 1)];
        for row in 0..height {
            for col in 0..width {
                let x = rect.x + col as u32;
                let y = rect.y + row as u32;
                let weight = bound.texture_weight_at_pixel(x, y);
                let px = buffer.get(x, y);
                let value = if px[3] > 0.0 {
                    f64::from(luma(px)) * f64::from(weight)
                } else {
                    0.0
                };
                sum[(row + 1) * stride + col + 1] =
                    value + sum[row * stride + col + 1] + sum[(row + 1) * stride + col]
                        - sum[row * stride + col];
                weight_sum[(row + 1) * stride + col + 1] = f64::from(weight)
                    + weight_sum[row * stride + col + 1]
                    + weight_sum[row * stride + col]
                    - weight_sum[row * stride + col];
            }
        }
        let mean_with = |x: u32, y: u32, radius: u32| -> Option<f64> {
            let col = x.checked_sub(rect.x)? as usize;
            let row = y.checked_sub(rect.y)? as usize;
            if col >= width || row >= height {
                return None;
            }
            let r = radius as usize;
            let x0 = col.saturating_sub(r);
            let y0 = row.saturating_sub(r);
            let x1 = (col + r + 1).min(width);
            let y1 = (row + r + 1).min(height);
            let total = sum[y1 * stride + x1] - sum[y0 * stride + x1] - sum[y1 * stride + x0]
                + sum[y0 * stride + x0];
            let weight = weight_sum[y1 * stride + x1]
                - weight_sum[y0 * stride + x1]
                - weight_sum[y1 * stride + x0]
                + weight_sum[y0 * stride + x0];
            if weight <= 1e-6 {
                None
            } else {
                Some(total / weight)
            }
        };
        for y in core.y..core.y + core.height {
            for x in core.x..core.x + core.width {
                let weight = bound.texture_weight_at_pixel(x, y);
                if weight <= 0.0 {
                    continue;
                }
                let px = buffer.get(x, y);
                if px[3] <= 0.0 {
                    continue;
                }
                if let (Some(small), Some(large)) = (
                    mean_with(x, y, 2),
                    mean_with(x, y, crate::SKIN_SMOOTH_RADIUS),
                ) {
                    let delta = ((large - small) * f64::from(smooth) * f64::from(weight)) as f32;
                    let delta = delta.clamp(-0.02, 0.02);
                    let mut rgb = [px[0], px[1], px[2]];
                    for channel in &mut rgb {
                        *channel = (*channel + delta).max(0.0);
                    }
                    buffer.set(x, y, [rgb[0], rgb[1], rgb[2], px[3]]);
                }
            }
        }
    }
    // 2) 肤色 + 光影：逐人按稳定顺序在已有像素上合成；恢复/保护/范围外的像素保持原样。
    for y in core.y..core.y + core.height {
        for x in core.x..core.x + core.width {
            let mut px = buffer.get(x, y);
            crate::portrait_mix_pixel(binding, &mut px, x, y);
            buffer.set(x, y, px);
        }
    }
}

/// V3-16 五官/头发/妆容阶段。
///
/// 虹膜细节与唇纹的"细节残差"必须在完成前序肤质/肤色/光影的像素上取局部参考：
/// 先用积分表在有效邻域算亮度均值，再对绑定内的对应部位按残差做受限增强或柔化。
/// 邻域窗口在 [`process_core_dyn`] 里由 `features_halo` 向上游累计，保证局部取景与
/// 整图在同一源区域读到相同的前序像素，块边界不出现缝（审阅 R5）。
/// 其余部位（眼白、牙、发、妆容）是逐像素算子，直接走 [`crate::features_mix_pixel`]。
#[allow(
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "细节残差为有界增益，坐标来自已校验的 S 网格"
)]
fn apply_features_stage(
    buffer: &mut BlockBuffer,
    rect: PixelRegion,
    core: PixelRegion,
    binding: &crate::FeatureBinding,
) {
    let width = rect.width as usize;
    let height = rect.height as usize;
    let stride = width + 1;
    // 只对需要残差的部位建积分表，避免无谓开销。
    let detail_items: Vec<&crate::BoundFeature> = binding
        .items()
        .iter()
        .filter(|item| {
            matches!(item.params, crate::FeatureValues::Eye(crate::EyeParams { iris_detail, .. }) if iris_detail > 0.0)
                || matches!(item.params, crate::FeatureValues::Lip(crate::LipParams { wrinkle, .. }) if wrinkle.abs() > 0.0)
        })
        .collect();
    if !detail_items.is_empty() {
        let mut sum = vec![0.0f64; stride * (height + 1)];
        let mut weight_sum = vec![0.0f64; stride * (height + 1)];
        for row in 0..height {
            for col in 0..width {
                let x = rect.x + col as u32;
                let y = rect.y + row as u32;
                let px = buffer.get(x, y);
                // 细节参考只看有有效前序像素的位置；权重在此统一为 1（残差是局部纹理量）。
                let valid = if px[3] > 0.0 { 1.0 } else { 0.0 };
                let value = if px[3] > 0.0 {
                    f64::from(luma(px))
                } else {
                    0.0
                };
                sum[(row + 1) * stride + col + 1] =
                    value + sum[row * stride + col + 1] + sum[(row + 1) * stride + col]
                        - sum[row * stride + col];
                weight_sum[(row + 1) * stride + col + 1] =
                    valid + weight_sum[row * stride + col + 1] + weight_sum[row * stride + col]
                        - weight_sum[row * stride + col];
            }
        }
        let mean_at = |x: u32, y: u32, radius: u32| -> Option<f64> {
            let col = x.checked_sub(rect.x)? as usize;
            let row = y.checked_sub(rect.y)? as usize;
            if col >= width || row >= height {
                return None;
            }
            let r = radius as usize;
            let x0 = col.saturating_sub(r);
            let y0 = row.saturating_sub(r);
            let x1 = (col + r + 1).min(width);
            let y1 = (row + r + 1).min(height);
            let total = sum[y1 * stride + x1] - sum[y0 * stride + x1] - sum[y1 * stride + x0]
                + sum[y0 * stride + x0];
            let weight = weight_sum[y1 * stride + x1]
                - weight_sum[y0 * stride + x1]
                - weight_sum[y1 * stride + x0]
                + weight_sum[y0 * stride + x0];
            if weight <= 1e-6 {
                None
            } else {
                Some(total / weight)
            }
        };
        for item in &detail_items {
            let strength = match item.params {
                crate::FeatureValues::Eye(crate::EyeParams { iris_detail, .. }) => iris_detail,
                crate::FeatureValues::Lip(crate::LipParams { wrinkle, .. }) => wrinkle,
                _ => 0.0,
            };
            if strength.abs() <= 0.0 {
                continue;
            }
            for y in core.y..core.y + core.height {
                for x in core.x..core.x + core.width {
                    let w = item.weight_at_pixel(x, y);
                    if w <= 0.0 {
                        continue;
                    }
                    let Some(mean) = mean_at(x, y, crate::SKIN_SMOOTH_RADIUS) else {
                        continue;
                    };
                    let px = buffer.get(x, y);
                    if px[3] <= 0.0 {
                        continue;
                    }
                    let luma_now = f64::from(luma(px));
                    // 细节残差 = 当前亮度 − 邻域均值；正增强、负柔化，均受限。
                    let delta = ((luma_now - mean) * f64::from(strength) * f64::from(w)) as f32;
                    let delta = delta.clamp(-0.06, 0.06);
                    let mut rgb = [px[0], px[1], px[2]];
                    for channel in &mut rgb {
                        *channel = (*channel + delta).max(0.0);
                    }
                    buffer.set(x, y, [rgb[0], rgb[1], rgb[2], px[3]]);
                }
            }
        }
    }
    // 逐像素算子：眼白、牙、发、妆容；细节部位在残差之后也走一次（其余参数为零时无操作）。
    for y in core.y..core.y + core.height {
        for x in core.x..core.x + core.width {
            let mut px = buffer.get(x, y);
            crate::features_mix_pixel(binding, &mut px, x, y);
            buffer.set(x, y, px);
        }
    }
}

/// 取「C08 后、C15 前」的一枚像素：用小核心重跑同一套点算子与源阶段，
/// 不物化整张中间图；供祛瑕点按原票读取安全供体。
fn post_c08_pixel(
    image: &WorkingImage,
    x: u32,
    y: u32,
    stages: &SourceStages<'_>,
    apply_point: &dyn Fn(&mut [f32; 3], u32, u32),
) -> Option<[f32; 4]> {
    let upstream = SourceStages {
        ops: stages.ops,
        repair: stages
            .repair
            .as_ref()
            .map(|resolver| RepairResolver::new(image, resolver.spots())),
        // C15 祛瑕点读取的是 C08 前框的同一份输入；取样修复（V3-12）也在 C08 阶段，
        // 但这里只需上游点算子与邻域，避免把修复结果当作祛瑕供体再处理一次。
        sampled: None,
        cancel: None,
        skin: None,
        makeup: None,
        portrait: None,
        features: None,
    };
    let core = PixelRegion {
        x,
        y,
        width: 1,
        height: 1,
    };
    process_core_dyn(image, core, &upstream, apply_point)
        .ok()?
        .first()
        .copied()
}

#[derive(Debug, Clone, Copy)]
enum StageKind {
    Denoise,
    Dehaze,
    Clarity,
    Texture,
    Sharpen,
}

#[derive(Debug, Clone, Copy)]
struct Stage {
    kind: StageKind,
    amount: f32,
    radius: u32,
}

fn stage_list(ops: NeighborhoodOps) -> Vec<Stage> {
    let mut list = Vec::new();
    if ops.denoise != 0.0 {
        list.push(Stage {
            kind: StageKind::Denoise,
            amount: ops.denoise,
            radius: DENOISE_RADIUS,
        });
    }
    if ops.dehaze != 0.0 {
        list.push(Stage {
            kind: StageKind::Dehaze,
            amount: ops.dehaze,
            radius: DEHAZE_RADIUS,
        });
    }
    if ops.clarity != 0.0 {
        list.push(Stage {
            kind: StageKind::Clarity,
            amount: ops.clarity,
            radius: CLARITY_RADIUS,
        });
    }
    if ops.texture != 0.0 {
        list.push(Stage {
            kind: StageKind::Texture,
            amount: ops.texture,
            radius: TEXTURE_RADIUS,
        });
    }
    if ops.sharpen != 0.0 {
        list.push(Stage {
            kind: StageKind::Sharpen,
            amount: ops.sharpen,
            radius: SHARPEN_RADIUS,
        });
    }
    list
}

/// 一块带 halo 的 RGBA 工作缓冲；坐标一律用源坐标。
struct BlockBuffer {
    rect: PixelRegion,
    pixels: Vec<[f32; 4]>,
}

impl BlockBuffer {
    fn load(
        image: &WorkingImage,
        rect: PixelRegion,
        point: &impl Fn(&mut [f32; 3], u32, u32),
    ) -> Self {
        let mut pixels = Vec::with_capacity(area(rect));
        for y in rect.y..rect.y + rect.height {
            for x in rect.x..rect.x + rect.width {
                let source = image.pixel(x, y).unwrap_or([0.0; 4]);
                let mut rgb = [source[0], source[1], source[2]];
                if source[3] == 0.0 {
                    rgb = [0.0; 3];
                } else {
                    point(&mut rgb, x, y);
                }
                pixels.push([rgb[0], rgb[1], rgb[2], source[3]]);
            }
        }
        Self { rect, pixels }
    }

    fn blank(rect: PixelRegion) -> Self {
        Self {
            rect,
            pixels: vec![[0.0; 4]; area(rect)],
        }
    }

    fn get(&self, x: u32, y: u32) -> [f32; 4] {
        debug_assert!(x >= self.rect.x && x < self.rect.x + self.rect.width);
        debug_assert!(y >= self.rect.y && y < self.rect.y + self.rect.height);
        let index =
            ((y - self.rect.y) as usize) * (self.rect.width as usize) + (x - self.rect.x) as usize;
        self.pixels[index]
    }

    fn set(&mut self, x: u32, y: u32, value: [f32; 4]) {
        let index =
            ((y - self.rect.y) as usize) * (self.rect.width as usize) + (x - self.rect.x) as usize;
        self.pixels[index] = value;
    }
}

fn area(rect: PixelRegion) -> usize {
    (rect.width as usize).saturating_mul(rect.height as usize)
}

/// 在一个阶段的有效区上求值并写进另一块缓冲；alpha 不变，`A=0` 归零。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "标量与增益的中间量按设计公式求值，落回 f32 的值域由工作图约定限制"
)]
#[allow(
    clippy::too_many_lines,
    reason = "五个邻域阶段各自的窗口取样写在一个函数里，拆开反而更难对照"
)]
fn apply_stage(
    input: &BlockBuffer,
    input_rect: PixelRegion,
    out_rect: PixelRegion,
    stage: Stage,
    out: &mut BlockBuffer,
) -> Result<(), ExecError> {
    match stage.kind {
        StageKind::Denoise => {
            // 双边：空间高斯 × 亮度相似度，边缘不被抹平。
            let radius = i64::from(stage.radius);
            for y in out_rect.y..out_rect.y + out_rect.height {
                for x in out_rect.x..out_rect.x + out_rect.width {
                    let px = input.get(x, y);
                    let base = luma(px);
                    let mut sum = [0f64; 3];
                    let mut weight = 0f64;
                    for dy in -radius..=radius {
                        for dx in -radius..=radius {
                            let Some((sx, sy)) =
                                in_rect(input_rect, i64::from(x) + dx, i64::from(y) + dy)
                            else {
                                continue;
                            };
                            let sample = input.get(sx, sy);
                            if sample[3] == 0.0 {
                                // 全透明样本不提供颜色
                                continue;
                            }
                            let spatial = spatial_weight(dx, dy, radius);
                            let diff = f64::from(luma(sample)) - f64::from(base);
                            let range =
                                (-(diff * diff) / (2.0 * DENOISE_SIGMA * DENOISE_SIGMA)).exp();
                            let w = spatial * range;
                            for channel in 0..3 {
                                sum[channel] += w * f64::from(sample[channel]);
                            }
                            weight += w;
                        }
                    }
                    let rgb = if weight > 0.0 {
                        [
                            (sum[0] / weight) as f32,
                            (sum[1] / weight) as f32,
                            (sum[2] / weight) as f32,
                        ]
                    } else {
                        [px[0], px[1], px[2]]
                    };
                    out.set(x, y, finish(rgb, px[3]));
                }
            }
        }
        StageKind::Dehaze => {
            let veil = box_mean_in(input, input_rect, out_rect, stage.radius, min_channel)?;
            for (index, y) in (out_rect.y..out_rect.y + out_rect.height).enumerate() {
                for (column, x) in (out_rect.x..out_rect.x + out_rect.width).enumerate() {
                    let px = input.get(x, y);
                    let value = luma(px);
                    let veil_value = f64::from(veil[index * out_rect.width as usize + column]);
                    let coefficient = 0.32
                        * f64::from(stage.amount)
                        * smoothstep(0.08, 0.55, veil_value)
                        * smoothstep(0.02, 0.12, f64::from(value))
                        * (1.0 - smoothstep(0.78, 0.98, f64::from(value)));
                    let mut rgb = [0f32; 3];
                    for channel in 0..3 {
                        let channel_value = f64::from(px[channel]);
                        rgb[channel] = (channel_value + coefficient * (channel_value - 1.0)) as f32;
                    }
                    out.set(x, y, finish(rgb, px[3]));
                }
            }
        }
        StageKind::Clarity => {
            let fine = box_mean_in(input, input_rect, out_rect, 2, luma)?;
            let coarse = box_mean_in(input, input_rect, out_rect, stage.radius, luma)?;
            for (index, y) in (out_rect.y..out_rect.y + out_rect.height).enumerate() {
                for (column, x) in (out_rect.x..out_rect.x + out_rect.width).enumerate() {
                    let px = input.get(x, y);
                    let value = luma(px);
                    let delta = f64::from(stage.amount)
                        * 0.60
                        * smoothstep(0.08, 0.22, f64::from(value))
                        * (1.0 - smoothstep(0.65, 0.90, f64::from(value)))
                        * (f64::from(fine[index * out_rect.width as usize + column])
                            - f64::from(coarse[index * out_rect.width as usize + column]));
                    let rgb = [
                        (f64::from(px[0]) + delta) as f32,
                        (f64::from(px[1]) + delta) as f32,
                        (f64::from(px[2]) + delta) as f32,
                    ];
                    out.set(x, y, finish(rgb, px[3]));
                }
            }
        }
        StageKind::Texture => {
            let fine = box_mean_in(input, input_rect, out_rect, stage.radius, luma)?;
            for (index, y) in (out_rect.y..out_rect.y + out_rect.height).enumerate() {
                for (column, x) in (out_rect.x..out_rect.x + out_rect.width).enumerate() {
                    let px = input.get(x, y);
                    let delta = 0.45
                        * f64::from(stage.amount)
                        * (f64::from(luma(px))
                            - f64::from(fine[index * out_rect.width as usize + column]));
                    let rgb = [
                        (f64::from(px[0]) + delta) as f32,
                        (f64::from(px[1]) + delta) as f32,
                        (f64::from(px[2]) + delta) as f32,
                    ];
                    out.set(x, y, finish(rgb, px[3]));
                }
            }
        }
        StageKind::Sharpen => {
            // 小半径亮度残差：软阈值先压掉低幅噪点，再限幅防边缘过冲；只改亮度，色度不动。
            for y in out_rect.y..out_rect.y + out_rect.height {
                for x in out_rect.x..out_rect.x + out_rect.width {
                    let px = input.get(x, y);
                    let base = luma(px);
                    let mut blur = 0f64;
                    let mut weight = 0f64;
                    for dy in -1i64..=1 {
                        for dx in -1i64..=1 {
                            let Some((sx, sy)) =
                                in_rect(input_rect, i64::from(x) + dx, i64::from(y) + dy)
                            else {
                                continue;
                            };
                            let w = if dx == 0 && dy == 0 {
                                4.0
                            } else if dx == 0 || dy == 0 {
                                2.0
                            } else {
                                1.0
                            };
                            blur += w * f64::from(luma(input.get(sx, sy)));
                            weight += w;
                        }
                    }
                    let blur = blur / weight;
                    let high = f64::from(base) - blur;
                    let shrunk = if high.abs() <= SHARPEN_THRESHOLD {
                        0.0
                    } else {
                        high - high.signum() * SHARPEN_THRESHOLD
                    };
                    let capped = shrunk.clamp(-SHARPEN_LIMIT, SHARPEN_LIMIT);
                    let delta = f64::from(stage.amount) * capped;
                    let scale = if f64::from(base) > 1e-6 {
                        (f64::from(base) + delta) / f64::from(base)
                    } else {
                        1.0
                    };
                    let rgb = [
                        (f64::from(px[0]) * scale) as f32,
                        (f64::from(px[1]) * scale) as f32,
                        (f64::from(px[2]) * scale) as f32,
                    ];
                    out.set(x, y, finish(rgb, px[3]));
                }
            }
        }
    }
    Ok(())
}

/// 邻域访问是否落在输入矩形内；落在外面返回 `None`（源边自然截窗）。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "已判过落在矩形内，坐标非负且不超过 u32"
)]
fn in_rect(rect: PixelRegion, x: i64, y: i64) -> Option<(u32, u32)> {
    let x0 = i64::from(rect.x);
    let y0 = i64::from(rect.y);
    let x1 = i64::from(rect.x + rect.width);
    let y1 = i64::from(rect.y + rect.height);
    if x < x0 || y < y0 || x >= x1 || y >= y1 {
        return None;
    }
    Some((x as u32, y as u32))
}

/// 空间权重：各轴一维高斯，累加时归一。
#[allow(clippy::cast_precision_loss, reason = "半径远小于 2^24，i64→f64 精确")]
fn spatial_weight(dx: i64, dy: i64, radius: i64) -> f64 {
    fn axis(v: i64, radius: i64) -> f64 {
        let x = v as f64 / (radius as f64 + 1.0);
        (-0.5 * x * x).exp()
    }
    axis(dx, radius) * axis(dy, radius)
}

fn finish(rgb: [f32; 3], alpha: f32) -> [f32; 4] {
    if alpha == 0.0 {
        [0.0, 0.0, 0.0, 0.0]
    } else {
        [rgb[0], rgb[1], rgb[2], alpha]
    }
}

fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

fn min_channel(px: [f32; 4]) -> f32 {
    px[0].min(px[1]).min(px[2])
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn box_mean_in(
    input: &BlockBuffer,
    input_rect: PixelRegion,
    core: PixelRegion,
    radius: u32,
    select: impl Fn([f32; 4]) -> f32,
) -> Result<Vec<f32>, ExecError> {
    box_mean_with(input_rect, core, radius, |x, y| input.get(x, y), select)
}

/// 滑动窗方窗平均的通用内核：按 `read` 取像素，源边由 `input` 截窗。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::float_arithmetic,
    reason = "窗口坐标已由调用方裁进源边界；中间量用 f64，落回 f32 的值域由工作图约定限制"
)]
fn box_mean_with(
    input: PixelRegion,
    core: PixelRegion,
    radius: u32,
    read: impl Fn(u32, u32) -> [f32; 4],
    select: impl Fn([f32; 4]) -> f32,
) -> Result<Vec<f32>, ExecError> {
    let input_left = i64::from(input.x);
    let input_top = i64::from(input.y);
    let input_right = input_left + i64::from(input.width);
    let input_bottom = input_top + i64::from(input.height);
    let core_left = i64::from(core.x);
    let core_top = i64::from(core.y);
    let core_w = usize::try_from(core.width).map_err(|_| ExecError::Overflow)?;
    let core_h = usize::try_from(core.height).map_err(|_| ExecError::Overflow)?;
    let input_w = usize::try_from(input.width).map_err(|_| ExecError::Overflow)?;
    let r = i64::from(radius);

    let mut out = vec![0f32; core_w * core_h];
    let mut col_value = vec![0f64; input_w];
    let mut col_weight = vec![0f64; input_w];

    // 当前核心行在源行坐标上的纵窗
    let first_lo = (core_top - r).max(input_top);
    let first_hi = (core_top + r).min(input_bottom - 1);
    for sy in first_lo..=first_hi {
        accumulate_row(
            input,
            sy as usize,
            1.0,
            &read,
            &select,
            &mut col_value,
            &mut col_weight,
        );
    }

    for oy in 0..core_h {
        let abs_y = core_top + i64::try_from(oy).map_err(|_| ExecError::Overflow)?;
        let mut sum_value = 0f64;
        let mut sum_weight = 0f64;
        let lo = (core_left - r).max(input_left);
        let hi = (core_left + r).min(input_right - 1);
        for sx in lo..=hi {
            let index = (sx - input_left) as usize;
            sum_value += col_value[index];
            sum_weight += col_weight[index];
        }
        for ox in 0..core_w {
            out[oy * core_w + ox] = if sum_weight > 0.0 {
                (sum_value / sum_weight) as f32
            } else {
                0.0
            };
            let ox_i64 = i64::try_from(ox).map_err(|_| ExecError::Overflow)?;
            let add = core_left + ox_i64 + r + 1;
            let remove = core_left + ox_i64 - r;
            if add < input_right {
                let index = (add - input_left) as usize;
                sum_value += col_value[index];
                sum_weight += col_weight[index];
            }
            if remove >= input_left {
                let index = (remove - input_left) as usize;
                sum_value -= col_value[index];
                sum_weight -= col_weight[index];
            }
        }
        // 纵窗滑到下一核心行：加下沿、减上沿
        let add_row = abs_y + r + 1;
        let remove_row = abs_y - r;
        if add_row < input_bottom {
            accumulate_row(
                input,
                add_row as usize,
                1.0,
                &read,
                &select,
                &mut col_value,
                &mut col_weight,
            );
        }
        if remove_row >= input_top {
            accumulate_row(
                input,
                remove_row as usize,
                -1.0,
                &read,
                &select,
                &mut col_value,
                &mut col_weight,
            );
        }
    }
    Ok(out)
}

/// 把源行 `sy` 的乘 alpha 标量与 alpha 本身加进（或移出）列累计。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "列累计的中间量用 f64；行的加入与移除使用同一算法，减法可逐位抵消"
)]
fn accumulate_row(
    input: PixelRegion,
    sy: usize,
    sign: f64,
    read: &impl Fn(u32, u32) -> [f32; 4],
    select: &impl Fn([f32; 4]) -> f32,
    col_value: &mut [f64],
    col_weight: &mut [f64],
) {
    for (col, (value, weight)) in col_value.iter_mut().zip(col_weight.iter_mut()).enumerate() {
        let x = input.x + u32::try_from(col).unwrap_or(u32::MAX);
        let px = read(x, u32::try_from(sy).unwrap_or(u32::MAX));
        let alpha = f64::from(px[3]);
        *value += sign * f64::from(select(px)) * alpha;
        *weight += sign * alpha;
    }
}

#[cfg(test)]
mod tests;

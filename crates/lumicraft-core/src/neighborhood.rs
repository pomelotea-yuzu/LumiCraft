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
    /// C15：已核对的确认皮肤输入；只在活跃精修存在时装配。
    pub skin: Option<&'a crate::SkinBinding>,
    /// C17：已核对的美妆输入；只在两项强度非零时装配。
    pub makeup: Option<&'a crate::MakeupBinding>,
    /// 执行期的中止检查：在源块之间与修补候选之间被查询。
    pub cancel: Option<&'a dyn Fn() -> bool>,
}

impl core::fmt::Debug for SourceStages<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SourceStages")
            .field("ops", &self.ops)
            .field("repair", &self.repair.is_some())
            .field("skin", &self.skin.is_some())
            .field("makeup", &self.makeup.is_some())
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
        if ops.is_identity() && spots.is_empty() && skin.is_none() && makeup.is_none() {
            return None;
        }
        Some(Self {
            ops,
            repair: if spots.is_empty() {
                None
            } else {
                Some(RepairResolver::new(input, spots))
            },
            skin,
            makeup,
            cancel: None,
        })
    }

    /// 这次执行是否已被要求中止。
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|check| check())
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
    apply_point: impl Fn(&mut [f32; 3]),
) -> Result<Vec<[f32; 4]>, ExecError> {
    process_core_dyn(image, core, stages, &apply_point)
}

fn process_core_dyn(
    image: &WorkingImage,
    core: PixelRegion,
    stages: &SourceStages<'_>,
    apply_point: &dyn Fn(&mut [f32; 3]),
) -> Result<Vec<[f32; 4]>, ExecError> {
    // 块之间可中止：被要求停手时不产出半块像素。
    if stages.is_cancelled() {
        return Err(ExecError::Cancelled);
    }
    let ops = stages.ops;
    let radii = ops.radii();
    // C15：柔肤的小／大半径还要额外读到前序块；不为区域请求物化整图。
    let skin_halo = if stages.skin.is_some() {
        crate::SKIN_HALO
    } else {
        0
    };
    let halo = ops.total_halo().saturating_add(skin_halo);
    let bounds = (image.width(), image.height());
    let input_rect = padded_region(core, halo, bounds);
    let mut current = BlockBuffer::load(image, input_rect, &apply_point);
    let mut scratch = BlockBuffer::blank(input_rect);
    let mut current_rect = input_rect;
    // 修补先于降噪与质感：它的输出是后续阶段看到的那份像素。
    if let Some(repair) = &stages.repair {
        apply_repair_stage(image, &mut current, input_rect, repair, &apply_point);
    }
    for (index, stage) in stage_list(ops).into_iter().enumerate() {
        // 本阶段只交付「核心 + 余下半径」，其窗口恰好落在上一步的有效区内
        let out_rect = if skin_halo == 0 {
            stage_input_region(core, &radii, index + 1, bounds)
        } else {
            let remaining: u32 = radii[index + 1..].iter().sum();
            padded_region(core, remaining.saturating_add(skin_halo), bounds)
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
    apply_point: &impl Fn(&mut [f32; 3]),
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
    apply_point: &dyn Fn(&mut [f32; 3]),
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

/// 取「C08 后、C15 前」的一枚像素：用小核心重跑同一套点算子与源阶段，
/// 不物化整张中间图；供祛瑕点按原票读取安全供体。
fn post_c08_pixel(
    image: &WorkingImage,
    x: u32,
    y: u32,
    stages: &SourceStages<'_>,
    apply_point: &dyn Fn(&mut [f32; 3]),
) -> Option<[f32; 4]> {
    let upstream = SourceStages {
        ops: stages.ops,
        repair: stages
            .repair
            .as_ref()
            .map(|resolver| RepairResolver::new(image, resolver.spots())),
        cancel: None,
        skin: None,
        makeup: None,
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
    fn load(image: &WorkingImage, rect: PixelRegion, point: &impl Fn(&mut [f32; 3])) -> Self {
        let mut pixels = Vec::with_capacity(area(rect));
        for y in rect.y..rect.y + rect.height {
            for x in rect.x..rect.x + rect.width {
                let source = image.pixel(x, y).unwrap_or([0.0; 4]);
                let mut rgb = [source[0], source[1], source[2]];
                if source[3] == 0.0 {
                    rgb = [0.0; 3];
                } else {
                    point(&mut rgb);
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
mod tests {
    #![allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        clippy::float_cmp
    )]

    use super::*;

    /// alpha 含 0、1/65535、0.5、1；右下角整块全透明。
    fn pattern_image(width: u32, height: u32) -> WorkingImage {
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let transparent = x >= width - 10 && y >= height - 10;
                let alpha = if transparent {
                    0.0
                } else {
                    match (x + y) % 5 {
                        0 => 1.0 / 65535.0,
                        1 => 0.5,
                        2 => 0.0,
                        _ => 1.0,
                    }
                };
                let red = 0.05 + 0.9 * f64::from(x) / f64::from(width - 1);
                let green = 0.1 + 0.8 * f64::from(y) / f64::from(height - 1);
                let blue = 0.5 * red + 0.25 * green;
                image.set_pixel(x, y, [red as f32, green as f32, blue as f32, alpha]);
            }
        }
        image.normalize_fully_transparent();
        image
    }

    /// 独立双精度参考：逐像素直接截窗求和。
    fn direct_box_mean(image: &WorkingImage) -> (Vec<f64>, u32) {
        let (w, h) = (image.width(), image.height());
        let radius = 3u32;
        let r = i64::from(radius);
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..i64::from(h) {
            for x in 0..i64::from(w) {
                let (mut value, mut weight) = (0f64, 0f64);
                for sy in (y - r).max(0)..=(y + r).min(i64::from(h) - 1) {
                    for sx in (x - r).max(0)..=(x + r).min(i64::from(w) - 1) {
                        let px = image.pixel(sx as u32, sy as u32).unwrap();
                        let alpha = f64::from(px[3]);
                        value += f64::from(min_channel(px)) * alpha;
                        weight += alpha;
                    }
                }
                out.push(if weight > 0.0 { value / weight } else { 0.0 });
            }
        }
        (out, radius)
    }

    #[test]
    fn block_cores_tile_the_source_and_halo_clips_at_edges() {
        let bounds = (800u32, 400u32);
        let cores = block_cores(bounds);
        assert_eq!(cores.len(), 16, "4×4 块；末行末列不满");
        let mut seen = vec![0u8; (bounds.0 * bounds.1) as usize];
        let mut area = 0u64;
        for core in &cores {
            area += u64::from(core.width) * u64::from(core.height);
            for y in core.y..core.y + core.height {
                for x in core.x..core.x + core.width {
                    let index = (y * bounds.0 + x) as usize;
                    assert_eq!(seen[index], 0, "块核心重叠在 ({x},{y})");
                    seen[index] = 1;
                }
            }
        }
        assert_eq!(
            area,
            u64::from(bounds.0) * u64::from(bounds.1),
            "核心必须铺满源"
        );
        let first = padded_region(cores[0], HALO_MAX, bounds);
        assert_eq!((first.x, first.y), (0, 0));
        assert_eq!(
            (first.width, first.height),
            (BLOCK_WIDTH + HALO_MAX, BLOCK_HEIGHT + HALO_MAX),
            "左上块只缺左、上两侧 halo"
        );
        let middle = padded_region(cores[5], HALO_MAX, bounds);
        assert_eq!(
            (middle.x, middle.y),
            (BLOCK_WIDTH - HALO_MAX, BLOCK_HEIGHT - HALO_MAX)
        );
        assert_eq!(
            (middle.width, middle.height),
            (BLOCK_WIDTH + 2 * HALO_MAX, BLOCK_HEIGHT + 2 * HALO_MAX),
            "内部块四侧 halo 齐全"
        );
        let corner = padded_region(cores[15], HALO_MAX, bounds);
        assert_eq!(corner.x + corner.width, bounds.0);
        assert_eq!(corner.y + corner.height, bounds.1);
    }

    #[test]
    fn box_mean_matches_direct_summation_across_block_boundaries_and_source_edges() {
        let (w, h) = (300u32, 140u32);
        let image = pattern_image(w, h);
        let (reference, radius) = direct_box_mean(&image);
        let mut stitched = vec![f32::NAN; (w * h) as usize];
        for core in block_cores((w, h)) {
            let input = padded_region(core, radius, (w, h));
            let got = box_mean_core(&image, input, core, radius, min_channel).unwrap();
            for row in 0..core.height {
                for col in 0..core.width {
                    stitched[((core.y + row) * w + core.x + col) as usize] =
                        got[(row * core.width + col) as usize];
                }
            }
        }
        for (index, expected) in reference.iter().enumerate() {
            let got = f64::from(stitched[index]);
            // 工作值按 B06 的浮点误差判定（标量面落回 f32）
            assert!(
                (got - expected).abs() <= 3e-6 * expected.abs().max(1.0),
                "像素 {index} 块拼接 {got} vs 直接求和 {expected}"
            );
        }
        // 跨 256 边界（x=255/256）与源四角的窗口都被覆盖；全透明角零权重输出 0
        let corner = stitched[((h - 1) * w + (w - 1)) as usize];
        assert_eq!(corner, 0.0, "零权重和必须输出 0");
    }

    #[test]
    fn stage_input_regions_shrink_by_each_active_radius() {
        let bounds = (800u32, 400u32);
        let core = PixelRegion {
            x: 256,
            y: 128,
            width: 256,
            height: 128,
        };
        let radii = [
            DENOISE_RADIUS,
            DEHAZE_RADIUS,
            CLARITY_RADIUS,
            TEXTURE_RADIUS,
            SHARPEN_RADIUS,
        ];
        let input0 = stage_input_region(core, &radii, 0, bounds);
        assert_eq!(
            (input0.width, input0.height),
            (BLOCK_WIDTH + 2 * HALO_MAX, BLOCK_HEIGHT + 2 * HALO_MAX)
        );
        let input1 = stage_input_region(core, &radii, 1, bounds);
        let rest = DEHAZE_RADIUS + CLARITY_RADIUS + TEXTURE_RADIUS + SHARPEN_RADIUS;
        assert_eq!(
            (input1.width, input1.height),
            (BLOCK_WIDTH + 2 * rest, BLOCK_HEIGHT + 2 * rest)
        );
        let input2 = stage_input_region(core, &radii, 2, bounds);
        let rest = CLARITY_RADIUS + TEXTURE_RADIUS + SHARPEN_RADIUS;
        assert_eq!(
            (input2.width, input2.height),
            (BLOCK_WIDTH + 2 * rest, BLOCK_HEIGHT + 2 * rest)
        );
        // 收缩只去掉外向 halo，核心始终完整
        for region in [input0, input1, input2] {
            assert!(region.x <= core.x && region.y <= core.y);
            assert!(region.x + region.width >= core.x + core.width);
            assert!(region.y + region.height >= core.y + core.height);
        }
    }

    #[test]
    fn three_texture_scratch_total_stays_within_8_mib() {
        let radii = [
            DENOISE_RADIUS,
            DEHAZE_RADIUS,
            CLARITY_RADIUS,
            TEXTURE_RADIUS,
            SHARPEN_RADIUS,
        ];
        let block = block_scratch_bytes(&radii);
        // 单阶段标量面：去雾在核心+14 上求 V；清晰度两块在核心+2 上并行
        let dehaze_w = u64::from(BLOCK_WIDTH + 2 * (CLARITY_RADIUS + TEXTURE_RADIUS));
        let dehaze_h = u64::from(BLOCK_HEIGHT + 2 * (CLARITY_RADIUS + TEXTURE_RADIUS));
        let fine_w = u64::from(BLOCK_WIDTH + 2 * TEXTURE_RADIUS);
        let fine_h = u64::from(BLOCK_HEIGHT + 2 * TEXTURE_RADIUS);
        let scalar_peak = (dehaze_w * dehaze_h * 4).max(fine_w * fine_h * 4 * 2);
        let block_peak = block + scalar_peak;
        // Full 生产行带上限 4 MiB（服务按宽高 checked 分带），带内 sRGB8 与编码行缓冲另计
        let band_cap = 4 * 1024 * 1024u64;
        let srgb_band = 29 * 9000 * 4;
        let row_scratch = IDAT_SCRATCH;
        let total = block_peak + band_cap + srgb_band + row_scratch;
        assert!(block_peak <= 4 * 1024 * 1024, "源块峰值 {block_peak}");
        assert!(total <= 8 * 1024 * 1024, "调色 scratch 总量 {total}");
        println!(
            "texture scratch: block={block_peak} B, band={band_cap} B, srgb={srgb_band} B, total={total} B"
        );
    }

    /// IDAT 块与 PNG 行滤波的暂存上界。
    const IDAT_SCRATCH: u64 = 64 * 1024 + 9000 * 4;

    #[test]
    fn block_scratch_is_absent_without_stages_and_bounded_when_all_on() {
        assert_eq!(
            block_scratch_bytes(&[]),
            0,
            "无质感路径不得预留邻域 scratch"
        );
        let all = [
            DENOISE_RADIUS,
            DEHAZE_RADIUS,
            CLARITY_RADIUS,
            TEXTURE_RADIUS,
            SHARPEN_RADIUS,
        ];
        assert_eq!(all.iter().sum::<u32>(), HALO_MAX);
        let peak = block_scratch_bytes(&all);
        assert!(peak <= 4 * 1024 * 1024, "源块峰值 {peak} 超 4 MiB");
        // 两块 354×226 RGBAf32（含复用的列累计面）
        assert_eq!(peak, 2_571_456);
        println!("source block peak (halo {HALO_MAX}): {peak} B");
    }

    fn cosine_image(width: u32, height: u32, period: f64) -> WorkingImage {
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let value = 0.35 + 0.08 * (std::f64::consts::TAU * f64::from(x) / period).cos();
                #[allow(clippy::cast_possible_truncation)]
                image.set_pixel(x, y, [value as f32, value as f32, value as f32, 1.0]);
            }
        }
        image
    }

    fn flat_image(width: u32, height: u32, value: f32) -> WorkingImage {
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                image.set_pixel(x, y, [value, value, value, 1.0]);
            }
        }
        image
    }

    /// 噪声强度：平坦区相邻像素差的均方根。
    fn noise_rms(pixels: &[[f32; 4]], width: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> f64 {
        let mut sum = 0f64;
        let mut count = 0f64;
        for y in y0..y1 {
            for x in x0..x1 {
                let here = f64::from(pixels[(y * width + x) as usize][0]);
                let next = f64::from(pixels[(y * width + x + 1) as usize][0]);
                sum += (here - next) * (here - next);
                count += 1.0;
            }
        }
        (sum / count).sqrt()
    }

    /// 竖直边缘的峰谷差（锐化后应更大，且不出现亮暗双边）。
    fn edge_overshoot(pixels: &[[f32; 4]], width: u32, edge: u32, y: u32) -> (f64, f64) {
        let left = f64::from(pixels[(y * width + edge - 2) as usize][0]);
        let dark = f64::from(pixels[(y * width + edge) as usize][0]);
        let bright = f64::from(pixels[(y * width + edge + 1) as usize][0]);
        let right = f64::from(pixels[(y * width + edge + 3) as usize][0]);
        (dark - left, bright - right)
    }

    #[test]
    fn denoise_reduces_flat_area_noise_but_keeps_edges() {
        // 平坦区加确定性噪声，左侧放一道竖直边缘
        let (width, height) = (64u32, 32u32);
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let base = if x < 30 { 0.30 } else { 0.70 };
                let noise = ((x * 7 + y * 13) % 5) as f32 * 0.02 - 0.04;
                let value = base + noise;
                image.set_pixel(x, y, [value, value, value, 1.0]);
            }
        }
        let before = input_pixels(&image);
        let after = process_whole(
            &image,
            NeighborhoodOps {
                denoise: 0.8,
                ..Default::default()
            },
        );
        let flat_before = noise_rms(&before, width, 2, 28, 2, 30);
        let flat_after = noise_rms(&after, width, 2, 28, 2, 30);
        assert!(
            flat_after < flat_before,
            "平坦区噪点应减弱：{flat_before} → {flat_after}"
        );
        // 边缘仍要分明：降噪不得糊掉大反差
        let edge_before = f64::from(before[(10 * width + 30) as usize][0])
            - f64::from(before[(10 * width + 29) as usize][0]);
        let edge_after = f64::from(after[(10 * width + 30) as usize][0])
            - f64::from(after[(10 * width + 29) as usize][0]);
        assert!(edge_after > edge_before * 0.8, "边缘不得被抹平");
    }

    #[test]
    fn sharpen_raises_detail_without_bright_dark_halos() {
        let (width, height) = (64u32, 32u32);
        let image = cosine_image(width, height, 8.0);
        let before = input_pixels(&image);
        let after = process_whole(
            &image,
            NeighborhoodOps {
                sharpen: 0.8,
                ..Default::default()
            },
        );
        // 细节增强：相邻像素差的均方根变大
        let detail_before = noise_rms(&before, width, 8, 56, 4, 28);
        let detail_after = noise_rms(&after, width, 8, 56, 4, 28);
        assert!(
            detail_after > detail_before,
            "锐化应提高细节对比：{detail_before} → {detail_after}"
        );
        // 不得出现亮暗双边：过冲与欠冲同号
        let (over, under) = edge_overshoot(&after, width, 16, 10);
        assert!(
            over.signum() == under.signum() || over.abs() < 1e-6 || under.abs() < 1e-6,
            "锐化不得同时产生亮边与暗边：{over} / {under}"
        );
        // 颜色不被改动：只调亮度，色度保持
        assert!(
            (after[10 * width as usize + 16][0] - after[10 * width as usize + 16][1]).abs() < 1e-6,
            "锐化只改亮度，不得引入色偏"
        );
    }

    #[test]
    fn zero_quality_axes_leave_the_pixels_untouched() {
        let image = cosine_image(48, 24, 8.0);
        let before = input_pixels(&image);
        let after = process_whole(&image, NeighborhoodOps::default());
        assert_eq!(before, after, "两轴为零时不得改动任何像素");
    }

    #[test]
    fn denoise_and_sharpen_are_independent() {
        let image = cosine_image(48, 24, 8.0);
        let before = input_pixels(&image);
        let only_denoise = process_whole(
            &image,
            NeighborhoodOps {
                denoise: 0.6,
                ..Default::default()
            },
        );
        let only_sharpen = process_whole(
            &image,
            NeighborhoodOps {
                sharpen: 0.6,
                ..Default::default()
            },
        );
        assert_ne!(before, only_denoise, "降噪单独生效");
        assert_ne!(before, only_sharpen, "锐化单独生效");
        assert_ne!(only_denoise, only_sharpen, "两轴响应方向不同");
        // 复位其中一轴只去掉该轴
        let denoise_only = NeighborhoodOps {
            denoise: 0.6,
            ..Default::default()
        };
        assert!(!denoise_only.is_identity());
        let reset = NeighborhoodOps {
            denoise: 0.0,
            sharpen: 0.0,
            ..Default::default()
        };
        assert!(reset.is_identity(), "两轴复位后回到中性");
    }

    fn process_whole(image: &WorkingImage, ops: NeighborhoodOps) -> Vec<[f32; 4]> {
        let core = PixelRegion {
            x: 0,
            y: 0,
            width: image.width(),
            height: image.height(),
        };
        process_core(
            image,
            core,
            &SourceStages {
                ops,
                repair: None,
                cancel: None,

                skin: None,
                makeup: None,
            },
            |_| {},
        )
        .unwrap()
    }

    /// D3 的 scratch 上界：随修补点数与目标临时量增长，且有界。
    #[test]
    fn the_source_scratch_bound_is_checked_and_bounded() {
        let ops = NeighborhoodOps {
            denoise: 1.0,
            sharpen: 1.0,
            ..Default::default()
        };
        let none = source_stage_scratch_bytes(ops, 0, 0).unwrap();
        let one = source_stage_scratch_bytes(ops, 1, 0).unwrap();
        let many = source_stage_scratch_bytes(ops, crate::repair::MAX_REPAIR_SPOTS, 0).unwrap();
        assert!(one > none, "有修补点才记决策表");
        assert!(many > one, "点越多表越大");
        assert!(
            many <= 4 * 1024 * 1024,
            "全开半径下源阶段 scratch 上界 {many} 过大"
        );
        // 目标侧的临时量由调用方给，按原样计入。
        assert_eq!(
            source_stage_scratch_bytes(ops, 1, 4096).unwrap(),
            one + 4096
        );
        // 决策表每条的记账字节不得小于实际类型大小（类型变大时要跟上）。
        assert!(
            DECISION_ENTRY_BYTES
                >= (core::mem::size_of::<crate::repair::RepairSpot>()
                    + core::mem::size_of::<Option<crate::repair::RepairDecision>>())
                    as u64,
            "决策表的记账字节必须覆盖实际类型"
        );
    }

    /// 最大配置（五个邻域阶段全开 ＋ 32 个修补点）的工作集上界。
    #[test]
    fn the_worst_case_source_working_set_stays_bounded() {
        let ops = NeighborhoodOps {
            dehaze: 1.0,
            clarity: 1.0,
            texture: 1.0,
            denoise: 1.0,
            sharpen: 1.0,
        };
        assert_eq!(ops.total_halo(), HALO_MAX);
        let scratch = source_stage_scratch_bytes(ops, crate::repair::MAX_REPAIR_SPOTS, 0).unwrap();
        // 两块 354×226 RGBAf32 ＋ 核心输出 ＋ 列累计 ＋ 决策表与评分暂存。
        assert!(
            scratch <= 4 * 1024 * 1024,
            "最大配置源阶段 scratch {scratch} 超出 4 MiB"
        );
        println!("worst-case source scratch (halo {HALO_MAX}, 32 spots): {scratch} B");
    }

    /// 中止检查：块之间与修补候选之间都能停手。
    #[test]
    fn a_cancelled_source_stage_stops_before_producing_pixels() {
        let image = cosine_image(48, 24, 8.0);
        let core = PixelRegion {
            x: 0,
            y: 0,
            width: 48,
            height: 24,
        };
        let cancel = || true;
        let stages = SourceStages {
            ops: NeighborhoodOps {
                denoise: 0.5,
                ..Default::default()
            },
            repair: None,
            cancel: Some(&cancel),

            skin: None,
            makeup: None,
        };
        let error = process_core(&image, core, &stages, |_| {}).unwrap_err();
        assert!(matches!(error, ExecError::Cancelled), "块之间必须可中止");

        // 候选之间同样可中止：被叫停时该点按"无供体"旁路。
        let spot = crate::repair::RepairSpot {
            id: 1,
            center: crate::document::GradientEnd { x: 8.5, y: 6.5 },
            radius: 6,
        };
        let resolver = crate::repair::RepairResolver::new(&image, &[spot]).with_cancel(&cancel);
        assert!(resolver.is_cancelled());
        assert_eq!(resolver.decision(&spot, &|_| {}), None, "停手时不得评分");
    }

    /// 决策表在一次执行内复用：同一份配置下反复查询拿到同一份供体。
    #[test]
    fn the_decision_table_is_shared_across_blocks_and_bands() {
        let image = cosine_image(48, 24, 8.0);
        let spot = crate::repair::RepairSpot {
            id: 7,
            center: crate::document::GradientEnd { x: 8.5, y: 6.5 },
            radius: 6,
        };
        let resolver = crate::repair::RepairResolver::new(&image, &[spot]);
        let first = resolver.decision(&spot, &|_| {});
        let second = resolver.decision(&spot, &|_| {});
        assert_eq!(first, second, "同一执行内决策必须一致");
    }

    fn input_pixels(image: &WorkingImage) -> Vec<[f32; 4]> {
        let mut pixels = Vec::with_capacity(area(PixelRegion {
            x: 0,
            y: 0,
            width: image.width(),
            height: image.height(),
        }));
        for y in 0..image.height() {
            for x in 0..image.width() {
                pixels.push(image.pixel(x, y).unwrap());
            }
        }
        pixels
    }

    fn peak_to_valley(pixels: &[[f32; 4]], x0: u32, x1: u32) -> f64 {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for x in x0..x1 {
            let value = f64::from(luma(pixels[x as usize]));
            min = min.min(value);
            max = max.max(value);
        }
        max - min
    }

    fn scale_delta(image: &WorkingImage, ops: NeighborhoodOps, x0: u32, x1: u32) -> f64 {
        let base = peak_to_valley(&input_pixels(image), x0, x1);
        let out = process_whole(image, ops);
        peak_to_valley(&out, x0, x1) - base
    }

    #[test]
    fn identity_ops_reproduce_the_source_without_stages() {
        let image = pattern_image(40, 20);
        let out = process_whole(&image, NeighborhoodOps::default());
        for y in 0..20u32 {
            for x in 0..40u32 {
                assert_eq!(
                    out[(y * 40 + x) as usize],
                    image.pixel(x, y).unwrap(),
                    "({x},{y}) 默认不得改动像素"
                );
            }
        }
        assert_eq!(NeighborhoodOps::default().radii(), Vec::<u32>::new());
        assert_eq!(NeighborhoodOps::default().total_halo(), 0);
    }

    fn flat_window_stays_flat(ops_list: [NeighborhoodOps; 2]) {
        let flat = flat_image(400, 8, 0.4);
        for ops in ops_list {
            let out = process_whole(&flat, ops);
            for px in &out {
                assert!(
                    (f64::from(px[0]) - 0.4).abs() <= 1e-6,
                    "平坦窗被改动: {px:?}"
                );
            }
        }
    }

    #[test]
    fn texture_separates_fine_scale_and_flat_windows() {
        let (width, height) = (400u32, 8u32);
        let (x0, x1) = (120u32, 152u32);
        let fine_image = cosine_image(width, height, 4.0);
        let coarse_image = cosine_image(width, height, 32.0);
        let texture_plus = scale_delta(
            &fine_image,
            NeighborhoodOps {
                texture: 0.5,
                ..NeighborhoodOps::default()
            },
            x0,
            x1,
        );
        let texture_minus = scale_delta(
            &fine_image,
            NeighborhoodOps {
                texture: -0.5,
                ..NeighborhoodOps::default()
            },
            x0,
            x1,
        );
        assert!(
            texture_plus * texture_minus < 0.0,
            "4 px 纹理 ±.5 必须反向: {texture_plus} {texture_minus}"
        );
        let texture_coarse = scale_delta(
            &coarse_image,
            NeighborhoodOps {
                texture: 0.5,
                ..NeighborhoodOps::default()
            },
            x0,
            x1,
        );
        assert!(
            texture_plus.abs() >= 2.0 * texture_coarse.abs(),
            "纹理 4px {} vs 32px {}",
            texture_plus.abs(),
            texture_coarse.abs()
        );
        flat_window_stays_flat([
            NeighborhoodOps {
                texture: 0.5,
                ..NeighborhoodOps::default()
            },
            NeighborhoodOps {
                texture: -0.5,
                ..NeighborhoodOps::default()
            },
        ]);
    }

    #[test]
    fn clarity_separates_coarse_scale_and_flat_windows() {
        let (width, height) = (400u32, 8u32);
        let (x0, x1) = (120u32, 152u32);
        let fine_image = cosine_image(width, height, 4.0);
        let coarse_image = cosine_image(width, height, 32.0);
        let clarity_plus = scale_delta(
            &coarse_image,
            NeighborhoodOps {
                clarity: 0.5,
                ..NeighborhoodOps::default()
            },
            x0,
            x1,
        );
        let clarity_minus = scale_delta(
            &coarse_image,
            NeighborhoodOps {
                clarity: -0.5,
                ..NeighborhoodOps::default()
            },
            x0,
            x1,
        );
        assert!(
            clarity_plus * clarity_minus < 0.0,
            "32 px 清晰度 ±.5 必须反向: {clarity_plus} {clarity_minus}"
        );
        let clarity_fine = scale_delta(
            &fine_image,
            NeighborhoodOps {
                clarity: 0.5,
                ..NeighborhoodOps::default()
            },
            x0,
            x1,
        );
        assert!(
            clarity_plus.abs() >= 2.0 * clarity_fine.abs(),
            "清晰度 32px {} vs 4px {}",
            clarity_plus.abs(),
            clarity_fine.abs()
        );
        flat_window_stays_flat([
            NeighborhoodOps {
                clarity: 0.5,
                ..NeighborhoodOps::default()
            },
            NeighborhoodOps {
                clarity: -0.5,
                ..NeighborhoodOps::default()
            },
        ]);
    }

    #[test]
    fn dehaze_moves_haze_and_protects_black() {
        let haze = flat_image(64, 64, 0.55);
        for amount in [0.5f32, -0.5] {
            let out = process_whole(
                &haze,
                NeighborhoodOps {
                    dehaze: amount,
                    ..NeighborhoodOps::default()
                },
            );
            let delta = f64::from(luma(out[0])) - 0.55;
            if amount > 0.0 {
                assert!(delta <= -0.02, "正向去雾应压暗雾幕: {delta}");
            } else {
                assert!(delta >= 0.02, "负向去雾应提亮雾幕: {delta}");
            }
        }
        let black = flat_image(32, 32, 0.01);
        for amount in [0.5f32, -0.5] {
            let out = process_whole(
                &black,
                NeighborhoodOps {
                    dehaze: amount,
                    ..NeighborhoodOps::default()
                },
            );
            for px in &out {
                assert!(
                    (f64::from(luma(*px)) - 0.01).abs() <= 1e-6,
                    "黑保护窗被改动: {px:?}"
                );
            }
        }
    }

    /// 独立双精度参考：纹理单项，直接截窗求 Y 的半径 2 均值。
    fn texture_reference(image: &WorkingImage, amount: f32) -> Vec<[f64; 4]> {
        let (w, h) = (image.width(), image.height());
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..i64::from(h) {
            for x in 0..i64::from(w) {
                let center = image.pixel(x as u32, y as u32).unwrap();
                let (mut value, mut weight) = (0f64, 0f64);
                for sy in (y - 2).max(0)..=(y + 2).min(i64::from(h) - 1) {
                    for sx in (x - 2).max(0)..=(x + 2).min(i64::from(w) - 1) {
                        let px = image.pixel(sx as u32, sy as u32).unwrap();
                        let alpha = f64::from(px[3]);
                        value += f64::from(luma(px)) * alpha;
                        weight += alpha;
                    }
                }
                let fine = if weight > 0.0 { value / weight } else { 0.0 };
                let delta = 0.45 * f64::from(amount) * (f64::from(luma(center)) - fine);
                let alpha = f64::from(center[3]);
                let rgb = [
                    f64::from(center[0]) + delta,
                    f64::from(center[1]) + delta,
                    f64::from(center[2]) + delta,
                ];
                out.push(if alpha == 0.0 {
                    [0.0; 4]
                } else {
                    [rgb[0], rgb[1], rgb[2], alpha]
                });
            }
        }
        out
    }

    #[test]
    fn neighborhood_edges_match_independent_truncated_sums_with_alpha() {
        let (w, h) = (300u32, 40u32);
        let image = pattern_image(w, h);
        let ops = NeighborhoodOps {
            texture: 0.5,
            ..NeighborhoodOps::default()
        };
        let reference = texture_reference(&image, 0.5);
        // 逐块处理并拼接：块交界（x=255/256）与源四边都必须与直接截窗求和一致
        let mut stitched = vec![[f32::NAN; 4]; (w * h) as usize];
        for core in block_cores((w, h)) {
            let got = process_core(
                &image,
                core,
                &SourceStages {
                    ops,
                    repair: None,
                    cancel: None,

                    skin: None,
                    makeup: None,
                },
                |_| {},
            )
            .unwrap();
            for row in 0..core.height {
                for col in 0..core.width {
                    stitched[((core.y + row) * w + core.x + col) as usize] =
                        got[(row * core.width + col) as usize];
                }
            }
        }
        for (index, expected) in reference.iter().enumerate() {
            for channel in 0..4 {
                let got = f64::from(stitched[index][channel]);
                assert!(
                    (got - expected[channel]).abs() <= 3e-6 * expected[channel].abs().max(1.0),
                    "像素 {index} ch{channel} 块拼接 {got} vs 直接求和 {}",
                    expected[channel]
                );
            }
            let source = image.pixel(index as u32 % w, index as u32 / w).unwrap();
            assert_eq!(stitched[index][3], source[3]);
            if source[3] == 0.0 {
                assert_eq!(stitched[index], [0.0; 4], "A=0 不得染上颜色");
            }
        }
    }

    #[test]
    fn neighborhood_axes_are_distinct_and_individually_removable() {
        let image = cosine_image(64, 32, 8.0);
        let base = process_whole(&image, NeighborhoodOps::default());
        let dehaze = process_whole(
            &image,
            NeighborhoodOps {
                dehaze: 0.4,
                ..NeighborhoodOps::default()
            },
        );
        let clarity = process_whole(
            &image,
            NeighborhoodOps {
                clarity: 0.4,
                ..NeighborhoodOps::default()
            },
        );
        let texture = process_whole(
            &image,
            NeighborhoodOps {
                texture: 0.4,
                ..NeighborhoodOps::default()
            },
        );
        let combo = process_whole(
            &image,
            NeighborhoodOps {
                dehaze: 0.4,
                clarity: 0.4,
                texture: 0.4,

                denoise: 0.0,
                sharpen: 0.0,
            },
        );
        let same = |a: &[[f32; 4]], b: &[[f32; 4]]| a.iter().zip(b).all(|(p, q)| p == q);
        assert!(!same(&base, &dehaze));
        assert!(!same(&base, &clarity));
        assert!(!same(&base, &texture));
        assert!(!same(&dehaze, &clarity));
        assert!(!same(&dehaze, &texture));
        assert!(!same(&clarity, &texture));
        // 组合撤去任一轴都与组合不同：三项都在贡献
        for (axis, removed) in [
            (
                "dehaze",
                NeighborhoodOps {
                    dehaze: 0.0,
                    clarity: 0.4,
                    texture: 0.4,

                    denoise: 0.0,
                    sharpen: 0.0,
                },
            ),
            (
                "clarity",
                NeighborhoodOps {
                    dehaze: 0.4,
                    denoise: 0.0,
                    sharpen: 0.0,
                    clarity: 0.0,
                    texture: 0.4,
                },
            ),
            (
                "texture",
                NeighborhoodOps {
                    dehaze: 0.4,
                    denoise: 0.0,
                    sharpen: 0.0,
                    clarity: 0.4,
                    texture: 0.0,
                },
            ),
        ] {
            let out = process_whole(&image, removed);
            assert!(!same(&combo, &out), "撤去 {axis} 应与三项组合不同");
        }
    }

    /// 2px 棋盘 pattern（模拟传感器/demosaic 残留）的奇偶像差。
    fn checker_amplitude(pixels: &[[f32; 4]], w: u32) -> f64 {
        let mut even = 0f64;
        let mut odd = 0f64;
        let (mut ne, mut no) = (0usize, 0usize);
        for (index, px) in pixels.iter().enumerate() {
            let x = index % w as usize;
            let y = index / w as usize;
            if (x + y).is_multiple_of(2) {
                even += f64::from(px[0]);
                ne += 1;
            } else {
                odd += f64::from(px[0]);
                no += 1;
            }
        }
        even / ne as f64 - odd / no as f64
    }

    #[test]
    fn clarity_checker_pattern_response() {
        // 平滑背景 + 2px 棋盘小图案（模拟传感器残留）：清晰度是中尺度对比，
        // 不应放大这类最细尺度的 pattern（UI01 真机发现的网格伪影）。
        let (width, height) = (256u32, 128u32);
        for amplitude in [0.005f32, 0.01, 0.02] {
            let mut image = WorkingImage::zeros(width, height).unwrap();
            for y in 0..height {
                for x in 0..width {
                    let base = 0.5;
                    let pattern = if (x + y).is_multiple_of(2) {
                        amplitude
                    } else {
                        -amplitude
                    };
                    let v = base + pattern;
                    image.set_pixel(x, y, [v, v, v, 1.0]);
                }
            }
            let input_amp = checker_amplitude(&input_pixels(&image), width);
            let out = process_whole(
                &image,
                NeighborhoodOps {
                    clarity: 0.4,
                    ..Default::default()
                },
            );
            let out_amp = checker_amplitude(&out, width);
            println!(
                "checker {amplitude}: in={input_amp:.5} out={out_amp:.5} ratio={:.2}",
                out_amp / input_amp
            );
        }
    }

    #[test]
    fn clarity_noise_band_response() {
        // 平滑背景 + 确定性伪随机细噪声：测 clarity 输出的细尺度能量变化
        let (width, height) = (256u32, 128u32);
        let mut seed = 0x9E37_79B9u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 1000) as f64 / 1000.0 - 0.5
        };
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let v = 0.5 + 0.008 * next();
                image.set_pixel(x, y, [v as f32, v as f32, v as f32, 1.0]);
            }
        }
        let out = process_whole(
            &image,
            NeighborhoodOps {
                clarity: 0.4,
                ..Default::default()
            },
        );
        // 细尺度能量：像素与其右邻的差的均方
        let fine_energy = |pixels: &[[f32; 4]]| -> f64 {
            let mut acc = 0f64;
            let mut n = 0usize;
            for index in 0..pixels.len() {
                let x = index % width as usize;
                if x + 1 >= width as usize {
                    continue;
                }
                let d = f64::from(pixels[index][0] - pixels[index + 1][0]);
                acc += d * d;
                n += 1;
            }
            (acc / n as f64).sqrt()
        };
        let in_e = fine_energy(&input_pixels(&image));
        let out_e = fine_energy(&out);
        println!(
            "noise: fine-energy in={in_e:.6} out={out_e:.6} ratio={:.3}",
            out_e / in_e
        );
    }
}

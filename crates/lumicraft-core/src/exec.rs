//! CPU 参考执行：把已编译的目标作用到工作图上（任务 4.2）。
//!
//! 三个目标各有明确语义，且**只缩不放**是硬规则：
//! - [`RenderTarget::Full`]：原样交付，不缩放也不裁切；
//! - [`RenderTarget::Region`]：100% 物理像素 **1:1 取片**，半开区间 `[x, x+w)`，一次重采样都不做；
//! - [`RenderTarget::Fit`]：等比缩进目标框。源图本来就装得下时**返回整图**，
//!   绝不把小图放大交付（V12）。
//!
//! 缩放是工作空间里的盒式面积平均，且对**预乘样本**求值后再还原（选型 §1）——
//! 直接平均非预乘 RGB 会让透明像素把颜色"白送"进边缘。

use crate::curve::CurveOps;
use crate::document::{CropRect, LinearGradient};
use crate::grid::PixelRegion;
use crate::mix::ColorMixOps;
use crate::neighborhood::{self, NeighborhoodOps};
use crate::plan::LightAdjustments;
use crate::plan::{ContrastAdjustment, RenderPlan, RenderTarget};
use crate::plan::{SaturationAdjustment, VibranceAdjustment};
use crate::work::{SAMPLES_PER_PIXEL, WorkingImage};

/// 逐源像素的全局点算子：白平衡 → 五光调 → 中灰反差 → 浓淡。
#[derive(Debug, Clone, Copy, Default)]
struct PointOps {
    white_balance: Option<[f32; 3]>,
    light: Option<LightAdjustments>,
    contrast: Option<ContrastAdjustment>,
    vibrance: Option<VibranceAdjustment>,
    saturation: Option<SaturationAdjustment>,
}

impl PointOps {
    fn from_plan(plan: &crate::plan::RenderPlan) -> Option<Self> {
        let white_balance = plan.ordinary_white_balance_gains();
        let light = plan.light_adjustments();
        let contrast = plan.contrast_adjustment();
        let vibrance = plan.vibrance_adjustment();
        let saturation = plan.saturation_adjustment();
        (white_balance.is_some()
            || light.is_some()
            || contrast.is_some()
            || vibrance.is_some()
            || saturation.is_some())
        .then_some(Self {
            white_balance,
            light,
            contrast,
            vibrance,
            saturation,
        })
    }

    fn apply(&self, rgb: &mut [f32; 3]) {
        if let Some(wb) = self.white_balance {
            rgb[0] *= wb[0];
            rgb[1] *= wb[1];
            rgb[2] *= wb[2];
        }
        if let Some(light) = self.light {
            let gain = 2.0f32.powf(light.exponent_at(luma(rgb)));
            rgb[0] *= gain;
            rgb[1] *= gain;
            rgb[2] *= gain;
        }
        if let Some(contrast) = self.contrast {
            let gain = 2.0f32.powf(contrast.exponent_at(luma(rgb)));
            rgb[0] *= gain;
            rgb[1] *= gain;
            rgb[2] *= gain;
        }
        if let Some(vibrance) = self.vibrance {
            scale_around(luma(rgb), rgb, vibrance.gain_at(*rgb));
        }
        if let Some(saturation) = self.saturation {
            scale_around(luma(rgb), rgb, saturation.gain());
        }
    }
}

/// 取样阶段要施加的逐像素算子。
///
/// 顺序由设计 §D2 定死：C05 点算子 → 质感 → **曲线 → 颜色混合** → 局部增益。点算子跟着源块
/// 进 `process_core`（在质感之前），曲线与颜色混合不进——它们必须在质感之后，否则质感算的是
/// 另一组值。
#[derive(Clone, Copy)]
struct SampleStage<'a> {
    point: Option<PointOps>,
    curves: Option<&'a CurveOps>,
    mix: Option<&'a ColorMixOps>,
}

impl SampleStage<'_> {
    const NONE: Self = Self {
        point: None,
        curves: None,
        mix: None,
    };

    fn from_plan(plan: &RenderPlan) -> Self {
        Self {
            point: PointOps::from_plan(plan),
            curves: None,
            mix: None,
        }
    }

    fn is_empty(&self) -> bool {
        self.point.is_none() && self.curves.is_none() && self.mix.is_none()
    }

    /// 质感之前：点和白平衡/光调/浓淡。
    fn apply_point(&self, rgb: &mut [f32; 3]) {
        if let Some(point) = self.point {
            point.apply(rgb);
        }
    }

    /// 质感之后、局部增益之前：曲线，然后颜色混合（任一可缺省）。
    fn apply_color(&self, rgb: &mut [f32; 3]) {
        if let Some(curves) = self.curves {
            curves.apply(rgb);
        }
        if let Some(mix) = self.mix {
            mix.apply(rgb);
        }
    }

    /// 同一件事的 RGBA 版本：alpha 原样带回，两个算子都只碰前三个分量。
    fn apply_color_rgba(&self, px: &mut [f32; SAMPLES_PER_PIXEL]) {
        if self.curves.is_none() && self.mix.is_none() {
            return;
        }
        let mut rgb = [px[0], px[1], px[2]];
        self.apply_color(&mut rgb);
        px[0] = rgb[0];
        px[1] = rgb[1];
        px[2] = rgb[2];
    }
}

fn luma(rgb: &[f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// 保留入口 `Y` 的色度缩放：`RGB = Y + (RGB−Y)·gain`（设计 §3 的浓淡）。
fn scale_around(y: f32, rgb: &mut [f32; 3], gain: f32) {
    for channel in rgb.iter_mut() {
        *channel = y + (*channel - y) * gain;
    }
}

/// 构图配方：裁剪成片网格 + 显影后的局部渐变。
///
/// 单独成类型是为了让"执行"只认这一份描述：预览与导出拿同一个 `RenderPlan` 派生出的
/// 配方，不可能一条路应用裁剪、另一条路忘了应用。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Composition {
    pub crop: Option<CropRect>,
    pub gradient: Option<LinearGradient>,
}

impl Composition {
    /// 无裁剪、无局部调整——C03 的既有语义。
    pub const NONE: Self = Self {
        crop: None,
        gradient: None,
    };

    /// 从已编译计划取配方（身份的同一份来源）。
    #[must_use]
    pub fn of(plan: &RenderPlan) -> Self {
        Self {
            crop: plan.snapshot.crop,
            gradient: plan.snapshot.gradient,
        }
    }

    /// 没有裁剪也没有渐变时不需要重新读像素。
    #[must_use]
    pub const fn is_identity(&self) -> bool {
        self.crop.is_none() && self.gradient.is_none()
    }
}

/// 执行失败。对外分类由 `lumicraft-io` 映射。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecError {
    /// 区域越出图像边界（按半开区间判）。
    RegionOutside {
        region: PixelRegion,
        bounds: (u32, u32),
    },
    /// 目标尺寸或像素数换算溢出。
    Overflow,
    /// 超出调用方给的像素预算。
    OverBudget { needed_pixels: u64, limit: u64 },
}

impl core::fmt::Display for ExecError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::RegionOutside { region, bounds } => write!(
                f,
                "geometry.invalid_region (区域 [{},{}) × [{},{}) 越出 {bounds:?})",
                region.x,
                region.x + region.width,
                region.y,
                region.y + region.height
            ),
            Self::Overflow => write!(f, "geometry.dimension_overflow"),
            Self::OverBudget {
                needed_pixels,
                limit,
            } => write!(
                f,
                "budget.memory_budget (需要 {needed_pixels} 像素，上限 {limit})"
            ),
        }
    }
}

impl std::error::Error for ExecError {}

/// 该目标实际会产出的像素尺寸。`Fit` 在这里就执行"只缩不放"。
#[must_use]
pub fn target_extent(source: (u32, u32), target: &RenderTarget) -> (u32, u32) {
    match target {
        RenderTarget::Full => source,
        RenderTarget::Region(r) => (r.width, r.height),
        RenderTarget::Fit { width, height } => fit_extent(
            source,
            (*width).min(source.0.max(1)),
            (*height).min(source.1.max(1)),
        ),
    }
}

/// 等比缩进框内；框已经装得下就保持原尺寸。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "两个结果都先 clamp 进 u32 可表达范围，再做转换"
)]
fn fit_extent(source: (u32, u32), max_w: u32, max_h: u32) -> (u32, u32) {
    let (iw, ih) = source;
    if iw <= max_w && ih <= max_h {
        return (iw, ih);
    }
    let scale = (f64::from(max_w) / f64::from(iw)).min(f64::from(max_h) / f64::from(ih));
    let w = ((f64::from(iw) * scale).round() as u64).clamp(1, u64::from(max_w));
    let h = ((f64::from(ih) * scale).round() as u64).clamp(1, u64::from(max_h));
    (w as u32, h as u32)
}

/// 按目标取片／缩放。
///
/// # Errors
///
/// 区域越界、换算溢出或超出 `max_pixels` 预算。预算检查发生在分配之前。
pub fn execute(
    input: &WorkingImage,
    target: &RenderTarget,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    execute_composed(input, &Composition::NONE, target, max_pixels)
}

/// 按计划执行：成片网格 = 裁剪后的网格，`Region` 的坐标是**裁后坐标**，
/// 在这里一次性映射回源网格（设计 §3：不让同一个公共区域参数在两种网格间混用）。
///
/// # Errors
///
/// 见 [`execute`]；裁剪越出工作图边界同样报 `geometry.invalid_region`。
pub fn execute_plan(
    plan: &RenderPlan,
    input: &WorkingImage,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    execute_with(
        input,
        &Composition::of(plan),
        &plan.target,
        max_pixels,
        SampleStage::from_plan(plan),
        plan.neighborhood_ops(),
    )
}

/// 计划之外的逐像素步骤：曲线与颜色混合。
///
/// 两者都来自同一份确认文档，T06 起由计划携带；在计划承载之前用它在**一条**入口上传进来，
/// 预览、100% 与分带导出因此不会各拼一条采样链。顺序固定（曲线在前、颜色混合在后），
/// 由 [`SampleStage::apply_color`] 保证，构造方无从调换。
#[derive(Clone, Copy, Default)]
pub struct ColorSteps<'a> {
    curves: Option<&'a CurveOps>,
    mix: Option<&'a ColorMixOps>,
}

impl<'a> ColorSteps<'a> {
    /// 只带曲线。
    #[must_use]
    pub const fn curves(curves: &'a CurveOps) -> Self {
        Self {
            curves: Some(curves),
            mix: None,
        }
    }

    /// 只带颜色混合。
    #[must_use]
    pub const fn mix(mix: &'a ColorMixOps) -> Self {
        Self {
            curves: None,
            mix: Some(mix),
        }
    }

    /// 追加曲线（已有时覆盖）。
    #[must_use]
    pub const fn with_curves(self, curves: &'a CurveOps) -> Self {
        Self {
            curves: Some(curves),
            mix: self.mix,
        }
    }

    /// 追加颜色混合（已有时覆盖）。
    #[must_use]
    pub const fn with_mix(self, mix: &'a ColorMixOps) -> Self {
        Self {
            curves: self.curves,
            mix: Some(mix),
        }
    }
}

/// 带曲线与颜色混合步骤的执行：预览、100% 与导出共用这一条。
///
/// # Errors
///
/// 见 [`execute`]。
pub fn execute_plan_with_steps(
    plan: &RenderPlan,
    steps: ColorSteps<'_>,
    input: &WorkingImage,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    let mut stage = SampleStage::from_plan(plan);
    stage.curves = steps.curves;
    stage.mix = steps.mix;
    execute_with(
        input,
        &Composition::of(plan),
        &plan.target,
        max_pixels,
        stage,
        plan.neighborhood_ops(),
    )
}

/// 只带曲线步骤的执行：等价于 [`execute_plan_with_steps`] 传 [`ColorSteps::curves`]。
///
/// # Errors
///
/// 见 [`execute`]。
pub fn execute_plan_with_curves(
    plan: &RenderPlan,
    curves: &CurveOps,
    input: &WorkingImage,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    execute_plan_with_steps(plan, ColorSteps::curves(curves), input, max_pixels)
}

/// 分带交付 Full：返回裁后网格中从 `first_row` 起的 `rows` 行（含点算子与质感）。
///
/// 导出用它逐带取片：不物化全幅浮点输出副本，每带只是源块处理后的行，
/// 局部渐变仍按源坐标计算。
///
/// # Errors
///
/// 行范围越出成片网格或执行失败。
pub fn execute_full_band(
    plan: &RenderPlan,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
) -> Result<WorkingImage, ExecError> {
    execute_full_band_with(plan, SampleStage::from_plan(plan), input, first_row, rows)
}

/// 带曲线与颜色混合步骤的分带交付：与 [`execute_plan_with_steps`] 走同一条采样链。
///
/// # Errors
///
/// 行范围越出成片网格或执行失败。
pub fn execute_full_band_with_steps(
    plan: &RenderPlan,
    steps: ColorSteps<'_>,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
) -> Result<WorkingImage, ExecError> {
    let mut stage = SampleStage::from_plan(plan);
    stage.curves = steps.curves;
    stage.mix = steps.mix;
    execute_full_band_with(plan, stage, input, first_row, rows)
}

/// 只带曲线步骤的分带交付：等价于 [`execute_full_band_with_steps`] 传
/// [`ColorSteps::curves`]。
///
/// # Errors
///
/// 行范围越出成片网格或执行失败。
pub fn execute_full_band_with_curves(
    plan: &RenderPlan,
    curves: &CurveOps,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
) -> Result<WorkingImage, ExecError> {
    execute_full_band_with_steps(plan, ColorSteps::curves(curves), input, first_row, rows)
}

fn execute_full_band_with(
    plan: &RenderPlan,
    stage: SampleStage<'_>,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
) -> Result<WorkingImage, ExecError> {
    let bounds = (input.width(), input.height());
    let frame = composed_frame(plan.snapshot.crop, bounds)?;
    let outside = rows == 0
        || first_row >= frame.height
        || first_row
            .checked_add(rows)
            .is_none_or(|end| end > frame.height);
    if outside {
        return Err(ExecError::RegionOutside {
            region: PixelRegion {
                x: 0,
                y: first_row,
                width: frame.width,
                height: rows,
            },
            bounds: (frame.width, frame.height),
        });
    }
    execute_with(
        input,
        &Composition::of(plan),
        &RenderTarget::Region(PixelRegion {
            x: 0,
            y: first_row,
            width: frame.width,
            height: rows,
        }),
        u64::MAX,
        stage,
        plan.neighborhood_ops(),
    )
}

/// 带构图配方的执行。
///
/// # Errors
///
/// 见 [`execute`]。
pub fn execute_composed(
    input: &WorkingImage,
    composition: &Composition,
    target: &RenderTarget,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    execute_composed_with_gain(input, composition, target, max_pixels, None)
}

/// 带白平衡增益的执行：普通图的校色发生在取样之前、局部渐变之前。
fn execute_composed_with_gain(
    input: &WorkingImage,
    composition: &Composition,
    target: &RenderTarget,
    max_pixels: u64,
    point: Option<PointOps>,
) -> Result<WorkingImage, ExecError> {
    execute_with(
        input,
        composition,
        target,
        max_pixels,
        SampleStage {
            point,
            curves: None,
            mix: None,
        },
        None,
    )
}

/// 带点算子与三质感的执行；质感不为空时走源块路径，上下游都只认这份计划。
fn execute_with(
    input: &WorkingImage,
    composition: &Composition,
    target: &RenderTarget,
    max_pixels: u64,
    stage: SampleStage<'_>,
    detail: Option<NeighborhoodOps>,
) -> Result<WorkingImage, ExecError> {
    let bounds = (input.width(), input.height());
    // 1) 裁剪：定义成片网格。无裁剪时成片就是整张源。
    let frame = composed_frame(composition.crop, bounds)?;
    // 无裁剪、无渐变、无校色且无质感时保持 C03 的零拷贝快路（V11/V12 的既有断言不受影响）
    if composition.is_identity() && stage.is_empty() && detail.is_none() {
        match target {
            RenderTarget::Full => {
                require_budget(bounds, max_pixels)?;
                return Ok(input.clone());
            }
            RenderTarget::Region(region) => {
                validate_region(*region, bounds)?;
                require_budget((region.width, region.height), max_pixels)?;
                return take_window(input, *region, None, SampleStage::NONE);
            }
            RenderTarget::Fit { width, height } => {
                let out = fit_extent(bounds, *width, *height);
                if out == bounds {
                    require_budget(bounds, max_pixels)?;
                    return Ok(input.clone());
                }
                require_budget(out, max_pixels)?;
                return scale_window(input, frame, out, None, SampleStage::NONE);
            }
        }
    }
    match target {
        RenderTarget::Full => {
            require_budget((frame.width, frame.height), max_pixels)?;
            match detail {
                Some(detail) => {
                    take_window_detail(input, frame, composition.gradient, stage, detail)
                }
                None => take_window(input, frame, composition.gradient, stage),
            }
        }
        RenderTarget::Region(region) => {
            // 区域按**裁后**网格校验，再平移回源网格
            validate_region(*region, (frame.width, frame.height))?;
            let in_source = PixelRegion {
                x: frame.x + region.x,
                y: frame.y + region.y,
                width: region.width,
                height: region.height,
            };
            require_budget((region.width, region.height), max_pixels)?;
            match detail {
                Some(detail) => {
                    take_window_detail(input, in_source, composition.gradient, stage, detail)
                }
                None => take_window(input, in_source, composition.gradient, stage),
            }
        }
        RenderTarget::Fit { width, height } => {
            let base = (frame.width, frame.height);
            let out = fit_extent(base, *width, *height);
            if out == base {
                require_budget(base, max_pixels)?;
                return match detail {
                    Some(detail) => {
                        take_window_detail(input, frame, composition.gradient, stage, detail)
                    }
                    None => take_window(input, frame, composition.gradient, stage),
                };
            }
            require_budget(out, max_pixels)?;
            match detail {
                Some(detail) => {
                    scale_window_detail(input, frame, out, composition.gradient, stage, detail)
                }
                None => scale_window(input, frame, out, composition.gradient, stage),
            }
        }
    }
}

/// 裁剪后的成片网格（源坐标）。
fn composed_frame(crop: Option<CropRect>, bounds: (u32, u32)) -> Result<PixelRegion, ExecError> {
    let Some(crop) = crop else {
        return Ok(PixelRegion {
            x: 0,
            y: 0,
            width: bounds.0,
            height: bounds.1,
        });
    };
    let region = PixelRegion {
        x: crop.x,
        y: crop.y,
        width: crop.width,
        height: crop.height,
    };
    validate_region(region, bounds)?;
    Ok(region)
}

/// 半开区间校验：右／下边界必须严格落在图内。
fn validate_region(region: PixelRegion, bounds: (u32, u32)) -> Result<(), ExecError> {
    let outside = region.width == 0
        || region.height == 0
        || region
            .x
            .checked_add(region.width)
            .is_none_or(|r| r > bounds.0)
        || region
            .y
            .checked_add(region.height)
            .is_none_or(|b| b > bounds.1)
        || region.x >= bounds.0
        || region.y >= bounds.1;
    if outside {
        return Err(ExecError::RegionOutside { region, bounds });
    }
    Ok(())
}

fn require_budget(size: (u32, u32), max_pixels: u64) -> Result<(), ExecError> {
    let pixels = u64::from(size.0)
        .checked_mul(u64::from(size.1))
        .ok_or(ExecError::Overflow)?;
    if pixels > max_pixels {
        return Err(ExecError::OverBudget {
            needed_pixels: pixels,
            limit: max_pixels,
        });
    }
    Ok(())
}

/// 1:1 取片：逐样本照搬（可选点算子、曲线、颜色混合与按源坐标的局部增益），行跨距尾部的填充不参与。
fn take_window(
    input: &WorkingImage,
    region: PixelRegion,
    gradient: Option<LinearGradient>,
    stage: SampleStage<'_>,
) -> Result<WorkingImage, ExecError> {
    let stride = usize::try_from(u64::from(region.width) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let len = stride
        .checked_mul(usize::try_from(region.height).map_err(|_| ExecError::Overflow)?)
        .ok_or(ExecError::Overflow)?;
    let mut out = vec![0f32; len];
    for row in 0..region.height as usize {
        // 行号要从区域的 y 起点算起，否则会取到从第 0 行开始的错位切片
        let src_start =
            input.stride() * (region.y as usize + row) + region.x as usize * SAMPLES_PER_PIXEL;
        let src_end = src_start + stride;
        if src_end > input.as_slice().len() {
            return Err(ExecError::RegionOutside {
                region,
                bounds: (input.width(), input.height()),
            });
        }
        let dst_from = row * stride;
        let src = &input.as_slice()[src_start..src_end];
        if gradient.is_none() && stage.is_empty() {
            out[dst_from..dst_from + stride].copy_from_slice(src);
            continue;
        }
        // 局部增益按**源像素中心**计算：裁剪只是换起点，不得移动权重场
        let sy = region.y as usize + row;
        for (col, dst) in out[dst_from..dst_from + stride]
            .chunks_mut(SAMPLES_PER_PIXEL)
            .enumerate()
        {
            let sx = region.x as usize + col;
            let gain = gradient.map_or(1.0, |gradient| {
                gradient.gain_at_pixel(
                    u32::try_from(sx).unwrap_or(u32::MAX),
                    u32::try_from(sy).unwrap_or(u32::MAX),
                )
            });
            let s = &src[col * SAMPLES_PER_PIXEL..col * SAMPLES_PER_PIXEL + SAMPLES_PER_PIXEL];
            let mut rgb = [s[0], s[1], s[2]];
            stage.apply_point(&mut rgb);
            stage.apply_color(&mut rgb);
            dst[0] = rgb[0] * gain;
            dst[1] = rgb[1] * gain;
            dst[2] = rgb[2] * gain;
            dst[3] = s[3];
        }
    }
    WorkingImage::from_samples(region.width, region.height, stride, out)
        .map_err(|_| ExecError::Overflow)
}

/// Fit 行带预算：累加面与权重暂存合计 ≤4 MiB（设计 §4）。
const FIT_BAND_BUDGET_BYTES: u64 = 4 * 1024 * 1024;
/// 每目标像素的累加面：预乘 RGB 与 alpha 各一个 `f64`。
const ACC_BYTES_PER_PIXEL: u64 = 4 * 8;

/// 一行目标所需的暂存：累加面一行 + 一个源区间描述。
fn fit_row_bytes(width: u32) -> Option<u64> {
    u64::from(width)
        .checked_mul(ACC_BYTES_PER_PIXEL)
        .and_then(|row| row.checked_add(core::mem::size_of::<Span>() as u64))
}

/// 按 4 MiB 预算算出 Fit 的行带高度（至少 1 行）。
fn fit_band_rows(width: u32, height: u32) -> Result<u32, ExecError> {
    let col_bytes = u64::from(width)
        .checked_mul(core::mem::size_of::<Span>() as u64)
        .ok_or(ExecError::Overflow)?;
    let per_row = fit_row_bytes(width).ok_or(ExecError::Overflow)?;
    let budget = FIT_BAND_BUDGET_BYTES.saturating_sub(col_bytes);
    let rows = (budget / per_row.max(1))
        .max(1)
        .min(u64::from(height.max(1)));
    u32::try_from(rows).map_err(|_| ExecError::Overflow)
}

/// 该目标宽高下 Fit 行带的实际峰值（列描述 + 带内累加面与行描述）。
#[cfg(test)]
pub(crate) fn fit_band_peak_bytes(width: u32, height: u32) -> Result<u64, ExecError> {
    let rows = u64::from(fit_band_rows(width, height)?);
    let col_bytes = u64::from(width)
        .checked_mul(core::mem::size_of::<Span>() as u64)
        .ok_or(ExecError::Overflow)?;
    let per_row = fit_row_bytes(width).ok_or(ExecError::Overflow)?;
    col_bytes
        .checked_add(rows.checked_mul(per_row).ok_or(ExecError::Overflow)?)
        .ok_or(ExecError::Overflow)
}

/// 1:1 带质感：逐源块执行点算子与三质感，再按源坐标施加局部增益后写出。
fn take_window_detail(
    input: &WorkingImage,
    region: PixelRegion,
    gradient: Option<LinearGradient>,
    stage: SampleStage<'_>,
    detail: NeighborhoodOps,
) -> Result<WorkingImage, ExecError> {
    let stride = usize::try_from(u64::from(region.width) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let mut out = vec![0f32; stride * region.height as usize];
    let bounds = (input.width(), input.height());
    let apply_point = |rgb: &mut [f32; 3]| stage.apply_point(rgb);
    for core in neighborhood::block_cores(bounds) {
        let x0 = core.x.max(region.x);
        let y0 = core.y.max(region.y);
        let x1 = (core.x + core.width).min(region.x + region.width);
        let y1 = (core.y + core.height).min(region.y + region.height);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let processed = neighborhood::process_core(input, core, detail, apply_point)?;
        for sy in y0..y1 {
            let src_base = ((sy - core.y) as usize) * (core.width as usize);
            let dst_base = ((sy - region.y) as usize) * stride;
            for sx in x0..x1 {
                let mut px = processed[src_base + (sx - core.x) as usize];
                stage.apply_color_rgba(&mut px);
                if let Some(gradient) = gradient {
                    let gain = gradient.gain_at_pixel(sx, sy);
                    px[0] *= gain;
                    px[1] *= gain;
                    px[2] *= gain;
                }
                let dst = dst_base + (sx - region.x) as usize * SAMPLES_PER_PIXEL;
                out[dst..dst + SAMPLES_PER_PIXEL].copy_from_slice(&px);
            }
        }
    }
    WorkingImage::from_samples(region.width, region.height, stride, out)
        .map_err(|_| ExecError::Overflow)
}

/// 盒式面积平均，**预乘**空间求值；目标按行带累加，累加面不超过 4 MiB。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "像素累加：中间量用 f64，落回 f32 时值域已由工作图约定限制"
)]
fn scale_window(
    input: &WorkingImage,
    window: PixelRegion,
    out: (u32, u32),
    gradient: Option<LinearGradient>,
    stage: SampleStage<'_>,
) -> Result<WorkingImage, ExecError> {
    let (ow, oh) = out;
    let stride = usize::try_from(u64::from(ow) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let mut data = vec![0f32; stride * oh as usize];
    // 每个输出像素覆盖到的源列区间先算一次：纵横独立，乘起来就是二维面积权重
    let col_spans = spans(window.width, ow);
    let band = fit_band_rows(ow, oh)?;
    let mut sink = BandSink {
        window,
        out_height: oh,
        col_spans: &col_spans,
        data: &mut data,
        stride,
    };
    let mut start = 0u32;
    while start < oh {
        let end = (start + band).min(oh);
        accumulate_band(input, &mut sink, start..end, gradient, stage)?;
        start = end;
    }
    WorkingImage::from_samples(ow, oh, stride, data).map_err(|_| ExecError::Overflow)
}

/// 一条行带的输出侧：窗口、列区间与预分配的输出缓冲。
struct BandSink<'a> {
    window: PixelRegion,
    out_height: u32,
    col_spans: &'a [Span],
    data: &'a mut [f32],
    stride: usize,
}

/// 累加一条目标行带：按源行、源列顺序把预乘贡献加到 32 B／像素的 `f64` 面，
/// 再反预乘写回行带。与逐像素局部累加的顺序一致，跨带不改变任何值。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "像素累加：中间量用 f64，落回 f32 时值域已由工作图约定限制"
)]
fn accumulate_band(
    input: &WorkingImage,
    sink: &mut BandSink<'_>,
    rows: core::ops::Range<u32>,
    gradient: Option<LinearGradient>,
    stage: SampleStage<'_>,
) -> Result<(), ExecError> {
    let (band_start, band_end) = (rows.start, rows.end);
    let band_len = usize::try_from(band_end - band_start).map_err(|_| ExecError::Overflow)?;
    let mut acc = vec![[0f64; 4]; band_len * sink.col_spans.len()];
    for (band_row, oy) in (band_start..band_end).enumerate() {
        let span = span_at(sink.window.height, sink.out_height, oy);
        for (sy, ay) in weights(&span) {
            let abs_y = sink.window.y as usize + sy;
            let src_row = abs_y * input.stride();
            for (ox, col) in sink.col_spans.iter().enumerate() {
                let cell = &mut acc[band_row * sink.col_spans.len() + ox];
                for (sx, ax) in weights(col) {
                    let abs_x = sink.window.x as usize + sx;
                    let i = src_row + abs_x * SAMPLES_PER_PIXEL;
                    let s = &input.as_slice()[i..i + SAMPLES_PER_PIXEL];
                    let w = ay * ax;
                    let gain = gradient.map_or(1.0, |g| {
                        f64::from(g.gain_at_pixel(abs_x as u32, abs_y as u32))
                    });
                    // 非预乘 → 点算子 → 曲线 → 颜色混合 → 预乘后平均；局部增益作用在线性工作 RGB，alpha 不变
                    let mut rgb = [s[0], s[1], s[2]];
                    stage.apply_point(&mut rgb);
                    stage.apply_color(&mut rgb);
                    let alpha = f64::from(s[3]);
                    cell[0] += f64::from(rgb[0]) * gain * alpha * w;
                    cell[1] += f64::from(rgb[1]) * gain * alpha * w;
                    cell[2] += f64::from(rgb[2]) * gain * alpha * w;
                    cell[3] += alpha * w;
                }
            }
        }
    }
    write_band_output(
        &acc,
        band_start,
        band_end,
        sink.col_spans.len(),
        sink.data,
        sink.stride,
    );
    Ok(())
}

/// Fit 带质感：逐目标行带累加**源块处理后**的预乘样本，源块按固定源顺序遍历。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "像素累加：中间量用 f64，落回 f32 时值域已由工作图约定限制"
)]
fn scale_window_detail(
    input: &WorkingImage,
    window: PixelRegion,
    out: (u32, u32),
    gradient: Option<LinearGradient>,
    stage: SampleStage<'_>,
    detail: NeighborhoodOps,
) -> Result<WorkingImage, ExecError> {
    let (ow, oh) = out;
    let stride = usize::try_from(u64::from(ow) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let mut data = vec![0f32; stride * oh as usize];
    let col_spans = spans(window.width, ow);
    let mut col_of: Vec<(u32, f64)> = vec![(0, 0.0); window.width as usize];
    for (ox, span) in col_spans.iter().enumerate() {
        for (sx, weight) in weights(span) {
            col_of[sx] = (ox as u32, weight);
        }
    }
    let bounds = (input.width(), input.height());
    let apply_point = |rgb: &mut [f32; 3]| stage.apply_point(rgb);
    let band = fit_band_rows(ow, oh)?;
    let mut start = 0u32;
    while start < oh {
        let end = (start + band).min(oh);
        let band_len = (end - start) as usize;
        let mut row_spans = Vec::with_capacity(band_len);
        for oy in start..end {
            row_spans.push(span_at(window.height, oh, oy));
        }
        let src_lo = row_spans.first().map_or(0, |span| span.lo);
        let src_hi = row_spans.last().map_or(0, |span| span.hi);
        let mut row_of = vec![(0usize, 0f64); src_hi - src_lo];
        for (band_row, span) in row_spans.iter().enumerate() {
            for (sy, weight) in weights(span) {
                row_of[sy - src_lo] = (band_row, weight);
            }
        }
        let mut acc = vec![[0f64; 4]; band_len * ow as usize];
        let first_y = window.y + u32::try_from(src_lo).unwrap_or(u32::MAX);
        let last_y = window.y + u32::try_from(src_hi).unwrap_or(u32::MAX);
        for core in neighborhood::block_cores(bounds) {
            let ix0 = core.x.max(window.x);
            let ix1 = (core.x + core.width).min(window.x + window.width);
            let iy0 = core.y.max(first_y);
            let iy1 = (core.y + core.height).min(last_y);
            if ix0 >= ix1 || iy0 >= iy1 {
                continue;
            }
            let processed = neighborhood::process_core(input, core, detail, apply_point)?;
            for y in iy0..iy1 {
                let rel_y = (y - window.y) as usize;
                let (band_row, wy) = row_of[rel_y - src_lo];
                let src_base = ((y - core.y) as usize) * (core.width as usize);
                for x in ix0..ix1 {
                    let rel_x = (x - window.x) as usize;
                    let (ox, wx) = col_of[rel_x];
                    let mut px = processed[src_base + (x - core.x) as usize];
                    stage.apply_color_rgba(&mut px);
                    let gain = gradient.map_or(1.0, |g| f64::from(g.gain_at_pixel(x, y)));
                    let w = wy * wx;
                    let alpha = f64::from(px[3]);
                    let cell = &mut acc[band_row * ow as usize + ox as usize];
                    cell[0] += f64::from(px[0]) * gain * alpha * w;
                    cell[1] += f64::from(px[1]) * gain * alpha * w;
                    cell[2] += f64::from(px[2]) * gain * alpha * w;
                    cell[3] += alpha * w;
                }
            }
        }
        write_band_output(&acc, start, end, ow as usize, &mut data, stride);
        start = end;
    }
    WorkingImage::from_samples(ow, oh, stride, data).map_err(|_| ExecError::Overflow)
}

/// 把一条行带的累加面反预乘写回输出；全透明像素归零。
#[allow(
    clippy::cast_possible_truncation,
    clippy::float_arithmetic,
    reason = "像素落回 f32 的值域由工作图约定限制"
)]
fn write_band_output(
    acc: &[[f64; 4]],
    band_start: u32,
    band_end: u32,
    width: usize,
    data: &mut [f32],
    stride: usize,
) {
    for (band_row, oy) in (band_start..band_end).enumerate() {
        for (ox, cell) in acc[band_row * width..(band_row + 1) * width]
            .iter()
            .enumerate()
        {
            let o = oy as usize * stride + ox * SAMPLES_PER_PIXEL;
            let pa = cell[3];
            if pa == 0.0 {
                // 全透明：按约定 RGBA 归零，不留"透明下藏色"
                data[o..o + SAMPLES_PER_PIXEL].copy_from_slice(&[0.0; SAMPLES_PER_PIXEL]);
            } else {
                data[o] = (cell[0] / pa) as f32;
                data[o + 1] = (cell[1] / pa) as f32;
                data[o + 2] = (cell[2] / pa) as f32;
                data[o + 3] = pa as f32;
            }
        }
    }
}

/// 一个输出像素在源坐标上覆盖的半开区间。
#[derive(Debug, Clone, Copy)]
struct Span {
    lo: usize,
    hi: usize,
    u0: f64,
    u1: f64,
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "u0/u1 由 src、dst 直接算出，恒落在 [0, src] 内"
)]
fn span_at(src: u32, dst: u32, i: u32) -> Span {
    let s = f64::from(src);
    let d = f64::from(dst);
    let u0 = f64::from(i) * s / d;
    let u1 = f64::from(i + 1) * s / d;
    let lo = u0.floor() as usize;
    let hi = (u1.ceil() as usize).clamp(lo + 1, src as usize);
    Span { lo, hi, u0, u1 }
}

fn spans(src: u32, dst: u32) -> Vec<Span> {
    (0..dst).map(|i| span_at(src, dst, i)).collect()
}

/// 精确面积权重：被覆盖的每个源像素按其与该输出区间的重叠比例计权。
///
/// 每个输出像素的权重和恰为 1——均匀场缩放后仍逐点等于原值、棋盘 2 倍缩小精确落在 0.5，
/// 这两条都有测试兜着；用"覆盖到的像素数均分"则会在非整数比上整体偏色。
fn weights(span: &Span) -> impl Iterator<Item = (usize, f64)> {
    let len = span.u1 - span.u0;
    let (lo, hi) = (span.lo, span.hi);
    (lo..hi).map(move |i| {
        let edge = f64::from(u32::try_from(i).unwrap_or(u32::MAX));
        let a = span.u0.max(edge);
        let b = span.u1.min(edge + 1.0);
        (i, ((b - a) / len).max(0.0))
    })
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

    fn solid(w: u32, h: u32, px: [f32; 4]) -> WorkingImage {
        let mut img = WorkingImage::zeros(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                img.set_pixel(x, y, px);
            }
        }
        img
    }

    /// 左上亮、右下暗的不对称图：任何上下／左右错位都会在这里露出来。
    fn asymmetric(w: u32, h: u32) -> WorkingImage {
        let mut img = WorkingImage::zeros(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                let v = 0.25 + 0.75 * (x + y * w) as f32 / (w * h) as f32;
                img.set_pixel(x, y, [v, v * 0.5, 1.0 - v, 1.0]);
            }
        }
        img
    }

    const ALL: u64 = u64::MAX;

    #[test]
    fn full_target_delivers_the_untouched_working_image() {
        let src = asymmetric(7, 5);
        let out = execute(&src, &RenderTarget::Full, ALL).unwrap();
        assert_eq!((out.width(), out.height()), (7, 5));
        assert_eq!(out.as_slice(), src.as_slice());
    }

    #[test]
    fn region_is_one_to_one_and_bit_exact() {
        // 100% 必须是物理像素 1:1：与源同坐标逐样本相等，不发生任何重采样
        let src = asymmetric(32, 20);
        for region in [
            PixelRegion {
                x: 0,
                y: 0,
                width: 8,
                height: 8,
            },
            PixelRegion {
                x: 11,
                y: 3,
                width: 5,
                height: 7,
            },
            // 恰好贴右／贴下边界（半开区间）
            PixelRegion {
                x: 24,
                y: 12,
                width: 8,
                height: 8,
            },
        ] {
            let out = execute(&src, &RenderTarget::Region(region), ALL).unwrap();
            assert_eq!((out.width(), out.height()), (region.width, region.height));
            for y in 0..region.height {
                for x in 0..region.width {
                    assert_eq!(
                        out.pixel(x, y).unwrap(),
                        src.pixel(region.x + x, region.y + y).unwrap(),
                        "({x},{y}) 不是 1:1 取片"
                    );
                }
            }
        }
    }

    #[test]
    fn half_open_bounds_are_enforced() {
        let src = solid(10, 10, [0.5, 0.5, 0.5, 1.0]);
        // 越界一格就要报错，而不是悄悄夹到边界
        let e = execute(
            &src,
            &RenderTarget::Region(PixelRegion {
                x: 5,
                y: 5,
                width: 6,
                height: 1,
            }),
            ALL,
        )
        .unwrap_err();
        assert!(matches!(e, ExecError::RegionOutside { .. }), "{e}");
        // 恰好到边界合法
        assert!(
            execute(
                &src,
                &RenderTarget::Region(PixelRegion {
                    x: 5,
                    y: 5,
                    width: 5,
                    height: 5,
                }),
                ALL,
            )
            .is_ok()
        );
        for zero in [
            PixelRegion {
                x: 0,
                y: 0,
                width: 0,
                height: 4,
            },
            PixelRegion {
                x: 10,
                y: 0,
                width: 1,
                height: 1,
            },
        ] {
            assert!(
                execute(&src, &RenderTarget::Region(zero), ALL).is_err(),
                "{zero:?} 不该被接受"
            );
        }
    }

    #[test]
    fn fit_never_upscales() {
        let src = solid(64, 48, [0.2, 0.4, 0.6, 1.0]);
        for (w, h) in [(1024, 1024), (64, 48), (200, 30), (30, 200)] {
            let out = execute(
                &src,
                &RenderTarget::Fit {
                    width: w,
                    height: h,
                },
                ALL,
            )
            .unwrap();
            let (ow, oh) = (out.width(), out.height());
            assert!(
                ow <= src.width() && oh <= src.height(),
                "{w}x{h} → {ow}x{oh} 放大了"
            );
        }
        // 框比图大：原样交付，逐样本一致（"缩小的位图放大交付"就是靠这条拦住）
        let big = execute(
            &src,
            &RenderTarget::Fit {
                width: 4000,
                height: 4000,
            },
            ALL,
        )
        .unwrap();
        assert_eq!(big.as_slice(), src.as_slice());
        assert_eq!((big.width(), big.height()), (64, 48));
    }

    #[test]
    fn fit_keeps_aspect_and_fits_inside_the_box() {
        let src = asymmetric(120, 80);
        let out = execute(
            &src,
            &RenderTarget::Fit {
                width: 30,
                height: 30,
            },
            ALL,
        )
        .unwrap();
        assert_eq!((out.width(), out.height()), (30, 20));
        assert!(f64::from(out.width()) / f64::from(out.height()) - 1.5 < 0.01);
        // 非整数比：100×70 装进 33×33 → 33×23（等比且不超过框）
        let src = asymmetric(100, 70);
        let out = execute(
            &src,
            &RenderTarget::Fit {
                width: 33,
                height: 33,
            },
            ALL,
        )
        .unwrap();
        assert!(out.width() <= 33 && out.height() <= 33);
        assert_eq!((out.width(), out.height()), (33, 23));
    }

    #[test]
    fn uniform_field_stays_uniform_under_scaling() {
        // 面积平均的基本正确性：均匀场缩放后仍逐点等于同一值（无偏移、无边缘渗色）
        let src = solid(64, 64, [0.25, 0.5, 0.75, 1.0]);
        let out = execute(
            &src,
            &RenderTarget::Fit {
                width: 20,
                height: 20,
            },
            ALL,
        )
        .unwrap();
        let want = [0.25f32, 0.5, 0.75, 1.0];
        for y in 0..out.height() {
            for x in 0..out.width() {
                let px = out.pixel(x, y).unwrap();
                for c in 0..4 {
                    assert!(
                        (f64::from(px[c]) - f64::from(want[c])).abs() < 1e-5,
                        "({x},{y}) = {px:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn checkerboard_downscale_averages_exactly() {
        // 1 px 棋盘整 2 倍缩小：每格黑白各半，均值必须是 0.5（参考像素由构造直接给出）
        let mut src = WorkingImage::zeros(8, 8).unwrap();
        for y in 0..8 {
            for x in 0..8 {
                let v = if (x + y) % 2 == 0 { 1.0 } else { 0.0 };
                src.set_pixel(x, y, [v, v, v, 1.0]);
            }
        }
        let out = execute(
            &src,
            &RenderTarget::Fit {
                width: 4,
                height: 4,
            },
            ALL,
        )
        .unwrap();
        for y in 0..4 {
            for x in 0..4 {
                let px = out.pixel(x, y).unwrap();
                assert!((px[0] - 0.5).abs() < 1e-6, "({x},{y}) = {px:?}");
            }
        }
    }

    #[test]
    fn transparent_pixels_do_not_bleed_colour_into_edges() {
        // 一半不透明纯白、一半全透明但藏着饱和颜色：
        // 非预乘直接平均会得到"发白的杂色"，预乘空间平均必须仍是纯白
        let mut src = WorkingImage::zeros(4, 1).unwrap();
        for x in 0..2 {
            src.set_pixel(x, 0, [1.0, 1.0, 1.0, 1.0]);
        }
        for x in 2..4 {
            // 约定：A==0 的像素按全 0 存（先规范化），缩放不得从透明区带出色
            src.set_pixel(x, 0, [0.0, 0.0, 0.0, 0.0]);
        }
        src.normalize_fully_transparent();
        let out = execute(
            &src,
            &RenderTarget::Fit {
                width: 2,
                height: 1,
            },
            ALL,
        )
        .unwrap();
        let left = out.pixel(0, 0).unwrap();
        let right = out.pixel(1, 0).unwrap();
        assert!(
            (left[0] - 1.0).abs() < 1e-6 && (left[3] - 1.0).abs() < 1e-6,
            "{left:?}"
        );
        assert_eq!(
            right,
            [0.0, 0.0, 0.0, 0.0],
            "透明区被平均成了可见颜色：{right:?}"
        );
    }

    #[test]
    fn partial_alpha_is_weighted_not_dropped() {
        // 预乘平均后还原：0.5 透明的白与不透明的白各半 ⇒ 结果仍是白，alpha 为 0.5
        let mut src = WorkingImage::zeros(2, 1).unwrap();
        src.set_pixel(0, 0, [1.0, 1.0, 1.0, 1.0]);
        src.set_pixel(1, 0, [1.0, 1.0, 1.0, 0.0]);
        let out = execute(
            &src,
            &RenderTarget::Fit {
                width: 1,
                height: 1,
            },
            ALL,
        )
        .unwrap();
        let px = out.pixel(0, 0).unwrap();
        assert!((px[3] - 0.5).abs() < 1e-6, "alpha {px:?}");
        assert!((px[0] - 1.0).abs() < 1e-5, "RGB 被预乘搞偏：{px:?}");
    }

    #[test]
    fn budget_is_checked_before_allocating() {
        let src = asymmetric(64, 64);
        let e = execute(&src, &RenderTarget::Full, 100).unwrap_err();
        assert_eq!(
            e,
            ExecError::OverBudget {
                needed_pixels: 64 * 64,
                limit: 100
            }
        );
        // 区域目标按裁片大小收账，不是按原图
        let e = execute(
            &src,
            &RenderTarget::Region(PixelRegion {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            }),
            50,
        )
        .unwrap_err();
        assert!(matches!(
            e,
            ExecError::OverBudget {
                needed_pixels: 100,
                ..
            }
        ));
    }

    #[test]
    fn target_extent_matches_execute_for_every_target() {
        let src = asymmetric(41, 17);
        for target in [
            RenderTarget::Full,
            RenderTarget::Fit {
                width: 12,
                height: 12,
            },
            RenderTarget::Region(PixelRegion {
                x: 3,
                y: 4,
                width: 9,
                height: 6,
            }),
        ] {
            let predicted = target_extent((src.width(), src.height()), &target);
            let got = execute(&src, &target, ALL).unwrap();
            assert_eq!(
                (got.width(), got.height()),
                predicted,
                "{target:?} 的预测尺寸与实际不符"
            );
        }
    }

    #[test]
    fn strided_input_is_read_through_its_real_row_length() {
        // 带跨距填充的工作图（RAW 显影就是这种）：取片必须按 stride 走，不能按紧凑行算
        let mut img = WorkingImage::zeros(6, 4).unwrap();
        for y in 0..4 {
            for x in 0..6 {
                img.set_pixel(x, y, [x as f32, y as f32, 0.0, 1.0]);
            }
        }
        let padded = WorkingImage::from_samples(6, 4, 8 * SAMPLES_PER_PIXEL, {
            let mut data = vec![0f32; 8 * SAMPLES_PER_PIXEL * 4];
            for y in 0..4usize {
                for x in 0..6usize {
                    let o = y * 8 * SAMPLES_PER_PIXEL + x * SAMPLES_PER_PIXEL;
                    data[o] = x as f32;
                    data[o + 1] = y as f32;
                    data[o + 2] = 0.0;
                    data[o + 3] = 1.0;
                }
            }
            data
        })
        .unwrap();
        assert_eq!(padded.stride(), 8 * SAMPLES_PER_PIXEL);
        let out = execute(
            &padded,
            &RenderTarget::Region(PixelRegion {
                x: 2,
                y: 1,
                width: 3,
                height: 2,
            }),
            ALL,
        )
        .unwrap();
        assert_eq!(out.pixel(0, 0).unwrap(), [2.0, 1.0, 0.0, 1.0]);
        assert_eq!(out.pixel(2, 1).unwrap(), [4.0, 2.0, 0.0, 1.0]);
        assert_eq!(out.stride(), 3 * SAMPLES_PER_PIXEL, "裁片应回到紧凑布局");
    }

    #[test]
    fn spans_partition_each_axis_without_gaps() {
        // 覆盖区间不重不漏，且权重和为 1
        let span = spans(8, 4);
        assert_eq!(span.len(), 4);
        assert_eq!((span[0].lo, span[0].hi), (0, 2));
        assert_eq!((span[3].lo, span[3].hi), (6, 8));
        // 每个输出像素的权重和为 1，且所有区间拼起来覆盖整行不重不漏
        for s in &span {
            let sum: f64 = weights(s).map(|(_, w)| w).sum();
            assert!((sum - 1.0).abs() < 1e-12, "{s:?} 权重和 {sum}");
        }
        let non_integer = spans(7, 3);
        for s in &non_integer {
            let sum: f64 = weights(s).map(|(_, w)| w).sum();
            assert!((sum - 1.0).abs() < 1e-12, "非整数比 {s:?} 权重和 {sum}");
        }
    }

    // ---- C04 任务 2.1：裁剪与局部渐变的像素规则 ----

    use crate::document::GradientEnd;

    /// `WorkingImage::pixel` 返回 Option：越界就该炸测试，不想每处都 unwrap
    fn px(img: &WorkingImage, x: u32, y: u32) -> [f32; 4] {
        img.pixel(x, y).expect("夹具内坐标必然在界内")
    }

    fn grad(x0: f32, y0: f32, x1: f32, y1: f32, ev: f32) -> LinearGradient {
        LinearGradient {
            start: GradientEnd { x: x0, y: y0 },
            end: GradientEnd { x: x1, y: y1 },
            exposure_ev: ev,
        }
    }

    /// 从取样定义独立重算一遍期望增益（不复用实现的辅助函数）。
    fn expected_gain(g: &LinearGradient, px: u32, py: u32) -> f32 {
        let cx = px as f32 + 0.5;
        let cy = py as f32 + 0.5;
        let dx = g.end.x - g.start.x;
        let dy = g.end.y - g.start.y;
        let denom = dx * dx + dy * dy;
        let t = ((cx - g.start.x) * dx + (cy - g.start.y) * dy) / denom;
        (2f32).powf(t.clamp(0.0, 1.0) * g.exposure_ev)
    }

    #[test]
    fn crop_defines_the_composed_grid_and_region_maps_back_to_source() {
        // 8×6 的不对称图：裁 [2,3) × [1,5)，100% 取片按**裁后**坐标给
        let src = asymmetric(8, 6);
        let crop = CropRect {
            x: 3,
            y: 2,
            width: 5,
            height: 4,
        };
        let composition = Composition {
            crop: Some(crop),
            gradient: None,
        };
        let full = execute_composed(&src, &composition, &RenderTarget::Full, ALL).unwrap();
        assert_eq!((full.width(), full.height()), (5, 4), "成片尺寸 = 裁剪宽高");
        // 裁后 (0,0) 必须等于源 (3,2)：错位一格就会被这条抓到
        assert_eq!(px(&full, 0, 0), px(&src, 3, 2));
        assert_eq!(px(&full, 4, 3), px(&src, 7, 5));
        // 裁后网格上的 100% 取片与"先裁再取"结果一致
        let tile = execute_composed(
            &src,
            &composition,
            &RenderTarget::Region(PixelRegion {
                x: 1,
                y: 1,
                width: 3,
                height: 2,
            }),
            ALL,
        )
        .unwrap();
        assert_eq!((tile.width(), tile.height()), (3, 2));
        for y in 0..2 {
            for x in 0..3 {
                assert_eq!(px(&tile, x, y), px(&full, x + 1, y + 1));
            }
        }
        // 裁后坐标越界必须被拒（不是静默夹到边界）
        assert!(matches!(
            execute_composed(
                &src,
                &composition,
                &RenderTarget::Region(PixelRegion {
                    x: 3,
                    y: 0,
                    width: 3,
                    height: 2,
                }),
                ALL
            ),
            Err(ExecError::RegionOutside { .. })
        ));
    }

    #[test]
    fn crop_outside_the_working_image_is_refused() {
        let src = asymmetric(8, 6);
        let composition = Composition {
            crop: Some(CropRect {
                x: 6,
                y: 0,
                width: 4,
                height: 4,
            }),
            gradient: None,
        };
        assert!(matches!(
            execute_composed(&src, &composition, &RenderTarget::Full, ALL),
            Err(ExecError::RegionOutside { .. })
        ));
    }

    #[test]
    fn local_gain_follows_source_coordinates_and_leaves_alpha_alone() {
        // 半透明样本：alpha 必须逐位不变，RGB 按源坐标乘增益
        let mut src = WorkingImage::zeros(10, 4).unwrap();
        for y in 0..4 {
            for x in 0..10 {
                src.set_pixel(x, y, [0.5, 0.25, 0.75, 0.4]);
            }
        }
        let g = grad(2.0, 0.0, 6.0, 0.0, 1.5);
        let composition = Composition {
            crop: None,
            gradient: Some(g),
        };
        let out = execute_composed(&src, &composition, &RenderTarget::Full, ALL).unwrap();
        for x in 0..10 {
            let gain = expected_gain(&g, x, 0);
            let got = px(&out, x, 2);
            assert_eq!(got[3], 0.4, "alpha 不得被局部增益改写");
            assert_eq!(got[0], 0.5 * gain, "x={x} 的线性 RGB 增益");
            assert_eq!(got[1], 0.25 * gain);
            assert_eq!(got[2], 0.75 * gain);
        }
        // 起点侧恰为 1、终点侧恰为 2^EV、两侧之外截断
        assert_eq!(px(&out, 0, 0)[0], 0.5);
        assert_eq!(px(&out, 9, 0)[0], 0.5 * (2f32).powf(1.5));
    }

    #[test]
    fn crop_does_not_move_the_gradient_field() {
        // 先设渐变再裁剪：被裁掉的区域不改变保留区域的权重；扩大裁剪时
        // 新露出的区域仍按原源坐标计算（W05 的"端点不漂移"）
        let src = asymmetric(12, 3);
        let g = grad(0.0, 0.0, 12.0, 0.0, 1.0);
        let small = Composition {
            crop: Some(CropRect {
                x: 4,
                y: 0,
                width: 4,
                height: 3,
            }),
            gradient: Some(g),
        };
        let big = Composition {
            crop: Some(CropRect {
                x: 2,
                y: 0,
                width: 8,
                height: 3,
            }),
            gradient: Some(g),
        };
        let a = execute_composed(&src, &small, &RenderTarget::Full, ALL).unwrap();
        let b = execute_composed(&src, &big, &RenderTarget::Full, ALL).unwrap();
        // 重叠区域逐位相同：裁剪没有把渐变场跟着平移
        for x in 0..4 {
            for y in 0..3 {
                assert_eq!(px(&a, x, y), px(&b, x + 2, y), "重叠列 {x}");
            }
        }
        // 新露出的列按源坐标取值，而不是按新起点重算
        assert_eq!(px(&b, 0, 1)[0], px(&src, 2, 1)[0] * expected_gain(&g, 2, 1));
    }

    #[test]
    fn fit_resamples_the_cropped_frame_only_and_keeps_no_upscale_rule() {
        // 60×40 裁到 30×20，再适窗 10×10：只缩不放，且缩放的是裁后网格
        let src = asymmetric(60, 40);
        let composition = Composition {
            crop: Some(CropRect {
                x: 10,
                y: 5,
                width: 30,
                height: 20,
            }),
            gradient: None,
        };
        let fit = execute_composed(
            &src,
            &composition,
            &RenderTarget::Fit {
                width: 10,
                height: 10,
            },
            ALL,
        )
        .unwrap();
        assert_eq!(
            (fit.width(), fit.height()),
            (10, 7),
            "按裁后 30×20 等比缩放"
        );
        let small_frame = execute_composed(
            &src,
            &Composition {
                crop: Some(CropRect {
                    x: 10,
                    y: 5,
                    width: 30,
                    height: 20,
                }),
                gradient: None,
            },
            &RenderTarget::Fit {
                width: 64,
                height: 64,
            },
            ALL,
        )
        .unwrap();
        assert_eq!(
            (small_frame.width(), small_frame.height()),
            (30, 20),
            "框够大时交付裁后原尺寸，绝不放大"
        );
    }

    #[test]
    fn uniform_field_with_gain_stays_exact_after_scaling() {
        // 均匀场 + 局部增益 + 缩放：每个输出像素都应等于同一个值（面积权重和为 1）
        let mut src = WorkingImage::zeros(16, 16).unwrap();
        for y in 0..16 {
            for x in 0..16 {
                src.set_pixel(x, y, [0.5, 0.5, 0.5, 1.0]);
            }
        }
        let g = grad(0.0, 0.0, 16.0, 0.0, 1.0);
        let out = execute_composed(
            &src,
            &Composition {
                crop: None,
                gradient: Some(g),
            },
            &RenderTarget::Fit {
                width: 4,
                height: 4,
            },
            ALL,
        )
        .unwrap();
        // 每列跨 4 个源像素，增益在该列内不恒定 → 得到该列的平均增益，
        // 但同一列的 4 行必须完全相同（横向无关的渐变不该纵向变化）
        for x in 0..4 {
            let first = px(&out, x, 0);
            for y in 1..4 {
                assert_eq!(px(&out, x, y), first, "列 {x} 上下必须一致");
            }
            assert!(first[0] > 0.5, "渐变正向必须变亮");
            assert_eq!(first[3], 1.0);
        }
        assert!(px(&out, 3, 0)[0] > px(&out, 0, 0)[0], "权重沿渐变方向递增");
    }

    #[test]
    fn identity_composition_is_bitwise_identical_to_c03_path() {
        // 无裁剪无渐变必须走 C03 的既有语义：逐位相同，且不额外拷贝
        let src = asymmetric(13, 7);
        for target in [
            RenderTarget::Full,
            RenderTarget::Region(PixelRegion {
                x: 2,
                y: 1,
                width: 5,
                height: 4,
            }),
            RenderTarget::Fit {
                width: 6,
                height: 6,
            },
        ] {
            let legacy = execute(&src, &target, ALL).unwrap();
            let composed = execute_composed(&src, &Composition::NONE, &target, ALL).unwrap();
            assert_eq!(composed.as_slice(), legacy.as_slice(), "{target:?}");
        }
    }

    #[test]
    fn budget_is_checked_against_the_cropped_extent() {
        let src = asymmetric(40, 40);
        let composition = Composition {
            crop: Some(CropRect {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            }),
            gradient: None,
        };
        // 裁后只有 16 像素：按成片网格判预算，而不是按源 1600 像素
        assert!(execute_composed(&src, &composition, &RenderTarget::Full, 16).is_ok());
        let big = execute(&src, &RenderTarget::Full, 100).unwrap_err();
        assert!(matches!(big, ExecError::OverBudget { .. }));
    }

    fn wb_snapshot(ev: f32, temperature: f32, tint: f32) -> crate::ImagingSnapshot {
        use crate::{Domain, ImageVersions, ParamKey, ParamSet, ParamValue, SourceKind};
        let mut params = ParamSet::new();
        for (key, value) in [
            ("exposure.ev", ev),
            ("color.temperature", temperature),
            ("color.tint", tint),
        ] {
            let domain = if key.starts_with("exposure") {
                Domain::Exposure
            } else {
                Domain::Color
            };
            let name = key.split_once('.').unwrap().1;
            params
                .insert(
                    &ParamKey::new(domain, name),
                    ParamValue::F32(value),
                    SourceKind::Ordinary,
                )
                .unwrap();
        }
        crate::ImagingSnapshot {
            source: crate::SourceIdentity::new("a".repeat(64)),
            source_kind: SourceKind::Ordinary,
            params,
            crop: None,
            gradient: None,
            versions: ImageVersions {
                engine: crate::ENGINE_VERSION.into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "2".into(),
            },
            revision: 1,
        }
    }

    #[test]
    fn ordinary_white_balance_applies_after_ev_and_keeps_alpha() {
        // EV 由 io 的工作图入口施加；执行器只负责 EV 之后的校色
        let src = asymmetric(3, 2);
        let mut src_ev = src.clone();
        for y in 0..src.height() {
            for x in 0..src.width() {
                let p = src.pixel(x, y).unwrap();
                src_ev.set_pixel(x, y, [p[0] * 2.0, p[1] * 2.0, p[2] * 2.0, p[3]]);
            }
        }
        let snapshot = wb_snapshot(1.0, 0.5, -0.25);
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let out = execute_plan(&plan, &src_ev, ALL).unwrap();
        let wb = crate::ordinary_white_balance_gains(0.5, -0.25);
        for y in 0..src.height() {
            for x in 0..src.width() {
                let before = src_ev.pixel(x, y).unwrap();
                let after = out.pixel(x, y).unwrap();
                for c in 0..3 {
                    let expected = before[c] * wb[c];
                    assert!(
                        (after[c] - expected).abs() <= 1e-6 * expected.abs().max(1.0),
                        "({x},{y})[c{c}] {} != {expected}",
                        after[c]
                    );
                }
                assert_eq!(after[3], before[3], "alpha 必须不变");
            }
        }
        // 只复位白平衡：与从未设过白平衡的 EV-only 工作图像素逐样本一致
        let reset = wb_snapshot(1.0, 0.0, 0.0);
        let reset_plan = RenderPlan::compile(&reset, RenderTarget::Full).unwrap();
        let ev_only = execute_plan(&reset_plan, &src_ev, ALL).unwrap();
        assert_eq!(ev_only.as_slice(), src_ev.as_slice());
    }

    /// 独立双精度参考：逐输出像素扫描整个源窗，直接算覆盖比例后再预乘平均。
    #[allow(clippy::too_many_lines)]
    fn reference_fit(
        input: &WorkingImage,
        window: PixelRegion,
        out: (u32, u32),
        gradient: LinearGradient,
    ) -> Vec<[f64; 4]> {
        let (ow, oh) = out;
        let mut result = vec![[0f64; 4]; (ow * oh) as usize];
        for oy in 0..oh {
            let v0 = f64::from(oy) * f64::from(window.height) / f64::from(oh);
            let v1 = f64::from(oy + 1) * f64::from(window.height) / f64::from(oh);
            for ox in 0..ow {
                let u0 = f64::from(ox) * f64::from(window.width) / f64::from(ow);
                let u1 = f64::from(ox + 1) * f64::from(window.width) / f64::from(ow);
                let (mut pr, mut pg, mut pb, mut pa) = (0f64, 0f64, 0f64, 0f64);
                for sy in 0..window.height {
                    let wy = overlap(v0, v1, sy) / (v1 - v0);
                    if wy <= 0.0 {
                        continue;
                    }
                    for sx in 0..window.width {
                        let wx = overlap(u0, u1, sx) / (u1 - u0);
                        if wx <= 0.0 {
                            continue;
                        }
                        let px = input.pixel(window.x + sx, window.y + sy).unwrap();
                        let gain = f64::from(gradient.gain_at_pixel(window.x + sx, window.y + sy));
                        let w = wy * wx;
                        pr += f64::from(px[0]) * gain * f64::from(px[3]) * w;
                        pg += f64::from(px[1]) * gain * f64::from(px[3]) * w;
                        pb += f64::from(px[2]) * gain * f64::from(px[3]) * w;
                        pa += f64::from(px[3]) * w;
                    }
                }
                result[(oy * ow + ox) as usize] = if pa == 0.0 {
                    [0.0; 4]
                } else {
                    [pr / pa, pg / pa, pb / pa, pa]
                };
            }
        }
        result
    }

    fn overlap(u0: f64, u1: f64, index: u32) -> f64 {
        let edge = f64::from(index);
        (u1.min(edge + 1.0) - u0.max(edge)).max(0.0)
    }

    #[test]
    fn fit_matches_independent_linear_area_reference_with_alpha_and_gradient() {
        let (w, h) = (37u32, 23u32);
        let mut src = WorkingImage::zeros(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                let alpha = match (x + y) % 4 {
                    0 => 0.0,
                    1 => 1.0 / 65535.0,
                    2 => 0.5,
                    _ => 1.0,
                };
                let r = 0.1 + 0.8 * f64::from(x) / f64::from(w - 1);
                let g = 0.2 + 0.6 * f64::from(y) / f64::from(h - 1);
                #[allow(clippy::cast_possible_truncation)]
                src.set_pixel(x, y, [r as f32, g as f32, (1.0 - r) as f32, alpha]);
            }
        }
        src.normalize_fully_transparent();
        let gradient = LinearGradient {
            start: crate::GradientEnd { x: 3.5, y: 2.0 },
            end: crate::GradientEnd { x: 30.0, y: 18.0 },
            exposure_ev: 1.2,
        };
        let out = execute_composed(
            &src,
            &Composition {
                crop: None,
                gradient: Some(gradient),
            },
            &RenderTarget::Fit {
                width: 16,
                height: 10,
            },
            ALL,
        )
        .unwrap();
        assert_eq!((out.width(), out.height()), (16, 10), "非整数比缩放");
        let window = PixelRegion {
            x: 0,
            y: 0,
            width: w,
            height: h,
        };
        let reference = reference_fit(&src, window, (16, 10), gradient);
        for y in 0..out.height() {
            for x in 0..out.width() {
                let got = out.pixel(x, y).unwrap();
                let want = reference[(y * out.width() + x) as usize];
                for channel in 0..4 {
                    let tolerance = 3e-6 * want[channel].abs().max(1.0);
                    assert!(
                        (f64::from(got[channel]) - want[channel]).abs() <= tolerance,
                        "({x},{y})[c{channel}] {} vs {}",
                        got[channel],
                        want[channel]
                    );
                }
            }
        }
    }

    #[test]
    fn full_bands_stitch_into_the_single_full_result() {
        // 裁剪 + 纹理：逐带结果必须与一次性 Full 同坐标逐字节相同
        let src = gray_cosine(300, 40, 4.0);
        let mut snapshot = detail_snapshot(&[("detail.texture", 0.5)]);
        snapshot.crop = Some(CropRect {
            x: 17,
            y: 3,
            width: 260,
            height: 35,
        });
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let full = execute_plan(&plan, &src, ALL).unwrap();
        assert_eq!((full.width(), full.height()), (260, 35));
        for (first, rows) in [(0u32, 7u32), (7, 11), (18, 17)] {
            let band = execute_full_band(&plan, &src, first, rows).unwrap();
            assert_eq!((band.width(), band.height()), (260, rows));
            for y in 0..rows {
                for x in 0..260 {
                    assert_eq!(
                        band.pixel(x, y).unwrap(),
                        full.pixel(x, first + y).unwrap(),
                        "带 {first}+{rows} 在 ({x},{y}) 不一致"
                    );
                }
            }
        }
        assert!(
            execute_full_band(&plan, &src, 30, 10).is_err(),
            "越界行带必须拒绝"
        );
    }

    #[test]
    fn fit_row_band_peak_is_bounded_and_smaller_than_full_accumulation() {
        let mut peaks = Vec::new();
        for (w, h) in [(64u32, 48u32), (1600u32, 1000u32), (3840u32, 2160u32)] {
            let peak = fit_band_peak_bytes(w, h).unwrap();
            assert!(
                peak <= FIT_BAND_BUDGET_BYTES,
                "{w}x{h} 行带峰值 {peak} 超 4 MiB"
            );
            peaks.push((w, h, peak));
        }
        // 生产预览尺寸的整目标累加面是 51.2 MB，行带必须显著小于它
        let whole = 1600u64 * ACC_BYTES_PER_PIXEL * 1000;
        assert!(fit_band_peak_bytes(1600, 1000).unwrap() < whole);
        println!("fit band peaks (w, h, bytes): {peaks:?}");
    }

    fn detail_snapshot(pairs: &[(&str, f32)]) -> crate::ImagingSnapshot {
        use crate::{Domain, ImageVersions, ParamKey, ParamSet, ParamValue, SourceKind};
        let mut params = ParamSet::new();
        for (key, value) in pairs {
            let (domain_name, name) = key.split_once('.').expect("domain.name");
            let domain = match domain_name {
                "exposure" => Domain::Exposure,
                "color" => Domain::Color,
                "tone" => Domain::Tone,
                "detail" => Domain::Detail,
                other => panic!("unknown domain {other}"),
            };
            params
                .insert(
                    &ParamKey::new(domain, name),
                    ParamValue::F32(*value),
                    SourceKind::Ordinary,
                )
                .unwrap();
        }
        crate::ImagingSnapshot {
            source: crate::SourceIdentity::new("a".repeat(64)),
            source_kind: SourceKind::Ordinary,
            params,
            crop: None,
            gradient: None,
            versions: ImageVersions {
                engine: crate::ENGINE_VERSION.into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "2".into(),
            },
            revision: 1,
        }
    }

    fn gray_cosine(width: u32, height: u32, period: f64) -> WorkingImage {
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let value = 0.35 + 0.08 * (std::f64::consts::TAU * f64::from(x) / period).cos();
                image.set_pixel(x, y, [value as f32, value as f32, value as f32, 1.0]);
            }
        }
        image
    }

    #[test]
    fn detail_plan_reaches_pixels_and_region_matches_full_across_blocks() {
        let src = gray_cosine(300, 40, 4.0);
        let snapshot = detail_snapshot(&[("detail.texture", 0.5)]);
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        assert_eq!(
            plan.stages(),
            vec!["io.normalize", "working.texture"],
            "质感必须进计划步骤"
        );
        let full = execute_plan(&plan, &src, ALL).unwrap();
        let changed = (0..40)
            .flat_map(|y| (0..300).map(move |x| (x, y)))
            .filter(|(x, y)| full.pixel(*x, *y).unwrap() != src.pixel(*x, *y).unwrap())
            .count();
        assert!(changed > 1000, "质感没有落到像素上: {changed}");

        // 跨越 256 块界的取片必须与全尺寸同坐标逐位相同
        let region = PixelRegion {
            x: 240,
            y: 8,
            width: 60,
            height: 24,
        };
        let tile_plan = RenderPlan::compile(&snapshot, RenderTarget::Region(region)).unwrap();
        let tile = execute_plan(&tile_plan, &src, ALL).unwrap();
        for y in 0..region.height {
            for x in 0..region.width {
                assert_eq!(
                    tile.pixel(x, y).unwrap(),
                    full.pixel(region.x + x, region.y + y).unwrap(),
                    "块界两侧 ({x},{y}) 不一致"
                );
            }
        }
    }

    /// 独立的纹理单项参考：直接截窗求 Y 的半径 2 均值后平均到 2×2 目标。
    fn textured_half_reference(src: &WorkingImage, amount: f32) -> Vec<[f64; 4]> {
        let (w, h) = (src.width(), src.height());
        let mut processed = vec![[0f64; 4]; (w * h) as usize];
        for y in 0..i64::from(h) {
            for x in 0..i64::from(w) {
                let center = src.pixel(x as u32, y as u32).unwrap();
                let (mut value, mut weight) = (0f64, 0f64);
                for sy in (y - 2).max(0)..=(y + 2).min(i64::from(h) - 1) {
                    for sx in (x - 2).max(0)..=(x + 2).min(i64::from(w) - 1) {
                        let px = src.pixel(sx as u32, sy as u32).unwrap();
                        let alpha = f64::from(px[3]);
                        value +=
                            f64::from(0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]) * alpha;
                        weight += alpha;
                    }
                }
                let fine = if weight > 0.0 { value / weight } else { 0.0 };
                let center_y =
                    f64::from(0.2126 * center[0] + 0.7152 * center[1] + 0.0722 * center[2]);
                let delta = 0.45 * f64::from(amount) * (center_y - fine);
                processed[(y as usize) * (w as usize) + x as usize] = [
                    f64::from(center[0]) + delta,
                    f64::from(center[1]) + delta,
                    f64::from(center[2]) + delta,
                    f64::from(center[3]),
                ];
            }
        }
        let (ow, oh) = (w / 2, h / 2);
        let mut out = Vec::with_capacity((ow * oh) as usize);
        for oy in 0..oh {
            for ox in 0..ow {
                let mut sum = [0f64; 4];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let index = ((2 * oy + dy) * w + 2 * ox + dx) as usize;
                        for channel in 0..4 {
                            sum[channel] += processed[index][channel] * 0.25;
                        }
                    }
                }
                out.push(sum);
            }
        }
        out
    }

    #[test]
    fn fit_applies_neighborhood_plan_against_independent_reference() {
        let src = gray_cosine(64, 48, 8.0);
        let snapshot = detail_snapshot(&[("detail.texture", 0.5)]);
        let target = RenderTarget::Fit {
            width: 32,
            height: 24,
        };
        let plan = RenderPlan::compile(&snapshot, target).unwrap();
        let out = execute_plan(&plan, &src, ALL).unwrap();
        assert_eq!((out.width(), out.height()), (32, 24));
        let reference = textured_half_reference(&src, 0.5);
        for y in 0..24 {
            for x in 0..32 {
                let got = out.pixel(x, y).unwrap();
                let want = reference[(y * 32 + x) as usize];
                for channel in 0..4 {
                    let tolerance = 3e-6 * want[channel].abs().max(1.0);
                    assert!(
                        (f64::from(got[channel]) - want[channel]).abs() <= tolerance,
                        "({x},{y})[c{channel}] {} vs {}",
                        got[channel],
                        want[channel]
                    );
                }
            }
        }
        // 默认质感 Fit 不得与带值结果相同
        let neutral = RenderPlan::compile(&detail_snapshot(&[]), target).unwrap();
        let neutral_out = execute_plan(&neutral, &src, ALL).unwrap();
        assert_ne!(
            neutral_out.as_slice(),
            out.as_slice(),
            "Fit 必须消费带值质感计划"
        );
    }

    // ---- C06 T04：曲线步骤 ----

    use crate::color::{srgb_decode, srgb_encode};
    use crate::document::{CURVE_TICKS, CurveChannel, CurvePoint, Curves, ToneCurve};

    fn tone_curve(points: &[(u16, u16)]) -> ToneCurve {
        ToneCurve {
            points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
        }
    }

    fn rgb_curves(points: &[(u16, u16)]) -> CurveOps {
        let mut curves = Curves::default();
        curves.set(CurveChannel::Rgb, Some(tone_curve(points)));
        crate::CurveOps::from_curves(&curves).expect("非单位线必然建出算子")
    }

    /// 与夹具同一条三点曲线的独立参考：段内线性 + 端点偏移延伸。
    fn expected_midtone_code(code: f32) -> f32 {
        if code <= 0.0 {
            return code;
        }
        if code >= 1.0 {
            return code;
        }
        let x = f64::from(code) * f64::from(CURVE_TICKS);
        let mid = f64::from(CURVE_TICKS) / 2.0;
        let y = if x <= mid {
            x / mid * 2600.0
        } else {
            2600.0 + (x - mid) / mid * (f64::from(CURVE_TICKS) - 2600.0)
        };
        #[allow(clippy::cast_possible_truncation)]
        {
            (y / f64::from(CURVE_TICKS)) as f32
        }
    }

    #[test]
    fn curves_run_after_point_ops_and_before_local_gain() {
        // 点算子（白平衡）→ 曲线 → 局部增益：三步的顺序由结果本身钉住
        let src = asymmetric(3, 2);
        let mut snapshot = wb_snapshot(0.0, 0.4, -0.2);
        let gradient = grad(0.0, 0.0, 3.0, 0.0, 1.0);
        snapshot.gradient = Some(gradient);
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let curves = rgb_curves(&[(0, 0), (2048, 2600), (CURVE_TICKS, CURVE_TICKS)]);
        let out = execute_plan_with_curves(&plan, &curves, &src, ALL).unwrap();
        let wb = crate::ordinary_white_balance_gains(0.4, -0.2);
        for y in 0..src.height() {
            for x in 0..src.width() {
                let before = px(&src, x, y);
                let after = px(&out, x, y);
                let gain = f64::from(expected_gain(&gradient, x, y));
                for channel in 0..3 {
                    let coded = srgb_encode(before[channel] * wb[channel]);
                    let expected = f64::from(srgb_decode(expected_midtone_code(coded))) * gain;
                    assert!(
                        (f64::from(after[channel]) - expected).abs() <= 3e-6,
                        "({x},{y})[c{channel}] {} vs {expected}",
                        after[channel]
                    );
                }
                assert_eq!(after[3], before[3], "曲线不得改写 alpha");
            }
        }
    }

    #[test]
    fn full_bands_apply_the_same_curves_as_the_full_target() {
        let src = asymmetric(5, 4);
        let snapshot = wb_snapshot(0.0, 0.15, 0.1);
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let curves = rgb_curves(&[(0, 0), (1024, 700), (CURVE_TICKS, CURVE_TICKS)]);
        let full = execute_plan_with_curves(&plan, &curves, &src, ALL).unwrap();
        for (first_row, rows) in [(0u32, 2u32), (2, 2)] {
            let band =
                execute_full_band_with_curves(&plan, &curves, &src, first_row, rows).unwrap();
            assert_eq!((band.width(), band.height()), (5, rows));
            for y in 0..rows {
                for x in 0..5 {
                    assert_eq!(
                        px(&band, x, y),
                        px(&full, x, first_row + y),
                        "分带 ({x},{y}) 必须与全幅逐位相同"
                    );
                }
            }
        }
    }

    #[test]
    fn fit_averages_after_the_curve_not_before_it() {
        // 均匀场缩放：曲线是逐源像素的，缩放只在曲线之后做面积平均
        let src = solid(4, 4, [0.25, 0.25, 0.25, 0.6]);
        let snapshot = wb_snapshot(0.0, 0.0, 0.0);
        let plan = RenderPlan::compile(
            &snapshot,
            RenderTarget::Fit {
                width: 2,
                height: 2,
            },
        )
        .unwrap();
        let curves = rgb_curves(&[(0, 0), (2048, 2600), (CURVE_TICKS, CURVE_TICKS)]);
        let out = execute_plan_with_curves(&plan, &curves, &src, ALL).unwrap();
        assert_eq!((out.width(), out.height()), (2, 2));
        let expected = srgb_decode(expected_midtone_code(srgb_encode(0.25)));
        for y in 0..2 {
            for x in 0..2 {
                let got = px(&out, x, y);
                for (channel, value) in got.iter().take(3).enumerate() {
                    assert!(
                        (value - expected).abs() <= 3e-6,
                        "({x},{y})[c{channel}] {value} vs {expected}"
                    );
                }
                assert!(
                    (got[3] - 0.6).abs() <= 1e-6,
                    "alpha 由平均给出，不被曲线碰过"
                );
            }
        }
    }

    // ---- C06 T05：颜色混合步骤 ----

    use crate::document::{BandAdjust, ColorMix, HueBand};

    fn blue_mix(hue_shift: i16, saturation: i16, lightness: i16) -> crate::ColorMixOps {
        let mut mix = ColorMix::default();
        mix.set(
            HueBand::Blue,
            BandAdjust {
                hue_shift,
                saturation,
                lightness,
            },
        );
        crate::ColorMixOps::from_mix(&mix).expect("非中性必然建出算子")
    }

    #[test]
    fn color_mix_runs_after_curves_and_before_local_gain() {
        // 蓝天：投影落到蓝—青段；曲线抬中间调、混合加饱和并压暗、渐变按源坐标给增益
        let sky = [0.10f32, 0.25, 0.80, 0.65];
        let src = solid(2, 2, sky);
        let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
        let gradient = grad(0.0, 0.0, 2.0, 0.0, 1.0);
        snapshot.gradient = Some(gradient);
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let curves = rgb_curves(&[(0, 0), (2048, 2600), (CURVE_TICKS, CURVE_TICKS)]);
        let mix = blue_mix(20, 40, -10);
        let steps = ColorSteps::curves(&curves).with_mix(&mix);
        let out = execute_plan_with_steps(&plan, steps, &src, ALL).unwrap();

        for y in 0..2 {
            for x in 0..2 {
                let gain = f64::from(expected_gain(&gradient, x, y));
                let mut expected = [sky[0], sky[1], sky[2]];
                curves.apply(&mut expected);
                mix.apply(&mut expected);
                let after = px(&out, x, y);
                for channel in 0..3 {
                    let want = f64::from(expected[channel]) * gain;
                    assert!(
                        (f64::from(after[channel]) - want).abs() <= 3e-6,
                        "({x},{y})[c{channel}] {} vs {want}",
                        after[channel]
                    );
                }
                assert_eq!(after[3], sky[3], "颜色混合不得改写 alpha");
            }
        }

        // 两种顺序不可交换：先把混合放在曲线之前，结果会明显不同
        let mut swapped = [sky[0], sky[1], sky[2]];
        mix.apply(&mut swapped);
        curves.apply(&mut swapped);
        let mut ordered = [sky[0], sky[1], sky[2]];
        curves.apply(&mut ordered);
        mix.apply(&mut ordered);
        assert!(
            (swapped[2] - ordered[2]).abs() > 1e-3,
            "顺序在蓝天空上必须可分：{} vs {}",
            swapped[2],
            ordered[2]
        );
    }

    #[test]
    fn full_bands_apply_the_same_mix_as_the_full_target() {
        let src = asymmetric(5, 4);
        let snapshot = wb_snapshot(0.0, 0.15, 0.1);
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let curves = rgb_curves(&[(0, 0), (1024, 700), (CURVE_TICKS, CURVE_TICKS)]);
        let mix = blue_mix(-15, 25, 10);
        let steps = ColorSteps::curves(&curves).with_mix(&mix);
        let full = execute_plan_with_steps(&plan, steps, &src, ALL).unwrap();
        for (first_row, rows) in [(0u32, 2u32), (2, 2)] {
            let band = execute_full_band_with_steps(&plan, steps, &src, first_row, rows).unwrap();
            assert_eq!((band.width(), band.height()), (5, rows));
            for y in 0..rows {
                for x in 0..5 {
                    assert_eq!(
                        px(&band, x, y),
                        px(&full, x, first_row + y),
                        "分带 ({x},{y}) 必须与全幅逐位相同"
                    );
                }
            }
        }
    }

    #[test]
    fn neutral_steps_match_the_baseline_execution() {
        // 全零（含显式单位曲线）时执行侧必须走旁路，输出与裸计划逐位相同
        let src = asymmetric(4, 3);
        let snapshot = wb_snapshot(0.0, 0.2, -0.1);
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let baseline = execute_plan(&plan, &src, ALL).unwrap();
        let out = execute_plan_with_steps(&plan, ColorSteps::default(), &src, ALL).unwrap();
        assert_eq!(baseline.as_slice(), out.as_slice(), "全零不得改动任何像素");
        // 只把蓝色域置零、其它色域保持中性时，算子是 None，同样原样返回
        assert!(crate::ColorMixOps::from_mix(&ColorMix::default()).is_none());
    }

    #[test]
    fn fit_averages_after_the_mix_not_before_it() {
        // 两个色相差很远的像素缩到 1×1：先混合后平均 ≠ 先平均后混合（后者会把色相拉成灰紫）
        let mut src = WorkingImage::zeros(2, 2).unwrap();
        src.set_pixel(0, 0, [0.10, 0.25, 0.80, 0.6]);
        src.set_pixel(1, 0, [0.90, 0.30, 0.10, 0.6]);
        src.set_pixel(0, 1, [0.10, 0.25, 0.80, 0.6]);
        src.set_pixel(1, 1, [0.90, 0.30, 0.10, 0.6]);
        let snapshot = wb_snapshot(0.0, 0.0, 0.0);
        let plan = RenderPlan::compile(
            &snapshot,
            RenderTarget::Fit {
                width: 1,
                height: 1,
            },
        )
        .unwrap();
        let mix = blue_mix(0, 80, 0);
        let out = execute_plan_with_steps(&plan, ColorSteps::mix(&mix), &src, ALL).unwrap();
        assert_eq!((out.width(), out.height()), (1, 1));

        let mixed_pixel = |c: [f32; 3]| {
            let mut rgb = c;
            mix.apply(&mut rgb);
            rgb
        };
        let mixed_blue = mixed_pixel([0.10, 0.25, 0.80]);
        let mixed_red = mixed_pixel([0.90, 0.30, 0.10]);
        let got = px(&out, 0, 0);
        for channel in 0..3 {
            let want = f64::from(f32::midpoint(mixed_blue[channel], mixed_red[channel]));
            assert!(
                (f64::from(got[channel]) - want).abs() <= 3e-6,
                "[c{channel}] {} vs {want}",
                got[channel]
            );
        }
        assert!((got[3] - 0.6).abs() <= 1e-6, "alpha 由平均给出");

        // 反证：先平均再混合会得到另一个值
        let average = [0.5f32, 0.275, 0.45];
        let wrong = mixed_pixel(average);
        let gap: f32 = (0..3).map(|i| (wrong[i] - got[i]).abs()).sum();
        assert!(gap > 1e-3, "两种次序必须可分：{gap}");
    }
}

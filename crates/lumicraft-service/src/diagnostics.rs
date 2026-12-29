//! V4-12/10–11 · 工作图与导出目标曝光/色域诊断（共用线性亮度、目标亮度映射与白底规则）。
//!
//! 诊断只读取有效照片像素：全透明忽略，半透明按有效 alpha 计权；铺底时按现行线性白底
//! 规则评估可见贡献。警示依据来自合入水印之前的照片内容；目标统计与只读取样取目标
//! 映射、铺底与水印之后、显示变换/编码之前的像素。工作图曝光按 sRGB 编码码值标出
//! 接近纯白/纯黑的裁切风险，色域与目标诊断按各自参考上界判溢出；所有阈值使用同一
//! 数值容差区分边界误差与实际越界。

use lumicraft_core::WorkingImage;
use lumicraft_io::{Background, HdrOutput, OutputColor};
use serde::{Deserialize, Serialize};

pub const DIAGNOSTIC_TOLERANCE: f32 = 0.000_5;
/// 工作图曝光警示按 sRGB 编码码值判定接近裁切；RAW 显影后工作图落在 0…1，
/// 只按真正溢出会几乎不标高光/暗部。导出目标仍按目标上界与工作黑判定溢出。
pub const WORK_HIGHLIGHT_CODE: f32 = 0.99;
pub const WORK_SHADOW_CODE: f32 = 0.01;
pub const MASK_HIGHLIGHT: u8 = 1;
pub const MASK_SHADOW: u8 = 2;
pub const MASK_GAMUT: u8 = 4;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticSelection {
    pub exposure: bool,
    pub gamut: bool,
}

impl DiagnosticSelection {
    #[must_use]
    pub const fn any(self) -> bool {
        self.exposure || self.gamut
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticStats {
    pub width: u32,
    pub height: u32,
    /// "work" | "target"
    pub scope: String,
    pub reference_white: f32,
    pub ceiling: f32,
    pub tolerance: f32,
    /// Alpha-weighted valid pixel count and warning counts.
    pub valid: f64,
    pub highlight: f64,
    pub shadow: f64,
    pub gamut: f64,
    pub overlap: f64,
}

/// Nibble-packed mask: low nibble for even x, high nibble for odd x.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticMask {
    pub stats: DiagnosticStats,
    #[serde(skip)]
    pub mask: Vec<u8>,
}

impl DiagnosticMask {
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> u8 {
        if x >= self.stats.width || y >= self.stats.height {
            return 0;
        }
        let index = (y * self.stats.width + x) as usize;
        let byte = self.mask.get(index / 2).copied().unwrap_or(0);
        if index.is_multiple_of(2) {
            byte & 0x0f
        } else {
            byte >> 4
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetStats {
    pub width: u32,
    pub height: u32,
    pub color_space: String,
    pub transfer: String,
    pub valid: f64,
    pub luma_min: f32,
    pub luma_max: f32,
    pub luma_mean: f32,
    pub code_min: [f32; 3],
    pub code_max: [f32; 3],
    pub code_mean: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetSample {
    pub x: u32,
    pub y: u32,
    pub alpha: f32,
    pub color_space: String,
    pub transfer: String,
    pub linear: [f32; 3],
    pub code: [f32; 3],
    pub in_range: bool,
}

#[derive(Debug, Clone, Copy)]
struct TargetSpec {
    kind: TargetKind,
    color_space: &'static str,
    transfer: &'static str,
    ceiling: f32,
}

#[derive(Debug, Clone, Copy)]
enum TargetKind {
    SdrDirect(OutputColor),
    SdrMapped(OutputColor),
    Pq,
    Edr(f32),
}

impl TargetSpec {
    fn from_preview(hdr: Option<HdrOutput>, color: OutputColor) -> Self {
        match hdr {
            Some(HdrOutput::Pq) => Self {
                kind: TargetKind::Pq,
                color_space: "BT.2020",
                transfer: "PQ",
                ceiling: lumicraft_core::pq_params().1,
            },
            Some(HdrOutput::Sdr(c)) => Self {
                kind: TargetKind::SdrMapped(c),
                color_space: color_name(c),
                transfer: "SDR",
                ceiling: 1.0,
            },
            Some(HdrOutput::Edr(headroom)) => Self {
                kind: TargetKind::Edr(headroom.max(1.0)),
                color_space: color_name(color),
                transfer: "SDR",
                ceiling: 1.0,
            },
            None => Self {
                kind: TargetKind::SdrDirect(color),
                color_space: color_name(color),
                transfer: "SDR",
                ceiling: 1.0,
            },
        }
    }

    fn from_spec(format: crate::OutputFormat, color: OutputColor) -> Self {
        if format.is_hdr() {
            Self::from_preview(Some(HdrOutput::Pq), color)
        } else {
            Self::from_preview(None, color)
        }
    }
}

fn color_name(color: OutputColor) -> &'static str {
    match color {
        OutputColor::Srgb => "sRGB",
        OutputColor::DisplayP3 => "Display P3",
    }
}

fn effective_pixel(rgb: [f32; 3], alpha: f32, background: Background) -> Option<[f32; 3]> {
    if !alpha.is_finite() || alpha <= 0.0 {
        return None;
    }
    if rgb.iter().any(|value| !value.is_finite()) {
        return Some([0.0; 3]);
    }
    let a = alpha.clamp(0.0, 1.0);
    if background == Background::LinearWhite {
        let flat = 1.0 - a;
        Some([rgb[0] * a + flat, rgb[1] * a + flat, rgb[2] * a + flat])
    } else {
        Some(rgb)
    }
}

fn classify_work(rgb: [f32; 3], selection: DiagnosticSelection) -> u8 {
    let mut bits = 0u8;
    if selection.exposure {
        let code = lumicraft_core::srgb_encode(lumicraft_core::hdr_luma(&rgb));
        if code >= WORK_HIGHLIGHT_CODE - DIAGNOSTIC_TOLERANCE {
            bits |= MASK_HIGHLIGHT;
        } else if code <= WORK_SHADOW_CODE + DIAGNOSTIC_TOLERANCE {
            bits |= MASK_SHADOW;
        }
    }
    if selection.gamut {
        let y = lumicraft_core::hdr_luma(&rgb);
        let scaled = if y > 1.0 + DIAGNOSTIC_TOLERANCE {
            rgb.map(|value| value / y)
        } else {
            rgb
        };
        if scaled
            .iter()
            .any(|value| *value < -DIAGNOSTIC_TOLERANCE || *value > 1.0 + DIAGNOSTIC_TOLERANCE)
        {
            bits |= MASK_GAMUT;
        }
    }
    bits
}

fn classify_target(rgb: [f32; 3], spec: TargetSpec, selection: DiagnosticSelection) -> u8 {
    let mut bits = 0u8;
    let y = lumicraft_core::hdr_luma(&rgb);
    if selection.exposure && (y > spec.ceiling + DIAGNOSTIC_TOLERANCE || y < -DIAGNOSTIC_TOLERANCE)
    {
        if y > spec.ceiling + DIAGNOSTIC_TOLERANCE {
            bits |= MASK_HIGHLIGHT;
        } else {
            bits |= MASK_SHADOW;
        }
    }
    if selection.gamut {
        let dest = destination_linear(rgb, spec);
        if dest.iter().any(|value| {
            *value < -DIAGNOSTIC_TOLERANCE || *value > spec.ceiling + DIAGNOSTIC_TOLERANCE
        }) {
            bits |= MASK_GAMUT;
        }
    }
    bits
}

/// Target three-channel values after the target luminance transform but before gamut convergence.
fn destination_linear(rgb: [f32; 3], spec: TargetSpec) -> [f32; 3] {
    let y = lumicraft_core::hdr_luma(&rgb);
    match spec.kind {
        TargetKind::SdrDirect(color) => {
            let scaled = if y > 1.0 + DIAGNOSTIC_TOLERANCE {
                rgb.map(|value| value / y)
            } else {
                rgb
            };
            match color {
                OutputColor::Srgb => scaled,
                OutputColor::DisplayP3 => lumicraft_io::icc::linear_srgb_to_linear_p3(scaled),
            }
        }
        TargetKind::SdrMapped(color) => {
            let mapped = lumicraft_core::sdr_shoulder(y);
            let scale = if y > 0.0 { mapped / y } else { 1.0 };
            let scaled = rgb.map(|value| value * scale);
            match color {
                OutputColor::Srgb => scaled,
                OutputColor::DisplayP3 => lumicraft_io::icc::linear_srgb_to_linear_p3(scaled),
            }
        }
        TargetKind::Edr(headroom) => {
            let mapped = lumicraft_core::edr_shoulder(y, headroom);
            let scale = if y > 0.0 { mapped / y } else { 1.0 };
            rgb.map(|value| value * scale)
        }
        TargetKind::Pq => {
            let mapped = lumicraft_core::pq_shoulder(y);
            let scale = if y > 0.0 { mapped / y } else { 1.0 };
            let scaled = rgb.map(|value| value * scale);
            bt2020_from_linear_srgb(scaled)
        }
    }
}

fn bt2020_from_linear_srgb(rgb: [f32; 3]) -> [f32; 3] {
    [
        0.627_404 * rgb[0] + 0.329_283 * rgb[1] + 0.043_313 * rgb[2],
        0.069_097 * rgb[0] + 0.919_540 * rgb[1] + 0.011_363 * rgb[2],
        0.016_391 * rgb[0] + 0.088_013 * rgb[1] + 0.895_596 * rgb[2],
    ]
}

fn target_linear_after_finish(rgb: [f32; 3], spec: TargetSpec) -> [f32; 3] {
    match spec.kind {
        TargetKind::Pq => bt2020_from_linear_srgb(rgb),
        TargetKind::SdrDirect(OutputColor::DisplayP3)
        | TargetKind::SdrMapped(OutputColor::DisplayP3) => {
            lumicraft_io::icc::linear_srgb_to_linear_p3(rgb)
        }
        _ => rgb,
    }
}

fn target_code(linear: [f32; 3], spec: TargetSpec) -> [f32; 3] {
    match spec.kind {
        TargetKind::Pq => linear.map(pq_encode_reference_white),
        _ => linear.map(lumicraft_core::srgb_encode),
    }
}

/// ST 2084 OETF for linear values expressed in reference-white units (203 cd/m²).
fn pq_encode_reference_white(value: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let nits = value.max(0.0) * lumicraft_core::hdr::PQ_REFERENCE_WHITE_NITS;
    let normalized = (nits / 10_000.0).clamp(0.0, 1.0);
    let p = normalized.powf(M1);
    ((C1 + C2 * p) / (1.0 + C3 * p)).powf(M2).clamp(0.0, 1.0)
}

fn pack_nibble(mask: &mut [u8], index: usize, bits: u8) {
    if bits == 0 {
        return;
    }
    let byte = &mut mask[index / 2];
    if index.is_multiple_of(2) {
        *byte |= bits & 0x0f;
    } else {
        *byte |= (bits & 0x0f) << 4;
    }
}

#[must_use]
pub fn diagnose_work_image(
    image: &WorkingImage,
    selection: DiagnosticSelection,
    background: Background,
) -> DiagnosticMask {
    let (width, height) = (image.width(), image.height());
    let mut mask =
        vec![0u8; usize::try_from((u64::from(width) * u64::from(height)).div_ceil(2)).unwrap_or(0)];
    let mut stats = DiagnosticStats {
        width,
        height,
        scope: "work".to_string(),
        reference_white: 1.0,
        ceiling: 1.0,
        tolerance: DIAGNOSTIC_TOLERANCE,
        valid: 0.0,
        highlight: 0.0,
        shadow: 0.0,
        gamut: 0.0,
        overlap: 0.0,
    };
    let mut index = 0usize;
    for y in 0..height {
        for x in 0..width {
            let Some(px) = image.pixel(x, y) else {
                index += 1;
                continue;
            };
            let alpha = px[3];
            if !alpha.is_finite() || alpha <= 0.0 {
                index += 1;
                continue;
            }
            let weight = f64::from(alpha.clamp(0.0, 1.0));
            let Some(rgb) = effective_pixel([px[0], px[1], px[2]], alpha, background) else {
                index += 1;
                continue;
            };
            let bits = classify_work(rgb, selection);
            pack_nibble(&mut mask, index, bits);
            stats.valid += weight;
            if bits & MASK_HIGHLIGHT != 0 {
                stats.highlight += weight;
            }
            if bits & MASK_SHADOW != 0 {
                stats.shadow += weight;
            }
            if bits & MASK_GAMUT != 0 {
                stats.gamut += weight;
            }
            if bits & (MASK_HIGHLIGHT | MASK_SHADOW) != 0 && bits & MASK_GAMUT != 0 {
                stats.overlap += weight;
            }
            index += 1;
        }
    }
    DiagnosticMask { stats, mask }
}

/// 导出目标诊断：在共用输出收尾中，锐化之后、目标亮度映射/色域收敛/水印之前取得。
#[must_use]
pub fn diagnose_export_target(
    image: &WorkingImage,
    hdr: Option<HdrOutput>,
    color: OutputColor,
    background: Background,
    selection: DiagnosticSelection,
    region: Option<[u32; 4]>,
) -> DiagnosticMask {
    let spec = TargetSpec::from_preview(hdr, color);
    let (width, height) = (image.width(), image.height());
    let [rx, ry, rw, rh] = region.unwrap_or([0, 0, width, height]);
    let rw = rw.min(width.saturating_sub(rx));
    let rh = rh.min(height.saturating_sub(ry));
    let mut mask =
        vec![0u8; usize::try_from((u64::from(rw) * u64::from(rh)).div_ceil(2)).unwrap_or(0)];
    let mut stats = DiagnosticStats {
        width: rw,
        height: rh,
        scope: "target".to_string(),
        reference_white: 1.0,
        ceiling: spec.ceiling,
        tolerance: DIAGNOSTIC_TOLERANCE,
        valid: 0.0,
        highlight: 0.0,
        shadow: 0.0,
        gamut: 0.0,
        overlap: 0.0,
    };
    let mut index = 0usize;
    for y in ry..ry + rh {
        for x in rx..rx + rw {
            let Some(px) = image.pixel(x, y) else {
                index += 1;
                continue;
            };
            let alpha = px[3];
            if !alpha.is_finite() || alpha <= 0.0 {
                index += 1;
                continue;
            }
            let weight = f64::from(alpha.clamp(0.0, 1.0));
            let Some(rgb) = effective_pixel([px[0], px[1], px[2]], alpha, background) else {
                index += 1;
                continue;
            };
            let bits = classify_target(rgb, spec, selection);
            pack_nibble(&mut mask, index, bits);
            stats.valid += weight;
            if bits & MASK_HIGHLIGHT != 0 {
                stats.highlight += weight;
            }
            if bits & MASK_SHADOW != 0 {
                stats.shadow += weight;
            }
            if bits & MASK_GAMUT != 0 {
                stats.gamut += weight;
            }
            if bits & (MASK_HIGHLIGHT | MASK_SHADOW) != 0 && bits & MASK_GAMUT != 0 {
                stats.overlap += weight;
            }
            index += 1;
        }
    }
    DiagnosticMask { stats, mask }
}

fn target_luma(rgb: [f32; 3], spec: TargetSpec) -> f32 {
    match spec.kind {
        TargetKind::Pq => 0.2627 * rgb[0] + 0.6780 * rgb[1] + 0.0593 * rgb[2],
        _ => lumicraft_core::hdr_luma(&rgb),
    }
}

/// 导出目标统计：取目标映射、铺底与水印之后、显示变换/编码之前的像素。
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    reason = "目标统计均值回到 f32 与 WorkingImage 精度一致，显示读数无需更高精度"
)]
pub fn target_stats(
    image: &WorkingImage,
    format: crate::OutputFormat,
    color: OutputColor,
    background: Background,
) -> TargetStats {
    let spec = TargetSpec::from_spec(format, color);
    let (width, height) = (image.width(), image.height());
    let mut valid = 0.0f64;
    let mut luma_min = f32::INFINITY;
    let mut luma_max = f32::NEG_INFINITY;
    let mut luma_sum = 0.0f64;
    let mut code_min = [f32::INFINITY; 3];
    let mut code_max = [f32::NEG_INFINITY; 3];
    let mut code_sum = [0.0f64; 3];
    for y in 0..height {
        for x in 0..width {
            let Some(px) = image.pixel(x, y) else {
                continue;
            };
            let alpha = px[3];
            let Some(rgb) = effective_pixel([px[0], px[1], px[2]], alpha, background) else {
                continue;
            };
            let weight = f64::from(alpha.clamp(0.0, 1.0));
            let linear = target_linear_after_finish(rgb, spec);
            let code = target_code(linear, spec);
            let luma = target_luma(linear, spec);
            valid += weight;
            luma_min = luma_min.min(luma);
            luma_max = luma_max.max(luma);
            luma_sum += f64::from(luma) * weight;
            for c in 0..3 {
                code_min[c] = code_min[c].min(code[c]);
                code_max[c] = code_max[c].max(code[c]);
                code_sum[c] += f64::from(code[c]) * weight;
            }
        }
    }
    if valid <= 0.0 {
        luma_min = 0.0;
        luma_max = 0.0;
        code_min = [0.0; 3];
        code_max = [0.0; 3];
    }
    let mean = |sum: f64| {
        if valid > 0.0 {
            (sum / valid) as f32
        } else {
            0.0
        }
    };
    TargetStats {
        width,
        height,
        color_space: spec.color_space.to_string(),
        transfer: spec.transfer.to_string(),
        valid,
        luma_min,
        luma_max,
        luma_mean: mean(luma_sum),
        code_min,
        code_max,
        code_mean: [mean(code_sum[0]), mean(code_sum[1]), mean(code_sum[2])],
    }
}

/// 导出目标只读取样：坐标是当前预览图像像素（0 基）。
#[must_use]
pub fn target_sample(
    image: &WorkingImage,
    format: crate::OutputFormat,
    color: OutputColor,
    background: Background,
    x: u32,
    y: u32,
) -> Option<TargetSample> {
    let px = image.pixel(x, y)?;
    let spec = TargetSpec::from_spec(format, color);
    let alpha = px[3].clamp(0.0, 1.0);
    let rgb = effective_pixel([px[0], px[1], px[2]], px[3], background).unwrap_or([0.0; 3]);
    let linear = target_linear_after_finish(rgb, spec);
    let code = target_code(linear, spec);
    let in_range = linear.iter().all(|value| {
        *value >= -DIAGNOSTIC_TOLERANCE && *value <= spec.ceiling + DIAGNOSTIC_TOLERANCE
    });
    Some(TargetSample {
        x,
        y,
        alpha,
        color_space: spec.color_space.to_string(),
        transfer: spec.transfer.to_string(),
        linear,
        code,
        in_range,
    })
}

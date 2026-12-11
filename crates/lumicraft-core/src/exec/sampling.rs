//! 纯取样原语：亮度、色度缩放、域内判定与邻域取样。
//! 坐标回投、alpha 合成与分带累加仍留在执行段。
use super::{PixelRegion, Point, SAMPLES_PER_PIXEL, WorkingImage};

pub(crate) fn luma(rgb: &[f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// 保留入口 `Y` 的色度缩放：`RGB = Y + (RGB−Y)·gain`（设计 §3 的浓淡）。
pub(crate) fn scale_around(y: f32, rgb: &mut [f32; 3], gain: f32) {
    for channel in rgb.iter_mut() {
        *channel = y + (*channel - y) * gain;
    }
}

/// 点是否落在源网格内（连续坐标，含边界）。域外点不得混入颜色。
pub(crate) fn inside_source(point: Point, source: (u32, u32)) -> bool {
    const EPS: f64 = 1e-9;
    point.x >= -EPS
        && point.y >= -EPS
        && point.x <= f64::from(source.0) + EPS
        && point.y <= f64::from(source.1) + EPS
}

/// 纯四分之一转：反投点正好落在源像素中心，直接取那一个像素。
pub(crate) fn quarter_turn_sample(
    processed: &WorkingImage,
    footprint: PixelRegion,
    source: (u32, u32),
    point: Point,
) -> [f32; SAMPLES_PER_PIXEL] {
    if !inside_source(point, source) {
        return [0.0; SAMPLES_PER_PIXEL];
    }
    let x = point.x.floor().max(0.0);
    let y = point.y.floor().max(0.0);
    let local_x = x - f64::from(footprint.x);
    let local_y = y - f64::from(footprint.y);
    let lx = local_x.clamp(0.0, f64::from(footprint.width) - 1.0);
    let ly = local_y.clamp(0.0, f64::from(footprint.height) - 1.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "两个分量都已夹进足迹的整数范围"
    )]
    let (lx, ly) = (lx as u32, ly as u32);
    processed.pixel(lx, ly).unwrap_or([0.0; SAMPLES_PER_PIXEL])
}

/// 工作域预乘 alpha 的双线性取样。
///
/// 先判反投点是否在源域内：域外返回全透明，不把域外颜色混进来；域内点把 tap 钳到足迹边缘，
/// 因此贴边像素做的是边缘延伸，不做越界读取。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "取样：中间量用 f64，落回 f32 时值域由工作图约定限制"
)]
pub(crate) fn bilinear_sample(
    processed: &WorkingImage,
    footprint: PixelRegion,
    source: (u32, u32),
    point: Point,
) -> [f32; SAMPLES_PER_PIXEL] {
    if !inside_source(point, source) {
        return [0.0; SAMPLES_PER_PIXEL];
    }
    let max_x = f64::from(footprint.width.saturating_sub(1));
    let max_y = f64::from(footprint.height.saturating_sub(1));
    let local_x = (point.x - f64::from(footprint.x) - 0.5).clamp(0.0, max_x);
    let local_y = (point.y - f64::from(footprint.y) - 0.5).clamp(0.0, max_y);
    let x0 = local_x.floor();
    let y0 = local_y.floor();
    let tx = local_x - x0;
    let ty = local_y - y0;
    let x0 = x0 as u32;
    let y0 = y0 as u32;
    let x1 = (x0 + 1).min(footprint.width.saturating_sub(1));
    let y1 = (y0 + 1).min(footprint.height.saturating_sub(1));
    let mut acc = [0f64; SAMPLES_PER_PIXEL];
    for (y, wy) in [(y0, 1.0 - ty), (y1, ty)] {
        for (x, wx) in [(x0, 1.0 - tx), (x1, tx)] {
            let weight = wx * wy;
            if weight == 0.0 {
                continue;
            }
            let px = processed.pixel(x, y).unwrap_or([0.0; SAMPLES_PER_PIXEL]);
            let alpha = f64::from(px[3]);
            for channel in 0..SAMPLES_PER_PIXEL {
                acc[channel] += f64::from(px[channel]) * alpha * weight;
            }
        }
    }
    if acc[3] <= 0.0 {
        return [0.0; SAMPLES_PER_PIXEL];
    }
    let alpha = acc[3];
    [
        (acc[0] / alpha) as f32,
        (acc[1] / alpha) as f32,
        (acc[2] / alpha) as f32,
        alpha as f32,
    ]
}

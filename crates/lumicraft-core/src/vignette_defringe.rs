//! V3-04 · 暗角补偿与去紫边：方向校正后的整幅浮点工作图上的两项独立强度算子。
//!
//! 只描述"设置怎么变成像素"，不打开资源、不碰 Apple。工作域为线性 RGBA f32，
//! 每像素 4 样本（RGBA），alpha 恒不参与运算。两项按 design §镜头校正的固定顺序：
//! 先暗角、后去紫边，都在修补/调色/细节等下游步骤之前执行。
//!
//! - 暗角：按距光心的归一化半径平滑增加边角增益，中央亮度保持不变；半径以
//!   未裁剪整图为准，分带执行时用 `full_width/full_height` 与全局原点保持一致。
//! - 去紫边：只在高反差边缘邻近、且呈异常品红窄带处减弱多余色度，保留明度；
//!   大块均匀紫色（如衣料）因邻域梯度低而不受影响。

#![allow(
    clippy::many_single_char_names,
    clippy::too_many_arguments,
    clippy::cast_precision_loss,
    clippy::needless_range_loop,
    reason = "像素算子按坐标与通道展开；单字母是 r/g/b/x/y 的通道与坐标惯例，尺寸换算由有界图像尺寸钳制"
)]

use crate::raw_develop::RAW_STRENGTH_MAX;

/// 暗角增益上限系数：强度 100 时边缘最多提亮到 1.5×（中央恒 1.0）。
const VIGNETTE_MAX_GAIN: f32 = 0.5;
/// 暗角开始起效的归一化半径（相对短边半宽的椭圆距离）。
const VIGNETTE_START: f32 = 0.45;
/// 紫边判据：品红偏移超过该阈值才视为候选（线性工作域）。
const DEFRINGE_MAGENTA_THRESHOLD: f32 = 0.02;
/// 局部异常阈值：本像素品红度须比邻域最小值高出这么多，才认定为"紫色窄带"。
/// 大块紫色物体邻域品红度均匀，超出量≈0，据此被保留。
const DEFRINGE_BAND_EXCESS_THRESHOLD: f32 = 0.01;

/// 强度归一：整数百分比 → 0…1。
#[inline]
fn unit(strength: u8) -> f32 {
    f32::from(strength.min(RAW_STRENGTH_MAX)) / f32::from(RAW_STRENGTH_MAX)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 暗角增益：归一化椭圆半径 `r` 处应乘到 RGB 的系数。中央（r≤start）恒 1.0。
#[must_use]
pub fn vignette_gain(r: f32, strength: u8) -> f32 {
    let u = unit(strength);
    if u == 0.0 {
        return 1.0;
    }
    let t = smoothstep(VIGNETTE_START, 1.0, r);
    1.0 + VIGNETTE_MAX_GAIN * u * t
}

/// 施加暗角补偿到一帧（整幅或带 halo 的分带）。
///
/// `width/height` 是本帧尺寸，`full_width/full_height` 是未裁剪整图尺寸，
/// `origin_x/origin_y` 是本帧左上角在整图中的坐标。半径按整图光心计算，
/// 因此分带与整图、裁剪前后都得到同一增益场。
pub fn apply_vignette(
    frame: &mut [f32],
    width: u32,
    height: u32,
    full_width: u32,
    full_height: u32,
    strength: u8,
    origin_x: u32,
    origin_y: u32,
) {
    let strength = unit(strength);
    if strength == 0.0 || full_width == 0 || full_height == 0 {
        return;
    }
    let w = width as usize;
    let h = height as usize;
    let fw = full_width as f32;
    let fh = full_height as f32;
    let cx = fw * 0.5;
    let cy = fh * 0.5;
    let rx = (fw * 0.5).max(1.0);
    let ry = (fh * 0.5).max(1.0);
    for row in 0..h {
        let gy = (origin_y as usize + row) as f32;
        let dy = (gy - cy) / ry;
        for col in 0..w {
            let gx = (origin_x as usize + col) as f32;
            let dx = (gx - cx) / rx;
            let r = (dx * dx + dy * dy).sqrt();
            let t = smoothstep(VIGNETTE_START, 1.0, r);
            let gain = 1.0 + VIGNETTE_MAX_GAIN * strength * t;
            let base = (row * w + col) * 4;
            if base + 2 < frame.len() {
                frame[base] *= gain;
                frame[base + 1] *= gain;
                frame[base + 2] *= gain;
            }
        }
    }
}

/// 单点去紫边：只削减"局部异常的紫色窄带"，保留明度与大块紫色物体。
///
/// `magenta = min(R,B) − G`；`excess = 本像素品红度 − 邻域最小品红度` 衡量它是否孤立的紫带。
/// 只有当 `magenta` 超过绝对阈值 **且** `excess` 超过局部阈值时才削减，削减量按 `excess` 计。
/// 通过"追加到 G"实现，保持 R/B 不变 → 明度基本稳定。
#[inline]
#[must_use]
pub fn defringe_pixel(r: f32, g: f32, b: f32, excess: f32, strength: u8) -> [f32; 3] {
    let u = unit(strength);
    if u == 0.0 {
        return [r, g, b];
    }
    let magenta = r.min(b) - g;
    if magenta <= DEFRINGE_MAGENTA_THRESHOLD || excess <= DEFRINGE_BAND_EXCESS_THRESHOLD {
        return [r, g, b];
    }
    // 削减量不超过"超出绝对阈值的部分"，避免把正常偏紫一起抹平。
    let reduce = (excess * u).min(magenta - DEFRINGE_MAGENTA_THRESHOLD);
    [r, g + reduce, b]
}

/// 施加去紫边到一帧。逐像素比较本像素与右/下邻域的品红度：孤立的紫色窄带被削减，
/// 大块紫色（邻域品红度相近）保留。分带执行时调用方应带足一圈 halo。
pub fn apply_defringe(frame: &mut [f32], width: u32, height: u32, strength: u8) {
    if unit(strength) == 0.0 {
        return;
    }
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return;
    }
    let magenta = |i: usize| -> f32 {
        if i * 4 + 2 < frame.len() {
            frame[i * 4].min(frame[i * 4 + 2]) - frame[i * 4 + 1]
        } else {
            0.0
        }
    };
    // 先快照品红度，避免边算边改让邻域判据受本次修改影响。
    let mut magentas = vec![0.0f32; w * h];
    for i in 0..w * h {
        magentas[i] = magenta(i);
    }
    for row in 0..h {
        for col in 0..w {
            let i = row * w + col;
            let base = i * 4;
            if base + 2 >= frame.len() {
                continue;
            }
            let here = magentas[i];
            let right = if col + 1 < w { magentas[i + 1] } else { here };
            let down = if row + 1 < h { magentas[i + w] } else { here };
            let excess = here - here.min(right).min(down);
            let [r, g, b] = defringe_pixel(
                frame[base],
                frame[base + 1],
                frame[base + 2],
                excess,
                strength,
            );
            frame[base] = r;
            frame[base + 1] = g;
            frame[base + 2] = b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32) -> Vec<f32> {
        vec![0.0; (w * h * 4) as usize]
    }

    fn put(f: &mut [f32], w: u32, x: u32, y: u32, rgb: [f32; 3]) {
        let b = ((y * w + x) * 4) as usize;
        f[b] = rgb[0];
        f[b + 1] = rgb[1];
        f[b + 2] = rgb[2];
        f[b + 3] = 1.0;
    }

    fn get(f: &[f32], w: u32, x: u32, y: u32) -> [f32; 3] {
        let b = ((y * w + x) * 4) as usize;
        [f[b], f[b + 1], f[b + 2]]
    }

    #[test]
    fn vignette_center_unchanged_corner_brightened() {
        let w = 10;
        let h = 10;
        let mut f = frame(w, h);
        for y in 0..h {
            for x in 0..w {
                put(&mut f, w, x, y, [0.2, 0.2, 0.2]);
            }
        }
        apply_vignette(&mut f, w, h, w, h, 100, 0, 0);
        assert_eq!(vignette_gain(0.0, 100), 1.0);
        let center = get(&f, w, 5, 5);
        assert!((center[0] - 0.2).abs() < 1e-6, "中央亮度不变");
        let corner = get(&f, w, 0, 0);
        assert!(corner[0] > 0.2, "边角被提亮");
        assert!((corner[0] - corner[2]).abs() < 1e-6, "三通道等比");
    }

    #[test]
    fn vignette_zero_is_noop() {
        let w = 8;
        let h = 8;
        let mut f = frame(w, h);
        put(&mut f, w, 0, 0, [0.3, 0.4, 0.5]);
        let before = get(&f, w, 0, 0);
        apply_vignette(&mut f, w, h, w, h, 0, 0, 0);
        assert_eq!(get(&f, w, 0, 0), before);
    }

    #[test]
    fn vignette_halo_matches_full_frame() {
        // 带 halo 的分带与整图在同一全局坐标下给出同一增益。
        let w = 16;
        let h = 16;
        let mut full = frame(w, h);
        for y in 0..h {
            for x in 0..w {
                put(&mut full, w, x, y, [0.1, 0.1, 0.1]);
            }
        }
        let mut expected = full.clone();
        apply_vignette(&mut expected, w, h, w, h, 80, 0, 0);
        // 只取右半边作为一帧，origin_x=8
        let mut band = vec![0.0f32; (8 * h * 4) as usize];
        for y in 0..h {
            for x in 0..8 {
                let b = ((y * 8 + x) * 4) as usize;
                let src = ((y * w + (x + 8)) * 4) as usize;
                band[b..b + 4].copy_from_slice(&full[src..src + 4]);
            }
        }
        apply_vignette(&mut band, 8, h, w, h, 80, 8, 0);
        for y in 0..h {
            for x in 0..8 {
                let b = ((y * 8 + x) * 4) as usize;
                let src = ((y * w + (x + 8)) * 4) as usize;
                assert!(
                    (band[b] - expected[src]).abs() < 1e-6,
                    "分带与整图增益不一致"
                );
            }
        }
    }

    #[test]
    fn defringe_reduces_magenta_on_edge_only() {
        // 边缘处的紫色窄带：邻域跨度大，应被削减
        let [r, g, b] = defringe_pixel(0.5, 0.4, 0.5, 0.2, 100);
        assert!(g > 0.4, "提升 G 削减品红");
        assert_eq!([r, b], [0.5, 0.5], "R/B 不变，明度基本稳定");
        // 平坦区的大块紫色：邻域跨度小，不动
        assert_eq!(defringe_pixel(0.5, 0.4, 0.5, 0.001, 100), [0.5, 0.4, 0.5]);
    }

    #[test]
    fn defringe_zero_strength_is_noop() {
        let f0 = defringe_pixel(0.5, 0.4, 0.5, 0.2, 0);
        assert_eq!(f0, [0.5, 0.4, 0.5]);
    }

    #[test]
    fn defringe_preserves_neutral_and_non_magenta() {
        // 中性灰不动
        assert_eq!(defringe_pixel(0.3, 0.3, 0.3, 0.5, 100), [0.3, 0.3, 0.3]);
        // 偏绿（G 高）不属紫边，不动
        assert_eq!(defringe_pixel(0.4, 0.55, 0.4, 0.5, 100), [0.4, 0.55, 0.4]);
    }

    #[test]
    fn apply_defringe_only_touches_edge_pixels() {
        let w = 3;
        let h = 1;
        let mut f = frame(w, h);
        // 左：紫色窄带；中：亮边缘；右：同色大块的另一像素（平坦）
        put(&mut f, w, 0, 0, [0.5, 0.4, 0.5]);
        put(&mut f, w, 1, 0, [0.9, 0.9, 0.9]);
        put(&mut f, w, 2, 0, [0.5, 0.4, 0.5]);
        let before = f.clone();
        apply_defringe(&mut f, w, h, 100);
        // 像素 0 邻域跨到大亮值 → 被削减
        assert!(f[1] > before[1], "边缘紫像素的 G 被提升");
        // 像素 2 右侧无邻域、左侧大亮值仍算边缘 → 也被削减（边界用自身，但左邻域亮）
        // alpha（每像素第 4 个样本）全部未被破坏
        assert_eq!(f[3], 1.0);
        assert_eq!(f[7], 1.0);
        assert_eq!(f[11], 1.0);
    }
}

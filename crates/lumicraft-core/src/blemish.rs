//! V3-15 补齐 · 瑕疵候选检测（纯函数）。
//!
//! 在已核对的皮肤覆盖内、保护覆盖外，用「局部反差 + 颜色偏离」提示可能的瑕疵。
//! 只提示、不改动照片；默认全部未勾选，勾选后才走 V3-12 的取样修复。
//! 算法确定性、无平台依赖、无随机，预览与导出共用同一份候选口径。
//!
//! 保守策略：
//! - 只在皮肤权重 ≥ `skin_min`、保护权重 ≤ `protect_max` 的像素上取种子；
//! - 中心相对环形邻域足够暗（暗斑/色沉）才计分，亮斑由光影项负责、这里不提示；
//! - 半径落在 [`min_radius`, `max_radius`] 之间；
//! - 颜色偏离：中心比邻域更偏红/黄时加权（常见痘印色沉），偏离不足仍可凭反差入选；
//! - 非极大抑制（NMS）按分数压制近邻，避免一个瑕疵出一堆标记；
//! - 结果按分数降序、限量，稳定 ID 用源坐标编码，切视图/缩放不改候选。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_lossless,
    clippy::too_many_arguments,
    clippy::bool_to_int_with_if,
    clippy::unnecessary_cast,
    reason = "图像坐标与 8 位 sRGB 有界，f32/u32/i32/u8 互转安全；检测参数按职责分组保留"
)]

/// 检测参数；调用方按源尺寸给定，越小越保守。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlemishDetectParams {
    /// 皮肤权重下限，低于此值不取种子。
    pub skin_min: f32,
    /// 保护权重上限，高于此值跳过。
    pub protect_max: f32,
    /// 中心相对邻域的最小暗度（0…1，sRGB 归一化）。
    pub min_contrast: f32,
    /// 颜色偏离（红/黄相对绿蓝）的最小增量（0…1）。
    pub min_color: f32,
    /// 提示半径下界（源像素）。
    pub min_radius: u32,
    /// 提示半径上界（源像素）。
    pub max_radius: u32,
    /// 最多返回候选数。
    pub max_candidates: usize,
}

impl Default for BlemishDetectParams {
    fn default() -> Self {
        Self {
            skin_min: 0.55,
            protect_max: 0.35,
            min_contrast: 0.055,
            min_color: 0.02,
            min_radius: 2,
            max_radius: 14,
            max_candidates: 12,
        }
    }
}

/// 一处候选。坐标是源像素中心口径，与 `SampledRepair.target_anchor` 一致。
#[derive(Debug, Clone, PartialEq)]
pub struct BlemishCandidate {
    /// 稳定 ID：由源坐标编码，缩放/切视图不变。
    pub id: String,
    /// 源坐标 x（像素中心，即列号 + 0.5）。
    pub x: f32,
    /// 源坐标 y（像素中心，即行号 + 0.5）。
    pub y: f32,
    /// 建议目标半径（源像素，含在 `[min_radius, max_radius]`）。
    pub radius: u32,
    /// 综合分数（反差 + 颜色偏离），仅用于排序与展示。
    pub score: f32,
}

/// 在皮肤/保护覆盖内检测瑕疵候选。
///
/// `rgba` 是紧凑 RGBA8（sRGB，左上原点），尺寸由 `width`/`height` 给出；
/// `skin`/`protection` 按**图像坐标**（像素中心，即列号 + 0.5）返回权重，调用方
/// 负责把代理坐标映射回源覆盖（服务层用归一化采样），core 不认识档库对象。
#[must_use]
pub fn detect_blemishes(
    rgba: &[u8],
    width: u32,
    height: u32,
    skin: &dyn Fn(f32, f32) -> f32,
    protection: Option<&dyn Fn(f32, f32) -> f32>,
    params: &BlemishDetectParams,
) -> Vec<BlemishCandidate> {
    if width == 0 || height == 0 || rgba.len() < (width as usize) * (height as usize) * 4 {
        return Vec::new();
    }
    let max_r = params.max_radius.max(params.min_radius).min(32);
    let min_r = params.min_radius.min(max_r).max(1);
    let ring = max_r.max(2);
    let mut found: Vec<BlemishCandidate> = Vec::new();

    for y in ring..height.saturating_sub(ring) {
        for x in ring..width.saturating_sub(ring) {
            let cx = x as f32 + 0.5;
            let cy = y as f32 + 0.5;
            let sw = skin(cx, cy);
            if sw < params.skin_min {
                continue;
            }
            if protection.is_some_and(|cov| cov(cx, cy) > params.protect_max) {
                continue;
            }
            let (cl, cr, cb) = rgb_at(rgba, width, x, y);
            let center_luma = luma(cl, cr, cb);
            let (mut sum_l, mut sum_rg, mut sum_b, mut count) =
                (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            // 环形邻域：跳过中心方块，避免中心点自身稀释反差。
            for dy in -(ring as i32)..=(ring as i32) {
                for dx in -(ring as i32)..=(ring as i32) {
                    if dx.abs() <= (min_r as i32) && dy.abs() <= (min_r as i32) {
                        continue;
                    }
                    let nx = (x as i32 + dx) as u32;
                    let ny = (y as i32 + dy) as u32;
                    let (l, r, b) = rgb_at(rgba, width, nx, ny);
                    sum_l += luma(l, r, b);
                    sum_rg += r as f32 / 255.0;
                    sum_b += b as f32 / 255.0;
                    count += 1.0;
                }
            }
            if count <= 0.0 {
                continue;
            }
            let mean_l = sum_l / count;
            let contrast = mean_l - center_luma;
            if contrast < params.min_contrast {
                continue;
            }
            // 面积验证：半径下界内的十字点也须偏暗，滤掉孤立噪点。
            let dark_neighbors = [
                (x.saturating_sub(min_r), y),
                (x.saturating_add(min_r), y),
                (x, y.saturating_sub(min_r)),
                (x, y.saturating_add(min_r)),
            ]
            .iter()
            .filter(|(sx, sy)| {
                let (r8, g8, b8) = rgb_at(rgba, width, *sx, *sy);
                luma(r8, g8, b8) < mean_l - params.min_contrast * 0.5
            })
            .count();
            if dark_neighbors < 3 {
                continue;
            }
            // 颜色偏离：中心红/黄相对绿蓝比邻域更强（痘印、色沉）。
            let center_rg = cr as f32 / 255.0;
            let center_b = cb as f32 / 255.0;
            let color = (center_rg - center_b) - (sum_rg / count - sum_b / count);
            let color_part = color.max(0.0);
            if color_part < params.min_color && contrast < params.min_contrast * 2.0 {
                continue;
            }
            let score = contrast + color_part * 0.5;
            let radius = estimate_radius(rgba, width, height, x, y, center_luma, min_r, max_r);
            found.push(BlemishCandidate {
                id: format!("b:{x}:{y}"),
                x: cx,
                y: cy,
                radius,
                score,
            });
        }
    }

    // 分数降序 → 非极大抑制 → 限量。NMS 半径用候选自身建议半径，避免吞掉近邻瑕疵。
    found.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    let mut kept: Vec<BlemishCandidate> = Vec::new();
    for candidate in found {
        // 抑制半径用「邻域尺度」而非中心半径：一个暗斑会在整片区域得分，
        // 半径太小会留下多个近邻标记。
        let suppress = (ring.max(candidate.radius) as f32) * 0.9;
        if kept.iter().any(|other| {
            let dx = other.x - candidate.x;
            let dy = other.y - candidate.y;
            (dx * dx + dy * dy).sqrt() < suppress
        }) {
            continue;
        }
        kept.push(candidate);
        if kept.len() >= params.max_candidates {
            break;
        }
    }
    kept
}

fn rgb_at(rgba: &[u8], width: u32, x: u32, y: u32) -> (u8, u8, u8) {
    let idx = (y as usize) * (width as usize) * 4 + (x as usize) * 4;
    (rgba[idx], rgba[idx + 1], rgba[idx + 2])
}

#[allow(clippy::cast_precision_loss, reason = "sRGB 8 位除以 255，f32 精确")]
fn luma(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

/// 沿水平/垂直方向找亮度回到邻域水平的距离，作为提示半径。
fn estimate_radius(
    rgba: &[u8],
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    center_luma: f32,
    min_r: u32,
    max_r: u32,
) -> u32 {
    let mut reach = min_r;
    for r in (min_r + 1)..=max_r {
        let samples = [
            (x.saturating_add(r), y),
            (x.saturating_sub(r), y),
            (x, y.saturating_add(r)),
            (x, y.saturating_sub(r)),
        ];
        let crosses = samples.iter().any(|(sx, sy)| {
            if *sx >= width || *sy >= height {
                return false;
            }
            let (r8, g8, b8) = rgb_at(rgba, width, *sx, *sy);
            luma(r8, g8, b8) >= center_luma + 0.02
        });
        if crosses {
            break;
        }
        reach = r;
    }
    reach
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::chunks_exact_to_as_chunks)]

    use super::*;

    fn flat_srgb(width: u32, height: u32, base: u8) -> Vec<u8> {
        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
        for px in rgba.chunks_exact_mut(4) {
            px[0] = base;
            px[1] = base;
            px[2] = base;
            px[3] = 255;
        }
        rgba
    }

    fn put_spot(rgba: &mut [u8], width: u32, cx: u32, cy: u32, radius: u32, rgb: [u8; 3]) {
        for y in cy.saturating_sub(radius)..=(cy + radius).min(63) {
            for x in cx.saturating_sub(radius)..=(cx + radius).min(63) {
                let dx = x as i32 - cx as i32;
                let dy = y as i32 - cy as i32;
                if dx * dx + dy * dy <= (radius * radius) as i32 {
                    let idx = (y as usize) * (width as usize) * 4 + (x as usize) * 4;
                    rgba[idx..idx + 3].copy_from_slice(&rgb);
                }
            }
        }
    }

    #[test]
    fn flat_image_has_no_candidates() {
        let rgba = flat_srgb(64, 64, 180);
        let found = detect_blemishes(
            &rgba,
            64,
            64,
            &|_, _| 1.0,
            None,
            &BlemishDetectParams::default(),
        );
        assert!(found.is_empty(), "均匀皮肤不应提示瑕疵");
    }

    #[test]
    fn dark_spot_is_suggested_with_stable_center() {
        let mut rgba = flat_srgb(64, 64, 180);
        put_spot(&mut rgba, 64, 32, 32, 4, [95, 82, 78]);
        let found = detect_blemishes(
            &rgba,
            64,
            64,
            &|_, _| 1.0,
            None,
            &BlemishDetectParams::default(),
        );
        assert_eq!(found.len(), 1, "单个暗斑应提示一处");
        assert!((found[0].x - 32.5).abs() <= 2.0);
        assert!((found[0].y - 32.5).abs() <= 2.0);
        assert!(found[0].radius >= 2 && found[0].radius <= 14);
        // 稳定 ID 由源坐标编码，同坐标恒定；切视图/缩放不重编号。
        assert_eq!(
            found[0].id,
            format!("b:{}:{}", found[0].x as u32, found[0].y as u32)
        );
    }

    #[test]
    fn bright_spot_is_not_suggested() {
        let mut rgba = flat_srgb(64, 64, 120);
        put_spot(&mut rgba, 64, 32, 32, 4, [245, 245, 245]);
        let found = detect_blemishes(
            &rgba,
            64,
            64,
            &|_, _| 1.0,
            None,
            &BlemishDetectParams::default(),
        );
        assert!(found.is_empty(), "亮斑归光影项，瑕疵检测不提示");
    }

    #[test]
    fn too_small_spot_is_filtered() {
        let mut rgba = flat_srgb(64, 64, 180);
        put_spot(&mut rgba, 64, 32, 32, 1, [95, 82, 78]);
        let found = detect_blemishes(
            &rgba,
            64,
            64,
            &|_, _| 1.0,
            None,
            &BlemishDetectParams::default(),
        );
        assert!(found.is_empty(), "低于半径下界的噪点不提示");
    }

    #[test]
    fn protection_suppresses_candidate() {
        use crate::{CoverageRect, build_range_coverage};
        let mut rgba = flat_srgb(64, 64, 180);
        put_spot(&mut rgba, 64, 32, 32, 4, [95, 82, 78]);
        // 保护覆盖：中心区权 1。
        let samples: std::sync::Arc<[f32]> = vec![1.0f32; 64 * 64].into();
        let reference = crate::RangeObjectRef {
            object_id: "protect".to_string(),
            kind: crate::RangeKind::Luminance,
            schema: crate::RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: "00".repeat(32),
            source_size: (64, 64),
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: 64,
                y1: 64,
            },
            width: 64,
            height: 64,
            content_id: String::new(),
            geometry_interpretation: crate::RANGE_GEOMETRY_VERSION,
            object_version: 1,
        };
        let protection = build_range_coverage(&reference, 64, 64, samples).unwrap();
        let found = detect_blemishes(
            &rgba,
            64,
            64,
            &|_, _| 1.0,
            Some(&|x, y| protection.weight_at(x, y)),
            &BlemishDetectParams::default(),
        );
        assert!(found.is_empty(), "保护处不提示瑕疵");
    }

    #[test]
    fn multiple_spots_are_nms_limited_and_sorted() {
        let mut rgba = flat_srgb(64, 64, 180);
        put_spot(&mut rgba, 64, 16, 16, 3, [80, 70, 66]);
        put_spot(&mut rgba, 64, 48, 48, 4, [95, 82, 78]);
        let found = detect_blemishes(
            &rgba,
            64,
            64,
            &|_, _| 1.0,
            None,
            &BlemishDetectParams::default(),
        );
        assert_eq!(found.len(), 2, "两处分离暗斑应各提示一处");
        assert!(found[0].score >= found[1].score, "结果按分数降序");
    }
}

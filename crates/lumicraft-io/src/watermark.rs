//! V3-18/2.2 · 文字水印覆盖图与合成。
//!
//! 用自研 3×5 点阵字形渲染文字覆盖图（不复制任何第三方字体或素材，红线），按成片短边
//! 决定字号与边距、四角定位、过宽等比缩入安全区，再把覆盖图按不透明度合成到成片像素。
//! 字形覆盖由 utf-8 文本 + 参数确定性重渲染得到，重开出片逐字节一致；不支持的字符
//! 由 [`render_watermark`] 的 `missing_glyphs` 返回，供面板说明缺字。
//!
//! 限制：本轮只覆盖 ASCII 大写字母、数字与少量标点（小写自动转大写），中文等缺字会
//! 明确报告而非静默渲染成空白。完整字形覆盖与字体授权留给后续范围。

// 尺寸与字距都经成片短边约束并夹到 u32/usize 内，转换不会溢出。
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::cast_precision_loss
)]

use crate::Srgb8;
use crate::error::{IoError, IoErrorCode, Stage};

/// 水印角落。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatermarkCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// 文字水印规格。相对大小是字号占成片短边的千分比（如 40 = 4%）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatermarkSpec {
    pub text: String,
    pub corner: WatermarkCorner,
    /// 字号占成片短边的千分比。
    pub relative_size_permille: u32,
    /// 不透明度 0..=255。
    pub opacity: u8,
}

/// 渲染结果：与成片同尺寸的 alpha 覆盖图（每像素 0..=255），以及缺字计数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatermarkMask {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
    pub missing_glyphs: usize,
}

/// 自研 3×5 点阵字形：每个字符 5 个 u8，低 3 位依次是 5 行的点亮列。
/// 只含大写字母、数字与少量标点；小写由调用方转大写。
const GLYPHS: &[(char, [u8; 5])] = &[
    (' ', [0, 0, 0, 0, 0]),
    ('A', [2, 5, 7, 5, 5]),
    ('B', [6, 5, 6, 5, 6]),
    ('C', [3, 4, 4, 4, 3]),
    ('D', [6, 5, 5, 5, 6]),
    ('E', [7, 4, 6, 4, 7]),
    ('F', [7, 4, 6, 4, 4]),
    ('G', [3, 4, 5, 5, 3]),
    ('H', [5, 5, 7, 5, 5]),
    ('I', [7, 2, 2, 2, 7]),
    ('J', [1, 1, 1, 5, 2]),
    ('K', [5, 5, 6, 5, 5]),
    ('L', [4, 4, 4, 4, 7]),
    ('M', [5, 7, 7, 5, 5]),
    ('N', [5, 7, 7, 7, 5]),
    ('O', [2, 5, 5, 5, 2]),
    ('P', [6, 5, 6, 4, 4]),
    ('Q', [2, 5, 5, 7, 3]),
    ('R', [6, 5, 6, 5, 5]),
    ('S', [3, 4, 2, 1, 6]),
    ('T', [7, 2, 2, 2, 2]),
    ('U', [5, 5, 5, 5, 7]),
    ('V', [5, 5, 5, 5, 2]),
    ('W', [5, 5, 7, 7, 5]),
    ('X', [5, 5, 2, 5, 5]),
    ('Y', [5, 5, 2, 2, 2]),
    ('Z', [7, 1, 2, 4, 7]),
    ('0', [2, 5, 5, 5, 2]),
    ('1', [2, 6, 2, 2, 7]),
    ('2', [3, 1, 2, 4, 7]),
    ('3', [6, 1, 3, 1, 6]),
    ('4', [5, 5, 7, 1, 1]),
    ('5', [7, 4, 6, 1, 6]),
    ('6', [3, 4, 6, 5, 2]),
    ('7', [7, 1, 2, 2, 2]),
    ('8', [2, 5, 2, 5, 2]),
    ('9', [2, 5, 3, 1, 6]),
    ('.', [0, 0, 0, 0, 2]),
    (',', [0, 0, 0, 2, 4]),
    ('-', [0, 0, 7, 0, 0]),
    (':', [0, 2, 0, 2, 0]),
    ('/', [1, 1, 2, 4, 4]),
    ('_', [0, 0, 0, 0, 7]),
];

pub(crate) fn glyph(ch: char) -> Option<[u8; 5]> {
    let up = ch.to_ascii_uppercase();
    GLYPHS.iter().find(|(c, _)| *c == up).map(|(_, g)| *g)
}

/// Freeze the compact glyph rows. Layout is calculated separately for each output size.
#[must_use]
pub fn freeze_glyphs(text: &str) -> Option<Vec<[u8; 5]>> {
    if text.trim().is_empty() || text.len() > 96 {
        return None;
    }
    text.chars().map(glyph).collect()
}

/// 按成片尺寸渲染水印覆盖图。
///
/// 字号 = 短边 × 相对大小（千分比），最小 1 像素；按字形网格推算总宽，超过安全区
/// （成片短边一半）时整体等比缩入。四角定位，边距 = 字号（至少 1 像素）。
#[must_use]
pub fn render_watermark(width: u32, height: u32, spec: &WatermarkSpec) -> WatermarkMask {
    let short = width.min(height);
    let mut scale = ((u64::from(short) * u64::from(spec.relative_size_permille)) / 1000).max(1);
    let cols = spec.text.chars().count().max(1) as u64;
    let natural_w = cols * 4 * scale; // 3 列字形 + 1 列字距
    let safe_w = u64::from(short).max(4) / 2;
    if natural_w > safe_w {
        scale = (safe_w / (cols * 4)).max(1);
    }
    let scale = scale.min(u32::MAX as u64) as u32;
    let text_w = (cols * 4 * u64::from(scale)).min(u64::from(width)) as u32;
    let text_h = (5 * u64::from(scale)).min(u64::from(height)) as u32;
    let margin = scale.max(1);
    let origin_x = match spec.corner {
        WatermarkCorner::TopLeft | WatermarkCorner::BottomLeft => {
            margin.min(width.saturating_sub(text_w))
        }
        WatermarkCorner::TopRight | WatermarkCorner::BottomRight => {
            width.saturating_sub(text_w).saturating_sub(margin)
        }
    };
    let origin_y = match spec.corner {
        WatermarkCorner::TopLeft | WatermarkCorner::TopRight => {
            margin.min(height.saturating_sub(text_h))
        }
        WatermarkCorner::BottomLeft | WatermarkCorner::BottomRight => {
            height.saturating_sub(text_h).saturating_sub(margin)
        }
    };
    let mut alpha = vec![0u8; (u64::from(width) * u64::from(height)) as usize];
    let mut missing = 0usize;
    for (ci, ch) in spec.text.chars().enumerate() {
        let Some(g) = glyph(ch) else {
            missing += 1;
            continue;
        };
        let cx = origin_x + (ci as u32) * 4 * scale;
        for (row, bits) in g.iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << col) == 0 {
                    continue;
                }
                let px0 = cx + col * scale;
                let py0 = origin_y + (row as u32) * scale;
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = px0 + dx;
                        let y = py0 + dy;
                        if x < width && y < height {
                            alpha[(y * width + x) as usize] = 255;
                        }
                    }
                }
            }
        }
    }
    WatermarkMask {
        width,
        height,
        alpha,
        missing_glyphs: missing,
    }
}

/// 把覆盖图按不透明度合成到成片像素（就地，RGB 不变、alpha 取并集）。
///
/// # Errors
///
/// 覆盖图尺寸与成片不符时返回错误。
pub fn compose_watermark(
    pixels: &mut Srgb8,
    mask: &WatermarkMask,
    opacity: u8,
) -> Result<(), IoError> {
    if pixels.width != mask.width || pixels.height != mask.height {
        return Err(IoError::with_note(
            Stage::Encode,
            IoErrorCode::InvalidValue,
            "水印覆盖图尺寸与成片不符",
        ));
    }
    let factor = u32::from(opacity);
    for (px, a) in pixels
        .rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(mask.alpha.iter())
    {
        let contribution = (u32::from(*a) * factor / 255).min(255) as u8;
        if contribution > px[3] {
            px[3] = contribution;
        }
    }
    if pixels.opaque && mask.alpha.iter().any(|a| *a > 0) {
        pixels.opaque = false;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn spec(text: &str) -> WatermarkSpec {
        WatermarkSpec {
            text: text.to_string(),
            corner: WatermarkCorner::BottomRight,
            relative_size_permille: 100,
            opacity: 128,
        }
    }

    #[test]
    fn mask_is_sized_and_places_glyphs_in_corner() {
        let mask = render_watermark(40, 30, &spec("A"));
        assert_eq!((mask.width, mask.height), (40, 30));
        assert_eq!(mask.missing_glyphs, 0);
        assert!(mask.alpha.iter().any(|a| *a > 0), "应有落笔像素");
        // 右下角：像素应落在偏右下区域。
        let painted: Vec<usize> = mask
            .alpha
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (*a > 0).then_some(i))
            .collect();
        let sum_x: u64 = painted.iter().map(|i| (i % 40) as u64).sum();
        let sum_y: u64 = painted.iter().map(|i| (i / 40) as u64).sum();
        let n = painted.len() as u64;
        assert!(sum_x / n >= 20, "落笔重心应偏右: {}", sum_x / n);
        assert!(sum_y / n >= 15, "落笔重心应偏下: {}", sum_y / n);
    }

    #[test]
    fn missing_glyphs_reported_not_silent() {
        let mask = render_watermark(100, 100, &spec("中A"));
        assert!(mask.missing_glyphs >= 1, "缺字必须报告");
        assert!(mask.alpha.iter().any(|a| *a > 0), "其余字符仍渲染");
    }

    #[test]
    fn oversized_text_scales_into_safe_area() {
        let mask = render_watermark(100, 80, &spec("ABCDEFGHIJKLMNOP"));
        assert!(mask.alpha.iter().any(|a| *a > 0));
        // 不越界（渲染本身按尺寸裁剪）。
        assert_eq!(mask.alpha.len(), 100 * 80);
    }

    #[test]
    fn compose_raises_alpha_and_rejects_size_mismatch() {
        let mut px = Srgb8 {
            width: 4,
            height: 4,
            rgba: vec![[10, 20, 30, 0]; 16].into_iter().flatten().collect(),
            opaque: true,
        };
        let mask = WatermarkMask {
            width: 4,
            height: 4,
            alpha: vec![255; 16],
            missing_glyphs: 0,
        };
        compose_watermark(&mut px, &mask, 128).unwrap();
        assert_eq!(px.rgba[3], 128);
        assert!(!px.opaque);
        let bad = WatermarkMask {
            width: 2,
            height: 2,
            alpha: vec![0; 4],
            missing_glyphs: 0,
        };
        assert!(compose_watermark(&mut px, &bad, 128).is_err());
    }
}

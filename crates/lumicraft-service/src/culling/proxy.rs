//! C28 D2 · 方向已校正的 SDR 代理生成（长边受限、不放大小图、透明有效区）。
//!
//! 从 [`lumicraft_io::Srgb8`]（普通图按原方向/色彩解释、RAW 用默认显影后的成品）
//! 生成分析代理。透明像素在下游统计里被忽略；这里只做面积平均缩放，不做锐化，
//! 不读 UI 缩略图，也不接纳会话/方案。

#![allow(
    clippy::cast_possible_truncation,
    reason = "代理缩放与面积平均在受限尺寸内进行"
)]
#![allow(clippy::cast_sign_loss, reason = "代理缩放与面积平均在受限尺寸内进行")]
#![allow(
    clippy::cast_precision_loss,
    reason = "代理缩放与面积平均在受限尺寸内进行"
)]
#![allow(
    clippy::cast_possible_wrap,
    reason = "代理缩放与面积平均在受限尺寸内进行"
)]
#![allow(clippy::cast_lossless, reason = "代理缩放与面积平均在受限尺寸内进行")]
use super::rules::Proxy;

/// 分析代理长边上限（D2）。小图不放大。
pub const MAX_PROXY_EDGE: u32 = 1536;

/// 等比代理尺寸：长边超过上限才缩，小图保持原尺寸（scale=1）。
#[must_use]
pub fn proxy_extent((sw, sh): (u32, u32)) -> (u32, u32) {
    let long = sw.max(sh).max(1);
    let scale = if long <= MAX_PROXY_EDGE {
        1.0f64
    } else {
        f64::from(MAX_PROXY_EDGE) / f64::from(long)
    };
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "缩放系数在 (0,1]，换算结果被钳到 [1,MAX_PROXY_EDGE]"
    )]
    {
        let width = ((f64::from(sw) * scale).round() as u32).clamp(1, MAX_PROXY_EDGE);
        let height = ((f64::from(sh) * scale).round() as u32).clamp(1, MAX_PROXY_EDGE);
        (width, height)
    }
}

/// 从 SDR 成品生成分析代理（面积平均）。透明像素的 RGB 不参与加权；
/// 输出 alpha 取窗口内任一点不透明即 255，保证下游"透明像素忽略"语义稳定。
#[must_use]
pub fn proxy_from_srgb8(source: &lumicraft_io::Srgb8) -> Proxy {
    let (sw, sh) = (source.width, source.height);
    let (width, height) = proxy_extent((sw, sh));
    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    for y in 0..height {
        let y0 = ((u64::from(y) * u64::from(sh)) / u64::from(height)) as u32;
        let y1 = (((u64::from(y) + 1) * u64::from(sh)) / u64::from(height)).max(u64::from(y0) + 1)
            as u32;
        for x in 0..width {
            let x0 = ((u64::from(x) * u64::from(sw)) / u64::from(width)) as u32;
            let x1 = (((u64::from(x) + 1) * u64::from(sw)) / u64::from(width))
                .max(u64::from(x0) + 1) as u32;
            let mut sums = [0u64; 3];
            let mut count = 0u64;
            for row in y0..y1 {
                let base = (row as usize) * (sw as usize) * 4;
                for col in x0..x1 {
                    let at = base + (col as usize) * 4;
                    if source.rgba[at + 3] == 0 {
                        continue;
                    }
                    for (channel, sum) in sums.iter_mut().enumerate() {
                        *sum += u64::from(source.rgba[at + channel]);
                    }
                    count += 1;
                }
            }
            let out = (y as usize) * (width as usize) * 4 + (x as usize) * 4;
            if count > 0 {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                for (channel, sum) in sums.iter().enumerate() {
                    rgba[out + channel] = sum.checked_div(count).unwrap_or(0) as u8;
                }
                rgba[out + 3] = 255;
            }
            // count==0：整窗透明，保持 (0,0,0,0)，下游按透明忽略。
        }
    }
    Proxy {
        width,
        height,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_images_are_not_upscaled() {
        assert_eq!(proxy_extent((800, 600)), (800, 600));
    }

    #[test]
    fn long_edge_is_capped_without_upscaling_short_edge() {
        let (w, h) = proxy_extent((3000, 2000));
        assert_eq!(w, MAX_PROXY_EDGE);
        assert!(h < MAX_PROXY_EDGE);
    }

    #[test]
    fn transparent_pixels_are_ignored_in_average() {
        let source = lumicraft_io::Srgb8 {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 0, 200, 100, 50, 255],
            opaque: false,
        };
        let p = proxy_from_srgb8(&source);
        assert_eq!(p.width, 2);
        assert_eq!(p.pixel(0, 0), Some([0, 0, 0, 0]));
        assert_eq!(p.pixel(1, 0), Some([200, 100, 50, 255]));
    }
}

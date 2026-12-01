// 共享成像入口：预览与导出必须走同一份像素逻辑（仓库红线）。

use std::path::PathBuf;
use std::sync::OnceLock;

pub struct Photo {
    pub id: String,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    /// 解码后的源像素，紧凑 RGB8。
    pub rgb: Vec<u8>,
    pub revision: u64,
}

impl Photo {
    #[must_use]
    pub fn new(id: String, path: PathBuf, img: image::RgbImage) -> Self {
        let (width, height) = img.dimensions();
        Self {
            id,
            path,
            width,
            height,
            rgb: img.into_raw(),
            revision: 0,
        }
    }
}

fn srgb_to_linear() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0f32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let c = i as f32 / 255.0;
            *v = if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            };
        }
        t
    })
}

fn linear_to_srgb() -> &'static [u8; 65536] {
    static LUT: OnceLock<[u8; 65536]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0u8; 65536];
        for (i, v) in t.iter_mut().enumerate() {
            let c = i as f32 / 65535.0;
            let s = if c <= 0.0031308 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            *v = (s.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        t
    })
}

/// 带行跨距的紧凑 RGB8 平面。
pub struct RgbPlane<'a> {
    pub data: &'a [u8],
    pub stride: usize,
}

/// 对 `plane` 取 (x0,y0) 起 w×h 区域，
/// 施加 ev 档曝光后写入 out（紧凑 RGBA8，Alpha=255）。
/// 预览裁片、fit 缩略与全尺寸导出全部复用本函数。
pub fn expose_region_to_rgba(
    plane: &RgbPlane<'_>,
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
    ev: f32,
    out: &mut [u8],
) {
    let to_linear = srgb_to_linear();
    let to_srgb = linear_to_srgb();
    let gain = 2f32.powf(ev);
    for row in 0..h {
        let srow = &plane.data[(y0 + row) * plane.stride + x0 * 3..];
        let drow = &mut out[row * w * 4..row * w * 4 + w * 4];
        for col in 0..w {
            let si = col * 3;
            let di = col * 4;
            for ch in 0..3 {
                let lin = to_linear[srow[si + ch] as usize] * gain;
                let q = (lin.clamp(0.0, 1.0) * 65535.0 + 0.5) as usize;
                drow[di + ch] = to_srgb[q];
            }
            drow[di + 3] = 255;
        }
    }
}

/// 双线性降采样（确定性、无随机），用于 fit 视图。
fn bilinear_rgb(src: &[u8], sw: usize, sh: usize, tw: usize, th: usize, out: &mut [u8]) {
    let fy = sh as f64 / th as f64;
    let fx = sw as f64 / tw as f64;
    for dy in 0..th {
        let sy = ((dy as f64 + 0.5) * fy - 0.5).clamp(0.0, (sh - 1) as f64);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = sy - y0 as f64;
        for dx in 0..tw {
            let sx = ((dx as f64 + 0.5) * fx - 0.5).clamp(0.0, (sw - 1) as f64);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = sx - x0 as f64;
            let di = (dy * tw + dx) * 3;
            for ch in 0..3 {
                let p00 = src[y0 * sw * 3 + x0 * 3 + ch] as f64;
                let p10 = src[y0 * sw * 3 + x1 * 3 + ch] as f64;
                let p01 = src[y1 * sw * 3 + x0 * 3 + ch] as f64;
                let p11 = src[y1 * sw * 3 + x1 * 3 + ch] as f64;
                let v =
                    (p00 * (1.0 - wx) + p10 * wx) * (1.0 - wy) + (p01 * (1.0 - wx) + p11 * wx) * wy;
                out[di + ch] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

pub enum RenderMode {
    /// 整图缩放到 tw×th。
    Fit { tw: usize, th: usize },
    /// 100%：源像素 1:1 裁片，越界钳制。
    Crop {
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    },
}

/// 统一渲染入口：给定源图、模式与曝光，输出 (实际宽, 实际高, 紧凑 RGBA8)。
#[must_use]
pub fn render(photo: &Photo, mode: &RenderMode, ev: f32) -> (usize, usize, Vec<u8>) {
    let sw = photo.width as usize;
    let sh = photo.height as usize;
    match mode {
        RenderMode::Fit { tw, th } => {
            // 等比缩放填满包围盒，不拉伸变形；JS 侧居中摆放。
            let scale = (*tw as f64 / sw as f64).min(*th as f64 / sh as f64);
            let tw = ((sw as f64 * scale).round() as usize).clamp(1, sw);
            let th = ((sh as f64 * scale).round() as usize).clamp(1, sh);
            let mut small = vec![0u8; tw * th * 3];
            bilinear_rgb(&photo.rgb, sw, sh, tw, th, &mut small);
            let mut out = vec![0u8; tw * th * 4];
            expose_region_to_rgba(
                &RgbPlane {
                    data: &small,
                    stride: tw * 3,
                },
                0,
                0,
                tw,
                th,
                ev,
                &mut out,
            );
            (tw, th, out)
        }
        RenderMode::Crop { x, y, w, h } => {
            let x = (*x).min(sw.saturating_sub(1));
            let y = (*y).min(sh.saturating_sub(1));
            let w = (*w).min(sw - x).max(1);
            let h = (*h).min(sh - y).max(1);
            let mut out = vec![0u8; w * h * 4];
            expose_region_to_rgba(
                &RgbPlane {
                    data: &photo.rgb,
                    stride: sw * 3,
                },
                x,
                y,
                w,
                h,
                ev,
                &mut out,
            );
            (w, h, out)
        }
    }
}

/// 全尺寸导出的共享入口：返回紧凑 RGB8（与预览同一曝光实现）。
#[must_use]
pub fn render_full_rgb8(photo: &Photo, ev: f32) -> Vec<u8> {
    let w = photo.width as usize;
    let h = photo.height as usize;
    let mut rgba = vec![0u8; w * h * 4];
    expose_region_to_rgba(
        &RgbPlane {
            data: &photo.rgb,
            stride: w * 3,
        },
        0,
        0,
        w,
        h,
        ev,
        &mut rgba,
    );
    let mut rgb = vec![0u8; w * h * 3];
    for (dst, srcpx) in rgb.chunks_mut(3).zip(rgba.chunks(4)) {
        dst.copy_from_slice(&srcpx[..3]);
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_photo(w: u32, h: u32, v: u8) -> Photo {
        let rgb = vec![v; (w as usize) * (h as usize) * 3];
        Photo {
            id: "t".into(),
            path: PathBuf::new(),
            width: w,
            height: h,
            rgb,
            revision: 0,
        }
    }

    #[test]
    fn zero_exposure_roundtrip_is_exact() {
        let p = make_photo(4, 4, 137);
        let (w, h, out) = render(
            &p,
            &RenderMode::Crop {
                x: 0,
                y: 0,
                w: 4,
                h: 4,
            },
            0.0,
        );
        assert_eq!((w, h), (4, 4));
        assert_eq!(out.len(), 4 * 4 * 4);
        for px in out.chunks(4) {
            assert_eq!(px[0], 137);
            assert_eq!(px[3], 255);
        }
    }

    #[test]
    fn crop_offset_uses_x0() {
        // 192×灰色底上嵌一块 64×64 的 40 灰块于 (64,0)，裁片必须取到偏移后的内容
        let mut p = make_photo(128, 64, 192);
        for y in 0..64usize {
            for x in 64..128usize {
                let i = (y * 128 + x) * 3;
                p.rgb[i] = 40;
                p.rgb[i + 1] = 40;
                p.rgb[i + 2] = 40;
            }
        }
        let (_, _, out) = render(
            &p,
            &RenderMode::Crop {
                x: 64,
                y: 0,
                w: 64,
                h: 64,
            },
            0.0,
        );
        assert_eq!(out[0], 40);
        assert_eq!(out[63 * 4], 40);
    }

    #[test]
    fn fit_preserves_aspect_ratio() {
        let p = make_photo(600, 300, 100);
        let (w, h, out) = render(&p, &RenderMode::Fit { tw: 120, th: 120 }, 0.0);
        assert_eq!((w, h), (120, 60));
        assert_eq!(out.len(), 120 * 60 * 4);
    }

    #[test]
    fn preview_and_export_share_pixel_math() {
        let p = make_photo(8, 8, 90);
        let (_, _, crop) = render(
            &p,
            &RenderMode::Crop {
                x: 2,
                y: 3,
                w: 1,
                h: 1,
            },
            0.7,
        );
        let full = render_full_rgb8(&p, 0.7);
        let idx = (3 * 8 + 2) * 3;
        assert_eq!(&crop[..3], &full[idx..idx + 3]);
    }

    #[test]
    fn positive_gain_brightens_negative_darkens() {
        let p = make_photo(2, 2, 100);
        let (_, _, up) = render(
            &p,
            &RenderMode::Crop {
                x: 0,
                y: 0,
                w: 2,
                h: 2,
            },
            1.0,
        );
        let (_, _, down) = render(
            &p,
            &RenderMode::Crop {
                x: 0,
                y: 0,
                w: 2,
                h: 2,
            },
            -1.0,
        );
        assert!(up[0] > 100 && down[0] < 100);
    }
}

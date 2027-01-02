//! V3-25 · 候选结果归一与补片对齐：把服务返回图像按冻结映射放回原画幅 O，
//! 并在本机计算目标、软边与保护覆盖。服务返回的蒙版只是提示，采用只认本机覆盖。

#![allow(
    clippy::chunks_exact_to_as_chunks,
    clippy::manual_range_contains,
    clippy::cast_precision_loss,
    reason = "像素块循环与范围判断集中在此映射模块，核半径受限"
)]

use image::imageops::{self, FilterType};
use lumicraft_core::GenerativeRect;

use crate::generative::MAX_BLEND_RADIUS;
use crate::generative_package::{LocalMaskData, PreparedSendPackage};

/// 对齐后的扩图候选：最终画幅全幅 RGBA 线性样点（RGB 候选 + 本机覆盖），
/// 新增区域覆盖为 1，原画幅默认覆盖为 0，内侧接缝按距边权重递减。
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedExpansionCandidate {
    pub width: u32,
    pub height: u32,
    pub samples: Vec<f32>,
    pub bytes_sha256: String,
}

/// 解码扩图候选并按冻结的最终画幅、原画面偏移与内侧接缝生成本机覆盖。
///
/// # Errors
///
/// 候选不可解码、尺寸与请求不符或冻结画幅字段不一致时返回稳定原因码。
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "扩图候选按最终画幅解码，覆盖权重与像素索引受尺寸上限约束"
)]
pub fn align_expansion_candidate(
    package: &PreparedSendPackage,
    candidate_bytes: &[u8],
) -> Result<DecodedExpansionCandidate, &'static str> {
    let decoded = image::load_from_memory(candidate_bytes).map_err(|_| "candidate_decode")?;
    let candidate = decoded.to_rgba8();
    if (candidate.width(), candidate.height()) != package.request_size {
        return Err("candidate_size");
    }
    let (final_w, final_h) = package.final_size;
    let (original_w, original_h) = package.original_size;
    let expand = package.expand;
    if final_w == 0
        || final_h == 0
        || original_w == 0
        || original_h == 0
        || original_w
            .checked_add(expand.left)
            .and_then(|v| v.checked_add(expand.right))
            != Some(final_w)
        || original_h
            .checked_add(expand.top)
            .and_then(|v| v.checked_add(expand.bottom))
            != Some(final_h)
    {
        return Err("expansion_scope");
    }
    let resized = if candidate.dimensions() == (final_w, final_h) {
        candidate
    } else {
        imageops::resize(&candidate, final_w, final_h, FilterType::CatmullRom)
    };
    let inner = package.inner_seam;
    let mut samples = Vec::with_capacity((final_w as usize) * (final_h as usize) * 4);
    for y in 0..final_h {
        for x in 0..final_w {
            let pixel = resized.get_pixel(x, y);
            let inside_x = x >= expand.left && x < expand.left + original_w;
            let inside_y = y >= expand.top && y < expand.top + original_h;
            let coverage = if inside_x && inside_y {
                if inner == 0 {
                    0.0
                } else {
                    let ox = x - expand.left;
                    let oy = y - expand.top;
                    let distance = ox.min(original_w - 1 - ox).min(oy.min(original_h - 1 - oy));
                    if distance < inner {
                        (inner - distance) as f32 / inner as f32
                    } else {
                        0.0
                    }
                }
            } else {
                1.0
            };
            samples.push(srgb_to_linear(pixel[0]));
            samples.push(srgb_to_linear(pixel[1]));
            samples.push(srgb_to_linear(pixel[2]));
            samples.push(coverage);
        }
    }
    Ok(DecodedExpansionCandidate {
        width: final_w,
        height: final_h,
        samples,
        bytes_sha256: hex_sha256(candidate_bytes),
    })
}

/// 对齐后的背景候选：线性 sRGB 不透明 RGBA 样点与原图字节摘要。
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedBackgroundCandidate {
    pub width: u32,
    pub height: u32,
    pub samples: Vec<f32>,
    pub bytes_sha256: String,
}

/// 解码纯文本背景候选；要求尺寸等于请求规格，输出线性 RGB 并把 alpha 固定为不透明。
///
/// # Errors
///
/// 候选不可解码、尺寸与请求不符时返回稳定原因码。
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "背景候选按请求尺寸解码，样点转换与像素索引受尺寸上限约束"
)]
pub fn decode_background_candidate(
    package: &PreparedSendPackage,
    candidate_bytes: &[u8],
) -> Result<DecodedBackgroundCandidate, &'static str> {
    let decoded = image::load_from_memory(candidate_bytes).map_err(|_| "candidate_decode")?;
    let candidate = decoded.to_rgba8();
    if (candidate.width(), candidate.height()) != package.request_size {
        return Err("candidate_size");
    }
    let mut samples = Vec::with_capacity((candidate.width() * candidate.height() * 4) as usize);
    for pixel in candidate.pixels() {
        samples.push(srgb_to_linear(pixel[0]));
        samples.push(srgb_to_linear(pixel[1]));
        samples.push(srgb_to_linear(pixel[2]));
        samples.push(1.0);
    }
    Ok(DecodedBackgroundCandidate {
        width: candidate.width(),
        height: candidate.height(),
        samples,
        bytes_sha256: hex_sha256(candidate_bytes),
    })
}

/// 背景素材放到 O 画幅时按覆盖（而非留边）所需的整数缩放百分比。
#[must_use]
pub fn cover_scale_percent(ow: u32, oh: u32, sw: u32, sh: u32) -> u16 {
    if ow == 0 || oh == 0 || sw == 0 || sh == 0 {
        return 100;
    }
    let a = u128::from(ow) * u128::from(sh);
    let b = u128::from(oh) * u128::from(sw);
    let low = a.min(b);
    if low == 0 {
        return 100;
    }
    let high = a.max(b);
    let pct = (high * 100).div_ceil(low);
    u16::try_from(pct).unwrap_or(800).clamp(100, 800)
}

fn hex_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// 对齐后的补片数据：O 网格矩形与 RGBA 线性直通样点（RGB 候选 + A 基础覆盖）。
#[derive(Debug, Clone, PartialEq)]
pub struct AlignedPatch {
    pub rect: GenerativeRect,
    pub width: u32,
    pub height: u32,
    pub samples: Vec<f32>,
}

/// 把服务返回的候选图像按冻结映射缩放到裁区、再裁出覆盖包围框；
/// 覆盖由本机目标遮罩外扩羽化并扣除保护，不信任服务贴回的蒙版形状。
///
/// # Errors
///
/// 候选不可解码、尺寸与请求不符、缺少映射或本机遮罩为空。
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    reason = "像素映射与覆盖计算集中在此纯逻辑模块，尺寸受请求与对象上限约束"
)]
pub fn align_patch_candidate(
    package: &PreparedSendPackage,
    candidate_bytes: &[u8],
) -> Result<AlignedPatch, &'static str> {
    let decoded = image::load_from_memory(candidate_bytes).map_err(|_| "candidate_decode")?;
    let candidate = decoded.to_rgba8();
    if (candidate.width(), candidate.height()) != package.request_size {
        return Err("candidate_size");
    }
    let region = package.sent_rect_on_original.ok_or("candidate_scope")?;
    if region.width == 0 || region.height == 0 {
        return Err("candidate_scope");
    }
    let resized = imageops::resize(
        &candidate,
        region.width,
        region.height,
        FilterType::CatmullRom,
    );
    let target = package.target_mask.as_ref().ok_or("candidate_mask")?;
    let protect = package.protect_mask.as_ref();
    let (original_w, original_h) = package.original_size;
    if target.width != original_w || target.height != original_h {
        return Err("mask_shape");
    }
    if let Some(protect) = protect
        && (protect.width != original_w || protect.height != original_h)
    {
        return Err("mask_shape");
    }
    let bbox = mask_bbox(target).ok_or("mask_empty")?;
    let blend = package.blend_radius.min(MAX_BLEND_RADIUS);
    let x0 = bbox.0.saturating_sub(blend);
    let y0 = bbox.1.saturating_sub(blend);
    let x1 = bbox
        .0
        .saturating_add(bbox.2)
        .saturating_add(blend)
        .min(original_w);
    let y1 = bbox
        .1
        .saturating_add(bbox.3)
        .saturating_add(blend)
        .min(original_h);
    if x1 <= x0 || y1 <= y0 {
        return Err("mask_shape");
    }
    let width = x1 - x0;
    let height = y1 - y0;
    let mut base = vec![0.0_f32; (width as usize) * (height as usize)];
    let mut protected = vec![0.0_f32; base.len()];
    for local_y in 0..height {
        let global_y = y0 + local_y;
        for local_x in 0..width {
            let global_x = x0 + local_x;
            let index = ((global_y * original_w + global_x) as usize)
                - ((y0 * original_w + x0) as usize)
                - (local_y * (original_w - width)) as usize;
            let target_value =
                f32::from(target.values[(global_y * original_w + global_x) as usize]) / 255.0;
            let protect_value = protect.map_or(0.0, |mask| {
                f32::from(mask.values[(global_y * original_w + global_x) as usize]) / 255.0
            });
            base[index] = target_value * (1.0 - protect_value);
            protected[index] = protect_value;
        }
    }
    let blurred = if blend > 0 {
        box_blur(&base, width, height, blend)
    } else {
        base.clone()
    };
    let mut samples = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for local_y in 0..height {
        for local_x in 0..width {
            let index = (local_y * width + local_x) as usize;
            let coverage =
                (base[index].max(blurred[index]) * (1.0 - protected[index])).clamp(0.0, 1.0);
            let source_x = (x0 + local_x - region.x).min(region.width - 1);
            let source_y = (y0 + local_y - region.y).min(region.height - 1);
            let pixel = resized.get_pixel(source_x, source_y);
            samples.extend_from_slice(&[
                srgb_to_linear(pixel[0]),
                srgb_to_linear(pixel[1]),
                srgb_to_linear(pixel[2]),
                coverage,
            ]);
        }
    }
    Ok(AlignedPatch {
        rect: GenerativeRect {
            x: x0,
            y: y0,
            width,
            height,
        },
        width,
        height,
        samples,
    })
}

fn mask_bbox(mask: &LocalMaskData) -> Option<(u32, u32, u32, u32)> {
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0;
    let mut max_y = 0;
    let mut found = false;
    for y in 0..mask.height {
        let row = (y * mask.width) as usize;
        for x in 0..mask.width {
            if mask.values[row + x as usize] > 0 {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    found.then(|| (min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
}

fn srgb_to_linear(code: u8) -> f32 {
    let value = f32::from(code) / 255.0;
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// 可分离均值模糊，用于把目标覆盖向允许融合边缘外扩。
fn box_blur(coverage: &[f32], width: u32, height: u32, radius: u32) -> Vec<f32> {
    let (w, h) = (width as usize, height as usize);
    let r = (radius as usize)
        .min(w.saturating_sub(1) / 2)
        .min(h.saturating_sub(1) / 2);
    if r == 0 {
        return coverage.to_vec();
    }
    let denom = (2 * r + 1) as f32;
    let mut horizontal = vec![0.0_f32; coverage.len()];
    for y in 0..h {
        let row = y * w;
        let mut sum = coverage[row] * (r as f32 + 1.0);
        for i in 1..=r {
            sum += coverage[row + i];
        }
        for x in 0..w {
            horizontal[row + x] = sum / denom;
            let remove = x.saturating_sub(r);
            let add = (x + r + 1).min(w - 1);
            sum += coverage[row + add] - coverage[row + remove];
        }
    }
    let mut out = vec![0.0_f32; coverage.len()];
    for x in 0..w {
        let mut sum = horizontal[x] * (r as f32 + 1.0);
        for i in 1..=r {
            sum += horizontal[i * w + x];
        }
        for y in 0..h {
            out[y * w + x] = sum / denom;
            let remove = y.saturating_sub(r);
            let add = (y + r + 1).min(h - 1);
            sum += horizontal[add * w + x] - horizontal[remove * w + x];
        }
    }
    out
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::generative::{
        ExpansionPixels, GENERATIVE_MODEL_DEFAULT, GENERATIVE_PROVIDER, GENERATIVE_QUALITY,
        SendCostEstimate, SendPackageSummary, SendRect,
    };
    use std::io::Cursor;

    fn package(
        o_size: (u32, u32),
        region: SendRect,
        request_size: (u32, u32),
        target: LocalMaskData,
        protect: Option<LocalMaskData>,
        blend: u32,
    ) -> PreparedSendPackage {
        PreparedSendPackage {
            prompt: "p".to_string(),
            image_png: None,
            mask_png: None,
            summary: SendPackageSummary {
                request_kind: "image_edit",
                scope_kind: "crop",
                purpose: "purpose",
                scope_note: String::new(),
                prompt: "p".to_string(),
                provider: GENERATIVE_PROVIDER,
                model: GENERATIVE_MODEL_DEFAULT,
                quality: GENERATIVE_QUALITY,
                size: format!("{}x{}", request_size.0, request_size.1),
                image_width: request_size.0,
                image_height: request_size.1,
                mask_width: request_size.0,
                mask_height: request_size.1,
                has_image: true,
                has_mask: true,
                original_width: o_size.0,
                original_height: o_size.1,
                final_width: o_size.0,
                final_height: o_size.1,
                original_offset_x: 0,
                original_offset_y: 0,
                sent_rect_on_original: Some(region),
                context_note: String::new(),
                editable_note: String::new(),
                editable_rect_on_original: None,
                sent_pixel_fraction: 0.5,
                image_digest: String::new(),
                mask_digest: String::new(),
                package_digest: String::new(),
                cost: SendCostEstimate {
                    currency: "USD",
                    low_usd: 0.0,
                    high_usd: 0.0,
                    summary: String::new(),
                    note: "",
                },
                billing_subject: "",
                data_use: "",
                retention: "",
                provenance: "",
            },
            original_size: o_size,
            final_size: o_size,
            original_offset: (0, 0),
            request_size,
            sent_rect_on_original: Some(region),
            target_mask: Some(target),
            protect_mask: protect,
            blend_radius: blend,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        }
    }

    fn mask(width: u32, height: u32, rect: (u32, u32, u32, u32), value: u8) -> LocalMaskData {
        let mut values = vec![0_u8; (width * height) as usize];
        for y in rect.1..rect.1 + rect.3 {
            for x in rect.0..rect.0 + rect.2 {
                values[(y * width + x) as usize] = value;
            }
        }
        LocalMaskData {
            width,
            height,
            values,
        }
    }

    fn solid_png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    #[test]
    fn off_center_crop_maps_candidate_to_region_and_computes_soft_protected_coverage() {
        let o_size = (200, 150);
        // 请求网格 8×8 对应裁区 80×80；目标位于 (100,60) 起的 40×30。
        let region = SendRect {
            x: 60,
            y: 40,
            width: 80,
            height: 80,
        };
        let target = mask(200, 150, (100, 60, 40, 30), 255);
        let protect = mask(200, 150, (110, 70, 8, 8), 255);
        let pkg = package(o_size, region, (8, 8), target, Some(protect), 4);
        // 候选图左半蓝、右半绿，验证缩放后按裁区映射。
        let mut candidate = image::RgbaImage::new(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                candidate.put_pixel(
                    x,
                    y,
                    if (x / 4) % 2 == 0 {
                        image::Rgba([0, 0, 255, 255])
                    } else {
                        image::Rgba([0, 255, 0, 255])
                    },
                );
            }
        }
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(candidate)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        let aligned = align_patch_candidate(&pkg, &cursor.into_inner()).unwrap();
        // 覆盖矩形 = 目标外扩 blend=4。
        assert_eq!(
            aligned.rect,
            GenerativeRect {
                x: 96,
                y: 56,
                width: 48,
                height: 38
            }
        );
        let at = |x: u32, y: u32, channel: usize| -> f32 {
            let lx = x - aligned.rect.x;
            let ly = y - aligned.rect.y;
            aligned.samples[((ly * aligned.width + lx) * 4) as usize + channel]
        };
        // 目标中心（(120,75)）无保护：覆盖为 1，候选颜色来自裁区右侧（绿）。
        assert!((at(125, 80, 3) - 1.0).abs() < 1e-6);
        let centroid = at(125, 80, 1);
        assert!(centroid > 0.9, "应有绿通道 {centroid}");
        // 保护区覆盖为 0。
        assert_eq!(at(114, 74, 3), 0.0);
        // 目标外、允许融合边缘内：外扩羽化给出 0<cov<1；更远覆盖 0。
        let edge = at(99, 75, 3);
        assert!(edge > 0.0 && edge < 1.0, "边缘应有软过渡：{edge}");
        let far = at(aligned.rect.x, aligned.rect.y, 3);
        assert!(far < 0.9);
        // 区域外（原画幅目标以左）没有覆盖数据落入。
        assert!(aligned.rect.x >= 60);
    }

    #[test]
    fn candidate_size_mismatch_and_empty_mask_are_rejected() {
        let o_size = (64, 48);
        let region = SendRect {
            x: 0,
            y: 0,
            width: 64,
            height: 48,
        };
        let target = mask(64, 48, (10, 10, 20, 20), 255);
        let pkg = package(o_size, region, (8, 8), target, None, 2);
        let wrong = solid_png(4, 4, [255, 0, 0, 255]);
        assert_eq!(
            align_patch_candidate(&pkg, &wrong).unwrap_err(),
            "candidate_size"
        );
        let empty = mask(64, 48, (0, 0, 0, 0), 255);
        let pkg = package(o_size, region, (8, 8), empty, None, 2);
        let ok = solid_png(8, 8, [255, 0, 0, 255]);
        assert_eq!(align_patch_candidate(&pkg, &ok).unwrap_err(), "mask_empty");
        assert_eq!(
            align_patch_candidate(&pkg, b"not an image").unwrap_err(),
            "candidate_decode"
        );
    }

    #[test]
    fn background_candidate_is_opaque_linear_and_request_sized() {
        let o_size = (64, 64);
        let region = SendRect {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
        };
        let target = mask(64, 64, (10, 10, 20, 20), 255);
        let pkg = package(o_size, region, (8, 8), target, None, 2);
        let candidate = solid_png(8, 8, [128, 64, 32, 0]);
        let decoded = decode_background_candidate(&pkg, &candidate).unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 8));
        assert_eq!(decoded.samples.len(), 8 * 8 * 4);
        assert_eq!(decoded.bytes_sha256.len(), 64);
        // alpha 固定不透明；RGB 转线性 sRGB。
        assert!((decoded.samples[0] - srgb_to_linear(128)).abs() < 1e-6);
        assert!((decoded.samples[1] - srgb_to_linear(64)).abs() < 1e-6);
        assert_eq!(decoded.samples[3], 1.0);
        let wrong = solid_png(4, 4, [1, 2, 3, 255]);
        assert_eq!(
            decode_background_candidate(&pkg, &wrong).unwrap_err(),
            "candidate_size"
        );
        assert_eq!(
            decode_background_candidate(&pkg, b"nope").unwrap_err(),
            "candidate_decode"
        );
    }

    #[test]
    fn cover_scale_fills_without_letterboxing() {
        assert_eq!(cover_scale_percent(160, 160, 1024, 1024), 100);
        assert_eq!(cover_scale_percent(400, 300, 1536, 1024), 113);
        assert_eq!(cover_scale_percent(160, 100, 1536, 1024), 107);
        assert_eq!(cover_scale_percent(0, 100, 1024, 1024), 100);
        assert_eq!(cover_scale_percent(100, 100, 1024, 1024), 100);
    }
}

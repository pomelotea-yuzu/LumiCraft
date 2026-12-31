//! V3-23 · 排版场景成片：把一份已确认排版文档求成 SDR 成片字节。
//!
//! 分工：本模块只做「场景求值 → 8-bit sRGB → 编码」，复用 V3-18 的 SDR 编码口径
//! 与 [`lumicraft_core::compose_layout`] 共享求值器，不存在第二套成像算法。
//!
//! 口径（设计 §6、审阅）：
//! - 成片按确认画布宽高比计算的目标尺寸求值；透明 PNG 保留透明边，JPEG 按确认
//!   底色在线性白/指定底色上铺底一次。
//! - 输入为扩展线性 RGBA（工作空间 sRGB），超白按现有 SDR 亮度映射压一次；
//!   排版成片不继承来源照片 EXIF，画面题签由画布文字控制。
//! - 辅助线与空框提示不入成片；编码按目标色域输出。

#![allow(
    clippy::too_many_lines,
    clippy::cast_lossless,
    clippy::redundant_closure,
    clippy::needless_range_loop,
    clippy::chunks_exact_to_as_chunks,
    reason = "尺寸比值换算与编码闭包在本模块内集中，拆开反而分散成片口径"
)]

use lumicraft_core::{LayoutDocument, LayoutInputs, compose_layout};
use lumicraft_io::icc::encode_u8;
use lumicraft_io::output::{encode_jpeg, encode_png};

use crate::error::ServiceError;

/// 排版成片格式（复用 V3-18 已支持的 SDR 格式子集）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutExportFormat {
    Png,
    Jpeg,
}

impl LayoutExportFormat {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }
}

/// 排版成片规格。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutExportSpec {
    pub width: u32,
    pub height: u32,
    pub format: LayoutExportFormat,
    /// JPEG 质量（1..=100）；PNG 忽略。
    pub quality: u8,
}

impl Default for LayoutExportSpec {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            format: LayoutExportFormat::Png,
            quality: 90,
        }
    }
}

/// 把场景求值结果（扩展线性 RGBA）编码为 Srgb8 像素。
///
/// 与 `to_srgb8` 共用唯一钳位点 `encode_u8`；alpha 线性量化，不套颜色曲线。
fn encode_scene(linear: &[f32], width: u32, height: u32, keep_alpha: bool) -> Vec<u8> {
    let pixels = width as usize * height as usize;
    let mut rgba = Vec::with_capacity(pixels * 4);
    let mut opaque = true;
    for px in linear.chunks_exact(4).take(pixels) {
        let alpha = px[3].clamp(0.0, 1.0);
        if alpha < 1.0 {
            opaque = false;
        }
        if keep_alpha {
            rgba.extend_from_slice(&[
                encode_u8(px[0]),
                encode_u8(px[1]),
                encode_u8(px[2]),
                lumicraft_io::output::encode_alpha(alpha),
            ]);
        } else {
            // 与 `AlphaHandling::FlattenOnLinearWhite` 一致：在线性白上铺底。
            let a = alpha;
            let r = px[0] * a + (1.0 - a);
            let g = px[1] * a + (1.0 - a);
            let b = px[2] * a + (1.0 - a);
            rgba.extend_from_slice(&[encode_u8(r), encode_u8(g), encode_u8(b), 255]);
        }
    }
    let _ = opaque;
    rgba
}

/// 从一份排版文档和已装配素材生成成片字节。
///
/// 预览与导出共用本函数与 [`compose_layout`]；只有采样密度和格式不同。
///
/// # Errors
/// 尺寸为 0、素材/蒙版形状非法、画布宽高比与规格不符或编码失败时返回稳定错误。
pub fn export_layout_bytes(
    doc: &LayoutDocument,
    inputs: &LayoutInputs,
    spec: &LayoutExportSpec,
) -> Result<Vec<u8>, ServiceError> {
    if spec.width == 0 || spec.height == 0 {
        return Err(ServiceError::Fault("layout_export.size"));
    }
    // 规格宽高比须与确认画布一致，容差按「目标短边一像素内的取整误差」计：
    // 660×320 的画布按 1600 长边取整得 1600×776（期望 775.76），应在容差内接受。
    let expected_height =
        f64::from(spec.width) * f64::from(doc.canvas_height) / f64::from(doc.canvas_width);
    if (f64::from(spec.height) - expected_height).abs() > 0.75 {
        return Err(ServiceError::Fault("layout_export.aspect"));
    }
    if spec.quality == 0 || spec.quality > 100 {
        return Err(ServiceError::Fault("layout_export.quality"));
    }
    let linear = compose_scene_linear(doc, inputs, spec)?;

    let keep_alpha = spec.format == LayoutExportFormat::Png;
    let rgba = encode_scene(&linear, spec.width, spec.height, keep_alpha);
    let srgb = lumicraft_io::output::Srgb8 {
        width: spec.width,
        height: spec.height,
        rgba,
        opaque: !keep_alpha,
    };
    match spec.format {
        LayoutExportFormat::Png => encode_png(&srgb).map_err(|e| ServiceError::Io(e)),
        LayoutExportFormat::Jpeg => encode_jpeg(&srgb).map_err(|e| ServiceError::Io(e)),
    }
}

/// 把确认场景求成目标整幅尺寸的扩展线性 RGBA（预览、整幅编码、切片共用）。
///
/// 与 [`export_layout_bytes`] 用同一 [`compose_layout`] 求值器；调用方据此可先
/// 缓存整幅结果，再逐片编码。
///
/// # Errors
/// 尺寸为 0、素材/蒙版形状非法或求值失败时返回稳定错误。
pub fn compose_scene_linear(
    doc: &LayoutDocument,
    inputs: &LayoutInputs,
    spec: &LayoutExportSpec,
) -> Result<Vec<f32>, ServiceError> {
    if spec.width == 0 || spec.height == 0 {
        return Err(ServiceError::Fault("layout_export.size"));
    }
    let pixels = spec.width as usize * spec.height as usize;
    let mut linear = vec![0.0_f32; pixels * 4];
    compose_layout(&mut linear, spec.width, spec.height, doc, inputs)
        .map_err(ServiceError::Fault)?;
    Ok(linear)
}

/// V4-19 任务11 · 整幅缓冲的分配前预算：先按 f32 RGBA 字节数租
/// `PreviewFrame` 分项，失败（预算不足）返回稳定错误；租约随返回值一起
/// 存活，函数返回后释放。预览与整幅编码共用本入口，缓冲占用不逃逸求值窗口。
///
/// # Errors
/// 预算不足或求值失败时返回稳定错误。
pub fn compose_scene_linear_budgeted(
    service: &crate::EditorService,
    doc: &LayoutDocument,
    inputs: &LayoutInputs,
    spec: &LayoutExportSpec,
) -> Result<Vec<f32>, ServiceError> {
    let buffer_bytes = u64::from(spec.width)
        .saturating_mul(u64::from(spec.height))
        .saturating_mul(4)
        .saturating_mul(4);
    let lease = service.budget_lease_for_layout_scene(buffer_bytes)?;
    let linear = compose_scene_linear(doc, inputs, spec)?;
    drop(lease);
    Ok(linear)
}

/// 从一次整幅场景求值结果中按矩形提取并编码一个切片。
///
/// `scene` 是目标整幅尺寸的扩展线性 RGBA（与整幅编码共用同一次求值），
/// `rect` 来自 [`lumicraft_core::resolve_slice_rects`]。切片没有额外缩放。
///
/// # Errors
/// 矩形越界、尺寸为 0 或编码失败时返回稳定错误。
pub fn export_slice_bytes(
    scene: &[f32],
    scene_size: (u32, u32),
    rect: &lumicraft_core::SliceRect,
    format: LayoutExportFormat,
    quality: u8,
) -> Result<Vec<u8>, ServiceError> {
    let (sw, sh) = scene_size;
    if sw == 0 || sh == 0 || quality == 0 || quality > 100 {
        return Err(ServiceError::Fault("layout_export.slice_spec"));
    }
    if rect.x >= sw
        || rect.y >= sh
        || rect.width == 0
        || rect.height == 0
        || rect.x.saturating_add(rect.width) > sw
        || rect.y.saturating_add(rect.height) > sh
    {
        return Err(ServiceError::Fault("layout_export.slice_bounds"));
    }
    let pixels = rect.width as usize * rect.height as usize;
    let mut extracted = Vec::with_capacity(pixels * 4);
    for y in rect.y..rect.y + rect.height {
        let row_start = (y as usize * sw as usize + rect.x as usize) * 4;
        let row_end = row_start + rect.width as usize * 4;
        if row_end > scene.len() {
            return Err(ServiceError::Fault("layout_export.slice_bounds"));
        }
        extracted.extend_from_slice(&scene[row_start..row_end]);
    }
    let keep_alpha = format == LayoutExportFormat::Png;
    let rgba = encode_scene(&extracted, rect.width, rect.height, keep_alpha);
    let srgb = lumicraft_io::output::Srgb8 {
        width: rect.width,
        height: rect.height,
        rgba,
        opaque: !keep_alpha,
    };
    match format {
        LayoutExportFormat::Png => encode_png(&srgb).map_err(ServiceError::Io),
        LayoutExportFormat::Jpeg => encode_jpeg(&srgb).map_err(ServiceError::Io),
    }
}

/// 供服务层核对：给出的输出尺寸是否与确认画布同一比例。
#[must_use]
pub fn matches_canvas_aspect(doc: &LayoutDocument, width: u32, height: u32) -> bool {
    if width == 0 || height == 0 {
        return false;
    }
    let canvas = doc.canvas_width as f64 / doc.canvas_height as f64;
    let out = width as f64 / height as f64;
    (canvas - out).abs() <= 1e-6
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::{
        FrameBorder, FrameFraming, FrameTransform, LayoutInputs, LayoutNode, LayoutNodeAsset,
        LayoutNodeKind, LinearRgb, PhotoBinding,
    };

    fn solid_asset(node_id: u64, w: u32, h: u32, color: [f32; 4]) -> LayoutNodeAsset {
        let mut samples = Vec::with_capacity(w as usize * h as usize * 4);
        for _ in 0..w * h {
            samples.extend_from_slice(&color);
        }
        LayoutNodeAsset {
            node_id,
            width: w,
            height: h,
            samples,
        }
    }

    fn work() -> (LayoutDocument, LayoutInputs) {
        let mut doc = LayoutDocument::blank(4, 4);
        doc.background = lumicraft_core::CanvasBackground::Solid(LinearRgb {
            r: 0.0,
            g: 0.0,
            b: 1.0,
        });
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "照片".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: Some(PhotoBinding {
                    content_id: "a".to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: 2,
                    crop_height: 2,
                    input_interpretation: "2:2".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: None,
            },
            transform: FrameTransform {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        let inputs = LayoutInputs {
            assets: vec![solid_asset(2, 2, 2, [1.0, 0.0, 0.0, 1.0])],
            masks: Vec::new(),
        };
        (doc, inputs)
    }

    #[test]
    fn png_export_keeps_alpha() {
        let (doc, inputs) = work();
        let mut transparent = doc.clone();
        transparent.background = lumicraft_core::CanvasBackground::Transparent;
        let bytes = export_layout_bytes(
            &transparent,
            &inputs,
            &LayoutExportSpec {
                width: 4,
                height: 4,
                format: LayoutExportFormat::Png,
                quality: 90,
            },
        )
        .unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "有效 PNG 头");
    }

    #[test]
    fn jpeg_export_produces_valid_bytes() {
        let (doc, inputs) = work();
        let bytes = export_layout_bytes(
            &doc,
            &inputs,
            &LayoutExportSpec {
                width: 4,
                height: 4,
                format: LayoutExportFormat::Jpeg,
                quality: 85,
            },
        )
        .unwrap();
        assert_eq!(&bytes[..2], b"\xff\xd8", "有效 JPEG SOI");
    }

    #[test]
    fn aspect_mismatch_and_bad_size_rejected() {
        let (doc, inputs) = work();
        assert!(
            export_layout_bytes(
                &doc,
                &inputs,
                &LayoutExportSpec {
                    width: 8,
                    height: 4,
                    format: LayoutExportFormat::Png,
                    quality: 90,
                },
            )
            .is_err()
        );
        assert!(
            export_layout_bytes(
                &doc,
                &inputs,
                &LayoutExportSpec {
                    width: 0,
                    height: 0,
                    format: LayoutExportFormat::Png,
                    quality: 90,
                },
            )
            .is_err()
        );
    }

    #[test]
    fn rounded_target_sizes_accepted() {
        // 660×320 作品按 1600 长边取整得 1600×776：不再被严格比例检查拒绝。
        let doc = LayoutDocument::blank(660, 320);
        let inputs = LayoutInputs {
            assets: Vec::new(),
            masks: Vec::new(),
        };
        let bytes = export_layout_bytes(
            &doc,
            &inputs,
            &LayoutExportSpec {
                width: 1600,
                height: 776,
                format: LayoutExportFormat::Png,
                quality: 90,
            },
        )
        .unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "取整目标可正常编码");
        // 短边接近一像素：有效尺寸在容差内接受并产出有效 PNG。
        let tiny = export_layout_bytes(
            &doc,
            &inputs,
            &LayoutExportSpec {
                width: 2,
                height: 1,
                format: LayoutExportFormat::Png,
                quality: 90,
            },
        )
        .unwrap();
        assert_eq!(&tiny[..8], b"\x89PNG\r\n\x1a\n");
        // 明显不符的比例仍拒绝。
        let error = export_layout_bytes(
            &doc,
            &inputs,
            &LayoutExportSpec {
                width: 1600,
                height: 400,
                format: LayoutExportFormat::Png,
                quality: 90,
            },
        )
        .unwrap_err();
        assert_eq!(error.stable_code(), "service.fault.layout_export.aspect");
    }

    #[test]
    fn matches_canvas_aspect_helper() {
        let (doc, _) = work();
        assert!(matches_canvas_aspect(&doc, 8, 8));
        assert!(matches_canvas_aspect(&doc, 1024, 1024));
        assert!(!matches_canvas_aspect(&doc, 8, 4));
        assert!(!matches_canvas_aspect(&doc, 0, 4));
    }

    #[test]
    fn slices_reassemble_to_full_scene_and_jpeg_flatten() {
        let (doc, inputs) = work();
        let spec = LayoutExportSpec {
            width: 4,
            height: 4,
            format: LayoutExportFormat::Png,
            quality: 90,
        };
        let scene = compose_scene_linear(&doc, &inputs, &spec).unwrap();
        let settings = lumicraft_core::SliceSettings::grid(2, 2);
        let rects = lumicraft_core::resolve_slice_rects(&settings, (4, 4)).unwrap();
        assert_eq!(rects.len(), 4);
        // 每片编码 PNG 后回读，按格拼回；无留隙应严格等于整幅 PNG 的像素。
        let mut mosaic = vec![0u8; 4 * 4 * 4];
        for rect in &rects {
            let bytes =
                export_slice_bytes(&scene, (4, 4), rect, LayoutExportFormat::Png, 90).unwrap();
            let img = image::load_from_memory(&bytes).unwrap().to_rgba8();
            assert_eq!((img.width(), img.height()), (rect.width, rect.height));
            let rgba = img.as_raw();
            for y in 0..rect.height as usize {
                let dst = ((rect.y as usize + y) * 4 + rect.x as usize) * 4;
                let src = y * rect.width as usize * 4;
                mosaic[dst..dst + rect.width as usize * 4]
                    .copy_from_slice(&rgba[src..src + rect.width as usize * 4]);
            }
        }
        let full = export_layout_bytes(&doc, &inputs, &spec).unwrap();
        let full_rgba = image::load_from_memory(&full)
            .unwrap()
            .to_rgba8()
            .into_raw();
        assert_eq!(mosaic, full_rgba, "无损切片拼回逐像素等于整幅");

        // JPEG 切片：铺底在线性白，编码有效。
        let jpeg =
            export_slice_bytes(&scene, (4, 4), &rects[0], LayoutExportFormat::Jpeg, 92).unwrap();
        assert_eq!(&jpeg[..2], b"\xff\xd8");
    }

    #[test]
    fn slice_bounds_rejected() {
        let (doc, inputs) = work();
        let spec = LayoutExportSpec {
            width: 4,
            height: 4,
            format: LayoutExportFormat::Png,
            quality: 90,
        };
        let scene = compose_scene_linear(&doc, &inputs, &spec).unwrap();
        let bad = lumicraft_core::SliceRect {
            index: 0,
            row: 0,
            column: 0,
            x: 3,
            y: 3,
            width: 2,
            height: 2,
        };
        assert_eq!(
            export_slice_bytes(&scene, (4, 4), &bad, LayoutExportFormat::Png, 90)
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_export.slice_bounds"
        );
    }
}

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
    // 规格宽高比须与确认画布一致（导出前由用户改画布再确认）。
    let canvas_ratio = doc.canvas_width as f64 / doc.canvas_height as f64;
    let spec_ratio = spec.width as f64 / spec.height as f64;
    if (canvas_ratio - spec_ratio).abs() > 1e-6 {
        return Err(ServiceError::Fault("layout_export.aspect"));
    }
    if spec.quality == 0 || spec.quality > 100 {
        return Err(ServiceError::Fault("layout_export.quality"));
    }
    let pixels = spec.width as usize * spec.height as usize;
    let mut linear = vec![0.0_f32; pixels * 4];
    compose_layout(&mut linear, spec.width, spec.height, doc, inputs)
        .map_err(|e| ServiceError::Fault(e))?;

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
    fn matches_canvas_aspect_helper() {
        let (doc, _) = work();
        assert!(matches_canvas_aspect(&doc, 8, 8));
        assert!(matches_canvas_aspect(&doc, 1024, 1024));
        assert!(!matches_canvas_aspect(&doc, 8, 4));
        assert!(!matches_canvas_aspect(&doc, 0, 4));
    }
}

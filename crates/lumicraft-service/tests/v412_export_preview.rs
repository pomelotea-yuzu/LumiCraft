//! V4-12/8 · 成片预览 100% 区域解析、实际边界/几何身份与整幅预算回退。
//!
//! 用合成 PNG 核对服务侧映射与预算预检，不跑 GUI。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "服务层回归：固定数值与逐项断言是判据"
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::CropRect;
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::batch_export::{
    BatchExportRequest, ExportScope, OutputSize, ResizeMode, ResizeSpec,
};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_preflight::PreviewView;
use lumicraft_service::{EditPatch, EditorService, Observation, OutputFormat, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v412-export-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([
            u8::try_from((x * 255) / w.max(1)).unwrap_or(0),
            u8::try_from((y * 255) / h.max(1)).unwrap_or(0),
            128,
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn output_options() -> OutputOptions {
    OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Png,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: Background::KeepAlpha,
            quality: 92,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    }
}

fn close(service: &EditorService) {
    let _ = service.flush_saves(Duration::from_secs(2));
    let _ = service.close_archive();
}

#[test]
fn preview_region_maps_focus_and_reports_actual_bounds_and_geometry() {
    let root = temp_dir("region");
    let source = root.join("source.png");
    std::fs::write(&source, png(200, 100)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&source).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let photo = ws.current.clone().unwrap();
    service.commit().unwrap();
    let revision = service.revision().unwrap();
    let options = output_options();
    let composition_id = service
        .composition(&Observation::After)
        .unwrap()
        .composition_id;

    // 原始尺寸：focus 0.25/0.5 映射到输出 (50,50)，视口 40×30 居中取区域并按边界取整。
    let centered = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::Original,
            &options,
            PreviewView {
                focus: Some([0.25, 0.5]),
                viewport: Some([40, 30]),
                display_generation: Some(7),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!((centered.pixels.width, centered.pixels.height), (40, 30));
    assert_eq!(centered.identity.dimensions, (200, 100));
    assert_eq!(centered.identity.crop_dimensions, (200, 100));
    assert_eq!(centered.identity.composition_id, composition_id);
    assert_eq!(centered.identity.view, "region");
    assert_eq!(centered.identity.region, Some([30, 35, 40, 30]));
    assert_eq!(
        centered.identity.display_generation,
        Some(7),
        "显示代次随回执回传供导出预览接纳键核对"
    );

    // 缩小输出仍按同一裁后观察点映射到新像素格：200→100 后中心 (25,25)。
    let small = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::MaxLongEdge(100),
            &options,
            PreviewView {
                focus: Some([0.25, 0.5]),
                viewport: Some([40, 30]),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!((small.pixels.width, small.pixels.height), (40, 30));
    assert_eq!(small.identity.dimensions, (100, 50));
    assert_eq!(small.identity.crop_dimensions, (200, 100));
    assert_eq!(small.identity.region, Some([5, 10, 40, 30]));

    // 观察点靠近边角：实际边界夹紧到画内，回执给出实际区域。
    let edge = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::MaxLongEdge(100),
            &options,
            PreviewView {
                focus: Some([0.99, 0.99]),
                viewport: Some([40, 30]),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(edge.identity.region, Some([60, 20, 40, 30]));

    // 显式坐标区域以服务夹紧后的实际边界为准（拖框/键盘/坐标输入路径）。
    let explicit = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::Original,
            &options,
            PreviewView {
                region: Some([180, 80, 40, 30]),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!((explicit.pixels.width, explicit.pixels.height), (40, 30));
    assert_eq!(explicit.identity.region, Some([160, 70, 40, 30]));
    assert_eq!(explicit.identity.view, "region");

    // 裁框后几何身份与裁后画幅变化，focus 按新输出像素格映射。
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Crop(Some(CropRect {
                x: 20,
                y: 10,
                width: 120,
                height: 80,
            }))],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let cropped_revision = service.revision().unwrap();
    let cropped = service
        .preview_output_row(
            None,
            &photo,
            cropped_revision,
            OutputSize::Original,
            &options,
            PreviewView {
                focus: Some([0.5, 0.5]),
                viewport: Some([40, 30]),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(cropped.identity.dimensions, (120, 80));
    assert_eq!(cropped.identity.crop_dimensions, (120, 80));
    assert_eq!(cropped.identity.region, Some([40, 25, 40, 30]));
    let cropped_id = service
        .composition(&Observation::After)
        .unwrap()
        .composition_id;
    assert_eq!(cropped.identity.composition_id, cropped_id);
    assert_ne!(cropped_id, composition_id, "裁框改变构图身份");

    // 适窗回执保持旧行为：无 region，带裁后尺寸与构图身份。
    let fit = service
        .preview_output_row(
            None,
            &photo,
            cropped_revision,
            OutputSize::Original,
            &options,
            PreviewView::default(),
            None,
        )
        .unwrap();
    assert_eq!(fit.identity.view, "fit");
    assert_eq!(fit.identity.region, None);
    assert_eq!(fit.identity.dimensions, (120, 80));
    assert_eq!(fit.identity.crop_dimensions, (120, 80));
    assert_eq!(fit.identity.composition_id, cropped_id);

    close(&service);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn preview_region_budget_precheck_returns_over_limit_and_keeps_review_valid() {
    let root = temp_dir("budget");
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let source = root.join("source.png");
    std::fs::write(&source, png(40, 20)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&source).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let photo = ws.current.clone().unwrap();
    service.commit().unwrap();
    let revision = service.revision().unwrap();
    let options = output_options();
    // 巨大放大输出：整幅精确求值所需 Work 超过默认上限，但 960 适窗缩放仍可生成。
    let upscale = OutputSize::Custom(ResizeSpec {
        mode: ResizeMode::LongEdge(16_384),
        allow_upscale: true,
    });
    let error = service
        .preview_output_row(
            None,
            &photo,
            revision,
            upscale,
            &options,
            PreviewView {
                region: Some([0, 0, 1200, 800]),
                ..PreviewView::default()
            },
            None,
        )
        .err()
        .expect("整幅预算超限应在求值前拒绝");
    assert!(
        matches!(error, ServiceError::BudgetOverLimit("preview_region")),
        "{error:?}"
    );
    let fit = service
        .preview_output_row(
            None,
            &photo,
            revision,
            upscale,
            &options,
            PreviewView::default(),
            None,
        )
        .unwrap();
    assert_eq!(fit.identity.view, "fit");
    assert_eq!(fit.identity.dimensions, (16_384, 8_192));
    assert_eq!((fit.pixels.width, fit.pixels.height), (960, 480));

    // 预算拒绝不影响已核实的出片清单：同规格预检仍返回有效行。
    let request = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: photo.clone(),
        activation_id: service.activation_id(),
        base_revision: revision,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: upscale,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let review = service
        .prepare_output_review(&request, &options, None)
        .unwrap();
    let json = serde_json::to_value(&review).unwrap();
    assert_eq!(json["rows"].as_array().unwrap().len(), 1);
    assert!(json["rows"][0]["reason"].is_null());
    assert_eq!(
        json["rows"][0]["dimensions"],
        serde_json::json!([16_384, 8_192])
    );

    close(&service);
    std::fs::remove_dir_all(root).unwrap();
}

//! C33 T06/T07 · 散景统一生产者在出片与预览入口的定向证据：
//! 冻结 Fit 限长边 JPEG 的发布与独立读回、形变限长边不过旧快路、
//! Region 未命中仍走共同分派。只为取证，不替代 C23 共采与 C24 放行。

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "夹具用固定小尺寸、显式像素构造与 clamp 后量化"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{PixelRegion, RenderPlan, RenderTarget};
use lumicraft_io::{
    Limits, RawAxes, ReadOnlyInput, SourceRef, VerifiedBytes, exposure_plan, inspect,
    working_with_axes,
};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::depth::{DEPTH_H, DEPTH_W, DepthProvider, RawDepth};
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::warp_analysis::{TestWarpProvider, synthetic_front_observations};
use lumicraft_service::{
    EditorService, OutputFormat, PreviewDecision, ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-c33export-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// 左半高频条纹（散景可观测），右上/右下为平坦色块（JPEG 有损判据区）。
fn fixture_png(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let img = RgbaImage::from_fn(64, 48, |x, y| {
        if x < 32 {
            let v = if x % 2 == 0 { 230u8 } else { 25u8 };
            image::Rgba([v, v, v, 255])
        } else if y < 24 {
            image::Rgba([178, 77, 46, 255])
        } else {
            image::Rgba([51, 204, 128, 255])
        }
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SyntheticDepth;

impl DepthProvider for SyntheticDepth {
    fn version(&self) -> String {
        "synthetic.depth.c33export.r1".into()
    }

    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, ServiceError> {
        let count = (DEPTH_W * DEPTH_H) as usize;
        let mut depth = vec![0.3f32; count];
        let rect = lumicraft_core::CoverageRect {
            x0: 0,
            y0: 0,
            x1: DEPTH_W,
            y1: DEPTH_H,
        };
        for y in 100..300usize {
            for x in 160..360usize {
                depth[y * DEPTH_W as usize + x] = 0.8;
            }
        }
        Ok(RawDepth {
            depth,
            valid: vec![true; count],
            width: DEPTH_W,
            height: DEPTH_H,
            rect,
            p02: 0.3,
            p98: 0.8,
        })
    }
}

#[derive(Debug)]
struct WholePerson;

impl PersonProvider for WholePerson {
    fn version(&self) -> String {
        "fixture-person-c33export".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, _max: u32) -> Result<Vec<RawCandidate>, ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        Ok(vec![RawCandidate {
            instance: 1,
            width: proxy.width,
            height: proxy.height,
            rect: lumicraft_core::CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            samples: vec![1.0; count],
            fraction: 1.0,
        }])
    }
}

fn service(root: &Path) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&root.join("workspace")).unwrap();
    let img = root.join("sample.png");
    fixture_png(&img);
    s.open_group(&[img]).unwrap();
    s.set_depth_provider_for_test(Arc::new(SyntheticDepth))
        .unwrap();
    s
}

fn confirm_lens(s: &EditorService) {
    let _req = s.request_depth().unwrap();
    s.confirm_depth(0.5, 0.5, 60, false).unwrap();
}

fn confirm_warp(s: &EditorService) {
    s.install_person_provider_for_test(Arc::new(WholePerson))
        .unwrap();
    s.set_warp_provider_for_test(Arc::new(TestWarpProvider::new(
        "fixture-warp-c33export",
        synthetic_front_observations(),
    )));
    s.request_person_candidates().unwrap();
    s.confirm_person("person-1", 0.0).unwrap();
    let detection = s.request_warp_candidates().unwrap();
    assert_eq!(detection.candidates.len(), 1, "单个形变几何候选");
    let mut controls = [0.0f64; 5];
    controls[4] = 40.0;
    s.confirm_warp(true, controls, Vec::new()).unwrap();
}

fn source_and_bytes(path: &Path) -> (SourceRef, VerifiedBytes) {
    let input = ReadOnlyInput::from_bytes(std::fs::read(path).expect("source bytes"));
    let identity = input.identity();
    let bytes = VerifiedBytes::new(input, identity).expect("verified");
    let source = inspect(&bytes, &Limits::default()).expect("inspect");
    (source, bytes)
}

/// 独立参考：同一快照与已确认深度附件，公开 API 独立编译并执行共享计划。
fn reference(plan: &RenderPlan, source: &SourceRef, bytes: &VerifiedBytes) -> lumicraft_io::Srgb8 {
    assert!(plan.snapshot.external_refs.is_empty(), "本轮不涉及外部绑定");
    let develop = plan.develop_inputs();
    let exposure = exposure_plan(source, develop.exposure_ev).expect("exposure");
    let axes = RawAxes {
        temperature_offset: develop.temperature,
        tint_offset: develop.tint,
        develop: None,
    };
    let working = working_with_axes(source, bytes, &Limits::default(), &exposure, axes)
        .expect("reference working");
    let image = lumicraft_core::execute_plan(plan, &working, u64::MAX).expect("reference execute");
    lumicraft_io::to_srgb8(&image, OutputFormat::Jpeg.alpha())
}

fn verify_jpeg(path: &Path, reference: &lumicraft_io::Srgb8) {
    let bytes = std::fs::read(path).expect("jpeg bytes");
    assert!(
        bytes.windows(11).any(|w| w == b"ICC_PROFILE"),
        "JPEG 应带可读 sRGB ICC"
    );
    let decoded = image::open(path).expect("decode jpeg").to_rgba8();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (reference.width, reference.height),
        "限长边输出尺寸应与独立参考一致"
    );
    // 右下平坦色块：有损编码按 C03-V13 的既有每通道 ≤5 口径。
    for y in (reference.height * 3 / 4)..(reference.height - 2) {
        for x in (reference.width * 3 / 4)..(reference.width - 2) {
            let i = ((y * reference.width + x) * 4) as usize;
            for channel in 0..3 {
                let got = decoded.as_raw()[i + channel];
                let want = reference.rgba[i + channel];
                assert!(
                    got.abs_diff(want) <= 5,
                    "平坦块通道 {channel} 超差: {got} vs {want}"
                );
            }
        }
    }
}

fn frozen_fit_request(service: &EditorService, target_dir: PathBuf) -> BatchExportRequest {
    let ws = service.workspace_snapshot().expect("workspace");
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().expect("current"),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Jpeg,
        size: OutputSize::Fit2048,
        target_dir,
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    }
}

/// C33 T06 · 小型限长边 JPEG 冻结票：一次生产、各带裁行、发布后独立读回。
#[test]
fn frozen_fit_lens_jpeg_publishes_and_reads_back() {
    let root = dir("frozen-jpeg");
    let s = service(&root);
    confirm_lens(&s);

    // 独立参考先于执行构造：同一快照 + 已确认深度附件，独立编译/执行共享计划。
    let snapshot = s.committed().expect("committed");
    let attachment = s
        .resolve_lens_attachment(&snapshot)
        .expect("resolve lens")
        .expect("已确认散景应有附件");
    let target = OutputSize::Fit2048.render_target();
    let plan = RenderPlan::compile_with_lens_blur(
        &snapshot,
        target,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&attachment.ops),
    )
    .expect("reference plan");
    let (source, bytes) = source_and_bytes(&root.join("sample.png"));
    let reference = reference(&plan, &source, &bytes);
    assert!(
        reference.width <= 2048 && reference.height <= 2048,
        "限长边目标不应超 2048"
    );

    // 冻结票驱动；每次尝试只允许一个共享散景生产者。
    let out_dir = root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let req = frozen_fit_request(&s, out_dir.clone());
    let BatchStart::Accepted(batch) = s.export_begin(&req).expect("begin") else {
        panic!("批项应被接纳");
    };
    lumicraft_core::lens_metrics_enable();
    lumicraft_core::lens_metrics_reset();
    let done = s.export_drive(batch.id).expect("drive");
    let m = lumicraft_core::lens_metrics_snapshot();
    lumicraft_core::lens_metrics_disable();

    let BatchItemState::Published { .. } = done.items[0].state else {
        panic!("冻结票应发布: {:?}", done.items[0].state);
    };
    assert_eq!(m.produce_calls, 1, "每次导出尝试只生产一次散景帧");
    assert_eq!(m.core_evaluations, 1, "有效核心只求值一次");
    assert_eq!(m.prefix_builds, 1, "完整 O 前缀只构造一次");
    assert!(m.uploaded_bytes > 0, "须有上传/快照见证");
    assert_eq!(m.full_recompute, 0, "冻结出片不得逐带完整重算");

    // 发布后独立读回：磁盘 JPEG 独立解码，尺寸/ICC/平坦块对齐独立参考。
    let path = std::fs::read_dir(&out_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|p| p.extension().is_some_and(|e| e == "jpg"))
        .expect("成片文件");
    verify_jpeg(&path, &reference);
    s.close_archive().unwrap();
}

/// C33 T06 · 形变限长边：warp 与 lens 同时生效时 Fit 预览先走统一散景生产者，
/// 不落 `render_warp_fit` 旧快路（旧快路不含散景核求值）。
#[test]
fn warp_lens_fit_preview_avoids_old_warp_fast_path() {
    let root = dir("warp-fit");
    let s = service(&root);
    confirm_warp(&s);
    confirm_lens(&s);

    let viewport = ViewportSignature {
        width: 40,
        height: 30,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    };
    let decision = s
        .request_preview(
            9,
            viewport,
            RenderTarget::Fit {
                width: 40,
                height: 30,
            },
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(t) | PreviewDecision::Queue(t) => t,
    };
    assert!(task.warp.is_some(), "已确认形变应随预览票");
    lumicraft_core::lens_metrics_enable();
    lumicraft_core::lens_metrics_reset();
    s.execute_preview(&task)
        .expect("形变+散景 Fit 预览必须成功");
    let m = lumicraft_core::lens_metrics_snapshot();
    lumicraft_core::lens_metrics_disable();
    assert!(
        m.core_evaluations >= 1,
        "形变限长边必须落统一生产者，不得走 render_warp_fit 旧快路"
    );
    assert_eq!(m.full_recompute, 0, "准确预览不得逐带完整重算");
}

/// C33 T06 · 形变限长边冻结出片同样先生产一次共享散景帧，不落 `render_warp_fit`。
#[test]
fn frozen_fit_warp_lens_export_uses_shared_producer() {
    let root = dir("frozen-warp");
    let s = service(&root);
    confirm_warp(&s);
    confirm_lens(&s);

    let out_dir = root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let req = frozen_fit_request(&s, out_dir.clone());
    let BatchStart::Accepted(batch) = s.export_begin(&req).expect("begin") else {
        panic!("批项应被接纳");
    };
    lumicraft_core::lens_metrics_enable();
    lumicraft_core::lens_metrics_reset();
    let done = s.export_drive(batch.id).expect("drive");
    let m = lumicraft_core::lens_metrics_snapshot();
    lumicraft_core::lens_metrics_disable();
    let BatchItemState::Published { .. } = done.items[0].state else {
        panic!("形变+散景冻结票应发布: {:?}", done.items[0].state);
    };
    assert_eq!(m.produce_calls, 1, "限长边冻结出片只生产一次散景帧");
    assert_eq!(m.core_evaluations, 1, "有效核心只求值一次");
    assert_eq!(m.prefix_builds, 1, "完整 O 前缀只构造一次");
    assert_eq!(m.full_recompute, 0, "不得直落 render_warp_fit 逐单元重算");
}

/// C33 T07 · Region 未命中改编块快路仍走共同分派：生效散景先于块快路。
#[test]
fn region_target_lens_preview_uses_shared_producer() {
    let root = dir("region");
    let s = service(&root);
    confirm_lens(&s);

    let roi = PixelRegion {
        x: 8,
        y: 6,
        width: 32,
        height: 24,
    };
    let viewport = ViewportSignature {
        width: roi.width,
        height: roi.height,
        dpr_milli: 1000,
        pan_x: roi.x.cast_signed(),
        pan_y: roi.y.cast_signed(),
    };
    let decision = s
        .request_preview(9, viewport, RenderTarget::Region(roi))
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(t) | PreviewDecision::Queue(t) => t,
    };
    lumicraft_core::lens_metrics_enable();
    lumicraft_core::lens_metrics_reset();
    s.execute_preview(&task).expect("Region+散景预览必须成功");
    let m = lumicraft_core::lens_metrics_snapshot();
    lumicraft_core::lens_metrics_disable();
    assert!(
        m.core_evaluations >= 1,
        "Region 未命中不得改编块快路绕过散景核"
    );
    assert_eq!(m.full_recompute, 0, "Region 预览不得逐带完整重算");
}

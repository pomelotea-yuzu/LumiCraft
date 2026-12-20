//! FIX03 · 旧单张与冻结票两条出片执行链的定点回归。
//!
//! 参考由同构建、同快照**独立编译并执行**共享计划得到；不拿接纳回执自比。
//! 三种形态各覆盖 PNG／JPEG：旧单张 Full、冻结 Original、冻结 Fit2048。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{RenderPlan, RenderTarget};
use lumicraft_io::{
    Limits, RawAxes, ReadOnlyInput, SourceRef, VerifiedBytes, exposure_plan, inspect,
    working_with_axes,
};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::{EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn dir(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "lumicraft-fix03-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("fixture dir");
    path
}

fn ext(format: OutputFormat) -> &'static str {
    match format {
        OutputFormat::Png => "png",
        OutputFormat::Jpeg => "jpg",
        other => panic!("旧回归只覆盖 PNG/JPEG: {other:?}"),
    }
}

/// 非对称、有平坦色块与半透明边；窄长图使 Fit 真正缩小。
#[allow(clippy::cast_possible_truncation)]
fn fixture(width: u32, height: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            if x < width / 2 {
                rgba[i] = (x * 255 / width.max(1)) as u8;
                rgba[i + 1] = (y * 255 / height.max(1)) as u8;
                rgba[i + 2] = 96;
                rgba[i + 3] = 255;
            } else if y < height / 2 {
                rgba[i..i + 4].copy_from_slice(&[178, 77, 46, 255]);
            } else {
                rgba[i..i + 4].copy_from_slice(&[51, 204, 128, 128]);
            }
        }
    }
    let image = image::RgbaImage::from_raw(width, height, rgba).expect("fixture image");
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("fixture png");
    out.into_inner()
}

fn set_contrast(service: &EditorService) {
    service
        .set_param("tone.contrast", ParamValue::F32(0.4))
        .expect("set contrast");
    service.commit().expect("commit");
}

fn open_single(shot: &Path) -> EditorService {
    let service = EditorService::new();
    service.open(shot).expect("open");
    set_contrast(&service);
    service
}

fn open_group(path: &PathBuf) -> EditorService {
    let service = EditorService::new();
    service
        .attach_archive(&path.join("workspace"))
        .expect("archive");
    service
        .open_group(std::slice::from_ref(path))
        .expect("open group");
    set_contrast(&service);
    service
}

fn source_and_bytes(path: &Path) -> (SourceRef, VerifiedBytes) {
    let input = ReadOnlyInput::from_bytes(std::fs::read(path).expect("source bytes"));
    let identity = input.identity();
    let bytes = VerifiedBytes::new(input, identity).expect("verified");
    let source = inspect(&bytes, &Limits::default()).expect("inspect");
    (source, bytes)
}

/// 独立共享参考：同一快照、同一目标，编译并执行，返回执行用过的计划身份。
fn reference(
    snapshot: &lumicraft_core::ImagingSnapshot,
    source: &SourceRef,
    bytes: &VerifiedBytes,
    target: RenderTarget,
    format: OutputFormat,
) -> (String, lumicraft_io::Srgb8) {
    let plan = RenderPlan::compile(snapshot, target).expect("reference plan");
    assert!(snapshot.external_refs.is_empty(), "本轮不涉及外部绑定");
    let develop = plan.develop_inputs();
    let exposure = exposure_plan(source, develop.exposure_ev).expect("exposure");
    let axes = RawAxes {
        temperature_offset: develop.temperature,
        tint_offset: develop.tint,
        develop: None,
    };
    let working = working_with_axes(source, bytes, &Limits::default(), &exposure, axes)
        .expect("reference working");
    let image = lumicraft_core::execute_plan(&plan, &working, u64::MAX).expect("reference execute");
    (plan.plan_id, lumicraft_io::to_srgb8(&image, format.alpha()))
}

fn verify_png(path: &Path, reference: &lumicraft_io::Srgb8) {
    let decoded = image::open(path).expect("decode png").to_rgba8();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (reference.width, reference.height)
    );
    assert_eq!(
        decoded.as_raw(),
        &reference.rgba,
        "PNG RGBA8 与独立参考逐通道一致"
    );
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
        (reference.width, reference.height)
    );
    // 右下平坦色块：有损编码按 C03-V13 的既有每通道 ≤5 口径，不套 PNG 逐像素。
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

fn run_single(shape: &Path, format: OutputFormat) -> (String, PathBuf) {
    let service = open_single(&shape.join("ramp.png"));
    let snapshot = service.committed().expect("committed");
    let out = shape.join(format!("single.{}", ext(format)));
    let start = service
        .submit_export(ExportSpec {
            snapshot,
            format,
            target: out.clone(),
            encode: None,
        })
        .expect("submit");
    let ExportStart::Accepted(task) = start else {
        panic!("单张应被接纳");
    };
    let report = service.run_export(task.id).expect("run_export");
    (report.plan_id, out)
}

fn run_frozen(shape: &PathBuf, format: OutputFormat, size: OutputSize) -> PathBuf {
    let service = open_group(shape);
    let out_dir = shape.join("out");
    std::fs::create_dir_all(&out_dir).expect("out dir");
    let ws = service.workspace_snapshot().expect("workspace");
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().expect("current"),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format,
        size,
        target_dir: out_dir.clone(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let BatchStart::Accepted(batch) = service.export_begin(&req).expect("begin") else {
        panic!("批项应被接纳");
    };
    let done = service.export_drive(batch.id).expect("drive");
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "冻结票应发布: {:?}",
        done.items[0].state
    );
    let path = std::fs::read_dir(&out_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|p| p.extension().is_some_and(|e| e == ext(format)))
        .expect("成片文件");
    service.close_archive().expect("close archive");
    path
}

#[test]
fn fix03_01_single_full_matches_independent_reference_in_both_formats() {
    let shape = dir("single");
    let shot = shape.join("ramp.png");
    std::fs::write(&shot, fixture(96, 24)).expect("png");
    let service = open_single(&shot);
    let snapshot = service.committed().expect("committed");
    let (source, bytes) = source_and_bytes(&shot);
    for format in [OutputFormat::Png, OutputFormat::Jpeg] {
        let (plan_id, path) = run_single(&shape, format);
        let (expected_plan, reference) =
            reference(&snapshot, &source, &bytes, RenderTarget::Full, format);
        assert_eq!(plan_id, expected_plan, "实际执行的计划身份应与独立参考一致");
        match format {
            OutputFormat::Png => verify_png(&path, &reference),
            OutputFormat::Jpeg => verify_jpeg(&path, &reference),
            other => panic!("旧回归只覆盖 PNG/JPEG: {other:?}"),
        }
    }
}

#[test]
fn fix03_01_frozen_original_and_fit2048_match_independent_reference() {
    for (size, width, height) in [
        (OutputSize::Original, 96u32, 24u32),
        (OutputSize::Fit2048, 2100, 1400),
    ] {
        let shape = dir(&format!("{size:?}").to_lowercase());
        let shot = shape.join("ramp.png");
        std::fs::write(&shot, fixture(width, height)).expect("png");
        let (source, bytes) = source_and_bytes(&shot);
        for format in [OutputFormat::Png, OutputFormat::Jpeg] {
            let reference_service = open_group(&shape);
            let snapshot = reference_service.committed().expect("committed");
            let (_expected_plan, reference) =
                reference(&snapshot, &source, &bytes, size.render_target(), format);
            // 同进程只允许一个接入的存档：先关掉参考服务，再让执行服务接入。
            reference_service.close_archive().expect("close archive");
            drop(reference_service);
            let path = run_frozen(&shape, format, size);
            if size == OutputSize::Fit2048 {
                assert!(
                    reference.width <= 2048 && reference.height <= 2048,
                    "Fit2048 必须实缩"
                );
            }
            match format {
                OutputFormat::Png => verify_png(&path, &reference),
                OutputFormat::Jpeg => verify_jpeg(&path, &reference),
                other => panic!("旧回归只覆盖 PNG/JPEG: {other:?}"),
            }
        }
    }
}

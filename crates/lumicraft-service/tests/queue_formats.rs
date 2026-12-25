//! V3-18 · 新格式在可继续队列中的冻结与续跑。
//!
//! 批量导出 TIFF/AVIF 后停止并重开，验证队列持久的格式串正确、续跑按原格式出片，
//! 成片容器签名与首次格式一致（审阅 R4：续跑按同一冻结规格）。
//!
//! ```text
//! cargo test -p lumicraft-service --test v318_queue_formats
//! ```

#![allow(
    clippy::manual_let_else,
    clippy::match_wildcard_for_single_variants,
    reason = "测试夹具按可读的断言式风格展开"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v318-queue-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = DynamicImage::new_rgb8(w, h);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn service(dir: &Path) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&dir.join("workspace")).unwrap();
    s.open_group(&[dir.to_path_buf()]).unwrap();
    s
}

fn request(s: &EditorService, out: &Path, format: OutputFormat) -> BatchExportRequest {
    let ws = s.workspace_snapshot().unwrap();
    let manifest = s
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: s.activation_id(),
            scope: ExportScope::All,
            intent: SEQ.fetch_add(1, Ordering::SeqCst) + 1,
        })
        .unwrap();
    let variant = s.variant_info();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: s.activation_id(),
        base_revision: s.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::All,
        format,
        size: OutputSize::Fit2048,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    }
}

fn is_tiff(path: &Path) -> bool {
    let b = std::fs::read(path).unwrap();
    b.len() > 2 && (&b[0..2] == b"II" || &b[0..2] == b"MM")
}

fn is_isobmff(path: &Path) -> bool {
    let b = std::fs::read(path).unwrap();
    b.len() > 8 && &b[4..8] == b"ftyp"
}

#[test]
fn tiff_queue_persists_format_and_recontinues() {
    let dir = temp_dir("tiff");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(dir.join("a.png"), png(32, 24)).unwrap();
    std::fs::write(dir.join("b.png"), png(24, 32)).unwrap();

    let s = service(&dir);
    let batch = match s
        .export_begin(&request(&s, &out, OutputFormat::Tiff))
        .unwrap()
    {
        BatchStart::Accepted(b) => b,
        _ => panic!("首批应被接纳"),
    };
    s.export_stop(batch.id);
    let _ = s.export_drive(batch.id).unwrap();

    let queues = s.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    assert_eq!(queues[0].format, "tiff", "TIFF 格式串必须持久化");

    s.close_archive().unwrap();
    drop(s);
    let reopened = service(&dir);
    let qid = reopened.export_unfinished().unwrap()[0].batch_id.clone();
    let new_id = reopened.export_continue(&qid).unwrap();
    let done = reopened.export_drive(new_id).unwrap();
    assert!(done.done);
    let tiffs: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("tiff"))
        .collect();
    assert_eq!(tiffs.len(), 2, "续跑应产出两张 TIFF");
    assert!(tiffs.iter().all(|p| is_tiff(p)), "每张都应是真 TIFF 容器");
}

#[test]
fn avif_queue_recontinues_with_isobmff_output() {
    let dir = temp_dir("avif");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(dir.join("a.png"), png(32, 24)).unwrap();

    let s = service(&dir);
    let batch = match s
        .export_begin(&request(&s, &out, OutputFormat::Avif))
        .unwrap()
    {
        BatchStart::Accepted(b) => b,
        _ => panic!("首批应被接纳"),
    };
    s.export_stop(batch.id);
    let _ = s.export_drive(batch.id).unwrap();
    let queues = s.export_unfinished().unwrap();
    assert_eq!(queues[0].format, "avif");

    s.close_archive().unwrap();
    drop(s);
    let reopened = service(&dir);
    let qid = reopened.export_unfinished().unwrap()[0].batch_id.clone();
    let new_id = reopened.export_continue(&qid).unwrap();
    let done = reopened.export_drive(new_id).unwrap();
    assert!(done.done);
    let avifs: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("avif"))
        .collect();
    assert_eq!(avifs.len(), 1);
    assert!(is_isobmff(&avifs[0]), "续跑成片应是 ISO BMFF 容器");
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "exercise preview, confirmation, persistence and readback in one workflow"
)]
fn confirmed_16_bit_output_resumes_with_same_pixels_and_no_duplicate_queue() {
    use lumicraft_io::{
        Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor, WatermarkCorner,
        WatermarkSpec,
    };
    use lumicraft_service::batch_export::{BatchItemState, ResizeMode, ResizeSpec};
    use lumicraft_service::export_finish::OutputOptions;
    use lumicraft_service::export_preflight::PreviewView;

    let dir = temp_dir("confirmed");
    let out = dir.join("out");
    std::fs::create_dir(&out).unwrap();
    for name in ["a.png", "b.png"] {
        let source = image::ImageBuffer::from_fn(65, 41, |x, y| {
            let stripe = u16::try_from((x % 5) * 5300 + y * 107).unwrap();
            image::Rgba([1000 + stripe, 2500 + stripe, 8000 + stripe, 28_800u16])
        });
        DynamicImage::ImageRgba16(source)
            .save(dir.join(name))
            .unwrap();
    }
    let first = service(&dir);
    let mut req = request(&first, &out, OutputFormat::Png);
    req.size = OutputSize::Custom(ResizeSpec {
        mode: ResizeMode::LongEdge(101),
        allow_upscale: true,
    });
    let output = OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Png,
            depth: ColorDepth::Sixteen,
            color: OutputColor::DisplayP3,
            background: Background::KeepAlpha,
            quality: 91,
            compression: 3,
        },
        sharpen: true,
        watermark: Some(WatermarkSpec {
            text: "A".into(),
            corner: WatermarkCorner::BottomRight,
            relative_size_permille: 160,
            opacity: 195,
        }),
    };
    let review =
        serde_json::to_value(first.prepare_output_review(&req, &output, None).unwrap()).unwrap();
    assert_eq!(
        review["rows"][0]["dimensions"],
        serde_json::json!([101, 64])
    );
    let second_id = review["rows"][1]["photoId"].as_str().unwrap();
    let preview = first
        .preview_output_row(
            req.manifest_id,
            second_id,
            req.base_revision,
            req.size,
            &output,
            PreviewView {
                clip: false,
                region: Some([78, 47, 23, 17]),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(preview.dimensions, (101, 64));

    let id = review["id"].as_u64().unwrap();
    let mut altered = req.clone();
    altered.size = OutputSize::Original;
    assert!(first.accept_output_review(&altered, id).is_err());
    let BatchStart::Accepted(batch) = first.accept_output_review(&req, id).unwrap() else {
        panic!("confirmed review must be accepted");
    };
    assert!(first.accept_output_review(&req, id).is_err());
    let queues = first.export_unfinished().unwrap();
    assert_eq!(
        queues.len(),
        1,
        "queue must be durable before starting the worker"
    );
    assert_eq!(queues[0].items[0].dimensions, Some((101, 64)));
    let queue_id = queues[0].batch_id.clone();
    first.export_stop(batch.id);
    first.export_drive(batch.id).unwrap();
    first.close_archive().unwrap();

    let reopened = service(&dir);
    let batch = reopened.export_continue(&queue_id).unwrap();
    let done = reopened.export_drive(batch).unwrap();
    assert!(
        done.items
            .iter()
            .all(|row| matches!(row.state, BatchItemState::Published { .. })),
        "{:?}",
        done.items
    );
    assert_eq!(reopened.export_unfinished().unwrap(), []);
    let output_path = out.join(review["rows"][1]["fileName"].as_str().unwrap());
    let bytes = std::fs::read(&output_path).unwrap();
    assert_eq!(bytes[24], 16, "IHDR must declare 16 bits");
    assert!(
        bytes.windows(4).any(|name| name == b"iCCP"),
        "P3 profile was lost"
    );
    let encoded = image::open(output_path).unwrap().into_rgba16();
    assert_eq!(encoded.dimensions(), (101, 64));
    assert_eq!(
        encoded.get_pixel(0, 0)[3],
        28_800,
        "alpha is linear at 16-bit precision"
    );
    assert!(
        encoded.pixels().any(|px| px[3] > 28_800),
        "watermark must add visible coverage"
    );
    for y in 0..17 {
        for x in 0..23 {
            let expected = encoded.get_pixel(x + 78, y + 47);
            let offset = ((y * 23 + x) * 4) as usize;
            for (from_preview, from_output) in preview.pixels.rgba[offset..offset + 4]
                .iter()
                .zip(expected.0)
            {
                let display_code = u8::try_from((u32::from(from_output) + 128) / 257).unwrap();
                assert!(from_preview.abs_diff(display_code) <= 1);
            }
        }
    }
}

#[test]
fn crash_child_for_durable_queue() {
    let Some(dir) = std::env::var_os("LC_V318_CRASH_QUEUE_DIR").map(PathBuf::from) else {
        return;
    };
    let service = service(&dir);
    let BatchStart::Accepted(batch) = service
        .export_begin(&request(&service, &dir.join("out"), OutputFormat::Tiff))
        .unwrap()
    else {
        panic!("queue must be accepted before the crash");
    };
    let _ = service.export_drive(batch.id);
}

#[test]
fn durable_queue_recovers_both_publish_boundaries_and_keeps_the_same_id() {
    use lumicraft_service::batch_export::BatchItemState;
    for crash in ["after_intent", "after_link_ok"] {
        let dir = temp_dir(crash);
        let out = dir.join("out");
        std::fs::create_dir(&out).unwrap();
        std::fs::write(dir.join("a.png"), png(61, 45)).unwrap();
        std::fs::write(dir.join("b.png"), png(32, 25)).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash_child_for_durable_queue"])
            .env("LC_V318_CRASH_QUEUE_DIR", &dir)
            .env("LUMICRAFT_C32_CRASH_POINT", crash)
            .status()
            .unwrap();
        assert!(!status.success());
        let first_path = out.join("a.tiff");
        let initial = std::fs::read(&first_path).ok();
        assert_eq!(initial.is_some(), crash == "after_link_ok");
        let reopened = service(&dir);
        let pending = reopened.export_unfinished().unwrap();
        assert_eq!(pending.len(), 1);
        let batch = reopened.export_continue(&pending[0].batch_id).unwrap();
        assert_eq!(
            reopened.export_unfinished().unwrap()[0].batch_id,
            pending[0].batch_id
        );
        let done = reopened.export_drive(batch).unwrap();
        assert!(
            done.items
                .iter()
                .all(|row| matches!(row.state, BatchItemState::Published { .. })),
            "{:?}",
            done.items
        );
        if let Some(initial) = initial {
            assert_eq!(std::fs::read(&first_path).unwrap(), initial);
        }
        let names: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            names.len(),
            2,
            "only the two complete files may remain: {names:?}"
        );
        reopened.close_archive().unwrap();
        assert_eq!(service(&dir).export_unfinished().unwrap(), []);
    }
}

#[test]
fn named_set_exports_manual_order_and_resumes_without_opening_the_set() {
    use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
    use lumicraft_service::batch_export::{BatchItemState, NamingSpec};
    use lumicraft_service::export_finish::OutputOptions;
    use lumicraft_service::export_preflight::NamedExportSet;

    let dir = temp_dir("named");
    let out = dir.join("out");
    std::fs::create_dir(&out).unwrap();
    for (name, dimensions) in [("a.png", (61, 45)), ("b.png", (32, 25))] {
        std::fs::write(dir.join(name), png(dimensions.0, dimensions.1)).unwrap();
    }
    let opened = service(&dir);
    let mut members = Vec::new();
    for (i, name) in ["b.png", "a.png"].into_iter().enumerate() {
        let path = dir.join(name).canonicalize().unwrap();
        let data = lumicraft_io::ReadOnlyInput::from_bytes(std::fs::read(&path).unwrap());
        members.push(serde_json::json!({
            "memberId": format!("set-member-{i}"),
            "path": path,
            "displayName": name,
            "sha256": data.identity().as_hex(),
        }));
    }
    let receipt = opened
        .create_photo_set(
            "Manual order",
            &lumicraft_service::archive::PhotoSetLayout::default(),
            &members,
        )
        .unwrap();
    let named: NamedExportSet = serde_json::from_value(receipt).unwrap();
    let mut req = request(&opened, &out, OutputFormat::Png);
    req.naming = Some(NamingSpec::Sequence {
        prefix: "set-".into(),
        suffix: String::new(),
        start: 1,
        digits: 2,
    });
    let output = OutputOptions {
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
    };
    let plan = serde_json::to_value(
        opened
            .prepare_output_review(&req, &output, Some(&named))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(plan["rows"][0]["name"], "b.png");
    assert_eq!(plan["rows"][0]["fileName"], "set-01.png");
    assert_eq!(plan["rows"][1]["dimensions"], serde_json::json!([61, 45]));
    let BatchStart::Accepted(batch) = opened
        .accept_output_review(&req, plan["id"].as_u64().unwrap())
        .unwrap()
    else {
        panic!("named set must be accepted");
    };
    let queue = opened.export_unfinished().unwrap().remove(0);
    opened.export_stop(batch.id);
    opened.export_drive(batch.id).unwrap();
    opened.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&dir.join("workspace")).unwrap();
    let batch = reopened.export_continue(&queue.batch_id).unwrap();
    assert!(
        reopened
            .export_drive(batch)
            .unwrap()
            .items
            .iter()
            .all(|row| matches!(row.state, BatchItemState::Published { .. }))
    );
    assert_eq!(
        image::image_dimensions(out.join("set-01.png")).unwrap(),
        (32, 25)
    );
    assert_eq!(
        image::image_dimensions(out.join("set-02.png")).unwrap(),
        (61, 45)
    );
}

//! BR01-03：试用像素与冻结 Fit2048 出片的定向断言。
//! 只补受本次编译／执行接缝影响的路径，不重跑 C10/C11 的全矩阵。

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat};
use lumicraft_core::RenderTarget;
use lumicraft_service::{
    EditorService, OutputFormat, ParamValue, PreviewDecision, PreviewEvent, ViewportSignature,
    batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize},
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-br01-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ramp_png(w: u32, h: u32) -> Vec<u8> {
    let mut image = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            image.put_pixel(
                x,
                y,
                image::Rgba([(x % 251) as u8, (y % 229) as u8, ((x + y) % 241) as u8, 255]),
            );
        }
    }
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn group(dir: &PathBuf, bytes: &[u8]) -> EditorService {
    std::fs::write(dir.join("sample.png"), bytes).unwrap();
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(dir)).unwrap();
    service
}

fn capture(service: &EditorService, seq: u64, target: RenderTarget) -> lumicraft_io::Srgb8 {
    let viewport = ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    };
    let task = match service.request_preview(seq, viewport, target).unwrap() {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).unwrap();
    let done = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
    );
    frame.pixels
}

#[test]
fn trial_frame_equals_candidate_pixels_without_touching_confirmed() {
    let bytes = ramp_png(64, 48);
    let a_dir = temp_dir("trial-a");
    let b_dir = temp_dir("trial-b");
    let a = group(&a_dir, &bytes);
    let b = group(&b_dir, &bytes);

    // A 保存一个非中性预设，然后把确认值退回中性；B 直接提交同一带值结果作独立参考。
    a.set_param("tone.contrast", ParamValue::F32(0.6)).unwrap();
    a.commit().unwrap();
    let preset = a
        .save_preset("强对比", &["tone.contrast".into()], None, None)
        .unwrap();
    a.set_param("tone.contrast", ParamValue::F32(0.0)).unwrap();
    a.commit().unwrap();
    b.set_param("tone.contrast", ParamValue::F32(0.6)).unwrap();
    b.commit().unwrap();

    let baseline = capture(&a, 1, RenderTarget::Full);
    let candidate = capture(&b, 1, RenderTarget::Full);
    assert_ne!(baseline.rgba, candidate.rgba, "参考确实非中性");

    let revision = a.revision().unwrap();
    let ack = a.trial_begin(1, &preset.id, &[], None, None, None).unwrap();
    let trial = capture(&a, 2, RenderTarget::Full);
    assert_eq!(trial.rgba, candidate.rgba, "试用帧必须等于候选参考像素");
    assert_eq!(a.revision().unwrap(), revision, "试用不改修订");
    assert_eq!(
        a.document()
            .unwrap()
            .global
            .f32(&lumicraft_core::ParamKey::new(
                lumicraft_core::Domain::Tone,
                "contrast"
            )),
        0.0,
        "确认值未被试用偷改"
    );
    a.trial_cancel(ack.intent, None, None).ok();
}

#[test]
fn frozen_fit2048_png_is_the_accepted_snapshot_not_a_later_draft() {
    let dir = temp_dir("fit-source");
    let out = temp_dir("fit-out");
    let service = group(&dir, &ramp_png(2100, 1400));
    service
        .set_param("tone.contrast", ParamValue::F32(0.45))
        .unwrap();
    service.commit().unwrap();
    let target = RenderTarget::Fit {
        width: 2048,
        height: 2048,
    };
    let accepted = capture(&service, 1, target);
    assert_eq!(
        (accepted.width, accepted.height),
        (2048, 1365),
        "Fit 必须真的缩小"
    );

    let ws = service.workspace_snapshot().unwrap();
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Fit2048,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let BatchStart::Accepted(batch) = service.export_begin(&req).unwrap() else {
        panic!("导出应被接纳");
    };
    // 接纳后改稿并确认：冻结票必须仍按旧快照出片。
    service
        .set_param("tone.contrast", ParamValue::F32(-0.7))
        .unwrap();
    service.commit().unwrap();
    let done = service.export_drive(batch.id).unwrap();
    assert!(done.items.iter().all(|i| matches!(
        i.state,
        lumicraft_service::batch_export::BatchItemState::Published { .. }
    )));
    let path = std::fs::read_dir(&out)
        .unwrap()
        .flatten()
        .find(|e| e.path().extension().is_some_and(|x| x == "png"))
        .expect("PNG 成片")
        .path();
    let decoded = image::open(&path).unwrap().to_rgba8();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (accepted.width, accepted.height)
    );
    let raw = decoded.as_raw();
    assert_eq!(raw.len(), accepted.rgba.len());
    let mut max = 0u32;
    let mut mismatches = 0u64;
    for (a, b) in raw.iter().zip(accepted.rgba.iter()) {
        let diff = u32::from(*a).abs_diff(u32::from(*b));
        if diff > 0 {
            mismatches += 1;
            max = max.max(diff);
        }
    }
    eprintln!(
        "frozen snapshot diff mismatches={mismatches}/{} max={max}",
        raw.len()
    );
    assert!(max <= 1, "独立读回必须等于接纳快照（max={max}）");
    assert!(
        mismatches * 1000 <= raw.len() as u64,
        "差异字节应少于千分之一（{mismatches}/{}）",
        raw.len()
    );
}

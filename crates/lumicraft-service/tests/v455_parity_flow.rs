//! V4-5.5/3.4 · GPU 预览、确认帧、导出回读、撤销重做与重开持久化对照。
#![cfg(target_os = "macos")]
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "端到端对照沿一条合成透明边缘样片走完整编辑/确认/导出/撤销/重开流程"
)]

use lumicraft_core::local::{LocalRegion, RegionGeometry};
use lumicraft_core::{CurveChannel, CurvePoint, GradientEnd, ParamValue, RenderTarget, ToneCurve};
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, PreviewFrame,
    ViewportSignature,
};
use std::path::PathBuf;
use std::time::Duration;

fn workdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v455-parity-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn transparent_fixture(path: &std::path::Path) {
    let width = 64u32;
    let height = 48u32;
    let mut img = image::RgbaImage::new(width, height);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let edge = x == 0 || y == 0 || x + 1 == width || y + 1 == height;
        let fx = x as f32 / width as f32;
        let fy = y as f32 / height as f32;
        let r = (20.0 + 210.0 * fx) as u8;
        let g = (30.0 + 180.0 * fy) as u8;
        let b = (80.0 + 120.0 * (1.0 - fx)) as u8;
        *px = if edge {
            image::Rgba([0, 0, 0, 0])
        } else {
            image::Rgba([r, g, b, 255])
        };
    }
    img.save(path).unwrap();
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn preview(service: &EditorService, seq: u64, intent: Option<u64>) -> PreviewFrame {
    let decision = service
        .request_preview_observed_scoped(
            seq,
            viewport(),
            RenderTarget::Fit {
                width: 64,
                height: 48,
            },
            Observation::After,
            intent,
        )
        .expect("preview decision");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let outcome = service.execute_preview(&task);
    let completion = match outcome {
        Ok(frame) => service.complete_preview(task.token, Ok(frame)),
        Err(error) => service.complete_preview(task.token, Err(error)),
    };
    completion
        .events
        .into_iter()
        .find_map(|event| match event {
            PreviewEvent::FrameAccepted(frame) => Some(frame),
            _ => None,
        })
        .expect("frame accepted")
}

fn max_diff(a: &[u8], b: &[u8]) -> (u32, u64) {
    assert_eq!(a.len(), b.len());
    let mut max = 0u32;
    let mut changed = 0u64;
    for (x, y) in a.iter().zip(b.iter()) {
        let diff = u32::from(*x).abs_diff(u32::from(*y));
        if diff > 0 {
            changed += 1;
            max = max.max(diff);
        }
    }
    (max, changed)
}

fn edits() -> Vec<EditPatch> {
    vec![
        EditPatch::Global {
            key: "exposure.ev".into(),
            value: ParamValue::F32(0.4),
        },
        EditPatch::Global {
            key: "tone.contrast".into(),
            value: ParamValue::F32(0.25),
        },
        EditPatch::Curve {
            channel: CurveChannel::Rgb,
            curve: Some(ToneCurve {
                interpolation: lumicraft_core::CurveInterpolation::default(),
                points: vec![
                    CurvePoint { x: 0, y: 0 },
                    CurvePoint { x: 2048, y: 2400 },
                    CurvePoint { x: 4096, y: 4096 },
                ],
            }),
        },
        EditPatch::LocalRegion(LocalRegion {
            id: 1,
            enabled: true,
            geometry: RegionGeometry::Linear {
                start: GradientEnd { x: 4.0, y: 4.0 },
                end: GradientEnd { x: 48.0, y: 38.0 },
            },
            params: {
                let mut params = lumicraft_core::ParamSet::new();
                let spec = lumicraft_core::spec_for_str("tone.shadows").unwrap();
                params
                    .insert(
                        &spec.key,
                        ParamValue::F32(0.4),
                        lumicraft_core::SourceKind::Ordinary,
                    )
                    .unwrap();
                params
            },
        }),
    ]
}

#[test]
fn gpu_preview_confirm_export_undo_redo_and_reopen_match() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let dir = workdir("flow");
    let source = dir.join("edge-alpha.png");
    transparent_fixture(&source);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let base = preview(&service, 1, None);
    let base_pixels = base.pixels.rgba.clone();
    assert!(
        base_pixels.as_chunks::<4>().0.iter().any(|px| px[3] == 0),
        "透明边缘须保留 alpha"
    );

    let token = service.begin_gesture_intent(1).unwrap();
    service.draft_apply_intent(token, 1, 1, &edits()).unwrap();
    let candidate = preview(&service, 2, Some(1));
    assert_ne!(candidate.pixels.rgba, base_pixels, "候选帧应呈现编辑效果");
    let settlement = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(settlement.status, "confirmed");
    let final_frame = preview(&service, 3, None);
    let (candidate_max, _) = max_diff(&candidate.pixels.rgba, &final_frame.pixels.rgba);
    eprintln!("candidate vs final max={candidate_max}");
    assert!(
        candidate_max <= 12,
        "候选与确认帧仅允许缩放/步骤次序差（max={candidate_max}）"
    );
    assert_ne!(final_frame.pixels.rgba, base_pixels);
    assert!(
        final_frame
            .pixels
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] == 0),
        "编辑与送显须保留透明边缘"
    );

    let exported = service.export_preview(true).unwrap();
    let (export_max, export_changed) = max_diff(&exported.rgba, &final_frame.pixels.rgba);
    eprintln!(
        "final vs export max={export_max} changed={export_changed}/{}",
        exported.rgba.len()
    );
    assert!(
        export_max <= 2,
        "确认帧与导出回读应一致（max={export_max}）"
    );

    let edited_revision = service.revision().unwrap();
    service.undo().unwrap();
    let undo_revision = service.revision().unwrap();
    assert_eq!(undo_revision, edited_revision + 1, "撤销作为新修订发布");
    let undone = preview(&service, 4, None);
    let (undo_max, _) = max_diff(&undone.pixels.rgba, &base_pixels);
    assert!(undo_max <= 2, "撤销回到基线（max={undo_max}）");
    service.redo().unwrap();
    let redo_revision = service.revision().unwrap();
    assert_eq!(redo_revision, undo_revision + 1, "重做作为新修订发布");
    let redone = preview(&service, 5, None);
    let (redo_max, _) = max_diff(&redone.pixels.rgba, &final_frame.pixels.rgba);
    assert!(redo_max <= 2, "重做恢复确认帧（max={redo_max}）");

    let _ = service.flush_saves(Duration::from_secs(3));
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&dir.join("workspace")).unwrap();
    reopened.open_group(std::slice::from_ref(&source)).unwrap();
    let exposure = lumicraft_core::spec_for_str("exposure.ev").unwrap();
    assert!(
        (reopened.document().unwrap().global.f32(&exposure.key) - 0.4).abs() < 1e-6,
        "重开后确认参数与修订保留"
    );
    assert_eq!(reopened.revision().unwrap(), redo_revision);
    let reopened_frame = preview(&reopened, 6, None);
    let (reopen_max, _) = max_diff(&reopened_frame.pixels.rgba, &final_frame.pixels.rgba);
    assert!(
        reopen_max <= 2,
        "重开后预览与确认帧一致（max={reopen_max}）"
    );
    let reopened_export = reopened.export_preview(true).unwrap();
    let (reopen_export_max, _) = max_diff(&reopened_export.rgba, &final_frame.pixels.rgba);
    assert!(
        reopen_export_max <= 2,
        "重开后导出回读一致（max={reopen_export_max}）"
    );
    let _ = std::fs::remove_dir_all(dir);
}

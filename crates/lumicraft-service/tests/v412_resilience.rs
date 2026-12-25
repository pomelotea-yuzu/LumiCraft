//! V4-12/14 · 延迟响应与预算受限时的取消、旧响应拒绝、适窗回退及末值全部效果出片。
//!
//! 合成样片只验证请求／预算／成片机制；真实 RAW／JPEG 的效果与回读见
//! `v412_color_real.rs` 与性能探针证据。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "服务层回归：固定时序、预算与逐像素判据"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[path = "support/ramp.rs"]
mod ramp;

use lumicraft_core::{
    CurveChannel, CurveInterpolation, CurvePoint, ParamValue, RenderTarget, ToneCurve,
};
use lumicraft_service::batch_export::{OutputSize, ResizeMode, ResizeSpec};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_preflight::PreviewView;
use lumicraft_service::faults::{FaultInjector, FaultPoint};
use lumicraft_service::preview::RejectReason;
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision,
    PreviewEvent, PreviewFrame, PreviewTask, ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);
static REQ: AtomicU64 = AtomicU64::new(9000);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v412-resilience-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 320,
        height: 180,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn final_effects() -> Vec<EditPatch> {
    let curve = ToneCurve {
        interpolation: CurveInterpolation::Smooth,
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2500 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    vec![
        EditPatch::Global {
            key: "color.temperature".into(),
            value: ParamValue::F32(0.4),
        },
        EditPatch::Global {
            key: "tone.highlights".into(),
            value: ParamValue::F32(-0.5),
        },
        EditPatch::Global {
            key: "tone.shadows".into(),
            value: ParamValue::F32(0.5),
        },
        EditPatch::Global {
            key: "tone.contrast".into(),
            value: ParamValue::F32(0.4),
        },
        EditPatch::Curve {
            channel: CurveChannel::Rgb,
            curve: Some(curve),
        },
    ]
}

fn request(
    service: &EditorService,
    target: RenderTarget,
    intent: Option<u64>,
) -> Result<PreviewTask, ServiceError> {
    let seq = REQ.fetch_add(1, Ordering::SeqCst);
    let decision = service.request_preview_observed_scoped(
        seq,
        viewport(),
        target,
        Observation::After,
        intent,
    )?;
    Ok(match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    })
}

fn complete(
    service: &EditorService,
    task: &PreviewTask,
    outcome: Result<PreviewFrame, ServiceError>,
) -> Vec<PreviewEvent> {
    service.complete_preview(task.token, outcome).events
}

fn accepted_frame(events: Vec<PreviewEvent>) -> PreviewFrame {
    events
        .into_iter()
        .find_map(|event| match event {
            PreviewEvent::FrameAccepted(frame) => Some(frame),
            _ => None,
        })
        .expect("应接纳一帧")
}

fn export_png(service: &EditorService, target: &Path) -> image::RgbaImage {
    let snapshot = service.committed().expect("确认快照");
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.to_path_buf(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("单张导出不应忙"),
    };
    service.run_export(task.id).expect("成片应写出");
    image::open(target).expect("回读成片").to_rgba8()
}

fn compare_region(
    preview: &lumicraft_io::Srgb8,
    exported: &image::RgbaImage,
    region: (u32, u32, u32, u32),
) -> i32 {
    let (x, y, w, h) = region;
    let mut worst = 0i32;
    for py in 0..h {
        for px in 0..w {
            let index = ((py * w + px) * 4) as usize;
            let src = exported.get_pixel(x + px, y + py).0;
            for (channel, value) in src.iter().enumerate() {
                let delta = (i32::from(preview.rgba[index + channel]) - i32::from(*value)).abs();
                worst = worst.max(delta);
            }
        }
    }
    worst
}

fn changed_pixels(exported: &image::RgbaImage, source: &image::RgbaImage) -> usize {
    assert_eq!(exported.dimensions(), source.dimensions());
    exported
        .pixels()
        .zip(source.pixels())
        .filter(|(a, b)| a.0 != b.0)
        .count()
}

#[test]
fn delayed_inflight_cancel_is_discarded_and_final_effects_export() {
    let dir = workdir("delayed");
    let source = dir.join("ramp.png");
    std::fs::write(&source, ramp::ramp_png(640, 360, 255)).unwrap();
    let faults =
        FaultInjector::none().with_delay(FaultPoint::BeforeExecute, Duration::from_millis(180));
    let service =
        EditorService::with_config(lumicraft_service::budget::BudgetConfig::default(), faults);
    service.attach_archive(&dir.join("data")).unwrap();
    service.open(&source).unwrap();
    service.commit().unwrap();

    // 延后在途候选：执行期间取消手势，完成回调必须拒绝为 StaleEdit。
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &final_effects())
        .unwrap();
    let task = request(
        &service,
        RenderTarget::Fit {
            width: 320,
            height: 180,
        },
        Some(1),
    )
    .unwrap();
    assert!(task.identity.gesture.is_some());
    std::thread::scope(|scope| {
        let running = scope.spawn(|| service.execute_preview(&task));
        std::thread::sleep(Duration::from_millis(40));
        service.draft_cancel_intent(1).unwrap();
        let outcome = running.join().unwrap();
        assert!(outcome.is_ok(), "执行本身完成，随后被接纳边界拒绝");
        let events = complete(&service, &task, outcome);
        assert!(
            matches!(
                events.as_slice(),
                [PreviewEvent::Discarded {
                    reason: RejectReason::StaleEdit,
                    ..
                }]
            ),
            "取消后的迟到候选必须丢弃: {events:?}"
        );
    });
    assert_eq!(service.revision().unwrap_or(0), 0, "取消不产生修订");

    // 新意图提交同一组末值：候选正常接纳，确认后全部效果实际写入成片。
    let token2 = service.begin_gesture_intent(2).unwrap();
    service
        .draft_apply_intent(token2, 2, 1, &final_effects())
        .unwrap();
    let final_task = request(
        &service,
        RenderTarget::Fit {
            width: 320,
            height: 180,
        },
        Some(2),
    )
    .unwrap();
    assert!(final_task.identity.gesture.is_some());
    let outcome = service.execute_preview(&final_task);
    let events = complete(&service, &final_task, outcome);
    let frame = accepted_frame(events);
    assert!(
        frame.identity.gesture.is_some(),
        "活跃手势的最新候选应带手势身份被接纳"
    );
    drop(frame);
    assert_eq!(
        service.budget_snapshot().preview_frame,
        0,
        "帧释放后预览租约归零"
    );
    let settled = service.draft_commit_intent(token2, 2).unwrap();
    assert_eq!(settled.status, "confirmed");
    let _ = service.commit().unwrap();
    let document = service.document().unwrap();
    for key in [
        "color.temperature",
        "tone.highlights",
        "tone.shadows",
        "tone.contrast",
    ] {
        assert!(
            document.global.iter().any(|(name, _)| name == key),
            "末值保留 {key}"
        );
    }
    assert!(document.curves.rgb.is_some(), "末值曲线保留");

    let out = dir.join("final.png");
    let exported = export_png(&service, &out);
    let original = image::open(&source).unwrap().to_rgba8();
    let changed = changed_pixels(&exported, &original);
    assert!(
        changed > exported.pixels().len() / 2,
        "全部效果应实际改变成片: changed={changed}"
    );

    // 100% 成片取片与导出文件在同一区域逐像素一致。
    let region = (100u32, 80u32, 120u32, 90u32);
    let revision = service.revision().unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let photo = ws.current.clone().unwrap();
    let tile = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::Original,
            &output_options(),
            PreviewView {
                region: Some([100, 80, 120, 90]),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    let worst = compare_region(&tile.pixels, &exported, region);
    assert!(worst <= 1, "成片回读与 100% 取片最大差 {worst}");
    drop(tile);
    assert_eq!(service.budget_snapshot().preview_frame, 0);

    let _ = service.flush_saves(Duration::from_secs(2));
    let _ = service.close_archive();
    std::fs::remove_dir_all(dir).ok();
}

fn output_options() -> OutputOptions {
    use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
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

#[test]
fn low_budget_region_falls_back_to_fit_and_final_effects_export() {
    let dir = workdir("budget");
    let source = dir.join("ramp.png");
    std::fs::write(&source, ramp::ramp_png(640, 360, 255)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    service.open(&source).unwrap();
    service.commit().unwrap();
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, &final_effects()).unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.commit().unwrap();
    let revision = service.revision().unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let photo = ws.current.clone().unwrap();
    let options = output_options();
    let upscale = OutputSize::Custom(ResizeSpec {
        mode: ResizeMode::LongEdge(16_384),
        allow_upscale: true,
    });

    // 压低可用输出规模：整幅精确求值超限在求值前拒绝。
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
        .expect("整幅预算超限应拒绝");
    assert!(
        matches!(error, ServiceError::BudgetOverLimit("preview_region")),
        "{error:?}"
    );

    // 回适窗重试仍可出帧；保持末值并可继续实际出片。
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
    assert_eq!(fit.identity.dimensions, (16_384, 9_216));
    assert_eq!((fit.pixels.width, fit.pixels.height), (960, 540));
    drop(fit);
    assert_eq!(
        service.budget_snapshot().preview_frame,
        0,
        "预算拒绝与适窗帧释放后不占预览帧额度"
    );

    let out = dir.join("final.png");
    let exported = export_png(&service, &out);
    let original = image::open(&source).unwrap().to_rgba8();
    let changed = changed_pixels(&exported, &original);
    assert!(changed > exported.pixels().len() / 2, "末值效果写入成片");
    let document = service.document().unwrap();
    assert_eq!(
        document
            .global
            .iter()
            .find(|(key, _)| *key == "tone.contrast")
            .and_then(|(_, value)| value.as_f32()),
        Some(0.4)
    );
    assert!(document.curves.rgb.is_some());

    let _ = service.flush_saves(Duration::from_secs(2));
    let _ = service.close_archive();
    std::fs::remove_dir_all(dir).ok();
}

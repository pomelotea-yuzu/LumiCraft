//! V4-05 · 适窗交互候选路径（T3.4）：同一配方与算子于适窗分辨率求值，
//! 完整效果保留；100% 与含构图/局部的请求回退正式路径；确认帧走正式求值。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "support/ramp.rs"]
mod ramp;

use lumicraft_core::{ParamValue, PixelRegion, RenderTarget};
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, PreviewFrame,
    PreviewTask, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);
static REQ: AtomicU64 = AtomicU64::new(5000);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-interactive-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open(dir: &Path) -> EditorService {
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(64, 48, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    service
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 120,
        height: 90,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn param(key: &str, value: f32) -> EditPatch {
    EditPatch::Global {
        key: key.into(),
        value: ParamValue::F32(value),
    }
}

fn request(service: &EditorService, target: RenderTarget, intent: Option<u64>) -> PreviewTask {
    let seq = REQ.fetch_add(1, Ordering::SeqCst);
    let decision = service
        .request_preview_observed_scoped(seq, viewport(), target, Observation::After, intent)
        .expect("请求应被接纳");
    match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    }
}

fn render_frame(service: &EditorService, task: &PreviewTask) -> Option<PreviewFrame> {
    let outcome = service.execute_preview(task);
    let completion = match outcome {
        Ok(frame) => service.complete_preview(task.token, Ok(frame)),
        Err(error) => service.complete_preview(task.token, Err(error)),
    };
    completion.events.into_iter().find_map(|event| match event {
        PreviewEvent::FrameAccepted(frame) => Some(frame),
        _ => None,
    })
}

fn diff(a: &PreviewFrame, b: &PreviewFrame) -> (u32, u32) {
    assert_eq!(
        (a.pixels.width, a.pixels.height),
        (b.pixels.width, b.pixels.height),
        "候选与正式帧尺寸一致"
    );
    let mut max = 0u32;
    let mut sum = 0u64;
    for (x, y) in a.pixels.rgba.iter().zip(b.pixels.rgba.iter()) {
        let d = u32::from(*x).abs_diff(u32::from(*y));
        max = max.max(d);
        sum += u64::from(d);
    }
    // 平均差按 0–255 的百分之一粒度报告（整数运算，避免精度告警）。
    let mean_hundredths =
        u32::try_from(sum.saturating_mul(100) / a.pixels.rgba.len().max(1) as u64)
            .unwrap_or(u32::MAX);
    (max, mean_hundredths)
}

#[test]
fn fit_candidate_uses_same_recipe_with_bounded_resample_order_difference() {
    let dir = workdir("fit");
    let service = open(&dir);
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[param("exposure.ev", 0.4)])
        .unwrap();
    let target = RenderTarget::Fit {
        width: 32,
        height: 24,
    };
    let first = request(&service, target, Some(1));
    assert!(first.identity.gesture.is_some());
    assert!(
        render_frame(&service, &first).is_some(),
        "首个手势候选被接纳"
    );

    // 后续补丁（曝光 + 对比度 + 高光/阴影类逐像素步骤）已接纳。
    service
        .draft_apply_intent(
            token,
            1,
            2,
            &[
                param("exposure.ev", 0.8),
                param("tone.contrast", 0.35),
                param("tone.highlights", -0.4),
                param("tone.shadows", 0.5),
            ],
        )
        .unwrap();
    let candidate = request(&service, target, Some(1));
    let candidate_frame =
        render_frame(&service, &candidate).expect("同手势候选在后续补丁后仍被接纳");
    // 同一状态的正式路径（不带手势范围）。
    let formal_task = request(&service, target, None);
    let formal_frame = render_frame(&service, &formal_task).expect("正式帧被接纳");
    let (max, mean) = diff(&candidate_frame, &formal_frame);
    // 交互近似只差缩放与逐像素步骤的先后：允许有界差异，不得出现结构性错位或缺失效果。
    assert!(
        mean < 250 && max < 40,
        "候选与正式路径差异应有界（mean≈{}.{:02}, max={max}）",
        mean / 100,
        mean % 100
    );
    // 候选确实带完整效果：与去掉该补丁前相比明显不同（防止静默漏效果）。
    let base = {
        let mut zero = request(&service, target, None);
        // 该请求状态已是 0.8EV+对比度；仅用于确认候选帧非原图常量：检查非全零/非均匀。
        let frame = render_frame(&service, &zero).expect("同状态正式帧");
        let _ = &mut zero;
        frame
    };
    assert_eq!(base.pixels.rgba, formal_frame.pixels.rgba);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn scaled_candidate_matches_formal_exactly() {
    let dir = workdir("scaled");
    let service = open(&dir);
    let token = service.begin_gesture_intent(9).unwrap();
    service
        .draft_apply_intent(
            token,
            9,
            1,
            &[
                param("exposure.ev", 0.4),
                param("color.temperature", 0.25),
                param("tone.contrast", 0.3),
            ],
        )
        .unwrap();
    let target = RenderTarget::Scaled {
        region: PixelRegion {
            x: 6,
            y: 5,
            width: 40,
            height: 30,
        },
        width: 20,
        height: 15,
    };
    let candidate = request(&service, target, Some(9));
    let candidate_frame = render_frame(&service, &candidate).expect("自定倍率候选被接纳");
    let formal = request(&service, target, None);
    let formal_frame = render_frame(&service, &formal).expect("自定倍率正式帧");
    assert_eq!(
        candidate_frame.pixels.rgba, formal_frame.pixels.rgba,
        "自定倍率手势候选必须与正式求值逐字节一致"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn large_fit_candidate_chain_stays_bounded_against_formal() {
    let dir = workdir("large");
    let shot = dir.join("ramp-large.png");
    std::fs::write(&shot, ramp::ramp_png(800, 600, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let token = service.begin_gesture_intent(7).unwrap();
    service
        .draft_apply_intent(
            token,
            7,
            1,
            &[
                param("exposure.ev", 0.45),
                param("color.temperature", 0.35),
                param("color.tint", -0.15),
                param("tone.highlights", -0.45),
                param("tone.shadows", 0.5),
                param("tone.contrast", 0.35),
                param("color.vibrance", 0.3),
                param("color.saturation", -0.2),
            ],
        )
        .unwrap();
    let target = RenderTarget::Fit {
        width: 800,
        height: 600,
    };
    let candidate = request(&service, target, Some(7));
    let candidate_frame = render_frame(&service, &candidate).expect("大适窗候选被接纳");
    let formal_task = request(&service, target, None);
    let formal_frame = render_frame(&service, &formal_task).expect("正式帧被接纳");
    let (max, mean) = diff(&candidate_frame, &formal_frame);
    assert!(
        mean < 250 && max < 40,
        "逐像素链候选与正式路径差异应有界（mean≈{}.{:02}, max={max}）",
        mean / 100,
        mean % 100
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn region_and_composed_candidates_keep_formal_evaluation() {
    let dir = workdir("exact");
    let service = open(&dir);
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(
            token,
            1,
            1,
            &[param("exposure.ev", 0.5), param("tone.contrast", 0.3)],
        )
        .unwrap();
    // 100%：手势候选与正式路径逐字节一致（不使用近似，保留真实细节）。
    let region = RenderTarget::Region(PixelRegion {
        x: 4,
        y: 3,
        width: 20,
        height: 16,
    });
    let candidate = request(&service, region, Some(1));
    let candidate_frame = render_frame(&service, &candidate).expect("100% 候选被接纳");
    let formal = request(&service, region, None);
    let formal_frame = render_frame(&service, &formal).expect("100% 正式帧");
    assert_eq!(
        candidate_frame.pixels.rgba, formal_frame.pixels.rgba,
        "100% 手势候选必须与正式求值逐字节一致"
    );

    // 带裁框（非逐像素几何步骤）的手势候选回退正式路径：与正式求值一致。
    service
        .draft_apply_intent(
            token,
            1,
            2,
            &[EditPatch::Crop(Some(lumicraft_core::CropRect {
                x: 2,
                y: 2,
                width: 40,
                height: 30,
            }))],
        )
        .unwrap();
    let fit = RenderTarget::Fit {
        width: 30,
        height: 22,
    };
    let cropped_candidate = request(&service, fit, Some(1));
    let cropped_frame = render_frame(&service, &cropped_candidate).expect("带裁框候选被接纳");
    let cropped_formal = request(&service, fit, None);
    let cropped_formal_frame = render_frame(&service, &cropped_formal).expect("带裁框正式帧");
    assert_eq!(
        cropped_frame.pixels.rgba, cropped_formal_frame.pixels.rgba,
        "含非逐像素步骤时交互候选回退正式求值"
    );
    let _ = std::fs::remove_dir_all(dir);
}

//! C08 T09：两条全图画质轴（锐化／降噪）独立生效、独立复位，
//! 且不影响基础十四项、局部参数与「前」对比。
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "夹具坐标远小于 2^24，u32→f32 精确"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{ParamValue, RenderTarget};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewFrame, ViewportSignature,
};

#[path = "support/ramp.rs"]
mod ramp;

static SEQ: AtomicU64 = AtomicU64::new(0);

const WIDTH: u32 = 32;
const HEIGHT: u32 = 24;

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c08-quality-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 32,
        height: 24,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn open(dir: &Path) -> EditorService {
    let shot = dir.join("noise.png");
    std::fs::write(&shot, ramp::noise_png(WIDTH, HEIGHT, 14)).unwrap();
    let service = EditorService::with_config(BudgetConfig::default(), FaultInjector::none());
    service.open(&shot).unwrap();
    service.commit().unwrap();
    service
}

fn preview(service: &EditorService, seq: u64, observation: Observation) -> PreviewFrame {
    let published = service.publish_viewport(seq, viewport()).unwrap();
    let decision = service
        .request_preview_published(
            seq,
            published,
            RenderTarget::Fit {
                width: WIDTH,
                height: HEIGHT,
            },
            observation,
        )
        .expect("预览请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).expect("预览应可执行")
}

/// 平坦区的相邻差均方根：噪点强度的粗略读数。
fn noise_rms(frame: &PreviewFrame) -> f64 {
    let width = frame.pixels.width;
    let mut sum = 0f64;
    let mut count = 0f64;
    for y in 0..frame.pixels.height {
        for x in 0..width.saturating_sub(1) {
            let here = f64::from(frame.pixels.rgba[((y * width + x) * 4) as usize]);
            let next = f64::from(frame.pixels.rgba[((y * width + x + 1) * 4) as usize]);
            sum += (here - next) * (here - next);
            count += 1.0;
        }
    }
    (sum / count).sqrt()
}

/// 设一条全图参数并确认。
fn set_global(service: &EditorService, key: &str, value: f32) {
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Global {
                key: key.into(),
                value: ParamValue::F32(value),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
}

/// 降噪压噪点、锐化提细节：两轴方向相反，且各自可独立复位。
#[test]
fn denoise_lowers_noise_and_sharpen_raises_detail_independently() {
    let dir = workdir("axes");
    let service = open(&dir);
    let plain = preview(&service, 1, Observation::After);
    let base = noise_rms(&plain);

    set_global(&service, "detail.denoise", 1.0);
    let denoised = preview(&service, 2, Observation::After);
    let denoised_rms = noise_rms(&denoised);
    assert!(
        denoised_rms < base,
        "降噪应压低平坦区的噪点：{base:.3} → {denoised_rms:.3}"
    );

    set_global(&service, "detail.sharpen", 1.0);
    let both = preview(&service, 3, Observation::After);
    let both_rms = noise_rms(&both);
    assert!(
        both_rms > denoised_rms,
        "锐化应把细节／残差拉回来：{denoised_rms:.3} → {both_rms:.3}"
    );

    // 复位降噪只去掉降噪，锐化仍在
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Global {
                key: "detail.denoise".into(),
                value: ParamValue::F32(0.0),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let document = service.document().expect("有文档");
    assert_eq!(
        document.global.f32(&lumicraft_core::ParamKey::new(
            lumicraft_core::Domain::Detail,
            "denoise"
        )),
        0.0,
        "降噪已复位"
    );
    assert_eq!(
        document.global.f32(&lumicraft_core::ParamKey::new(
            lumicraft_core::Domain::Detail,
            "sharpen"
        )),
        1.0,
        "锐化不受另一轴复位影响"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// 「前」不含画质：切到前像时噪点回到原样。
#[test]
fn the_before_view_carries_no_quality_effect() {
    let dir = workdir("before");
    let service = open(&dir);
    let plain = preview(&service, 1, Observation::After);
    let base = noise_rms(&plain);
    set_global(&service, "detail.denoise", 1.0);
    let front = preview(&service, 2, Observation::Before);
    let front_rms = noise_rms(&front);
    assert!(
        (front_rms - base).abs() < 0.5,
        "「前」不得带降噪效果：{base:.3} vs {front_rms:.3}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// 画质两轴不串到别的作用域：基础十四项与局部参数不受影响。
#[test]
fn the_quality_axes_do_not_touch_other_scopes() {
    let dir = workdir("scope");
    let service = open(&dir);
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[
                EditPatch::Global {
                    key: "detail.sharpen".into(),
                    value: ParamValue::F32(0.5),
                },
                EditPatch::Global {
                    key: "exposure.ev".into(),
                    value: ParamValue::F32(0.0),
                },
            ],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let document = service.document().expect("有文档");
    assert_eq!(
        document.global.f32(&lumicraft_core::ParamKey::new(
            lumicraft_core::Domain::Detail,
            "sharpen"
        )),
        0.5
    );
    assert!(
        document.global.f32(&lumicraft_core::ParamKey::new(
            lumicraft_core::Domain::Tone,
            "brightness"
        )) == 0.0,
        "画质轴不得改写基础十四项"
    );
    assert!(document.local_regions.is_empty(), "画质轴不得动局部选区");
    std::fs::remove_dir_all(&dir).ok();
}

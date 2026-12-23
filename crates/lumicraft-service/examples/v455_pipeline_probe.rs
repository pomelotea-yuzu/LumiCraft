//! V4-5.5 · 1.1/1.3 成像链路探针：在正式 `EditorService` 上按效果层与取景测单帧执行耗时。
//!
//! 对真实 NEF / JPEG / 大 RAW 依次叠加 L0（仅曝光）、L2（基础光色+RGB 曲线）、
//! L3（+局部渐变）、L4（+降噪/锐化/清晰度/纹理/去雾 重算子组合），每种组合分别测
//! 适窗、100%、自定倍率（L4 另加 100% 远角未缓存区域）的「手势候选」与「正式帧」耗时；
//! L4 另测改重算子自身参数（detail.sharpen）。记录渲染阶段、是否接纳与输出尺寸。
//!
//! 运行：
//!   cargo run -p lumicraft-service --release --example v455_pipeline_probe -- <out.jsonl>
//!   V455_PROBE_SOURCES=<path1>:<path2> 可覆盖样片列表。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used
)]

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use lumicraft_core::{
    CurveChannel, CurvePoint, GradientEnd, LocalRegion, ParamValue, PixelRegion, RenderTarget,
    ToneCurve,
};
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, ViewportSignature,
};
use serde_json::json;

const FIT_W: u32 = 1626;
const FIT_H: u32 = 1084;
// 与 V4-05 交付窗口 1280×800 点 @2x 的适窗画布同口径。
fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: FIT_W,
        height: FIT_H,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

struct Probe<'a> {
    service: &'a EditorService,
    seq: u64,
    intent: u64,
    out: &'a mut BufWriter<File>,
}

impl Probe<'_> {
    fn render(
        &mut self,
        target: RenderTarget,
        intent: Option<u64>,
    ) -> (u64, bool, u32, u32, Option<String>) {
        let seq = self.seq;
        self.seq += 1;
        let decision = self
            .service
            .request_preview_observed_scoped(seq, viewport(), target, Observation::After, intent)
            .expect("预览请求应被接纳");
        let task = match decision {
            PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
        };
        let start = Instant::now();
        let outcome = self.service.execute_preview(&task);
        let us = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
        match outcome {
            Ok(frame) => {
                let (w, h) = (frame.pixels.width, frame.pixels.height);
                let completion = self.service.complete_preview(task.token, Ok(frame));
                let accepted = completion
                    .events
                    .iter()
                    .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)));
                (us, accepted, w, h, None)
            }
            Err(error) => {
                let message = format!("{error}");
                let _ = self.service.complete_preview(task.token, Err(error));
                (us, false, 0, 0, Some(message))
            }
        }
    }

    fn emit(&mut self, row: &serde_json::Value) {
        writeln!(self.out, "{row}").expect("写探针记录");
    }
}

fn targets(effective: (u32, u32)) -> Vec<(&'static str, RenderTarget)> {
    let (ew, eh) = effective;
    let region = PixelRegion {
        x: (ew.saturating_sub(FIT_W)) / 2,
        y: (eh.saturating_sub(FIT_H)) / 2,
        width: FIT_W.min(ew),
        height: FIT_H.min(eh),
    };
    let far = PixelRegion {
        x: ew.saturating_sub(FIT_W),
        y: eh.saturating_sub(FIT_H),
        width: FIT_W.min(ew),
        height: FIT_H.min(eh),
    };
    let scaled_region = PixelRegion {
        x: (ew.saturating_sub(1084)) / 2,
        y: (eh.saturating_sub(723)) / 2,
        width: 1084.min(ew),
        height: 723.min(eh),
    };
    vec![
        (
            "fit",
            RenderTarget::Fit {
                width: FIT_W,
                height: FIT_H,
            },
        ),
        ("full100", RenderTarget::Region(region)),
        ("full100_far", RenderTarget::Region(far)),
        (
            "custom150",
            RenderTarget::Scaled {
                region: scaled_region,
                width: FIT_W,
                height: FIT_H,
            },
        ),
    ]
}

fn quick() -> bool {
    std::env::var("V455_PROBE_QUICK").as_deref() == Ok("1")
}

fn measure_formal(probe: &mut Probe<'_>, phase: &str, mode: &str, target: RenderTarget) {
    // 预热一帧（建会话 / 首次底图），测量 4 帧正式求值取中位。
    let (warm_us, ok, w, h, err) = probe.render(target, None);
    probe.emit(
        &json!({"phase": phase, "mode": mode, "path": "formal", "step": 0,
        "kind": "warmup", "render_us": warm_us, "accepted": ok, "w": w, "h": h, "error": err}),
    );
    let formal_steps = if quick() { 1 } else { 4 };
    for step in 1..=formal_steps {
        let (us, ok, w, h, err) = probe.render(target, None);
        probe.emit(
            &json!({"phase": phase, "mode": mode, "path": "formal", "step": step,
            "render_us": us, "accepted": ok, "w": w, "h": h, "error": err}),
        );
    }
}

fn measure_gesture(
    probe: &mut Probe<'_>,
    phase: &str,
    mode: &str,
    target: RenderTarget,
    key: &str,
    base: f32,
    delta: f32,
) {
    let intent = probe.intent;
    probe.intent += 1;
    let token = probe
        .service
        .begin_gesture_intent(intent)
        .expect("登记手势");
    let gesture_steps = if quick() { 2 } else { 6 };
    for step in 1..=gesture_steps {
        let value = base + delta * step as f32;
        probe
            .service
            .draft_apply_intent(
                token,
                intent,
                step,
                &[EditPatch::Global {
                    key: key.into(),
                    value: ParamValue::F32(value),
                }],
            )
            .expect("手势补丁应被接纳");
        let (us, ok, w, h, err) = probe.render(target, Some(intent));
        probe.emit(
            &json!({"phase": phase, "mode": mode, "path": "gesture", "patch": key,
            "step": step, "render_us": us, "accepted": ok, "w": w, "h": h, "error": err}),
        );
    }
    probe.service.draft_cancel_intent(intent).expect("取消手势");
    // 撤销到登记前的曝光/重参数值（cancel 已恢复），无需额外提交。
}

fn set_params(service: &EditorService, pairs: &[(&str, f32)]) {
    for (key, value) in pairs {
        service
            .set_param(key, ParamValue::F32(*value))
            .unwrap_or_else(|error| panic!("参数 {key} 应被接纳: {error}"));
    }
    service.commit().expect("提交参数");
}

fn apply_patch(service: &EditorService, patch: EditPatch) {
    let token = service.begin_gesture().expect("登记手势");
    service.draft_apply(token, &[patch]).expect("补丁应被接纳");
    service.draft_commit(token).expect("提交手势");
}

fn probe_source(path: &Path, out: &mut BufWriter<File>) {
    let service = EditorService::new();
    let info = service.open(path).expect("打开样片");
    let effective = info.effective_size;
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    writeln!(
        out,
        "{}",
        json!({"event": "source", "name": name, "effective": [effective.0, effective.1]})
    )
    .expect("写样本身份");
    let mut probe = Probe {
        service: &service,
        seq: 1,
        intent: 1000,
        out,
    };
    let all_targets = targets(effective);
    let main_targets: Vec<_> = all_targets
        .iter()
        .filter(|(mode, _)| *mode != "full100_far")
        .map(|(mode, target)| (*mode, *target))
        .collect();

    // L0：仅曝光。
    set_params(&service, &[("exposure.ev", 1.0)]);
    for (mode, target) in &main_targets {
        measure_formal(&mut probe, "L0", mode, *target);
        measure_gesture(&mut probe, "L0", mode, *target, "exposure.ev", 0.17, 0.03);
    }

    // L2：基础光色 + RGB 曲线（适窗白名单仍含曲线，但 GPU 链只覆盖基础光色）。
    set_params(
        &service,
        &[
            ("color.temperature", 0.4),
            ("color.tint", -0.2),
            ("tone.highlights", -0.5),
            ("tone.shadows", 0.5),
            ("tone.contrast", 0.3),
        ],
    );
    apply_patch(
        &service,
        EditPatch::Curve {
            channel: CurveChannel::Rgb,
            curve: Some(ToneCurve {
                points: vec![
                    CurvePoint { x: 0, y: 0 },
                    CurvePoint { x: 2048, y: 2400 },
                    CurvePoint { x: 4096, y: 4096 },
                ],
            }),
        },
    );
    for (mode, target) in &main_targets {
        measure_formal(&mut probe, "L2", mode, *target);
        measure_gesture(&mut probe, "L2", mode, *target, "exposure.ev", 0.17, 0.03);
    }

    // L3：再叠加局部渐变（计划含局部调整，交互候选整条回退正式路径）。
    apply_patch(
        &service,
        EditPatch::LocalRegion(LocalRegion::linear(
            1,
            GradientEnd {
                x: effective.0 as f32 * 0.3,
                y: effective.1 as f32 * 0.3,
            },
            GradientEnd {
                x: effective.0 as f32 * 0.6,
                y: effective.1 as f32 * 0.6,
            },
            -0.6,
        )),
    );
    for (mode, target) in &main_targets {
        measure_formal(&mut probe, "L3", mode, *target);
        measure_gesture(&mut probe, "L3", mode, *target, "exposure.ev", 0.17, 0.03);
    }

    // L4：再叠加邻域重算子（降噪/锐化/清晰度/纹理/去雾），100% 增加远角未缓存区域。
    set_params(
        &service,
        &[
            ("detail.denoise", 0.35),
            ("detail.sharpen", 0.4),
            ("detail.clarity", 0.3),
            ("detail.texture", 0.25),
            ("detail.dehaze", 0.2),
        ],
    );
    for (mode, target) in &all_targets {
        measure_formal(&mut probe, "L4", mode, *target);
        measure_gesture(&mut probe, "L4", mode, *target, "exposure.ev", 0.17, 0.03);
    }
    // 改重算子自身参数（锐化 0.4→0.52）。
    for (mode, target) in &main_targets {
        measure_gesture(&mut probe, "L4", mode, *target, "detail.sharpen", 0.4, 0.02);
    }
}

fn main() {
    let out_path = std::env::args().nth(1).map_or_else(
        || {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../artifacts/v4-5.5-verification/baseline/pipeline-probe.jsonl")
        },
        PathBuf::from,
    );
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).expect("证据目录可建");
    }
    let file = File::create(&out_path).expect("探针输出可写");
    let mut out = BufWriter::new(file);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sources: Vec<PathBuf> = match std::env::var("V455_PROBE_SOURCES") {
        Ok(list) if !list.is_empty() => list.split(':').map(PathBuf::from).collect(),
        _ => vec![
            root.join("artifacts/v4-05-verification/fixtures/_DSC3073.NEF"),
            root.join("artifacts/v4-05-verification/fixtures/DSC_0055.JPG"),
        ],
    };
    for source in &sources {
        assert!(source.exists(), "缺少样片 {}", source.display());
        probe_source(source, &mut out);
    }
    out.flush().expect("刷出记录");
    println!("wrote {}", out_path.display());
}

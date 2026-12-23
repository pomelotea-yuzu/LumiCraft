// 诊断程序：计时与序号转换是刻意的窄化，不影响成像质量判据。
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

//! C03-V21/V22 自动化复跑（不依赖 GUI 点击权限）。
//!
//! 用生产服务 `EditorService` 跑真实样片完整序列：打开 → 改参 → 快照 →
//! 适窗／100% 预览 → 二进制帧编解码 → 导出 PNG/JPEG → 用 `image` 独立重开核对；
//! 再做冷开／暖请求／重叠采样与预算收紧恢复，逐条写 JSONL。
//!
//! dialog 的原生选择动作需真人一次；本程序覆盖其后的全部生产链路，证据落到
//! artifacts/c03-verification/。不是"诊断二进制跑通"：每帧都过协议与状态机。

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use lumicraft_core::{ParamValue, PixelRegion, RenderTarget};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::frame;
use lumicraft_service::preview::PreviewTask;
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, OutputFormat, PreviewDecision, PreviewEvent,
    ViewportSignature,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

struct Log {
    file: File,
}

impl Log {
    fn new(path: &Path) -> Self {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .expect("证据日志可写");
        Self { file }
    }

    fn emit(&mut self, event: &str, fields: &Value) {
        let mut row = json!({"event": event, "ts": stamp()});
        if let (Some(obj), Some(extra)) = (row.as_object_mut(), fields.as_object()) {
            for (k, v) in extra {
                obj.insert(k.clone(), v.clone());
            }
        }
        writeln!(self.file, "{row}").expect("写证据");
        let _ = self.file.flush();
    }
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 640,
        height: 480,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn start(service: &EditorService, seq: u64, target: RenderTarget) -> PreviewTask {
    match service
        .request_preview(seq, viewport(), target)
        .expect("预览请求")
    {
        PreviewDecision::Start(task) => task,
        PreviewDecision::Queue(_) => panic!("串行复跑不该排队"),
    }
}

/// 跑一帧完整链路：执行 → 二进制编码 → 解码校验 → 状态机接纳。
fn frame_roundtrip(service: &EditorService, task: &PreviewTask) -> (u32, u32, u64) {
    let frame_data = service.execute_preview(task).expect("执行预览");
    let meta = frame::FrameMeta {
        version: frame::FRAME_VERSION,
        source_id: frame_data.identity.source_id.clone(),
        view_generation: frame_data.identity.view_generation,
        viewport: frame_data.identity.viewport,
        edit_generation: frame_data.identity.edit_generation,
        seq: frame_data.seq,
        plan_id: frame_data.plan_id.clone(),
        width: frame_data.pixels.width,
        height: frame_data.pixels.height,
        color_space: "srgb".to_string(),
        accepted: true,
        render_us: 0,
        composition: lumicraft_service::CompositionWire::neutral((2, 2), 0),
        kind: lumicraft_service::FRAME_KIND_COMPOSITE.to_string(),
        activation: 0,
        revision: 0,
        has_layer_transform: false,
        display_generation: 0,
        histogram: None,
        gesture_intent: None,
        gesture_patch_seq: None,
    };
    let bytes = frame::encode(&meta, &frame_data.pixels.rgba).expect("编码帧");
    let decoded = frame::decode(&bytes).expect("解码帧");
    assert_eq!(decoded.rgba.len(), frame_data.pixels.rgba.len());
    let done = service.complete_preview(task.token, Ok(frame_data));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_))),
        "帧必须被状态机接纳"
    );
    (decoded.meta.width, decoded.meta.height, bytes.len() as u64)
}

fn open_and_commit(service: &EditorService, path: &Path, log: &mut Log, tag: &str) -> (u32, u32) {
    let t = Instant::now();
    let info = service
        .open(path)
        .unwrap_or_else(|e| panic!("打开 {tag}: {e}"));
    let open_ms = u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX);
    let _ = service.commit().expect("快照");
    log.emit(
        "open",
        &json!({
            "kind": tag, "kindLabel": format!("{:?}", info.source_kind),
            "source": info.source_id, "w": info.effective_size.0, "h": info.effective_size.1,
            "ms": open_ms,
        }),
    );
    info.effective_size
}

fn percentile(mut xs: Vec<u64>, p: f64) -> u64 {
    if xs.is_empty() {
        return 0;
    }
    xs.sort_unstable();
    xs[((xs.len() - 1) as f64 * p) as usize]
}

fn sha256_file(path: &Path) -> String {
    let mut bytes = Vec::new();
    File::open(path)
        .expect("成片可读")
        .read_to_end(&mut bytes)
        .expect("读成片");
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for b in &digest {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[allow(clippy::too_many_lines)]
fn main() {
    let base = root();
    let raw = base.join("datasets/raw-samples/_DSC3505.NEF");
    let ordinary = base.join("artifacts/c03-fixtures/o_canonical.png");
    let export_dir = base.join("artifacts/c03-verification/export");
    let _ = std::fs::create_dir_all(&export_dir);
    let mut log = Log::new(&base.join("artifacts/c03-verification/v21-v22-autotest.jsonl"));

    log.emit(
        "session",
        &json!({
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "raw": raw.exists(), "ordinary": ordinary.exists(),
            "note": "dialog 选择由真人一次；其后生产链路自动化",
        }),
    );
    assert!(raw.exists(), "RAW 样片缺失");
    assert!(
        ordinary.exists(),
        "普通样片缺失，请先跑 gen_c03_fixtures.py"
    );

    // ---- V21：真实 RAW + 普通图的完整生产链路 ----
    for (idx, (path, tag)) in [(&raw, "raw"), (&ordinary, "ordinary")]
        .into_iter()
        .enumerate()
    {
        let service = EditorService::new();
        let size = open_and_commit(&service, path, &mut log, tag);

        let fit = start(
            &service,
            1,
            RenderTarget::Fit {
                width: 640,
                height: 480,
            },
        );
        let (w, h, bytes) = frame_roundtrip(&service, &fit);
        log.emit(
            "preview",
            &json!({"kind": tag, "mode": "fit", "w": w, "h": h, "bytes": bytes}),
        );

        service.set_view_generation(2);
        let rw = size.0.min(320);
        let rh = size.1.min(240);
        let region = start(
            &service,
            2,
            RenderTarget::Region(PixelRegion {
                x: 0,
                y: 0,
                width: rw,
                height: rh,
            }),
        );
        let (w, h, _) = frame_roundtrip(&service, &region);
        assert_eq!((w, h), (rw, rh), "100% 裁片必须是请求尺寸");
        log.emit(
            "preview",
            &json!({"kind": tag, "mode": "region100", "w": w, "h": h}),
        );

        service
            .set_param("exposure.ev", ParamValue::F32(1.0))
            .expect("曝光写草稿");
        let snap = service.commit().expect("改参后快照");
        service.set_view_generation(3);
        let changed = start(
            &service,
            3,
            RenderTarget::Fit {
                width: 640,
                height: 480,
            },
        );
        let _ = frame_roundtrip(&service, &changed);
        log.emit(
            "param",
            &json!({"kind": tag, "ev": 1.0, "imagingId": snap.imaging_id()}),
        );

        for (fmt, ext) in [("png", "png"), ("jpeg", "jpg")] {
            let name = format!("v21-{tag}-{idx}-{fmt}");
            let spec = ExportSpec {
                snapshot: snap.clone(),
                format: if fmt == "png" {
                    OutputFormat::Png
                } else {
                    OutputFormat::Jpeg
                },
                target: export_dir.join(format!("{name}.{ext}")),
                encode: None,
            };
            let task = match service.submit_export(spec).expect("提交导出") {
                ExportStart::Accepted(t) => t,
                ExportStart::Busy => panic!("串行导出不该忙"),
            };
            let result = service.run_export(task.id).expect("导出执行");
            // 独立重开成片：尺寸与源一致。
            let reopened = image::open(&result.published)
                .unwrap_or_else(|e| panic!("重开成片 {}: {e}", result.published.display()))
                .to_rgba8();
            assert_eq!(
                (reopened.width(), reopened.height()),
                size,
                "成片尺寸必须等于源有效尺寸"
            );
            log.emit("export", &json!({
                "kind": tag, "format": fmt, "task": task.id,
                "bytes": result.bytes, "reopenW": reopened.width(), "reopenH": reopened.height(),
            }));
            log.emit(
                "hash",
                &json!({
                    "kind": tag, "format": fmt, "sha256": sha256_file(&result.published),
                }),
            );
        }
    }

    // ---- V22：冷开／暖请求／重叠／预算 ----
    // 采样用真 RAW：小夹具的时间全是 0ms，没有统计价值。
    // 边界：cold 是进程内新建 EditorService（工作图缓存空），**不是重启应用**，
    // 不宣称清了系统磁盘缓存；真 cold 与 WebContent 内存仍需 Release GUI 采样。
    log.emit(
        "sampling_scope",
        &json!({
            "source": "raw",
            "cold": "进程内新服务实例、工作图缓存空；不等于重启应用",
            "clock": "Rust Instant，同进程可比；不含 WebContent 绘制与屏幕呈现",
        }),
    );
    let mut cold_ms = Vec::new();
    for round in 0..5 {
        let service = EditorService::new();
        let t = Instant::now();
        open_and_commit(&service, &raw, &mut log, "cold");
        cold_ms.push(t.elapsed().as_millis() as u64);
        let t_frame = Instant::now();
        let task = start(
            &service,
            1,
            RenderTarget::Fit {
                width: 640,
                height: 480,
            },
        );
        let _ = frame_roundtrip(&service, &task);
        log.emit(
            "cold",
            &json!({
                "round": round, "openMs": cold_ms[round as usize],
                "firstFrameMs": u64::try_from(t_frame.elapsed().as_millis()).unwrap_or(u64::MAX),
            }),
        );
    }
    log.emit(
        "cold_stats",
        &json!({
            "n": cold_ms.len(),
            "p50Ms": percentile(cold_ms.clone(), 0.5),
            "p95Ms": percentile(cold_ms.clone(), 0.95),
            "maxMs": percentile(cold_ms.clone(), 1.0),
        }),
    );

    let warm = EditorService::new();
    open_and_commit(&warm, &raw, &mut log, "warm");
    let mut warm_ms = Vec::new();
    for seq in 1..=20 {
        if seq % 5 == 0 {
            warm.set_param("exposure.ev", ParamValue::F32((seq as f32) / 10.0))
                .expect("暖改参");
            let _ = warm.commit().expect("暖快照");
            warm.set_view_generation(seq);
        }
        let t = Instant::now();
        let task = start(
            &warm,
            seq,
            RenderTarget::Fit {
                width: 640,
                height: 480,
            },
        );
        let _ = frame_roundtrip(&warm, &task);
        warm_ms.push(t.elapsed().as_millis() as u64);
    }
    let cache = warm.cache_stats();
    log.emit(
        "warm",
        &json!({
            "source": "raw", "n": warm_ms.len(),
            "p50Ms": percentile(warm_ms.clone(), 0.5),
            "p95Ms": percentile(warm_ms.clone(), 0.95),
            "maxMs": percentile(warm_ms.clone(), 1.0),
            "cacheHits": cache.hits, "cacheMisses": cache.misses, "cacheEvictions": cache.evictions,
        }),
    );
    // 恢复默认预算后同一张 RAW 必须重新可用。
    let restored = EditorService::new();
    let restored_size = open_and_commit(&restored, &raw, &mut log, "budget-restored");
    assert_eq!(restored_size, (5568, 3712));
    log.emit("budget", &json!({"mode": "restored", "ok": true}));

    for round in 0..3 {
        let service = EditorService::new();
        open_and_commit(&service, &raw, &mut log, "overlap");
        let snap = service.commit().expect("重叠快照");
        let name = format!("v22-overlap-{round}");
        let task = match service
            .submit_export(ExportSpec {
                snapshot: snap,
                format: OutputFormat::Png,
                target: export_dir.join(format!("{name}.png")),
                encode: None,
            })
            .expect("重叠提交")
        {
            ExportStart::Accepted(t) => t,
            ExportStart::Busy => panic!("首个导出不该忙"),
        };
        // 导出在途（尚未 run_export）时改草稿并提交新快照：旧任务仍按冻结值执行。
        service
            .set_param("exposure.ev", ParamValue::F32(0.25 * (round as f32 + 1.0)))
            .expect("重叠改参");
        let _ = service.commit().expect("重叠新快照");
        let pv = start(
            &service,
            100 + round,
            RenderTarget::Fit {
                width: 640,
                height: 480,
            },
        );
        let _ = frame_roundtrip(&service, &pv);
        let result = service.run_export(task.id).expect("重叠导出仍成功");
        assert!(result.published.exists(), "旧任务成片应发布");
        log.emit(
            "overlap",
            &json!({"round": round, "task": task.id, "published": true}),
        );
    }

    // 预算收紧：源字节上限小于夹具 → 明确拒绝，不是静默降级。
    let tight = EditorService::with_config(
        BudgetConfig {
            max_source_bytes: 16,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    let denied = tight.open(&ordinary).unwrap_err().stable_code();
    log.emit("budget", &json!({"mode": "tight", "denied": denied}));
    assert!(denied.contains("budget"), "收紧预算必须明确拒绝");

    println!(
        "V21/V22 自动化完成：证据 {}",
        base.join("artifacts/c03-verification/v21-v22-autotest.jsonl")
            .display()
    );
}

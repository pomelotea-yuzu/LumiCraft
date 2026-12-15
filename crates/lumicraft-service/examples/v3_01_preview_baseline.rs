//! V3-01 T01 · 曝光连续预览的改造前／后可复现基准探针。
//!
//! 复刻 `docs/research/2026-12-15-preview-latency.md` 的方法：用正式 `EditorService`
//! 打开真实 JPEG（DSC_0055.JPG，5568×3712）与对应 RAW（DSC_0055.NEF），在适窗视口下
//! 连续改变全局曝光，每帧走 set_param → commit → request_preview → execute_preview →
//! complete_preview，单独计时 `execute_preview`（与调研同一测量终点：从调用到 sRGB 像素，
//! 不含 IPC 封包／传输／画布绘制／屏幕显示）。同时读工作图缓存统计，核对"每改一次 EV
//! 就击穿缓存"的根因；再对同一 EV 连续重绘，核对命中缓存的收益。
//!
//! 运行：
//!   cargo run -p lumicraft-service --release --example v3_01_preview_baseline
//! 证据落 `artifacts/v3-01-verification/preview-baseline.jsonl`。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::default_constructed_unit_structs,
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used
)]

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use lumicraft_core::{ParamValue, RenderTarget};
use lumicraft_service::{EditorService, PreviewDecision, PreviewEvent, ViewportSignature};
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn stamp_ms() -> u128 {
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
            std::fs::create_dir_all(parent).expect("证据目录可建");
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
        let mut row = json!({"event": event, "ts_ms": stamp_ms()});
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
    // 1920×1280 物理像素视口，适窗输出约 853×1280（与调研同一视口条件）
    ViewportSignature {
        width: 1920,
        height: 1280,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn percentile(mut xs: Vec<u64>, p: f64) -> u64 {
    if xs.is_empty() {
        return 0;
    }
    xs.sort_unstable();
    xs[((xs.len() - 1) as f64 * p) as usize]
}

fn median(xs: &[u64]) -> u64 {
    percentile(xs.to_vec(), 0.5)
}

/// 跑一帧：改 EV → 提交 → 请求 → 单独计时执行 → 接纳。返回 (耗时 us, 缓存命中数差值, 命中率差)。
fn frame(service: &EditorService, seq: u64, ev: f32) -> (u64, u64, u64) {
    let (us, hits, misses, _) = frame_pixels(service, seq, ev);
    (us, hits, misses)
}

/// 同 frame，但额外返回该帧的 RGBA 字节，供路径等价性对照。
fn frame_pixels(service: &EditorService, seq: u64, ev: f32) -> (u64, u64, u64, Vec<u8>) {
    service
        .set_param("exposure.ev", ParamValue::F32(ev))
        .expect("曝光写草稿");
    let _ = service.commit().expect("提交快照");
    let before = service.cache_stats();
    let task = match service
        .request_preview(
            seq,
            viewport(),
            RenderTarget::Fit {
                width: 853,
                height: 1280,
            },
        )
        .expect("请求预览")
    {
        PreviewDecision::Start(task) => task,
        PreviewDecision::Queue(_) => panic!("串行探针不该排队"),
    };
    let started = Instant::now();
    let result = service.execute_preview(&task);
    let us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    let after = service.cache_stats();
    let frame = result.expect("执行预览");
    let rgba = frame.pixels.rgba.clone();
    let done = service.complete_preview(task.token, Ok(frame));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_))),
        "帧必须被接纳"
    );
    (
        us,
        after.hits.wrapping_sub(before.hits),
        after.misses.wrapping_sub(before.misses),
        rgba,
    )
}

fn run_series(log: &mut Log, path: &Path, tag: &str) {
    let service = EditorService::new();
    let info = service
        .open(path)
        .unwrap_or_else(|e| panic!("打开 {tag}: {e}"));
    let _ = service.commit().expect("初始快照");
    log.emit(
        "open",
        &json!({
            "kind": tag,
            "w": info.effective_size.0,
            "h": info.effective_size.1,
        }),
    );

    // 预热两帧（复刻调研 -0.65/-0.55），不计入统计
    frame(&service, 1, -0.65);
    frame(&service, 2, -0.55);

    // 连续改 EV：每帧都是新 develop_key，预期工作图缓存 0 命中
    let evs = [-0.45_f32, -0.35, -0.25, -0.15, 0.10, 0.20, 0.30, 0.40, 0.50];
    let mut times = Vec::new();
    let mut hit_notes = Vec::new();
    for (i, ev) in evs.iter().enumerate() {
        let seq = 10 + i as u64;
        let (us, hits, misses) = frame(&service, seq, *ev);
        times.push(us);
        hit_notes.push((hits, misses));
        log.emit(
            "ev_frame",
            &json!({
                "kind": tag, "seq": seq, "ev": ev,
                "renderUs": us, "workHits": hits, "workMisses": misses,
            }),
        );
    }
    let total_hits: u64 = hit_notes.iter().map(|(h, _)| *h).sum();
    log.emit(
        "ev_summary",
        &json!({
            "kind": tag,
            "frames": times.len(),
            "medianUs": median(&times),
            "p95Us": percentile(times.clone(), 0.95),
            "minUs": *times.iter().min().unwrap_or(&0),
            "maxUs": *times.iter().max().unwrap_or(&0),
            "workHitsTotal": total_hits,
            "sampleEvs": evs,
        }),
    );

    // 对照：固定同一 EV 连续重绘两帧，第二帧应命中工作图缓存
    frame(&service, 100, 0.30);
    let (us2, hits2, misses2) = frame(&service, 101, 0.30);
    log.emit(
        "same_ev_redraw",
        &json!({
            "kind": tag, "renderUs": us2,
            "workHits": hits2, "workMisses": misses2,
            "note": "固定 EV 重绘应命中缓存",
        }),
    );
}

/// 路径等价性：fresh service 纯解码渲某 EV vs 先建底图再派生同一 EV，逐字节比对。
fn check_equivalence(log: &mut Log, path: &Path, tag: &str, target_ev: f32) {
    // A：全新服务，直接渲 target_ev——必走解码路径（无底图、无 develop 命中）。
    let a = EditorService::new();
    a.open(path).unwrap_or_else(|e| panic!("A 打开 {tag}: {e}"));
    let _ = a.commit().expect("A 快照");
    let (_, _, _, rgba_a) = frame_pixels(&a, 1, target_ev);

    // B：另一服务先用不同 EV 建底图，再渲 target_ev——走底图派生路径。
    let b = EditorService::new();
    b.open(path).unwrap_or_else(|e| panic!("B 打开 {tag}: {e}"));
    let _ = b.commit().expect("B 快照");
    frame(&b, 1, target_ev - 1.2); // 建立底图并派生另一个 EV
    let (_, _, _, rgba_b) = frame_pixels(&b, 2, target_ev);

    let equal = rgba_a == rgba_b;
    let diff_bytes = if equal {
        0
    } else {
        rgba_a
            .iter()
            .zip(rgba_b.iter())
            .filter(|(x, y)| x != y)
            .count()
    };
    log.emit(
        "path_equivalence",
        &json!({
            "kind": tag, "ev": target_ev,
            "bytesA": rgba_a.len(), "bytesB": rgba_b.len(),
            "byteIdentical": equal, "diffBytes": diff_bytes,
        }),
    );
    assert_eq!(rgba_a.len(), rgba_b.len(), "{tag} 两路径尺寸必须一致");
    assert!(
        equal,
        "{tag} 底图派生与纯解码输出必须逐字节一致，差异 {diff_bytes} 字节"
    );
}

/// 带下游调整的等价性：白平衡/对比度在显影之后执行，底图派生只加曝光增益，
/// 不应影响这些算子。fresh 服务纯解码 vs 先建底图派生，逐字节比对。
fn check_equivalence_with_adjustments(log: &mut Log, path: &Path, tag: &str, target_ev: f32) {
    let render = |service: &EditorService, seq: u64, ev: f32| -> Vec<u8> {
        service
            .set_param("exposure.ev", ParamValue::F32(ev))
            .expect("EV");
        let _ = service.commit().expect("快照");
        let task = match service
            .request_preview(
                seq,
                viewport(),
                RenderTarget::Fit {
                    width: 853,
                    height: 1280,
                },
            )
            .expect("请求预览")
        {
            PreviewDecision::Start(task) => task,
            PreviewDecision::Queue(_) => panic!("串行探针不该排队"),
        };
        let frame = service.execute_preview(&task).expect("执行预览");
        let rgba = frame.pixels.rgba.clone();
        let _ = service.complete_preview(task.token, Ok(frame));
        rgba
    };
    let with_params = |service: &EditorService| {
        service
            .set_param("color.temperature", ParamValue::F32(0.35))
            .expect("色温");
        service
            .set_param("color.tint", ParamValue::F32(-0.2))
            .expect("色调");
        service
            .set_param("tone.contrast", ParamValue::F32(0.25))
            .expect("对比度");
    };

    let a = EditorService::new();
    a.open(path).unwrap_or_else(|e| panic!("A 打开 {tag}: {e}"));
    with_params(&a);
    let rgba_a = render(&a, 1, target_ev);

    let b = EditorService::new();
    b.open(path).unwrap_or_else(|e| panic!("B 打开 {tag}: {e}"));
    with_params(&b);
    render(&b, 1, target_ev - 1.2); // 建底图并派生另一 EV
    let rgba_b = render(&b, 2, target_ev);

    let equal = rgba_a == rgba_b;
    let diff = rgba_a
        .iter()
        .zip(rgba_b.iter())
        .filter(|(x, y)| x != y)
        .count();
    log.emit(
        "path_equivalence_adjusted",
        &json!({
            "kind": tag, "ev": target_ev,
            "byteIdentical": equal, "diffBytes": diff,
        }),
    );
    assert!(equal, "{tag} 带下游调整时两路径仍须逐字节一致，差异 {diff}");
}

/// RAW 正确性：不同 EV 亮度单调、非默认白平衡生效、同 EV 重绘逐字节一致。
/// 验证 RAW 走显影路径且曝光只生效一次（无双调、无方向偏差）。
fn check_raw_correctness(log: &mut Log, path: &Path) {
    let service = EditorService::new();
    service
        .open(path)
        .unwrap_or_else(|e| panic!("RAW 正确性打开失败: {e}"));
    let _ = service.commit().expect("快照");

    let luma = |rgba: &[u8]| -> f64 {
        const STEP: usize = 997; // 稀疏取样，覆盖整幅且避开固定相位
        let mut sum = 0f64;
        let mut n = 0u64;
        for px in rgba.as_chunks::<4>().0.iter().step_by(STEP) {
            sum +=
                f64::from(px[0]) * 0.2126 + f64::from(px[1]) * 0.7152 + f64::from(px[2]) * 0.0722;
            n += 1;
        }
        if n == 0 { 0.0 } else { sum / n as f64 }
    };

    let l_lo = luma(&frame_pixels(&service, 1, -1.0).3);
    let l_zero = luma(&frame_pixels(&service, 2, 0.0).3);
    let l_hi = luma(&frame_pixels(&service, 3, 1.0).3);
    let monotone = l_lo < l_zero && l_zero < l_hi;
    log.emit(
        "raw_ev_monotone",
        &json!({
            "lumaMinus1": l_lo, "lumaZero": l_zero, "lumaPlus1": l_hi,
            "monotone": monotone,
        }),
    );
    assert!(monotone, "RAW 提亮必须单调递增（−1 < 0 < +1 EV）");

    // 同 EV 重绘逐字节一致。
    let a = frame_pixels(&service, 4, 0.4).3;
    let b = frame_pixels(&service, 5, 0.4).3;
    assert_eq!(a, b, "RAW 同一 EV 重绘必须逐字节一致");

    // 非默认白平衡生效：改色温后像素应变化（且尺寸不变）。
    let before = frame_pixels(&service, 6, 0.4).3;
    service
        .set_param("color.temperature", ParamValue::F32(0.6))
        .expect("色温");
    let _ = service.commit().expect("白平衡快照");
    let after = frame_pixels(&service, 7, 0.4).3;
    let wb_changed = before != after;
    log.emit(
        "raw_white_balance",
        &json!({
            "sameSize": before.len() == after.len(),
            "pixelChanged": wb_changed,
        }),
    );
    assert_eq!(before.len(), after.len(), "白平衡不改尺寸");
    assert!(wb_changed, "RAW 非默认色温必须改变像素");
}

/// 阶段分解：用 service 内部 trace_summary 的差值，看一帧成像的时间花在哪些 stage。
/// 设计 §"时间花在哪里"要求把排队、解码/显影、后续成像、封包分开；这里覆盖 service 侧
/// （execute_preview 内部），IPC 传输/绘制不在 service 计时范围。
fn run_stages(log: &mut Log, path: &Path, tag: &str) {
    use std::collections::HashMap;

    let service = EditorService::new();
    service
        .open(path)
        .unwrap_or_else(|e| panic!("打开 {tag}: {e}"));
    let _ = service.commit().expect("快照");
    // 预热，让底图/工作图缓存进入常态
    frame(&service, 1, -0.65);
    frame(&service, 2, -0.55);

    let before: HashMap<&'static str, (u64, u64)> = service
        .trace_summary()
        .into_iter()
        .map(|s| (s.stage, (s.count, s.total_micros)))
        .collect();
    let evs = [-0.45_f32, -0.35, -0.25, -0.15, 0.10, 0.20, 0.30, 0.40, 0.50];
    for (i, ev) in evs.iter().enumerate() {
        frame(&service, 10 + i as u64, *ev);
    }
    let after: HashMap<&'static str, (u64, u64)> = service
        .trace_summary()
        .into_iter()
        .map(|s| (s.stage, (s.count, s.total_micros)))
        .collect();
    let mut rows: Vec<_> = after
        .iter()
        .filter_map(|(stage, (cnt, us))| {
            let (c0, u0) = before.get(stage).copied().unwrap_or((0, 0));
            let dc = cnt.saturating_sub(c0);
            let du = us.saturating_sub(u0);
            (dc > 0).then(|| (*stage, dc, du, du.checked_div(dc).unwrap_or(0)))
        })
        .collect();
    rows.sort_by_key(|(_, _, du, _)| std::cmp::Reverse(*du));
    let breakdown: Vec<_> = rows
        .iter()
        .map(|(s, c, us, avg)| json!({"stage": s, "calls": c, "totalUs": us, "avgUs": avg}))
        .collect();
    log.emit(
        "stage_breakdown",
        &json!({"kind": tag, "frames": evs.len(), "stages": breakdown}),
    );
    println!(
        "[{tag}] stage breakdown (avg us/call over {} frames):",
        evs.len()
    );
    for (s, c, _us, avg) in rows.iter().take(12) {
        println!("  {s:28} calls={c:3} avg={avg}us");
    }
}

/// session worker 按内容身份隔离滤镜：同一进程内交替渲染两张不同 RAW，
/// 回到同一张图同一 EV 时必须逐字节一致（不串图、不串滤镜参数）。
fn check_session_isolation(log: &mut Log, raw_a: &Path, raw_b: &Path) {
    let service = EditorService::new();

    service
        .open(raw_a)
        .unwrap_or_else(|e| panic!("打开 A: {e}"));
    let _ = service.commit().expect("A 快照");
    let (_, _, _, a_first) = frame_pixels(&service, 1, 0.2);

    // 切到 B 并渲染不同 EV——worker 内为 B 建独立 filter。
    service
        .open(raw_b)
        .unwrap_or_else(|e| panic!("打开 B: {e}"));
    let _ = service.commit().expect("B 快照");
    let (_, _, _, b_frame) = frame_pixels(&service, 2, -0.3);

    // 切回 A 再渲同一 EV——应命中 A 的缓存 filter 且参数正确复位。
    service
        .open(raw_a)
        .unwrap_or_else(|e| panic!("切回 A: {e}"));
    let _ = service.commit().expect("A 再快照");
    let (_, _, _, a_again) = frame_pixels(&service, 3, 0.2);

    let a_equal = a_first == a_again;
    let diff = if a_equal {
        0
    } else {
        a_first
            .iter()
            .zip(a_again.iter())
            .filter(|(x, y)| x != y)
            .count()
    };
    // 两张不同 RAW 的帧必须不同，否则说明串图。
    let cross_distinct = b_frame != a_first;
    log.emit(
        "session_isolation",
        &json!({
            "sameRawSameEvIdentical": a_equal,
            "diffBytes": diff,
            "differentRawFramesDistinct": cross_distinct,
            "bytesA": a_first.len(), "bytesB": b_frame.len(),
        }),
    );
    assert!(
        a_equal,
        "切回同一 RAW 同一 EV 必须逐字节一致，差异 {diff} 字节"
    );
    assert!(cross_distinct, "两张不同 RAW 的帧不得相同（串图）");
}

/// 带下游调整（饱和度）时连续改饱和度：定位"滑杆多了"的耗时落在哪个阶段。
fn run_adjusted(log: &mut Log, path: &Path, tag: &str) {
    use std::collections::HashMap;
    let service = EditorService::new();
    service
        .open(path)
        .unwrap_or_else(|e| panic!("打开 {tag}: {e}"));
    let _ = service.commit().expect("快照");

    // 先设一组下游调整（模拟用户已调过多个滑杆），再连续改饱和度。
    service
        .set_param("color.saturation", ParamValue::F32(0.1))
        .expect("saturation");
    service
        .set_param("tone.contrast", ParamValue::F32(0.15))
        .expect("contrast");
    let _ = service.commit().expect("调整快照");
    frame(&service, 1, 0.0); // 预热

    let before: HashMap<&'static str, (u64, u64)> = service
        .trace_summary()
        .into_iter()
        .map(|s| (s.stage, (s.count, s.total_micros)))
        .collect();

    let mut times = Vec::new();
    let sats = [0.12_f32, 0.15, 0.18, 0.2, 0.22, 0.24, 0.26, 0.28, 0.3];
    for (i, sat) in sats.iter().enumerate() {
        let t = std::time::Instant::now();
        service
            .set_param("color.saturation", ParamValue::F32(*sat))
            .expect("saturation");
        let _ = service.commit().expect("快照");
        let task = match service
            .request_preview(
                100 + i as u64,
                viewport(),
                RenderTarget::Fit {
                    width: 853,
                    height: 1280,
                },
            )
            .expect("请求")
        {
            PreviewDecision::Start(t) | PreviewDecision::Queue(t) => t,
        };
        let _ = service.execute_preview(&task).expect("执行");
        times.push(t.elapsed().as_micros() as u64);
    }
    let med = median(&times);
    log.emit(
        "adjusted_summary",
        &json!({
            "kind": tag, "medianUs": med,
            "samples": times.iter().map(|t| t / 1000).collect::<Vec<_>>(),
        }),
    );

    let after: HashMap<&'static str, (u64, u64)> = service
        .trace_summary()
        .into_iter()
        .map(|s| (s.stage, (s.count, s.total_micros)))
        .collect();
    let mut rows: Vec<_> = after
        .iter()
        .filter_map(|(stage, (cnt, us))| {
            let (c0, u0) = before.get(stage).copied().unwrap_or((0, 0));
            let dc = cnt.saturating_sub(c0);
            let du = us.saturating_sub(u0);
            (dc > 0).then(|| (*stage, du.checked_div(dc).unwrap_or(0)))
        })
        .collect();
    rows.sort_by_key(|(_, avg)| std::cmp::Reverse(*avg));
    let breakdown: Vec<_> = rows
        .iter()
        .map(|(s, a)| json!({"stage": s, "avgUs": a}))
        .collect();
    println!(
        "[{tag}] adjusted median={}ms stages={:?}",
        med / 1000,
        rows.iter().map(|(s, a)| (*s, a / 1000)).collect::<Vec<_>>()
    );
    log.emit(
        "adjusted_stages",
        &json!({"kind": tag, "stages": breakdown}),
    );
}

fn main() {
    let base = root();
    // 允许用环境变量覆盖样片，便于复现"换图后连续拖动"的具体照片。
    let jpeg = std::env::var_os("V3_PROBE_JPEG").map_or_else(
        || base.join("datasets/proto-photos/DSC_0055.JPG"),
        PathBuf::from,
    );
    let raw = base.join("datasets/raw-samples/DSC_0055.NEF");
    let equiv = std::env::args().any(|a| a == "--equiv");
    let raw_check = std::env::args().any(|a| a == "--raw-check");
    let stages = std::env::args().any(|a| a == "--stages");
    let isolation = std::env::args().any(|a| a == "--session-isolation");
    let adjusted = std::env::args().any(|a| a == "--adjusted");
    let log_name = if equiv {
        "preview-equivalence.jsonl"
    } else if raw_check {
        "preview-raw-correctness.jsonl"
    } else if stages {
        "preview-stages.jsonl"
    } else if isolation {
        "preview-session-isolation.jsonl"
    } else if adjusted {
        "preview-adjusted.jsonl"
    } else {
        "preview-baseline.jsonl"
    };
    let mut log = Log::new(&base.join("artifacts/v3-01-verification").join(log_name));
    log.emit(
        "session",
        &json!({
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "jpeg": jpeg.exists(), "raw": raw.exists(),
            "viewport": {"width": 1920, "height": 1280, "dprMilli": 1000},
            "fit": {"width": 853, "height": 1280},
            "measurement": "execute_preview 调用到返回 sRGB 像素，不含 IPC/绘制/显示",
        }),
    );
    assert!(jpeg.exists(), "JPEG 样片缺失: {}", jpeg.display());
    if isolation {
        let raw_b = base.join("datasets/raw-samples/_DSC3505.NEF");
        assert!(raw.exists() && raw_b.exists(), "两张 RAW 样片必须都在");
        check_session_isolation(&mut log, &raw, &raw_b);
    } else if adjusted {
        run_adjusted(&mut log, &jpeg, "jpeg");
        if raw.exists() {
            run_adjusted(&mut log, &raw, "raw");
        }
    } else if raw_check {
        assert!(raw.exists(), "RAW 样片缺失: {}", raw.display());
        check_raw_correctness(&mut log, &raw);
    } else if stages {
        run_stages(&mut log, &jpeg, "jpeg");
        if raw.exists() {
            run_stages(&mut log, &raw, "raw");
        }
    } else if equiv {
        // 等价性模式：只做路径对照，不覆盖基线耗时序列。
        check_equivalence(&mut log, &jpeg, "jpeg", 0.35);
        check_equivalence_with_adjustments(&mut log, &jpeg, "jpeg", 0.35);
        if raw.exists() {
            check_equivalence(&mut log, &raw, "raw", 0.35);
        }
    } else {
        run_series(&mut log, &jpeg, "jpeg");
        if raw.exists() {
            run_series(&mut log, &raw, "raw");
        }
    }
    println!("V3-01 基准探针完成");
}

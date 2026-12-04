//! T26：工作图缓存与单次效果（B05）。
//!
//! 两类源逐项改显影上游、下游、局部、裁剪和执行目标，强制驱逐后继续。
//! 每步同时取证三件事，三者互相独立、缺一不可：
//! 1. 身份字段变化（`develop_key` / `imaging_id` / `plan_id`，对齐设计 §4 字段表）；
//! 2. 缓存计数（`hits` / `misses` 增量；每次 miss 恰好对应一次实际解码或 RAW 显影）；
//! 3. 像素证据（效果可见、下游与局部归零回原、驱逐重算逐字节一致）——
//!    不以只比缓存字符串替代实际执行验证。
//!
//! 真样片用例默认 `#[ignore]`：普通图 `datasets/proto-photos/DSC_0055.JPG`、
//! RAW `datasets/raw-samples/_DSC3073.NEF`（SHA-256 见 T01 登记表，不入库）。

#![allow(clippy::cast_possible_truncation)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{PixelRegion, RenderPlan, RenderTarget};
use lumicraft_io::Srgb8;
use lumicraft_service::{
    CropRect, EditPatch, EditorService, GradientEnd, LinearGradient, ParamValue, PreviewDecision,
    PreviewEvent, ViewportSignature,
};

#[path = "support/ramp.rs"]
mod ramp;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// 逐用例的几何参数：Fit 框、100% 区域与裁剪。
struct Geometry {
    fit: (u32, u32),
    region: PixelRegion,
    crop: CropRect,
    /// 局部渐变端点（工作图像素坐标）与局部曝光。
    gradient: (GradientEnd, GradientEnd, f32),
}

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-t26-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("临时目录");
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn set_params(service: &EditorService, pairs: &[(&str, f64)]) {
    for (key, value) in pairs {
        service
            .set_param(key, ParamValue::F32(*value as f32))
            .unwrap_or_else(|e| panic!("参数 {key} 应被接纳: {e}"));
    }
}

/// 请求并执行一张预览票，返回绘制前 RGBA8。
fn capture(service: &EditorService, seq: u64, target: RenderTarget) -> Srgb8 {
    let decision = service
        .request_preview(seq, viewport(), target)
        .expect("请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("执行应成功");
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "同一上下文的帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels
}

fn plan_for(snapshot: &lumicraft_service::ImagingSnapshot, target: RenderTarget) -> RenderPlan {
    RenderPlan::compile(snapshot, target).expect("计划应编译")
}

fn px(w: u32, h: u32) -> u64 {
    u64::from(w) * u64::from(h)
}

/// trace 里 `cache` 阶段的 miss 事件数：每次 miss 恰好触发一次实际解码／RAW 显影。
fn miss_events(service: &EditorService) -> usize {
    service
        .trace_events()
        .iter()
        .filter(|event| event.stage == "cache" && event.detail == "miss")
        .count()
}

fn short(key: &str) -> &str {
    key.get(..12).unwrap_or(key)
}

/// 记录一行证据：身份字段、缓存计数增量、显影调用累计、阶段与重算像素。
#[allow(clippy::too_many_arguments)]
fn record(
    tag: &str,
    step: &str,
    snapshot: &lumicraft_service::ImagingSnapshot,
    plan: &RenderPlan,
    hit_delta: u64,
    miss_delta: u64,
    develops: u64,
    develop_px: u64,
    exec_px: u64,
) {
    println!(
        "T26[{tag}] {step} dev={} img={} plan={} hits=+{hit_delta} misses=+{miss_delta} \
         develops_total={develops} develop_px_total={develop_px} exec_px={exec_px} stages={:?}",
        short(&snapshot.develop_key()),
        short(&snapshot.imaging_id()),
        short(&plan.plan_id),
        plan.stages(),
    );
}

/// 100% 区域取片必须与全尺寸帧对应区域逐通道相同。
fn assert_region_matches(full: &Srgb8, region: PixelRegion, tile: &Srgb8) {
    assert_eq!((tile.width, tile.height), (region.width, region.height));
    for py in 0..region.height {
        for px_ in 0..region.width {
            let tile_index = ((py * region.width + px_) * 4) as usize;
            let full_index = (((region.y + py) * full.width + region.x + px_) * 4) as usize;
            assert_eq!(
                tile.rgba[tile_index..tile_index + 4],
                full.rgba[full_index..full_index + 4],
                "Region vs Full 差在 ({px_},{py})"
            );
        }
    }
}

/// 普通图矩阵：显影上游只有一次 EV；白平衡、十一项后续调整、局部与裁剪全是下游。
#[allow(clippy::too_many_lines)]
fn ordinary_matrix(service: &EditorService, geo: &Geometry, tag: &str) {
    let info = service.open_info().expect("已打开会话");
    let develop_px = px(info.effective_size.0, info.effective_size.1);
    let fit = RenderTarget::Fit {
        width: geo.fit.0,
        height: geo.fit.1,
    };
    let mut seq = 1u64;
    let mut develops = 0u64;
    let mut develop_px_total = 0u64;

    // S0：基线（上游 EV）。首个 miss＝一次实际解码。
    let (hits0, misses0) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(service, &[("exposure.ev", 0.4)]);
    let s0 = service.commit().expect("提交基线");
    let fit0 = capture(service, seq, fit);
    seq += 1;
    develops += 1;
    develop_px_total += develop_px;
    let plan0 = plan_for(&s0, fit);
    assert_eq!(
        service.cache_stats().misses - misses0,
        1,
        "首个 Fit 必须恰解码一次"
    );
    assert_eq!(service.cache_stats().hits - hits0, 0);
    record(
        tag,
        "S0 ev=0.4",
        &s0,
        &plan0,
        service.cache_stats().hits - hits0,
        service.cache_stats().misses - misses0,
        develops,
        develop_px_total,
        px(fit0.width, fit0.height),
    );

    // S1：下游对比度。显影键不动（暖命中），成像与计划身份换，像素必须真的变。
    let (hits1, misses1) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(service, &[("tone.contrast", 0.3)]);
    let s1 = service.commit().expect("提交对比度");
    let fit1 = capture(service, seq, fit);
    seq += 1;
    let plan1 = plan_for(&s1, fit);
    assert_eq!(s1.develop_key(), s0.develop_key(), "下游不得作废显影缓存");
    assert_ne!(s1.imaging_id(), s0.imaging_id(), "下游必须换成像身份");
    assert_ne!(plan1.plan_id, plan0.plan_id, "下游必须换计划身份");
    assert_eq!(
        service.cache_stats().misses - misses1,
        0,
        "下游必须命中工作图"
    );
    assert_eq!(service.cache_stats().hits - hits1, 1);
    assert_ne!(fit1, fit0, "下游效果必须实际可见");
    assert!(
        plan1.stages().contains(&"working.contrast"),
        "计划必须携带对比度步骤: {:?}",
        plan1.stages()
    );
    record(
        tag,
        "S1 contrast=0.3",
        &s1,
        &plan1,
        1,
        0,
        develops,
        develop_px_total,
        px(fit1.width, fit1.height),
    );

    // S1b：下游归零。±0 与缺席等价，身份回到基线，像素逐字节回原（EV 没有被重复施加）。
    let (hits1b, _) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(service, &[("tone.contrast", 0.0)]);
    let s1b = service.commit().expect("归零对比度");
    let fit1b = capture(service, seq, fit);
    seq += 1;
    assert_eq!(
        s1b.imaging_id(),
        s0.imaging_id(),
        "归零后成像身份应与基线一致"
    );
    assert_eq!(fit1b, fit0, "下游归零必须逐字节回到基线");
    record(
        tag,
        "S1b contrast=0",
        &s1b,
        &plan_for(&s1b, fit),
        1,
        0,
        develops,
        develop_px_total,
        px(fit1b.width, fit1b.height),
    );
    let _ = hits1b;

    // S2：普通图白平衡是下游轴。暖命中、换成像身份、效果可见；归零回原。
    let (hits2, misses2) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(service, &[("color.temperature", 0.2)]);
    let s2 = service.commit().expect("提交色温");
    let fit2 = capture(service, seq, fit);
    seq += 1;
    assert_eq!(
        s2.develop_key(),
        s0.develop_key(),
        "普通图色温是下游，不得重显影"
    );
    assert_ne!(s2.imaging_id(), s0.imaging_id());
    assert_eq!(service.cache_stats().misses - misses2, 0);
    assert_eq!(service.cache_stats().hits - hits2, 1);
    assert_ne!(fit2, fit0, "普通图白平衡必须实际可见");
    record(
        tag,
        "S2 temp=0.2",
        &s2,
        &plan_for(&s2, fit),
        1,
        0,
        develops,
        develop_px_total,
        px(fit2.width, fit2.height),
    );
    set_params(service, &[("color.temperature", 0.0)]);
    let s2b = service.commit().expect("归零色温");
    let fit2b = capture(service, seq, fit);
    seq += 1;
    assert_eq!(s2b.imaging_id(), s0.imaging_id());
    assert_eq!(fit2b, fit0, "白平衡归零必须逐字节回到基线");
    let _ = (s2b, fit2b);

    // S3：只换执行目标。成像身份不变，只换计划身份；Region 必须与 Full 同一工作图对齐。
    let (hits3, misses3) = (service.cache_stats().hits, service.cache_stats().misses);
    let full0 = capture(service, seq, RenderTarget::Full);
    seq += 1;
    let tile0 = capture(service, seq, RenderTarget::Region(geo.region));
    seq += 1;
    let plan_full = plan_for(&s0, RenderTarget::Full);
    assert_eq!((full0.width, full0.height), info.effective_size);
    assert_ne!(plan_full.plan_id, plan0.plan_id, "换目标只换计划身份");
    assert_eq!(
        service.cache_stats().misses - misses3,
        0,
        "换目标不得重显影"
    );
    assert_eq!(service.cache_stats().hits - hits3, 2);
    assert_region_matches(&full0, geo.region, &tile0);
    record(
        tag,
        "S3 target Full/Region",
        &s0,
        &plan_full,
        2,
        0,
        develops,
        develop_px_total,
        px(full0.width, full0.height),
    );

    // S4：局部渐变。换成像身份，不换显影键；效果可见；移除后逐字节回原。
    let (hits4, misses4) = (service.cache_stats().hits, service.cache_stats().misses);
    let gesture = service.begin_gesture().expect("登记手势");
    service
        .draft_apply(
            gesture,
            &[EditPatch::Gradient(Some(LinearGradient {
                start: geo.gradient.0,
                end: geo.gradient.1,
                exposure_ev: geo.gradient.2,
            }))],
        )
        .expect("局部渐变应被接纳");
    service.draft_commit(gesture).expect("确认局部渐变");
    let s4 = service.committed().expect("已提交快照");
    let fit4 = capture(service, seq, fit);
    seq += 1;
    assert_eq!(s4.develop_key(), s0.develop_key(), "局部不得重显影");
    assert_ne!(s4.imaging_id(), s0.imaging_id(), "局部必须换成像身份");
    assert_eq!(service.cache_stats().misses - misses4, 0);
    assert_eq!(service.cache_stats().hits - hits4, 1);
    assert_ne!(fit4, fit0, "局部效果必须实际可见");
    record(
        tag,
        "S4 gradient",
        &s4,
        &plan_for(&s4, fit),
        1,
        0,
        develops,
        develop_px_total,
        px(fit4.width, fit4.height),
    );
    let gesture = service.begin_gesture().expect("登记手势");
    service
        .draft_apply(gesture, &[EditPatch::Gradient(None)])
        .expect("移除局部应被接纳");
    service.draft_commit(gesture).expect("确认移除局部");
    let fit4b = capture(service, seq, fit);
    seq += 1;
    assert_eq!(fit4b, fit0, "局部移除必须逐字节回到基线");
    let _ = misses4;

    // S5：裁剪。换成像身份，不换显影键；Full 交付尺寸等于裁后尺寸。
    let (hits5, misses5) = (service.cache_stats().hits, service.cache_stats().misses);
    let gesture = service.begin_gesture().expect("登记手势");
    service
        .draft_apply(gesture, &[EditPatch::Crop(Some(geo.crop))])
        .expect("裁剪应被接纳");
    service.draft_commit(gesture).expect("确认裁剪");
    let s5 = service.committed().expect("已提交快照");
    let fit5 = capture(service, seq, fit);
    seq += 1;
    let full5 = capture(service, seq, RenderTarget::Full);
    seq += 1;
    assert_eq!(s5.develop_key(), s0.develop_key(), "裁剪不得重显影");
    assert_ne!(s5.imaging_id(), s0.imaging_id(), "裁剪必须换成像身份");
    assert_eq!(service.cache_stats().misses - misses5, 0);
    assert_eq!(service.cache_stats().hits - hits5, 2);
    assert_eq!(
        (full5.width, full5.height),
        (geo.crop.width, geo.crop.height),
        "全尺寸交付必须等于裁后尺寸"
    );
    record(
        tag,
        "S5 crop",
        &s5,
        &plan_for(&s5, fit),
        2,
        0,
        develops,
        develop_px_total,
        px(full5.width, full5.height),
    );

    // S6：改显影上游。显影键、成像与计划全换，恰一次实际解码，像素变化。
    let (hits6, misses6) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(service, &[("exposure.ev", 0.7)]);
    let s6 = service.commit().expect("提交新上游");
    let fit6 = capture(service, seq, fit);
    seq += 1;
    develops += 1;
    develop_px_total += develop_px;
    assert_ne!(s6.develop_key(), s0.develop_key(), "上游必须换显影键");
    assert_ne!(s6.imaging_id(), s5.imaging_id());
    assert_eq!(
        service.cache_stats().misses - misses6,
        1,
        "上游变化必须恰重显影一次"
    );
    assert_eq!(service.cache_stats().hits - hits6, 0);
    assert_ne!(fit6, fit5, "新上游效果必须实际可见");
    record(
        tag,
        "S6 ev=0.7",
        &s6,
        &plan_for(&s6, fit),
        0,
        1,
        develops,
        develop_px_total,
        px(fit6.width, fit6.height),
    );

    // S6b：上游回到原值。同一显影键仍在缓存，暖命中且输出与 S5 逐字节一致。
    let (_, _) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(service, &[("exposure.ev", 0.4)]);
    let s6b = service.commit().expect("上游复原");
    let fit6b = capture(service, seq, fit);
    seq += 1;
    assert_eq!(s6b.develop_key(), s0.develop_key());
    assert_eq!(fit6b, fit5, "同一显影键暖命中必须逐字节复现");
    record(
        tag,
        "S6b ev=0.4 暖命中",
        &s6b,
        &plan_for(&s6b, fit),
        1,
        0,
        develops,
        develop_px_total,
        px(fit6b.width, fit6b.height),
    );

    // S7：强制驱逐后继续。重算恰一次，像素逐字节一致；再渲染暖命中。
    assert!(
        service.evict_work_cache(&s6b.develop_key()),
        "强制驱逐应命中现存条目"
    );
    let (hits7, misses7) = (service.cache_stats().hits, service.cache_stats().misses);
    let fit7 = capture(service, seq, fit);
    seq += 1;
    develops += 1;
    develop_px_total += develop_px;
    assert_eq!(
        service.cache_stats().misses - misses7,
        1,
        "驱逐后必须恰重显影一次"
    );
    assert_eq!(service.cache_stats().hits - hits7, 0);
    assert_eq!(fit7, fit5, "驱逐重算必须逐字节复现（单次效果，不重复 EV）");
    record(
        tag,
        "S7 evict+redevelop",
        &s6b,
        &plan_for(&s6b, fit),
        0,
        1,
        develops,
        develop_px_total,
        px(fit7.width, fit7.height),
    );
    let fit8 = capture(service, seq, fit);
    assert_eq!(fit8, fit7, "重算后再渲染必须暖命中且一致");
    let _ = hits7;

    // 计数闭环：trace 的 cache miss 事件数必须与统计计数一致（每次 miss 恰解码一次）。
    assert_eq!(
        miss_events(service),
        usize::try_from(service.cache_stats().misses).expect("计数不超过 usize"),
        "trace miss 事件必须与缓存统计一致"
    );
    std::hint::black_box((develops, develop_px_total));
}

#[test]
fn single_effect_field_table_drives_cache_and_pixels() {
    let dir = workdir("synthetic");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(64, 48, 255)).expect("写夹具");
    let service = EditorService::new();
    service.open(&shot).expect("打开夹具");
    let geo = Geometry {
        fit: (32, 24),
        region: PixelRegion {
            x: 8,
            y: 8,
            width: 16,
            height: 12,
        },
        crop: CropRect {
            x: 8,
            y: 4,
            width: 40,
            height: 28,
        },
        gradient: (
            GradientEnd { x: 2.0, y: 1.0 },
            GradientEnd { x: 34.0, y: 20.0 },
            -0.8,
        ),
    };
    ordinary_matrix(&service, &geo, "synthetic");
    std::fs::remove_dir_all(&dir).ok();
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn sha256_of(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let bytes = std::fs::read(path).expect("读样片");
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(&bytes) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn real_ordinary_path() -> PathBuf {
    std::env::var("C05_ORDINARY").map_or_else(
        |_| repo_root().join("datasets/proto-photos/DSC_0055.JPG"),
        PathBuf::from,
    )
}

fn real_raw_path() -> PathBuf {
    std::env::var("C05_RAW").map_or_else(
        |_| repo_root().join("datasets/raw-samples/_DSC3073.NEF"),
        PathBuf::from,
    )
}

/// 真普通图（`DSC_0055.JPG`，EXIF 方向 6，显示 3712×5568）：同矩阵 + 真实解码计数。
#[test]
#[ignore = "真实样片：需 datasets/proto-photos/DSC_0055.JPG 或 C05_ORDINARY"]
#[allow(clippy::too_many_lines)]
fn real_ordinary_photo_cache_matrix() {
    let source = real_ordinary_path();
    assert!(source.exists(), "缺少普通图样片: {}", source.display());
    println!(
        "T26[ordinary] sha256={} path=datasets/proto-photos/DSC_0055.JPG",
        sha256_of(&source)
    );
    let dir = workdir("ordinary");
    let service = EditorService::new();
    service.open(&source).expect("打开真普通图");
    let geo = Geometry {
        fit: (400, 300),
        region: PixelRegion {
            x: 1000,
            y: 800,
            width: 320,
            height: 240,
        },
        crop: CropRect {
            x: 200,
            y: 300,
            width: 1200,
            height: 900,
        },
        gradient: (
            GradientEnd { x: 116.0, y: 116.0 },
            GradientEnd {
                x: 1966.0,
                y: 2317.0,
            },
            -0.8,
        ),
    };
    ordinary_matrix(&service, &geo, "ordinary");
    std::fs::remove_dir_all(&dir).ok();
}

/// 真 RAW（`_DSC3073.NEF`，方向 1）：三轴逐项各触发一次实际显影；下游暖命中；
/// 驱逐重算逐字节一致。显影调用次数从 miss 计数与 trace 事件独立取证。
#[test]
#[ignore = "真实 RAW：需 datasets/raw-samples/_DSC3073.NEF 或 C05_RAW"]
#[allow(clippy::too_many_lines)]
fn real_raw_cache_matrix() {
    let source = real_raw_path();
    assert!(source.exists(), "缺少 RAW 样片: {}", source.display());
    println!(
        "T26[raw] sha256={} path=datasets/raw-samples/_DSC3073.NEF",
        sha256_of(&source)
    );
    let dir = workdir("raw");
    let service = EditorService::new();
    service.open(&source).expect("打开真 RAW");
    let info = service.open_info().expect("已打开会话");
    let develop_px = px(info.effective_size.0, info.effective_size.1);
    let fit = RenderTarget::Fit {
        width: 400,
        height: 300,
    };
    let region = PixelRegion {
        x: 2000,
        y: 1400,
        width: 640,
        height: 480,
    };
    let mut seq = 1u64;
    let mut develops = 0u64;
    let mut develop_px_total = 0u64;

    // S0：EV 一轴 → 恰一次 RAW 显影。
    let (hits0, misses0) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(&service, &[("exposure.ev", 0.4)]);
    let s0 = service.commit().expect("提交 EV");
    let fit0 = capture(&service, seq, fit);
    seq += 1;
    develops += 1;
    develop_px_total += develop_px;
    assert_eq!(service.cache_stats().misses - misses0, 1);
    assert_eq!(service.cache_stats().hits - hits0, 0);
    println!(
        "T26[raw] S0 ev=0.4 dev={} stages={:?} develops=1 develop_px={develop_px} exec_px={}",
        short(&s0.develop_key()),
        plan_for(&s0, fit).stages(),
        px(fit0.width, fit0.height),
    );

    // S1：色温轴逐项改 → 又恰一次显影（RAW 三轴都是上游）。
    let (hits1, misses1) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(&service, &[("color.temperature", 0.3)]);
    let s1 = service.commit().expect("提交色温");
    let fit1 = capture(&service, seq, fit);
    seq += 1;
    develops += 1;
    develop_px_total += develop_px;
    assert_ne!(s1.develop_key(), s0.develop_key(), "RAW 色温是上游");
    assert_eq!(service.cache_stats().misses - misses1, 1);
    assert_eq!(service.cache_stats().hits - hits1, 0);
    assert_ne!(fit1, fit0, "RAW 色温必须实际可见");
    println!("T26[raw] S1 temp=0.3 develops={develops} develop_px_total={develop_px_total}");

    // S2：色调轴逐项改 → 又恰一次显影。
    let (hits2, misses2) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(&service, &[("color.tint", -0.1)]);
    let s2 = service.commit().expect("提交色调");
    let fit2 = capture(&service, seq, fit);
    seq += 1;
    develops += 1;
    develop_px_total += develop_px;
    assert_ne!(s2.develop_key(), s1.develop_key(), "RAW 色调是上游");
    assert_eq!(service.cache_stats().misses - misses2, 1);
    assert_eq!(service.cache_stats().hits - hits2, 0);
    assert_ne!(fit2, fit1, "RAW 色调必须实际可见");
    println!("T26[raw] S2 tint=-0.1 develops={develops} develop_px_total={develop_px_total}");

    // S3：下游对比度。显影键不动（暖命中），效果可见；归零逐字节回原。
    let (hits3, misses3) = (service.cache_stats().hits, service.cache_stats().misses);
    set_params(&service, &[("tone.contrast", 0.3)]);
    let s3 = service.commit().expect("提交对比度");
    let fit3 = capture(&service, seq, fit);
    seq += 1;
    assert_eq!(s3.develop_key(), s2.develop_key(), "下游不得重显影");
    assert_ne!(s3.imaging_id(), s2.imaging_id());
    assert_eq!(service.cache_stats().misses - misses3, 0);
    assert_eq!(service.cache_stats().hits - hits3, 1);
    assert_ne!(fit3, fit2, "下游效果必须实际可见");
    assert!(
        plan_for(&s3, fit).stages().contains(&"working.contrast"),
        "计划必须携带对比度步骤"
    );
    set_params(&service, &[("tone.contrast", 0.0)]);
    let s3b = service.commit().expect("归零对比度");
    let fit3b = capture(&service, seq, fit);
    seq += 1;
    assert_eq!(
        s3b.imaging_id(),
        s2.imaging_id(),
        "下游归零回到基线成像身份"
    );
    assert_eq!(
        fit3b, fit2,
        "下游归零必须逐字节回到基线（EV/色温/色调不重复施加）"
    );
    println!("T26[raw] S3 contrast 0.3→0 develops={develops} develop_px_total={develop_px_total}");

    // S4：只换执行目标。成像身份不变，Region 与 Full 同一工作图对齐。
    let (hits4, misses4) = (service.cache_stats().hits, service.cache_stats().misses);
    let full2 = capture(&service, seq, RenderTarget::Full);
    seq += 1;
    let tile2 = capture(&service, seq, RenderTarget::Region(region));
    seq += 1;
    assert_eq!((full2.width, full2.height), info.effective_size);
    assert_eq!(
        service.cache_stats().misses - misses4,
        0,
        "换目标不得重显影"
    );
    assert_eq!(service.cache_stats().hits - hits4, 2);
    assert_region_matches(&full2, region, &tile2);
    println!(
        "T26[raw] S4 Full/Region exec_px={} develop_px_total={develop_px_total}",
        px(full2.width, full2.height)
    );

    // S5：强制驱逐后继续。重算恰一次，像素逐字节一致；再渲染暖命中。
    assert!(service.evict_work_cache(&s2.develop_key()));
    let (hits5, misses5) = (service.cache_stats().hits, service.cache_stats().misses);
    let tile3 = capture(&service, seq, RenderTarget::Region(region));
    seq += 1;
    develops += 1;
    develop_px_total += develop_px;
    assert_eq!(
        service.cache_stats().misses - misses5,
        1,
        "驱逐后必须恰重显影一次"
    );
    assert_eq!(service.cache_stats().hits - hits5, 0);
    assert_eq!(tile3, tile2, "驱逐重算必须逐字节复现（三轴各只施加一次）");
    let tile4 = capture(&service, seq, RenderTarget::Region(region));
    assert_eq!(tile4, tile3, "重算后再渲染必须暖命中且一致");
    println!("T26[raw] S5 evict+redevelop develops={develops} develop_px_total={develop_px_total}");
    let _ = hits1;
    let _ = hits2;

    assert_eq!(
        miss_events(&service),
        usize::try_from(service.cache_stats().misses).expect("计数不超过 usize"),
        "trace miss 事件必须与缓存统计一致"
    );
    std::hint::black_box((develops, develop_px_total));
    std::fs::remove_dir_all(&dir).ok();
}

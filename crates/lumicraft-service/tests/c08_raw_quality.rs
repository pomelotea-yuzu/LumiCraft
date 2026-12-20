//! C08 T10：真 RAW 上的画质检查与无损对照。
//!
//! - **C08-03**：高感 RAW 上，降噪压噪点、锐化提细节；两轴独立，单轴复位只去掉该轴。
//! - **C08-04**：同一确认状态下，100% 取片与全尺寸无损 PNG **逐通道相等**。
//!
//! 真样片依赖本机素材（`datasets/raw-samples/_DSC3073.NEF`），因此按仓库惯例
//! 标 `#[ignore]`：门禁不跑，本机用 `cargo test -- --ignored` 单独取证。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    clippy::too_many_lines,
    reason = "样片坐标与逐字节比较都是本测试的判据"
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{ParamValue, RenderTarget};
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision,
    PreviewFrame, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn raw_sample() -> PathBuf {
    std::env::var("C08_RAW").map_or_else(
        |_| repo_root().join("datasets/raw-samples/_DSC3073.NEF"),
        PathBuf::from,
    )
}

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c08-raw-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 1200,
        height: 800,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

/// 取一块 1:1 取片（O 网格坐标）。
fn tile(service: &EditorService, seq: u64, x: u32, y: u32, size: u32) -> PreviewFrame {
    let published = service.publish_viewport(seq, viewport()).unwrap();
    let decision = service
        .request_preview_published(
            seq,
            published,
            RenderTarget::Region(lumicraft_core::PixelRegion {
                x,
                y,
                width: size,
                height: size,
            }),
            Observation::After,
        )
        .expect("取片请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).expect("取片应可执行")
}

/// 相邻差均方根：噪点与细节的粗略读数（越小越平）。
fn roughness(frame: &PreviewFrame) -> f64 {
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

fn set_axis(service: &EditorService, key: &str, value: f32) {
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

/// 真 RAW：降噪压噪点、锐化提细节；两轴独立。
#[test]
#[ignore = "真 RAW：需 datasets/raw-samples/_DSC3073.NEF 或 C08_RAW"]
fn raw_quality_axes_move_in_opposite_directions() {
    let dir = workdir("axes");
    let service = EditorService::new();
    service.open(&raw_sample()).expect("打开真 RAW");

    // 四块候选窗：最平的一块当噪点窗，最糙的一块当细节窗。
    let candidates = [(600u32, 400u32), (2000, 1400), (3200, 2000), (1200, 2400)];
    let mut flats: Vec<(f64, u32, u32)> = Vec::new();
    for (index, (x, y)) in candidates.into_iter().enumerate() {
        let frame = tile(&service, index as u64 + 1, x, y, 64);
        flats.push((roughness(&frame), x, y));
    }
    flats.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let (flat_value, flat_x, flat_y) = flats[0];
    let (rough_value, rough_x, rough_y) = *flats.last().expect("候选窗");
    println!(
        "噪点窗 ({flat_x},{flat_y}) 粗糙度 {flat_value:.3}；细节窗 ({rough_x},{rough_y}) {rough_value:.3}"
    );
    assert!(rough_value > flat_value, "细节窗应当比噪点窗更糙");

    // 降噪：噪点窗的粗糙度下降
    set_axis(&service, "detail.denoise", 0.6);
    let denoised_flat = roughness(&tile(&service, 10, flat_x, flat_y, 64));
    assert!(
        denoised_flat < flat_value,
        "降噪应压低噪点窗的粗糙度：{flat_value:.3} → {denoised_flat:.3}"
    );

    // 两轴分别量：降噪归零后单看锐化（否则降噪的压平会盖过锐化的提升）
    set_axis(&service, "detail.denoise", 0.0);
    set_axis(&service, "detail.sharpen", 0.6);
    let sharpened_rough = roughness(&tile(&service, 11, rough_x, rough_y, 64));
    assert!(
        sharpened_rough > rough_value,
        "锐化应拉起细节窗的粗糙度：{rough_value:.3} → {sharpened_rough:.3}"
    );

    // 单轴复位：降噪归零后，噪点窗回到未降噪的读数附近
    let back_flat = roughness(&tile(&service, 12, flat_x, flat_y, 64));
    assert!(
        back_flat > denoised_flat,
        "降噪复位后噪点窗应回升：{denoised_flat:.3} → {back_flat:.3}"
    );
    assert!(
        (back_flat - flat_value).abs() < 0.6,
        "降噪复位后噪点窗应回到原读数：{flat_value:.3} vs {back_flat:.3}"
    );
    // 复位锐化：细节窗回到原读数
    set_axis(&service, "detail.sharpen", 0.0);
    let reset_rough = roughness(&tile(&service, 13, rough_x, rough_y, 64));
    assert!(
        (reset_rough - rough_value).abs() < 0.6,
        "锐化复位后细节窗应回到原读数：{rough_value:.3} vs {reset_rough:.3}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// 真 RAW：同一确认状态下，100% 取片与全尺寸无损 PNG 逐通道相等。
#[test]
#[ignore = "真 RAW：需 datasets/raw-samples/_DSC3073.NEF 或 C08_RAW"]
fn raw_export_matches_the_hundred_percent_tile_channel_for_channel() {
    let dir = workdir("parity");
    let service = EditorService::new();
    service.open(&raw_sample()).expect("打开真 RAW");
    let snapshot = service.commit().expect("提交基线");

    set_axis(&service, "detail.denoise", 0.5);
    set_axis(&service, "detail.sharpen", 0.4);
    let confirmed = service.committed().expect("确认快照就位");

    // 确认状态下的 1:1 取片
    let region = lumicraft_core::PixelRegion {
        x: 2000,
        y: 1400,
        width: 96,
        height: 96,
    };
    let published = service.publish_viewport(20, viewport()).unwrap();
    let decision = service
        .request_preview_published(
            20,
            published,
            RenderTarget::Region(region),
            Observation::After,
        )
        .expect("取片请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("取片应可执行");

    // 全尺寸无损成片
    let out = dir.join("raw-full.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot: confirmed.clone(),
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .expect("导出入场")
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    let report = service.run_export(task.id).expect("导出应成功");
    assert!(report.bytes > 0);
    let decoded = image::open(&out).unwrap().to_rgba8();

    let mut worst = 0i32;
    for py in 0..region.height {
        for px in 0..region.width {
            let i = ((py * region.width + px) * 4) as usize;
            let src = decoded.get_pixel(region.x + px, region.y + py).0;
            for (channel, value) in src.iter().enumerate() {
                let delta = (i32::from(frame.pixels.rgba[i + channel]) - i32::from(*value)).abs();
                worst = worst.max(delta);
            }
        }
    }
    assert_eq!(worst, 0, "取片与成片逐通道误差应为 0，实测 {worst}");
    std::fs::remove_dir_all(&dir).ok();
    let _ = snapshot;
}

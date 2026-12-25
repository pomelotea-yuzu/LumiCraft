//! V4-12/5 · 真 RAW 的镜头校正、暗角与去紫边核对（含位置依赖限制、重开与共用配方）。
//!
//! 依赖本机样片，按仓库惯例标 `#[ignore]`：
//! `cargo test -p lumicraft-service --test v412_lens -- --ignored --nocapture`

#![cfg(target_os = "macos")]
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_range_loop,
    clippy::chunks_exact_to_as_chunks,
    reason = "真机样片核对：坐标与逐像素比较是判据"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{CropRect, LensCorrectionState, LensManuals, RawOverrides, RenderTarget};
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision,
    PreviewFrame, ServiceError, ViewportSignature,
};

static INTENT: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn sample(name: &str) -> PathBuf {
    repo_root().join("datasets/raw-samples").join(name)
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 1600,
        height: 1200,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn tile(service: &EditorService, x: u32, y: u32, width: u32, height: u32) -> PreviewFrame {
    let seq = INTENT.fetch_add(1, Ordering::SeqCst);
    let published = service.publish_viewport(seq, viewport()).unwrap();
    let decision = service
        .request_preview_published(
            seq,
            published,
            RenderTarget::Region(lumicraft_core::PixelRegion {
                x,
                y,
                width,
                height,
            }),
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).unwrap()
}

fn diff(a: &PreviewFrame, b: &PreviewFrame) -> (usize, i32) {
    assert_eq!(a.pixels.rgba.len(), b.pixels.rgba.len());
    let mut changed = 0usize;
    let mut max_delta = 0i32;
    for (pa, pb) in a
        .pixels
        .rgba
        .chunks_exact(4)
        .zip(b.pixels.rgba.chunks_exact(4))
    {
        let mut pixel_changed = false;
        for channel in 0..4 {
            let delta = (i32::from(pa[channel]) - i32::from(pb[channel])).abs();
            if delta > 0 {
                pixel_changed = true;
            }
            max_delta = max_delta.max(delta);
        }
        if pixel_changed {
            changed += 1;
        }
    }
    (changed, max_delta)
}

fn mean_luma(frame: &PreviewFrame) -> f64 {
    let mut sum = 0f64;
    let mut count = 0f64;
    for px in frame.pixels.rgba.chunks_exact(4) {
        sum += 0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2]);
        count += 1.0;
    }
    sum / count
}

fn set(service: &EditorService, over: RawOverrides, lens: LensManuals) {
    service.set_raw_develop(over, lens).unwrap();
    service.commit().unwrap();
}

#[test]
#[ignore = "需要本机 RAW 样片（datasets/raw-samples/*）"]
fn lens_controls_change_pixels_respect_position_limits_and_share_recipe() {
    // debug 测试线程默认栈较小，而本用例同时持有十余份 8KB 预览帧与导出规格；
    // 用显式栈运行同一套服务调用，避免 debug 帧尺寸本身导致栈溢出。
    std::thread::Builder::new()
        .name("v412-lens".to_string())
        .stack_size(16 * 1024 * 1024)
        .spawn(lens_scenario)
        .unwrap()
        .join()
        .unwrap();
}

fn lens_scenario() {
    let dir = std::env::temp_dir().join(format!("lumicraft-v412-lens-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = sample("_DSC3073.NEF");
    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    service.open(&path).unwrap();
    let dev = service.open_info().unwrap().develop_info.unwrap();
    println!(
        "caps: lens_supported={} state={:?} lateral_ca_supported={}",
        dev.lens_correction_supported, dev.lens_correction_state, dev.lateral_ca_supported
    );
    assert!(dev.lens_correction_supported, "该样片支持系统镜头校正开关");
    assert_eq!(dev.lens_correction_state, LensCorrectionState::Unknown);
    assert!(
        !dev.lateral_ca_supported,
        "横向色差无可靠分通道数据，不自动校正"
    );
    service.commit().unwrap();

    let edge = (0u32, 1800u32, 160u32, 128u32);
    let corner = (300u32, 3500u32, 160u32, 128u32);
    let color = (700u32, 3000u32, 200u32, 160u32);
    let fringe = (980u32, 1460u32, 300u32, 320u32);
    let center = (2600u32, 1700u32, 160u32, 128u32);
    let base_edge = tile(&service, edge.0, edge.1, edge.2, edge.3);
    let base_corner = tile(&service, corner.0, corner.1, corner.2, corner.3);
    let base_color = tile(&service, color.0, color.1, color.2, color.3);
    let base_fringe = tile(&service, fringe.0, fringe.1, fringe.2, fringe.3);
    let base_center = tile(&service, center.0, center.1, center.2, center.3);

    // 1) 畸变（系统校正）：打开改变边线画面但保持取景尺寸；关闭回到基线。
    set(
        &service,
        RawOverrides::default(),
        LensManuals {
            distortion_correction: Some(true),
            ..LensManuals::default()
        },
    );
    let distorted = tile(&service, edge.0, edge.1, edge.2, edge.3);
    let (changed, max) = diff(&base_edge, &distorted);
    println!("distortion edge: changed={changed} max={max}");
    assert!(changed > 0, "系统镜头校正应改变边缘画面");
    assert_eq!(
        (distorted.pixels.width, distorted.pixels.height),
        (edge.2, edge.3),
        "镜头校正不改变取景尺寸"
    );
    set(
        &service,
        RawOverrides::default(),
        LensManuals {
            distortion_correction: Some(false),
            ..LensManuals::default()
        },
    );
    let reset = tile(&service, edge.0, edge.1, edge.2, edge.3);
    assert_eq!(diff(&base_edge, &reset).0, 0, "关闭畸变校正回到基线");

    // 2) 手动暗角提亮：边角变亮，中央保持稳定；复位回到基线。
    set(
        &service,
        RawOverrides::default(),
        LensManuals {
            vignette: Some(80),
            ..LensManuals::default()
        },
    );
    let vignetted_corner = tile(&service, corner.0, corner.1, corner.2, corner.3);
    let vignetted_center = tile(&service, center.0, center.1, center.2, center.3);
    let corner_before = mean_luma(&base_corner);
    let corner_after = mean_luma(&vignetted_corner);
    println!(
        "vignette 80: corner luma {corner_before:.1} -> {corner_after:.1}; center changed={}",
        diff(&base_center, &vignetted_center).0
    );
    assert!(corner_after > corner_before + 2.0, "边角应明显提亮");
    assert_eq!(
        diff(&base_center, &vignetted_center).0,
        0,
        "中央亮度保持稳定"
    );
    set(&service, RawOverrides::default(), LensManuals::default());
    let vignette_reset = tile(&service, corner.0, corner.1, corner.2, corner.3);
    assert_eq!(diff(&base_corner, &vignette_reset).0, 0, "复位暗角回到基线");

    // 3) 手动去紫边：在强紫边/色块邻域产生受控变化并保留大块颜色；复位回到基线。
    set(
        &service,
        RawOverrides::default(),
        LensManuals {
            defringe: Some(100),
            ..LensManuals::default()
        },
    );
    let mut defringe_changed = 0usize;
    for (name, region, base) in [
        ("fringe", fringe, &base_fringe),
        ("color", color, &base_color),
        ("edge", edge, &base_edge),
        ("corner", corner, &base_corner),
        ("center", center, &base_center),
    ] {
        let after = tile(&service, region.0, region.1, region.2, region.3);
        let (changed, max) = diff(base, &after);
        println!(
            "defringe tile {name} ({},{},{},{}): changed={changed} max={max}",
            region.0, region.1, region.2, region.3
        );
        defringe_changed += changed;
    }
    assert!(defringe_changed > 0, "去紫边应在色边/色块邻域产生可测变化");
    set(&service, RawOverrides::default(), LensManuals::default());
    let defringe_reset = tile(&service, color.0, color.1, color.2, color.3);
    assert_eq!(
        diff(&base_color, &defringe_reset).0,
        0,
        "复位去紫边回到基线"
    );

    // 4) 已有依赖源位置的编辑时，切换畸变受阻并保留当前编辑与历史。
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Crop(Some(CropRect {
                x: 120,
                y: 100,
                width: 3000,
                height: 2000,
            }))],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let revision_before = service.revision().unwrap();
    let error = service
        .set_raw_develop(
            RawOverrides::default(),
            LensManuals {
                distortion_correction: Some(true),
                ..LensManuals::default()
            },
        )
        .unwrap_err();
    println!("distortion with crop: {error:?}");
    assert!(matches!(
        error,
        ServiceError::Fault("raw_develop.distortion_conflicts_with_edits")
    ));
    assert_eq!(
        service.revision().unwrap(),
        revision_before,
        "受阻不产生新修订"
    );
    assert!(service.document().unwrap().crop.is_some(), "构图保留");
    service.undo().unwrap();
    assert!(
        service.document().unwrap().crop.is_none(),
        "撤销后恢复无位置编辑"
    );

    // 5) 修改后保存重开：显影段与镜头手动项保留，画面一致。
    set(
        &service,
        RawOverrides::default(),
        LensManuals {
            distortion_correction: Some(true),
            vignette: Some(60),
            defringe: Some(40),
            ..LensManuals::default()
        },
    );
    let confirmed = service.committed().unwrap();
    let eff = service.document().unwrap().raw_develop.unwrap().effective();
    println!("persisted effective: {eff:?}");
    assert!(eff.distortion_correction);
    assert_eq!(eff.vignette, 60);
    assert_eq!(eff.defringe, 40);
    let before_close = tile(&service, color.0, color.1, color.2, color.3);
    let flush = service.flush_saves(Duration::from_secs(4));
    println!("flush state: {flush:?} revision={:?}", service.revision());
    service.close_archive().unwrap();
    drop(service);

    let reopened = EditorService::new();
    reopened.attach_archive(&dir.join("data")).unwrap();
    reopened.open(&path).unwrap();
    println!(
        "reopened note={:?} rev={:?}",
        reopened.archive_note(),
        reopened.revision()
    );
    let doc = reopened.document().unwrap();
    let seg = doc.raw_develop.as_ref().expect("重开应接回显影段");
    let re_eff = seg.effective();
    println!("reopened effective: {re_eff:?}");
    assert!(re_eff.distortion_correction);
    assert_eq!(re_eff.vignette, 60);
    assert_eq!(re_eff.defringe, 40);
    let after_reopen = tile(&reopened, color.0, color.1, color.2, color.3);
    assert_eq!(
        diff(&before_close, &after_reopen).0,
        0,
        "重开后同一位置画面一致"
    );

    // 6) 预览与出片共用配方：100% 取片与全尺寸无损 PNG 对应区域逐字节一致。
    let out = dir.join("lens-parity.png");
    let task = match reopened
        .submit_export(ExportSpec {
            snapshot: confirmed,
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    reopened
        .run_export(task.id)
        .expect("带镜头手动项的成片应可导出");
    let decoded = image::open(&out).unwrap().to_rgba8();
    let region = (300u32, 3500u32, 96u32, 80u32);
    let parity_tile = tile(&reopened, region.0, region.1, region.2, region.3);
    let mut worst = 0i32;
    for py in 0..region.3 {
        for px in 0..region.2 {
            let tile_idx = ((py * region.2 + px) * 4) as usize;
            let src = decoded.get_pixel(region.0 + px, region.1 + py).0;
            for channel in 0..4 {
                let delta = (i32::from(parity_tile.pixels.rgba[tile_idx + channel])
                    - i32::from(src[channel]))
                .abs();
                worst = worst.max(delta);
            }
        }
    }
    println!("lens parity worst channel delta = {worst}");
    // GPU 区域链与 CPU 成片在暗角/去紫边浮点算子后允许显示量化边界的 1 级舍入差；
    // 配方、算子语义与顺序同源，超过 1 级即视为不一致。
    assert!(
        worst <= 1,
        "带镜头校正/暗角/去紫边的 100% 取片与成片应一致（实测最大差 {worst}）"
    );

    reopened.close_archive().unwrap();
    drop(reopened);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
#[ignore = "需要本机 RAW 样片（datasets/raw-samples/_DSC3505.NEF）"]
fn unsupported_lens_sample_reports_capability_state() {
    let service = EditorService::new();
    service.open(&sample("_DSC3505.NEF")).unwrap();
    let dev = service.open_info().unwrap().develop_info.unwrap();
    println!(
        "_DSC3505: lens_supported={} state={:?}",
        dev.lens_correction_supported, dev.lens_correction_state
    );
    assert!(
        !dev.lens_correction_supported,
        "该样片解码器不支持单独镜头校正"
    );
    assert_eq!(dev.lens_correction_state, LensCorrectionState::Unknown);
    assert!(!dev.lateral_ca_supported);
}

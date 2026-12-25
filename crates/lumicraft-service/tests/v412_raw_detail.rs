//! V4-12/4 · 真 RAW 的显影细节独立性与 100% 末值核对。
//!
//! 依赖本机样片（`datasets/proto-photos/_DSC3073.NEF` 与同拍 `_DSC3073.JPG`），标
//! `#[ignore]`：`cargo test -p lumicraft-service --test v412_raw_detail -- --ignored --nocapture`

#![cfg(target_os = "macos")]
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_range_loop,
    clippy::chunks_exact_to_as_chunks,
    reason = "真机样片核对：坐标/阈值与逐像素比较是判据"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{LensManuals, ParamValue, RawOverrides, RenderTarget};
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewFrame, ViewportSignature,
};

static INTENT: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn raw_path() -> PathBuf {
    repo_root().join("datasets/proto-photos/_DSC3073.NEF")
}

fn jpeg_path() -> PathBuf {
    repo_root().join("datasets/proto-photos/_DSC3073.JPG")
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

/// 100% 裁后成片局部（Region 目标，1:1 不重采样）。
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
        .expect("局部取片应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).expect("局部取片应可执行")
}

struct Diff {
    changed: usize,
    max_delta: i32,
    mean_abs: f64,
}

fn diff(a: &PreviewFrame, b: &PreviewFrame) -> Diff {
    assert_eq!(a.pixels.rgba.len(), b.pixels.rgba.len());
    let mut changed = 0usize;
    let mut max_delta = 0i32;
    let mut sum = 0f64;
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
            sum += f64::from(delta);
        }
        if pixel_changed {
            changed += 1;
        }
    }
    Diff {
        changed,
        max_delta,
        mean_abs: sum / a.pixels.rgba.len() as f64,
    }
}

/// 邻差均方根（通道 0/1/2 平均）：粗略衡量颗粒与细纹。
fn roughness(frame: &PreviewFrame) -> f64 {
    let width = frame.pixels.width as usize;
    let height = frame.pixels.height as usize;
    let mut sum = 0f64;
    let mut count = 0f64;
    for y in 0..height {
        for x in 0..width.saturating_sub(1) {
            let here = (y * width + x) * 4;
            let next = here + 4;
            for channel in 0..3 {
                let d = f64::from(frame.pixels.rgba[here + channel])
                    - f64::from(frame.pixels.rgba[next + channel]);
                sum += d * d;
                count += 1.0;
            }
        }
    }
    (sum / count).sqrt()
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

fn set_raw(service: &EditorService, overrides: RawOverrides, lens: LensManuals) {
    service.set_raw_develop(overrides, lens).unwrap();
    service.commit().unwrap();
}

fn set_param(service: &EditorService, key: &str, value: f32) {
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

fn label(frame: &PreviewFrame) -> (u32, u32) {
    (frame.pixels.width, frame.pixels.height)
}

#[test]
#[ignore = "需要本机 RAW/同拍 JPEG 样片（datasets/proto-photos/_DSC3073.*）"]
fn raw_develop_controls_are_independent_and_reversible_at_100_percent() {
    let service = EditorService::new();
    service.open(&raw_path()).expect("打开真 RAW");
    let info = service.open_info().unwrap();
    let dev = info.develop_info.expect("RAW 显影能力回执");
    println!(
        "caps: decoder={} wb={:?} highlight_supported={} highlight_default={} lum_nr_supported={} lum_default={} color_nr_supported={} color_default={} sharpen_supported={} sharpen_default={}",
        dev.decoder,
        dev.wb_basis,
        dev.highlight_recovery_supported,
        dev.highlight_recovery_default,
        dev.luminance_denoise_supported,
        dev.luminance_denoise_default,
        dev.color_denoise_supported,
        dev.color_denoise_default,
        dev.sharpen_supported,
        dev.sharpen_default,
    );
    service.commit().expect("提交基线");

    // 100% 区域：暗部皮革（颗粒/细节）、FE2 字与皮革边（纹理边线）、左上白背景（亮部）。
    let dark = (1300u32, 1900u32, 128u32, 128u32);
    let detail = (1760u32, 1260u32, 160u32, 128u32);
    let highlight = (2500u32, 500u32, 160u32, 128u32);

    let base_dark = tile(&service, dark.0, dark.1, dark.2, dark.3);
    let base_detail = tile(&service, detail.0, detail.1, detail.2, detail.3);
    let base_highlight = tile(&service, highlight.0, highlight.1, highlight.2, highlight.3);
    println!(
        "baseline 100%: dark={:?} rough={:.3} luma={:.1}; detail={:?} rough={:.3}; highlight={:?} luma={:.1}",
        label(&base_dark),
        roughness(&base_dark),
        mean_luma(&base_dark),
        label(&base_detail),
        roughness(&base_detail),
        label(&base_highlight),
        mean_luma(&base_highlight),
    );

    // 1) 高光恢复：默认开 → 显式关闭 → 回到本片初值，像素变化与恢复。
    assert!(
        dev.highlight_recovery_supported,
        "样片应支持单独控制高光恢复"
    );
    let default_on = dev.highlight_recovery_default;
    set_raw(
        &service,
        RawOverrides {
            highlight_recovery: Some(!default_on),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let flipped_highlight = tile(&service, highlight.0, highlight.1, highlight.2, highlight.3);
    let d = diff(&base_highlight, &flipped_highlight);
    println!(
        "highlight recovery flipped: changed={} max={} mean={:.3}",
        d.changed, d.max_delta, d.mean_abs
    );
    assert!(
        d.changed > 0 && d.max_delta > 0,
        "切换高光恢复必须改变亮部画面"
    );
    // 回到本片初值（与初值相同的显式值归一为继承）。
    set_raw(
        &service,
        RawOverrides {
            highlight_recovery: Some(default_on),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let restored_highlight = tile(&service, highlight.0, highlight.1, highlight.2, highlight.3);
    assert_eq!(
        diff(&base_highlight, &restored_highlight).changed,
        0,
        "复位高光恢复后亮部画面应回到基线"
    );

    // 2) 基础降噪与锐化：逐项改动暗部/纹理画面，复位逐项回到基线。
    assert!(
        dev.luminance_denoise_supported,
        "样片应支持单独调节亮度降噪"
    );
    let baseline_rough_dark = roughness(&base_dark);
    set_raw(
        &service,
        RawOverrides {
            luminance_denoise: Some(80),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let lum_denoised = tile(&service, dark.0, dark.1, dark.2, dark.3);
    let lum_diff = diff(&base_dark, &lum_denoised);
    let lum_rough = roughness(&lum_denoised);
    println!(
        "luminance denoise 80: changed={} max={} rough {:.3} -> {:.3}",
        lum_diff.changed, lum_diff.max_delta, baseline_rough_dark, lum_rough
    );
    assert!(lum_diff.changed > 0, "亮度降噪必须进入 100% 画面");
    set_raw(
        &service,
        RawOverrides {
            luminance_denoise: Some(dev.luminance_denoise_default),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let lum_reset = tile(&service, dark.0, dark.1, dark.2, dark.3);
    assert_eq!(
        diff(&base_dark, &lum_reset).changed,
        0,
        "复位亮度降噪回到基线"
    );

    assert!(dev.color_denoise_supported, "样片应支持单独调节彩色降噪");
    set_raw(
        &service,
        RawOverrides {
            color_denoise: Some(0),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let color_off = tile(&service, dark.0, dark.1, dark.2, dark.3);
    let color_diff = diff(&base_dark, &color_off);
    println!(
        "color denoise default -> 0: changed={} max={} mean={:.3}",
        color_diff.changed, color_diff.max_delta, color_diff.mean_abs
    );
    assert!(color_diff.changed > 0, "关闭基础彩色降噪必须改变暗部画面");
    set_raw(
        &service,
        RawOverrides {
            color_denoise: Some(dev.color_denoise_default),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let color_reset = tile(&service, dark.0, dark.1, dark.2, dark.3);
    assert_eq!(
        diff(&base_dark, &color_reset).changed,
        0,
        "复位彩色降噪回到基线"
    );

    assert!(dev.sharpen_supported, "样片应支持单独调节基础锐化");
    set_raw(
        &service,
        RawOverrides {
            sharpen: Some(0),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let sharpen_off = tile(&service, detail.0, detail.1, detail.2, detail.3);
    let sharpen_diff = diff(&base_detail, &sharpen_off);
    let sharp_rough = roughness(&sharpen_off);
    println!(
        "base sharpen 100 -> 0: changed={} max={} rough {:.3} -> {:.3}",
        sharpen_diff.changed,
        sharpen_diff.max_delta,
        roughness(&base_detail),
        sharp_rough
    );
    assert!(
        sharpen_diff.changed > 0,
        "基础锐化开关必须改变 100% 纹理画面"
    );
    set_raw(
        &service,
        RawOverrides {
            sharpen: Some(dev.sharpen_default),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let sharpen_reset = tile(&service, detail.0, detail.1, detail.2, detail.3);
    assert_eq!(
        diff(&base_detail, &sharpen_reset).changed,
        0,
        "复位基础锐化回到基线"
    );

    // 3) 额外细节（光色）独立于基础显影：关闭基础锐化后打开额外锐化，仍能改变细节；撤销/重做恢复。
    set_raw(
        &service,
        RawOverrides {
            sharpen: Some(0),
            ..RawOverrides::default()
        },
        LensManuals::default(),
    );
    let base_off_detail = tile(&service, detail.0, detail.1, detail.2, detail.3);
    set_param(&service, "detail.sharpen", 0.6);
    let extra_detail = tile(&service, detail.0, detail.1, detail.2, detail.3);
    let extra_diff = diff(&base_off_detail, &extra_detail);
    println!(
        "extra sharpen 0.6 with base off: changed={} max={} rough {:.3} -> {:.3}",
        extra_diff.changed,
        extra_diff.max_delta,
        roughness(&base_off_detail),
        roughness(&extra_detail)
    );
    assert!(extra_diff.changed > 0, "额外锐化应独立于基础锐化生效");
    service.undo().expect("撤销额外锐化");
    let undone = tile(&service, detail.0, detail.1, detail.2, detail.3);
    assert_eq!(
        diff(&base_off_detail, &undone).changed,
        0,
        "撤销回到无额外锐化画面"
    );
    service.redo().expect("重做额外锐化");
    let redone = tile(&service, detail.0, detail.1, detail.2, detail.3);
    assert!(
        diff(&extra_detail, &redone).changed == 0,
        "重做恢复额外锐化画面"
    );
    service.undo().expect("再次撤销额外锐化");
    set_raw(&service, RawOverrides::default(), LensManuals::default());
    let back = tile(&service, detail.0, detail.1, detail.2, detail.3);
    assert_eq!(
        diff(&base_detail, &back).changed,
        0,
        "清空显影覆盖回到默认基线"
    );

    // 4) 同拍 JPEG 对照：同一区域的可辨细节与来源差异（JPEG 不走进显影链）。
    let jpeg_service = EditorService::new();
    jpeg_service.open(&jpeg_path()).expect("打开同拍 JPEG");
    assert!(
        jpeg_service.open_info().unwrap().develop_info.is_none(),
        "JPEG 不应有显影能力回执"
    );
    jpeg_service.commit().unwrap();
    let jpeg_dark = tile(&jpeg_service, dark.0, dark.1, dark.2, dark.3);
    let jpeg_detail = tile(&jpeg_service, detail.0, detail.1, detail.2, detail.3);
    println!(
        "paired JPEG 100%: dark rough={:.3} luma={:.1}; detail rough={:.3}; raw baseline dark rough={:.3} detail rough={:.3}",
        roughness(&jpeg_dark),
        mean_luma(&jpeg_dark),
        roughness(&jpeg_detail),
        baseline_rough_dark,
        roughness(&base_detail),
    );
    assert!(
        diff(&base_dark, &jpeg_dark).changed > 0,
        "RAW 显影与同拍 JPEG 直出在暗部像素不同（来源可辨）"
    );
}

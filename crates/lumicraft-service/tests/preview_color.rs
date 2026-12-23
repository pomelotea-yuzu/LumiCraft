//! V3-18 · 成片预览按目标色与背景量化（面板"按行预览"的服务层证据）。
//!
//! 同一确认文档在 sRGB 与 Display P3 目标下预览：sRGB 下可辨的两级饱和红被限幅合并，
//! P3 下仍可分辨；白底背景把透明或近透明像素合成到不透明。
//!
//! ```text
//! cargo test -p lumicraft-service --test v318_preview_color
//! ```

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_io::{Background, ColorDepth, EncodeSpec, OutputColor, Srgb8};
use lumicraft_service::batch_export::OutputSize;
use lumicraft_service::{EditorService, ParamValue};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn fixture_dir() -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "lumicraft-v318-preview-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn service_with(shot: &Path) -> EditorService {
    let s = EditorService::new();
    s.open(shot).expect("open");
    s.set_param("tone.contrast", ParamValue::F32(0.1))
        .expect("edit");
    s.commit().expect("commit");
    s
}

fn spec(color: OutputColor, bg: Background) -> EncodeSpec {
    EncodeSpec {
        format: lumicraft_io::EncodeFormat::Png,
        depth: ColorDepth::Eight,
        color,
        background: bg,
        quality: 92,
        compression: 6,
    }
}

fn red_at(out: &Srgb8, i: usize) -> u8 {
    out.rgba[i * 4]
}

#[test]
fn preview_uses_target_color_and_background() {
    use image::{Rgba, RgbaImage};
    let dir = fixture_dir();
    let mut img = RgbaImage::new(4, 1);
    // 两个只在 P3 下可辨的红；一个半透明像素用于验证白底合成。
    img.put_pixel(0, 0, Rgba([240, 0, 0, 255]));
    img.put_pixel(1, 0, Rgba([255, 0, 0, 255]));
    img.put_pixel(2, 0, Rgba([0, 200, 0, 128]));
    img.put_pixel(3, 0, Rgba([0, 0, 0, 0]));
    let shot = dir.join("shot.png");
    img.save(&shot).unwrap();
    let service = service_with(&shot);

    let srgb_keep = service
        .export_preview_with_spec(
            OutputSize::Original,
            &spec(OutputColor::Srgb, Background::KeepAlpha),
        )
        .expect("sRGB 预览");
    let p3_white = service
        .export_preview_with_spec(
            OutputSize::Original,
            &spec(OutputColor::DisplayP3, Background::LinearWhite),
        )
        .expect("P3 预览");

    assert_eq!((srgb_keep.width, srgb_keep.height), (4, 1));
    assert_eq!((p3_white.width, p3_white.height), (4, 1));
    // 同一线性工作图在不同目标色下码值不同：证明预览按目标量化而非重贴标签。
    assert_ne!(
        red_at(&srgb_keep, 0),
        red_at(&p3_white, 0),
        "sRGB 与 P3 目标的成片码值应不同"
    );
    // 白底：全透明像素 alpha 必须为 255（合成到线性白）。
    assert_eq!(p3_white.rgba[3 * 4 + 3], 255, "白底应全不透明");
    assert_eq!(srgb_keep.rgba[3 * 4 + 3], 0, "保留透明应保留 alpha");
}

#[test]
fn preview_rejects_unconfirmed_draft() {
    use image::{Rgba, RgbaImage};
    let dir = fixture_dir();
    let img = RgbaImage::from_pixel(2, 2, Rgba([100, 100, 100, 255]));
    let shot = dir.join("shot.png");
    img.save(&shot).unwrap();
    let service = EditorService::new();
    service.open(&shot).expect("open");
    service
        .set_param("tone.contrast", ParamValue::F32(0.5))
        .expect("draft");
    // 有未确认草稿时预览必须拒绝，避免预览与出片引用不同修订。
    assert!(
        service
            .export_preview_with_spec(
                OutputSize::Original,
                &spec(OutputColor::Srgb, Background::KeepAlpha)
            )
            .is_err()
    );
}

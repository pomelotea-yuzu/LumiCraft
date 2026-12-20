//! V3-20 · 参考图会话：外部只读文件、取景帧与取色。
//! 夹具锁定：不建版本/不改会话、帧可渲染、取色按坐标、关闭后失效、换路径内容变化需重选。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::RenderTarget;
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-v320-ref-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn write_png(path: &PathBuf, seed: u8) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(32, 32, |x, y| {
        image::Rgba([seed + x as u8 * 4, 40 + y as u8 * 4, 200, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn reference_open_frame_sample_and_close() {
    let d = dir("flow");
    let path = d.join("reference.png");
    write_png(&path, 20);
    let service = EditorService::new();
    // 参考会话不依赖主编辑会话，也不改它。
    let opened = service.reference_open(&path).unwrap();
    assert_eq!(opened.width, 32);
    assert_eq!(opened.height, 32);
    assert!(!service.reference_active(opened.session_id + 1));

    let png = service
        .reference_frame(
            opened.session_id,
            RenderTarget::Fit {
                width: 64,
                height: 64,
            },
        )
        .unwrap();
    assert!(!png.is_empty(), "参考帧应可渲染为 PNG");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

    let sample = service
        .reference_sample(opened.session_id, 16, 16, 0)
        .unwrap()
        .expect("已渲染帧可取色");
    assert_eq!(sample.space, "sRGB");
    assert!(sample.b > sample.r, "参考图偏蓝，色样应保持该倾向");

    service.reference_close(opened.session_id);
    assert!(!service.reference_active(opened.session_id));
    assert!(
        service
            .reference_sample(opened.session_id, 0, 0, 0)
            .is_err()
    );
}

#[test]
fn reference_open_does_not_touch_editing_session() {
    let d = dir("isolate");
    let path = d.join("reference.png");
    write_png(&path, 10);
    let service = EditorService::new();
    assert!(service.document().is_none());
    let opened = service.reference_open(&path).unwrap();
    assert!(service.document().is_none(), "参考图不应建立编辑会话或版本");
    service.reference_close(opened.session_id);
}

#[test]
fn match_analysis_uses_pre_match_target_and_reference() {
    let d = dir("match");
    let target_path = d.join("target.png");
    let reference_path = d.join("reference.png");
    write_png(&target_path, 20);
    write_png(&reference_path, 40);
    let service = EditorService::new();
    service.attach_archive(&d).unwrap();
    service.open(&target_path).unwrap();
    let opened = service.reference_open(&reference_path).unwrap();
    // 先渲染参考帧，分析需要缓存的线性工作图。
    service
        .reference_frame(opened.session_id, lumicraft_core::RenderTarget::Full)
        .unwrap();
    let analysis = service.reference_match_analyze(opened.session_id).unwrap();
    // 两图色相方向相同、亮度不同：明暗应有可用建议，色调/饱和度因纯色图可能不可用。
    assert!(
        analysis.luminance_available != lumicraft_core::SuggestionAvailability::NoTonalRange
            || analysis.luminance.is_some(),
        "梯度色卡应给出明暗建议"
    );
}

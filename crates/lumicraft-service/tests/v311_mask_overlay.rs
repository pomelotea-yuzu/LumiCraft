//! V3-11 · 蒙版权重覆盖预览：与成像共用 CompiledMasks 求值器。
//!
//! 线性渐变（左 0 → 右 1）的覆盖预览左右亮度递增；无蒙版段返回空预览；
//! 指定 mask_index 只看该蒙版。不写编辑、不进存档、不影响成像身份。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::cast_precision_loss,
    clippy::doc_markdown,
    clippy::assert_is_empty,
    reason = "服务集成测试，panic 即取证失败；像素索引 cast 安全"
)]

use std::path::PathBuf;

use image::{DynamicImage, ImageBuffer, Rgba};
use lumicraft_core::{
    BlendOp, ComponentGeometry, EdgeAdjust, GradientEnd, ManualMask, ManualMaskSegment,
    MaskComponent, ParamSet,
};
use lumicraft_service::EditorService;

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v311-overlay-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(path: &PathBuf) {
    let raw = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(32, 16, |x, y| {
        Rgba([(x * 8) as u8, (y * 16) as u8, 128, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn linear_segment() -> ManualMaskSegment {
    let component = MaskComponent {
        id: 1,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Linear {
            start: GradientEnd { x: 0.0, y: 0.0 },
            end: GradientEnd { x: 32.0, y: 0.0 },
        },
    };
    let mask = ManualMask {
        id: 1,
        name: "渐变".to_string(),
        enabled: true,
        components: vec![component],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    };
    ManualMaskSegment::new(vec![mask])
}

#[test]
fn overlay_weight_increases_left_to_right_and_empty_is_signaled() {
    let dir = temp_dir("weights");
    let src = dir.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service.open(&src).unwrap();

    // 无蒙版：空预览（width=0），不报错。
    let empty = service.mask_overlay("gray", None).unwrap();
    assert_eq!(empty.width, 0);
    assert!(empty.rgba.is_empty());

    // 建段（草稿即可，覆盖预览读草稿）。
    service.set_manual_masks(Some(linear_segment())).unwrap();
    let overlay = service.mask_overlay("gray", Some(0)).unwrap();
    assert!(overlay.width > 0 && overlay.height > 0);
    assert_eq!(
        overlay.rgba.len(),
        overlay.width as usize * overlay.height as usize * 4
    );

    // 灰度权重左暗右亮：取上排左右像素的 R 通道。
    let w = overlay.width as usize;
    let row = 1usize;
    let left = overlay.rgba[(row * w) * 4] as u32;
    let right = overlay.rgba[(row * w + w - 1) * 4] as u32;
    assert!(right > left + 40, "左={left} 右={right} 权重应递增");

    // 覆盖预览不写编辑：文档段仍在草稿，成像身份未被提交推进。
    let rev_before = service.revision();
    let _ = service.mask_overlay("color", None).unwrap();
    assert_eq!(service.revision(), rev_before, "覆盖预览只读，不推进修订");
}

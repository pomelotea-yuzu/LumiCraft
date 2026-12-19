//! V3-15/1.2 · 逐人范围绑定、覆盖预览、补擦与保护的位置一致性。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{BrushStroke, GradientEnd};
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v315-range-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(16, 16, |x, y| {
        image::Rgba([120 + x as u8, 90 + y as u8, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn fixture_service(root: &Path) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    (service, source)
}

fn stroke(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.2,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

#[test]
fn hand_drawn_range_binds_to_entry_and_overlay_matches_position() {
    let root = dir("bind");
    let (service, _) = fixture_service(&root);

    // 手绘一块皮肤范围（16×16 图上中心 4,4 附近）。
    let covered = service
        .paint_portrait_cover(&[stroke(4.0, 4.0, 3.0)], false)
        .unwrap();
    // 绑定到新条目，返回稳定 ID。
    let (entry_id, _) = service
        .bind_portrait_range("", "p-alice", &covered.object_id, false)
        .unwrap();
    assert!(entry_id.starts_with("portrait-"));
    let doc = service.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(
        entry.skin_object_id.as_deref(),
        Some(covered.object_id.as_str())
    );
    assert_eq!(entry.person_object_id, "p-alice");

    // 覆盖预览：笔刷落点 (4,4) 有权重，远处为零；灰度模式 alpha 恒 255。
    let overlay = service.portrait_overlay(&entry_id, "gray").unwrap();
    assert!(overlay.width > 0 && overlay.height > 0);
    // 覆盖网格按 S 比例取样：笔刷 (4,4) 落在 16×16 图的 (4/16, 4/16) 处。
    let bx = (4.0 / 16.0 * overlay.width as f32) as usize;
    let by = (4.0 / 16.0 * overlay.height as f32) as usize;
    let at = (by * overlay.width as usize + bx) * 4;
    let corner = 0usize;
    assert!(overlay.rgba[at] > 0, "笔刷落点应有覆盖权重");
    assert_eq!(overlay.rgba[corner], 0, "角落应无覆盖权重（灰度=权重）");
}

#[test]
fn protection_binds_and_stale_source_is_rejected() {
    let root = dir("protect");
    let (service, _) = fixture_service(&root);

    let skin = service
        .paint_portrait_cover(&[stroke(8.0, 8.0, 4.0)], false)
        .unwrap();
    let protection = service
        .paint_portrait_cover(&[stroke(2.0, 2.0, 2.0)], true)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", "p-bob", &skin.object_id, false)
        .unwrap();
    service
        .bind_portrait_range(&entry_id, "p-bob", &protection.object_id, true)
        .unwrap();
    let doc = service.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert!(entry.protection_object_id.is_some());
    // 皮肤引用未被保护绑定覆盖。
    assert_eq!(
        entry.skin_object_id.as_deref(),
        Some(skin.object_id.as_str())
    );

    // 换源后旧源的对象必须被拒绝（来源核对 fail closed）。
    let other = root.join("other.png");
    let different = RgbaImage::from_fn(16, 16, |x, y| {
        image::Rgba([200 + x as u8, 10 + y as u8, 5, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(different)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(&other, bytes).unwrap();
    service.open_group(std::slice::from_ref(&other)).unwrap();
    let result = service.bind_portrait_range("", "p-bob", &skin.object_id, false);
    assert!(result.is_err(), "来源不符的范围对象不得绑定");
}

#[test]
fn unbound_entry_overlay_is_transparent() {
    let root = dir("empty");
    let (service, _) = fixture_service(&root);
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![lumicraft_core::PortraitEntry::new(
            "e-1".to_string(),
            "p-1".to_string(),
        )],
    };
    service.apply_portrait(Some(segment)).unwrap();
    let overlay = service.portrait_overlay("e-1", "gray").unwrap();
    assert_eq!(overlay.width, 0, "未绑定范围时返回全透明空图");
}

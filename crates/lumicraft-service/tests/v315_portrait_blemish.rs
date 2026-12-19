//! V3-15 补齐 · 逐人瑕疵候选检测的服务接线与绑定。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::nonminimal_bool,
    clippy::len_zero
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
        "lumicraft-v315-blemish-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

/// 64×64 淡色底 + 中心暗斑（痘印色沉）。
fn spotted_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        let dark = (x as i32 - 32).pow(2) + (y as i32 - 32).pow(2) <= 25;
        if dark {
            image::Rgba([95, 82, 78, 255])
        } else {
            image::Rgba([180, 180, 180, 255])
        }
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn plain_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 64, |_, _| image::Rgba([180, 180, 180, 255]));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn fixture_service(root: &Path, bytes: Vec<u8>) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fs::write(&source, bytes).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    (service, source)
}

fn full_cover() -> BrushStroke {
    BrushStroke {
        erase: false,
        radius: 90.0,
        feather: 0.05,
        paths: vec![vec![GradientEnd { x: 32.0, y: 32.0 }]],
    }
}

#[test]
fn suggest_binds_entry_source_revision_and_detects_spot() {
    let root = dir("detect");
    let (service, _) = fixture_service(&root, spotted_png());
    let cover = service
        .paint_portrait_cover(&[full_cover()], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", "p-alice", &cover.object_id, false)
        .unwrap();

    let wire = service.suggest_blemishes(&entry_id).unwrap();
    assert_eq!(wire.entry_id, entry_id);
    assert_eq!(wire.person_object_id, "p-alice");
    assert_eq!(wire.skin_object_id, cover.object_id);
    assert_ne!(wire.source_hex, "");
    assert!(wire.revision >= 1);
    assert_ne!(wire.candidates.len(), 0, "暗斑应检出候选");
    let center = &wire.candidates[0];
    assert!((center.x - 32.5).abs() <= 6.0, "候选落在暗斑附近");
    assert!((center.y - 32.5).abs() <= 6.0);
    assert!(center.radius >= 2);
    assert!(center.id.starts_with("b:"));
}

#[test]
fn plain_skin_has_no_candidates() {
    let root = dir("plain");
    let (service, _) = fixture_service(&root, plain_png());
    let cover = service
        .paint_portrait_cover(&[full_cover()], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", "p-alice", &cover.object_id, false)
        .unwrap();
    let wire = service.suggest_blemishes(&entry_id).unwrap();
    assert!(wire.candidates.is_empty(), "均匀皮肤不应提示瑕疵");
}

#[test]
fn missing_entry_or_skin_is_refused() {
    let root = dir("missing");
    let (service, _) = fixture_service(&root, spotted_png());
    assert!(service.suggest_blemishes("nope").is_err());
    // 有条目但没绑皮肤范围：拒绝，不静默当空。
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![lumicraft_core::PortraitEntry::new(
            "e1".to_string(),
            "p-alice".to_string(),
        )],
    };
    service.apply_portrait(Some(segment)).unwrap();
    assert!(service.suggest_blemishes("e1").is_err());
}

#[test]
fn source_change_invalidates_bound_cover() {
    let root = dir("source");
    let (service, _) = fixture_service(&root, spotted_png());
    let cover = service
        .paint_portrait_cover(&[full_cover()], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", "p-alice", &cover.object_id, false)
        .unwrap();
    assert!(service.suggest_blemishes(&entry_id).is_ok());

    // 换源：旧皮肤范围对象来源不符，候选必须 fail closed。
    let other = root.join("other.png");
    let different = RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba([180 + x as u8 / 4, 10 + y as u8, 5, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(different)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(&other, bytes).unwrap();
    service.open_group(std::slice::from_ref(&other)).unwrap();
    assert!(service.suggest_blemishes(&entry_id).is_err());
}

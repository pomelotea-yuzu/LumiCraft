//! V3-15/3.1 · 逐人强度同步补丁：只携带强度、不含身份/范围/保护，跨图应用保留目标专属编辑。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::default_trait_access
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{PortraitEntry, PortraitPatch, TextureParams, ToneParams};
use lumicraft_service::{AdjustmentPatch, EditorService};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v315-sync-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_service(root: &Path, name: &str) -> (EditorService, PathBuf) {
    let source = root.join(name);
    let image = RgbaImage::from_fn(16, 16, |x, y| {
        image::Rgba([120 + x as u8, 90 + y as u8, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(&source, bytes).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    (service, source)
}

fn entry(id: &str, person: &str) -> PortraitEntry {
    PortraitEntry {
        entry_id: id.to_string(),
        person_object_id: person.to_string(),
        enabled: true,
        texture_enabled: true,
        tone_enabled: true,
        light_enabled: true,
        texture: TextureParams { smooth: 0.4 },
        tone: ToneParams::identity(),
        light: Default::default(),
        restore_strokes: Vec::new(),
        skin_object_id: Some("ref-skin-object".to_string()),
        protection_object_id: Some("ref-protect-object".to_string()),
        features: None,
        blemish_repair_ids: Vec::new(),
    }
}

#[test]
fn portrait_patch_roundtrips_and_applies_to_repicked_target_entry() {
    let root = dir("patch");
    let (service, _) = fixture_service(&root, "ref.png");

    // 参考版本里一人的强度，只捕获肤色组。
    let mut ref_entry = entry("ref-entry", "ref-person");
    ref_entry.tone = ToneParams {
        reduce_red: 0.7,
        ..ToneParams::identity()
    };
    let patch = PortraitPatch::capture(&ref_entry, false, true, false);

    // 补丁经 v5 信封 JSON 往返后仍只含强度。
    let envelope = AdjustmentPatch::v5(patch.clone());
    let json = lumicraft_service::patch::to_json(&envelope).unwrap();
    lumicraft_service::patch::validate(&envelope).unwrap();
    assert!(!json.contains("ref-entry"));
    assert!(!json.contains("ref-person"));
    assert!(!json.contains("ref-skin-object"));
    assert!(!json.contains("ref-protect-object"));
    let back = lumicraft_service::patch::from_json(&json).unwrap();
    assert_eq!(back.portrait, Some(patch.clone()));

    // 目标版本已有自己的条目（重选人确认），应用补丁只改强度。
    let mut target = entry("dst-entry", "dst-person");
    target.skin_object_id = Some("dst-skin-object".to_string());
    target.protection_object_id = Some("dst-protect-object".to_string());
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![target],
    };
    let applied = service
        .apply_portrait_patch_to(&segment, "dst-entry", &patch)
        .unwrap();
    let result = applied.find("dst-entry").unwrap();
    assert_eq!(result.tone.reduce_red, 0.7);
    assert_eq!(result.texture.smooth, 0.4, "未选组保留目标原值");
    assert_eq!(result.person_object_id, "dst-person");
    assert_eq!(result.skin_object_id.as_deref(), Some("dst-skin-object"));
    assert_eq!(
        result.protection_object_id.as_deref(),
        Some("dst-protect-object")
    );
}

#[test]
fn empty_patch_and_missing_target_are_rejected() {
    let root = dir("reject");
    let (service, _) = fixture_service(&root, "ref.png");
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![entry("dst-entry", "dst-person")],
    };
    let empty = PortraitPatch {
        texture: None,
        tone: None,
        light: None,
    };
    assert!(
        service
            .apply_portrait_patch_to(&segment, "dst-entry", &empty)
            .is_err()
    );
    let patch = PortraitPatch::capture(&entry("ref", "ref"), true, false, false);
    assert!(
        service
            .apply_portrait_patch_to(&segment, "missing", &patch)
            .is_err()
    );
}

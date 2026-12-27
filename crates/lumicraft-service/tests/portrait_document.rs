//! V3-15/1.1 · 按人文档段、稳定条目 ID、开关/单项复位、撤销重做与旧槽共存。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::default_trait_access
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    EditDocument, EffectGroup, LightParams, PORTRAIT_DOCUMENT_SCHEMA_VERSION, PortraitEntry,
    PortraitSegment, SkinSlot, TextureParams, ToneParams,
};
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-v315-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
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

fn entry(id: &str, person: &str) -> PortraitEntry {
    PortraitEntry {
        entry_id: id.to_string(),
        person_object_id: person.to_string(),
        enabled: true,
        texture_enabled: true,
        tone_enabled: true,
        light_enabled: true,
        texture: TextureParams { smooth: 0.4 },
        tone: ToneParams {
            even: 0.3,
            reduce_red: 0.0,
            cool_warm: 0.0,
            neck: 0.0,
        },
        light: LightParams::identity(),
        restore_strokes: Vec::new(),
        skin_object_id: None,
        protection_object_id: None,
        features: None,
        blemish_repair_ids: Vec::new(),
    }
}

#[test]
fn segment_commit_toggle_reset_undo_redo_and_cold_reopen() {
    let root = dir("txn");
    let (service, source) = fixture_service(&root);

    let segment = PortraitSegment {
        version: 1,
        entries: vec![entry("e-alice", "p-alice"), entry("e-bob", "p-bob")],
    };
    service.apply_portrait(Some(segment.clone())).unwrap();
    let doc = service.document().unwrap();
    assert_eq!(doc.schema, PORTRAIT_DOCUMENT_SCHEMA_VERSION);
    let stored = doc.portrait.as_ref().unwrap();
    assert_eq!(stored.entries.len(), 2);
    // 稳定 ID 定位：换人后仍指向各自条目。
    assert_eq!(stored.find("e-bob").unwrap().person_object_id, "p-bob");

    // 关掉一人的肤色组、复位另一人的肤质组，一次提交。
    let mut edited = stored.clone();
    edited.find_mut("e-alice").unwrap().tone_enabled = false;
    edited
        .find_mut("e-bob")
        .unwrap()
        .reset(EffectGroup::Texture);
    service.apply_portrait(Some(edited)).unwrap();
    let after = service.document().unwrap().portrait.clone().unwrap();
    assert!(!after.find("e-alice").unwrap().tone_enabled);
    assert!(after.find("e-bob").unwrap().texture.is_neutral());

    // 撤销回到上一笔，重做恢复。
    service.undo().unwrap();
    let undone = service.document().unwrap().portrait.clone().unwrap();
    assert!(undone.find("e-alice").unwrap().tone_enabled);
    assert_eq!(undone.find("e-bob").unwrap().texture.smooth, 0.4);
    service.redo().unwrap();
    let redone = service.document().unwrap().portrait.clone().unwrap();
    assert!(!redone.find("e-alice").unwrap().tone_enabled);

    // 冷重开后段仍在、稳定 ID 不变。
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[source]).unwrap();
    let persisted = reopened.document().unwrap().portrait.clone().unwrap();
    assert_eq!(persisted.find("e-bob").unwrap().entry_id, "e-bob");
    assert!(!persisted.find("e-alice").unwrap().tone_enabled);
}

#[test]
fn old_skin_slot_and_new_entry_coexist_only_for_different_people() {
    // 同一人物：新条目与旧槽不能同时生效。
    let mut doc = EditDocument::baseline();
    doc.skin = Some(SkinSlot {
        object_id: "skin-old".to_string(),
        provider_version: "probe".to_string(),
        person_object_id: "p-same".to_string(),
        enabled: true,
        params: Default::default(),
        strokes: Vec::new(),
        spots: Vec::new(),
    });
    doc.portrait = Some(PortraitSegment {
        version: 1,
        entries: vec![entry("e-1", "p-same")],
    });
    doc.schema = doc.effective_schema();
    assert!(
        doc.validate((16, 16), lumicraft_core::SourceKind::Ordinary)
            .is_err(),
        "同一人物新旧精修不得共存"
    );

    // 不同人物：允许共存，各自保留引用。
    let mut doc2 = EditDocument::baseline();
    doc2.skin = Some(SkinSlot {
        object_id: "skin-old".to_string(),
        provider_version: "probe".to_string(),
        person_object_id: "p-old".to_string(),
        enabled: true,
        params: Default::default(),
        strokes: Vec::new(),
        spots: Vec::new(),
    });
    doc2.portrait = Some(PortraitSegment {
        version: 1,
        entries: vec![entry("e-2", "p-new")],
    });
    doc2.schema = doc2.effective_schema();
    assert!(
        doc2.validate((16, 16), lumicraft_core::SourceKind::Ordinary)
            .is_ok(),
        "不同人物新旧精修可共存"
    );
    // 撤下旧槽后同一人物可确认新条目。
    doc2.skin = None;
    doc2.schema = doc2.effective_schema();
    assert!(
        doc2.validate((16, 16), lumicraft_core::SourceKind::Ordinary)
            .is_ok()
    );
}

#[test]
fn bad_segment_is_rejected_before_writing() {
    let root = dir("bad");
    let (service, _) = fixture_service(&root);
    let mut bad = entry("dup", "p-1");
    bad.texture.smooth = 2.0;
    let segment = PortraitSegment {
        version: 1,
        entries: vec![bad],
    };
    assert!(service.apply_portrait(Some(segment)).is_err());
    // 没有写入任何按人段。
    assert!(service.document().unwrap().portrait.is_none());
}

#[test]
fn gesture_draft_is_invisible_until_commit_and_cancel_discards() {
    let root = dir("gesture");
    let (service, _) = fixture_service(&root);
    let segment = PortraitSegment {
        version: 1,
        entries: vec![entry("e1", "p1")],
    };
    service.apply_portrait(Some(segment.clone())).unwrap();
    let rev_before = service.document().unwrap().portrait.clone().unwrap();

    // 开手势，拖动中反复草稿：确认文档不前进。
    let token = service.begin_portrait_gesture().unwrap();
    let mut dragged = segment.clone();
    dragged.find_mut("e1").unwrap().texture.smooth = 0.7;
    service.draft_portrait(token, dragged.clone()).unwrap();
    let mid = service.document().unwrap().portrait.clone().unwrap();
    assert_eq!(
        mid.find("e1").unwrap().texture.smooth,
        0.4,
        "草稿不得改确认文档"
    );

    // 末值提交：一次推进一个修订。
    let mut final_drag = dragged.clone();
    final_drag.find_mut("e1").unwrap().texture.smooth = 0.9;
    service.draft_portrait(token, final_drag).unwrap();
    let outcome = service.commit_portrait_gesture(token).unwrap();
    assert!(outcome.changed());
    let after = service.document().unwrap().portrait.clone().unwrap();
    assert_eq!(after.find("e1").unwrap().texture.smooth, 0.9, "末值应生效");
    assert_ne!(rev_before, after);

    // 取消的手势：草稿被丢弃，确认文档不变。
    let token2 = service.begin_portrait_gesture().unwrap();
    let mut cancelled = after.clone();
    cancelled.find_mut("e1").unwrap().texture.smooth = 0.1;
    service.draft_portrait(token2, cancelled).unwrap();
    service.cancel_portrait_gesture(token2).unwrap();
    let unchanged = service.document().unwrap().portrait.clone().unwrap();
    assert_eq!(unchanged, after, "取消后确认文档不变");
    assert!(
        service.commit_portrait_gesture(token2).is_err(),
        "取消后令牌失效"
    );
}

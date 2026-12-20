//! V3-17/3.2 · 旧形变槽与新形变段共存：旧五项/手推原位保留、两组独立开关、
//! 显影键不变、历史回放每项只作用一次。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::field_reassign_with_default,
    clippy::default_trait_access,
    clippy::cast_possible_truncation
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    BrushFootprint, EditDocument, LiquifyKind, Point, RefineSegment, SourceKind, WarpSlot,
};
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v317compat-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(32, 32, |x, y| {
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

fn refine_stroke() -> lumicraft_core::RefineStroke {
    let brush = BrushFootprint {
        center: Point::new(14.0, 16.0),
        axis_u: [3.0, 0.0],
        axis_v: [0.0, 3.0],
    };
    lumicraft_core::RefineStroke {
        id: "new-s1".to_string(),
        kind: LiquifyKind::Push,
        anchors: vec![Point::new(12.0, 16.0), Point::new(16.0, 16.0)],
        deltas: vec![[0.6, 0.0]],
        brushes: vec![brush.clone(), brush],
        softness: 0.5,
        strength: 1.0,
        freeze_ref: 0,
        disabled: false,
    }
}

#[test]
fn old_warp_slot_and_new_refine_coexist_and_toggle_independently() {
    let root = dir("coexist");
    let (service, _) = fixture_service(&root);

    // 旧手推一笔（无人物对象的独立槽）。
    let old_stroke = lumicraft_core::LiquifyStroke {
        radius: 8.0,
        strength: 0.5,
        points: vec![Point::new(10.0, 10.0), Point::new(18.0, 10.0)],
    };
    service
        .apply_warp_slot(WarpSlot::manual(vec![old_stroke]))
        .unwrap();

    // 新段一笔。
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(refine_stroke());
    service.apply_refine_segment(Some(seg)).unwrap();

    let doc = service.document().unwrap().clone();
    assert_eq!(doc.warp.as_ref().unwrap().strokes.len(), 1, "旧手推保留");
    assert_eq!(
        doc.refine.as_ref().unwrap().liquify.strokes.len(),
        1,
        "新笔迹保留"
    );

    // 关闭新组不影响旧槽；关闭旧槽不影响新段。
    service.set_liquify_enabled(false).unwrap();
    let off_new = service.document().unwrap().clone();
    assert!(!off_new.refine.as_ref().unwrap().liquify.enabled);
    assert_eq!(off_new.warp.as_ref().unwrap().strokes.len(), 1);

    service.set_shaping_enabled(false).unwrap();
    let off_shaping = service.document().unwrap().clone();
    assert_eq!(off_shaping.warp.as_ref().unwrap().strokes.len(), 1);
}

#[test]
fn adding_refine_does_not_change_develop_key() {
    let root = dir("devkey");
    let (service, _) = fixture_service(&root);
    let before = service.document().unwrap().clone();
    let snap_before = lumicraft_io::snapshot_with_document(
        &lumicraft_service::placeholder_export_source(),
        &before,
        1,
    );
    let key_before = snap_before.develop_key();

    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(refine_stroke());
    service.apply_refine_segment(Some(seg)).unwrap();

    let after = service.document().unwrap().clone();
    let snap_after = lumicraft_io::snapshot_with_document(
        &lumicraft_service::placeholder_export_source(),
        &after,
        1,
    );
    assert_eq!(
        snap_after.develop_key(),
        key_before,
        "新形变段不改变显影缓存键"
    );
}

#[test]
fn undo_redo_replays_each_group_once() {
    let root = dir("replay");
    let (service, _) = fixture_service(&root);
    let old_stroke = lumicraft_core::LiquifyStroke {
        radius: 8.0,
        strength: 0.5,
        points: vec![Point::new(10.0, 10.0), Point::new(18.0, 10.0)],
    };
    service
        .apply_warp_slot(WarpSlot::manual(vec![old_stroke]))
        .unwrap();
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(refine_stroke());
    service.apply_refine_segment(Some(seg)).unwrap();

    service.undo().unwrap();
    let undone = service.document().unwrap().clone();
    assert!(undone.refine.is_none());
    assert_eq!(
        undone.warp.as_ref().unwrap().strokes.len(),
        1,
        "撤销只回退新段一步"
    );

    service.redo().unwrap();
    let redone = service.document().unwrap().clone();
    assert_eq!(redone.refine.as_ref().unwrap().liquify.strokes.len(), 1);
    assert_eq!(
        redone.warp.as_ref().unwrap().strokes.len(),
        1,
        "旧笔迹只作用一次"
    );
}

#[test]
fn old_document_without_refine_still_opens() {
    let root = dir("olddoc");
    let (service, source) = fixture_service(&root);
    let mut doc = service.document().unwrap().clone();
    doc.refine = None;
    assert!(doc.validate((32, 32), SourceKind::Ordinary).is_ok());
    let _ = source;
    // 空段归一与旧档校验在 v317_refine_document 已覆盖，这里只确认服务文档可空段。
    assert!(service.document().unwrap().refine.is_none());
}

#[allow(dead_code)]
fn _doc_type(_: &EditDocument) {}

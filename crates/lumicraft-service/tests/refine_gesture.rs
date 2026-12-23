//! V3-17/2.1-2.2 · 自由液化与冻结恢复的账本提交、撤销重做、两组开关与投影校验。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::field_reassign_with_default,
    clippy::default_trait_access,
    clippy::cast_possible_truncation,
    clippy::assertions_on_constants
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    BrushFootprint, FreezeStroke, LiquifyKind, LiquifyRestore, Point, RefineSegment,
};
use lumicraft_service::EditorService;
use lumicraft_service::refine::RefineProjectDirection;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-v317-{tag}-{}-{n}", std::process::id()));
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

fn stroke(id: &str, delta: f64) -> lumicraft_core::RefineStroke {
    let brush = BrushFootprint {
        center: Point::new(14.0, 16.0),
        axis_u: [3.0, 0.0],
        axis_v: [0.0, 3.0],
    };
    lumicraft_core::RefineStroke {
        id: id.to_string(),
        kind: LiquifyKind::Push,
        anchors: vec![Point::new(12.0, 16.0), Point::new(16.0, 16.0)],
        deltas: vec![[delta, 0.0]],
        brushes: vec![brush.clone(), brush],
        softness: 0.5,
        strength: 1.0,
        freeze_ref: 0,
        disabled: false,
    }
}

#[test]
fn two_strokes_freeze_restore_and_undo() {
    let root = dir("gesture");
    let (service, _) = fixture_service(&root);

    // 第一笔推移 + 冻结区，一次确认。
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(stroke("s1", 1.0));
    seg.liquify.freeze.push(FreezeStroke {
        id: "f1".to_string(),
        points: vec![Point::new(10.0, 8.0), Point::new(10.0, 24.0)],
        radius: 2.0,
        strength: 1.0,
    });
    seg.liquify.freeze_version = 1;
    service.apply_refine_segment(Some(seg)).unwrap();
    let r1 = service.document().unwrap().refine.clone().unwrap();
    assert_eq!(r1.liquify.strokes.len(), 1);
    assert_eq!(r1.liquify.freeze.len(), 1);

    // 第二笔引用冻结版本 + 恢复笔作用于 s1。
    let mut seg2 = r1.clone();
    // 留出两笔叠加的安全余量，使本例专门覆盖冻结、恢复与撤销。
    let mut later = stroke("s2", 0.5);
    later.freeze_ref = 1;
    seg2.liquify.strokes.push(later);
    seg2.liquify.restores.push(LiquifyRestore {
        id: "r1".to_string(),
        targets: vec!["s1".to_string()],
        brush: BrushFootprint {
            center: Point::new(13.0, 16.0),
            axis_u: [3.0, 0.0],
            axis_v: [0.0, 3.0],
        },
        weights: vec![0.7],
        disabled: false,
    });
    service.apply_refine_segment(Some(seg2)).unwrap();
    let r2 = service.document().unwrap().refine.clone().unwrap();
    assert_eq!(r2.liquify.strokes.len(), 2);
    assert_eq!(r2.liquify.restores.len(), 1);

    // 撤销回到只有第一笔，重做恢复第二笔与恢复笔。
    service.undo().unwrap();
    let undone = service.document().unwrap().refine.clone().unwrap();
    assert_eq!(undone.liquify.strokes.len(), 1);
    assert_eq!(undone.liquify.restores.len(), 0);
    service.redo().unwrap();
    let redone = service.document().unwrap().refine.clone().unwrap();
    assert_eq!(redone.liquify.strokes.len(), 2);
    assert_eq!(redone.liquify.restores.len(), 1);
}

#[test]
fn group_toggles_and_part_reset_go_through_ledger() {
    let root = dir("toggle");
    let (service, _) = fixture_service(&root);

    let mut seg = RefineSegment::default();
    seg.shaping.entries.push(lumicraft_core::ShapingEntry {
        entry_id: "e1".to_string(),
        person_object_id: "person-1".to_string(),
        enabled: true,
        parts: vec![lumicraft_core::BodyPart {
            part_id: "jaw".to_string(),
            kind: lumicraft_core::BodyPartKind::Jaw,
            side: lumicraft_core::BodySide::Center,
            enabled: true,
            geometry: None,
            params: lumicraft_core::PartParams {
                amount: 0.4,
                ..lumicraft_core::PartParams::identity()
            },
            range_object_id: None,
            protect_object_id: None,
            exclude_object_id: None,
            restore: 0.3,
        }],
    });
    service.apply_refine_segment(Some(seg)).unwrap();

    service.set_liquify_enabled(false).unwrap();
    service.set_shaping_entry_enabled("e1", false).unwrap();
    service.set_part_enabled("e1", "jaw", false).unwrap();
    let current = service.document().unwrap().refine.clone().unwrap();
    assert!(!current.liquify.enabled);
    assert!(!current.shaping.entries[0].enabled);
    assert!(!current.shaping.entries[0].parts[0].enabled);

    service.reset_part("e1", "jaw").unwrap();
    let reset = service.document().unwrap().refine.clone().unwrap();
    let part = &reset.shaping.entries[0].parts[0];
    assert_eq!(part.params.amount, 0.0);
    assert_eq!(part.restore, 0.0);
}

#[test]
fn projection_round_trip_and_stale_revision_rejected() {
    let root = dir("project");
    let (service, _) = fixture_service(&root);
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(stroke("s1", 1.0));
    service.apply_refine_segment(Some(seg)).unwrap();

    let revision = service.revision().unwrap();
    let activation = service.activation_id();
    let pts = [(13.0, 16.0), (15.0, 16.0)];
    let source = service
        .project_refine_points(activation, revision, RefineProjectDirection::ToSource, &pts)
        .unwrap();
    let back = service
        .project_refine_points(
            activation,
            revision,
            RefineProjectDirection::ToView,
            &source,
        )
        .unwrap();
    for ((bx, by), (sx, sy)) in back.iter().zip(&pts) {
        assert!((bx - sx).abs() < 0.5 && (by - sy).abs() < 0.5);
    }

    // 过期修订不得接新落点。
    service
        .project_refine_points(
            activation,
            revision + 9,
            RefineProjectDirection::ToSource,
            &pts,
        )
        .unwrap_err();
}

#[test]
fn diagnostics_report_pending_and_missing_range() {
    let root = dir("diagnostics");
    let (service, _) = fixture_service(&root);
    let mut seg = RefineSegment::default();
    seg.shaping.entries.push(lumicraft_core::ShapingEntry {
        entry_id: "e1".to_string(),
        person_object_id: "person-1".to_string(),
        enabled: true,
        parts: vec![
            // 待标定：参数生效但无范围引用 → pending（正常旁路）。
            lumicraft_core::BodyPart {
                part_id: "pending-jaw".to_string(),
                kind: lumicraft_core::BodyPartKind::Jaw,
                side: lumicraft_core::BodySide::Center,
                enabled: true,
                geometry: Some(lumicraft_core::PartGeometry {
                    start: Point::new(1.0, 1.0),
                    end: Point::new(3.0, 1.0),
                    center: Point::new(2.0, 1.0),
                    boundary: 2.0,
                }),
                params: lumicraft_core::PartParams {
                    amount: 0.5,
                    ..lumicraft_core::PartParams::identity()
                },
                range_object_id: None,
                protect_object_id: None,
                exclude_object_id: None,
                restore: 0.0,
            },
            // 已确认范围但对象缺件 → missing（成片受阻）。
            lumicraft_core::BodyPart {
                part_id: "missing-eye".to_string(),
                kind: lumicraft_core::BodyPartKind::Eye,
                side: lumicraft_core::BodySide::Left,
                enabled: true,
                geometry: Some(lumicraft_core::PartGeometry {
                    start: Point::new(1.0, 1.0),
                    end: Point::new(3.0, 1.0),
                    center: Point::new(2.0, 1.0),
                    boundary: 2.0,
                }),
                params: lumicraft_core::PartParams {
                    amount: 0.5,
                    ..lumicraft_core::PartParams::identity()
                },
                range_object_id: Some("does-not-exist".to_string()),
                protect_object_id: None,
                exclude_object_id: None,
                restore: 0.0,
            },
        ],
    });
    service.apply_refine_segment(Some(seg)).unwrap();
    let wire = service.refine_diagnostics().unwrap();
    assert_eq!(wire.len(), 2);
    let pending = wire.iter().find(|d| d.part_id == "pending-jaw").unwrap();
    assert_eq!(pending.status, "pending");
    let missing = wire.iter().find(|d| d.part_id == "missing-eye").unwrap();
    assert_eq!(missing.status, "missing");
    assert_eq!(missing.object_id, "does-not-exist");
}

#[test]
fn cold_reopen_keeps_stable_ids() {
    let root = dir("reopen");
    let (service, source) = fixture_service(&root);
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(stroke("stable-s1", 1.0));
    service.apply_refine_segment(Some(seg)).unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.close_archive().unwrap();

    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[source]).unwrap();
    let persisted = reopened.document().unwrap().refine.clone().unwrap();
    assert_eq!(persisted.liquify.strokes[0].id, "stable-s1");
}

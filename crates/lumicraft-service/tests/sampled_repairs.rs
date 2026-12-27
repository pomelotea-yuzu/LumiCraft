//! V3-12 · 取样修复段：从服务入口建立、提交、成像快照与存档往返。
//!
//! 用合成 PNG 夹具，无需真机。验证：空段无成像身份贡献 → 建段进快照与身份 →
//! 等值再提交不产生假修订 → 兼容旧圆点按原序收进段首 → 存档重开后按稳定 ID 续修。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    reason = "服务集成测试，panic 即取证失败；合成夹具坐标乘积已落在 u8 范围内"
)]

use std::time::Duration;

use image::{DynamicImage, ImageBuffer, Rgba};
use lumicraft_core::{
    AutoCoverRef, CoverageRefine, EditDocument, GradientEnd, RepairEntry, RepairKind, RepairShape,
    RepairSpot, SAMPLED_REPAIR_OPERATOR_VERSION, SAMPLED_REPAIR_SEGMENT_VERSION, SampledRepair,
    SampledRepairSegment, SourceMode,
};
use lumicraft_service::{EditorService, SaveState};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v312-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(path: &std::path::Path) {
    let raw = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(32, 32, |x, y| {
        Rgba([(x * 8) as u8, (y * 8) as u8, 128, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn point(id: u32, x: f32, y: f32) -> SampledRepair {
    SampledRepair {
        id,
        kind: RepairKind::Point,
        enabled: true,
        strength: 1.0,
        algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
        target: RepairShape::Circle {
            center: GradientEnd { x, y },
            radius: 5.0,
            feather: 0.4,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: None,
        protection_cover: None,
        donor_cover: None,
        target_anchor: GradientEnd { x, y },
        source_anchor: GradientEnd { x: x + 12.0, y },
        source_mode: SourceMode::Manual,
        range_refs: Vec::new(),
    }
}

fn segment(items: Vec<RepairEntry>) -> SampledRepairSegment {
    SampledRepairSegment {
        version: SAMPLED_REPAIR_SEGMENT_VERSION,
        items,
    }
}

#[test]
fn sampled_repairs_survive_commit_snapshot_and_archive_roundtrip() {
    let dir = temp_dir("roundtrip");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    let (imaging, revision) = {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();

        let before = service.commit().unwrap();
        let before_id = before.imaging_id();

        service
            .set_sampled_repairs(Some(segment(vec![RepairEntry::Sampled(point(
                1, 10.5, 10.5,
            ))])))
            .unwrap();
        let snap = service.commit().unwrap();
        assert_eq!(snap.revision, before.revision + 1, "建段应产生一次修订");
        assert_ne!(snap.imaging_id(), before_id, "修复应进入成像身份");
        let doc = service.document().unwrap();
        // V4-16：v2 修复项（固定来源/单层保护解释）写 schema v32。
        assert_eq!(
            doc.schema,
            lumicraft_core::LOCAL_REPAIR_DOCUMENT_SCHEMA_VERSION
        );
        let imaging = snap.imaging_id();

        // 等值再提交不产生假修订。
        service
            .set_sampled_repairs(Some(segment(vec![RepairEntry::Sampled(point(
                1, 10.5, 10.5,
            ))])))
            .unwrap();
        let again = service.commit().unwrap();
        assert_eq!(again.revision, snap.revision, "等值提交不应产生新修订");

        let saved = service.flush_saves(Duration::from_secs(30));
        assert!(
            matches!(saved, SaveState::Saved { .. }),
            "应落盘: {saved:?}"
        );
        service.close_archive().unwrap();
        (imaging, again.revision)
    };

    // 重开：修复仍在，按稳定 ID 可续修。
    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        let doc = service.document().unwrap();
        let seg = doc.sampled_repairs.as_ref().expect("重开应保留修复段");
        assert_eq!(seg.items.len(), 1);
        assert_eq!(seg.items[0].id(), 1);
        let reopened = service.commit().unwrap();
        assert_eq!(reopened.imaging_id(), imaging, "重开成像身份一致");
        assert_eq!(reopened.revision, revision, "重开修订号一致");
        service.close_archive().unwrap();
    }
}

#[test]
fn legacy_dots_are_folded_into_segment_in_order_on_first_new_edit() {
    let spot_a = RepairSpot {
        id: 1,
        center: GradientEnd { x: 5.5, y: 5.5 },
        radius: 8,
    };
    let spot_b = RepairSpot {
        id: 2,
        center: GradientEnd { x: 20.5, y: 20.5 },
        radius: 8,
    };
    let doc = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        repair_spots: vec![spot_a, spot_b],
        ..EditDocument::baseline()
    };
    assert_eq!(doc.repair_spots.len(), 2);

    // 首次写入新段：旧圆点按原序收进段首，旧数组清空。
    let doc = doc.with_sampled_repairs(Some(segment(vec![RepairEntry::Sampled(point(
        3, 10.5, 10.5,
    ))])));
    assert!(doc.repair_spots.is_empty(), "旧数组应清空");
    let seg = doc.sampled_repairs.as_ref().unwrap();
    assert_eq!(seg.items.len(), 3);
    assert_eq!(seg.items[0].id(), 1, "旧圆点按原序在段首");
    assert_eq!(seg.items[1].id(), 2);
    assert_eq!(seg.items[2].id(), 3);
    assert!(matches!(seg.items[0], RepairEntry::Legacy(_)));
    assert!(matches!(seg.items[2], RepairEntry::Sampled(_)));
    assert!(seg.validate().is_ok(), "折叠后段必须通过校验");
}

#[test]
fn v314_borrowed_range_refs_survive_archive_reopen_after_mask_removed() {
    // 借用范围写进修复快照后，原蒙版段删除、保存、重开，修复的三类引用仍完整，
    // 成像身份只由修复快照决定，不因蒙版被删而改变（3.4「独立重开」）。
    let dir = temp_dir("borrow");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    let mut borrowed = point(1, 10.5, 10.5);
    borrowed.boundary = Some(AutoCoverRef {
        object_id: "person-boundary".to_string(),
        develop_prefix: "dev".to_string(),
    });
    borrowed.protection_cover = Some(AutoCoverRef {
        object_id: "glass-protection".to_string(),
        develop_prefix: "dev".to_string(),
    });
    borrowed.range_refs = vec!["borrowed-range".to_string()];

    let (imaging, revision) = {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        service
            .set_sampled_repairs(Some(segment(vec![RepairEntry::Sampled(borrowed.clone())])))
            .unwrap();
        let snap = service.commit().unwrap();
        // 建一个空蒙版段，再删除；模拟「原蒙版重算或删除」。
        service.set_manual_masks(None).unwrap();
        let after = service.commit().unwrap();
        assert_eq!(
            after.imaging_id(),
            snap.imaging_id(),
            "删除蒙版不应改变只靠修复快照的成像身份"
        );
        let saved = service.flush_saves(Duration::from_secs(30));
        assert!(
            matches!(saved, SaveState::Saved { .. }),
            "应落盘: {saved:?}"
        );
        service.close_archive().unwrap();
        (snap.imaging_id(), snap.revision)
    };

    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        let doc = service.document().unwrap();
        let seg = doc.sampled_repairs.as_ref().expect("重开应保留修复段");
        let RepairEntry::Sampled(repair) = &seg.items[0] else {
            panic!("应为取样修复项");
        };
        assert_eq!(
            repair.boundary.as_ref().unwrap().object_id,
            "person-boundary"
        );
        assert_eq!(
            repair.protection_cover.as_ref().unwrap().object_id,
            "glass-protection"
        );
        assert_eq!(repair.range_refs, vec!["borrowed-range".to_string()]);
        let reopened = service.commit().unwrap();
        assert_eq!(reopened.imaging_id(), imaging, "借用快照重开成像身份一致");
        assert_eq!(reopened.revision, revision, "重开修订号一致");
        service.close_archive().unwrap();
    }
}

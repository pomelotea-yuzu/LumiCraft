//! V4-17/7 · 逐人祛瑕：全尺寸供体校验、按 ID 换源/删除、保护阻断与归属持久化。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::assert_is_empty
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BrushStroke, CoverageRefine, GradientEnd, RepairEntry, RepairKind, RepairShape, SampledRepair,
    SourceMode,
};
use lumicraft_service::EditPatch;
use lumicraft_service::blemish_repair::BlemishRepairRequest;
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-blemish-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn spotted_png(width: u32, height: u32, cx: u32, cy: u32, radius: i32) -> Vec<u8> {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let dark = (x as i32 - cx as i32).pow(2) + (y as i32 - cy as i32).pow(2) <= radius * radius;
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

fn fixture_service(root: &Path, width: u32, height: u32, spot: (u32, u32, i32)) -> EditorService {
    let source = root.join("sample.png");
    fs::write(&source, spotted_png(width, height, spot.0, spot.1, spot.2)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
}

fn full_stroke(cx: f32, cy: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius: 1024.0,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x: cx, y: cy }]],
    }
}

fn stroke_at(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.2,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn vertical_band(x: f32, height: u32, radius: f32) -> BrushStroke {
    let mut path = Vec::new();
    let mut y = 0.0_f32;
    while y <= height as f32 {
        path.push(GradientEnd { x, y });
        y += 4.0;
    }
    BrushStroke {
        erase: false,
        radius,
        feather: 0.0,
        paths: vec![path],
    }
}

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(Duration::from_secs(5)));
    assert!(!service.has_unsaved_edits());
}

fn commit_patches(service: &EditorService, patches: &[EditPatch]) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, patches).unwrap();
    let _ = service.draft_commit(token).unwrap();
}

fn export(service: &EditorService) -> Vec<u8> {
    service.export_preview(false).unwrap().rgba
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

#[test]
fn full_size_target_and_donor_footprints_reject_glasses_and_neighbor_then_resample_by_id() {
    let root = dir("fullsize");
    let (width, height) = (1400_u32, 200_u32);
    let service = fixture_service(&root, width, height, (700, 100, 8));
    let person = service
        .paint_portrait_cover(&[full_stroke(700.0, 100.0)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[full_stroke(700.0, 100.0)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    // 眼镜：竖条保护覆盖（源 x≈702..710），候选中心不在保护内但足迹边缘会碰到。
    let glasses = service
        .paint_portrait_cover(&[vertical_band(706.0, height, 4.0)], true)
        .unwrap();
    service
        .bind_portrait_range(&entry_id, &person.object_id, &glasses.object_id, true)
        .unwrap();

    // 低分辨率代理仍能提示候选；全尺寸足迹核对必须拒绝贴边目标。
    let suggest = service.suggest_blemishes(&entry_id).unwrap();
    let candidate = suggest
        .candidates
        .iter()
        .min_by(|a, b| (a.x - 700.5).abs().total_cmp(&(b.x - 700.5).abs()))
        .cloned()
        .expect("暗斑应在低分辨率代理上提示候选");
    assert!((candidate.x - 700.5).abs() < 8.0);
    let rejected = service
        .preview_blemish_repair(
            &entry_id,
            &BlemishRepairRequest {
                x: candidate.x,
                y: candidate.y,
                radius: candidate.radius,
                source_anchor: None,
                strength: None,
            },
        )
        .unwrap();
    assert!(
        !rejected.valid,
        "全尺寸目标足迹触碰眼镜应拒绝: {rejected:?}"
    );
    assert_eq!(rejected.reason, "target_outside");
    let error = service
        .adopt_blemish_repair(
            &entry_id,
            &BlemishRepairRequest {
                x: candidate.x,
                y: candidate.y,
                radius: candidate.radius,
                source_anchor: None,
                strength: None,
            },
        )
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::Fault(code) if code.contains("target_outside")),
        "越界候选不得采用: {error}"
    );
    assert_eq!(service.document().unwrap().sampled_repairs, None);

    // 缩小范围后目标足迹不再碰眼镜；采用成功并改变成片像素。
    let baseline = export(&service);
    let req = BlemishRepairRequest {
        x: candidate.x,
        y: candidate.y,
        radius: 2,
        source_anchor: Some([680.5, 100.5]),
        strength: None,
    };
    let preview = service.preview_blemish_repair(&entry_id, &req).unwrap();
    assert!(preview.valid, "缩小且来源有效后应可核对: {preview:?}");
    let adopted = service.adopt_blemish_repair(&entry_id, &req).unwrap();
    assert!(adopted.changed);
    assert_eq!(adopted.repair_id, preview.repair_id);
    let doc = service.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(entry.blemish_repair_ids, vec![adopted.repair_id]);
    let RepairEntry::Sampled(item) = &doc.sampled_repairs.as_ref().unwrap().items[0] else {
        panic!("应采用取样修复项");
    };
    assert_eq!(item.id, adopted.repair_id);
    assert!(item.donor_cover.is_some());
    assert_eq!(
        item.boundary.as_ref().unwrap().object_id,
        entry.person_object_id
    );
    let repaired = export(&service);
    assert_ne!(repaired, baseline, "逐人祛瑕应改变成片像素");

    // 邻人交叠：把来源指到邻人边界内 → 供体足迹拒绝；改源后按 ID 原位更新。
    let neighbor = service
        .paint_portrait_cover(&[stroke_at(650.0, 100.0, 14.0)], false)
        .unwrap();
    let neighbor_skin = service
        .paint_portrait_cover(&[stroke_at(650.0, 100.0, 14.0)], false)
        .unwrap();
    service
        .bind_portrait_range("", &neighbor.object_id, &neighbor_skin.object_id, false)
        .unwrap();
    let old_source = item.source_anchor;
    let old_donor = item.donor_cover.clone().unwrap();
    let blocked = service
        .resample_blemish_repair(&entry_id, adopted.repair_id, Some([650.5, 100.5]))
        .unwrap_err();
    assert!(
        matches!(blocked, ServiceError::Fault(code) if code.contains("donor_outside")),
        "来源触碰邻人应拒绝: {blocked}"
    );
    let glasses_source = service
        .resample_blemish_repair(&entry_id, adopted.repair_id, Some([706.5, 100.5]))
        .unwrap_err();
    assert!(
        matches!(glasses_source, ServiceError::Fault(code) if code.contains("donor_outside")),
        "来源触碰眼镜保护应拒绝: {glasses_source}"
    );
    let doc = service.document().unwrap();
    let RepairEntry::Sampled(unchanged) = &doc.sampled_repairs.as_ref().unwrap().items[0] else {
        panic!("拒绝后应保留原修复项");
    };
    assert_eq!(unchanged.source_anchor, old_source);
    assert_eq!(unchanged.donor_cover.as_ref(), Some(&old_donor));

    let resampled = service
        .resample_blemish_repair(&entry_id, adopted.repair_id, Some([720.5, 60.5]))
        .unwrap();
    assert_eq!(resampled.repair_id, adopted.repair_id, "换源保留修复 ID");
    assert_eq!(resampled.source_anchor, [720.5, 60.5]);
    assert_ne!(resampled.donor_cover_id, adopted.donor_cover_id);
    let doc = service.document().unwrap();
    let RepairEntry::Sampled(item) = &doc.sampled_repairs.as_ref().unwrap().items[0] else {
        panic!("换源后仍为取样修复项");
    };
    assert_eq!(item.id, adopted.repair_id);
    assert_eq!(item.source_anchor.x, 720.5);
    assert_eq!(item.target_anchor.x, candidate.x.floor() + 0.5);
    assert_eq!(
        doc.portrait
            .as_ref()
            .unwrap()
            .find(&entry_id)
            .unwrap()
            .blemish_repair_ids,
        vec![adopted.repair_id],
        "换源保留人物归属"
    );
    assert_ne!(export(&service), baseline, "换源后成片仍保留祛瑕效果");
}

#[test]
fn nearby_per_person_and_ordinary_repairs_keep_ids_on_resample_delete_and_undo() {
    let root = dir("nearby");
    let service = fixture_service(&root, 64, 64, (32, 32, 5));
    let person = service
        .paint_portrait_cover(&[full_stroke(32.0, 32.0)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[full_stroke(32.0, 32.0)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();

    let adopted = service
        .adopt_blemish_repair(
            &entry_id,
            &BlemishRepairRequest {
                x: 32.5,
                y: 32.5,
                radius: 5,
                source_anchor: Some([44.5, 32.5]),
                strength: None,
            },
        )
        .unwrap();
    assert_eq!(adopted.repair_id, 1);

    // 位置相近的普通修复：不带人物归属与供体覆盖。
    let ordinary = SampledRepair {
        id: 2,
        kind: RepairKind::Point,
        enabled: true,
        strength: 1.0,
        algorithm_version: lumicraft_core::SAMPLED_REPAIR_OPERATOR_VERSION,
        target: RepairShape::Circle {
            center: GradientEnd { x: 35.5, y: 32.5 },
            radius: 4.0,
            feather: 0.4,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: None,
        protection_cover: None,
        donor_cover: None,
        target_anchor: GradientEnd { x: 35.5, y: 32.5 },
        source_anchor: GradientEnd { x: 46.5, y: 32.5 },
        source_mode: SourceMode::Manual,
        range_refs: Vec::new(),
    };
    let mut segment = service.document().unwrap().sampled_repairs.unwrap();
    segment.items.push(RepairEntry::Sampled(ordinary.clone()));
    commit_patches(&service, &[EditPatch::SampledRepairs(Some(segment))]);
    let before = service.document().unwrap();
    let RepairEntry::Sampled(ordinary_before) = &before.sampled_repairs.as_ref().unwrap().items[1]
    else {
        panic!("普通修复应为取样项");
    };
    assert_eq!(ordinary_before.id, 2);

    // 按 ID 换源：只改逐人祛瑕，普通修复与顺序不动；撤销恢复旧来源。
    let resampled = service
        .resample_blemish_repair(&entry_id, 1, Some([50.5, 36.5]))
        .unwrap();
    assert_eq!(resampled.repair_id, 1);
    let after = service.document().unwrap();
    let items = &after.sampled_repairs.as_ref().unwrap().items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id(), 1);
    assert_eq!(items[1].id(), 2);
    let RepairEntry::Sampled(changed) = &items[0] else {
        panic!();
    };
    assert_eq!(changed.source_anchor, GradientEnd { x: 50.5, y: 36.5 });
    let RepairEntry::Sampled(ordinary_after) = &items[1] else {
        panic!();
    };
    assert_eq!(
        ordinary_after.source_anchor, ordinary.source_anchor,
        "普通修复来源不变"
    );
    assert_eq!(ordinary_after.donor_cover, None);
    assert_eq!(
        after
            .portrait
            .as_ref()
            .unwrap()
            .find(&entry_id)
            .unwrap()
            .blemish_repair_ids,
        vec![1]
    );

    service.undo().unwrap();
    let undone = service.document().unwrap();
    let RepairEntry::Sampled(restored) = &undone.sampled_repairs.as_ref().unwrap().items[0] else {
        panic!();
    };
    assert_eq!(restored.source_anchor, GradientEnd { x: 44.5, y: 32.5 });
    service.redo().unwrap();

    // 按 ID 删除逐人祛瑕：同步解除归属，普通修复保留；撤销恢复两者。
    let removed = service.remove_blemish_repair(&entry_id, 1).unwrap();
    assert_eq!(removed.repair_id, 1);
    let after_remove = service.document().unwrap();
    let items = &after_remove.sampled_repairs.as_ref().unwrap().items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id(), 2, "普通修复不被误删");
    assert!(
        after_remove
            .portrait
            .as_ref()
            .unwrap()
            .find(&entry_id)
            .unwrap()
            .blemish_repair_ids
            .is_empty()
    );
    service.undo().unwrap();
    let undone = service.document().unwrap();
    assert_eq!(undone.sampled_repairs.as_ref().unwrap().items.len(), 2);
    assert_eq!(
        undone
            .portrait
            .as_ref()
            .unwrap()
            .find(&entry_id)
            .unwrap()
            .blemish_repair_ids,
        vec![1],
        "撤销恢复归属"
    );

    // 重开保留归属与供体引用。
    settle_saves(&service);
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[root.join("sample.png")]).unwrap();
    let doc = reopened.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(entry.blemish_repair_ids, vec![1]);
    let RepairEntry::Sampled(item) = &doc.sampled_repairs.as_ref().unwrap().items[0] else {
        panic!();
    };
    assert!(item.donor_cover.is_some());
    assert!(item.boundary.is_some());
    reopened.close_archive().unwrap();
}

#[test]
fn protection_blocks_invalid_repairs_until_disabled_and_export_follows_state() {
    let root = dir("protect");
    let service = fixture_service(&root, 64, 64, (32, 32, 5));
    let person = service
        .paint_portrait_cover(&[full_stroke(32.0, 32.0)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[full_stroke(32.0, 32.0)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    let baseline = export(&service);
    let adopted = service
        .adopt_blemish_repair(
            &entry_id,
            &BlemishRepairRequest {
                x: 32.5,
                y: 32.5,
                radius: 5,
                source_anchor: Some([44.5, 32.5]),
                strength: None,
            },
        )
        .unwrap();
    let repaired = export(&service);
    assert_ne!(
        pixel(&repaired, 64, 32, 32),
        pixel(&baseline, 64, 32, 32),
        "采用祛瑕后目标像素应改变"
    );

    // 在祛瑕目标上补画保护：先要求换源或停用，整批不提交。
    let blocked = service
        .paint_portrait_range(&entry_id, "protection", true, &[stroke_at(32.0, 32.0, 6.0)])
        .unwrap_err();
    assert!(
        matches!(blocked, ServiceError::Fault(code) if code.contains("protection_invalid")),
        "新增保护覆盖已归属祛瑕应阻断: {blocked}"
    );
    assert!(
        service
            .document()
            .unwrap()
            .portrait
            .as_ref()
            .unwrap()
            .find(&entry_id)
            .unwrap()
            .protection_object_id
            .is_none()
    );

    // 停用该项后保护可提交，成片回到基线；再启用因保护失效被拒。
    let disabled = service
        .set_blemish_repair_enabled(&entry_id, adopted.repair_id, false)
        .unwrap();
    assert!(disabled.changed);
    assert_eq!(export(&service), baseline, "停用祛瑕后成片回基线");
    let protect = service
        .paint_portrait_range(&entry_id, "protection", true, &[stroke_at(32.0, 32.0, 6.0)])
        .unwrap();
    service
        .bind_portrait_range(&entry_id, &person.object_id, &protect.object_id, true)
        .unwrap();
    assert_eq!(export(&service), baseline);
    let reenable = service
        .set_blemish_repair_enabled(&entry_id, adopted.repair_id, true)
        .unwrap_err();
    assert!(
        matches!(reenable, ServiceError::Fault(code) if code.contains("protection_invalid")),
        "保护内重新启用应拒绝: {reenable}"
    );

    // 删除后归属解除，成片保持基线且不再被阻断。
    let removed = service
        .remove_blemish_repair(&entry_id, adopted.repair_id)
        .unwrap();
    assert_eq!(removed.repair_id, adopted.repair_id);
    assert_eq!(export(&service), baseline);
    assert!(
        service
            .document()
            .unwrap()
            .portrait
            .as_ref()
            .unwrap()
            .find(&entry_id)
            .unwrap()
            .blemish_repair_ids
            .is_empty()
    );
}

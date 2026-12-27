//! V4-17/5 · 人物/部位有效覆盖检查、补擦与保护、重算关联与呈现帧映射。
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
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    AutoCoverRef, BodyPart, BodyPartKind, BodySide, BrushStroke, CoverageRefine, CropRect,
    FrameExtras, FrameGeometry, GradientEnd, LiquifyStroke, PartGeometry, PartParams, Point,
    RefineSegment, RepairEntry, RepairKind, RepairShape, SampledRepair, SampledRepairSegment,
    ShapingEntry, ShapingGroup, SourceMode,
};
use lumicraft_service::EditPatch;
use lumicraft_service::mask_overlay::MaskOverlayViewSpec;
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-cover-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([40 + (x % 180) as u8, 60 + (y % 160) as u8, 120, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn fixture_service(root: &Path, width: u32, height: u32) -> EditorService {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png(width, height)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
}

fn stroke(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.2,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn erase_stroke(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: true,
        radius,
        feather: 0.2,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(Duration::from_secs(5)));
    assert!(
        !service.has_unsaved_edits(),
        "基线修订应完成保存，避免与后台保存竞态"
    );
}

fn commit_patches(service: &EditorService, patches: &[EditPatch]) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, patches).unwrap();
    let _ = service.draft_commit(token).unwrap();
}

fn point(x: f32, y: f32) -> Point {
    Point::new(f64::from(x), f64::from(y))
}

#[test]
fn effective_coverage_intersects_boundary_and_excludes_protection_and_neighbor() {
    let root = dir("effective");
    let service = fixture_service(&root, 40, 30);
    let person_a = service
        .paint_portrait_cover(&[stroke(14.0, 15.0, 10.0)], false)
        .unwrap();
    let skin_a = service
        .paint_portrait_cover(&[stroke(16.0, 15.0, 9.0)], false)
        .unwrap();
    let protection = service
        .paint_portrait_cover(&[stroke(14.0, 15.0, 2.0)], true)
        .unwrap();
    let (entry_a, _) = service
        .bind_portrait_range("", &person_a.object_id, &skin_a.object_id, false)
        .unwrap();
    service
        .bind_portrait_range(&entry_a, &person_a.object_id, &protection.object_id, true)
        .unwrap();

    // 邻人边界与另一人的皮肤覆盖：与本人在重叠处应被扣除。
    let person_b = service
        .paint_portrait_cover(&[stroke(24.0, 15.0, 8.0)], false)
        .unwrap();
    let skin_b = service
        .paint_portrait_cover(&[stroke(24.0, 15.0, 8.0)], false)
        .unwrap();
    service
        .bind_portrait_range("", &person_b.object_id, &skin_b.object_id, false)
        .unwrap();

    // 本人范围内、无保护、无邻人 → 有权重。
    assert!(
        service
            .portrait_effective_weight(&entry_a, "skin", 10.0, 15.0)
            .unwrap()
            > 0.2
    );
    // 本人边界外（皮肤覆盖内）→ 0。
    assert_eq!(
        service
            .portrait_effective_weight(&entry_a, "skin", 30.0, 15.0)
            .unwrap(),
        0.0
    );
    // 保护范围内 → 0。
    assert_eq!(
        service
            .portrait_effective_weight(&entry_a, "skin", 14.0, 15.0)
            .unwrap(),
        0.0
    );
    // 邻人边界交叠处 → 0（即使本人边界与皮肤都覆盖）。
    assert_eq!(
        service
            .portrait_effective_weight(&entry_a, "skin", 20.0, 15.0)
            .unwrap(),
        0.0
    );
    // 皮肤覆盖外（本人边界内）→ 0。
    assert_eq!(
        service
            .portrait_effective_weight(&entry_a, "skin", 6.0, 15.0)
            .unwrap(),
        0.0
    );

    // 源网格覆盖检查图：中心有权重、角落无权重。
    let overlay = service
        .portrait_effective_overlay(&entry_a, "skin", "gray")
        .unwrap();
    assert!(overlay.width > 0 && overlay.height > 0);
    let gray_at = |x: usize, y: usize| overlay.rgba[(y * overlay.width as usize + x) * 4];
    let cx = (10.0 / 40.0 * overlay.width as f32) as usize;
    let cy = (15.0 / 30.0 * overlay.height as f32) as usize;
    assert!(gray_at(cx, cy) > 0, "检查图在有效位置应有灰度权重");
    assert_eq!(gray_at(0, 0), 0, "检查图角落应为零权重");
}

#[test]
fn paint_range_composes_erase_and_clips_to_boundary_and_neighbor() {
    let root = dir("paint");
    let service = fixture_service(&root, 40, 30);
    let person_a = service
        .paint_portrait_cover(&[stroke(14.0, 15.0, 10.0)], false)
        .unwrap();
    let skin_a = service
        .paint_portrait_cover(&[stroke(16.0, 15.0, 9.0)], false)
        .unwrap();
    let (entry_a, _) = service
        .bind_portrait_range("", &person_a.object_id, &skin_a.object_id, false)
        .unwrap();
    let before = service
        .portrait_effective_weight(&entry_a, "skin", 10.0, 15.0)
        .unwrap();
    assert!(before > 0.2);

    // 补擦：在既有皮肤覆盖上擦除一点并补画一点（补画超出本人边界处被裁掉）。
    let painted = service
        .paint_portrait_range(
            &entry_a,
            "skin",
            false,
            &[
                erase_stroke(12.0, 15.0, 1.5),
                stroke(30.0, 15.0, 4.0),
                stroke(8.0, 20.0, 2.0),
            ],
        )
        .unwrap();
    service
        .bind_portrait_range(&entry_a, &person_a.object_id, &painted.object_id, false)
        .unwrap();
    assert_eq!(
        service
            .portrait_effective_weight(&entry_a, "skin", 12.0, 15.0)
            .unwrap(),
        0.0,
        "擦除点应为零"
    );
    assert!(
        service
            .portrait_effective_weight(&entry_a, "skin", 16.0, 15.0)
            .unwrap()
            > 0.2,
        "未擦除的原有覆盖保留"
    );
    assert_eq!(
        service
            .portrait_effective_weight(&entry_a, "skin", 30.0, 15.0)
            .unwrap(),
        0.0,
        "超出本人边界的补画不得生效"
    );
    assert!(
        service
            .portrait_effective_weight(&entry_a, "skin", 8.0, 20.0)
            .unwrap()
            > 0.1,
        "本人边界内的补画应生效"
    );

    // 保护补画：在未保护处补画保护，随后有效权重为零。
    let protect = service
        .paint_portrait_range(&entry_a, "protection", true, &[stroke(18.0, 17.0, 2.0)])
        .unwrap();
    service
        .bind_portrait_range(&entry_a, &person_a.object_id, &protect.object_id, true)
        .unwrap();
    assert_eq!(
        service
            .portrait_effective_weight(&entry_a, "skin", 18.0, 17.0)
            .unwrap(),
        0.0
    );
}

fn repair_item(
    id: u32,
    skin_id: &str,
    person_id: &str,
    target: (f32, f32),
    source: (f32, f32),
) -> SampledRepair {
    SampledRepair {
        id,
        kind: RepairKind::Point,
        enabled: true,
        strength: 1.0,
        algorithm_version: 2,
        target: RepairShape::Circle {
            center: GradientEnd {
                x: target.0,
                y: target.1,
            },
            radius: 2.0,
            feather: 0.4,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: Some(AutoCoverRef {
            object_id: person_id.to_string(),
            develop_prefix: String::new(),
        }),
        protection_cover: None,
        donor_cover: Some(AutoCoverRef {
            object_id: skin_id.to_string(),
            develop_prefix: String::new(),
        }),
        target_anchor: GradientEnd {
            x: target.0,
            y: target.1,
        },
        source_anchor: GradientEnd {
            x: source.0,
            y: source.1,
        },
        source_mode: SourceMode::Manual,
        range_refs: Vec::new(),
    }
}

fn shaping_segment(person_id: &str, range_id: &str) -> RefineSegment {
    RefineSegment {
        shaping: ShapingGroup {
            enabled: true,
            entries: vec![ShapingEntry {
                entry_id: "shape-1".to_string(),
                person_object_id: person_id.to_string(),
                enabled: true,
                parts: vec![BodyPart {
                    part_id: "jaw".to_string(),
                    kind: BodyPartKind::Jaw,
                    side: BodySide::Center,
                    enabled: true,
                    geometry: Some(PartGeometry {
                        start: point(18.0, 15.0),
                        end: point(22.0, 15.0),
                        center: point(20.0, 15.0),
                        boundary: 8.0,
                    }),
                    params: PartParams {
                        amount: 0.2,
                        axis: [1.0, 0.0],
                        inner: 2.0,
                        outer: 5.0,
                    },
                    range_object_id: Some(range_id.to_string()),
                    protect_object_id: None,
                    exclude_object_id: None,
                    restore: 0.0,
                }],
            }],
        },
        ..Default::default()
    }
}

#[test]
fn recompute_preserves_corrections_and_rebinds_both_sides() {
    let root = dir("recompute");
    let service = fixture_service(&root, 40, 30);
    let old_person = service
        .paint_portrait_cover(&[stroke(20.0, 15.0, 12.0)], false)
        .unwrap();
    let skin_base = service
        .paint_portrait_cover(&[stroke(20.0, 15.0, 11.0)], false)
        .unwrap();
    let protection = service
        .paint_portrait_cover(&[stroke(18.0, 21.0, 2.0)], true)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &old_person.object_id, &skin_base.object_id, false)
        .unwrap();
    service
        .bind_portrait_range(
            &entry_id,
            &old_person.object_id,
            &protection.object_id,
            true,
        )
        .unwrap();

    // 既有补擦：在皮肤上擦除一点，得到当前皮肤对象。
    let erased = service
        .paint_portrait_range(&entry_id, "skin", false, &[erase_stroke(25.0, 12.0, 2.0)])
        .unwrap();
    service
        .bind_portrait_range(&entry_id, &old_person.object_id, &erased.object_id, false)
        .unwrap();
    let skin_id = erased.object_id.clone();
    assert_eq!(
        service
            .portrait_effective_weight(&entry_id, "skin", 25.0, 12.0)
            .unwrap(),
        0.0
    );
    assert!(
        service
            .portrait_effective_weight(&entry_id, "skin", 10.0, 15.0)
            .unwrap()
            > 0.2
    );

    // 已标定形变部位引用同一本人边界；祛瑕项引用同一皮肤供体与本人边界。
    let shape_range = service
        .paint_portrait_cover(&[stroke(20.0, 15.0, 5.0)], false)
        .unwrap();
    commit_patches(
        &service,
        &[EditPatch::Refine(Some(shaping_segment(
            &old_person.object_id,
            &shape_range.object_id,
        )))],
    );
    let mut repairs = SampledRepairSegment::default();
    repairs.items.push(RepairEntry::Sampled(repair_item(
        1,
        &skin_id,
        &old_person.object_id,
        (20.0, 18.0),
        (22.0, 18.0),
    )));
    commit_patches(&service, &[EditPatch::SampledRepairs(Some(repairs))]);
    settle_saves(&service);

    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    service
        .stage_portrait_painted(
            "recomp-ok",
            activation,
            revision,
            &entry_id,
            &old_person.object_id,
            "person",
            &[stroke(22.0, 15.0, 11.0)],
        )
        .unwrap();
    let wire = service
        .stage_portrait_recompute("recomp-ok", activation, revision, &entry_id, "skin")
        .unwrap();
    assert!(wire.same_person, "新旧边界高度重叠应判为同一人");
    assert!(wire.overlap > 0.5);
    assert!(wire.can_adopt, "有效供体与依赖应允许采用: {wire:?}");
    assert!(
        wire.affected
            .iter()
            .any(|item| item.kind == "skin" && item.status == "rebind")
    );
    assert!(
        wire.affected
            .iter()
            .any(|item| item.kind == "shaping" && item.label == "jaw" && item.status == "rebind")
    );
    assert!(
        wire.affected
            .iter()
            .any(|item| item.kind == "repair" && item.label == "1" && item.status == "rebind")
    );
    assert_eq!(
        service
            .portrait_recompute_preview("recomp-ok", activation)
            .unwrap(),
        wire
    );

    let adopted = service
        .adopt_portrait_stage("recomp-ok", activation, revision)
        .unwrap();
    assert_eq!(adopted.revision, revision + 1);
    let doc = service.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(entry.person_object_id, adopted.person_object_id);
    assert_eq!(
        entry.skin_object_id.as_deref(),
        Some(adopted.object_ids[1].as_str())
    );
    assert_eq!(
        entry.protection_object_id.as_deref(),
        Some(protection.object_id.as_str()),
        "保护引用保持不变"
    );
    // 两侧关联：形变条目随新边界更新，部位 ID/几何/范围保持不变。
    let shaping = &doc.refine.as_ref().unwrap().shaping.entries[0];
    assert_eq!(shaping.entry_id, "shape-1");
    assert_eq!(shaping.person_object_id, adopted.person_object_id);
    assert_eq!(
        shaping.parts[0].range_object_id.as_deref(),
        Some(shape_range.object_id.as_str())
    );
    assert_eq!(shaping.parts[0].params.amount, 0.2);
    assert!(shaping.parts[0].geometry.is_some());
    // 修复 ID 保留，边界引用随新边界更新，供体仍有效。
    let repairs = doc.sampled_repairs.as_ref().unwrap();
    assert_eq!(repairs.items.len(), 1);
    let RepairEntry::Sampled(repair) = &repairs.items[0] else {
        panic!("修复项应保持取样类型");
    };
    assert_eq!(repair.id, 1);
    assert_eq!(
        repair.boundary.as_ref().unwrap().object_id,
        adopted.person_object_id
    );
    assert_eq!(
        repair.donor_cover.as_ref().unwrap().object_id,
        skin_id,
        "旧供体对象不可变仍可用"
    );

    // 重算后：新边界外裁掉、既有擦除与保护保留、边界内保留。
    assert_eq!(
        service
            .portrait_effective_weight(&entry_id, "skin", 10.0, 15.0)
            .unwrap(),
        0.0,
        "新本人边界外应被裁掉"
    );
    assert_eq!(
        service
            .portrait_effective_weight(&entry_id, "skin", 25.0, 12.0)
            .unwrap(),
        0.0,
        "既有擦除应保留"
    );
    assert_eq!(
        service
            .portrait_effective_weight(&entry_id, "skin", 18.0, 21.0)
            .unwrap(),
        0.0,
        "保护应保留"
    );
    assert!(
        service
            .portrait_effective_weight(&entry_id, "skin", 20.0, 18.0)
            .unwrap()
            > 0.2,
        "新边界内有效区域应保留"
    );

    // 撤销恢复原边界、原皮肤与原引用。
    service.undo().unwrap();
    let undone = service.document().unwrap();
    let entry = undone.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(entry.person_object_id, old_person.object_id);
    assert_eq!(entry.skin_object_id.as_deref(), Some(skin_id.as_str()));
    let shaping = &undone.refine.as_ref().unwrap().shaping.entries[0];
    assert_eq!(shaping.person_object_id, old_person.object_id);
    let RepairEntry::Sampled(repair) = &undone.sampled_repairs.as_ref().unwrap().items[0] else {
        panic!("撤销后修复项仍为取样类型");
    };
    assert_eq!(
        repair.boundary.as_ref().unwrap().object_id,
        old_person.object_id
    );
}

fn setup_recompute_fixture(root: &Path) -> (EditorService, String, String, String) {
    let service = fixture_service(root, 40, 30);
    let old_person = service
        .paint_portrait_cover(&[stroke(20.0, 15.0, 12.0)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[stroke(20.0, 15.0, 11.0)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &old_person.object_id, &skin.object_id, false)
        .unwrap();
    (service, entry_id, old_person.object_id, skin.object_id)
}

#[test]
fn invalid_donor_blocks_until_disabled_and_ambiguous_boundary_keeps_old_edits() {
    let root = dir("blocked");
    let (service, entry_id, old_person, skin_id) = setup_recompute_fixture(&root);

    // 供体/来源越出新边界：先阻止采用。
    let mut repairs = SampledRepairSegment::default();
    repairs.items.push(RepairEntry::Sampled(repair_item(
        7,
        &skin_id,
        &old_person,
        (20.0, 18.0),
        (10.0, 15.0),
    )));
    commit_patches(&service, &[EditPatch::SampledRepairs(Some(repairs))]);
    settle_saves(&service);
    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    let before_doc = service.document().unwrap();

    service
        .stage_portrait_painted(
            "blocked-1",
            activation,
            revision,
            &entry_id,
            &old_person,
            "person",
            &[stroke(22.0, 15.0, 11.0)],
        )
        .unwrap();
    let wire = service
        .stage_portrait_recompute("blocked-1", activation, revision, &entry_id, "skin")
        .unwrap();
    assert!(wire.same_person);
    assert!(!wire.can_adopt, "供体越界时应阻止采用");
    assert!(
        wire.affected.iter().any(|item| item.kind == "repair"
            && item.label == "7"
            && item.status == "invalid_donor")
    );
    let blocked = service
        .adopt_portrait_stage("blocked-1", activation, revision)
        .unwrap_err();
    assert!(
        matches!(blocked, ServiceError::Fault(code) if code.contains("recompute_blocked")),
        "应采用受阻而不是部分写入: {blocked}"
    );
    assert_eq!(service.document().unwrap(), before_doc);
    assert_eq!(service.revision().unwrap(), revision);
    assert!(
        service
            .portrait_effective_weight(&entry_id, "skin", 10.0, 15.0)
            .unwrap()
            > 0.2,
        "受阻后旧编辑与旧范围保持可用"
    );
    service
        .cancel_portrait_stage(Some("blocked-1"), Some(activation))
        .unwrap();

    // 用户停用受影响项后重试：允许采用，停用项保持原样。
    let mut disabled = service.document().unwrap().sampled_repairs.unwrap();
    if let RepairEntry::Sampled(repair) = &mut disabled.items[0] {
        repair.enabled = false;
    }
    commit_patches(&service, &[EditPatch::SampledRepairs(Some(disabled))]);
    settle_saves(&service);
    let revision = service.revision().unwrap();
    service
        .stage_portrait_painted(
            "blocked-2",
            activation,
            revision,
            &entry_id,
            &old_person,
            "person",
            &[stroke(22.0, 15.0, 11.0)],
        )
        .unwrap();
    let wire = service
        .stage_portrait_recompute("blocked-2", activation, revision, &entry_id, "skin")
        .unwrap();
    assert!(wire.can_adopt, "停用受影响项后应允许采用: {wire:?}");
    assert!(
        wire.affected
            .iter()
            .any(|item| item.kind == "repair" && item.label == "7" && item.status == "keep")
    );
    let adopted = service
        .adopt_portrait_stage("blocked-2", activation, revision)
        .unwrap();
    assert_eq!(adopted.revision, revision + 1);

    // 归属不清（新边界与原边界几乎不重叠）：不能重绑，保留此前编辑。
    settle_saves(&service);
    let revision = service.revision().unwrap();
    let before_doc = service.document().unwrap();
    service
        .stage_portrait_painted(
            "ambiguous-1",
            activation,
            revision,
            &entry_id,
            adopted.person_object_id.clone().as_str(),
            "person",
            &[stroke(37.0, 27.0, 2.0)],
        )
        .unwrap();
    let wire = service
        .stage_portrait_recompute("ambiguous-1", activation, revision, &entry_id, "skin")
        .unwrap();
    assert!(!wire.same_person, "低重叠边界应判归属不清");
    assert!(!wire.can_adopt);
    let ambiguous = service
        .adopt_portrait_stage("ambiguous-1", activation, revision)
        .unwrap_err();
    assert!(
        matches!(ambiguous, ServiceError::Fault(code) if code.contains("recompute_ambiguous")),
        "归属不清应拒绝采用: {ambiguous}"
    );
    assert_eq!(service.document().unwrap(), before_doc);
    assert_eq!(service.revision().unwrap(), revision);
    assert!(
        service
            .portrait_effective_weight(&entry_id, "skin", 20.0, 18.0)
            .unwrap()
            > 0.2,
        "不能重绑时旧范围与参数保持"
    );
    service
        .cancel_portrait_stage(Some("ambiguous-1"), Some(activation))
        .unwrap();
}

fn view_spec(
    activation: u64,
    revision: u64,
    origin_x: u32,
    origin_y: u32,
    grid_width: u32,
    grid_height: u32,
    crop_view: bool,
) -> MaskOverlayViewSpec {
    MaskOverlayViewSpec {
        view_key: "frame-v417".to_string(),
        activation,
        revision,
        grid_width,
        grid_height,
        origin_x,
        origin_y,
        crop_view,
        max_side: Some(64),
        mode: Some("gray".to_string()),
        mask_id: None,
        component_id: None,
    }
}

fn alpha_centroid(view: &lumicraft_service::mask_overlay::MaskOverlayView) -> (f32, f32) {
    let mut sum = 0.0_f64;
    let mut sx = 0.0_f64;
    let mut sy = 0.0_f64;
    for y in 0..view.height {
        for x in 0..view.width {
            let value = f64::from(view.rgba[((y * view.width + x) * 4) as usize]);
            sum += value;
            sx += value * (f64::from(x) + 0.5);
            sy += value * (f64::from(y) + 0.5);
        }
    }
    if sum <= 0.0 {
        return (0.0, 0.0);
    }
    ((sx / sum) as f32, (sy / sum) as f32)
}

#[test]
fn presentation_frame_overlay_handles_crop_flip_perspective_liquify_and_rejects_stale() {
    let root = dir("view");
    let service = fixture_service(&root, 64, 48);
    let person = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 12.0)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 8.0)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    settle_saves(&service);
    let activation = service.activation_id();
    let revision = service.revision().unwrap();

    // 基准：成片 O 与源一致，覆盖重心位于 (20,24)。
    let base_view = service
        .portrait_overlay_view(
            &entry_id,
            "skin",
            &view_spec(activation, revision, 0, 0, 64, 48, false),
        )
        .unwrap();
    assert_eq!((base_view.width, base_view.height), (64, 48));
    let (bx, by) = alpha_centroid(&base_view);
    assert!((bx - 20.0).abs() < 2.0 && (by - 24.0).abs() < 2.0);

    // 偏心裁剪：输出 32×24，重心左移 10、上移 8。
    commit_patches(
        &service,
        &[EditPatch::Crop(Some(CropRect {
            x: 10,
            y: 8,
            width: 32,
            height: 24,
        }))],
    );
    settle_saves(&service);
    let revision = service.revision().unwrap();
    let cropped = service
        .portrait_overlay_view(
            &entry_id,
            "skin",
            &view_spec(activation, revision, 0, 0, 32, 24, false),
        )
        .unwrap();
    assert_eq!((cropped.width, cropped.height), (32, 24));
    let (cx, cy) = alpha_centroid(&cropped);
    assert!((cx - 10.0).abs() < 2.0 && (cy - 16.0).abs() < 2.0);
    // 子区域取样与整幅一致。
    let region = service
        .portrait_overlay_view(
            &entry_id,
            "skin",
            &view_spec(activation, revision, 5, 4, 10, 10, false),
        )
        .unwrap();
    assert_eq!((region.width, region.height), (10, 10));
    for y in 0..10 {
        for x in 0..10 {
            assert_eq!(
                region.rgba[((y * 10 + x) * 4) as usize],
                cropped.rgba[(((y + 4) * 32 + (x + 5)) * 4) as usize]
            );
        }
    }
    // 裁剪工具视图（G 网格）：可见整幅 64×48，覆盖仍在源位置。
    let crop_view = service
        .portrait_overlay_view(
            &entry_id,
            "skin",
            &view_spec(activation, revision, 0, 0, 64, 48, true),
        )
        .unwrap();
    let (gx, gy) = alpha_centroid(&crop_view);
    assert!((gx - 20.0).abs() < 2.0 && (gy - 24.0).abs() < 2.0);

    // 旧映射拒绝：过期修订与越界网格都不接收。
    let stale = view_spec(activation, revision + 7, 0, 0, 32, 24, false);
    assert!(matches!(
        service.portrait_overlay_view(&entry_id, "skin", &stale),
        Err(ServiceError::Stale(_))
    ));
    let outside = view_spec(activation, revision, 20, 10, 32, 24, false);
    assert!(matches!(
        service.portrait_overlay_view(&entry_id, "skin", &outside),
        Err(ServiceError::Stale(_))
    ));

    // 翻转：去掉裁框后输出 64×48，覆盖重心从 x≈20 镜像到 64−20=44。
    commit_patches(
        &service,
        &[
            EditPatch::Crop(None),
            EditPatch::FrameExtras(Some(FrameExtras {
                flip_h: true,
                ..FrameExtras::default()
            })),
        ],
    );
    settle_saves(&service);
    let revision = service.revision().unwrap();
    let flipped = service
        .portrait_overlay_view(
            &entry_id,
            "skin",
            &view_spec(activation, revision, 0, 0, 64, 48, false),
        )
        .unwrap();
    let (fx, fy) = alpha_centroid(&flipped);
    assert!((fx - 44.0).abs() < 2.0, "水平翻转后重心应镜像: {fx}");
    assert!((fy - 24.0).abs() < 2.0);

    // 透视：有效覆盖随映射移动，仍可在输出网格对齐找到。
    let extras = FrameExtras {
        perspective_p_milli: 120,
        perspective_q_milli: -80,
        ..FrameExtras::default()
    };
    commit_patches(&service, &[EditPatch::FrameExtras(Some(extras.clone()))]);
    settle_saves(&service);
    let revision = service.revision().unwrap();
    let perspective = service
        .portrait_overlay_view(
            &entry_id,
            "skin",
            &view_spec(activation, revision, 0, 0, 64, 48, false),
        )
        .unwrap();
    let (px, py) = alpha_centroid(&perspective);
    assert!(
        (px - 44.0).abs() > 0.5 || (py - 24.0).abs() > 0.5,
        "透视应改变覆盖在呈现帧的位置"
    );
    let geometry = FrameGeometry::new_extras(
        lumicraft_core::Extent::new(64, 48),
        lumicraft_core::Framing::NEUTRAL,
        None,
        Some(extras),
    )
    .unwrap();
    let mapped = geometry.source_to_grid(point(20.0, 24.0));
    let output = geometry.grid_to_output(mapped);
    let ox = (output.x as usize).min(63);
    let oy = (output.y as usize).min(47);
    assert!(
        perspective.rgba[(oy * 64 + ox) * 4] > 0,
        "映射后的呈现帧位置应有有效权重"
    );

    // 留白：缩放并保留空白时，画幅角落透明、中心仍有权重。
    commit_patches(
        &service,
        &[EditPatch::FrameExtras(Some(FrameExtras {
            zoom_milli: 500,
            blank: lumicraft_core::BlankPolicy::KeepBlank,
            ..FrameExtras::default()
        }))],
    );
    settle_saves(&service);
    let revision = service.revision().unwrap();
    let blank = service
        .portrait_overlay_view(
            &entry_id,
            "skin",
            &view_spec(activation, revision, 0, 0, 64, 48, false),
        )
        .unwrap();
    assert_eq!(blank.rgba[0], 0, "留白区域应透明");
    assert!(blank.rgba.iter().any(|&v| v > 0), "留白不应清掉有效覆盖");

    // 液化：形变后覆盖随逆映射移动，重心沿推笔方向偏移。
    commit_patches(&service, &[EditPatch::FrameExtras(None)]);
    commit_patches(
        &service,
        &[EditPatch::Liquify {
            index: 0,
            stroke: LiquifyStroke {
                radius: 14.0,
                strength: 0.8,
                points: vec![point(14.0, 24.0), point(24.0, 24.0)],
            },
        }],
    );
    settle_saves(&service);
    let revision = service.revision().unwrap();
    let liquified = service
        .portrait_overlay_view(
            &entry_id,
            "skin",
            &view_spec(activation, revision, 0, 0, 64, 48, false),
        )
        .unwrap();
    let (lx, ly) = alpha_centroid(&liquified);
    assert!(
        lx > bx + 0.5,
        "液化后覆盖重心应沿推笔方向移动: before {bx} after {lx}"
    );
    assert!((ly - by).abs() < 3.0);
}

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{BrushStroke, FrameExtras, GradientEnd};
use lumicraft_service::EditPatch;
use lumicraft_service::mask_overlay::MaskOverlayViewSpec;
use lumicraft_service::shaping_support::{ShapingCalibrateRequest, ShapingPartAdjust};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-shaping-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 48, |x, y| {
        // 高频渐变便于核对亚像素位移是否改变成片。
        image::Rgba([
            40 + ((x * 7 + y * 3) % 180) as u8,
            50 + ((y * 9 + x * 2) % 170) as u8,
            90 + ((x * 5) % 120) as u8,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn stroke(x: f32, y: f32, radius: f32, erase: bool) -> BrushStroke {
    BrushStroke {
        erase,
        radius,
        feather: 0.2,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn hard_stroke(x: f32, y: f32, radius: f32, erase: bool) -> BrushStroke {
    BrushStroke {
        erase,
        radius,
        feather: 0.1,
        paths: vec![vec![GradientEnd { x, y }]],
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

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * 64 + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

/// 双人遮挡夹具：A 在左（中心 20,24 r9），B 在右（中心 36,24 r12），交叠带 x≈24..29。
fn fixture_service(root: &Path) -> (EditorService, String, String) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let person_a = service
        .paint_portrait_cover(&[hard_stroke(20.0, 24.0, 9.0, false)], false)
        .unwrap();
    let skin_a = service
        .paint_portrait_cover(&[hard_stroke(20.0, 24.0, 8.0, false)], false)
        .unwrap();
    let (entry_a, _) = service
        .bind_portrait_range("", &person_a.object_id, &skin_a.object_id, false)
        .unwrap();
    let person_b = service
        .paint_portrait_cover(&[hard_stroke(36.0, 24.0, 12.0, false)], false)
        .unwrap();
    let skin_b = service
        .paint_portrait_cover(&[hard_stroke(36.0, 24.0, 11.0, false)], false)
        .unwrap();
    let (entry_b, _) = service
        .bind_portrait_range("", &person_b.object_id, &skin_b.object_id, false)
        .unwrap();
    assert_ne!(entry_a, entry_b);
    (service, person_a.object_id, entry_a)
}

fn calibrate(
    service: &EditorService,
    entry_id: &str,
    person_object_id: &str,
    part_id: &str,
    start: [f64; 2],
    end: [f64; 2],
    boundary: Option<f64>,
    inner: Option<f64>,
    outer: Option<f64>,
) -> lumicraft_service::shaping_support::ShapingActionWire {
    service
        .calibrate_shaping_part(&ShapingCalibrateRequest {
            entry_id: entry_id.to_string(),
            person_object_id: person_object_id.to_string(),
            part_id: part_id.to_string(),
            start,
            end,
            boundary,
            inner,
            outer,
        })
        .unwrap()
}

fn paint_shape(
    service: &EditorService,
    entry_id: &str,
    part_id: &str,
    mode: &str,
    strokes: &[BrushStroke],
) -> lumicraft_service::shaping_support::ShapingActionWire {
    let cover = service
        .paint_shaping_range(entry_id, part_id, mode, strokes)
        .unwrap();
    service
        .bind_shaping_range(entry_id, part_id, &cover.object_id, mode)
        .unwrap()
}

fn view_spec(
    activation: u64,
    revision: u64,
    grid_width: u32,
    grid_height: u32,
) -> MaskOverlayViewSpec {
    MaskOverlayViewSpec {
        view_key: "frame-v417-shaping".to_string(),
        activation,
        revision,
        grid_width,
        grid_height,
        origin_x: 0,
        origin_y: 0,
        crop_view: false,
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
fn calibration_builds_support_and_respects_contour_fixed_end_and_neighbor() {
    let root = dir("calibrate");
    let (service, person_a, entry_a) = fixture_service(&root);
    settle_saves(&service);

    // 共用人物选择下尚未建立形变条目：候选按同一人物核对，不建空条目。
    let suggest = service.suggest_shaping_candidates(&entry_a).unwrap();
    assert_eq!(suggest.entry_id, "");
    assert_eq!(suggest.person_object_id, person_a);
    assert!(suggest.candidates.len() >= 16);
    assert!(service.document().unwrap().refine.is_none());

    let baseline = export(&service);
    let revision_before = service.revision().unwrap();

    // 手工标定左肩：起点（固定端）(15.5,24.5) → 终点 (25.5,24.5)，外半径 12 覆盖邻人交叠。
    let wire = calibrate(
        &service,
        &entry_a,
        &person_a,
        "shoulder_left",
        [15.5, 24.5],
        [25.5, 24.5],
        None,
        None,
        Some(12.0),
    );
    assert!(wire.ok, "标定应成功: {wire:?}");
    assert!(wire.previous.is_none());
    assert!(wire.changed);
    let part = wire.part.unwrap();
    assert_eq!(part.entry_id, wire.entry_id);
    assert_eq!(part.kind, "shoulder");
    assert_eq!(part.side, "left");
    assert!(part.calibrated);
    assert_eq!(part.fixed_end, Some([15.5, 24.5]));
    assert!(part.range_object_id.is_some(), "缺支撑时应生成支撑范围");
    assert_eq!(part.amount, 0.0);
    assert_eq!(part.geometry.as_ref().unwrap().center, [20.5, 24.5]);
    assert_eq!(part.geometry.as_ref().unwrap().boundary, 5.0);
    // 标定保留来源：同人再次标定不新建条目。
    let revision_after_calibrate = wire.revision;
    assert!(revision_after_calibrate > revision_before);

    // 位移量调到 0.4：中心有位移、固定端为 0、邻人区与本人轮廓外为 0。
    let adjusted = service
        .adjust_shaping_part(
            &wire.entry_id,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.4),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(adjusted.ok, "调力度应成功: {adjusted:?}");
    let action_center = service
        .shaping_effective_weight(&wire.entry_id, "shoulder_left", "action", 20.5, 24.5)
        .unwrap();
    let action_fixed = service
        .shaping_effective_weight(&wire.entry_id, "shoulder_left", "action", 15.5, 24.5)
        .unwrap();
    let action_neighbor = service
        .shaping_effective_weight(&wire.entry_id, "shoulder_left", "action", 27.5, 24.5)
        .unwrap();
    let action_outside = service
        .shaping_effective_weight(&wire.entry_id, "shoulder_left", "action", 10.5, 24.5)
        .unwrap();
    assert!(action_center > 0.3, "中心作用区应有权重: {action_center}");
    assert!(action_fixed < 0.05, "肩部固定端位移应为 0: {action_fixed}");
    assert!(
        action_neighbor < 0.05,
        "邻人交叠处应被排除: {action_neighbor}"
    );
    assert!(
        action_outside < 0.05,
        "本人轮廓外应无位移: {action_outside}"
    );

    // 成片像素核对：中心改变，固定端/邻人/轮廓外逐字节不变。
    let shaped = export(&service);
    assert_ne!(pixel(&shaped, 20, 24), pixel(&baseline, 20, 24));
    assert_eq!(pixel(&shaped, 15, 24), pixel(&baseline, 15, 24));
    assert_eq!(pixel(&shaped, 27, 24), pixel(&baseline, 27, 24));
    assert_eq!(pixel(&shaped, 10, 24), pixel(&baseline, 10, 24));
    // 支撑覆盖与检查图：中心权重 > 0，邻人区为 0。
    let support_center = service
        .shaping_effective_weight(&wire.entry_id, "shoulder_left", "support", 20.5, 24.5)
        .unwrap();
    let support_neighbor = service
        .shaping_effective_weight(&wire.entry_id, "shoulder_left", "support", 27.5, 24.5)
        .unwrap();
    assert!(
        support_center > 0.8,
        "本人范围内支撑应接近全权重: {support_center}"
    );
    assert!(
        support_neighbor < 0.05,
        "邻人交叠不应进入支撑: {support_neighbor}"
    );
    let overlay = service
        .shaping_effective_overlay(&wire.entry_id, "shoulder_left", "action", "gray")
        .unwrap();
    assert!(overlay.width > 0 && overlay.height > 0);
    let gray_at = |x: usize, y: usize| overlay.rgba[(y * overlay.width as usize + x) * 4];
    let cx = (20.0 / 64.0 * overlay.width as f32) as usize;
    let cy = (24.0 / 48.0 * overlay.height as f32) as usize;
    assert!(gray_at(cx, cy) > 0, "检查图在作用区应有灰度");
    assert_eq!(gray_at(0, 0), 0, "检查图角落应为零");
}

#[test]
fn protection_exclude_restore_and_reset_keep_geometry() {
    let root = dir("protect");
    let (service, person_a, entry_a) = fixture_service(&root);
    settle_saves(&service);
    let baseline = export(&service);
    let wire = calibrate(
        &service,
        &entry_a,
        &person_a,
        "shoulder_left",
        [15.0, 24.0],
        [25.0, 24.0],
        None,
        None,
        Some(12.0),
    );
    assert!(wire.ok);
    let entry_id = wire.entry_id;
    let adjusted = service
        .adjust_shaping_part(
            &entry_id,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.5),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(adjusted.ok);
    let shaped = export(&service);
    assert_ne!(pixel(&shaped, 20, 24), pixel(&baseline, 20, 24));

    // 画保护（如眼唇/背景直线）：作用区回零、成片该处回基线；擦除保护后恢复。
    let protected = paint_shape(
        &service,
        &entry_id,
        "shoulder_left",
        "protect",
        &[stroke(20.0, 24.0, 2.0, false)],
    );
    assert!(protected.ok && protected.part.unwrap().protect_object_id.is_some());
    let protect_weight = service
        .shaping_effective_weight(&entry_id, "shoulder_left", "protect", 20.0, 24.0)
        .unwrap();
    assert!(protect_weight > 0.8);
    assert_eq!(
        service
            .shaping_effective_weight(&entry_id, "shoulder_left", "action", 20.0, 24.0)
            .unwrap(),
        0.0
    );
    let protected_export = export(&service);
    assert_eq!(
        pixel(&protected_export, 20, 24),
        pixel(&baseline, 20, 24),
        "保护内应回到基线"
    );
    assert_ne!(
        pixel(&protected_export, 23, 24),
        pixel(&baseline, 23, 24),
        "保护外仍保留位移"
    );
    let erased = paint_shape(
        &service,
        &entry_id,
        "shoulder_left",
        "protect",
        &[stroke(20.0, 24.0, 2.0, true)],
    );
    assert!(erased.ok);
    assert!(
        service
            .shaping_effective_weight(&entry_id, "shoulder_left", "action", 20.0, 24.0)
            .unwrap()
            > 0.3,
        "擦除保护后作用区应恢复"
    );

    // 排除区：在 (23,24) 画排除，该处位移为 0。
    let excluded = paint_shape(
        &service,
        &entry_id,
        "shoulder_left",
        "exclude",
        &[stroke(23.0, 24.0, 1.5, false)],
    );
    assert!(excluded.ok && excluded.part.unwrap().exclude_object_id.is_some());
    assert_eq!(
        service
            .shaping_effective_weight(&entry_id, "shoulder_left", "action", 23.0, 24.0)
            .unwrap(),
        0.0
    );
    let exclude_weight = service
        .shaping_effective_weight(&entry_id, "shoulder_left", "exclude", 23.0, 24.0)
        .unwrap();
    assert!(exclude_weight > 0.8);

    // 恢复权重：0.5 减半、1.0 归零；复位清位移与恢复但保留几何与保护/排除。
    let base_weight = service
        .shaping_effective_weight(&entry_id, "shoulder_left", "action", 20.0, 24.0)
        .unwrap();
    assert!(base_weight > 0.3);
    let half = service
        .adjust_shaping_part(
            &entry_id,
            "shoulder_left",
            &ShapingPartAdjust {
                restore: Some(0.5),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(half.ok);
    let half_weight = service
        .shaping_effective_weight(&entry_id, "shoulder_left", "action", 20.0, 24.0)
        .unwrap();
    assert!(
        (half_weight - base_weight * 0.5).abs() < 0.05,
        "半恢复应把作用权重减半: base {base_weight} half {half_weight}"
    );
    let full = service
        .adjust_shaping_part(
            &entry_id,
            "shoulder_left",
            &ShapingPartAdjust {
                restore: Some(1.0),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(full.ok);
    assert_eq!(
        service
            .shaping_effective_weight(&entry_id, "shoulder_left", "action", 20.0, 24.0)
            .unwrap(),
        0.0
    );
    let reset = service.reset_part(&entry_id, "shoulder_left").unwrap();
    assert!(reset.changed());
    let doc = service.document().unwrap();
    let part = &doc.refine.as_ref().unwrap().shaping.entries[0].parts[0];
    assert_eq!(part.params.amount, 0.0);
    assert_eq!(part.restore, 0.0);
    assert!(part.geometry.is_some(), "复位保留标定几何");
    assert!(part.range_object_id.is_some(), "复位保留支撑");
    assert!(part.exclude_object_id.is_some(), "复位保留排除");
}

#[test]
fn flip_keeps_person_side_and_mirrors_presentation_overlay() {
    let root = dir("flip");
    let (service, person_a, entry_a) = fixture_service(&root);
    settle_saves(&service);
    let wire = calibrate(
        &service,
        &entry_a,
        &person_a,
        "shoulder_left",
        [15.0, 24.0],
        [25.0, 24.0],
        None,
        None,
        Some(12.0),
    );
    assert!(wire.ok);
    let entry_id = wire.entry_id;
    let adjusted = service
        .adjust_shaping_part(
            &entry_id,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.4),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(adjusted.ok);
    let source_weight_before = service
        .shaping_effective_weight(&entry_id, "shoulder_left", "action", 20.0, 24.0)
        .unwrap();
    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    let before_view = service
        .shaping_overlay_view(
            &entry_id,
            "shoulder_left",
            "action",
            &view_spec(activation, revision, 64, 48),
        )
        .unwrap();
    let (bx, by) = alpha_centroid(&before_view);
    assert!(bx > 18.0 && bx < 24.0, "标定后重心在作用区: {bx}");
    assert!((by - 24.0).abs() < 3.0);

    // 水平翻转只改变呈现：源作用区与人物侧别不变，呈现帧覆盖重心镜像。
    commit_patches(
        &service,
        &[EditPatch::FrameExtras(Some(FrameExtras {
            flip_h: true,
            ..FrameExtras::default()
        }))],
    );
    settle_saves(&service);
    let doc = service.document().unwrap();
    let part = &doc.refine.as_ref().unwrap().shaping.entries[0].parts[0];
    assert_eq!(
        part.side,
        lumicraft_core::BodySide::Left,
        "翻转不交换人物侧别"
    );
    let source_weight_after = service
        .shaping_effective_weight(&entry_id, "shoulder_left", "action", 20.0, 24.0)
        .unwrap();
    assert!(
        (source_weight_after - source_weight_before).abs() < 1.0e-6,
        "源网格作用区不随呈现翻转改变"
    );
    let revision = service.revision().unwrap();
    let after_view = service
        .shaping_overlay_view(
            &entry_id,
            "shoulder_left",
            "action",
            &view_spec(activation, revision, 64, 48),
        )
        .unwrap();
    let (ax, ay) = alpha_centroid(&after_view);
    assert!(
        (ax - (64.0 - bx)).abs() < 2.0,
        "翻转后覆盖重心应镜像: before {bx} after {ax}"
    );
    assert!((ay - by).abs() < 2.0);
    // 过期修订拒绝。
    let stale = view_spec(activation, revision + 5, 64, 48);
    assert!(matches!(
        service.shaping_overlay_view(&entry_id, "shoulder_left", "action", &stale),
        Err(ServiceError::Stale(_))
    ));
}

#[test]
fn recalibration_preserves_params_protection_and_rejects_transition_or_fold() {
    let root = dir("recalibrate");
    let (service, person_a, entry_a) = fixture_service(&root);
    settle_saves(&service);
    let wire = calibrate(
        &service,
        &entry_a,
        &person_a,
        "shoulder_left",
        [15.0, 24.0],
        [25.0, 24.0],
        None,
        None,
        Some(12.0),
    );
    assert!(wire.ok);
    let entry_id = wire.entry_id;
    let support_id = wire.part.as_ref().unwrap().range_object_id.clone();
    let adjusted = service
        .adjust_shaping_part(
            &entry_id,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.4),
                restore: Some(0.2),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(adjusted.ok);
    let protected = paint_shape(
        &service,
        &entry_id,
        "shoulder_left",
        "protect",
        &[stroke(20.0, 24.0, 2.0, false)],
    );
    assert!(protected.ok);
    let protect_id = protected.part.unwrap().protect_object_id.unwrap();
    let before_doc = service.document().unwrap();
    let before_revision = service.revision().unwrap();
    let old_geometry = before_doc.refine.as_ref().unwrap().shaping.entries[0].parts[0]
        .geometry
        .clone()
        .unwrap();

    // 重标定取消/无效锚点：保留原标定与参数。
    let invalid = calibrate(
        &service,
        &entry_id,
        &person_a,
        "shoulder_left",
        [20.0, 24.0],
        [20.5, 24.0],
        None,
        None,
        None,
    );
    assert!(!invalid.ok);
    assert_eq!(invalid.reason, "anchor_invalid");
    assert_eq!(service.document().unwrap(), before_doc);
    assert_eq!(service.revision().unwrap(), before_revision);

    // 过渡不足：外半径与内半径间距过小，保留此前编辑。
    let narrow = calibrate(
        &service,
        &entry_id,
        &person_a,
        "shoulder_left",
        [14.0, 24.0],
        [24.0, 24.0],
        Some(100.0),
        None,
        None,
    );
    assert!(!narrow.ok);
    assert_eq!(narrow.reason, "transition_insufficient");
    assert_eq!(service.document().unwrap(), before_doc);
    assert_eq!(service.revision().unwrap(), before_revision);

    // 可能折叠：保留的位移量在新过渡下会使位移场不可逆，返回上限且不写档。
    let folded = calibrate(
        &service,
        &entry_id,
        &person_a,
        "shoulder_left",
        [14.0, 24.0],
        [24.0, 24.0],
        Some(5.0),
        Some(2.0),
        Some(2.6),
    );
    assert!(!folded.ok);
    assert_eq!(folded.reason, "fold_risk");
    assert!(folded.limit.is_some());
    assert_eq!(service.document().unwrap(), before_doc);
    assert_eq!(service.revision().unwrap(), before_revision);
    // 参数调整遇折叠同样保留原值并给出上限。
    let adjust_fold = service
        .adjust_shaping_part(
            &entry_id,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(1.0),
                inner: Some(2.5),
                outer: Some(3.2),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(!adjust_fold.ok);
    assert_eq!(adjust_fold.reason, "fold_risk");
    assert!(adjust_fold.limit.is_some());
    assert_eq!(service.document().unwrap(), before_doc);
    assert_eq!(service.revision().unwrap(), before_revision);

    // 有效重标定：几何更新，位移量/恢复/保护/支撑保留；可撤销恢复旧几何。
    let recalibrated = calibrate(
        &service,
        &entry_id,
        &person_a,
        "shoulder_left",
        [13.0, 24.0],
        [23.0, 24.0],
        None,
        None,
        Some(12.0),
    );
    assert!(recalibrated.ok, "重标定应成功: {recalibrated:?}");
    assert!(
        recalibrated.previous.is_some(),
        "重标定应返回旧标定供前后对照"
    );
    let previous = recalibrated.previous.unwrap();
    assert_eq!(previous.geometry.unwrap().start, [15.0, 24.0]);
    let part = recalibrated.part.unwrap();
    assert_eq!(part.geometry.as_ref().unwrap().start, [13.0, 24.0]);
    assert_eq!(part.amount, 0.4, "保留原位移量");
    assert_eq!(part.restore, 0.2, "保留原恢复权重");
    assert_eq!(part.protect_object_id.as_deref(), Some(protect_id.as_str()));
    assert_eq!(part.range_object_id, support_id, "保留已有支撑对象");
    service.undo().unwrap();
    let undone = service.document().unwrap();
    let part = &undone.refine.as_ref().unwrap().shaping.entries[0].parts[0];
    assert_eq!(part.geometry.as_ref().unwrap(), &old_geometry);
    assert_eq!(part.params.amount, 0.4);
}

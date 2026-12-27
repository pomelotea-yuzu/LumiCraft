#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::default_trait_access
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BlendOp, BrushFootprint, BrushStroke, ComponentGeometry, EdgeAdjust, FreezeStroke, GradientEnd,
    LiquifyKind, LiquifyRestore, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
    ParamValue, Point, PortraitSegment, RefineSegment, RefineStroke, RepairSpot, ToneParams,
};
use lumicraft_service::mask_overlay::MaskOverlayViewSpec;
use lumicraft_service::refine::RefineProjectDirection;
use lumicraft_service::shaping_support::{ShapingCalibrateRequest, ShapingPartAdjust};
use lumicraft_service::{EditPatch, EditorService};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-liquify-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 48, |x, y| {
        let checker = if (x + y) % 2 == 0 { 22_i32 } else { -22_i32 };
        // 中心附近一颗小暗斑，便于核对成片位置差异。
        let blob = if (x as i32 - 28).pow(2) + (y as i32 - 24).pow(2) <= 9 {
            -30
        } else {
            0
        };
        let channel = |base: i32| (base + checker + blob).clamp(0, 255) as u8;
        image::Rgba([
            channel(40 + ((x * 7 + y * 3) % 180) as i32),
            channel(50 + ((y * 9 + x * 2) % 170) as i32),
            channel(90 + ((x * 5) % 120) as i32),
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn fixture_service(root: &Path) -> EditorService {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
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

fn luma(px: &[u8]) -> f32 {
    0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2])
}

fn brush(center: Point, radius: f64) -> BrushFootprint {
    BrushFootprint {
        center,
        axis_u: [radius, 0.0],
        axis_v: [0.0, radius],
    }
}

fn push_stroke(
    id: &str,
    anchors: &[(f64, f64)],
    deltas: &[[f64; 2]],
    radius: f64,
    strength: f64,
    freeze_ref: u32,
) -> RefineStroke {
    let points: Vec<Point> = anchors.iter().map(|&(x, y)| Point::new(x, y)).collect();
    RefineStroke {
        id: id.to_string(),
        kind: LiquifyKind::Push,
        anchors: points.clone(),
        deltas: deltas.to_vec(),
        brushes: points.iter().map(|&point| brush(point, radius)).collect(),
        softness: 0.0,
        strength,
        freeze_ref,
        disabled: false,
    }
}

fn radial_stroke(
    id: &str,
    kind: LiquifyKind,
    center: (f64, f64),
    radius: f64,
    strength: f64,
) -> RefineStroke {
    let point = Point::new(center.0, center.1);
    let amp = radius * 0.18;
    RefineStroke {
        id: id.to_string(),
        kind,
        anchors: vec![point, point],
        deltas: vec![[amp, 0.0]],
        brushes: vec![brush(point, radius), brush(point, radius)],
        softness: 0.5,
        strength,
        freeze_ref: 0,
        disabled: false,
    }
}

fn view_spec(activation: u64, revision: u64, mask_id: Option<u32>) -> MaskOverlayViewSpec {
    MaskOverlayViewSpec {
        view_key: "frame-v417-liquify".to_string(),
        activation,
        revision,
        grid_width: 64,
        grid_height: 48,
        origin_x: 0,
        origin_y: 0,
        crop_view: false,
        max_side: Some(64),
        mode: Some("gray".to_string()),
        mask_id,
        component_id: None,
    }
}

fn ev_param(ev: f32) -> ParamSet {
    let key = lumicraft_core::spec_for_str("exposure.ev")
        .unwrap()
        .key
        .clone();
    let mut params = ParamSet::new();
    params
        .insert(
            &key,
            ParamValue::F32(ev),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    params
}

fn dab(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

#[test]
fn push_break_restore_and_radial_are_local_and_unchanged_not_recorded() {
    let root = dir("flow");
    let service = fixture_service(&root);
    settle_saves(&service);
    let baseline = export(&service);

    // 一笔带留白断点的推移：两段有效推力，断点段推力为 0。
    let mut segment = RefineSegment::default();
    segment.liquify.strokes.push(push_stroke(
        "s1",
        &[(12.0, 24.0), (16.0, 24.0), (32.0, 24.0), (36.0, 24.0)],
        &[[1.0, 0.0], [0.0, 0.0], [1.0, 0.0]],
        4.0,
        0.5,
        0,
    ));
    service.apply_refine_segment(Some(segment.clone())).unwrap();
    {
        let field = segment.compile().unwrap();
        let at_first = field.displacement(Point::new(16.0, 24.0));
        let at_gap = field.displacement(Point::new(24.0, 24.0));
        let at_second = field.displacement(Point::new(32.0, 24.0));
        assert!(at_first[0] > 0.3, "断点前有效段应有位移: {at_first:?}");
        assert!(
            at_gap[0].abs() < 0.05 && at_gap[1].abs() < 0.05,
            "留白断点之间不得拖拽纹理: {at_gap:?}"
        );
        assert!(at_second[0] > 0.3, "断点后有效段应有位移: {at_second:?}");
    }
    let shaped = export(&service);
    assert_ne!(pixel(&shaped, 16, 24), pixel(&baseline, 16, 24));
    assert_eq!(pixel(&shaped, 24, 24), pixel(&baseline, 24, 24));
    assert_ne!(pixel(&shaped, 32, 24), pixel(&baseline, 32, 24));

    // 局部恢复只作用于目标笔在恢复笔范围处的位移。
    segment.liquify.restores.push(LiquifyRestore {
        id: "r1".to_string(),
        targets: vec!["s1".to_string()],
        brush: brush(Point::new(32.0, 24.0), 3.0),
        weights: vec![1.0],
        disabled: false,
    });
    service.apply_refine_segment(Some(segment.clone())).unwrap();
    {
        let field = segment.compile().unwrap();
        let restored = field.displacement(Point::new(32.0, 24.0));
        let untouched = field.displacement(Point::new(16.0, 24.0));
        assert!(
            restored[0].abs() < 0.05,
            "恢复笔处位移应拉回零: {restored:?}"
        );
        assert!(
            untouched[0] > 0.3,
            "未恢复的原笔位置保留位移: {untouched:?}"
        );
    }

    // 膨胀/收缩方向相反，且在作用半径外无位移。
    let mut radial = RefineSegment::default();
    radial.liquify.strokes.push(radial_stroke(
        "i1",
        LiquifyKind::Inflate,
        (20.0, 24.0),
        8.0,
        0.8,
    ));
    radial.liquify.strokes.push(radial_stroke(
        "d1",
        LiquifyKind::Deflate,
        (44.0, 24.0),
        8.0,
        0.8,
    ));
    let field = radial.compile().unwrap();
    let inflate_edge = field.displacement(Point::new(25.0, 24.0));
    let deflate_left = field.displacement(Point::new(39.0, 24.0));
    let deflate_right = field.displacement(Point::new(49.0, 24.0));
    assert!(inflate_edge[0] > 0.05, "膨胀向外推: {inflate_edge:?}");
    assert!(
        deflate_left[0] > 0.05,
        "收缩把左侧点拉向中心: {deflate_left:?}"
    );
    assert!(
        deflate_right[0] < -0.05,
        "收缩把右侧点拉向中心: {deflate_right:?}"
    );
    assert_eq!(field.displacement(Point::new(20.0, 8.0)), [0.0, 0.0]);
    service.apply_refine_segment(Some(radial)).unwrap();
    let radial_export = export(&service);
    assert_ne!(radial_export, shaped, "径向笔应改变成片");

    // 无效/同值提交不写历史也不推进修订。
    let doc = service.document().unwrap();
    let revision = service.revision().unwrap();
    let undo_depth = service.undo_depth();
    let outcome = service.apply_refine_segment(doc.refine.clone()).unwrap();
    assert!(!outcome.changed());
    assert_eq!(service.revision().unwrap(), revision);
    assert_eq!(service.undo_depth(), undo_depth, "同值提交不入历史");
}

#[test]
fn freeze_thaw_keeps_old_stroke_reference_and_new_stroke_is_free() {
    let root = dir("freeze");
    let service = fixture_service(&root);
    settle_saves(&service);
    let freeze = FreezeStroke {
        id: "f1".to_string(),
        points: vec![Point::new(24.0, 12.0), Point::new(24.0, 36.0)],
        radius: 5.0,
        strength: 1.0,
    };
    let mut segment = RefineSegment::default();
    segment.liquify.freeze = vec![freeze.clone()];
    segment.liquify.freeze_version = 1;
    segment.liquify.strokes.push(push_stroke(
        "s1",
        &[(20.0, 24.0), (28.0, 24.0)],
        &[[2.0, 0.0]],
        4.0,
        0.25,
        1,
    ));
    service.apply_refine_segment(Some(segment.clone())).unwrap();
    {
        let field = segment.compile().unwrap();
        let on_frozen = field.displacement(Point::new(24.0, 24.0));
        let away = field.displacement(Point::new(28.0, 24.0));
        assert!(
            on_frozen[0].abs() < 0.1,
            "冻结区应约束落笔时的推移: {on_frozen:?}"
        );
        assert!(away[0] > 0.2, "冻结区外保留位移: {away:?}");
    }

    // 解冻（清空当前冻结区）但保留旧笔引用的冻结版本。
    segment.liquify.frozen_versions.insert(1, vec![freeze]);
    segment.liquify.freeze.clear();
    segment.liquify.freeze_version = 2;
    service.apply_refine_segment(Some(segment.clone())).unwrap();
    {
        let field = segment.compile().unwrap();
        let on_old_frozen = field.displacement(Point::new(24.0, 24.0));
        assert!(
            on_old_frozen[0].abs() < 0.1,
            "解冻后旧笔仍沿用落笔时冻结: {on_old_frozen:?}"
        );
    }

    // 解冻后新落笔不引用冻结（freeze_ref=0），可在原冻结线处推动。
    segment.liquify.strokes.push(push_stroke(
        "s2",
        &[(20.0, 24.0), (28.0, 24.0)],
        &[[2.0, 0.0]],
        4.0,
        0.25,
        0,
    ));
    service.apply_refine_segment(Some(segment.clone())).unwrap();
    {
        let field = segment.compile().unwrap();
        let at_line = field.displacement(Point::new(24.0, 24.0));
        assert!(at_line[0] > 0.2, "解冻后的新笔不受旧冻结约束: {at_line:?}");
    }
}

fn shape_fixture(service: &EditorService) -> (String, String) {
    let person = service
        .paint_portrait_cover(&[dab(32.0, 24.0, 22.0)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[dab(32.0, 24.0, 20.0)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    (person.object_id, entry_id)
}

fn calibrate_jaw(service: &EditorService, person: &str, entry_id: &str) -> String {
    let wire = service
        .calibrate_shaping_part(&ShapingCalibrateRequest {
            entry_id: entry_id.to_string(),
            person_object_id: person.to_string(),
            part_id: "jaw".to_string(),
            start: [26.0, 24.0],
            end: [38.0, 24.0],
            boundary: None,
            inner: None,
            outer: None,
        })
        .unwrap();
    assert!(wire.ok, "标定应成功: {wire:?}");
    let shape_entry = wire.entry_id;
    let adjusted = service
        .adjust_shaping_part(
            &shape_entry,
            "jaw",
            &ShapingPartAdjust {
                amount: Some(0.5),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(adjusted.ok);
    shape_entry
}

#[test]
fn shape_first_then_push_and_independent_group_toggles() {
    let root = dir("shapepush");
    let service = fixture_service(&root);
    let (person, _entry_id) = shape_fixture(&service);
    settle_saves(&service);
    let baseline = export(&service);
    let shape_entry = calibrate_jaw(&service, &person, "");
    settle_saves(&service);
    let activation = service.activation_id();
    let revision = service.revision().unwrap();

    // 先调脸形：源点 (32,24) 正向投到呈现帧应沿 +x 移动。
    let forward = service
        .project_refine_points(
            activation,
            revision,
            RefineProjectDirection::ToView,
            &[(32.0, 24.0), (32.0, 20.0), (36.0, 20.0)],
        )
        .unwrap();
    assert!(
        forward[0].0 > 32.2,
        "脸形位移应体现在呈现帧: {:?}",
        forward[0]
    );
    let export_shaping = export(&service);
    assert_ne!(export_shaping, baseline);

    // 在呈现帧上拖动推移：经完整形变回投得到源锚点与推力。
    let mapped = service
        .project_refine_points(
            activation,
            revision,
            RefineProjectDirection::ToSource,
            &[forward[1], forward[2]],
        )
        .unwrap();
    let delta = [mapped[1].0 - mapped[0].0, mapped[1].1 - mapped[0].1];
    assert!(
        delta[0] > 2.0 && delta[1].abs() < 0.6,
        "回投推力应沿拖动方向: {delta:?}"
    );
    let mut segment = service.document().unwrap().refine.unwrap();
    segment.liquify.strokes.push(push_stroke(
        "s1",
        &[mapped[0], mapped[1]],
        &[delta],
        5.0,
        0.25,
        0,
    ));
    service.apply_refine_segment(Some(segment)).unwrap();
    settle_saves(&service);
    let export_both = export(&service);
    assert_ne!(export_both, export_shaping, "先调脸形再手推应继续改变成片");

    // 投影往返：组合位移下 ToSource(ToView(s)) 仍回到 s。
    let revision = service.revision().unwrap();
    let back = service
        .project_refine_points(
            activation,
            revision,
            RefineProjectDirection::ToSource,
            &[forward[0]],
        )
        .unwrap();
    assert!(
        (back[0].0 - 32.0).abs() < 0.6 && (back[0].1 - 24.0).abs() < 0.6,
        "组合形变投影应往返一致: {back:?}"
    );

    // 两组独立停用：关液化回到仅脸形；再关脸形回到基线。
    service.set_liquify_enabled(false).unwrap();
    settle_saves(&service);
    let only_shaping = export(&service);
    assert_eq!(only_shaping, export_shaping, "停用液化只保留脸形效果");
    service.set_liquify_enabled(true).unwrap();
    service.set_shaping_enabled(false).unwrap();
    settle_saves(&service);
    let only_liquify = export(&service);
    assert_ne!(only_liquify, baseline, "停用脸形仍保留液化效果");
    assert_ne!(only_liquify, export_both);
    service.set_liquify_enabled(false).unwrap();
    settle_saves(&service);
    assert_eq!(export(&service), baseline, "两组都停用回到基线");
    let _ = shape_entry;
}

#[test]
fn deformed_alignment_for_portrait_range_mask_and_repair() {
    let root = dir("align");
    let service = fixture_service(&root);
    let (person, entry_id) = shape_fixture(&service);
    settle_saves(&service);
    let baseline = export(&service);
    let _shape_entry = calibrate_jaw(&service, &person, "");
    let adjusted = service
        .adjust_shaping_part(
            service
                .document()
                .unwrap()
                .refine
                .as_ref()
                .unwrap()
                .shaping
                .entries[0]
                .entry_id
                .as_str(),
            "jaw",
            &ShapingPartAdjust {
                amount: Some(0.4),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(adjusted.ok);
    settle_saves(&service);
    let deformed = export(&service);
    assert_ne!(deformed, baseline);
    let activation = service.activation_id();

    // 形变后再调肤色，选出两处确有肤色变化的呈现帧像素：
    // 一处用于在画面点选补绘保护，另一处远离保护验证仍生效。
    let mut entry = service
        .document()
        .unwrap()
        .portrait
        .as_ref()
        .unwrap()
        .find(&entry_id)
        .unwrap()
        .clone();
    entry.tone = ToneParams {
        cool_warm: 0.8,
        ..ToneParams::identity()
    };
    service
        .apply_portrait(Some(PortraitSegment {
            version: 1,
            entries: vec![entry],
        }))
        .unwrap();
    settle_saves(&service);
    let smoothed = export(&service);
    assert_ne!(smoothed, deformed, "形变后肤色应改变成片");
    let revision = service.revision().unwrap();
    let inside_skin = |source: (f64, f64)| (source.0 - 32.0).hypot(source.1 - 24.0) < 16.0;
    let mut primary: Option<(u32, u32, (f64, f64))> = None;
    let mut secondary: Option<(u32, u32)> = None;
    for y in 8..40_u32 {
        for x in 16..48_u32 {
            if pixel(&smoothed, x, y) == pixel(&deformed, x, y) {
                continue;
            }
            let w = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let source = service
                .project_refine_points(activation, revision, RefineProjectDirection::ToSource, &[w])
                .unwrap()[0];
            if !inside_skin(source) {
                continue;
            }
            if primary.is_none() {
                primary = Some((x, y, w));
                continue;
            }
            if let Some((_, _, w0)) = primary
                && (w.0 - w0.0).hypot(w.1 - w0.1) > 12.0
            {
                secondary = Some((x, y));
                break;
            }
        }
        if secondary.is_some() {
            break;
        }
    }
    let (ix0, iy0, w0) = primary.expect("应找到形变后肤色变化的呈现帧像素");
    let (ix1, iy1) = secondary.expect("应找到远离保护的第二个变化像素");
    // 画面点选 W0 以工具口径回投源网格；再正向投影应回到点选处。
    let click = service
        .project_refine_points(
            activation,
            revision,
            RefineProjectDirection::ToSource,
            &[w0],
        )
        .unwrap()[0];
    let back = service
        .project_refine_points(
            activation,
            revision,
            RefineProjectDirection::ToView,
            &[click],
        )
        .unwrap()[0];
    assert!(
        (back.0 - w0.0).abs() < 0.6 && (back.1 - w0.1).abs() < 0.6,
        "画面落点应回投到原源位置再投回: click={click:?} back={back:?}"
    );
    assert_ne!(
        pixel(&smoothed, ix1, iy1),
        pixel(&deformed, ix1, iy1),
        "第二处肤色变化应存在"
    );
    let protection = service
        .paint_portrait_range(
            &entry_id,
            "skin",
            true,
            &[dab(click.0 as f32, click.1 as f32, 4.0)],
        )
        .unwrap();
    service
        .bind_portrait_range(&entry_id, "", &protection.object_id, true)
        .unwrap();
    settle_saves(&service);
    let protected = export(&service);
    assert_eq!(
        pixel(&protected, ix0, iy0),
        pixel(&deformed, ix0, iy0),
        "形变后在画面点选处补绘保护应使该处回到形变基线"
    );
    assert_ne!(
        pixel(&protected, ix1, iy1),
        pixel(&deformed, ix1, iy1),
        "保护外肤色仍生效"
    );
    // 有效覆盖视图随形变对齐：点选处被保护挖空、保护外有权重。
    let revision = service.revision().unwrap();
    let view = service
        .portrait_overlay_view(&entry_id, "skin", &view_spec(activation, revision, None))
        .unwrap();
    assert_eq!((view.width, view.height), (64, 48));
    let gray_at = |view: &lumicraft_service::mask_overlay::MaskOverlayView, x: u32, y: u32| {
        view.rgba[((y * view.width + x) * 4) as usize]
    };
    assert_eq!(gray_at(&view, ix0, iy0), 0, "保护处覆盖应为空");
    assert!(gray_at(&view, ix1, iy1) > 40, "保护外应保留有效覆盖");

    // 形变后补绘局部蒙版：在呈现帧点选处对应源位置建蒙版，成片与蒙版视图对齐。
    let mask = ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "对齐".to_string(),
        enabled: true,
        components: vec![MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Linear {
                start: GradientEnd {
                    x: click.0 as f32,
                    y: click.1 as f32 - 6.0,
                },
                end: GradientEnd {
                    x: click.0 as f32,
                    y: click.1 as f32 + 6.0,
                },
            },
        }],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ev_param(1.0),
        boundary: None,
        protection: None,
    }]);
    service.set_manual_masks(Some(mask)).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    let masked = export(&service);
    assert!(
        luma(&pixel(&masked, ix0, iy0)) > luma(&pixel(&protected, ix0, iy0)) + 1.0,
        "局部蒙版应落在画面点选处并提亮"
    );
    let revision = service.revision().unwrap();
    let mask_view = service
        .mask_overlay_view(&view_spec(activation, revision, Some(1)))
        .unwrap();
    assert!(
        mask_view.rgba[((iy0 * mask_view.width + ix0) * 4) as usize] > 30,
        "蒙版视图应与呈现帧位置对齐"
    );

    // 形变后补绘修复位置：画面点选处回投源位置后落点修，成片对齐改变。
    commit_patches(
        &service,
        &[EditPatch::RepairSpot(RepairSpot {
            id: 1,
            center: GradientEnd {
                x: click.0 as f32,
                y: click.1 as f32,
            },
            radius: 4,
        })],
    );
    settle_saves(&service);
    let repaired = export(&service);
    assert_ne!(
        pixel(&repaired, ix0, iy0),
        pixel(&masked, ix0, iy0),
        "形变后补绘的修复应落在画面点选处"
    );
}

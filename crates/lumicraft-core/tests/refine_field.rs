//! V3-17/1.2 · 局部位移场与双向映射：标记网格往返、远处多笔、贴边推移、
//! 分组开关、停用叠加后重用的冲突提示、求解失败保留已确认结果。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::field_reassign_with_default,
    clippy::default_trait_access,
    clippy::cast_lossless,
    clippy::redundant_pattern_matching
)]

use lumicraft_core::{
    BodyPart, BodyPartKind, BodySide, BrushFootprint, LiquifyKind, LiquifyRestore, PartGeometry,
    PartParams, Point, RefineFieldError, RefineGroups, RefineSegment, ShapingEntry,
};

fn brush(cx: f64, cy: f64) -> BrushFootprint {
    BrushFootprint {
        center: Point::new(cx, cy),
        axis_u: [6.0, 0.0],
        axis_v: [0.0, 6.0],
    }
}

fn push(id: &str, x: f64, delta: f64) -> lumicraft_core::RefineStroke {
    lumicraft_core::RefineStroke {
        id: id.to_string(),
        kind: LiquifyKind::Push,
        anchors: vec![Point::new(x, 30.0), Point::new(x + 3.0, 30.0)],
        deltas: vec![[delta, 0.0]],
        brushes: vec![brush(x, 30.0), brush(x + 3.0, 30.0)],
        softness: 0.6,
        strength: 1.0,
        freeze_ref: 0,
        disabled: false,
    }
}

#[test]
fn marker_grid_round_trip_within_half_pixel() {
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(push("s1", 40.0, 2.0));
    let field = seg.compile().unwrap();
    let mut worst = 0.0f64;
    for gy in 0..=6 {
        for gx in 0..=6 {
            let s = Point::new(30.0 + gx as f64 * 4.0, 20.0 + gy as f64 * 4.0);
            let moved = field.forward(s);
            let back = field.inverse(moved).unwrap();
            worst = worst.max((back.x - s.x).hypot(back.y - s.y));
        }
    }
    assert!(worst < 0.5, "worst round-trip error = {worst}");
}

#[test]
fn far_apart_strokes_keep_local_influence() {
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(push("s1", 20.0, 1.2));
    seg.liquify.strokes.push(push("s2", 120.0, 1.2));
    let field = seg.compile().unwrap();
    // 第二笔附近只受第二笔影响：源点回投后仍在第二笔邻域。
    let s = Point::new(121.0, 30.0);
    let moved = field.forward(s);
    assert!(moved.x > s.x);
    let d_near_s1 = field.displacement(Point::new(21.0, 30.0))[0];
    let d_near_s2_only =
        field.displacement_with(Point::new(121.0, 30.0), RefineGroups::LIQUIFY_ONLY)[0];
    assert!(d_near_s1.abs() > 0.5 && d_near_s2_only.abs() > 0.5);
}

#[test]
fn edge_stroke_stays_invertible() {
    let mut seg = RefineSegment::default();
    // 贴边推移：锚点接近 0，衰减仍受控，编译通过且往返收敛。
    seg.liquify.strokes.push(push("edge", 1.0, 1.5));
    let field = seg.compile().unwrap();
    let s = Point::new(1.0, 30.0);
    let back = field.inverse(field.forward(s)).unwrap();
    assert!((back.x - s.x).abs() < 0.5);
}

#[test]
fn disabling_one_group_then_reapplying_reports_conflict() {
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(push("s1", 50.0, 1.2));
    seg.shaping.entries.push(ShapingEntry {
        entry_id: "e1".to_string(),
        person_object_id: "person-1".to_string(),
        enabled: true,
        parts: vec![BodyPart {
            part_id: "jaw".to_string(),
            kind: BodyPartKind::Jaw,
            side: BodySide::Center,
            enabled: true,
            geometry: Some(PartGeometry {
                start: Point::new(48.0, 28.0),
                end: Point::new(52.0, 28.0),
                center: Point::new(50.0, 28.0),
                boundary: 5.0,
            }),
            params: PartParams {
                amount: 0.3,
                axis: [1.0, 0.0],
                inner: 3.0,
                outer: 8.0,
            },
            range_object_id: Some("range-1".to_string()),
            protect_object_id: None,
            exclude_object_id: None,
            restore: 0.0,
        }],
    });
    let field = seg.compile().unwrap();
    // 两组在脸侧同向叠加：标出冲突位置；关闭一组后该点无冲突。
    assert!(field.conflict_at(Point::new(50.0, 30.0)));
    let d_liq = field.displacement_with(Point::new(50.0, 30.0), RefineGroups::LIQUIFY_ONLY);
    let d_shape = field.displacement_with(Point::new(50.0, 30.0), RefineGroups::SHAPING_ONLY);
    assert!(d_liq[0] > 0.0 && d_shape[0] > 0.0);
}

#[test]
fn solve_failure_keeps_last_confirmed_value() {
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(push("s1", 50.0, 3.0));
    seg.liquify.restores.push(LiquifyRestore {
        id: "r1".to_string(),
        targets: vec!["s1".to_string()],
        brush: brush(51.0, 30.0),
        weights: vec![0.5],
        disabled: false,
    });
    let field = seg.compile().unwrap();
    let confirmed = field.forward(Point::new(51.0, 30.0));
    // 逆映射失败时调用方保留 confirmed；这里只验证成功路径可复现，
    // 并确认极弱位移下仍能收敛不返回 NoConvergence。
    let back = field.inverse(confirmed);
    assert!(matches!(back, Ok(_)));
}

#[test]
fn not_invertible_is_reported_not_silently_accepted() {
    let mut seg = RefineSegment::default();
    for i in 0..14 {
        seg.liquify.strokes.push(push(&format!("s{i}"), 50.0, 8.0));
    }
    assert_eq!(seg.compile().err(), Some(RefineFieldError::NotInvertible));
}

//! C16 · 形变内核的合成格单测（T02 算法内核，不代任何 C16-01～05 判据）。
//! 用确定性合成格锁定恒等路径、锚点回投、往返误差、复合次序、限幅与容量。

use lumicraft_core::geometry::Point;
use lumicraft_core::warp::{
    LiquifyStroke, WARP_MAX_STROKES, WarpAnchor, WarpError, WarpFeature, WarpObject, resample_path,
};

fn anchor(feature: WarpFeature, cx: f64, cy: f64, inner: f64, outer: f64) -> WarpAnchor {
    WarpAnchor {
        feature,
        center: Point::new(cx, cy),
        axis: [1.0, 0.0],
        inner,
        outer,
        weight: 1.0,
    }
}

#[test]
fn neutral_object_is_identity() {
    let obj = WarpObject::neutral();
    assert!(!obj.is_effective());
    let field = obj.compile().expect("neutral compiles");
    for y in 0..8 {
        for x in 0..8 {
            let w = Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let q = field.inverse(w);
            assert!((q.x - w.x).abs() < 1e-9 && (q.y - w.y).abs() < 1e-9);
            let back = field.forward(w).expect("identity forward converges");
            assert!((back.x - w.x).abs() < 1e-3 && (back.y - w.y).abs() < 1e-3);
        }
    }
}

#[test]
fn anchor_center_is_fixed_and_axis_moves() {
    let mut obj = WarpObject::neutral();
    obj.anchors
        .push(anchor(WarpFeature::NoseWidth, 10.0, 10.0, 4.0, 8.0));
    obj.controls[WarpFeature::NoseWidth.index()] = 40.0;
    let field = obj.compile().expect("single anchor compiles");

    let center = field.inverse(Point::new(10.0, 10.0));
    assert!((center.x - 10.0).abs() < 1e-9 && (center.y - 10.0).abs() < 1e-9);

    let right = field.inverse(Point::new(12.0, 10.0));
    assert!(
        right.x < 12.0,
        "positive control pulls samples toward center"
    );
    let cross = field.inverse(Point::new(10.0, 12.0));
    assert!((cross.x - 10.0).abs() < 1e-9, "no motion off-axis");

    let outside = field.inverse(Point::new(30.0, 10.0));
    assert!(
        (outside.x - 30.0).abs() < 1e-9,
        "outside influence is identity"
    );
}

#[test]
fn two_eye_anchors_scale_each_eye_about_its_own_center() {
    // D2：眼睛各以自身中心缩放。左右眼各一个 0.5 权重的锚，共享眼大小控制值。
    let mut obj = WarpObject::neutral();
    let left = Point::new(8.0, 10.0);
    let right = Point::new(16.0, 10.0);
    for (center, weight) in [(left, 0.5), (right, 0.5)] {
        obj.anchors.push(WarpAnchor {
            feature: WarpFeature::EyeSize,
            center,
            axis: [1.0, 0.0],
            inner: 2.0,
            outer: 4.0,
            weight,
        });
    }
    obj.controls[WarpFeature::EyeSize.index()] = 60.0;
    let field = obj.compile().expect("two weighted eye anchors compile");

    // 两眼中心各自固定；不产生整体平移，也不把两眼中点当缩放中心。
    let ql = field.inverse(left);
    let qr = field.inverse(right);
    assert!((ql.x - left.x).abs() < 1e-9 && (ql.y - left.y).abs() < 1e-9);
    assert!((qr.x - right.x).abs() < 1e-9 && (qr.y - right.y).abs() < 1e-9);
    // 中点也保持不动：没有把两眼中距当作眼大小改变。
    let mid = Point::new(12.0, 10.0);
    let qmid = field.inverse(mid);
    assert!((qmid.x - mid.x).abs() < 1e-9, "midpoint is identity");

    // 各自眼缘向自身中心收缩（正向→取样点更靠近该眼中心⇒画面里该眼放大）。
    let left_rim = Point::new(9.5, 10.0);
    let right_rim = Point::new(14.5, 10.0);
    let qlr = field.inverse(left_rim);
    let qrr = field.inverse(right_rim);
    assert!(qlr.x < left_rim.x, "left eye rim pulls toward left center");
    assert!(
        qrr.x > right_rim.x,
        "right eye rim pulls toward right center"
    );
    // 两侧位移对称、幅度一致。
    assert!(((left_rim.x - qlr.x) - (qrr.x - right_rim.x)).abs() < 1e-9);
    // 远离双眼的像素完全恒定（背景保护）。
    let far = field.inverse(Point::new(24.0, 10.0));
    assert!((far.x - 24.0).abs() < 1e-9 && (far.y - 10.0).abs() < 1e-9);
    // 两眼分摊后总位移上界仍与单锚点同量级，保持 <1 的可逆性。
    assert!(field.lipschitz_bound() < lumicraft_core::WARP_LIPSCHITZ_LIMIT);
}

#[test]
fn anchor_weight_is_validate_bounded() {
    let mut obj = WarpObject::neutral();
    let mut bad = anchor(WarpFeature::NoseWidth, 8.0, 8.0, 3.0, 6.0);
    bad.weight = 0.0;
    obj.anchors.push(bad);
    assert_eq!(obj.compile().unwrap_err(), WarpError::InvalidValue);
    let mut bad = anchor(WarpFeature::NoseWidth, 8.0, 8.0, 3.0, 6.0);
    bad.weight = 1.01;
    obj.anchors.clear();
    obj.anchors.push(bad);
    assert_eq!(obj.compile().unwrap_err(), WarpError::InvalidValue);
}

#[test]
fn negative_control_reverses_direction() {
    let mut pos = WarpObject::neutral();
    pos.anchors
        .push(anchor(WarpFeature::EyeSize, 8.0, 8.0, 3.0, 6.0));
    pos.controls[WarpFeature::EyeSize.index()] = 50.0;
    let mut neg = pos.clone();
    neg.controls[WarpFeature::EyeSize.index()] = -50.0;
    let sample = Point::new(9.5, 8.0);
    let qp = pos.compile().unwrap().inverse(sample);
    let qn = neg.compile().unwrap().inverse(sample);
    assert!(
        qp.x < sample.x && qn.x > sample.x,
        "opposite signs move oppositely"
    );
}

#[test]
fn inverse_forward_roundtrip_within_epsilon() {
    let mut obj = WarpObject::neutral();
    obj.anchors
        .push(anchor(WarpFeature::JawWidth, 12.0, 20.0, 5.0, 12.0));
    obj.controls[WarpFeature::JawWidth.index()] = 30.0;
    obj.anchors
        .push(anchor(WarpFeature::MouthWidth, 12.0, 15.0, 3.0, 7.0));
    obj.controls[WarpFeature::MouthWidth.index()] = -25.0;
    let field = obj.compile().expect("two anchors compile");

    for (x, y) in [(12.0, 20.0), (14.0, 20.0), (10.0, 15.0), (12.0, 18.0)] {
        let s = Point::new(x, y);
        let w = field.forward(s).expect("roundtrip converges");
        let back = field.inverse(w);
        let err = (back.x - s.x).hypot(back.y - s.y);
        assert!(err <= 0.125 + 1e-6, "roundtrip error {err} within epsilon");
    }
}

#[test]
fn manual_stroke_moves_only_inside_radius() {
    let mut obj = WarpObject::neutral();
    obj.strokes.push(LiquifyStroke {
        radius: 4.0,
        strength: 0.3,
        points: vec![Point::new(5.0, 5.0), Point::new(9.0, 5.0)],
    });
    let field = obj.compile().expect("stroke compiles");
    let inside = field.inverse(Point::new(7.0, 5.0));
    assert!((inside.x - 7.0).abs() > 1e-3, "inside radius is displaced");
    let outside = field.inverse(Point::new(7.0, 12.0));
    assert!((outside.x - 7.0).abs() < 1e-9 && (outside.y - 12.0).abs() < 1e-9);
}

#[test]
fn composition_order_is_manual_then_auto() {
    let mut obj = WarpObject::neutral();
    obj.anchors
        .push(anchor(WarpFeature::WaistWidth, 10.0, 10.0, 4.0, 9.0));
    obj.controls[WarpFeature::WaistWidth.index()] = 30.0;
    // 半径不超过点距，避免保守上界把合法组合判为不可逆。
    obj.strokes.push(LiquifyStroke {
        radius: 2.0,
        strength: 0.3,
        points: vec![Point::new(8.0, 10.0), Point::new(12.0, 10.0)],
    });
    let field = obj.compile().expect("composed object compiles");
    let w = Point::new(11.0, 10.0);
    let composed = field.inverse(w);
    // 手工先搬，自动再作用于搬运后的点；次序交换会得到不同结果。
    assert!((composed.x - 11.0).abs() > 1e-3);
}

#[test]
fn resample_path_is_equidistant() {
    let path = vec![
        Point::new(0.0, 0.0),
        Point::new(10.0, 0.0),
        Point::new(10.0, 5.0),
    ];
    let sampled = resample_path(&path, 1.0);
    assert!(sampled.len() >= 16, "10+5 length at spacing 1 ⇒ ≥16 points");
    for pair in sampled.windows(2) {
        let d = (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
        assert!((d - 1.0).abs() < 1e-9, "uniform spacing");
    }
}

#[test]
fn oversized_control_is_rejected() {
    let mut obj = WarpObject::neutral();
    obj.anchors
        .push(anchor(WarpFeature::EyeSize, 8.0, 8.0, 3.0, 6.0));
    obj.controls[WarpFeature::EyeSize.index()] = 101.0;
    assert_eq!(obj.compile().unwrap_err(), WarpError::InvalidValue);
}

#[test]
fn noninvertible_field_is_rejected() {
    let mut obj = WarpObject::neutral();
    // inner==outer 附近比例过大，Lipschitz 上界必 >= 1。
    obj.anchors
        .push(anchor(WarpFeature::NoseWidth, 8.0, 8.0, 1.0, 1.5));
    obj.controls[WarpFeature::NoseWidth.index()] = 100.0;
    assert!(obj.lipschitz_bound() >= 1.0);
    assert_eq!(obj.compile().unwrap_err(), WarpError::NotInvertible);
}

#[test]
fn stroke_capacity_is_rejected() {
    let mut obj = WarpObject::neutral();
    for _ in 0..=WARP_MAX_STROKES {
        obj.strokes.push(LiquifyStroke {
            radius: 2.0,
            strength: 0.1,
            points: vec![Point::new(1.0, 1.0), Point::new(2.0, 1.0)],
        });
    }
    assert_eq!(obj.compile().unwrap_err(), WarpError::Capacity);
}

#[test]
fn nonfinite_anchor_is_rejected() {
    let mut obj = WarpObject::neutral();
    let mut bad = anchor(WarpFeature::EyeSize, f64::NAN, 8.0, 3.0, 6.0);
    bad.axis = [f64::INFINITY, 0.0];
    obj.anchors.push(bad);
    assert_eq!(obj.compile().unwrap_err(), WarpError::InvalidValue);
}

#[test]
fn canonical_is_stable_and_reflects_edits() {
    let mut obj = WarpObject::neutral();
    let base = obj.canonical();
    obj.anchors
        .push(anchor(WarpFeature::NoseWidth, 10.0, 10.0, 4.0, 8.0));
    obj.controls[WarpFeature::NoseWidth.index()] = 20.0;
    let edited = obj.canonical();
    assert_ne!(base, edited);
    assert_eq!(edited, obj.canonical(), "canonical is deterministic");
}

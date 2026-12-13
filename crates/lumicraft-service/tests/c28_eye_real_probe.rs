//! C28 T03 · 产品原生桥的真样片眼部可行性探针（本机，不入仓）。
//!
//! 走与产品同一条 `VisionEyeProvider`（ObjC `culling_eye_bridge.m`），在正式 1536
//! 代理上对 T01 已登记的单人睁/闭眼候选求观测，确认锁定 rev3/76 组合给出可区分的
//! 眼裂几何。这里只验证「平台能力→观测→几何」这一段，不代替 C28-01 质量验收。
//! 真实用例须单独 `-- --ignored --nocapture`，用环境变量指定授权样片路径。

#![allow(
    clippy::doc_markdown,
    clippy::unwrap_used,
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use lumicraft_service::culling::rules::{EyeObservation, judge_closed_eyes};
use lumicraft_service::culling::{EyeProvider, Proxy, RuleSet, VisionEyeProvider};

fn proxy(path: &std::path::Path, max_side: u32) -> Proxy {
    let dynamic = image::open(path).expect("decode sample");
    let (w, h) = (dynamic.width(), dynamic.height());
    let scale = (max_side as f32 / w.max(h) as f32).min(1.0);
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    let small = dynamic
        .resize(nw, nh, image::imageops::FilterType::Triangle)
        .to_rgba8();
    Proxy {
        width: nw,
        height: nh,
        rgba: small.into_raw(),
    }
}

// 与 rules 内部相同的等像素几何（这里独立复算，避免与被测规则共用实现）。
fn aperture(pts: &[(f64, f64); 6]) -> Option<f64> {
    let (ax, ay) = (pts[0], pts[3]);
    let (dx, dy) = (ay.0 - ax.0, ay.1 - ax.1);
    let axis = (dx * dx + dy * dy).sqrt();
    if axis < 0.004 {
        return None;
    }
    let (nx, ny) = (-dy / axis, dx / axis);
    let perp = |p: &(f64, f64)| (p.0 - ax.0) * nx + (p.1 - ax.1) * ny;
    let upper = perp(&pts[1]).max(perp(&pts[2]));
    let lower = perp(&pts[4]).min(perp(&pts[5]));
    Some((upper - lower).abs() / axis)
}

#[test]
fn version_reflects_locked_revision_and_constellation() {
    match VisionEyeProvider::version() {
        Some(v) => {
            assert!(v.contains("rev3"), "{v}");
            assert!(v.contains("c2"), "{v}");
            eprintln!("version: {v}");
        }
        None => eprintln!("eye provider unavailable on this host (expected off macOS)"),
    }
}

#[test]
#[ignore = "本机 macOS Vision + LUMICRAFT_C28_CLOSED_SAMPLE / LUMICRAFT_C28_OPEN_SAMPLE"]
fn closed_and_open_samples_are_distinguishable_through_product_bridge() {
    assert!(VisionEyeProvider::available(), "产品眼部供应者不可用");
    let closed = std::env::var_os("LUMICRAFT_C28_CLOSED_SAMPLE").expect("闭眼候选");
    let open = std::env::var_os("LUMICRAFT_C28_OPEN_SAMPLE").expect("睁眼候选");
    let provider = VisionEyeProvider;

    let mut closed_ratios = Vec::new();
    let mut open_ratios = Vec::new();
    for (label, path, sink) in [
        ("closed", std::path::Path::new(&closed), &mut closed_ratios),
        ("open", std::path::Path::new(&open), &mut open_ratios),
    ] {
        let p = proxy(path, 1536);
        let v = provider
            .observe(&p)
            .unwrap_or_else(|e| panic!("{label} observe: {e:?}"));
        eprintln!(
            "{label}: faces={} conf={:.2} ver={}",
            v.raw_face_count, v.face_confidence, v.version
        );
        assert_eq!(v.raw_face_count, 1, "{label} 必须是单人");
        let l: EyeObservation = v.left.clone().expect("{label} 左眼观测");
        let r: EyeObservation = v.right.clone().expect("{label} 右眼观测");
        let lr = aperture(&l.contour).expect("{label} 左眼轴");
        let rr = aperture(&r.contour).expect("{label} 右眼轴");
        eprintln!("{label}: aperture L={lr:.3} R={rr:.3}");
        sink.push((lr, rr));
    }

    let (cl, cr) = closed_ratios[0];
    let (ol, or) = open_ratios[0];
    // 闭眼两路都低于睁眼两路：存在可分间隙。
    assert!(
        cl < ol && cr < or,
        "闭眼({cl:.3},{cr:.3}) 未低于睁眼({ol:.3},{or:.3})"
    );

    // 通过正式判定入口核对：闭眼命中、睁眼检查完成不命中。
    let v_close = provider
        .observe(&proxy(std::path::Path::new(&closed), 1536))
        .unwrap();
    let v_open = provider
        .observe(&proxy(std::path::Path::new(&open), 1536))
        .unwrap();
    let rules = RuleSet::default();
    let hit = judge_closed_eyes(
        v_close.raw_face_count as usize,
        v_close.left.as_ref(),
        v_close.right.as_ref(),
        v_close.face_confidence,
        rules.eye_axis_min,
        rules.eye_close_ratio,
    )
    .unwrap();
    let miss = judge_closed_eyes(
        v_open.raw_face_count as usize,
        v_open.left.as_ref(),
        v_open.right.as_ref(),
        v_open.face_confidence,
        rules.eye_axis_min,
        rules.eye_close_ratio,
    )
    .unwrap();
    assert!(hit.is_some(), "闭眼候选应命中");
    assert!(miss.is_none(), "睁眼候选应检查完成不命中");
}

//! C16 · 真机 Vision 桥接的端到端观测/锚点派生（本机照片，不入仓）。
//!
//! 走与产品同一条原生桥 `lc_vision_warp_observe`，对已选样片求归一化观测，
//! 再派生规范锚点（左右眼各一 + 鼻/嘴/下颌/腰身）。这里验证「平台能力→观测→锚点」这一段真实可用，
//! 不代替 C16-01/02/05 的真人主观质量验收。真实用例须单独 `-- --ignored --nocapture`，
//! 并用 `LUMICRAFT_C16_WAIST_SAMPLE` / `LUMICRAFT_C16_MULTI_SAMPLE` 指定授权样片。

#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use lumicraft_service::person::ProxyImage;
use lumicraft_service::warp_analysis::{
    VisionWarpProvider, WarpProvider, derive_anchors, vision_available, vision_version,
};

fn proxy(path: &std::path::Path, max_side: u32) -> ProxyImage {
    let dynamic = image::open(path).expect("decode sample");
    let (w, h) = (dynamic.width(), dynamic.height());
    let scale = (max_side as f32 / w.max(h) as f32).min(1.0);
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    let small = dynamic
        .resize(nw, nh, image::imageops::FilterType::Triangle)
        .to_rgba8();
    ProxyImage {
        width: nw,
        height: nh,
        rgba: small.into_raw(),
    }
}

#[test]
fn vision_capability_and_version_are_stable() {
    let version = vision_version();
    assert!(version.starts_with("vision.warp.rev"));
    assert!(version.contains("body_pose.1"));
    // 能力与可用性自洽：可用则版本 rev>=1。
    if vision_available() {
        assert!(!version.contains("rev0"));
    }
}

#[test]
#[ignore = "本机 macOS Vision + LUMICRAFT_C16_WAIST_SAMPLE 指定的授权原片"]
fn selected_sample_derives_valid_anchors_on_mac() {
    assert!(vision_available(), "本机 Vision 不可用");
    let path = std::env::var_os("LUMICRAFT_C16_WAIST_SAMPLE").expect("指定本次授权样片");
    let p = proxy(std::path::Path::new(&path), 900);
    let observations = VisionWarpProvider.observe(&p).expect("选定正例的真实观测");
    assert!(!observations.is_empty());
    eprintln!("observations: {}", observations.len());
    for o in &observations {
        eprintln!(
            "  part={} conf={:.2} at ({:.3},{:.3})",
            o.part, o.confidence, o.x, o.y
        );
    }
    let object = derive_anchors(&observations, (p.width, p.height)).unwrap();
    eprintln!("anchors: {}", object.anchors.len());
    for a in &object.anchors {
        eprintln!(
            "  {:?} center=({:.1},{:.1}) inner={:.1} outer={:.1}",
            a.feature, a.center.x, a.center.y, a.inner, a.outer
        );
    }
    assert_eq!(object.anchors.len(), 6, "左右眼各一 + 鼻/嘴/下颌/腰身");
    // 锚点都在代理范围内、半径有序。
    for anchor in &object.anchors {
        assert!(anchor.center.x >= 0.0 && anchor.center.x <= p.width as f64);
        assert!(anchor.center.y >= 0.0 && anchor.center.y <= p.height as f64);
        assert!(anchor.outer > anchor.inner && anchor.inner > 0.0);
    }
}

#[test]
#[ignore = "本机 macOS Vision + LUMICRAFT_C16_MULTI_SAMPLE 指定的授权原片"]
fn multiple_people_sample_reason_probe() {
    assert!(vision_available(), "本机 Vision 不可用");
    let path = std::env::var_os("LUMICRAFT_C16_MULTI_SAMPLE").expect("指定本次授权样片");
    let p = proxy(std::path::Path::new(&path), 700);
    match VisionWarpProvider.observe(&p) {
        Ok(obs) => eprintln!("本次平台只提交 {} 点；不构成多人拒绝验收", obs.len()),
        Err(error) => {
            let code = format!("{error:?}");
            assert!(
                code.contains("multiple")
                    || code.contains("no_person")
                    || code.contains("insufficient"),
                "多人/无脸输入必须明确拒绝，不得静默挑唯一人: {code}"
            );
        }
    }
}

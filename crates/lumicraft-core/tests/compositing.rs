//! C19 · 合成栈的跨块 / 目标一致性与像素见证（C19-04）。
//!
//! 用一组受控夹具核对：有序 source-over、`A原片×覆盖` 只乘一次、透明下藏色不污染、
//! 块边与整图逐通道一致、栈/变换/显隐/透明度进身份而本机定位不进、停用旁路旧链。

#![allow(
    clippy::chunks_exact_to_as_chunks,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::default_trait_access,
    clippy::assert_is_empty,
    reason = "像素见证夹具用固定 4 通道分块与字节换算"
)]

use std::sync::Arc;

use lumicraft_core::*;

fn asset(layer_id: u32, w: u32, h: u32, color: [f32; 4], content: &str) -> CompositionAsset {
    let mut samples = vec![0.0f32; (w * h * 4) as usize];
    for px in samples.chunks_exact_mut(4) {
        px.copy_from_slice(&color);
    }
    CompositionAsset {
        layer_id,
        width: w,
        height: h,
        samples: Arc::from(samples.into_boxed_slice()),
        content_id: content.to_string(),
    }
}

fn photo() -> CompositionLayer {
    CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: false,
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: false,
    }
}

fn solid(id: u32, color: [f32; 3], bg: bool) -> CompositionLayer {
    CompositionLayer {
        id,
        content: LayerContent::Solid { color },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: bg,
    }
}

fn image_layer(id: u32, content_id: &str, t: LayerTransform, bg: bool) -> CompositionLayer {
    CompositionLayer {
        id,
        content: LayerContent::Image {
            asset: CompositionAssetRef {
                content_id: content_id.to_string(),
                width: 4,
                height: 4,
                interpretation: 1,
                operator_version: COMPOSITION_OPERATOR_VERSION,
                byte_sha256: String::new(),
                locator: String::new(),
                builtin: String::new(),
            },
        },
        visible: true,
        opacity: 100,
        transform: t,
        background: bg,
    }
}

fn compose_whole(
    stack: CompositionStack,
    assets: Vec<CompositionAsset>,
    w: u32,
    h: u32,
    photo_px: [f32; 4],
) -> Vec<f32> {
    let binding = CompositionBinding {
        stack,
        subject: None,
        assets,
    };
    let mut frame = vec![0.0f32; (w * h * 4) as usize];
    for px in frame.chunks_exact_mut(4) {
        px.copy_from_slice(&photo_px);
    }
    compose_stack_on_o_grid(&mut frame, w, h, &binding).unwrap();
    frame
}

#[test]
fn alpha_multiply_once_alpha_quarter() {
    // A原片=0.5, 覆盖=0.5 -> A=0.25，RGBA8=64；只乘一次。
    let a = subject_cutout_alpha(0.5, 0.5);
    assert!((a - 0.25).abs() < 1e-6);
    assert_eq!((a * 255.0).round() as u8, 64);
    // 与 source-over 累积不产生 A²：半透明源叠透明底 alpha 仍是 0.25。
    let mut dst = [0.0f32; 4];
    source_over(&mut dst, [0.9, 0.5, 0.2, 0.25], 1.0);
    assert!((dst[3] - 0.25).abs() < 1e-6);
}

#[test]
fn band_composition_matches_whole_frame() {
    // 同输入同栈：分带合成与整图合成逐通道一致（块边不漏）。
    let mut stack = CompositionStack::new();
    stack.layers.push(solid(2, [0.1, 0.2, 0.3], true));
    stack.layers.push(photo());
    let binding = CompositionBinding {
        stack,
        subject: None,
        assets: Vec::new(),
    };
    let (w, h) = (4u32, 4u32);
    let mut whole = vec![0.0f32; (w * h * 4) as usize];
    for px in whole.chunks_exact_mut(4) {
        px.copy_from_slice(&[0.8, 0.6, 0.4, 0.35]);
    }
    compose_stack_on_o_grid(&mut whole, w, h, &binding).unwrap();

    let mut banded = vec![0.0f32; (w * h * 4) as usize];
    let band_h = 2u32;
    for y0 in (0..h).step_by(band_h as usize) {
        let rows = band_h.min(h - y0);
        let mut band = vec![0.0f32; (w * rows * 4) as usize];
        for px in band.chunks_exact_mut(4) {
            px.copy_from_slice(&[0.8, 0.6, 0.4, 0.35]);
        }
        compose_stack_on_o_band(&mut band, w, h, y0, &binding).unwrap();
        let dst = y0 as usize * w as usize * 4;
        banded[dst..dst + band.len()].copy_from_slice(&band);
    }
    assert_eq!(whole, banded, "分带与整图必须逐通道相同");
}

#[test]
fn transparent_hidden_color_does_not_bleed() {
    // 图片素材含透明隐藏色（RGB 非中性但 alpha=0）；透明处不应透出藏色。
    let mut stack = CompositionStack::new();
    let t = LayerTransform::default();
    stack.layers.push(image_layer(2, "img-hidden", t, true));
    stack.layers.push(photo());
    let asset = asset(2, 4, 4, [1.0, 0.0, 1.0, 0.0], "img-hidden");
    let frame = compose_whole(stack, vec![asset], 4, 4, [0.0, 0.0, 0.0, 0.0]);
    for px in frame.chunks_exact(4) {
        assert_eq!(px, &[0.0, 0.0, 0.0, 0.0], "透明下藏色不得混入");
    }
}

#[test]
fn stack_order_changes_pixels() {
    // 交换两个有重叠贡献的层顺序产生可见差异。
    let t = LayerTransform::default();
    let mut a = CompositionStack::new();
    a.layers.push(image_layer(2, "red", t, true));
    a.layers.push(image_layer(3, "blue", t, false));
    a.layers.push(photo()); // 透明照片不遮挡
    let mut b = a.clone();
    b.layers.swap(0, 1);
    let ra = asset(2, 4, 4, [1.0, 0.0, 0.0, 1.0], "red");
    let ba = asset(3, 4, 4, [0.0, 0.0, 1.0, 1.0], "blue");
    let fa = compose_whole(a, vec![ra.clone(), ba.clone()], 4, 4, [0.0, 0.0, 0.0, 0.0]);
    let fb = compose_whole(b, vec![ra, ba], 4, 4, [0.0, 0.0, 0.0, 0.0]);
    assert_ne!(fa, fb, "层序改变必须改变像素");
    assert!((fa[0] - 0.0).abs() < 1e-5, "A 中红被蓝盖住");
    assert!((fb[0] - 1.0).abs() < 1e-5, "B 中红在上");
}

#[test]
fn identity_includes_stack_excludes_locator() {
    fn snap(stack: CompositionStack) -> ImagingSnapshot {
        let mut s = ImagingSnapshot {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            source: SourceIdentity::new("aa"),
            source_kind: SourceKind::Ordinary,
            params: Default::default(),
            crop: None,
            local_regions: Vec::new(),
            repair_spots: Vec::new(),
            framing: Framing::NEUTRAL,
            curves: Default::default(),
            color_mix: Default::default(),
            external_refs: Vec::new(),
            local_lut: None,
            lut_stack: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            raw_develop: None,
            versions: ImageVersions {
                engine: ENGINE_VERSION.into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "2".into(),
            },
            revision: 1,
        };
        s.composition = Some(stack);
        s
    }
    let mut stack = CompositionStack::new();
    stack.layers.push(solid(2, [0.1, 0.2, 0.3], true));
    stack.layers.push(photo());
    let base = snap(stack.clone()).imaging_id();
    // 本机定位与字节摘要变化不改身份。
    let mut changed = stack.clone();
    if let LayerContent::Image { asset } = &mut changed.layers[0].content {
        asset.locator = "/other/path.png".into();
        asset.byte_sha256 = "beef".into();
    } else {
        // 换成图片层再改定位
        let mut s = stack.clone();
        s.layers[0] = image_layer(2, "c", LayerTransform::default(), true);
        let id1 = snap(s.clone()).imaging_id();
        if let LayerContent::Image { asset } = &mut s.layers[0].content {
            asset.locator = "/x".into();
        }
        assert_eq!(id1, snap(s).imaging_id());
    }
    assert_eq!(base, snap(changed).imaging_id());
    // 显隐与透明度改变观感 → 改身份。
    let mut hidden = stack.clone();
    hidden.layers[0].visible = false;
    assert_ne!(base, snap(hidden).imaging_id());
    let mut alpha = stack;
    alpha.layers[0].opacity = 50;
    assert_ne!(base, snap(alpha).imaging_id());
}

#[test]
fn disabled_stack_bypasses_composition_step() {
    let mut stack = CompositionStack::new();
    stack.layers.push(solid(2, [0.1, 0.2, 0.3], true));
    stack.layers.push(photo());
    stack.enabled = false;
    assert!(stack.canonical().is_empty());
    let binding = CompositionBinding {
        stack,
        subject: None,
        assets: Vec::new(),
    };
    let mut frame = vec![0.5f32; 16];
    compose_stack_on_o_grid(&mut frame, 2, 2, &binding).unwrap();
    assert_eq!(frame, vec![0.5f32; 16], "停用时旁路，不改变任何像素");
}

#[test]
fn template_expands_editable_layers() {
    let stack = expand_template(TEMPLATE_PHOTO_CARD, true).unwrap();
    assert_eq!(stack.layers.len(), 3);
    assert!(stack.photo_layer().unwrap().subject_cutout());
    assert_eq!(stack.layers.iter().filter(|l| l.background).count(), 1);
    assert!(!stack.layers[0].accepts_transform(), "纯色不接受移缩");
    assert_eq!(stack.layers[1].transform.scale_percent, 80);
    // 内置角标内容稳定且可生成。
    assert!(!builtin_badge_content_id().is_empty());
    assert_eq!(builtin_badge_rgba().len(), 128 * 128 * 4);
}

#[test]
fn absolute_placed_photo_interpolates_alpha_and_ignores_hidden_color() {
    // 10×10 at 200%, center=(5.5,5.5): (0,0) reads source (2,2),
    // (1,0) reads (2.5,2), (2,0) reads (3,2). Independent hand-calculated anchors.
    let mut stack = CompositionStack::new();
    let mut layer = photo();
    layer.transform = LayerTransform {
        center_x_permille: 550,
        center_y_permille: 550,
        scale_percent: 200,
    };
    stack.layers.push(layer);
    let mut source = vec![0.0f32; 400];
    source[88..92].copy_from_slice(&[1.0, 0.0, 0.0, 1.0]);
    source[92..96].copy_from_slice(&[0.0, 1.0, 0.0, 0.0]);
    let mut binding = CompositionBinding {
        stack,
        subject: None,
        assets: Vec::new(),
    };
    let mut frame = source.clone();
    compose_stack_on_o_grid(&mut frame, 10, 10, &binding).unwrap();
    assert_eq!(
        &frame[0..12],
        &[1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0]
    );
    assert!(
        compose_stack_on_o_band(&mut frame[..40], 10, 10, 0, &binding).is_err(),
        "a partial band cannot manufacture required source taps"
    );
    let mut at_edge = binding.clone();
    at_edge.stack.layers[0].transform = LayerTransform {
        center_x_permille: 550,
        center_y_permille: 500,
        scale_percent: 100,
    };
    let mut edge_pixels = vec![0.0; 400];
    edge_pixels[0..4].copy_from_slice(&[1.0, 0.0, 0.0, 1.0]);
    compose_stack_on_o_grid(&mut edge_pixels, 10, 10, &at_edge).unwrap();
    assert_eq!(
        &edge_pixels[..4],
        &[1.0, 0.0, 0.0, 0.5],
        "first tap outside the true photo edge is transparent"
    );
    binding
        .stack
        .layers
        .insert(0, solid(2, [0.0, 0.0, 1.0], true));
    compose_stack_on_o_grid(&mut source, 10, 10, &binding).unwrap();
    assert_eq!(
        &source[0..12],
        &[1.0, 0.0, 0.0, 1.0, 0.5, 0.0, 0.5, 1.0, 0.0, 0.0, 1.0, 1.0]
    );
}

//! C21-03 · 镜头虚化进入正式执行链：完整 O 格生产者 + 虚化核 + 多目标语义。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss
)]

use std::sync::Arc;

use lumicraft_core::*;

const W: u32 = 64;
const H: u32 = 48;

fn snapshot() -> ImagingSnapshot {
    ImagingSnapshot {
        source: SourceIdentity::new("aa"),
        source_kind: SourceKind::Ordinary,
        params: ParamSet::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        versions: ImageVersions {
            engine: ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    }
}

/// 构造竖直条纹输入（高频纹理）。
fn stripes() -> WorkingImage {
    let mut samples = Vec::with_capacity((W * H * 4) as usize);
    for _y in 0..H {
        for x in 0..W {
            let v = if x % 2 == 0 { 0.9 } else { 0.1 };
            samples.extend_from_slice(&[v, v, v, 1.0]);
        }
    }
    WorkingImage::from_samples(W, H, (W * 4) as usize, samples).unwrap()
}

/// 构造深度对象栅格：上半区深度=焦点(0.7)，下半区=离焦(0.1)。
fn lens_ops(focus: f32, strength: u8) -> LensOps {
    let mut raster = Vec::with_capacity((W * H * 3) as usize);
    for y in 0..H {
        for _x in 0..W {
            let d = if y < H / 2 { focus } else { 0.1 };
            let code = encode_depth(d);
            raster.extend_from_slice(&code.to_le_bytes());
            raster.push(128);
        }
    }
    LensOps {
        raster: Arc::from(raster),
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: W,
            y1: H,
        },
        source_width: W,
        source_height: H,
        focus_x: 0.5,
        focus_y: 0.25,
        focus_depth: focus,
        strength_percent: strength,
        interpretation: LENS_OPERATOR_VERSION,
        content_identity: "depth-test".into(),
    }
}

fn texture(out: &WorkingImage, top: bool) -> f32 {
    let mut sum = 0.0;
    let mut n = 0;
    let y0 = if top { 0 } else { H / 2 };
    let y1 = if top { H / 2 } else { H };
    for y in y0..y1 {
        for x in 0..W - 1 {
            let a = out.pixel(x, y).unwrap();
            let b = out.pixel(x + 1, y).unwrap();
            sum += (a[0] - b[0]).abs();
            n += 1;
        }
    }
    sum / n as f32
}

#[test]
fn lens_blur_executes_and_keeps_focus() {
    let input = stripes();
    let snap = snapshot();
    let lens = lens_ops(0.7, 100);
    let plan = RenderPlan::compile_with_lens_blur(
        &snap,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&lens),
    )
    .unwrap();
    assert!(plan.steps.contains(&PlanStep::LensBlur));
    let out = execute_plan(&plan, &input, u64::MAX).unwrap();

    // 无虚化基线
    let base_plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let base = execute_plan(&base_plan, &input, u64::MAX).unwrap();
    let base_tex = texture(&base, true);

    // 焦点区（上半，深度=0.7=focus）纹理保留；离焦区（下半，深度=0.1）被模糊。
    let focus_tex = texture(&out, true);
    let off_tex = texture(&out, false);
    assert!(
        focus_tex > base_tex * 0.9,
        "焦内应保纹理: {focus_tex} vs {base_tex}"
    );
    assert!(
        off_tex < base_tex * 0.6,
        "离焦应模糊: {off_tex} vs {base_tex}"
    );
}

#[test]
fn lens_identity_includes_focus_strength_and_content() {
    let snap = snapshot();
    let a = lens_ops(0.7, 50);
    let mut b = lens_ops(0.7, 50);
    b.focus_x = 0.6;
    let plan_a = RenderPlan::compile_with_lens_blur(
        &snap,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&a),
    )
    .unwrap();
    let plan_b = RenderPlan::compile_with_lens_blur(
        &snap,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&b),
    )
    .unwrap();
    assert_ne!(plan_a.imaging_id, plan_b.imaging_id, "焦点变化应改成像身份");

    let mut c = lens_ops(0.7, 80);
    let plan_c = RenderPlan::compile_with_lens_blur(
        &snap,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&c),
    )
    .unwrap();
    assert_ne!(plan_a.imaging_id, plan_c.imaging_id, "强度变化应改成像身份");
    c.strength_percent = 50;
    let plan_c0 = RenderPlan::compile_with_lens_blur(
        &snap,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&c),
    )
    .unwrap();
    assert_eq!(
        plan_a.imaging_id, plan_c0.imaging_id,
        "同焦点同强度同内容应同身份"
    );
}

#[test]
fn zero_strength_bypasses_without_lens_step() {
    let snap = snapshot();
    let lens = lens_ops(0.7, 0);
    let plan = RenderPlan::compile_with_lens_blur(
        &snap,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&lens),
    )
    .unwrap();
    assert!(!plan.steps.contains(&PlanStep::LensBlur));
    let input = stripes();
    let out = execute_plan(&plan, &input, u64::MAX).unwrap();
    let base_plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let base = execute_plan(&base_plan, &input, u64::MAX).unwrap();
    assert_eq!(samples_of(&out), samples_of(&base));
}

fn samples_of(img: &WorkingImage) -> Vec<f32> {
    (0..img.height())
        .flat_map(|y| {
            (0..img.width()).flat_map(move |x| {
                let p = img.pixel(x, y).unwrap();
                [p[0], p[1], p[2], p[3]]
            })
        })
        .collect()
}

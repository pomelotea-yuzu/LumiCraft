//! V4-13 T9/T10：有序 LUT 栈的文档迁移、执行顺序与像素等价。
#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::cast_precision_loss,
    clippy::field_reassign_with_default
)]

use std::sync::Arc;

use lumicraft_core::work::WorkingImage;
use lumicraft_core::{
    COLOR_LUT_KEY, ColorGrade, ColorMix, ColorOps, CreativeStyleSegment, Curves, EditDocument,
    Framing, GradientMap, ImageVersions, ImagingSnapshot, LOCAL_LUT_INTERPRETATION,
    LocalLutBinding, LocalLutRef, LutCube, LutStackEntry, LutStackSegment, ParamSet, RenderPlan,
    RenderTarget, SourceIdentity, SourceKind, StyleComponent, StyleRange, StyleStop, VerifiedLut,
    execute_plan,
};

fn cube(seed: f32) -> Arc<LutCube> {
    let mut samples = Vec::with_capacity(24);
    for b in 0..2usize {
        for g in 0..2usize {
            for r in 0..2usize {
                let (rf, gf, bf) = (r as f32, g as f32, b as f32);
                samples.push((0.05 + 0.7 * rf + 0.2 * bf * seed).min(1.0));
                samples.push((0.10 + 0.5 * gf + 0.25 * rf * seed).min(1.0));
                samples.push((0.15 + 0.4 * bf + 0.15 * gf * seed).min(1.0));
            }
        }
    }
    Arc::new(LutCube::new(2, samples.into()).unwrap())
}

fn verified(seed: f32, digest_char: char) -> VerifiedLut {
    let digest: String = std::iter::repeat_n(digest_char, 64).collect();
    VerifiedLut::new(cube(seed), digest, LOCAL_LUT_INTERPRETATION, None).unwrap()
}

fn entry(id: u32, digest_char: char, strength: u8, enabled: bool) -> LutStackEntry {
    let digest: String = std::iter::repeat_n(digest_char, 64).collect();
    let mut entry = LutStackEntry::new(id, digest, LOCAL_LUT_INTERPRETATION, strength).unwrap();
    entry.enabled = enabled;
    entry
}

fn gradient_style() -> CreativeStyleSegment {
    let mut style = CreativeStyleSegment::default();
    style.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: StyleComponent {
                enabled: true,
                strength_percent: 100,
            },
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [10, 20, 60],
                },
                StyleStop {
                    position: lumicraft_core::STYLE_TICKS,
                    color: [240, 120, 40],
                },
            ],
        }),
        ..ColorGrade::default()
    });
    style
}

fn snapshot(
    local_lut: Option<LocalLutRef>,
    stack: Option<LutStackSegment>,
    style: Option<CreativeStyleSegment>,
) -> ImagingSnapshot {
    ImagingSnapshot {
        creative_style: style,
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
        source: SourceIdentity::new("v413-lut-stack-source"),
        source_kind: SourceKind::Ordinary,
        params: ParamSet::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut,
        lut_stack: stack,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: lumicraft_core::LUT_STACK_ENGINE_VERSION.to_string(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    }
}

fn pixel(rgb: [f32; 3]) -> WorkingImage {
    WorkingImage::from_samples(1, 1, 4, vec![rgb[0], rgb[1], rgb[2], 1.0]).unwrap()
}

fn render(stack: Option<LutStackSegment>, luts: &[VerifiedLut], rgb: [f32; 3]) -> [f32; 3] {
    let snap = snapshot(None, stack, None);
    let plan =
        RenderPlan::compile_with_local_lut(&snap, RenderTarget::Full, &[], Some(luts)).unwrap();
    let out = execute_plan(&plan, &pixel(rgb), 1_000_000).unwrap();
    let p = out.pixel(0, 0).unwrap();
    [p[0], p[1], p[2]]
}

fn sorted_entries(entries: Vec<LutStackEntry>) -> LutStackSegment {
    LutStackSegment {
        version: lumicraft_core::LUT_STACK_SEGMENT_VERSION,
        entries,
    }
}

#[test]
fn stack_applies_in_confirmed_order_and_zero_or_disabled_entries_contribute_nothing() {
    let lut_a = verified(1.0, 'a');
    let lut_b = verified(2.0, 'b');
    let luts = vec![lut_a.clone(), lut_b.clone()];
    let input = [0.32f32, 0.47, 0.61];

    let ab = render(
        Some(sorted_entries(vec![
            entry(1, 'a', 100, true),
            entry(2, 'b', 100, true),
        ])),
        &luts,
        input,
    );
    let ba = render(
        Some(sorted_entries(vec![
            entry(1, 'b', 100, true),
            entry(2, 'a', 100, true),
        ])),
        &luts,
        input,
    );
    assert_ne!(ab, ba, "非交换表调换顺序应改变结果");

    // 独立参考：单步算子顺序施加。
    let step_a = LocalLutBinding::new(lut_a.clone(), 100).unwrap();
    let step_b = LocalLutBinding::new(lut_b.clone(), 100).unwrap();
    let mut expect_ab = input;
    step_a.apply(&mut expect_ab).unwrap();
    step_b.apply(&mut expect_ab).unwrap();
    let mut expect_ba = input;
    step_b.apply(&mut expect_ba).unwrap();
    step_a.apply(&mut expect_ba).unwrap();
    for channel in 0..3 {
        assert!((ab[channel] - expect_ab[channel]).abs() < 1e-6);
        assert!((ba[channel] - expect_ba[channel]).abs() < 1e-6);
    }

    // 零强度、停用或部分强度：等于只施加生效项。
    let only_a = render(
        Some(sorted_entries(vec![
            entry(1, 'a', 100, true),
            entry(2, 'b', 0, true),
        ])),
        &luts,
        input,
    );
    assert_eq!(
        only_a,
        render(
            Some(sorted_entries(vec![entry(1, 'a', 100, true)])),
            &luts,
            input
        )
    );
    let disabled_b = render(
        Some(sorted_entries(vec![
            entry(1, 'a', 100, true),
            entry(2, 'b', 100, false),
        ])),
        &luts,
        input,
    );
    assert_eq!(disabled_b, only_a);
    let partial = render(
        Some(sorted_entries(vec![
            entry(1, 'a', 50, true),
            entry(2, 'b', 100, true),
        ])),
        &luts,
        input,
    );
    let mut expect_partial = input;
    LocalLutBinding::new(lut_a.clone(), 50)
        .unwrap()
        .apply(&mut expect_partial)
        .unwrap();
    step_b.apply(&mut expect_partial).unwrap();
    for channel in 0..3 {
        assert!((partial[channel] - expect_partial[channel]).abs() < 1e-6);
    }

    // 缺附件明确失败，不能静默省略条目。
    let snap = snapshot(
        None,
        Some(sorted_entries(vec![
            entry(1, 'a', 100, true),
            entry(2, 'b', 100, true),
        ])),
        None,
    );
    assert!(
        RenderPlan::compile_with_local_lut(
            &snap,
            RenderTarget::Full,
            &[],
            Some(std::slice::from_ref(&lut_a))
        )
        .is_err()
    );
    assert!(RenderPlan::compile_with_local_lut(&snap, RenderTarget::Full, &[], None).is_err());
}

#[test]
fn legacy_slot_and_explicit_group_order_preserve_expected_anchor() {
    let lut_a = verified(1.0, 'a');
    let luts = vec![lut_a.clone()];
    let input = [0.30f32, 0.52, 0.68];
    let reference = LocalLutRef::new("a".repeat(64), LOCAL_LUT_INTERPRETATION, 100).unwrap();
    let step = LocalLutBinding::new(lut_a, 100).unwrap();

    // 旧文档：创意序列里 LUT 键被移到末尾，但旧执行实际把 LUT 放在创意调色之前。
    let mut old_style = gradient_style();
    old_style.color_order = vec![
        lumicraft_core::COLOR_MATCH_KEY.to_string(),
        lumicraft_core::COLOR_GRADIENT_KEY.to_string(),
        lumicraft_core::COLOR_DUOTONE_KEY.to_string(),
        lumicraft_core::COLOR_SELECTIVE_KEY.to_string(),
        lumicraft_core::COLOR_SPLIT_TONE_KEY.to_string(),
        lumicraft_core::COLOR_FILM_TONE_KEY.to_string(),
        COLOR_LUT_KEY.to_string(),
    ];
    let legacy_snap = snapshot(Some(reference.clone()), None, Some(old_style.clone()));
    let legacy_plan =
        RenderPlan::compile_with_local_lut(&legacy_snap, RenderTarget::Full, &[], Some(&luts))
            .unwrap();
    let legacy_out = execute_plan(&legacy_plan, &pixel(input), 1_000_000)
        .unwrap()
        .pixel(0, 0)
        .unwrap();
    let legacy_rgb = [legacy_out[0], legacy_out[1], legacy_out[2]];

    let mut expected_before = input;
    step.apply(&mut expected_before).unwrap();
    ColorOps::from_segment(&old_style, 0.0)
        .unwrap()
        .apply(&mut expected_before);
    for channel in 0..3 {
        assert!((legacy_rgb[channel] - expected_before[channel]).abs() < 1e-6);
    }

    // 首次写栈：迁移锚点把 LUT 键恢复到创意调色之前，保留旧观感。
    let mut migrated_style = old_style.clone();
    migrated_style.color_order = vec![
        COLOR_LUT_KEY.to_string(),
        lumicraft_core::COLOR_MATCH_KEY.to_string(),
        lumicraft_core::COLOR_GRADIENT_KEY.to_string(),
        lumicraft_core::COLOR_DUOTONE_KEY.to_string(),
        lumicraft_core::COLOR_SELECTIVE_KEY.to_string(),
        lumicraft_core::COLOR_SPLIT_TONE_KEY.to_string(),
        lumicraft_core::COLOR_FILM_TONE_KEY.to_string(),
    ];
    let migrated_snap = snapshot(
        None,
        Some(sorted_entries(vec![entry(1, 'a', 100, true)])),
        Some(migrated_style),
    );
    let migrated_plan =
        RenderPlan::compile_with_local_lut(&migrated_snap, RenderTarget::Full, &[], Some(&luts))
            .unwrap();
    let migrated_out = execute_plan(&migrated_plan, &pixel(input), 1_000_000)
        .unwrap()
        .pixel(0, 0)
        .unwrap();
    for channel in 0..3 {
        assert!(
            (migrated_out[channel] - legacy_rgb[channel]).abs() < 1e-6,
            "迁移后保留旧观感"
        );
    }

    // 明确把整组移到染色之后：先创意调色再 LUT。
    let mut after_style = gradient_style();
    after_style.color_order = vec![
        lumicraft_core::COLOR_MATCH_KEY.to_string(),
        lumicraft_core::COLOR_GRADIENT_KEY.to_string(),
        COLOR_LUT_KEY.to_string(),
        lumicraft_core::COLOR_DUOTONE_KEY.to_string(),
        lumicraft_core::COLOR_SELECTIVE_KEY.to_string(),
        lumicraft_core::COLOR_SPLIT_TONE_KEY.to_string(),
        lumicraft_core::COLOR_FILM_TONE_KEY.to_string(),
    ];
    let after_snap = snapshot(
        None,
        Some(sorted_entries(vec![entry(1, 'a', 100, true)])),
        Some(after_style.clone()),
    );
    let after_plan =
        RenderPlan::compile_with_local_lut(&after_snap, RenderTarget::Full, &[], Some(&luts))
            .unwrap();
    let after_out = execute_plan(&after_plan, &pixel(input), 1_000_000)
        .unwrap()
        .pixel(0, 0)
        .unwrap();
    let mut expected_after = input;
    ColorOps::from_segment(&after_style, 0.0)
        .unwrap()
        .apply(&mut expected_after);
    step.apply(&mut expected_after).unwrap();
    for channel in 0..3 {
        assert!((after_out[channel] - expected_after[channel]).abs() < 1e-6);
        assert!(
            (after_out[channel] - migrated_out[channel]).abs() > 1e-5,
            "换序应改变像素"
        );
    }
    assert_ne!(migrated_plan.imaging_id, after_plan.imaging_id);
}

#[test]
fn document_stack_schema_conflict_and_normalization() {
    let mut doc = EditDocument::baseline();
    let stack = sorted_entries(vec![entry(1, 'a', 80, true), entry(2, 'b', 0, false)]);
    doc = doc.with_lut_stack(Some(stack.clone()));
    assert_eq!(
        doc.schema,
        lumicraft_core::LUT_STACK_DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(
        ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        }
        .for_document(&doc)
        .engine,
        lumicraft_core::LUT_STACK_ENGINE_VERSION
    );
    let versions = ImageVersions {
        engine: lumicraft_core::LUT_STACK_ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    };
    assert!(versions.is_supported_group());
    assert!(versions.accepts_document_schema(doc.schema));
    doc.validate((8, 8), SourceKind::Ordinary).unwrap();

    // 与旧单槽互斥：同时携带被拒绝。
    let mut conflict = doc.clone();
    conflict.local_lut =
        Some(LocalLutRef::new("a".repeat(64), LOCAL_LUT_INTERPRETATION, 50).unwrap());
    assert!(conflict.validate((8, 8), SourceKind::Ordinary).is_err());

    // 未知段版本拒绝。
    let mut bad = stack;
    bad.version = 2;
    let mut bad_doc = EditDocument::baseline();
    bad_doc = bad_doc.with_lut_stack(Some(bad));
    assert!(bad_doc.validate((8, 8), SourceKind::Ordinary).is_err());

    // 空栈归一为缺段并回落 schema。
    let empty = EditDocument::baseline()
        .with_lut_stack(Some(LutStackSegment {
            version: lumicraft_core::LUT_STACK_SEGMENT_VERSION,
            entries: Vec::new(),
        }))
        .normalized((8, 8));
    assert!(empty.lut_stack.is_none());
    assert_eq!(empty.schema, lumicraft_core::DOCUMENT_SCHEMA_VERSION);
}

#[test]
fn target_color_chain_maps_multi_lut_and_falls_back_when_unsupported() {
    let luts: Vec<VerifiedLut> = ['a', 'b', 'c', 'd', 'e']
        .iter()
        .enumerate()
        .map(|(index, digest)| verified((index + 1) as f32, *digest))
        .collect();
    let fit = RenderTarget::Fit {
        width: 64,
        height: 64,
    };
    let two = sorted_entries(vec![entry(1, 'b', 70, true), entry(2, 'a', 40, true)]);
    let snap = snapshot(None, Some(two), Some(gradient_style()));
    let plan = RenderPlan::compile_with_local_lut(&snap, fit, &[], Some(&luts[..2])).unwrap();
    let chain = plan
        .color_chain()
        .expect("整图两条且锚点在最前时可走 GPU 颜色链");
    assert_eq!(chain.local_luts.len(), 2);
    assert_eq!(chain.local_luts[0].strength_percent, 70);
    assert_eq!(chain.local_luts[1].strength_percent, 40);
    assert_eq!(chain.local_luts[0].samples, luts[1].cube().samples.to_vec());
    assert_eq!(chain.local_luts[1].samples, luts[0].cube().samples.to_vec());

    let four = sorted_entries(vec![
        entry(1, 'a', 100, true),
        entry(2, 'b', 100, true),
        entry(3, 'c', 100, true),
        entry(4, 'd', 100, true),
    ]);
    let four_snap = snapshot(None, Some(four), None);
    let four_plan =
        RenderPlan::compile_with_local_lut(&four_snap, fit, &[], Some(&luts[..4])).unwrap();
    assert_eq!(
        four_plan
            .color_chain()
            .expect("四条整图 LUT 可走 GPU")
            .local_luts
            .len(),
        4
    );

    let five = sorted_entries(vec![
        entry(1, 'a', 100, true),
        entry(2, 'b', 100, true),
        entry(3, 'c', 100, true),
        entry(4, 'd', 100, true),
        entry(5, 'e', 100, true),
    ]);
    let five_snap = snapshot(None, Some(five), None);
    let five_plan =
        RenderPlan::compile_with_local_lut(&five_snap, fit, &[], Some(&luts[..5])).unwrap();
    assert!(
        five_plan.color_chain().is_none(),
        "超过四条整图 LUT 回退完整 CPU 渲染"
    );

    // 锚点后移到染色之后：GPU 颜色链不表达，走 CPU 等义执行。
    let mut after_style = gradient_style();
    after_style.color_order = vec![
        lumicraft_core::COLOR_MATCH_KEY.to_string(),
        lumicraft_core::COLOR_GRADIENT_KEY.to_string(),
        COLOR_LUT_KEY.to_string(),
        lumicraft_core::COLOR_DUOTONE_KEY.to_string(),
        lumicraft_core::COLOR_SELECTIVE_KEY.to_string(),
        lumicraft_core::COLOR_SPLIT_TONE_KEY.to_string(),
        lumicraft_core::COLOR_FILM_TONE_KEY.to_string(),
    ];
    let after_snap = snapshot(
        None,
        Some(sorted_entries(vec![entry(1, 'a', 100, true)])),
        Some(after_style),
    );
    let after_plan =
        RenderPlan::compile_with_local_lut(&after_snap, fit, &[], Some(&luts[..1])).unwrap();
    assert!(
        after_plan.color_chain().is_none(),
        "锚点后移的 LUT 组由 CPU 等义执行"
    );
}

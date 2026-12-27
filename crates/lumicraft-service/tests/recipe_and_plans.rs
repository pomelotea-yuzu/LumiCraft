//! C30-01：目标无关配方 → 多目标执行计划，以及冻结目标描述核对。
//!
//! 同一份 `ImageRecipe` 编出 Fit／Region／Full 等目标计划，`imaging_id` 恒定、
//! `plan_id` 随原始目标变化；冻结的目标描述在实际工作图尺寸不符时明确拒绝，
//! 不给旧票重绑到另一张网格。

#![allow(clippy::default_trait_access)]

use lumicraft_core::{
    ExecutionStrategy, Extent, ImageRecipe, ImageVersions, ImagingSnapshot, PixelRegion, PlanStep,
    RenderPlan, RenderTarget, ResolveError, SourceIdentity, SourceKind, TargetDescription,
};

fn snapshot() -> ImagingSnapshot {
    ImagingSnapshot {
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
        source: SourceIdentity::new("a".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params: Default::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Default::default(),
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
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    }
}

#[test]
fn one_recipe_compiles_many_targets_with_stable_recipe_identity() {
    let snap = snapshot();
    let recipe = ImageRecipe::compile(&snap, &[]).unwrap();
    let targets = [
        RenderTarget::Full,
        RenderTarget::Fit {
            width: 64,
            height: 48,
        },
        RenderTarget::Region(PixelRegion {
            x: 3,
            y: 2,
            width: 8,
            height: 6,
        }),
    ];
    let plans: Vec<RenderPlan> = targets
        .iter()
        .map(|t| RenderPlan::for_target(recipe.clone(), &snap, *t).unwrap())
        .collect();
    // 同一配方：成像身份与带值步骤跨目标一致。
    for plan in &plans {
        assert_eq!(plan.imaging_id, recipe.imaging_id());
        assert_eq!(plan.recipe().imaging_id(), recipe.imaging_id());
        assert_eq!(plan.steps, recipe.steps());
    }
    // 三个目标的计划身份互不相同。
    assert_ne!(plans[0].plan_id, plans[1].plan_id);
    assert_ne!(plans[1].plan_id, plans[2].plan_id);
    assert_ne!(plans[0].plan_id, plans[2].plan_id);

    // 名义身份冻结：相同目标标签／参数、只换代次不改身份。
    let mut later = snap.clone();
    later.revision = 99;
    let again = RenderPlan::for_target(recipe.clone(), &later, targets[1]).unwrap();
    assert_eq!(again.plan_id, plans[1].plan_id);
    assert_eq!(again.imaging_id, plans[1].imaging_id);
}

#[test]
fn same_size_different_target_labels_keep_distinct_plan_identity() {
    let snap = snapshot();
    let recipe = ImageRecipe::compile(&snap, &[]).unwrap();
    // 两个 Fit 最终同为 32×32，但目标参数不同 ⇒ 计划身份不同。
    let a = RenderPlan::for_target(
        recipe.clone(),
        &snap,
        RenderTarget::Fit {
            width: 32,
            height: 32,
        },
    )
    .unwrap();
    let b = RenderPlan::for_target(
        recipe.clone(),
        &snap,
        RenderTarget::Fit {
            width: 40,
            height: 40,
        },
    )
    .unwrap();
    assert_eq!(a.imaging_id, b.imaging_id);
    assert_ne!(a.plan_id, b.plan_id);
}

#[test]
fn frozen_target_description_rejects_extent_mismatch_and_target_mismatch() {
    let snap = snapshot();
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let desc = TargetDescription {
        target: RenderTarget::Full,
        verified_source: Extent::new(64, 48),
        strategy: ExecutionStrategy::CpuDefault,
    };
    // 一致时落实成片尺寸。
    assert_eq!(
        plan.resolve(&desc, Extent::new(64, 48)).unwrap(),
        Extent::new(64, 48)
    );
    // 实际工作图尺寸不符：明确拒绝，不重绑。
    assert_eq!(
        plan.resolve(&desc, Extent::new(65, 48)).unwrap_err(),
        ResolveError::SourceExtentMismatch {
            expected: Extent::new(64, 48),
            actual: Extent::new(65, 48),
        }
    );
    // 计划目标与冻结描述不一致：拒绝。
    let other_plan = RenderPlan::compile(
        &snap,
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
    )
    .unwrap();
    assert_eq!(
        other_plan.resolve(&desc, Extent::new(64, 48)).unwrap_err(),
        ResolveError::TargetMismatch
    );
}

#[test]
fn contract_registry_tracks_declared_footprints_and_temp() {
    let snap = snapshot();
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let contracts = plan.contracts();
    assert_ne!(contracts.len(), 0, "计划必须携带算子契约");
    // 阶段名与诊断一致，且来自同一份契约。
    let stages: Vec<&str> = contracts.iter().map(|c| c.stage).collect();
    assert_eq!(stages, plan.stages());
    // 朴素图至少有源解释与裁剪步骤；无邻域时不声明临时量。
    assert!(contracts.iter().any(|c| c.stage == "io.normalize"));
}

// ===== V3-08 · 光色段经共享配方编译 =====

#[test]
fn v308_light_color_steps_compile_in_design_order() {
    use lumicraft_core::{
        ColorGrading, CurvePoint, CustomSplit, GradeBand, LightColorSegment, PlanStep, ToneCurve,
    };
    let mut snap = snapshot();
    let grading = ColorGrading {
        shadows: GradeBand {
            hue_shift: 15,
            saturation: 10,
            lightness: 0,
        },
        ..ColorGrading::default()
    };
    snap.light_color = Some(LightColorSegment {
        luma_curve: Some(ToneCurve {
            interpolation: lumicraft_core::CurveInterpolation::default(),
            points: vec![
                CurvePoint { x: 0, y: 0 },
                CurvePoint { x: 2048, y: 2400 },
                CurvePoint { x: 4096, y: 4096 },
            ],
        }),
        split: Some(CustomSplit {
            center_hue_deg: 240,
            width_deg: 30,
            softness_deg: 20,
            saturation: 30,
            ..CustomSplit::default()
        }),
        grading: Some(grading),
        ..LightColorSegment::default()
    });
    let recipe = ImageRecipe::compile(&snap, &[]).unwrap();
    let steps = recipe.steps();
    // 设计 §2 顺序：明度曲线 → 分色 → 分级。
    let luma = steps
        .iter()
        .position(|s| *s == PlanStep::LumaCurve)
        .expect("明度曲线步骤");
    let split = steps
        .iter()
        .position(|s| *s == PlanStep::Split)
        .expect("分色步骤");
    let grading = steps
        .iter()
        .position(|s| *s == PlanStep::Grading)
        .expect("分级步骤");
    assert!(luma < split && split < grading, "{steps:?}");
    // 无黑白时不得生成 Monochrome。
    assert!(!steps.contains(&PlanStep::Monochrome));
}

#[test]
fn v308_monochrome_pauses_grading_and_neutral_segment_is_bypassed() {
    use lumicraft_core::{ColorGrading, GradeBand, LightColorSegment, MonochromeMix, PlanStep};
    let grading = ColorGrading {
        total: GradeBand {
            hue_shift: 20,
            saturation: 0,
            lightness: 0,
        },
        ..ColorGrading::default()
    };
    let mut snap = snapshot();
    snap.light_color = Some(LightColorSegment {
        grading: Some(grading),
        monochrome: Some(MonochromeMix {
            enabled: true,
            ..MonochromeMix::default()
        }),
        ..LightColorSegment::default()
    });
    let recipe = ImageRecipe::compile(&snap, &[]).unwrap();
    let steps = recipe.steps();
    assert!(steps.contains(&PlanStep::Monochrome));
    assert!(!steps.contains(&PlanStep::Grading), "黑白开启时暂停分级");

    // 中性光色段：步骤与无段完全一致，成像身份一致。
    let mut neutral = snapshot();
    neutral.light_color = Some(LightColorSegment::default());
    let neutral_recipe = ImageRecipe::compile(&neutral, &[]).unwrap();
    let plain_recipe = ImageRecipe::compile(&snapshot(), &[]).unwrap();
    assert_eq!(neutral_recipe.steps(), plain_recipe.steps());
    assert_eq!(neutral_recipe.imaging_id(), plain_recipe.imaging_id());
}

#[test]
fn v308_light_color_changes_imaging_not_develop_identity() {
    use lumicraft_core::{ColorGrading, GradeBand, LightColorSegment};
    let base = snapshot();
    let mut with = snapshot();
    let grading = ColorGrading {
        highlights: GradeBand {
            hue_shift: 0,
            saturation: 40,
            lightness: 0,
        },
        ..ColorGrading::default()
    };
    with.light_color = Some(LightColorSegment {
        grading: Some(grading),
        ..LightColorSegment::default()
    });
    assert_ne!(with.imaging_id(), base.imaging_id());
    assert_eq!(with.develop_key(), base.develop_key(), "光色不改显影键");
}

#[test]
fn v308_disabled_group_bypasses_upstream_steps() {
    use lumicraft_core::{LightColorGroups, LightColorSegment};
    let mut snap = snapshot();
    snap.params
        .insert(
            &lumicraft_core::ParamKey::new(lumicraft_core::Domain::Tone, "contrast"),
            lumicraft_core::ParamValue::F32(0.8),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    // 基础明暗组关闭：contrast 步骤不生成。
    snap.light_color = Some(LightColorSegment {
        groups: LightColorGroups {
            base_tone: false,
            ..LightColorGroups::default()
        },
        ..LightColorSegment::default()
    });
    let recipe = ImageRecipe::compile(&snap, &[]).unwrap();
    let steps = recipe.steps();
    assert!(
        !steps
            .iter()
            .any(|step| matches!(step, PlanStep::ContrastAdjustment(_))),
        "基础明暗组关闭时不得生成反差步骤: {steps:?}"
    );

    // 停用组的保留值进内容身份但不进成像身份：改 contrast 不改变 imaging_id。
    let mut another = snap.clone();
    another
        .params
        .insert(
            &lumicraft_core::ParamKey::new(lumicraft_core::Domain::Tone, "contrast"),
            lumicraft_core::ParamValue::F32(-0.5),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    assert_eq!(another.imaging_id(), snap.imaging_id());
}

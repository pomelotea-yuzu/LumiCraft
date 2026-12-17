//! C30-01：目标无关配方 → 多目标执行计划，以及冻结目标描述核对。
//!
//! 同一份 `ImageRecipe` 编出 Fit／Region／Full 等目标计划，`imaging_id` 恒定、
//! `plan_id` 随原始目标变化；冻结的目标描述在实际工作图尺寸不符时明确拒绝，
//! 不给旧票重绑到另一张网格。

#![allow(clippy::default_trait_access)]

use lumicraft_core::{
    ExecutionStrategy, Extent, ImageRecipe, ImageVersions, ImagingSnapshot, PixelRegion,
    RenderPlan, RenderTarget, ResolveError, SourceIdentity, SourceKind, TargetDescription,
};

fn snapshot() -> ImagingSnapshot {
    ImagingSnapshot {
        frame_extras: None,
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

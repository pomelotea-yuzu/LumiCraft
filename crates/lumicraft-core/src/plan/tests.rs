use super::{
    DevelopInputs, ImageVersions, ImagingSnapshot, PlanError, PlanStep, RenderPlan, RenderTarget,
    SourceIdentity, TargetError, digest, is_supported_interpretation,
};
use crate::document::{ColorMix, CropRect, CurveChannel, Curves, Framing, HueBand};
use crate::grid::PixelRegion;
use crate::param::{C03_KEYS, Domain, ParamKey, ParamSet, ParamValue, SourceKind, c03_specs};

fn versions() -> ImageVersions {
    ImageVersions {
        engine: "0.1.0".into(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "1".into(),
    }
}

fn params(pairs: &[(&str, f32)], kind: SourceKind) -> ParamSet {
    let mut set = ParamSet::new();
    for (key, value) in pairs {
        let (domain, name) = key.split_once('.').unwrap();
        let domain = match domain {
            "exposure" => Domain::Exposure,
            "color" => Domain::Color,
            "tone" => Domain::Tone,
            "detail" => Domain::Detail,
            "skin" => Domain::Skin,
            other => panic!("测试里没有 {other} 域"),
        };
        let key = ParamKey::new(domain, name);
        // 表外 key 走手工拼装分支（下面专门有一条测试覆盖它）
        if c03_specs().iter().any(|s| s.key == key) {
            set.insert(&key, ParamValue::F32(*value), kind).unwrap();
        } else {
            set.insert_unchecked(&key, ParamValue::F32(*value));
        }
    }
    set
}

fn snapshot(kind: SourceKind, pairs: &[(&str, f32)]) -> ImagingSnapshot {
    let mut v = versions();
    v.raw_mapping = match kind {
        SourceKind::Raw => Some("1".into()),
        SourceKind::Ordinary => None,
    };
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
        source_kind: kind,
        params: params(pairs, kind),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: v,
        revision: 7,
        synthetic_probe: None,
    }
}

/// C08：修补点与两条画质轴进入成像身份，但**不触发重新显影**（设计 D3）。
#[test]
fn c08_effects_change_the_imaging_id_but_not_the_develop_key() {
    let base = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
    let key = base.develop_key();

    let mut with_spot = base.clone();
    with_spot.repair_spots = vec![crate::repair::RepairSpot {
        id: 1,
        center: crate::document::GradientEnd { x: 10.5, y: 20.5 },
        radius: 12,
    }];
    assert_eq!(with_spot.develop_key(), key, "修补点不得触发重新显影");
    assert_ne!(
        with_spot.imaging_id(),
        base.imaging_id(),
        "修补点必须进入成像身份"
    );

    let mut with_quality = base.clone();
    with_quality
        .params
        .insert(
            &ParamKey::new(Domain::Detail, "sharpen"),
            ParamValue::F32(0.5),
            SourceKind::Raw,
        )
        .expect("锐化轴可写");
    assert_eq!(with_quality.develop_key(), key, "画质轴不得触发重新显影");
    assert_ne!(
        with_quality.imaging_id(),
        base.imaging_id(),
        "画质轴必须进入成像身份"
    );
}

#[test]
fn identity_survives_across_targets_but_plans_differ() {
    // V11 的核心断言：100% 裁片与全尺寸成片必须来自同一成像身份，而不是"复用了同一个参数对象"
    let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
    let targets = [
        RenderTarget::Full,
        RenderTarget::Fit {
            width: 1200,
            height: 800,
        },
        RenderTarget::Region(PixelRegion {
            x: 40,
            y: 60,
            width: 800,
            height: 600,
        }),
    ];
    let plans: Vec<RenderPlan> = targets
        .iter()
        .map(|t| RenderPlan::compile(&s, *t).unwrap())
        .collect();
    let base = &plans[0];
    assert_eq!(base.imaging_id, s.imaging_id());
    for other in &plans[1..] {
        assert_eq!(
            other.imaging_id, base.imaging_id,
            "换了目标，成像身份不该变"
        );
        assert_eq!(other.steps, base.steps, "成像侧步骤序列必须同序一致");
        assert_ne!(other.plan_id, base.plan_id, "目标不同则计划身份必须可区分");
    }
    // 同目标重编译：两层身份都稳定
    let again = RenderPlan::compile(&s, targets[1]).unwrap();
    assert_eq!(again.plan_id, plans[1].plan_id);
    assert_eq!(again.imaging_id, plans[1].imaging_id);
}

#[test]
fn parameter_insertion_order_does_not_change_the_identity() {
    let a = snapshot(
        SourceKind::Raw,
        &[
            ("exposure.ev", 0.5),
            ("color.temperature", -0.25),
            ("color.tint", 0.75),
        ],
    );
    let b = snapshot(
        SourceKind::Raw,
        &[
            ("color.tint", 0.75),
            ("exposure.ev", 0.5),
            ("color.temperature", -0.25),
        ],
    );
    assert_eq!(a.canonical(), b.canonical());
    assert_eq!(a.imaging_id(), b.imaging_id());
}

#[test]
fn every_version_tag_and_source_change_is_distinguishable() {
    let base = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
    let base_id = base.imaging_id();
    let mut change = base.clone();
    change.versions.engine = "0.2.0".into();
    assert_ne!(
        change.imaging_id(),
        base_id,
        "engine_version 变化必须可区分"
    );
    let mut change = base.clone();
    change.versions.source_interpretation = "2".into();
    assert_ne!(change.imaging_id(), base_id, "源解释策略变化必须可区分");
    let mut change = base.clone();
    change.versions.codec_policy = "2".into();
    assert_ne!(change.imaging_id(), base_id, "编码政策变化必须可区分");
    let mut change = base.clone();
    change.source = SourceIdentity::new("b".repeat(64));
    assert_ne!(change.imaging_id(), base_id, "换了原片必须可区分");
    let mut change = base.clone();
    change.params = params(&[("exposure.ev", 1.000_000_1)], SourceKind::Ordinary);
    assert_ne!(change.imaging_id(), base_id, "参数末位变化也要能分辨");
    // 代次与负零不算新的成像：同一组值不该因为换个修订号就改观感
    let mut same = base.clone();
    same.revision = 9_999;
    assert_eq!(same.imaging_id(), base_id);
    let minus_zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", -0.0)]);
    let plus_zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.0)]);
    assert_eq!(
        minus_zero.imaging_id(),
        plus_zero.imaging_id(),
        "-0.0 与 0.0 是同一个请求"
    );
}

#[test]
fn same_values_on_different_source_kinds_are_not_the_same_imaging() {
    // 同一组值在 NEF 与 JPG 上不等价（13 §4）：身份必须分开，缓存才不能串
    let ordinary = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
    let raw = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
    assert_ne!(ordinary.imaging_id(), raw.imaging_id());
    assert_eq!(
        ordinary.steps(),
        vec![
            PlanStep::NormalizeInput,
            PlanStep::WorkingLinearGain { ev: 1.0 }
        ]
    );
    assert_eq!(
        raw.steps(),
        vec![PlanStep::DevelopRaw {
            ev: 1.0,
            temperature_offset: 0.0,
            tint_offset: 0.0,
        }],
        "RAW 不得再产生工作图增益步骤"
    );
    assert_eq!(raw.imaging_id(), raw.imaging_id());
    let zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.0)]);
    assert_eq!(
        zero.steps(),
        vec![PlanStep::NormalizeInput],
        "零 EV 不该有增益步骤"
    );
}

#[test]
fn compiled_plan_owns_its_snapshot() {
    // V14 的类型层保证：导出拿到的是快照副本，之后再改草稿也动不了在途任务
    let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
    let plan = RenderPlan::compile(&s, RenderTarget::Full).unwrap();
    let frozen = plan.plan_id.clone();
    let mut moved = s.clone();
    moved.params = params(&[("exposure.ev", 4.0)], SourceKind::Ordinary);
    assert_eq!(plan.plan_id, frozen, "原快照变了不得改写已编译的计划");
    assert_ne!(
        RenderPlan::compile(&moved, RenderTarget::Full)
            .unwrap()
            .plan_id,
        frozen
    );
}

#[test]
fn targets_are_validated_before_any_work() {
    let s = snapshot(SourceKind::Ordinary, &[]);
    let e = RenderPlan::compile(
        &s,
        RenderTarget::Fit {
            width: 0,
            height: 600,
        },
    )
    .unwrap_err();
    assert_eq!(e, PlanError::Target(TargetError::Empty));
    let e = RenderPlan::compile(
        &s,
        RenderTarget::Region(PixelRegion {
            x: u32::MAX,
            y: 0,
            width: 2,
            height: 2,
        }),
    )
    .unwrap_err();
    assert_eq!(e, PlanError::Target(TargetError::Overflow));
    // Full 永远合法；Region 的边界包含与否属于 4.2（需要真实图像尺寸）
    assert!(RenderPlan::compile(&s, RenderTarget::Full).is_ok());
    assert_eq!(
        RenderTarget::Region(PixelRegion {
            x: 1,
            y: 2,
            width: 3,
            height: 4
        })
        .size(),
        Some((3, 4))
    );
    assert_eq!(RenderTarget::Full.size(), None);
}

#[test]
fn unknown_parameters_are_refused_and_c05_color_offsets_are_admitted() {
    // C05：普通图的色温/色调是合法编辑；旧版本标签上的同值由迁移层按版本拒绝，
    // 普通图把非零轴直接送 RAW 显影接口仍由 io 层拒绝（C03-V08），三者互不代签。
    let s = snapshot(
        SourceKind::Ordinary,
        &[("exposure.ev", 1.0), ("color.temperature", 0.5)],
    );
    assert!(RenderPlan::compile(&s, RenderTarget::Full).is_ok());
    // 校验表之外的 key：今天进不来，但迁移期旧快照可能带着已下线或尚未上线的 key
    let mut stale = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
    stale.params = params(&[("skin.smooth", 0.5)], SourceKind::Raw);
    let e = RenderPlan::compile(&stale, RenderTarget::Full).unwrap_err();
    assert_eq!(e, PlanError::UnknownParameter("skin.smooth".to_string()));
    assert_eq!(e.to_string(), "param.unknown_key (skin.smooth)");
}

#[test]
fn identity_covers_every_frozen_key() {
    // 三个稳定 key 都要参与身份，漏一个就等于那个参数改了也不刷新缓存
    let mut all = Vec::new();
    for key in C03_KEYS {
        all.push((key, 0.25f32));
    }
    let base = snapshot(SourceKind::Raw, &all);
    for i in 0..all.len() {
        let mut moved = all.clone();
        moved[i].1 = -0.25;
        assert_ne!(
            base.imaging_id(),
            snapshot(SourceKind::Raw, &moved).imaging_id(),
            "{} 的变化没有反映到身份里",
            C03_KEYS[i]
        );
    }
}

// ---- C04 任务 2.1：裁剪与渐变进入成像身份 ----

fn crop() -> crate::CropRect {
    crate::CropRect {
        x: 4,
        y: 6,
        width: 80,
        height: 60,
    }
}

fn region(ev: f32) -> crate::LocalRegion {
    crate::LocalRegion::linear(
        1,
        crate::GradientEnd { x: 0.0, y: 0.0 },
        crate::GradientEnd { x: 100.0, y: 50.0 },
        ev,
    )
}

#[test]
fn crop_and_gradient_change_the_imaging_identity() {
    // W06：单改裁剪或有效渐变都必须换成像身份，否则缓存会把旧成片端出来
    let base = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
    let base_id = base.imaging_id();
    let mut cropped = base.clone();
    cropped.crop = Some(crop());
    assert_ne!(cropped.imaging_id(), base_id, "改裁剪必须换成像身份");
    let mut local = base.clone();
    local.local_regions = vec![region(1.0)];
    assert_ne!(local.imaging_id(), base_id, "加局部渐变必须换成像身份");
    // 只改局部 EV 也算新成像
    let mut a = base.clone();
    a.local_regions = vec![region(1.0)];
    let mut b = base.clone();
    b.local_regions = vec![region(-1.0)];
    assert_ne!(a.imaging_id(), b.imaging_id());
    // 端点末位变化同样可分辨
    let mut c = base.clone();
    c.local_regions = vec![region(1.0)];
    let mut d = base.clone();
    d.local_regions = vec![crate::LocalRegion::linear(
        1,
        crate::GradientEnd { x: 0.0, y: 0.0 },
        crate::GradientEnd {
            x: 100.0,
            y: 50.000_004,
        },
        1.0,
    )];
    assert_ne!(c.imaging_id(), d.imaging_id());
    // 身份跨目标仍恒定
    let p1 = RenderPlan::compile(&cropped, RenderTarget::Full).unwrap();
    let p2 = RenderPlan::compile(
        &cropped,
        RenderTarget::Region(PixelRegion {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        }),
    )
    .unwrap();
    assert_eq!(p1.imaging_id, p2.imaging_id);
    assert_ne!(p1.plan_id, p2.plan_id);
}

#[test]
fn develop_key_ignores_crop_and_gradient_but_not_global_params() {
    // 显影缓存键：改裁剪／改局部都不该重跑显影，改全局 EV 必须重跑
    let base = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
    let key = base.develop_key();
    let mut cropped = base.clone();
    cropped.crop = Some(crop());
    assert_eq!(cropped.develop_key(), key, "裁剪不得触发重新显影");
    assert_ne!(cropped.imaging_id(), base.imaging_id());
    let mut local = base.clone();
    local.local_regions = vec![region(2.0)];
    assert_eq!(local.develop_key(), key, "局部效果不得进显影缓存键");
    let mut moved = base.clone();
    moved.params = params(&[("exposure.ev", 1.5)], SourceKind::Raw);
    assert_ne!(moved.develop_key(), key, "全局曝光变了必须重显影");
    let mut versioned = base.clone();
    versioned.versions.engine = "0.2.0".into();
    assert_ne!(versioned.develop_key(), key, "成像语义版本变化必须作废缓存");
    // 编码策略只在成像/计划身份里，不得进工作图键
    let mut codec = base.clone();
    codec.versions.codec_policy = "2".into();
    assert_eq!(codec.develop_key(), key, "编码策略不进工作图键");
    assert_ne!(codec.imaging_id(), base.imaging_id());
    // 两个键的规范文本只差尾部两项，便于诊断时看清"缓存为什么命中"
    assert_eq!(
        cropped.canonical().len() - cropped.canonical_develop().len(),
        base.canonical().len() - base.canonical_develop().len()
    );
}

fn raw_segment(color_denoise: u8, vignette: u8) -> crate::raw_develop::RawDevelopSegment {
    use crate::raw_develop::*;
    RawDevelopSegment {
        version: RAW_DEVELOP_SEGMENT_VERSION,
        baseline: RawBaseline {
            version: RAW_DEVELOP_SEGMENT_VERSION,
            decoder_id: "com.nikon.raw-image|4.5.0".into(),
            wb_basis: WhiteBalanceBasis::AsShot,
            neutral_temperature: 5000.0,
            neutral_tint: 11.0,
            highlight_recovery: true,
            luminance_denoise: 30,
            color_denoise: 40,
            sharpen: 20,
            lens_state: LensCorrectionState::NoData,
        },
        overrides: RawOverrides {
            color_denoise: (color_denoise != 40).then_some(color_denoise),
            ..RawOverrides::default()
        },
        lens: LensManuals {
            vignette: (vignette != 0).then_some(vignette),
            ..LensManuals::default()
        },
    }
}

/// V3-04/2.1：改 RAW 显影旋钮重跑显影，改下游项仍复用完整显影图。
#[test]
fn v3_04_raw_develop_segment_identity() {
    let mut base = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
    base.versions.engine = crate::RAW_DEVELOP_ENGINE_VERSION.into();
    let mut with_seg = base.clone();
    with_seg.raw_develop = Some(raw_segment(40, 0));
    let key = with_seg.develop_key();

    // 等值写法（显式写初值）与缺省继承得到同一身份
    let mut equal_written = with_seg.clone();
    equal_written.raw_develop = Some(raw_segment(40, 0));
    assert_eq!(equal_written.develop_key(), key);

    // 改基础彩色降噪：重跑显影
    let mut denoise = with_seg.clone();
    denoise.raw_develop = Some(raw_segment(0, 0));
    assert_ne!(denoise.develop_key(), key, "基础降噪变了必须重显影");

    // 改镜头暗角：也改变显影后的整幅工作图
    let mut vignette = with_seg.clone();
    vignette.raw_develop = Some(raw_segment(40, 35));
    assert_ne!(vignette.develop_key(), key, "暗角强度变了必须重算工作图");

    // V3-04/2.4：畸变开关改变画面内容，必须改 develop_key
    let mut distortion = with_seg.clone();
    let mut dseg = distortion.raw_develop.clone().unwrap();
    dseg.lens.distortion_correction = Some(true);
    distortion.raw_develop = Some(dseg);
    assert_ne!(distortion.develop_key(), key, "畸变开关变了必须重算工作图");

    // 下游曲线：不重跑显影，但改成像身份
    let mut curve = with_seg.clone();
    curve.curves = Curves::default();
    curve.params = params(
        &[("exposure.ev", 1.0), ("tone.contrast", 0.3)],
        SourceKind::Raw,
    );
    assert_eq!(curve.develop_key(), key, "下游对比度不得重跑 RAW 显影");
    assert_ne!(curve.imaging_id(), with_seg.imaging_id());

    // 普通图带段：develop_key 不消费（段只在 RAW 源有意义的身份里）
    let mut ordinary = snapshot(SourceKind::Ordinary, &[]);
    ordinary.raw_develop = Some(raw_segment(40, 0));
    assert_eq!(
        ordinary.develop_key(),
        snapshot(SourceKind::Ordinary, &[]).develop_key(),
        "普通图的显影键不得消费 RAW 段"
    );
}

/// V3-04/2.1：新 engine 标签与 schema v14 组合可读，且不破坏旧 RAW 版本组。
#[test]
fn v3_04_raw_engine_version_group() {
    let v = ImageVersions {
        engine: crate::RAW_DEVELOP_ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: Some("1".into()),
        codec_policy: "2".into(),
    };
    assert!(v.is_supported_group());
    assert!(v.accepts_document_schema(crate::RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION));
    // 旧映射标记仍可读（旧 RAW 档不受影响）
    let old = ImageVersions {
        raw_mapping: None,
        ..v.clone()
    };
    assert!(old.is_supported_group());
}

#[test]
fn three_identity_layers_follow_the_field_table() {
    let ordinary = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.5)]);
    let dev = ordinary.develop_key();
    let img = ordinary.imaging_id();
    let plan = RenderPlan::compile(&ordinary, RenderTarget::Full)
        .unwrap()
        .plan_id;

    // 普通图上游：EV 变 ⇒ 三层都变
    let ev = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.6)]);
    assert_ne!(ev.develop_key(), dev);
    assert_ne!(ev.imaging_id(), img);
    assert_ne!(
        RenderPlan::compile(&ev, RenderTarget::Full)
            .unwrap()
            .plan_id,
        plan
    );
    // 普通图颜色偏移与十一项下游：显影键不变，成像与计划变
    for (key, value) in [
        ("color.temperature", 0.3),
        ("color.tint", -0.2),
        ("tone.brightness", 0.3),
        ("tone.contrast", 0.2),
        ("color.vibrance", 0.4),
        ("detail.texture", 0.25),
        ("detail.dehaze", -0.3),
    ] {
        let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.5), (key, value)]);
        assert_eq!(s.develop_key(), dev, "{key} 不该重跑显影");
        assert_ne!(s.imaging_id(), img, "{key} 必须换成像身份");
        assert_ne!(
            RenderPlan::compile(&s, RenderTarget::Full).unwrap().plan_id,
            plan,
            "{key} 必须换计划身份"
        );
    }
    // 裁剪与局部只换成像/计划
    let mut composed = ordinary.clone();
    composed.crop = Some(crop());
    composed.local_regions = vec![region(1.0)];
    assert_eq!(composed.develop_key(), dev);
    assert_ne!(composed.imaging_id(), img);
    // RAW 三轴都进显影键
    let raw = snapshot(SourceKind::Raw, &[("exposure.ev", 0.5)]);
    for (key, value) in [
        ("exposure.ev", 0.8),
        ("color.temperature", 0.3),
        ("color.tint", -0.2),
    ] {
        let s = snapshot(SourceKind::Raw, &[("exposure.ev", 0.5), (key, value)]);
        assert_ne!(s.develop_key(), raw.develop_key(), "RAW {key} 必须重显影");
        assert_ne!(s.imaging_id(), raw.imaging_id());
    }
    // raw_mapping 只属于 RAW；变化三层都换
    let mut mapped = raw.clone();
    mapped.versions.raw_mapping = Some("2".into());
    assert_ne!(mapped.develop_key(), raw.develop_key());
    assert_ne!(mapped.imaging_id(), raw.imaging_id());
    // 普通图持 raw_mapping、RAW 缺映射都是非法组合
    let mut bad = ordinary.clone();
    bad.versions.raw_mapping = Some("1".into());
    assert!(matches!(
        RenderPlan::compile(&bad, RenderTarget::Full),
        Err(PlanError::InvalidVersionCombination)
    ));
    let mut unmapped = raw.clone();
    unmapped.versions.raw_mapping = None;
    assert!(matches!(
        RenderPlan::compile(&unmapped, RenderTarget::Full),
        Err(PlanError::InvalidVersionCombination)
    ));
    // 目标只换计划身份
    let fit = RenderPlan::compile(
        &ordinary,
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
    )
    .unwrap();
    assert_eq!(fit.imaging_id, img);
    assert_ne!(fit.plan_id, plan);
    // 修订号不进任何一层；显式 ±0 与缺席在计划入口等价
    let mut revision = ordinary.clone();
    revision.revision = 9_999;
    assert_eq!(revision.develop_key(), dev);
    assert_eq!(revision.imaging_id(), img);
    let zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", -0.0)]);
    let absent = snapshot(SourceKind::Ordinary, &[]);
    assert_eq!(zero.develop_key(), absent.develop_key());
    assert_eq!(zero.imaging_id(), absent.imaging_id());
    // 参数写入顺序不影响身份（Snapshot 直接构造，不经账本）
    let a = snapshot(
        SourceKind::Ordinary,
        &[
            ("exposure.ev", 0.5),
            ("tone.brightness", 0.3),
            ("tone.contrast", 0.2),
        ],
    );
    let b = snapshot(
        SourceKind::Ordinary,
        &[
            ("tone.contrast", 0.2),
            ("exposure.ev", 0.5),
            ("tone.brightness", 0.3),
        ],
    );
    assert_eq!(a.canonical(), b.canonical());
    assert_eq!(a.develop_key(), b.develop_key());
}

#[test]
fn develop_inputs_share_the_upstream_field_table() {
    let ordinary = snapshot(
        SourceKind::Ordinary,
        &[
            ("exposure.ev", 0.5),
            ("color.temperature", 0.3),
            ("tone.brightness", 0.2),
        ],
    );
    assert_eq!(
        ordinary.develop_inputs(),
        DevelopInputs {
            exposure_ev: 0.5,
            temperature: 0.0,
            tint: 0.0,
        },
        "普通图颜色偏移与下游项不进入显影输入"
    );
    let raw = snapshot(
        SourceKind::Raw,
        &[
            ("exposure.ev", 0.5),
            ("color.temperature", 0.3),
            ("color.tint", -0.2),
        ],
    );
    assert_eq!(
        raw.develop_inputs(),
        DevelopInputs {
            exposure_ev: 0.5,
            temperature: 0.3,
            tint: -0.2,
        }
    );
    let zero = snapshot(
        SourceKind::Raw,
        &[("exposure.ev", -0.0), ("color.temperature", 0.0)],
    );
    assert_eq!(
        zero.develop_inputs(),
        DevelopInputs {
            exposure_ev: 0.0,
            temperature: 0.0,
            tint: 0.0,
        }
    );
}

#[test]
fn ordinary_white_balance_follows_ev_and_raw_keeps_axes_in_develop() {
    let ordinary = snapshot(
        SourceKind::Ordinary,
        &[
            ("exposure.ev", 0.5),
            ("color.temperature", 0.25),
            ("color.tint", -0.1),
        ],
    );
    assert_eq!(
        ordinary.steps(),
        vec![
            PlanStep::NormalizeInput,
            PlanStep::WorkingLinearGain { ev: 0.5 },
            PlanStep::OrdinaryWhiteBalance {
                temperature_offset: 0.25,
                tint_offset: -0.1,
            },
        ],
        "普通图校色必须排在一次 EV 之后"
    );
    let plan = RenderPlan::compile(&ordinary, RenderTarget::Full).unwrap();
    assert_eq!(
        plan.ordinary_white_balance_gains(),
        Some(crate::ordinary_white_balance_gains(0.25, -0.1))
    );
    let zero = snapshot(
        SourceKind::Ordinary,
        &[("exposure.ev", 0.5), ("color.temperature", 0.0)],
    );
    assert_eq!(
        zero.steps(),
        vec![
            PlanStep::NormalizeInput,
            PlanStep::WorkingLinearGain { ev: 0.5 }
        ],
        "零偏移不插校色步骤"
    );
    assert!(
        RenderPlan::compile(&zero, RenderTarget::Full)
            .unwrap()
            .ordinary_white_balance_gains()
            .is_none()
    );
    let raw = snapshot(
        SourceKind::Raw,
        &[
            ("exposure.ev", 0.5),
            ("color.temperature", 0.25),
            ("color.tint", -0.1),
        ],
    );
    assert_eq!(
        raw.steps(),
        vec![PlanStep::DevelopRaw {
            ev: 0.5,
            temperature_offset: 0.25,
            tint_offset: -0.1,
        }],
        "RAW 三轴仍在同一次显影里"
    );
    assert!(
        RenderPlan::compile(&raw, RenderTarget::Full)
            .unwrap()
            .ordinary_white_balance_gains()
            .is_none()
    );
}

#[test]
fn curves_and_mix_sit_between_detail_and_local_gradient() {
    // C06 顺序：曲线 → 颜色混合 → 源坐标局部 → 构图取样 → 裁剪（设计 §D2）
    let mut s = snapshot(SourceKind::Ordinary, &[]);
    let mut curves = Curves::default();
    curves.set(
        CurveChannel::Rgb,
        Some(crate::ToneCurve {
            interpolation: crate::CurveInterpolation::default(),
            points: vec![
                crate::CurvePoint { x: 0, y: 0 },
                crate::CurvePoint { x: 2048, y: 2400 },
                crate::CurvePoint {
                    x: crate::CURVE_TICKS,
                    y: crate::CURVE_TICKS,
                },
            ],
        }),
    );
    s.curves = curves;
    s.color_mix.set(
        HueBand::Blue,
        crate::BandAdjust {
            hue_shift: 10,
            saturation: 20,
            lightness: -5,
        },
    );
    s.local_regions = vec![region(1.0)];
    s.framing = Framing {
        quarter_turns: 1,
        angle_tenths: 0,
    };
    s.crop = Some(CropRect::full(2, 2));
    let plan = RenderPlan::compile(&s, RenderTarget::Full).unwrap();
    assert_eq!(
        plan.stages(),
        vec![
            "io.normalize",
            "working.curves",
            "working.color_mix",
            "working.local_adjustments",
            "compose.framing",
            "compose.crop"
        ]
    );
    // 三组新输入都进身份：改任一组都必须换 imaging_id
    let base = s.imaging_id();
    let mut turned = s.clone();
    turned.framing = Framing {
        quarter_turns: 2,
        angle_tenths: 0,
    };
    assert_ne!(turned.imaging_id(), base, "构图角必须进身份");
    let mut mixed = s.clone();
    mixed.color_mix.set(
        HueBand::Red,
        crate::BandAdjust {
            hue_shift: 0,
            saturation: 5,
            lightness: 0,
        },
    );
    assert_ne!(mixed.imaging_id(), base, "颜色混合必须进身份");
    let mut without_curves = s.clone();
    without_curves.curves = Curves::default();
    assert_ne!(without_curves.imaging_id(), base, "曲线必须进身份");
    // 只改下游（曲线 / 裁框 / 目标）不改显影缓存键
    assert_eq!(without_curves.develop_key(), s.develop_key());
}

#[test]
fn steps_follow_develop_local_crop_order() {
    // 顺序语义（设计 §3）：显影 → 局部 → 裁剪；不得出现第二次全局曝光步骤
    let mut s = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
    s.local_regions = vec![region(2.0)];
    s.crop = Some(crop());
    assert_eq!(
        s.steps(),
        vec![
            PlanStep::DevelopRaw {
                ev: 1.0,
                temperature_offset: 0.0,
                tint_offset: 0.0,
            },
            PlanStep::LocalAdjustments,
            PlanStep::Crop,
        ]
    );
    let plan = RenderPlan::compile(&s, RenderTarget::Full).unwrap();
    assert_eq!(
        plan.stages(),
        vec!["raw.develop", "working.local_adjustments", "compose.crop"]
    );
    assert_eq!(
        plan.steps.iter().filter(|st| st.touches_exposure()).count(),
        1,
        "全局曝光仍恰好由一步负责（局部增益不计入）"
    );
    // 普通图：规范化 → 全局增益 → 局部 → 裁剪
    let mut o = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.5)]);
    o.local_regions = vec![region(-1.0)];
    o.crop = Some(crop());
    assert_eq!(
        o.steps(),
        vec![
            PlanStep::NormalizeInput,
            PlanStep::WorkingLinearGain { ev: 0.5 },
            PlanStep::LocalAdjustments,
            PlanStep::Crop,
        ]
    );
    // EV 为 0 的渐变不产生步骤（像素确实没变），但身份仍随端点变化
    let mut zero = snapshot(SourceKind::Ordinary, &[]);
    zero.local_regions = vec![region(0.0)];
    assert_eq!(zero.steps(), vec![PlanStep::NormalizeInput]);
    assert_eq!(zero.imaging_id().len(), 16, "身份是定宽摘要");
}

#[test]
fn empty_document_keeps_c03_identity_shape() {
    // C03 的兼容基线：无裁剪无渐变时规范文本只在尾部多出两个 "none"，
    // 步骤序列与阶段名与 C03 完全一致
    let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 2.0)]);
    assert_eq!(
        s.steps(),
        vec![
            PlanStep::NormalizeInput,
            PlanStep::WorkingLinearGain { ev: 2.0 }
        ]
    );
    let canonical = s.canonical();
    // C08 起尾部固定是 crop／local／repair／curves／color_mix 五组（构图角中性时不出现）
    assert_eq!(
        canonical[canonical.len() - 10..],
        [
            "crop",
            "none",
            "local",
            "",
            "repair",
            "",
            "curves",
            "rgb=none;red=none;green=none;blue=none",
            "color_mix",
            ""
        ]
    );
}

#[test]
fn digest_is_not_confusable_by_field_boundaries() {
    // "ab"+"c" 不能与 "a"+"bc" 撞同一个身份
    assert_ne!(
        digest(&["ab".to_string(), "c".to_string()]),
        digest(&["a".to_string(), "bc".to_string()])
    );
    assert_eq!(
        digest(&["ab".to_string(), "c".to_string()]),
        digest(&["ab".to_string(), "c".to_string()])
    );
    assert_eq!(digest(&[]).len(), 16);
}

#[test]
fn golden_identity_pins_the_canonical_format() {
    // 身份格式变了就等于所有缓存与存档对照失效：这条断言把它钉住
    let s = snapshot(
        SourceKind::Raw,
        &[("exposure.ev", 1.0), ("color.tint", -0.5)],
    );
    assert_eq!(s.imaging_id(), golden::RAW_ID);
    assert_eq!(
        RenderPlan::compile(&s, RenderTarget::Full).unwrap().plan_id,
        golden::RAW_FULL
    );
    assert_eq!(
        RenderPlan::compile(
            &s,
            RenderTarget::Fit {
                width: 800,
                height: 600
            }
        )
        .unwrap()
        .plan_id,
        golden::RAW_FIT
    );
}

#[test]
fn neighborhood_radii_only_include_active_detail_params() {
    let plan = |pairs: &[(&str, f32)]| {
        RenderPlan::compile(&snapshot(SourceKind::Ordinary, pairs), RenderTarget::Full).unwrap()
    };
    assert!(
        plan(&[]).neighborhood_radii().is_empty(),
        "全默认时不得建邻域 scratch"
    );
    assert_eq!(
        plan(&[("detail.dehaze", 0.2)]).neighborhood_radii(),
        vec![32]
    );
    assert_eq!(
        plan(&[("detail.clarity", -0.3)]).neighborhood_radii(),
        vec![12]
    );
    assert_eq!(
        plan(&[("detail.texture", 0.4)]).neighborhood_radii(),
        vec![2]
    );
    assert_eq!(
        plan(&[
            ("detail.texture", 0.4),
            ("detail.dehaze", 0.2),
            ("detail.clarity", 0.1),
        ])
        .neighborhood_radii(),
        vec![32, 12, 2],
        "半径表按去雾 → 清晰度 → 纹理的固定次序"
    );
    // 显式 ±0 与缺席等价
    assert_eq!(
        plan(&[("detail.texture", 0.0)]).neighborhood_radii(),
        Vec::<u32>::new()
    );
}

#[test]
fn neighborhood_steps_follow_designed_order_and_skip_zero() {
    let neutral = snapshot(SourceKind::Ordinary, &[]);
    assert_eq!(
        neutral.steps(),
        vec![PlanStep::NormalizeInput],
        "全默认不插质感步骤"
    );
    let all = snapshot(
        SourceKind::Ordinary,
        &[
            ("detail.texture", 0.4),
            ("detail.dehaze", 0.2),
            ("detail.clarity", -0.3),
        ],
    );
    assert_eq!(
        all.steps(),
        vec![
            PlanStep::NormalizeInput,
            PlanStep::Dehaze { amount: 0.2 },
            PlanStep::Clarity { amount: -0.3 },
            PlanStep::Texture { amount: 0.4 },
        ],
        "质感步骤按去雾 → 清晰度 → 纹理"
    );
    let plan = RenderPlan::compile(&all, RenderTarget::Full).unwrap();
    assert_eq!(
        plan.stages(),
        vec![
            "io.normalize",
            "working.dehaze",
            "working.clarity",
            "working.texture"
        ]
    );
}

mod golden {
    // 由本机实测填入：改动规范文本或字段顺序都会让这三条同时红。
    // C04 起规范文本尾部多出 crop／local 两项（无裁剪无选区时写作 "none"／空串）；
    // C06 再加 curves／color_mix（中性写作固定串）与非中性的 framing；
    // C07 把 gradient 换成 local_regions：身份串因此再次换值；
    // C08 再加 repair_spots 段：身份串又一次换值。
    // 存档依赖的是 image_versions 与文档本身而非这个摘要，缓存是进程内的，
    // 所以这次换值不改变任何持久化语义——但它必须是有意识的改动，于是三条金值一起更新。
    pub const RAW_ID: &str = "b355657a64ebfea7";
    pub const RAW_FULL: &str = "ae72217b5495cb4f";
    pub const RAW_FIT: &str = "57ac92c0940ad99b";
}

#[test]
fn local_regions_enter_imaging_identity_but_not_develop_key() {
    // C07：有效局部进 imaging_id；ID、禁用与中性区只是编辑事实，不改观感也不进键
    let base = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
    let imaging = base.imaging_id();
    let develop = base.develop_key();
    let mut effective = base.clone();
    effective.local_regions = vec![region(1.0)];
    assert_ne!(effective.imaging_id(), imaging, "有效局部必须换成像身份");
    assert_eq!(effective.develop_key(), develop, "局部不得重跑显影");
    // 只换 ID（同几何同参数）：观感相同，身份不变
    let mut renamed = effective.clone();
    renamed.local_regions[0].id = 9;
    assert_eq!(renamed.imaging_id(), effective.imaging_id());
    // 禁用与零值：不参与成像，也不进身份
    let mut disabled = effective.clone();
    disabled.local_regions[0].enabled = false;
    assert_eq!(disabled.imaging_id(), imaging);
    let mut neutral = base.clone();
    neutral.local_regions = vec![region(0.0)];
    assert_eq!(neutral.imaging_id(), imaging);
    // 参数变了就是另一张成片
    let mut brighter = base.clone();
    brighter.local_regions = vec![region(1.5)];
    assert_ne!(brighter.imaging_id(), effective.imaging_id());
}

#[test]
fn document_schema_and_engine_must_be_a_known_pair() {
    let group = |engine: &str| ImageVersions {
        engine: engine.into(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    };
    for engine in [crate::LEGACY_ENGINE_VERSION, crate::C05_ENGINE_VERSION] {
        let versions = group(engine);
        assert!(versions.is_supported_group(), "{engine} 仍可读");
        assert!(versions.accepts_document_schema(crate::document::LEGACY_DOCUMENT_SCHEMA_VERSION));
        assert!(
            !versions.accepts_document_schema(crate::document::PREVIOUS_DOCUMENT_SCHEMA_VERSION)
        );
        assert!(!versions.accepts_document_schema(crate::DOCUMENT_SCHEMA_VERSION));
    }
    let previous = group(crate::PREVIOUS_ENGINE_VERSION);
    assert!(previous.is_supported_group());
    assert!(previous.accepts_document_schema(crate::document::PREVIOUS_DOCUMENT_SCHEMA_VERSION));
    assert!(!previous.accepts_document_schema(crate::DOCUMENT_SCHEMA_VERSION));
    let current = group(crate::ENGINE_VERSION);
    assert!(current.is_supported_group());
    assert!(current.accepts_document_schema(crate::DOCUMENT_SCHEMA_VERSION));
    assert!(!current.accepts_document_schema(crate::document::LEGACY_DOCUMENT_SCHEMA_VERSION));
    assert!(!current.accepts_document_schema(crate::document::PREVIOUS_DOCUMENT_SCHEMA_VERSION));
    assert!(!current.accepts_document_schema(5), "未来 schema 不认识");
    let warp = group(crate::WARP_ENGINE_VERSION);
    assert!(warp.is_supported_group());
    assert!(warp.accepts_document_schema(crate::WARP_DOCUMENT_SCHEMA_VERSION));
    assert!(!warp.accepts_document_schema(crate::SKIN_DOCUMENT_SCHEMA_VERSION));
    assert!(!group("999.0.0").is_supported_group(), "未来引擎不认识");
    // 编码策略变化仍整组拒绝
    let wrong_codec = ImageVersions {
        codec_policy: "1".into(),
        ..current
    };
    assert!(!wrong_codec.is_supported_group());
}

/// V3-01/T01：普通图底图键跨 EV 稳定、换源击穿；RAW 底图键退化为显影键。
#[test]
fn base_develop_key_is_ev_invariant_for_ordinary_and_source_bound() {
    let a = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.5)]);
    let base = a.base_develop_key();

    // 改 EV：显影键变，底图键不变——这是复用的前提。
    let mut ev = a.clone();
    ev.params = params(&[("exposure.ev", -0.7)], SourceKind::Ordinary);
    assert_ne!(ev.develop_key(), a.develop_key(), "EV 必须击穿显影键");
    assert_eq!(ev.base_develop_key(), base, "EV 不得击穿曝光前底图键");

    // 归零同样共享底图。
    let zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.0)]);
    assert_eq!(zero.base_develop_key(), base);

    // 换源内容身份：底图键必须击穿，杜绝串图。
    let mut other = a.clone();
    other.source = crate::SourceIdentity::new("b".repeat(64));
    assert_ne!(other.base_develop_key(), base, "换源必须击穿底图键");

    // 换色彩解释 / 引擎 / 解码策略都要击穿底图键。
    let mut interp = a.clone();
    interp.versions.source_interpretation = "2".into();
    assert_ne!(interp.base_develop_key(), base);
    let mut engine = a.clone();
    engine.versions.engine = "9.9.9".into();
    assert_ne!(engine.base_develop_key(), base);
    let mut codec = a.clone();
    codec.versions.codec_policy = "9".into();
    assert_ne!(codec.base_develop_key(), base);

    // 普通图的下游参数（温度/色调/曲线）不参与显影，也不该击穿底图键。
    let mut wb = a.clone();
    wb.params = params(
        &[("exposure.ev", 0.5), ("color.temperature", 0.4)],
        SourceKind::Ordinary,
    );
    assert_eq!(wb.base_develop_key(), base, "普通图白平衡不在显影阶段");

    // RAW 底图键 = 显影键（曝光参与显影，无复用层）。
    let raw = snapshot(SourceKind::Raw, &[("exposure.ev", 0.5)]);
    assert_eq!(raw.base_develop_key(), raw.develop_key());
    let raw_ev = snapshot(SourceKind::Raw, &[("exposure.ev", 0.8)]);
    assert_ne!(raw_ev.base_develop_key(), raw.base_develop_key());
}

#[test]
fn v303_interpretation_versions_with_input_profile_are_readable() {
    // 自动 / 手动 sRGB / 手动 P3 的解释版本都必须可读；未知串拒绝（V3-03/3.2）
    for v in ["1", "1:srgb", "1:p3"] {
        assert!(is_supported_interpretation(v), "解释版本 {v} 应可读");
        let group = ImageVersions {
            engine: crate::ENGINE_VERSION.into(),
            source_interpretation: v.into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        };
        assert!(group.is_supported_group(), "版本组 {v} 应通过整组校验");
    }
    for bad in ["", "2", "1:p3:x", "1:adobergb", "1:"] {
        assert!(
            !is_supported_interpretation(bad),
            "未知解释版本 {bad} 不得放行"
        );
    }
}

// ===== V3-04/3.2：缩放显影快路径准入 =====

fn fit_plan(s: &ImagingSnapshot) -> RenderPlan {
    RenderPlan::compile(
        s,
        RenderTarget::Fit {
            width: 800,
            height: 600,
        },
    )
    .unwrap()
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "同一缩放显影快路逐项列出必须退避的后处理样例"
)]
fn v304_can_raw_fit_fast_only_for_pure_develop() {
    // 纯显影（含曝光/白平衡，都已在 DevelopRaw 按尺度表达）→ 可走快路径
    let base = snapshot(SourceKind::Raw, &[("exposure.ev", 0.5)]);
    let plan = fit_plan(&base);
    assert_eq!(
        plan.steps,
        vec![PlanStep::DevelopRaw {
            ev: 0.5,
            temperature_offset: 0.0,
            tint_offset: 0.0
        }]
    );
    assert!(plan.can_raw_fit_fast(), "纯显影可走缩放快路径");

    // 普通图永远不走 RAW 快路径（steps 是 NormalizeInput[+增益]）
    let ordinary = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.5)]);
    assert!(!fit_plan(&ordinary).can_raw_fit_fast());

    // 以下任一步骤出现都必须退避——缩小显影图无法表达成片网格上的后处理。
    let cases: Vec<(&str, ImagingSnapshot)> = vec![
        {
            let mut s = snapshot(SourceKind::Raw, &[]);
            s.params
                .insert(
                    &ParamKey::new(Domain::Detail, "sharpen"),
                    ParamValue::F32(0.4),
                    SourceKind::Raw,
                )
                .unwrap();
            ("额外锐化", s)
        },
        {
            let mut s = snapshot(SourceKind::Raw, &[]);
            s.params
                .insert(
                    &ParamKey::new(Domain::Detail, "denoise"),
                    ParamValue::F32(0.6),
                    SourceKind::Raw,
                )
                .unwrap();
            ("降噪", s)
        },
        {
            let mut s = snapshot(SourceKind::Raw, &[]);
            s.params
                .insert(
                    &ParamKey::new(Domain::Tone, "contrast"),
                    ParamValue::F32(0.3),
                    SourceKind::Raw,
                )
                .unwrap();
            ("中灰反差", s)
        },
        {
            let mut s = snapshot(SourceKind::Raw, &[]);
            s.crop = Some(CropRect {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            });
            ("裁剪", s)
        },
        {
            let mut s = snapshot(SourceKind::Raw, &[]);
            s.repair_spots = vec![crate::repair::RepairSpot {
                id: 1,
                center: crate::document::GradientEnd { x: 5.0, y: 5.0 },
                radius: 8,
            }];
            ("修补点", s)
        },
        {
            let mut s = snapshot(SourceKind::Raw, &[]);
            s.local_regions = vec![crate::local::LocalRegion::linear(
                1,
                crate::document::GradientEnd { x: 0.0, y: 0.0 },
                crate::document::GradientEnd { x: 10.0, y: 0.0 },
                0.6,
            )];
            ("局部调整", s)
        },
        {
            let mut s = snapshot(SourceKind::Raw, &[]);
            let mut tree = crate::LayerComposition::new();
            tree.root.children.push(crate::LayerNode {
                id: 2,
                name: "主图".into(),
                kind: crate::LayerKind::Photo(crate::PhotoSource::CurrentPhoto {
                    instance: false,
                    subject_cutout: false,
                }),
                visible: true,
                locked: false,
                opacity: 100,
                blend: crate::LayerBlendMode::Normal,
                transform: crate::NodeTransform::default(),
                mask: None,
                shadow: None,
                stroke: None,
                clip_to: None,
                background_for: None,
                children: Vec::new(),
            });
            s.layer_composition = Some(tree);
            ("图层树", s)
        },
    ];
    for (label, s) in cases {
        assert!(
            !fit_plan(&s).can_raw_fit_fast(),
            "{label} 出现时缩放快路径必须退避，否则适窗漏效果"
        );
    }
}

// ---- V3-07 构图扩展段的身份与兼容性（审阅 R4） ----

#[test]
fn v3_07_frame_extras_change_imaging_id_but_not_develop_key() {
    use crate::frame_extras::FrameExtras;
    let base = snapshot(SourceKind::Ordinary, &[]);
    let key = base.develop_key();
    let id = base.imaging_id();

    let mut with_extras = base.clone();
    with_extras.frame_extras = Some(FrameExtras {
        perspective_p_milli: 120,
        zoom_milli: 1300,
        ..FrameExtras::default()
    });
    assert_eq!(with_extras.develop_key(), key, "构图几何不得重跑显影");
    assert_ne!(
        with_extras.imaging_id(),
        id,
        "构图几何改变观感必须改成像身份"
    );

    // 中性段与缺段同一身份。
    let mut neutral = base.clone();
    neutral.frame_extras = Some(FrameExtras::default());
    assert_eq!(neutral.imaging_id(), id, "中性段不得制造假修订");

    // 同值不同写法同一身份。
    let mut equal = base.clone();
    equal.frame_extras = Some(FrameExtras {
        perspective_p_milli: 120,
        zoom_milli: 1300,
        ..FrameExtras::default()
    });
    assert_eq!(equal.imaging_id(), with_extras.imaging_id());
}

#[test]
fn v3_07_frame_extras_version_labels_and_schema() {
    use crate::frame_extras::{
        FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION, FRAME_EXTRAS_ENGINE_VERSION, FrameExtras,
    };
    let mut doc = crate::EditDocument::default();
    assert_ne!(doc.effective_schema(), FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION);
    doc.frame_extras = Some(FrameExtras {
        flip_h: true,
        ..FrameExtras::default()
    });
    assert_eq!(doc.effective_schema(), FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION);

    let base_versions = versions();
    let stored = base_versions.for_document(&doc);
    assert_eq!(stored.engine, FRAME_EXTRAS_ENGINE_VERSION);
    assert!(
        stored.accepts_document_schema(FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION),
        "新标签应被接受"
    );
    // 存档标签归一到基础语义：从本构建基础引擎换到新标签，显影键不变。
    let snap = snapshot(SourceKind::Ordinary, &[]);
    let base = ImagingSnapshot {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        versions: ImageVersions {
            engine: crate::ENGINE_VERSION.to_string(),
            ..snap.versions.clone()
        },
        ..snap.clone()
    };
    let tagged = ImagingSnapshot {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        versions: ImageVersions {
            engine: FRAME_EXTRAS_ENGINE_VERSION.to_string(),
            ..snap.versions.clone()
        },
        ..snap.clone()
    };
    assert_eq!(tagged.develop_key(), base.develop_key());
}

#[test]
fn v3_07_neutral_frame_extras_normalizes_away() {
    use crate::frame_extras::FrameExtras;
    let doc = crate::EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: Some(FrameExtras::default()),
        light_color: None,
        ..Default::default()
    };
    let normalized = doc.clone().normalized((100, 50));
    assert!(normalized.frame_extras.is_none());
    assert_eq!(normalized.schema, crate::DOCUMENT_SCHEMA_VERSION);
}

#[test]
fn repair_only_range_dependencies_use_the_same_recipe_as_masks() {
    use crate::{
        AutoCoverRef, BlendOp, ComponentGeometry, CoverageRefine, GradientEnd, MaskComponent,
        RepairEntry, RepairKind, RepairShape, SAMPLED_REPAIR_OPERATOR_VERSION, SampledRepair,
        SampledRepairSegment, SourceMode,
    };
    let component = |id, object_id: &str, enabled| MaskComponent {
        id,
        enabled,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::ColorRange {
            object_id: object_id.into(),
            develop_prefix: "dev".into(),
            recipe: None,
        },
    };
    let cover = |id: &str| {
        Some(AutoCoverRef {
            object_id: id.into(),
            develop_prefix: "dev".into(),
        })
    };
    let mut snapshot = snapshot(SourceKind::Ordinary, &[]);
    snapshot.sampled_repairs = Some(SampledRepairSegment {
        version: crate::SAMPLED_REPAIR_SEGMENT_VERSION,
        items: vec![RepairEntry::Sampled(SampledRepair {
            id: 1,
            kind: RepairKind::Area,
            enabled: true,
            strength: 1.0,
            algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
            target: RepairShape::Area {
                components: vec![component(1, "shape", true), component(2, "disabled", false)],
                inverted: false,
            },
            target_refine: CoverageRefine::default(),
            protection: None,
            boundary: cover("borrowed"),
            protection_cover: cover("glasses"),
            donor_cover: None,
            target_anchor: GradientEnd { x: 3.0, y: 3.0 },
            source_anchor: GradientEnd { x: 8.0, y: 3.0 },
            source_mode: SourceMode::Manual,
            range_refs: vec!["borrowed".into()],
        })],
    });
    assert_eq!(
        snapshot.range_object_ids(),
        vec!["borrowed", "shape", "glasses"]
    );
}

#[test]
fn v321_photo_blur_steps_only_when_effective_and_in_order() {
    use crate::photo_blur::{DepthOfFieldItem, MotionBlurItem, MotionMode};
    // 只有动态模糊（手工，无深度）也生成步骤，且不依赖深度对象。
    let mut s = snapshot(SourceKind::Ordinary, &[]);
    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.length = 200;
    s.photo_blur = Some(crate::PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: None,
        motion: Some(motion),
    });
    assert!(s.steps().contains(&PlanStep::MotionBlur));
    assert!(!s.steps().contains(&PlanStep::DepthOfField));
    assert!(
        !s.photo_blur.as_ref().unwrap().needs_depth(),
        "仅动态模糊不需要深度对象"
    );

    // 景深 + 动态模糊都开时，顺序为景深在前、动态模糊在后。
    let mut dof = DepthOfFieldItem::manual_initial();
    dof.enabled = true;
    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.length = 200;
    motion.mode = MotionMode::Radial;
    s.photo_blur = Some(crate::PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: Some(dof),
        motion: Some(motion),
    });
    let steps = s.steps();
    let dof_pos = steps
        .iter()
        .position(|x| *x == PlanStep::DepthOfField)
        .unwrap();
    let motion_pos = steps
        .iter()
        .position(|x| *x == PlanStep::MotionBlur)
        .unwrap();
    assert!(dof_pos < motion_pos, "景深必须先于动态模糊");

    // 停用子项不生成步骤。
    let mut dof = DepthOfFieldItem::manual_initial();
    dof.enabled = false;
    s.photo_blur = Some(crate::PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: Some(dof),
        motion: None,
    });
    assert!(!s.steps().contains(&PlanStep::DepthOfField));
}

// ===== V3-22：图层合成树版本组与成像身份 =====

#[test]
fn v322_layer_composition_version_group() {
    let group = ImageVersions {
        engine: crate::LAYER_COMPOSITION_ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    };
    assert!(group.is_supported_group());
    assert!(group.accepts_document_schema(crate::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION));
    // 旧 schema 不被新引擎接受，不混搭。
    assert!(!group.accepts_document_schema(crate::PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION));
    // HDR 解释后缀配新引擎也可读（合成可含 HDR 素材）。
    let hdr = ImageVersions {
        source_interpretation: "1:hdr-pq".into(),
        ..group.clone()
    };
    assert!(hdr.is_supported_group());
}

#[test]
fn v322_layer_composition_engine_normalized_in_imaging_id() {
    let mut base = snapshot(SourceKind::Ordinary, &[]);
    base.versions.engine = crate::LAYER_COMPOSITION_ENGINE_VERSION.into();
    let mut tree = crate::LayerComposition::new();
    tree.root.children.push(crate::LayerNode {
        id: 2,
        name: "人物".into(),
        kind: crate::LayerKind::Photo(crate::PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: crate::LayerBlendMode::Normal,
        transform: crate::NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    assert!(tree.validate().is_ok());
    let with_tree = {
        let mut s = base.clone();
        s.layer_composition = Some(tree);
        s
    };
    // 引擎标签归一到基础语义：只换标签、不带树 → 成像身份不变。
    assert_eq!(base.imaging_id(), {
        let mut plain = snapshot(SourceKind::Ordinary, &[]);
        plain.versions.engine = crate::LAYER_COMPOSITION_ENGINE_VERSION.into();
        plain.imaging_id()
    });
    // 带非空树 → 成像身份改变；停用树不改变。
    assert_ne!(base.imaging_id(), with_tree.imaging_id());
    let mut disabled = with_tree.clone();
    disabled.layer_composition.as_mut().unwrap().enabled = false;
    assert_eq!(base.imaging_id(), disabled.imaging_id());
}

#[test]
fn v322_document_derives_schema_v26() {
    use crate::EditDocument;
    let mut tree = crate::LayerComposition::new();
    tree.root.children.push(crate::LayerNode {
        id: 2,
        name: "照片".into(),
        kind: crate::LayerKind::Photo(crate::PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: crate::LayerBlendMode::Normal,
        transform: crate::NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    let doc = EditDocument::default().with_layer_composition(Some(tree));
    assert_eq!(
        doc.effective_schema(),
        crate::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(doc.schema, crate::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION);
    let versions = versions().for_document(&doc);
    assert!(versions.accepts_document_schema(doc.schema));
    assert!(doc.validate((100, 100), SourceKind::Ordinary).is_ok());
}

#[test]
fn v408_smooth_curve_mode_enters_imaging_identity_and_disabled_group_ignores_values() {
    use crate::document::{CurveChannel, CurveInterpolation, CurvePoint, ToneCurve};
    let mut snapshot = snapshot(SourceKind::Ordinary, &[]);
    let points = vec![
        CurvePoint { x: 0, y: 0 },
        CurvePoint { x: 2048, y: 2600 },
        CurvePoint { x: 4096, y: 4096 },
    ];
    let mut linear_curves = Curves::default();
    linear_curves.set(
        CurveChannel::Rgb,
        Some(ToneCurve {
            interpolation: CurveInterpolation::Linear,
            points: points.clone(),
        }),
    );
    snapshot.curves = linear_curves;
    let linear_id = snapshot.imaging_id();
    let mut smooth_curves = Curves::default();
    smooth_curves.set(
        CurveChannel::Rgb,
        Some(ToneCurve {
            interpolation: CurveInterpolation::Smooth,
            points,
        }),
    );
    let mut smooth_snapshot = snapshot.clone();
    smooth_snapshot.curves = smooth_curves;
    assert_ne!(
        smooth_snapshot.imaging_id(),
        linear_id,
        "平滑模式必须进成像身份"
    );

    // 曲线组停用：改曲线值不改成像身份；内容身份仍不同。
    let mut disabled_a = snapshot.clone();
    disabled_a.light_color = Some(crate::light_color::LightColorSegment {
        groups: crate::light_color::LightColorGroups {
            curves: false,
            ..crate::light_color::LightColorGroups::default()
        },
        ..crate::light_color::LightColorSegment::default()
    });
    let mut disabled_b = disabled_a.clone();
    let mut other = Curves::default();
    other.set(
        CurveChannel::Blue,
        Some(ToneCurve {
            interpolation: CurveInterpolation::Linear,
            points: vec![
                CurvePoint { x: 0, y: 0 },
                CurvePoint { x: 2048, y: 1200 },
                CurvePoint { x: 4096, y: 4096 },
            ],
        }),
    );
    disabled_b.curves = other;
    assert_eq!(disabled_a.imaging_id(), disabled_b.imaging_id());
}

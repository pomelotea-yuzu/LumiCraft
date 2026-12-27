//! V4-14/17 · 叠加效果与响应性能对照（本机真实样片，需绝对路径）。
//! 用与预览同源的 `RenderPlan` + `execute_plan`，在适窗目标上测三档负载的成像耗时。
#![allow(clippy::unwrap_used, clippy::cast_precision_loss)]

use std::time::Instant;

use lumicraft_core::{
    ColorGrade, CreativeStyleSegment, Duotone, EffectOps, EffectStack, GlowExtension, ParamSet,
    ParamValue, RenderPlan, RenderTarget, SoftFocus, StyleComponent, StyleRange, VignetteEffect,
    execute_plan,
};
use lumicraft_io::{ReadOnlyInput, VerifiedBytes, normalize, snapshot_for};

fn work(
    path: &str,
) -> (
    lumicraft_core::work::WorkingImage,
    lumicraft_core::ImagingSnapshot,
) {
    let bytes = std::fs::read(path).unwrap();
    let input = ReadOnlyInput::from_bytes(bytes);
    let verified = VerifiedBytes::establish(input);
    let source = lumicraft_io::inspect(&verified, &lumicraft_io::Limits::default()).unwrap();
    let work = normalize(&source, &verified).unwrap();
    let mut params = ParamSet::default();
    params
        .insert(
            &lumicraft_core::ParamKey::new(lumicraft_core::Domain::Exposure, "ev"),
            ParamValue::F32(0.25),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    let snapshot = snapshot_for(&source, params, 0);
    (work, snapshot)
}

fn measure(
    work: &lumicraft_core::work::WorkingImage,
    snapshot: &lumicraft_core::ImagingSnapshot,
    label: &str,
) -> serde_json::Value {
    let target = RenderTarget::Fit {
        width: 910,
        height: 608,
    };
    let plan = RenderPlan::compile(snapshot, target).unwrap();
    let mut samples = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let out = execute_plan(&plan, work, u64::MAX).unwrap();
        samples.push((
            t.elapsed().as_secs_f64() * 1000.0,
            out.width(),
            out.height(),
        ));
    }
    let avg = samples.iter().map(|(ms, _, _)| ms).sum::<f64>() / samples.len() as f64;
    let max = samples.iter().map(|(ms, _, _)| *ms).fold(0.0f64, f64::max);
    println!(
        "[{label}] avg={avg:.1}ms max={max:.1}ms fps~={:.1} size={}x{}",
        1000.0 / avg,
        samples[0].1,
        samples[0].2
    );
    serde_json::json!({
        "label": label,
        "avg_ms": (avg * 10.0).round() / 10.0,
        "max_ms": (max * 10.0).round() / 10.0,
        "effective_fps": (1000.0 / avg * 10.0).round() / 10.0,
        "output": [samples[0].1, samples[0].2],
    })
}

#[test]
#[ignore = "V4-14/17 本机真实样片性能对照；需 V414_JPEG / V414_RAW_PNG 绝对路径"]
fn stacked_effects_perf_probe() {
    let jpeg = std::env::var("V414_JPEG").unwrap_or_else(|_| {
        "/Users/yangzhicheng/Developer/project/LumiCraft/datasets/proto-photos/DSC_0055.JPG".into()
    });
    let raw = std::env::var("V414_RAW_PNG").unwrap_or_else(|_| {
        "/Users/yangzhicheng/Developer/project/LumiCraft/datasets/raw-samples/_DSC3073.png".into()
    });
    let mut rows = Vec::new();
    for (name, path) in [("jpeg", jpeg.as_str()), ("raw_derived", raw.as_str())] {
        let (work, base) = work(path);
        rows.push(measure(&work, &base, &format!("{name}/base+curve")));

        let mut color = base.clone();
        color.creative_style = Some(CreativeStyleSegment {
            version: 2,
            color: Some(ColorGrade {
                duotone: Some(Duotone {
                    component: StyleComponent {
                        enabled: true,
                        strength_percent: 35,
                    },
                    range: StyleRange::whole_image(),
                    shadow: [26, 32, 68],
                    highlight: [242, 214, 178],
                    balance: 500,
                    transition: 320,
                }),
                ..ColorGrade::default()
            }),
            ..CreativeStyleSegment::default()
        });
        rows.push(measure(&work, &color, &format!("{name}/+creative_color")));

        let mut full = color.clone();
        full.creative_style.as_mut().unwrap().effects = Some(EffectStack {
            vignette: Some(VignetteEffect {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 35,
                },
                inner: 380,
                outer: 950,
            }),
            soft_focus: Some(SoftFocus {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 35,
                },
                radius: 6,
            }),
            glow_ext: Some(GlowExtension {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 35,
                },
                threshold: 720,
                radius: 12,
            }),
            ..EffectStack::default()
        });
        rows.push(measure(&work, &full, &format!("{name}/+neighborhood_fx")));
        let _ = EffectOps::from_stack(None, None, None, 0, true);
    }
    println!(
        "RESULT_JSON={}",
        serde_json::json!({
            "samples_per_point": 5,
            "target": "Fit 910x608",
            "note": "成像与执行路径耗时；上屏/合成延迟未测，未叠加 LUT 档",
            "rows": rows,
        })
    );
}

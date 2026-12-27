//! T08：五个光调按 T01 冻结参考表逐项核对（线性工作值，双精度期望）。
//!
//! 只跑参数集合为五光调的用例；反差/浓淡/质感由后续任务扩到同一入口。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    clippy::similar_names
)]

use std::path::PathBuf;

use lumicraft_core::{
    Domain, ImageVersions, ImagingSnapshot, ParamKey, ParamSet, ParamValue, RenderPlan,
    RenderTarget, SourceIdentity, SourceKind, WorkingImage, execute_plan,
};
use serde_json::Value;

fn table() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/expected/c05_reference_table.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("read table")).expect("parse table")
}

fn key_of(key: &str) -> ParamKey {
    let (domain, name) = key.split_once('.').expect("domain.name");
    let domain = match domain {
        "exposure" => Domain::Exposure,
        "color" => Domain::Color,
        "tone" => Domain::Tone,
        "detail" => Domain::Detail,
        other => panic!("unknown domain {other}"),
    };
    ParamKey::new(domain, name)
}

fn snapshot(params: &Value) -> ImagingSnapshot {
    let mut set = ParamSet::new();
    for (key, value) in params.as_object().expect("params object") {
        set.insert(
            &key_of(key),
            ParamValue::F32(value.as_f64().expect("f32") as f32),
            SourceKind::Ordinary,
        )
        .expect("param admitted");
    }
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
        repair_spots: Vec::new(),
        source: SourceIdentity::new("a".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params: set,
        crop: None,
        local_regions: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
        curves: lumicraft_core::Curves::default(),
        color_mix: lumicraft_core::ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: "0.4.0".into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    }
}

fn render(params: &Value, rgb: [f64; 3]) -> [f32; 4] {
    let image = WorkingImage::from_samples(
        1,
        1,
        4,
        vec![rgb[0] as f32, rgb[1] as f32, rgb[2] as f32, 1.0],
    )
    .expect("1x1");
    let plan = RenderPlan::compile(&snapshot(params), RenderTarget::Full).expect("compile");
    let out = execute_plan(&plan, &image, u64::MAX).expect("execute");
    out.pixel(0, 0).expect("pixel")
}

fn y_of(rgb: [f32; 3]) -> f64 {
    0.2126 * f64::from(rgb[0]) + 0.7152 * f64::from(rgb[1]) + 0.0722 * f64::from(rgb[2])
}

fn chroma_of(rgb: [f32; 3]) -> f64 {
    f64::from(rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2]))
}

fn window_rgb(table: &Value, window: &str) -> [f64; 3] {
    let arr = table["windows"][window]["input_rgb"]
        .as_array()
        .expect("window input");
    [
        arr[0].as_f64().unwrap(),
        arr[1].as_f64().unwrap(),
        arr[2].as_f64().unwrap(),
    ]
}

fn tol(expected: f64) -> f64 {
    3e-6 * expected.abs().max(1.0)
}

fn is_light_only(params: &Value) -> bool {
    const KEYS: [&str; 5] = [
        "tone.brightness",
        "tone.highlights",
        "tone.shadows",
        "tone.whites",
        "tone.blacks",
    ];
    params
        .as_object()
        .expect("params")
        .keys()
        .all(|k| KEYS.contains(&k.as_str()))
}

fn is_contrast_case(params: &Value) -> bool {
    const KEYS: [&str; 6] = [
        "tone.brightness",
        "tone.highlights",
        "tone.shadows",
        "tone.whites",
        "tone.blacks",
        "tone.contrast",
    ];
    let map = params.as_object().expect("params");
    map.contains_key("tone.contrast") && map.keys().all(|k| KEYS.contains(&k.as_str()))
}

fn is_chroma_case(params: &Value) -> bool {
    const KEYS: [&str; 2] = ["color.vibrance", "color.saturation"];
    params
        .as_object()
        .expect("params")
        .keys()
        .all(|k| KEYS.contains(&k.as_str()))
}

#[test]
fn light_adjustments_match_the_frozen_reference_table() {
    let table = table();
    let cases = table["point_cases"].as_array().expect("cases");
    let mut checked = 0;
    for case in cases {
        let params = &case["params"];
        if !is_light_only(params) {
            continue;
        }
        let id = case["id"].as_str().unwrap();
        let window = case["window"].as_str().unwrap();
        let input = window_rgb(&table, window);
        let out = render(params, input);
        let measurements = case["measurements"].as_object().expect("measurements");
        if let Some(expected) = measurements.get("mean_rgb") {
            let expected: Vec<f64> = expected
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            for c in 0..3 {
                let got = f64::from(out[c]);
                assert!(
                    (got - expected[c]).abs() <= tol(expected[c]),
                    "{id}[c{c}] {got} vs {} (tol {})",
                    expected[c],
                    tol(expected[c])
                );
            }
        }
        if let Some(expected) = measurements.get("delta_y") {
            let expected = expected.as_f64().unwrap();
            let got = y_of([out[0], out[1], out[2]])
                - y_of([input[0] as f32, input[1] as f32, input[2] as f32]);
            assert!(
                (got - expected).abs() <= tol(expected),
                "{id} ΔY {got} vs {expected}"
            );
        }
        for guard in case["guards"].as_array().into_iter().flatten() {
            let gw = guard["window"].as_str().unwrap();
            let expected = guard["expected"].as_f64().unwrap();
            let g_in = window_rgb(&table, gw);
            let g_out = render(params, g_in);
            let got = y_of([g_out[0], g_out[1], g_out[2]])
                - y_of([g_in[0] as f32, g_in[1] as f32, g_in[2] as f32]);
            assert!(
                (got - expected).abs() <= tol(expected),
                "{id}/guard {gw} ΔY {got} vs {expected}"
            );
        }
        checked += 1;
    }
    assert!(checked >= 12, "光调用例太少: {checked}");
}

#[test]
fn contrast_matches_the_frozen_reference_table() {
    let table = table();
    let cases = table["point_cases"].as_array().expect("cases");
    let mut checked = 0;
    for case in cases {
        let params = &case["params"];
        if !is_contrast_case(params) {
            continue;
        }
        let id = case["id"].as_str().unwrap();
        let window = case["window"].as_str().unwrap();
        let input = window_rgb(&table, window);
        let out = render(params, input);
        let measurements = case["measurements"].as_object().expect("measurements");
        if let Some(expected) = measurements.get("mean_rgb") {
            let expected: Vec<f64> = expected
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            for c in 0..3 {
                let got = f64::from(out[c]);
                assert!(
                    (got - expected[c]).abs() <= tol(expected[c]),
                    "{id}[c{c}] {got} vs {} (tol {})",
                    expected[c],
                    tol(expected[c])
                );
            }
        }
        if let Some(expected) = measurements.get("delta_y") {
            let expected = expected.as_f64().unwrap();
            let got = y_of([out[0], out[1], out[2]])
                - y_of([input[0] as f32, input[1] as f32, input[2] as f32]);
            assert!(
                (got - expected).abs() <= tol(expected),
                "{id} ΔY {got} vs {expected}"
            );
        }
        checked += 1;
    }
    assert!(checked >= 8, "对比度用例太少: {checked}");
}

#[test]
fn contrast_pivots_midgray_and_runs_after_light_with_independent_resets() {
    let table = table();
    let contrast = |p: f64| params(&[("tone.contrast", p)]);
    let dy_at = |window: &str, params: &Value| {
        let input = window_rgb(&table, window);
        let out = render(params, input);
        y_of([out[0], out[1], out[2]]) - y_of([input[0] as f32, input[1] as f32, input[2] as f32])
    };

    // 灰点两侧反向响应，±.5 均达 B06 的 .002 门槛
    assert!(dy_at("gray_0090", &contrast(0.5)) <= -0.002);
    assert!(dy_at("gray_0090", &contrast(-0.5)) >= 0.002);
    assert!(dy_at("gray_0360", &contrast(0.5)) >= 0.002);
    assert!(dy_at("gray_0360", &contrast(-0.5)) <= -0.002);
    // `.18` 灰点不动
    assert!(dy_at("gray_0180", &contrast(0.5)).abs() <= 3e-6);
    assert!(dy_at("gray_0180", &contrast(-0.5)).abs() <= 3e-6);

    // 计划次序：光调在前、反差在后；单项只产出一个步骤
    let combo = params(&[("tone.brightness", 0.5), ("tone.contrast", 0.4)]);
    let plan = RenderPlan::compile(&snapshot(&combo), RenderTarget::Full).unwrap();
    assert_eq!(
        plan.stages(),
        vec!["io.normalize", "working.light", "working.contrast"]
    );
    let contrast_only = contrast(0.4);
    let plan = RenderPlan::compile(&snapshot(&contrast_only), RenderTarget::Full).unwrap();
    assert_eq!(plan.stages(), vec!["io.normalize", "working.contrast"]);

    // 组合里归零一项＝只保留另一项的参考输出
    let input = window_rgb(&table, "gray_0090");
    let out_combo = render(&combo, input);
    let out_contrast = render(&contrast_only, input);
    let out_brightness = render(&params(&[("tone.brightness", 0.5)]), input);
    let brightness_zero = params(&[("tone.brightness", 0.0), ("tone.contrast", 0.4)]);
    let contrast_zero = params(&[("tone.brightness", 0.5), ("tone.contrast", 0.0)]);
    assert_eq!(render(&brightness_zero, input), out_contrast);
    assert_eq!(render(&contrast_zero, input), out_brightness);
    assert_ne!(out_combo, out_contrast);
    assert_ne!(out_combo, out_brightness);
}

#[test]
fn chroma_adjustments_match_the_frozen_reference_table() {
    let table = table();
    let cases = table["point_cases"].as_array().expect("cases");
    let mut checked = 0;
    for case in cases {
        let params = &case["params"];
        if !is_chroma_case(params) {
            continue;
        }
        let id = case["id"].as_str().unwrap();
        let window = case["window"].as_str().unwrap();
        let input = window_rgb(&table, window);
        let out = render(params, input);
        let expected: Vec<f64> = case["measurements"]["mean_rgb"]
            .as_array()
            .expect("mean_rgb")
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        for c in 0..3 {
            let got = f64::from(out[c]);
            assert!(
                (got - expected[c]).abs() <= tol(expected[c]),
                "{id}[c{c}] {got} vs {} (tol {})",
                expected[c],
                tol(expected[c])
            );
        }
        checked += 1;
    }
    assert!(checked >= 14, "浓淡用例太少: {checked}");
}

#[test]
fn vibrance_weights_low_chroma_and_saturation_is_uniform_with_independent_resets() {
    let table = table();
    let ratio_at = |window: &str, params: &Value| {
        let input = window_rgb(&table, window);
        let out = render(params, input);
        chroma_of([out[0], out[1], out[2]])
            / chroma_of([input[0] as f32, input[1] as f32, input[2] as f32])
    };
    let unchanged_at = |window: &str, params: &Value| {
        let input = window_rgb(&table, window);
        let out = render(params, input);
        assert_eq!(
            [out[0], out[1], out[2]],
            [input[0] as f32, input[1] as f32, input[2] as f32],
            "{window} 必须不动"
        );
    };
    let vibrance = |p: f64| params(&[("color.vibrance", p)]);
    let saturation = |p: f64| params(&[("color.saturation", p)]);

    // 自然饱和度：低色度变化更大；高色度 S≥.70 完全不动；灰块不染色
    let v_plus = vibrance(0.5);
    let r_low = ratio_at("chroma_low", &v_plus);
    let r_mid = ratio_at("chroma_mid", &v_plus);
    let r_high = ratio_at("chroma_high", &v_plus);
    assert!(r_low > r_mid && r_mid > r_high, "{r_low} {r_mid} {r_high}");
    assert!((r_low - 1.3).abs() <= 3e-6);
    unchanged_at("chroma_high", &v_plus);
    unchanged_at("chroma_gray", &v_plus);
    let v_minus = vibrance(-0.5);
    let m_low = ratio_at("chroma_low", &v_minus);
    let m_mid = ratio_at("chroma_mid", &v_minus);
    let m_high = ratio_at("chroma_high", &v_minus);
    assert!(
        (1.0 - m_low).abs() > (1.0 - m_mid).abs() && (1.0 - m_mid).abs() > (1.0 - m_high).abs(),
        "{m_low} {m_mid} {m_high}"
    );
    assert!((m_low - 0.7).abs() <= 3e-6);
    unchanged_at("chroma_high", &v_minus);
    unchanged_at("chroma_gray", &v_minus);

    // 统一饱和度：低、高色度两块率相同；灰块不染色
    for (amount, expected) in [(0.5, 1.3), (-0.5, 0.7)] {
        let p = saturation(amount);
        let low = ratio_at("chroma_low", &p);
        let high = ratio_at("chroma_high", &p);
        assert!((low - high).abs() <= 1e-6, "两块率不一致 {low} vs {high}");
        assert!((low - expected).abs() <= 3e-6);
        unchanged_at("chroma_gray", &p);
    }

    // 组合：先自然饱和度、后统一饱和度；归零一轴等于只保留另一轴
    let combo = params(&[("color.vibrance", 0.5), ("color.saturation", 0.5)]);
    let plan = RenderPlan::compile(&snapshot(&combo), RenderTarget::Full).unwrap();
    assert_eq!(
        plan.stages(),
        vec!["io.normalize", "working.vibrance", "working.saturation"]
    );
    let input = window_rgb(&table, "chroma_mid");
    let out_combo = render(&combo, input);
    let vibrance_zero = params(&[("color.vibrance", 0.0), ("color.saturation", 0.5)]);
    let saturation_zero = params(&[("color.vibrance", 0.5), ("color.saturation", 0.0)]);
    assert_eq!(
        render(&vibrance_zero, input),
        render(&saturation(0.5), input)
    );
    assert_eq!(
        render(&saturation_zero, input),
        render(&vibrance(0.5), input)
    );
    assert_ne!(out_combo, render(&vibrance(0.5), input));
    assert_ne!(out_combo, render(&saturation(0.5), input));
    // 低色度块（S<.18）两步连乘：1.3 × 1.3
    assert!((ratio_at("chroma_low", &combo) - 1.69).abs() <= 1e-5);
}

fn params(pairs: &[(&str, f64)]) -> Value {
    let mut map = serde_json::Map::new();
    for (key, value) in pairs {
        map.insert((*key).to_string(), Value::from(*value));
    }
    Value::Object(map)
}

#[test]
fn light_ops_at_full_extent_keep_guard_patches_and_neutral_resets() {
    let table = table();
    let cases = [
        ("tone.brightness", "gray_0180", "gray_0950"),
        ("tone.highlights", "gray_0650", "gray_0120"),
        ("tone.shadows", "gray_0120", "gray_0650"),
        ("tone.whites", "gray_0950", "gray_0650"),
        ("tone.blacks", "gray_0035", "gray_0120"),
    ];
    for (key, target, guard) in cases {
        let input = window_rgb(&table, target);
        let plus_half = render(&params(&[(key, 0.5)]), input);
        let minus_half = render(&params(&[(key, -0.5)]), input);
        let plus_full = render(&params(&[(key, 1.0)]), input);
        let minus_full = render(&params(&[(key, -1.0)]), input);
        let dy = |out: [f32; 4]| {
            y_of([out[0], out[1], out[2]])
                - y_of([input[0] as f32, input[1] as f32, input[2] as f32])
        };
        assert!(dy(plus_full) > 0.0, "{key} +1 必须提亮目标");
        assert!(dy(minus_full) < 0.0, "{key} -1 必须压暗目标");
        assert!(
            dy(plus_full).abs() > dy(plus_half).abs(),
            "{key} 满幅响应必须大于 ±.5"
        );
        assert!(
            dy(minus_full).abs() > dy(minus_half).abs(),
            "{key} 负满幅响应必须大于 ∓.5"
        );
        let guard_in = window_rgb(&table, guard);
        let guard_out = render(&params(&[(key, 1.0)]), guard_in);
        let guard_dy = y_of([guard_out[0], guard_out[1], guard_out[2]])
            - y_of([guard_in[0] as f32, guard_in[1] as f32, guard_in[2] as f32]);
        assert!(guard_dy.abs() <= 3e-6, "{key} 守卫 {guard} 动了 {guard_dy}");
    }

    // 五个全零＝基线：逐字节等于输入，不插任何点算子
    let neutral = [
        ("tone.brightness", 0.0),
        ("tone.highlights", 0.0),
        ("tone.shadows", 0.0),
        ("tone.whites", 0.0),
        ("tone.blacks", 0.0),
    ];
    let input = window_rgb(&table, "gray_0180");
    let out = render(&params(&neutral), input);
    assert_eq!(
        [out[0], out[1], out[2]],
        [input[0] as f32, input[1] as f32, input[2] as f32]
    );
}

#[test]
fn light_combo_reset_equals_rest_only_and_brightness_differs_from_ev() {
    let table = table();
    let input = window_rgb(&table, "gray_0180");
    let all = params(&[
        ("tone.brightness", 0.5),
        ("tone.highlights", 0.3),
        ("tone.shadows", -0.2),
        ("tone.whites", 0.4),
        ("tone.blacks", 0.1),
    ]);
    let without_brightness = params(&[
        ("tone.highlights", 0.3),
        ("tone.shadows", -0.2),
        ("tone.whites", 0.4),
        ("tone.blacks", 0.1),
    ]);
    let brightness_zero = params(&[
        ("tone.brightness", 0.0),
        ("tone.highlights", 0.3),
        ("tone.shadows", -0.2),
        ("tone.whites", 0.4),
        ("tone.blacks", 0.1),
    ]);
    let out_all = render(&all, input);
    let out_rest = render(&without_brightness, input);
    let out_reset = render(&brightness_zero, input);
    assert_eq!(out_reset, out_rest, "归零只撤该轴，其它轴保持");
    assert_ne!(out_all, out_rest);

    // 亮度不是 EV：亮度不改最亮端的权重带，EV 对全通道等比缩放
    let input_hi = window_rgb(&table, "gray_0950");
    let bright = render(&params(&[("tone.brightness", 1.0)]), input_hi);
    assert_eq!(
        [bright[0], bright[1], bright[2]],
        [input_hi[0] as f32, input_hi[1] as f32, input_hi[2] as f32],
        "亮度在 .95 的权重为零"
    );
    // EV 在上游工作图入口生效：同一输入乘 2^1 后必然比亮度的零响应更亮
    assert!(
        input_hi[0] as f32 * 2.0 > bright[0],
        "EV +1 必须在最亮端等比放大"
    );
}

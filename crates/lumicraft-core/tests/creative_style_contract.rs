//! V4-14/2 · 正式渲染器（严格 TS 模型）生成的 13 项首次参数，走真实 Rust 接收与
//! 补丁校验：空白启用、非零强度、显式零、关闭再开、复位，以及非法字段拒绝且无成像影响。

#![allow(
    clippy::needless_pass_by_value,
    reason = "测试夹具按值传递 JSON 更直观"
)]

use lumicraft_core::{CreativeStyleSegment, DEFAULT_COLOR_ORDER};
use serde_json::{Value, json};

const COLOR_KEYS: [&str; 5] = [
    "gradient",
    "duotone",
    "selective",
    "split_tone",
    "film_tone",
];
const EFFECT_KEYS: [&str; 8] = [
    "fade",
    "vignette",
    "spot",
    "leak",
    "local_light",
    "soft_focus",
    "glow_ext",
    "grain_size",
];

fn defaults() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/creative_style_defaults.json"
    );
    let text = std::fs::read_to_string(path).expect("读取 TS 生成的首次参数夹具");
    serde_json::from_str(&text).expect("夹具为合法 JSON")
}

fn segment_of(key: &str, item: Value) -> Value {
    let mut seg = json!({ "version": 1, "color_order": DEFAULT_COLOR_ORDER });
    if COLOR_KEYS.contains(&key) {
        seg["color"] = json!({ key: item });
    } else {
        seg["effects"] = json!({ key: item });
    }
    seg
}

fn accept(seg: &Value) -> Result<CreativeStyleSegment, String> {
    // 与 production/edit.rs::to_patch 的 creativeStyle 分支同源：严格 serde 反序列化 + 应用校验。
    let parsed: CreativeStyleSegment =
        serde_json::from_str(&seg.to_string()).map_err(|e| e.to_string())?;
    parsed.validate().map_err(|e| e.to_string())?;
    Ok(parsed)
}

fn component_mut(item: &mut Value) -> &mut Value {
    &mut item["component"]
}

#[test]
fn thirteen_initial_components_pass_real_rust_validation() {
    let fixture = defaults();
    assert_eq!(fixture.as_object().map_or(0, serde_json::Map::len), 13);
    let baseline = CreativeStyleSegment::default();
    let baseline_imaging = baseline.imaging_canonical();

    for key in COLOR_KEYS.iter().chain(EFFECT_KEYS.iter()) {
        let mut item = fixture
            .get(key)
            .unwrap_or_else(|| panic!("缺少 {key} 首次参数"))
            .clone();
        assert_eq!(item["component"]["enabled"], true, "{key} 首次开启");
        assert_eq!(
            item["component"]["strength_percent"], 35,
            "{key} 建议强度 35"
        );

        // 1) 空白启用
        let opened = accept(&segment_of(key, item.clone()))
            .unwrap_or_else(|e| panic!("{key} 首次启用被 Rust 拒绝: {e}"));
        assert!(opened.is_effective(), "{key} 首次启用应生效");
        assert_ne!(
            opened.imaging_canonical(),
            baseline_imaging,
            "{key} 启用应改变成像身份"
        );

        // 2) 非零强度 60
        component_mut(&mut item)["strength_percent"] = json!(60);
        let nonzero = accept(&segment_of(key, item.clone()))
            .unwrap_or_else(|e| panic!("{key} 非零强度被拒绝: {e}"));
        assert_ne!(nonzero.imaging_canonical(), opened.imaging_canonical());

        // 3) 原值显式零保留开关但旁路
        component_mut(&mut item)["strength_percent"] = json!(0);
        let zero = accept(&segment_of(key, item.clone()))
            .unwrap_or_else(|e| panic!("{key} 显式零被拒绝: {e}"));
        assert_eq!(
            zero.imaging_canonical(),
            baseline_imaging,
            "{key} 零强度应旁路"
        );

        // 4) 关闭保留参数与数值，再开启恢复
        component_mut(&mut item)["enabled"] = json!(false);
        component_mut(&mut item)["strength_percent"] = json!(60);
        let disabled = accept(&segment_of(key, item.clone()))
            .unwrap_or_else(|e| panic!("{key} 关闭被拒绝: {e}"));
        assert_eq!(
            disabled.imaging_canonical(),
            baseline_imaging,
            "{key} 停用应旁路"
        );
        component_mut(&mut item)["enabled"] = json!(true);
        let reopened = accept(&segment_of(key, item.clone())).expect("重新开启");
        assert_eq!(reopened.imaging_canonical(), nonzero.imaging_canonical());

        // 5) 复位为关闭 + 建议初值
        let mut reset_item = fixture.get(key).unwrap().clone();
        component_mut(&mut reset_item)["enabled"] = json!(false);
        let reset = accept(&segment_of(key, reset_item.clone())).expect("复位分项");
        assert_eq!(reset.imaging_canonical(), baseline_imaging);
        assert_eq!(reset_item["component"]["strength_percent"], 35);
    }
}

#[test]
fn malformed_patches_are_rejected_before_any_identity_change() {
    let fixture = defaults();
    let base = fixture.get("gradient").unwrap().clone();
    let baseline = CreativeStyleSegment::default().imaging_canonical();

    let mut missing = base.clone();
    missing.as_object_mut().unwrap().remove("stops");
    assert!(
        accept(&segment_of("gradient", missing)).is_err(),
        "缺色标字段必须拒绝"
    );

    let mut wrong_type = base.clone();
    component_mut(&mut wrong_type)["strength_percent"] = json!("thirty-five");
    assert!(
        accept(&segment_of("gradient", wrong_type)).is_err(),
        "强度错型必须拒绝"
    );

    let mut out_of_range = base.clone();
    component_mut(&mut out_of_range)["strength_percent"] = json!(101);
    assert!(
        accept(&segment_of("gradient", out_of_range)).is_err(),
        "强度越界必须拒绝"
    );

    let mut unknown = base.clone();
    unknown["unexpectedField"] = json!(1);
    assert!(
        accept(&segment_of("gradient", unknown)).is_err(),
        "未知字段必须拒绝"
    );

    let mut bad_order = segment_of("gradient", base);
    bad_order["color_order"] = json!(["style.color.gradient", "style.color.gradient"]);
    assert!(accept(&bad_order).is_err(), "非法顺序必须拒绝");

    let mut bad_stops = fixture.get("gradient").unwrap().clone();
    bad_stops["stops"] = json!([
        { "position": 600, "color": [0, 0, 0] },
        { "position": 1000, "color": [255, 255, 255] }
    ]);
    assert!(
        accept(&segment_of("gradient", bad_stops)).is_err(),
        "端点色标非法必须拒绝"
    );

    assert_eq!(
        CreativeStyleSegment::default().imaging_canonical(),
        baseline
    );
}

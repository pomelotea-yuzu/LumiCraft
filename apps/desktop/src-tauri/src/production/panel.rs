// FIX10 · 任务29：右栏参数规格与光色规格投影。
use lumicraft_core::SourceKind;
use serde_json::json;
/// C05 右栏分组（设计 §1 的 1./2./3./4. 四组，顺序即呈现顺序）。
const PANEL_GROUPS: [(&str, &str, &[&str]); 5] = [
    (
        "1",
        "基础与光调",
        &[
            "exposure.ev",
            "color.temperature",
            "color.tint",
            "tone.brightness",
        ],
    ),
    (
        "2",
        "高光与暗部",
        &[
            "tone.highlights",
            "tone.shadows",
            "tone.whites",
            "tone.blacks",
        ],
    ),
    (
        "3",
        "反差与浓淡",
        &["tone.contrast", "color.vibrance", "color.saturation"],
    ),
    (
        "4",
        "质感",
        &["detail.texture", "detail.clarity", "detail.dehaze"],
    ),
    ("5", "画质", &["detail.sharpen", "detail.denoise"]),
];

/// 十四项的中文名；`key` 与 [`lumicraft_core::C05_KEYS`] 一一对应。
const PANEL_LABELS: [(&str, &str); 14] = [
    ("exposure.ev", "曝光"),
    ("color.temperature", "色温"),
    ("color.tint", "色调"),
    ("tone.brightness", "亮度"),
    ("tone.highlights", "高光"),
    ("tone.shadows", "阴影"),
    ("tone.whites", "白色色阶"),
    ("tone.blacks", "黑色色阶"),
    ("tone.contrast", "对比度"),
    ("color.vibrance", "自然饱和度"),
    ("color.saturation", "饱和度"),
    ("detail.texture", "纹理"),
    ("detail.clarity", "清晰度"),
    ("detail.dehaze", "去雾"),
];

/// 画质两项的中文名（C08）：独立于基础十四项，不进 `C05_KEYS`。
const QUALITY_LABELS: [(&str, &str); 2] = [("detail.sharpen", "锐化"), ("detail.denoise", "降噪")];

pub fn label_of(key: &str) -> &'static str {
    PANEL_LABELS
        .iter()
        .chain(QUALITY_LABELS.iter())
        .find(|(k, _)| *k == key)
        .map_or("", |(_, label)| *label)
}

/// 右栏参数的分组、值域、单位和适用来源由服务提供。
pub fn panel_specs(source: SourceKind) -> serde_json::Value {
    use lumicraft_core::{Applicability, ParamUnit};
    let mut groups = Vec::new();
    for (id, title, keys) in PANEL_GROUPS {
        let mut items = Vec::new();
        for key in keys {
            let spec = lumicraft_core::spec_for_str(key).expect("C05 key 已注册");
            let applicable = match spec.applies_to {
                Applicability::AllSources => true,
                Applicability::RawOnly => source == SourceKind::Raw,
            };
            let unit = match spec.unit {
                ParamUnit::ExposureValue => "ev",
                _ => "offset",
            };
            items.push(json!({
                "key": key,
                "label": label_of(key),
                "min": spec.min,
                "max": spec.max,
                "step": spec.step,
                // V3-03/1.3：规格自带的默认值下发，前端数值框据此显示零位与复位目标。
                "default": spec.default,
                "unit": unit,
                "applicable": applicable,
            }));
        }
        groups.push(json!({"id": id, "title": title, "items": items}));
    }
    let local: Vec<serde_json::Value> = lumicraft_core::LOCAL_PARAM_KEYS
        .iter()
        .map(|key| {
            let spec = lumicraft_core::spec_for_str(key).expect("局部 key 已注册");
            json!({
                "key": key,
                "label": label_of(key),
                "min": spec.min,
                "max": spec.max,
                "step": spec.step,
                "unit": "offset",
            })
        })
        .collect();
    // V3-14/3.1：命名蒙版的六项局部光色规格。与旧选区三项（local）分开下发，
    // 前端据此建独立控件，按蒙版 ID 读写；key/范围/单位仍出自 core 同一份规格。
    let mask_params: Vec<serde_json::Value> = lumicraft_core::MANUAL_MASK_PARAM_KEYS
        .iter()
        .map(|key| {
            let spec = lumicraft_core::spec_for_str(key).expect("蒙版参数 key 已注册");
            let unit = match spec.unit {
                ParamUnit::ExposureValue => "ev",
                _ => "offset",
            };
            json!({
                "key": key,
                "label": label_of(key),
                "min": spec.min,
                "max": spec.max,
                "step": spec.step,
                "unit": unit,
            })
        })
        .collect();
    json!({
        "sourceKind": match source {
            SourceKind::Ordinary => "ordinary",
            SourceKind::Raw => "raw",
        },
        "groups": groups,
        "discs": [],
        "local": local,
        "maskParams": mask_params,
        "lightColor": light_color_spec(),
    })
}

/// V3-08：光色段的控件规格。范围与默认值全部来自 Rust 常量，前端只消费。
pub fn light_color_spec() -> serde_json::Value {
    use lumicraft_core::light_color::{
        BALANCE_LIMIT_MILLI, COLOR_AXIS_LIMIT, HUE_SHIFT_MAX_DEG, MIX_DEFAULT_MILLI, MIX_MAX_MILLI,
        MIX_MIN_MILLI, SPLIT_SOFTNESS_MAX_DEG, SPLIT_WIDTH_MAX_DEG,
    };
    let axis = |label: &str| {
        json!({
            "label": label,
            "min": -i32::from(COLOR_AXIS_LIMIT),
            "max": i32::from(COLOR_AXIS_LIMIT),
            "step": 1,
            "default": 0,
        })
    };
    let hue = |label: &str| {
        json!({
            "label": label,
            "min": -i32::from(HUE_SHIFT_MAX_DEG),
            "max": i32::from(HUE_SHIFT_MAX_DEG),
            "step": 1,
            "default": 0,
        })
    };
    let groups = [
        ("baseTone", "基础明暗"),
        ("vibranceSaturation", "浓淡"),
        ("curves", "曲线"),
        ("split", "分色"),
        ("grading", "分级"),
        ("texture", "质感"),
    ]
    .into_iter()
    .map(|(id, label)| json!({ "id": id, "label": label, "defaultEnabled": true }))
    .collect::<Vec<_>>();
    let zones = [
        ("total", "总体"),
        ("shadows", "阴影"),
        ("midtones", "中间调"),
        ("highlights", "高光"),
    ]
    .into_iter()
    .map(|(id, label)| {
        json!({
            "id": id,
            "label": label,
            "hueShift": hue("色相"),
            "saturation": axis("饱和度"),
            "lightness": axis("明度"),
        })
    })
    .collect::<Vec<_>>();
    json!({
        "groups": groups,
        "split": {
            "centerHueDeg": { "label": "中心色相", "min": 0, "max": 360, "step": 1, "default": 0 },
            "widthDeg": { "label": "范围宽度", "min": 0, "max": SPLIT_WIDTH_MAX_DEG, "step": 1, "default": 0 },
            "softnessDeg": { "label": "软过渡", "min": 0, "max": SPLIT_SOFTNESS_MAX_DEG, "step": 1, "default": 0 },
            "hueShift": hue("色相"),
            "saturation": axis("饱和度"),
            "lightness": axis("明度"),
        },
        "grading": {
            "zones": zones,
            "balanceMilli": { "label": "平衡", "min": -BALANCE_LIMIT_MILLI, "max": BALANCE_LIMIT_MILLI, "step": 10, "default": 0 },
            "mixMilli": { "label": "混合", "min": MIX_MIN_MILLI, "max": MIX_MAX_MILLI, "step": 10, "default": MIX_DEFAULT_MILLI },
        },
        "mono": {
            "label": "黑白混色",
            "bands": lumicraft_core::HueBand::ALL.iter().map(|band| band.as_str()).collect::<Vec<_>>(),
            "weight": axis("灰度权重"),
        },
        "lumaCurveChannel": "luma",
    })
}

//! V4-23 任务 2.2：配置文件与终端选项归一化、全局规格校验。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lumicraft_core::{ParamValue, spec_for_str};
use lumicraft_service::batch_export::OutputSize;
use lumicraft_service::patch::PatchValue;
use serde::Deserialize;
use serde_json::Value;

use crate::args::Parsed;
use crate::envelope::{ErrorBody, Outcome};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ConfigFile {
    schema_version: u32,
    archive: Option<String>,
    #[serde(rename = "outDir")]
    out_dir: Option<String>,
    format: Option<String>,
    #[serde(rename = "longEdge")]
    long_edge: Option<u32>,
    preset: Option<String>,
    lut: Option<String>,
    inputs: Option<Vec<String>>,
    saved: Option<Vec<String>>,
    set: Option<BTreeMap<String, Value>>,
}

/// 解析后的有效选项及来源。
#[derive(Debug, Clone)]
pub struct EffectiveOptions {
    pub archive: Option<PathBuf>,
    pub out_dir: Option<PathBuf>,
    pub format: String,
    pub long_edge: Option<u32>,
    pub preset: Option<String>,
    pub lut: Option<PathBuf>,
    pub inputs: Vec<PathBuf>,
    pub saved: Vec<String>,
    pub set: BTreeMap<String, PatchValue>,
    pub sources: BTreeMap<String, String>,
}

impl EffectiveOptions {
    #[must_use]
    pub fn json(&self) -> Value {
        let map = |items: &[PathBuf]| -> Vec<String> {
            items
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect()
        };
        serde_json::json!({
            "archive": self.archive.as_ref().map(|p| p.to_string_lossy()),
            "outDir": self.out_dir.as_ref().map(|p| p.to_string_lossy()),
            "format": self.format,
            "longEdge": self.long_edge,
            "preset": self.preset,
            "lut": self.lut.as_ref().map(|p| p.to_string_lossy()),
            "inputs": map(&self.inputs),
            "saved": self.saved,
            "set": self.set.iter().map(|(k, v)| (k.clone(), patch_value_json(v))).collect::<BTreeMap<_, _>>(),
            "sources": self.sources,
        })
    }
}

fn patch_value_json(value: &PatchValue) -> Value {
    match value {
        PatchValue::Set(ParamValue::F32(v)) => serde_json::json!(v),
        PatchValue::UseDefault => serde_json::Value::String("default".into()),
        PatchValue::Set(_) => serde_json::Value::Null,
    }
}

fn invalid(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(code, message)
}

fn resolve_path(raw: &str, base: Option<&Path>) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(base) = base {
        base.join(path)
    } else {
        path.to_path_buf()
    }
}

fn parse_scalar(key: &str, raw: &Value) -> Result<PatchValue, ErrorBody> {
    if let Some(text) = raw.as_str()
        && text == "default"
    {
        spec_for_str(key).ok_or_else(|| {
            ErrorBody::new("param.unknown_key", format!("不支持的参数 key: {key}"))
        })?;
        return Ok(PatchValue::UseDefault);
    }
    let number = raw.as_f64().ok_or_else(|| {
        ErrorBody::new(
            "param.invalid_value",
            format!("--set {key} 需要 JSON 数值标量或 \"default\""),
        )
    })?;
    if !number.is_finite() {
        return Err(ErrorBody::new(
            "param.non_finite",
            format!("--set {key} 必须为有限数"),
        ));
    }
    if number.abs() > f64::from(f32::MAX) {
        return Err(ErrorBody::new(
            "param.out_of_range",
            format!("--set {key} 超出 f32 表示范围"),
        ));
    }
    #[allow(clippy::cast_possible_truncation, reason = "已核对 f32 表示范围")]
    let value = number as f32;
    let spec = spec_for_str(key)
        .ok_or_else(|| ErrorBody::new("param.unknown_key", format!("不支持的参数 key: {key}")))?;
    // 全局先核范围与有限性；与源类型相关的适用性留给逐行预检。
    spec.validate(&ParamValue::F32(value), lumicraft_core::SourceKind::Raw)
        .map_err(|e| {
            ErrorBody::new(
                "param.out_of_range",
                format!("--set {key} 超出规格（{}..={}）: {e}", spec.min, spec.max),
            )
        })?;
    Ok(PatchValue::Set(ParamValue::F32(value)))
}

fn parse_set_pairs(
    pairs: &[&str],
    source: &str,
    target: &mut BTreeMap<String, PatchValue>,
    sources: &mut BTreeMap<String, String>,
) -> Result<(), ErrorBody> {
    for pair in pairs {
        let Some((key, raw)) = pair.split_once('=') else {
            return Err(ErrorBody::new(
                "option.invalid",
                format!("--set 需要 key=JSON标量: {pair}"),
            ));
        };
        let value: Value = serde_json::from_str(raw).map_err(|_| {
            ErrorBody::new(
                "option.invalid",
                format!("--set {key} 的值不是合法 JSON 标量: {raw}"),
            )
        })?;
        if value.is_object() || value.is_array() || value.is_null() {
            return Err(ErrorBody::new(
                "option.invalid",
                format!("--set {key} 只接受 JSON 标量"),
            ));
        }
        let parsed = parse_scalar(key, &value)?;
        if target.insert(key.to_owned(), parsed).is_some() {
            return Err(ErrorBody::new(
                "option.duplicate",
                format!("重复的参数 key: {key}"),
            ));
        }
        sources.insert(format!("set.{key}"), source.to_owned());
    }
    Ok(())
}

/// 递归拒绝同层重复键的 JSON 值；`serde_json::Value` 本身会静默覆盖重复字段。
struct StrictJson(Value);

impl<'de> serde::Deserialize<'de> for StrictJson {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::{MapAccess, SeqAccess, Visitor};
        struct StrictVisitor;
        impl<'de> Visitor<'de> for StrictVisitor {
            type Value = StrictJson;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("无重复字段的 JSON 值")
            }
            fn visit_map<M>(self, mut map: M) -> Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                let mut out = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if out.contains_key(&key) {
                        return Err(serde::de::Error::custom(format!("重复字段: {key}")));
                    }
                    let value = map.next_value::<StrictJson>()?.0;
                    out.insert(key, value);
                }
                Ok(StrictJson(Value::Object(out)))
            }
            fn visit_seq<S>(self, mut seq: S) -> Result<Self::Value, S::Error>
            where
                S: SeqAccess<'de>,
            {
                let mut out = Vec::new();
                while let Some(item) = seq.next_element::<StrictJson>()? {
                    out.push(item.0);
                }
                Ok(StrictJson(Value::Array(out)))
            }
            fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
                Ok(StrictJson(Value::Bool(v)))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(StrictJson(Value::from(v)))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                Ok(StrictJson(Value::from(v)))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
                Ok(StrictJson(Value::from(v)))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(StrictJson(Value::String(v.to_owned())))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(StrictJson(Value::String(v)))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(StrictJson(Value::Null))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(StrictJson(Value::Null))
            }
        }
        deserializer.deserialize_any(StrictVisitor)
    }
}

fn load_config(path: &str) -> Result<(ConfigFile, Option<PathBuf>), ErrorBody> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        invalid(
            "config.unreadable",
            format!("配置文件无法读取: {path}: {e}"),
        )
    })?;
    let StrictJson(value) = serde_json::from_str(&text)
        .map_err(|e| invalid("config.invalid_json", format!("配置文件不是合法 JSON: {e}")))?;
    if !value.is_object() {
        return Err(invalid("config.invalid", "配置文件顶层必须是 JSON 对象"));
    }
    let base = Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty());
    let cfg: ConfigFile = serde_json::from_value(value).map_err(|e| {
        invalid(
            "config.invalid",
            format!("配置文件字段或 schemaVersion 非法: {e}"),
        )
    })?;
    if cfg.schema_version != 1 {
        return Err(invalid(
            "config.unsupported_version",
            format!(
                "配置文件 schemaVersion 仅支持 1，实际 {}",
                cfg.schema_version
            ),
        ));
    }
    Ok((cfg, base.map(Path::to_path_buf)))
}

fn apply_config(
    out: &mut EffectiveOptions,
    cfg: &ConfigFile,
    base: Option<&Path>,
) -> Result<(), ErrorBody> {
    let source = "config";
    if let Some(raw) = &cfg.archive {
        out.archive = Some(resolve_path(raw, base));
        out.sources.insert("archive".into(), source.into());
    }
    if let Some(raw) = &cfg.out_dir {
        out.out_dir = Some(resolve_path(raw, base));
        out.sources.insert("outDir".into(), source.into());
    }
    if let Some(raw) = &cfg.format {
        out.format.clone_from(raw);
        out.sources.insert("format".into(), source.into());
    }
    if let Some(edge) = cfg.long_edge {
        out.long_edge = Some(edge);
        out.sources.insert("longEdge".into(), source.into());
    }
    if let Some(raw) = &cfg.preset {
        out.preset = Some(raw.clone());
        out.sources.insert("preset".into(), source.into());
    }
    if let Some(raw) = &cfg.lut {
        out.lut = Some(resolve_path(raw, base));
        out.sources.insert("lut".into(), source.into());
    }
    if let Some(items) = &cfg.inputs {
        out.inputs = items.iter().map(|raw| resolve_path(raw, base)).collect();
        out.sources.insert("inputs".into(), source.into());
    }
    if let Some(items) = &cfg.saved {
        out.saved.clone_from(items);
        out.sources.insert("saved".into(), source.into());
    }
    if let Some(items) = &cfg.set {
        for (key, value) in items {
            let parsed = parse_scalar(key, value).map_err(|e| invalid(&e.code, e.message))?;
            if out.set.insert(key.clone(), parsed).is_some() {
                return Err(invalid(
                    "config.duplicate",
                    format!("配置中重复的参数 key: {key}"),
                ));
            }
            out.sources.insert(format!("set.{key}"), source.into());
        }
    }
    Ok(())
}

fn apply_terminal(out: &mut EffectiveOptions, parsed: &Parsed) -> Result<(), ErrorBody> {
    let terminal = "terminal";
    if let Some(raw) = parsed.single("--archive") {
        out.archive = Some(resolve_path(raw, None));
        out.sources.insert("archive".into(), terminal.into());
    }
    if let Some(raw) = parsed.single("--out-dir") {
        out.out_dir = Some(resolve_path(raw, None));
        out.sources.insert("outDir".into(), terminal.into());
    }
    if let Some(raw) = parsed.single("--format") {
        raw.clone_into(&mut out.format);
        out.sources.insert("format".into(), terminal.into());
    }
    if let Some(raw) = parsed.single("--long-edge") {
        let edge = raw
            .parse::<u32>()
            .map_err(|_| invalid("spec.invalid", format!("--long-edge 需要正整数: {raw}")))?;
        out.long_edge = Some(edge);
        out.sources.insert("longEdge".into(), terminal.into());
    }
    if let Some(raw) = parsed.single("--preset") {
        out.preset = Some(raw.to_owned());
        out.sources.insert("preset".into(), terminal.into());
    }
    if let Some(raw) = parsed.single("--lut") {
        out.lut = Some(resolve_path(raw, None));
        out.sources.insert("lut".into(), terminal.into());
    }
    // 显式输入列表整体替换配置中的输入选择，二选一不混合。
    let cli_inputs = parsed.many("--input");
    if !cli_inputs.is_empty() {
        out.inputs = cli_inputs
            .iter()
            .map(|raw| resolve_path(raw, None))
            .collect();
        out.sources.insert("inputs".into(), terminal.into());
        out.saved.clear();
        out.sources.remove("saved");
    }
    let cli_saved = parsed.many("--saved");
    if !cli_saved.is_empty() {
        out.saved = cli_saved.iter().map(|s| (*s).to_owned()).collect();
        out.sources.insert("saved".into(), terminal.into());
        out.inputs.clear();
        out.sources.remove("inputs");
    }
    let mut layer = BTreeMap::new();
    parse_set_pairs(
        &parsed.many("--set"),
        terminal,
        &mut layer,
        &mut out.sources,
    )?;
    out.set.extend(layer);
    Ok(())
}

fn validate(out: &EffectiveOptions) -> Result<(), ErrorBody> {
    if !matches!(out.format.as_str(), "png" | "jpeg") {
        return Err(invalid(
            "spec.invalid",
            format!("format 只支持 png 或 jpeg: {}", out.format),
        ));
    }
    if let Some(edge) = out.long_edge
        && !(OutputSize::MIN_LONG_EDGE..=OutputSize::MAX_LONG_EDGE).contains(&edge)
    {
        return Err(invalid(
            "spec.invalid",
            format!(
                "longEdge 必须在 {}..={} 之间: {edge}",
                OutputSize::MIN_LONG_EDGE,
                OutputSize::MAX_LONG_EDGE
            ),
        ));
    }
    if out.preset.is_some() && out.archive.is_none() {
        return Err(invalid(
            "option.missing",
            "使用 --preset 必须显式指定 --archive",
        ));
    }
    if !out.saved.is_empty() && out.archive.is_none() {
        return Err(invalid(
            "option.missing",
            "使用 --saved 必须显式指定 --archive",
        ));
    }
    if out.inputs.is_empty() && out.saved.is_empty() {
        return Err(invalid(
            "input.missing",
            "必须给出一组 --input 文件或一组 --saved 已保存选择器",
        ));
    }
    if !out.inputs.is_empty() && !out.saved.is_empty() {
        return Err(invalid("input.conflict", "--input 与 --saved 不能同时使用"));
    }
    let Some(out_dir) = out.out_dir.clone() else {
        return Err(invalid("option.missing", "必须指定 --out-dir 输出目录"));
    };
    if !out_dir.is_dir() {
        return Err(invalid(
            "output_dir.missing",
            format!("输出目录必须已存在: {}", out_dir.display()),
        ));
    }
    Ok(())
}

/// 解析配置与终端选项；任何输入方式、相对路径、重复或全局规格错误都在派工前返回 2。
#[allow(
    clippy::result_large_err,
    reason = "Outcome 统一承载信封与退出码，CLI 入口不另设错误包装层"
)]
pub fn resolve(parsed: &Parsed) -> Result<EffectiveOptions, Outcome> {
    let cfg = parsed
        .single("--config")
        .map(load_config)
        .transpose()
        .map_err(|e| Outcome::invalid(&e.code, e.message))?;
    let mut out = EffectiveOptions {
        archive: None,
        out_dir: None,
        format: "png".to_owned(),
        long_edge: None,
        preset: None,
        lut: None,
        inputs: Vec::new(),
        saved: Vec::new(),
        set: BTreeMap::new(),
        sources: BTreeMap::new(),
    };
    let mut apply = || -> Result<(), ErrorBody> {
        if let Some((cfg, base)) = &cfg {
            apply_config(&mut out, cfg, base.as_deref())?;
        }
        apply_terminal(&mut out, parsed)?;
        validate(&out)
    };
    apply().map_err(|e| Outcome::invalid(&e.code, e.message))?;
    Ok(out)
}

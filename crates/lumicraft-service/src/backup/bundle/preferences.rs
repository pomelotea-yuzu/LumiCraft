//! V3-26/1.3 · 可迁移偏好的版本化读写与恢复默认值。
//!
//! 完整备份可以携带一份"个人偏好"，但只允许明确列出的字段：常用工具、快捷键、画笔预设、
//! 双格式默认值、界面与导出默认值。**机器路径、外接盘授权、服务启用与授权、Keychain 凭据、
//! 私有诊断一律不入包**。恢复时按字段解析、校验，引用另行核验；可单独失败重试。
//!
//! 特别注意外部服务边界（独立审阅第 1 条）：源库即使启用了生成式服务，备份副本与恢复候选
//! 都必须清理机器级服务配置；目标档库按**停用**接通，目标机现有密钥仍由本机 Keychain 管理。
//! 已采用的生成对象与来源记录随档库快照走，离线可续修，不依赖服务是否启用。

use std::fmt::Write as _;

use super::BundleError;

/// 偏好格式版本。允许字段增删时递增，恢复按版本分派。
pub const PREFERENCES_SCHEMA: u32 = 1;

/// 可迁移偏好。字段用 `Option` 表达"未选择携带"：恢复时缺省字段保留目标机现值。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MigratablePreferences {
    pub schema: u32,
    /// 常用工具：收藏工具 ID（工具标识，非路径）。
    pub favorite_tools: Vec<String>,
    /// 快捷键：操作 ID → 键序列。
    pub shortcuts: std::collections::BTreeMap<String, String>,
    /// 双格式默认值：导入时偏好 RAW 还是 JPEG 处理。
    pub preferred_format: Option<String>,
    /// 界面：主题标识。
    pub theme: Option<String>,
    /// 导出默认值：格式与尺寸标识。
    pub export_format: Option<String>,
    pub export_size: Option<String>,
    /// V4-21：按组携带的本机便携偏好键值（键为 `lumicraft.*` 白名单键），
    /// 保留显式空集合与未选择的区分。
    pub values: std::collections::BTreeMap<String, String>,
}

/// 从源偏好投影中筛选可迁移字段。
///
/// `source` 是界面提供的偏好键值投影；只读取白名单键，其余（含任何路径、服务、凭据键）
/// 一律忽略。未知值类型按"未携带"处理，不写入。
#[must_use]
pub fn from_source(source: &std::collections::BTreeMap<String, String>) -> MigratablePreferences {
    let mut out = MigratablePreferences {
        schema: PREFERENCES_SCHEMA,
        ..Default::default()
    };
    if let Some(raw) = source.get("favoriteTools") {
        out.favorite_tools = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty() && is_safe_token(s))
            .map(str::to_string)
            .collect();
    }
    if let Some(raw) = source.get("shortcuts") {
        // 键值投影用 "op=key,op2=key2" 表达；只保留安全 token。
        for pair in raw.split(',') {
            if let Some((op, key)) = pair.split_once('=') {
                let (op, key) = (op.trim(), key.trim());
                if is_safe_token(op) && is_safe_token(key) {
                    out.shortcuts.insert(op.to_string(), key.to_string());
                }
            }
        }
    }
    out.preferred_format = sanitized(source.get("preferredFormat"), &["raw", "jpeg"]);
    out.theme = sanitized(source.get("theme"), &["light", "dark", "system"]);
    out.export_format = sanitized(source.get("exportFormat"), &["png", "jpeg", "tiff"]);
    out.export_size = sanitized(source.get("exportSize"), &["original", "fit", "large"]);
    for (key, _) in crate::user_preferences::PORTABLE_KEYS {
        if let Some(value) = source.get(*key) {
            out.values.insert(key.to_string(), value.clone());
        }
    }
    out
}

fn sanitized(value: Option<&String>, allowed: &[&str]) -> Option<String> {
    value
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| allowed.contains(&s.as_str()))
}

/// 安全 token：字母数字、点、下划线、连字符、加号。路径分隔符、等号、逗号都被拒。
fn is_safe_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
}

/// 恢复默认：返回一份"全部字段取产品默认"的偏好，用于设置页的恢复默认操作。
#[must_use]
pub fn defaults() -> MigratablePreferences {
    MigratablePreferences {
        schema: PREFERENCES_SCHEMA,
        favorite_tools: Vec::new(),
        shortcuts: std::collections::BTreeMap::new(),
        preferred_format: Some("jpeg".to_string()),
        theme: Some("system".to_string()),
        export_format: Some("png".to_string()),
        export_size: Some("original".to_string()),
        values: std::collections::BTreeMap::new(),
    }
}

impl MigratablePreferences {
    /// 稳定序列化（字段顺序固定、列表已排序），写入目录包 `preferences.json`。
    ///
    /// # Errors
    ///
    /// 序列化失败（当前定义下不会发生）。
    pub fn to_json(&self) -> Result<String, BundleError> {
        let mut out = String::new();
        let _ = write!(out, "{{\"schema\":{},\"favoriteTools\":[", self.schema);
        let mut tools = self.favorite_tools.clone();
        tools.sort();
        tools.dedup();
        for (i, t) in tools.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{}\"", escape_json(t));
        }
        out.push_str("],\"shortcuts\":{");
        for (i, (op, key)) in self.shortcuts.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{}\":\"{}\"", escape_json(op), escape_json(key));
        }
        out.push('}');
        for (name, value) in [
            ("preferredFormat", self.preferred_format.as_deref()),
            ("theme", self.theme.as_deref()),
            ("exportFormat", self.export_format.as_deref()),
            ("exportSize", self.export_size.as_deref()),
        ] {
            match value {
                Some(v) => {
                    let _ = write!(out, ",\"{name}\":\"{}\"", escape_json(v));
                }
                None => {
                    let _ = write!(out, ",\"{name}\":null");
                }
            }
        }
        out.push_str(",\"values\":{");
        for (i, (key, value)) in self.values.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{}\":\"{}\"", escape_json(key), escape_json(value));
        }
        out.push('}');
        out.push('}');
        Ok(out)
    }

    /// 从目录包的偏好 JSON 恢复。
    ///
    /// 只接受支持版本；未知版本拒绝，不用默认值伪装成成功。字段逐项校验，非法值按"未携带"
    /// 处理，不影响其余字段。调用方对失败可单独重试。
    ///
    /// # Errors
    ///
    /// JSON 非法或版本不受支持时返回 [`BundleError`]。
    pub fn from_json(text: &str) -> Result<Self, BundleError> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|_| BundleError::Scan("preferences_json"))?;
        let schema = value
            .get("schema")
            .and_then(serde_json::Value::as_u64)
            .ok_or(BundleError::Scan("preferences_schema"))?;
        if schema != u64::from(PREFERENCES_SCHEMA) {
            return Err(BundleError::Scan("preferences_version"));
        }
        let mut out = Self {
            schema: PREFERENCES_SCHEMA,
            ..Default::default()
        };
        if let Some(arr) = value
            .get("favoriteTools")
            .and_then(serde_json::Value::as_array)
        {
            out.favorite_tools = arr
                .iter()
                .filter_map(serde_json::Value::as_str)
                .filter(|s| is_safe_token(s))
                .map(str::to_string)
                .collect();
        }
        if let Some(map) = value
            .get("shortcuts")
            .and_then(serde_json::Value::as_object)
        {
            for (op, key) in map {
                if let (true, Some(k)) = (is_safe_token(op), key.as_str())
                    && is_safe_token(k)
                {
                    out.shortcuts.insert(op.clone(), k.to_string());
                }
            }
        }
        out.preferred_format = from_json_field(value.get("preferredFormat"), &["raw", "jpeg"]);
        out.theme = from_json_field(value.get("theme"), &["light", "dark", "system"]);
        out.export_format = from_json_field(value.get("exportFormat"), &["png", "jpeg", "tiff"]);
        out.export_size = from_json_field(value.get("exportSize"), &["original", "fit", "large"]);
        if let Some(map) = value.get("values").and_then(serde_json::Value::as_object) {
            for (key, item) in map {
                if crate::user_preferences::group_of_key(key).is_some()
                    && let Some(text) = item.as_str()
                {
                    out.values.insert(key.clone(), text.to_string());
                }
            }
        }
        Ok(out)
    }

    /// 把偏好应用到当前界面的键值投影；只覆盖本对象携带的字段。
    ///
    /// 从不写入服务启用、授权、Keychain 或路径字段——这些由目标机本机管理。
    pub fn apply_to(&self, current: &mut std::collections::BTreeMap<String, String>) {
        if !self.favorite_tools.is_empty() {
            current.insert("favoriteTools".to_string(), self.favorite_tools.join(","));
        }
        if !self.shortcuts.is_empty() {
            let pairs: Vec<String> = self
                .shortcuts
                .iter()
                .map(|(op, key)| format!("{op}={key}"))
                .collect();
            current.insert("shortcuts".to_string(), pairs.join(","));
        }
        for (name, value) in [
            ("preferredFormat", self.preferred_format.as_deref()),
            ("theme", self.theme.as_deref()),
            ("exportFormat", self.export_format.as_deref()),
            ("exportSize", self.export_size.as_deref()),
        ] {
            if let Some(v) = value {
                current.insert(name.to_string(), v.to_string());
            }
        }
        for (key, value) in &self.values {
            if crate::user_preferences::group_of_key(key).is_some() {
                current.insert(key.clone(), value.clone());
            }
        }
    }
}

fn from_json_field(value: Option<&serde_json::Value>, allowed: &[&str]) -> Option<String> {
    value
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| allowed.contains(&s.as_str()))
}

fn escape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn source(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn filters_machine_paths_and_service_config() {
        let prefs = from_source(&source(&[
            ("favoriteTools", "crop,light,../../../etc/passwd"),
            ("shortcuts", "crop=C,open=/Users/secret/photo.jpg"),
            ("theme", "dark"),
            ("serviceEnabled", "true"),
            ("apiKey", "sk-secret"),
            ("exportDir", "/Volumes/backup"),
            ("preferredFormat", "raw"),
        ]));
        assert_eq!(prefs.favorite_tools, vec!["crop", "light"]);
        assert_eq!(prefs.shortcuts.get("crop").map(String::as_str), Some("C"));
        assert!(!prefs.shortcuts.contains_key("open"));
        assert_eq!(prefs.theme.as_deref(), Some("dark"));
        assert_eq!(prefs.preferred_format.as_deref(), Some("raw"));
        // 服务与凭据字段根本不在结构里，序列化也不会出现。
        let json = prefs.to_json().unwrap();
        assert!(!json.contains("serviceEnabled"));
        assert!(!json.contains("apiKey"));
        assert!(!json.contains("exportDir"));
    }

    #[test]
    fn roundtrip_preserves_allowed_fields() {
        let prefs = from_source(&source(&[
            ("favoriteTools", "crop,curve"),
            ("shortcuts", "undo=Z,redo=Shift+Z"),
            ("theme", "light"),
            ("exportFormat", "tiff"),
            ("exportSize", "fit"),
        ]));
        let json = prefs.to_json().unwrap();
        let restored = MigratablePreferences::from_json(&json).unwrap();
        assert_eq!(restored, prefs);
    }

    #[test]
    fn rejects_unknown_version_without_defaulting() {
        let bad = "{\"schema\":99,\"theme\":\"dark\"}";
        assert_eq!(
            MigratablePreferences::from_json(bad).unwrap_err(),
            BundleError::Scan("preferences_version")
        );
    }

    #[test]
    fn apply_only_overwrites_carried_fields() {
        let prefs = MigratablePreferences {
            schema: PREFERENCES_SCHEMA,
            theme: Some("dark".to_string()),
            ..Default::default()
        };
        let mut current = source(&[("theme", "system"), ("apiKey", "local-secret")]);
        prefs.apply_to(&mut current);
        assert_eq!(current.get("theme").map(String::as_str), Some("dark"));
        assert_eq!(
            current.get("apiKey").map(String::as_str),
            Some("local-secret")
        );
        // 未携带的字段不写入。
        assert!(!current.contains_key("exportFormat"));
    }

    #[test]
    fn defaults_are_complete_and_stable() {
        let d = defaults();
        assert_eq!(d.preferred_format.as_deref(), Some("jpeg"));
        let json = d.to_json().unwrap();
        assert_eq!(MigratablePreferences::from_json(&json).unwrap(), d);
    }
}

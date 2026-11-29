use core::fmt;

/// 参数域。与 UI 分组、MCP 工具域保持一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Domain {
    Exposure,
    Color,
    Palette,
    Skin,
    Blemish,
    Eyes,
    Teeth,
    Geometry,
    Export,
}

impl Domain {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exposure => "exposure",
            Self::Color => "color",
            Self::Palette => "palette",
            Self::Skin => "skin",
            Self::Blemish => "blemish",
            Self::Eyes => "eyes",
            Self::Teeth => "teeth",
            Self::Geometry => "geometry",
            Self::Export => "export",
        }
    }
}

/// 参数键：`domain.key`，发布后不改名。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParamKey(String);

impl ParamKey {
    #[must_use]
    pub fn new(domain: Domain, key: &str) -> Self {
        Self(format!("{}.{key}", domain.as_str()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ParamKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 参数类型。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamType {
    F32,
    I32,
    Bool,
    Enum,
    Color,
    Text,
}

/// 参数值。序列化时保持稳定形态。
#[derive(Debug, Clone, PartialEq)]
pub enum ParamValue {
    F32(f32),
    I32(i32),
    Bool(bool),
    Enum(u8),
    Color([f32; 3]),
    Text(String),
}

impl ParamValue {
    #[must_use]
    pub const fn as_f32(&self) -> Option<f32> {
        match self {
            Self::F32(v) => Some(*v),
            _ => None,
        }
    }
}

/// 参数规格：GUI 控件与 MCP JSON Schema 都从这里生成。
#[derive(Debug, Clone)]
pub struct ParamSpec {
    pub key: ParamKey,
    pub ty: ParamType,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub default: ParamValue,
    pub unsupported: bool,
}

impl ParamSpec {
    #[must_use]
    pub fn f32(key: ParamKey, min: f32, max: f32, default: f32) -> Self {
        Self {
            key,
            ty: ParamType::F32,
            min: Some(min),
            max: Some(max),
            default: ParamValue::F32(default),
            unsupported: false,
        }
    }

    /// 把外部输入钳制到合法范围。
    #[must_use]
    pub fn clamp(&self, value: ParamValue) -> ParamValue {
        match (&self.ty, value) {
            (ParamType::F32, ParamValue::F32(v)) => {
                let lo = self.min.unwrap_or(f32::NEG_INFINITY);
                let hi = self.max.unwrap_or(f32::INFINITY);
                ParamValue::F32(v.clamp(lo, hi))
            }
            (_, other) => other,
        }
    }
}

/// 参数集合。按 key 有序，序列化稳定。
#[derive(Debug, Clone, Default)]
pub struct ParamSet {
    values: std::collections::BTreeMap<String, ParamValue>,
}

impl ParamSet {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, key: &ParamKey, value: ParamValue) {
        self.values.insert(key.as_str().to_owned(), value);
    }

    #[must_use]
    pub fn get(&self, key: &ParamKey) -> Option<&ParamValue> {
        self.values.get(key.as_str())
    }

    #[must_use]
    pub fn f32(&self, key: &ParamKey, fallback: f32) -> f32 {
        self.get(key)
            .and_then(ParamValue::as_f32)
            .unwrap_or(fallback)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &ParamValue)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v))
    }
}

#[cfg(test)]
mod tests {
    use super::{Domain, ParamKey, ParamSet, ParamSpec, ParamType, ParamValue};

    #[test]
    fn key_is_domain_prefixed() {
        let key = ParamKey::new(Domain::Skin, "smooth");
        assert_eq!(key.as_str(), "skin.smooth");
    }

    #[test]
    fn clamp_respects_range() {
        let spec = ParamSpec::f32(ParamKey::new(Domain::Exposure, "exposure"), -5.0, 5.0, 0.0);
        let clamped = spec.clamp(ParamValue::F32(9.0));
        assert_eq!(clamped, ParamValue::F32(5.0));
        assert_eq!(spec.ty, ParamType::F32);
    }

    #[test]
    fn set_and_get_roundtrip() {
        let key = ParamKey::new(Domain::Skin, "smooth");
        let mut set = ParamSet::new();
        set.set(&key, ParamValue::F32(0.5));
        assert_eq!(set.f32(&key, 0.0), 0.5);
    }
}

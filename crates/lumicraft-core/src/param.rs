use core::fmt;

use serde::{Deserialize, Serialize};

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

/// 参数值。序列化时保持稳定形态：带类型标签，`{"f32":0.5}` 与 `"0.5"` 不是一回事。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

/// 参数适用的源类型。core 只区分"普通图／RAW"，具体容器判定留在 `lumicraft-io`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// 已解码的位图源（JPEG／PNG）。
    Ordinary,
    /// 需显影的 RAW 源。
    Raw,
}

/// 参数单位。**写进规格表**才不会再出现"把滑杆值域当成内部单位"的老坑。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamUnit {
    /// 曝光值，1 EV = 一档。
    ExposureValue,
    /// 归一化偏移，值域 `[-1, +1]`，与设备原生量纲无关。
    NormalizedOffset,
}

impl ParamUnit {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExposureValue => "ev",
            Self::NormalizedOffset => "normalized",
        }
    }
}

/// 参数的源适用性。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applicability {
    /// 所有源都适用。
    AllSources,
    /// 只有 RAW 适用：普通图上提交**非默认值**必须报错，而不是被静默忽略。
    RawOnly,
}

/// 校验失败的五类原因。稳定错误码由 `lumicraft-io` 映射成四个对外分类，
/// 这里保留更细的区分是为了让诊断能说清"为什么"，而不是为了对外可见。
#[derive(Debug, Clone, PartialEq)]
pub enum ParamError {
    /// 不在规格表里的 key。
    UnknownKey(String),
    /// 值类型与规格不符（例如给 f32 参数塞了 I32）。
    TypeMismatch { key: String, expected: ParamType },
    /// NaN 或 ±inf。
    NotFinite { key: String },
    /// 有限但落在闭区间之外。
    OutOfRange {
        key: String,
        value: f32,
        min: f32,
        max: f32,
    },
    /// 源类型不适用（普通图提交 RAW 专用非默认值）。
    UnsupportedForSource { key: String, source: SourceKind },
}

impl core::fmt::Display for ParamError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            // 不带入参原文，避免把用户数据抄进日志
            Self::UnknownKey(_) => write!(f, "param.unknown_key"),
            Self::TypeMismatch { expected, .. } => {
                write!(f, "param.invalid_value (expected:{expected:?})")
            }
            Self::NotFinite { .. } => write!(f, "param.invalid_value (not_finite)"),
            Self::OutOfRange { .. } => write!(f, "param.out_of_range"),
            Self::UnsupportedForSource { .. } => write!(f, "param.unsupported_for_source"),
        }
    }
}

impl std::error::Error for ParamError {}

/// 参数规格：GUI 控件与 MCP JSON Schema 都从这里生成。
#[derive(Debug, Clone)]
pub struct ParamSpec {
    pub key: ParamKey,
    pub ty: ParamType,
    pub unit: ParamUnit,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub applies_to: Applicability,
}

impl ParamSpec {
    #[must_use]
    pub const fn f32(
        key: ParamKey,
        unit: ParamUnit,
        min: f32,
        max: f32,
        default: f32,
        applies_to: Applicability,
    ) -> Self {
        Self {
            key,
            ty: ParamType::F32,
            unit,
            min,
            max,
            default,
            applies_to,
        }
    }

    /// 校验单个取值。**越界与非有限一律报错，不钳制**——把 9.0 悄悄变成 5.0 会让
    /// "用户请求了什么"这件事从审计里消失（选型 §3）。
    ///
    /// # Errors
    ///
    /// 见 [`ParamError`] 的五类。
    pub fn validate(&self, value: &ParamValue, source: SourceKind) -> Result<f32, ParamError> {
        let key = self.key.as_str().to_owned();
        let ParamValue::F32(v) = value else {
            return Err(ParamError::TypeMismatch {
                key,
                expected: self.ty,
            });
        };
        if !v.is_finite() {
            return Err(ParamError::NotFinite { key });
        }
        // 精确比较是有意的：滑杆没动过就是规格默认值本身（0.0），
        // 掺容差会把"请求了一个极小偏移"也算成未动过，反而丢掉了用户的真实意图。
        #[allow(clippy::float_cmp, reason = "默认值命中判定要求逐位相等")]
        if self.applies_to == Applicability::RawOnly
            && source == SourceKind::Ordinary
            && *v != self.default
        {
            return Err(ParamError::UnsupportedForSource { key, source });
        }
        // 区间判定放在源适用性之后：普通图提交的 RAW 专用值应报"不适用"而不是"越界"
        if *v < self.min || *v > self.max {
            return Err(ParamError::OutOfRange {
                key,
                value: *v,
                min: self.min,
                max: self.max,
            });
        }
        Ok(*v)
    }
}

/// C03 冻结的稳定 key，顺序即对外呈现顺序。改名要走 `engine_version` 迁移（D3）。
pub const C03_KEYS: [&str; 3] = ["exposure.ev", "color.temperature", "color.tint"];

/// C03 冻结的三个稳定 key（选型 §3）。
///
/// 发布后 **key 不改名**；语义变化走 `engine_version` 迁移，而不是新增别名或悄悄改值域。
/// 表里只有这三项：其余参数属于后续 Change，不能提前出现在校验表里让 UI"顺手"接上。
pub fn c03_specs() -> &'static [ParamSpec] {
    static SPECS: std::sync::OnceLock<Vec<ParamSpec>> = std::sync::OnceLock::new();
    SPECS.get_or_init(|| {
        vec![
            ParamSpec::f32(
                ParamKey::new(Domain::Exposure, "ev"),
                ParamUnit::ExposureValue,
                -5.0,
                5.0,
                0.0,
                Applicability::AllSources,
            ),
            ParamSpec::f32(
                ParamKey::new(Domain::Color, "temperature"),
                ParamUnit::NormalizedOffset,
                -1.0,
                1.0,
                0.0,
                Applicability::RawOnly,
            ),
            ParamSpec::f32(
                ParamKey::new(Domain::Color, "tint"),
                ParamUnit::NormalizedOffset,
                -1.0,
                1.0,
                0.0,
                Applicability::RawOnly,
            ),
        ]
    })
}

/// 按 key 取规格。
#[must_use]
pub fn spec_for(key: &ParamKey) -> Option<&'static ParamSpec> {
    c03_specs().iter().find(|s| s.key == *key)
}

/// 按稳定 key 文本取规格。
#[must_use]
pub fn spec_for_str(key: &str) -> Option<&'static ParamSpec> {
    c03_specs().iter().find(|s| s.key.as_str() == key)
}

/// 参数集合。按 key 有序，序列化稳定（`BTreeMap` 的迭代序就是存档序）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ParamSet {
    values: std::collections::BTreeMap<String, ParamValue>,
}

impl ParamSet {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// **唯一写入入口**：只接受通过 [`c03_specs`] 校验的值。
    ///
    /// 不提供绕过校验的 setter——"桌面／MCP／CLI 共用引擎"要求校验只能在共享层发生一次，
    /// 任何一条调用路径都不该有能力塞进一个非法值（任务 3.3、V08）。
    ///
    /// # Errors
    ///
    /// 见 [`ParamError`]。失败时集合保持不变。
    pub fn insert(
        &mut self,
        key: &ParamKey,
        value: ParamValue,
        source: SourceKind,
    ) -> Result<(), ParamError> {
        let spec = spec_for(key).ok_or_else(|| ParamError::UnknownKey(key.as_str().to_owned()))?;
        spec.validate(&value, source)?;
        self.values.insert(key.as_str().to_owned(), value);
        Ok(())
    }

    /// 只给单测用的后门：塞进一个**校验表之外**的值，用来覆盖迁移期旧快照带着
    /// 已下线 key 的分支。生产路径必须走 [`Self::insert`]，本函数不带 `#[must_use]`
    /// 也不对外可见。
    #[cfg(test)]
    pub(crate) fn insert_unchecked(&mut self, key: &ParamKey, value: ParamValue) {
        self.values.insert(key.as_str().to_owned(), value);
    }

    #[must_use]
    pub fn get(&self, key: &ParamKey) -> Option<&ParamValue> {
        self.values.get(key.as_str())
    }

    /// 读取 f32 参数；未设置时返回该 key 的规格默认值。
    #[must_use]
    pub fn f32(&self, key: &ParamKey) -> f32 {
        self.get(key)
            .and_then(ParamValue::as_f32)
            .unwrap_or_else(|| spec_for(key).map_or(0.0, |s| s.default))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &ParamValue)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// 批量移除：用于把"写回规格默认值"归一成"没动过"。未知 key 静默跳过。
    pub fn remove_many(&mut self, keys: &[String]) {
        for key in keys {
            self.values.remove(key.as_str());
        }
    }

    /// 该 key 是否已被用户显式写过（存档里出现即视为写过）。
    #[must_use]
    pub fn contains(&self, key: &ParamKey) -> bool {
        self.values.contains_key(key.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Applicability, C03_KEYS, Domain, ParamError, ParamKey, ParamSet, ParamType, ParamUnit,
        ParamValue, SourceKind, c03_specs, spec_for, spec_for_str,
    };

    fn ev() -> ParamKey {
        ParamKey::new(Domain::Exposure, "ev")
    }

    fn temperature() -> ParamKey {
        ParamKey::new(Domain::Color, "temperature")
    }

    fn tint() -> ParamKey {
        ParamKey::new(Domain::Color, "tint")
    }

    #[test]
    fn keys_are_frozen_and_unique() {
        // 发布后不改名（D3）：这三个字符串一旦进了存档就永久有效
        let keys: Vec<&str> = c03_specs().iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, C03_KEYS.to_vec(), "稳定 key 集合或顺序发生变化");
        assert_eq!(ev().as_str(), "exposure.ev");
        assert_eq!(temperature().as_str(), "color.temperature");
        assert_eq!(tint().as_str(), "color.tint");
        assert_eq!(
            keys.len(),
            keys.iter().collect::<std::collections::HashSet<_>>().len()
        );
    }

    #[test]
    fn unit_range_default_and_applicability_are_recorded() {
        let exposure = spec_for(&ev()).unwrap();
        assert_eq!(exposure.unit, ParamUnit::ExposureValue);
        assert_eq!(exposure.unit.as_str(), "ev");
        assert_eq!(
            (exposure.min, exposure.max, exposure.default),
            (-5.0, 5.0, 0.0)
        );
        assert_eq!(exposure.applies_to, Applicability::AllSources);
        assert_eq!(exposure.ty, ParamType::F32);

        for key in [temperature(), tint()] {
            let s = spec_for(&key).unwrap();
            assert_eq!(s.unit, ParamUnit::NormalizedOffset);
            assert_eq!((s.min, s.max, s.default), (-1.0, 1.0, 0.0));
            assert_eq!(s.applies_to, Applicability::RawOnly);
        }
        assert!(
            spec_for_str("skin.smooth").is_none(),
            "后续切片的参数不得提前进表"
        );
    }

    #[test]
    fn non_finite_values_are_rejected() {
        let raw = SourceKind::Raw;
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let e = spec_for(&ev())
                .unwrap()
                .validate(&ParamValue::F32(v), raw)
                .unwrap_err();
            assert!(matches!(e, ParamError::NotFinite { .. }), "{v} 实际 {e:?}");
        }
    }

    #[test]
    fn out_of_range_errors_instead_of_clamping() {
        // 曾经的 `clamp` 会把 9.0 变成 5.0：用户请求越界必须显式失败，
        // 不能让"请求了什么"从审计里消失
        let s = spec_for(&ev()).unwrap();
        for v in [9.0f32, -9.0, 5.000_1, -5.000_1] {
            let e = s
                .validate(&ParamValue::F32(v), SourceKind::Raw)
                .unwrap_err();
            match e {
                ParamError::OutOfRange {
                    value, min, max, ..
                } => {
                    assert_eq!(value, v);
                    assert_eq!((min, max), (-5.0, 5.0));
                }
                other => panic!("{v} 实际 {other:?}"),
            }
        }
        // 闭区间端点合法
        assert_eq!(s.validate(&ParamValue::F32(5.0), SourceKind::Raw), Ok(5.0));
        assert_eq!(
            s.validate(&ParamValue::F32(-5.0), SourceKind::Raw),
            Ok(-5.0)
        );
        let t = spec_for(&temperature()).unwrap();
        assert_eq!(
            t.validate(&ParamValue::F32(-1.0), SourceKind::Raw),
            Ok(-1.0)
        );
        assert_eq!(t.validate(&ParamValue::F32(1.0), SourceKind::Raw), Ok(1.0));
    }

    #[test]
    fn wrong_type_is_rejected_not_coerced() {
        let raw = SourceKind::Raw;
        for value in [
            ParamValue::I32(1),
            ParamValue::Bool(true),
            ParamValue::Enum(2),
            ParamValue::Color([0.0, 0.0, 0.0]),
            ParamValue::Text("0.5".into()),
        ] {
            let e = spec_for(&ev()).unwrap().validate(&value, raw).unwrap_err();
            match e {
                ParamError::TypeMismatch { expected, .. } => assert_eq!(expected, ParamType::F32),
                other => panic!("{value:?} 实际 {other:?}"),
            }
        }
    }

    #[test]
    fn ordinary_source_rejects_raw_only_values_but_tolerates_defaults() {
        // UI 常把整个面板一起提交：未动的 0 值不该报错，动了才报
        let t = spec_for(&temperature()).unwrap();
        assert_eq!(
            t.validate(&ParamValue::F32(0.0), SourceKind::Ordinary),
            Ok(0.0)
        );
        for v in [0.2f32, -0.2, 1.0, -1.0] {
            let e = t
                .validate(&ParamValue::F32(v), SourceKind::Ordinary)
                .unwrap_err();
            assert!(
                matches!(e, ParamError::UnsupportedForSource { .. }),
                "{v} 实际 {e:?}"
            );
        }
        // 越界判定排在源适用性之后：普通图的 RAW 专用值先报"不适用"
        assert!(matches!(
            t.validate(&ParamValue::F32(4.0), SourceKind::Ordinary)
                .unwrap_err(),
            ParamError::UnsupportedForSource { .. }
        ));
        // 曝光在两类源上都合法
        assert_eq!(
            spec_for(&ev())
                .unwrap()
                .validate(&ParamValue::F32(2.0), SourceKind::Ordinary),
            Ok(2.0)
        );
    }

    #[test]
    fn insert_is_the_only_writer_and_leaves_set_untouched_on_failure() {
        let mut set = ParamSet::new();
        set.insert(&ev(), ParamValue::F32(1.5), SourceKind::Raw)
            .unwrap();
        assert_eq!(set.f32(&ev()), 1.5);

        // 未知 key
        let bogus = ParamKey::new(Domain::Skin, "smooth");
        let e = set
            .insert(&bogus, ParamValue::F32(0.5), SourceKind::Raw)
            .unwrap_err();
        assert!(matches!(e, ParamError::UnknownKey(_)), "{e:?}");
        // 越界
        assert!(
            set.insert(&ev(), ParamValue::F32(99.0), SourceKind::Raw)
                .is_err()
        );
        // 普通图提交 RAW 专用值
        assert!(
            set.insert(&tint(), ParamValue::F32(0.7), SourceKind::Ordinary)
                .is_err()
        );
        // 三次失败都没有改动已生效的值，也没有留下半个键
        assert_eq!(set.f32(&ev()), 1.5);
        assert_eq!(set.iter().count(), 1, "失败的写入不得留下任何键");
        assert!(set.get(&tint()).is_none());
    }

    #[test]
    fn unset_reads_the_spec_default() {
        let set = ParamSet::new();
        assert!(set.is_empty());
        assert_eq!(set.f32(&ev()), 0.0);
        assert_eq!(set.f32(&temperature()), 0.0);
        // 表外 key 没有默认值可依据：给 0.0 而不是 panic
        assert_eq!(set.f32(&ParamKey::new(Domain::Skin, "smooth")), 0.0);
    }

    #[test]
    fn display_carries_no_user_data() {
        // Display 会被直接写进日志：不得抄出参数值或 key 原文之外的内容
        let e = spec_for(&ev())
            .unwrap()
            .validate(&ParamValue::F32(9.0), SourceKind::Raw)
            .unwrap_err();
        assert_eq!(e.to_string(), "param.out_of_range");
        assert!(!e.to_string().contains('9'));
    }
}

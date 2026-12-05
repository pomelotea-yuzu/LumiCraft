//! C10 的按项补丁契约：同步与预设共用的唯一一套参数投影／应用规则（D1）。
//!
//! 三条边界：
//! 1. 只投影 [`C05_KEYS`] 的**已确认**全局参数；表外 key、局部、构图、曲线、
//!    颜色混合与画质两轴都不进入补丁。
//! 2. 「勾选且源值为默认」编码为 [`PatchValue::UseDefault`]，与「未勾选」不同：
//!    前者在目标上复位，后者保持目标原值。
//! 3. 补丁信封有独立版本，不提升 `EditDocument` 或成像引擎版本；应用后按目标
//!    源类型与有效尺寸归一化，内容身份相同的写入直接判为无变化。

use std::collections::BTreeMap;

use lumicraft_core::{C05_KEYS, DocumentError, EditDocument, ParamValue, SourceKind, spec_for_str};
use serde::{Deserialize, Serialize};

/// 补丁信封版本。冻结 C05 十四项 key 与值语义；语义变化必须换号。
pub const PATCH_FORMAT_VERSION: u32 = 1;

/// 单项的两种意图。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchValue {
    /// 用显式值覆盖目标。值按 C05 规格校验，不按 UI 步长取整。
    Set(ParamValue),
    /// 复位到规格默认值（不是「不勾选」）。
    UseDefault,
}

/// 已冻结的参数补丁。条目按 key 排序，不含路径、身份、目标或修订。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentPatch {
    pub format_version: u32,
    pub entries: BTreeMap<String, PatchValue>,
}

/// 应用结果。`changed` 用归一化后的内容身份判定，不用 UI 步长或修订号。
#[derive(Debug, Clone, PartialEq)]
pub struct ApplyOutcome {
    pub document: EditDocument,
    pub changed: bool,
}

/// 补丁层的拒绝原因。稳定码不携带用户数值。
#[derive(Debug, Clone, PartialEq)]
pub enum PatchError {
    /// 空项集合：不是一次有效的按项操作。
    EmptySelection,
    /// 同一 key 重复提交。
    DuplicateKey,
    /// key 不在 C05 白名单。
    UnknownKey,
    /// 补丁信封版本不认识。
    UnsupportedVersion(u32),
    /// 值类型、非有限或越界；不带 key 之外的细节。
    InvalidValue { key: String },
    /// 应用后的文档不合法。
    Document(DocumentError),
}

impl PatchError {
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::EmptySelection => "service.patch.empty",
            Self::DuplicateKey => "service.patch.duplicate",
            Self::UnknownKey => "service.patch.unknown_key",
            Self::UnsupportedVersion(_) => "service.patch.unsupported_version",
            Self::InvalidValue { .. } => "service.patch.invalid_value",
            Self::Document(_) => "service.patch.document",
        }
    }
}

impl core::fmt::Display for PatchError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.stable_code())
    }
}

impl std::error::Error for PatchError {}

/// 校验并冻结用户勾选的 key：去重、保持 C05 的呈现顺序。
///
/// # Errors
///
/// 空集合、表外 key 或同一 key 重复。
pub fn select_keys(keys: &[String]) -> Result<Vec<&'static str>, PatchError> {
    if keys.is_empty() {
        return Err(PatchError::EmptySelection);
    }
    let mut selected = Vec::with_capacity(keys.len());
    for key in keys {
        let spec = C05_KEYS
            .iter()
            .find(|candidate| **candidate == key.as_str())
            .ok_or(PatchError::UnknownKey)?;
        if selected.contains(spec) {
            return Err(PatchError::DuplicateKey);
        }
        selected.push(*spec);
    }
    Ok(selected)
}

/// 从一份**已确认**文档按所选 key 构造补丁。
///
/// 缺项（规格默认）也必须落一条 [`PatchValue::UseDefault`]：勾选复位本身就是操作。
///
/// # Panics
///
/// `keys` 必须先经 [`select_keys`] 校验；直接传入表外 key 时注册表查找断言失败。
#[must_use]
pub fn capture(confirmed: &EditDocument, keys: &[&str]) -> AdjustmentPatch {
    let mut entries = BTreeMap::new();
    for key in keys {
        let value = confirmed
            .global
            .get(&spec_for_str(key).expect("C05 key 已注册").key)
            .cloned()
            .map_or(PatchValue::UseDefault, PatchValue::Set);
        entries.insert((*key).to_string(), value);
    }
    AdjustmentPatch {
        format_version: PATCH_FORMAT_VERSION,
        entries,
    }
}

/// 校验一个来自 IPC 或存档的补丁信封：版本、key 白名单、类型与数值范围。
///
/// 这里只校验值本身；源类型适用性在 [`apply`] 按目标实际 `SourceKind` 再判一次。
///
/// # Errors
///
/// 版本不支持、空集合、表外 key、非法值。
pub fn validate(patch: &AdjustmentPatch) -> Result<(), PatchError> {
    if patch.format_version != PATCH_FORMAT_VERSION {
        return Err(PatchError::UnsupportedVersion(patch.format_version));
    }
    if patch.entries.is_empty() {
        return Err(PatchError::EmptySelection);
    }
    for (key, value) in &patch.entries {
        let spec = C05_KEYS
            .iter()
            .find(|candidate| **candidate == key.as_str())
            .and_then(|key| spec_for_str(key))
            .ok_or(PatchError::UnknownKey)?;
        if let PatchValue::Set(raw) = value {
            // 用 Ordinary 只做结构性校验（范围／类型／非有限）；C05 十四项本身
            // 对普通图与 RAW 都适用，源适用性仍在 apply 处按目标复核。
            spec.validate(raw, SourceKind::Ordinary)
                .map_err(|_| PatchError::InvalidValue { key: key.clone() })?;
        }
    }
    Ok(())
}

/// 把补丁应用到目标已有编辑，只改补丁内的全局项。
///
/// 基线与合并结果都按目标有效尺寸归一化后才比较内容身份，因此旧档迁读后的
/// 等价值不会被误判成变化。
///
/// # Errors
///
/// 信封非法、值对目标源不适用，或合并后的文档不合法。
pub fn apply(
    target: &EditDocument,
    patch: &AdjustmentPatch,
    kind: SourceKind,
    extent: (u32, u32),
) -> Result<ApplyOutcome, PatchError> {
    validate(patch)?;
    let before = target.clone().normalized(extent);
    let mut after = target.clone();
    for (key, value) in &patch.entries {
        let spec = spec_for_str(key).ok_or(PatchError::UnknownKey)?;
        let raw = match value {
            PatchValue::Set(raw) => raw.clone(),
            PatchValue::UseDefault => ParamValue::F32(spec.default),
        };
        after
            .global
            .insert(&spec.key, raw, kind)
            .map_err(|_| PatchError::InvalidValue { key: key.clone() })?;
    }
    let after = after.normalized(extent);
    after.validate(extent, kind).map_err(PatchError::Document)?;
    Ok(ApplyOutcome {
        changed: before.content_key() != after.content_key(),
        document: after,
    })
}

/// 补丁的紧凑持久化文本。
///
/// # Errors
///
/// 序列化器失败（本类型不含不可序列化字段）。
pub fn to_json(patch: &AdjustmentPatch) -> Result<String, PatchError> {
    serde_json::to_string(patch).map_err(|_| PatchError::InvalidValue {
        key: "encode".to_string(),
    })
}

/// 从持久化文本读回并校验。未知字段或坏 JSON 一律拒绝，不做尽力而为。
///
/// # Errors
///
/// 见 [`validate`]。
pub fn from_json(text: &str) -> Result<AdjustmentPatch, PatchError> {
    let patch: AdjustmentPatch =
        serde_json::from_str(text).map_err(|_| PatchError::InvalidValue {
            key: "decode".to_string(),
        })?;
    validate(&patch)?;
    Ok(patch)
}

/// 给项选择器的一行：key、中文标签由桌面壳按既有基础面板提供；这里只给已确认值。
#[must_use]
pub fn confirmed_value(confirmed: &EditDocument, key: &str) -> Option<ParamValue> {
    let spec = spec_for_str(key)?;
    confirmed.global.get(&spec.key).cloned()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use lumicraft_core::{Domain, ParamKey};

    fn doc(values: &[(&str, f32)]) -> EditDocument {
        let mut doc = EditDocument::baseline();
        for (key, value) in values {
            let spec = spec_for_str(key).unwrap();
            doc.global
                .insert(&spec.key, ParamValue::F32(*value), SourceKind::Ordinary)
                .unwrap();
        }
        doc
    }

    fn key_value(key: &str, value: f32) -> (String, PatchValue) {
        (key.to_string(), PatchValue::Set(ParamValue::F32(value)))
    }

    #[test]
    fn selected_default_resets_but_unselected_target_stays() {
        let source = doc(&[("tone.contrast", 0.4)]);
        let keys =
            select_keys(&["tone.contrast".to_string(), "color.vibrance".to_string()]).unwrap();
        let patch = capture(&source, &keys);
        assert_eq!(
            patch.entries["tone.contrast"],
            PatchValue::Set(ParamValue::F32(0.4))
        );
        assert_eq!(patch.entries["color.vibrance"], PatchValue::UseDefault);

        let target = doc(&[
            ("tone.contrast", -0.2),
            ("color.vibrance", 0.6),
            ("exposure.ev", 0.3),
        ]);
        let outcome = apply(&target, &patch, SourceKind::Ordinary, (100, 100)).unwrap();
        assert!(outcome.changed);
        assert_eq!(
            outcome
                .document
                .global
                .get(&ParamKey::new(Domain::Tone, "contrast")),
            Some(&ParamValue::F32(0.4))
        );
        // 勾选但源为默认 ⇒ 目标被复位；未勾选曝光保持原值。
        assert!(
            !outcome
                .document
                .global
                .contains(&ParamKey::new(Domain::Color, "vibrance"))
        );
        assert_eq!(
            outcome
                .document
                .global
                .get(&ParamKey::new(Domain::Exposure, "ev")),
            Some(&ParamValue::F32(0.3))
        );
    }

    #[test]
    fn equivalent_values_do_not_count_as_change() {
        // 规格默认值显式写入后归一化应当与缺席同身份。
        let patch = AdjustmentPatch {
            format_version: PATCH_FORMAT_VERSION,
            entries: [key_value("tone.contrast", 0.0)].into(),
        };
        let target = doc(&[("tone.contrast", 0.0)]);
        let outcome = apply(&target, &patch, SourceKind::Ordinary, (100, 100)).unwrap();
        assert!(!outcome.changed);
        assert!(outcome.document.global.is_empty());
    }

    #[test]
    fn invalid_envelopes_are_rejected_before_any_application() {
        let target = doc(&[("tone.contrast", 0.2)]);
        let cases = [
            AdjustmentPatch {
                format_version: 2,
                entries: [key_value("tone.contrast", 0.5)].into(),
            },
            AdjustmentPatch {
                format_version: PATCH_FORMAT_VERSION,
                entries: BTreeMap::new(),
            },
            AdjustmentPatch {
                format_version: PATCH_FORMAT_VERSION,
                entries: [key_value("detail.sharpen", 0.5)].into(),
            },
            AdjustmentPatch {
                format_version: PATCH_FORMAT_VERSION,
                entries: [key_value("tone.contrast", 9.0)].into(),
            },
            AdjustmentPatch {
                format_version: PATCH_FORMAT_VERSION,
                entries: [(
                    "tone.contrast".to_string(),
                    PatchValue::Set(ParamValue::I32(1)),
                )]
                .into(),
            },
        ];
        for case in cases {
            assert!(apply(&target, &case, SourceKind::Ordinary, (100, 100)).is_err());
        }
        assert!(select_keys(&[]).is_err());
        let mut repeated = vec!["tone.contrast".to_string(), "tone.contrast".to_string()];
        assert!(select_keys(&repeated).is_err());
        repeated.pop();
        repeated.push("color.mix.red".to_string());
        assert!(select_keys(&repeated).is_err());
    }

    #[test]
    fn patch_json_roundtrip_keeps_explicit_default_intent() {
        let patch = AdjustmentPatch {
            format_version: PATCH_FORMAT_VERSION,
            entries: [
                key_value("exposure.ev", 0.5),
                ("color.vibrance".to_string(), PatchValue::UseDefault),
            ]
            .into(),
        };
        let text = to_json(&patch).unwrap();
        let back = from_json(&text).unwrap();
        assert_eq!(back, patch);
        assert!(from_json(r#"{"format_version":1,"entries":{}}"#).is_err());
    }
}

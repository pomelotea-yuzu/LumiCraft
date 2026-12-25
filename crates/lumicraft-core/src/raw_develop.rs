//! V3-04 · RAW 显影段：本版初值与相对初值的手动覆盖。
//!
//! 一段只描述"这一版的 RAW 从哪里起步、用户改了什么"，不做解码、不碰 Apple 框架。
//! 逐片初值（解码器标识、系统基础恢复/降噪/锐化的实际值、白平衡依据）随文件而来，
//! 由服务在建立版本时写入 [`RawBaseline`]；用户改动放进 [`RawOverrides`] 与 [`LensManuals`]，
//! 缺省表示继承初值，显式的关闭或零值有效。有效值由 [`RawDevelopSegment::effective`] 一次算好，
//! 供计划与后端共用。
//!
//! 普通图不得带本段（由 [`EditDocument::validate`](crate::EditDocument::validate) 拒绝）。
//! 段版本未知时先校验后归一，不"尽力解释"。

use serde::{Deserialize, Serialize};

use crate::plan::digest;

/// V3-04 写出的存档 schema：带合法 `raw_develop` 段时写 v14。
pub const RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION: u32 = 14;
/// V3-04 的存档引擎标签。只标文档含 RAW 显影段；成像语义仍由段内容的版本决定。
pub const RAW_DEVELOP_ENGINE_VERSION: &str = "0.15.0";
/// 段内版本：未知版本即使全默认也拒绝（先校验后归一）。
pub const RAW_DEVELOP_SEGMENT_VERSION: u32 = 1;
/// 显影参数映射版本：基础恢复/降噪/锐化与镜头校正的键与比例。语义变化要 bump。
pub const RAW_DEVELOP_MAPPING_VERSION: &str = "1";
/// 强度上限（整数百分比 0–100）。
pub const RAW_STRENGTH_MAX: u8 = 100;

/// 白平衡依据。拍摄值来自可核验的原片记录，估算值来自解码器默认或 EXIF 自动标志。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhiteBalanceBasis {
    /// 有可核验的拍摄白点/中性色度记录并被采用。
    AsShot,
    /// 缺记录、来源不明或只有解码器默认/自动标志。
    Estimated,
}

/// 镜头项的处理来源。只有"可独立"的分通道数据才允许自动应用横向色差。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LensCorrectionState {
    /// 无可靠镜头数据，四项都需要手动或不可用。
    NoData,
    /// 系统把畸变/色差联动处理，不能只开其中一项。
    SystemLinked,
    /// 原片已处理或解码器强制处理，不重复叠加。
    AlreadyApplied,
    /// 有可独立读取的通道位移数据。
    Independent,
    /// V4-12：能力或处理状态无法核实（证据不足时不臆断独立/联动/已处理）。
    Unknown,
}

impl LensCorrectionState {
    /// 稳定诊断串（与存档/身份规范一致，小写下划线）。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoData => "no_data",
            Self::SystemLinked => "system_linked",
            Self::AlreadyApplied => "already_applied",
            Self::Independent => "independent",
            Self::Unknown => "unknown",
        }
    }
}

/// 解码器实际生效的基础显影值。逐片不同，建立版本时从后端回读写入。
///
/// `neutral_temperature`/`neutral_tint` 是滤镜刚建好时的原生中性基准，不是 UI 数字；
/// 用户色温/色调偏移仍走全局 `color.temperature`/`color.tint`，以这里为原点换算。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawBaseline {
    pub version: u32,
    /// 实际解码器标识（UTI + decoderVersion 的稳定合成串）。
    pub decoder_id: String,
    /// 白平衡依据。
    pub wb_basis: WhiteBalanceBasis,
    /// 中性基准温度（K，有限且 > 0）。
    pub neutral_temperature: f32,
    /// 中性基准色调（滤镜原生单位，有限）。
    pub neutral_tint: f32,
    /// 系统基础高光恢复是否默认开启。
    pub highlight_recovery: bool,
    /// 系统基础亮度降噪初值（0–100）。
    pub luminance_denoise: u8,
    /// 系统基础彩色降噪初值（0–100）。
    pub color_denoise: u8,
    /// 系统基础锐化初值（0–100）。
    pub sharpen: u8,
    /// 初始镜头处理来源。
    pub lens_state: LensCorrectionState,
}

/// 用户对基础显影项（恢复/降噪/锐化）的手动覆盖。
/// `None` = 继承本版初值；`Some` 即使是初值也保留为显式编辑，归一后再移除等值项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RawOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight_recovery: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub luminance_denoise: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_denoise: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen: Option<u8>,
}

/// 镜头与暗角/紫边手动项。初值恒为关/零，所以这里直接是覆盖。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct LensManuals {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distortion_correction: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lateral_ca: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vignette: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defringe: Option<u8>,
}

/// 文档里的 RAW 显影段。版本独立于持久 schema。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawDevelopSegment {
    pub version: u32,
    /// 本版初值（建立版本时锁定，之后不随系统默认值漂移）。
    pub baseline: RawBaseline,
    /// 基础恢复/降噪/锐化的手动覆盖。
    pub overrides: RawOverrides,
    /// 镜头/暗角/紫边的手动项。
    pub lens: LensManuals,
}

/// 一次算好的有效显影值，供计划、缓存键与后端共用，避免各处重复"覆盖或初值"。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEffective {
    pub decoder_id: String,
    pub lens_state: LensCorrectionState,
    pub highlight_recovery: bool,
    pub luminance_denoise: u8,
    pub color_denoise: u8,
    pub sharpen: u8,
    pub distortion_correction: bool,
    pub lateral_ca: bool,
    pub vignette: u8,
    pub defringe: u8,
}

/// 段错误，只作稳定诊断码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawDevelopError {
    UnsupportedVersion(u32),
    EmptyDecoder,
    NonFiniteNeutral,
    StrengthOutOfRange,
}

impl core::fmt::Display for RawDevelopError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedVersion(v) => write!(f, "raw_develop.version ({v})"),
            Self::EmptyDecoder => f.write_str("raw_develop.decoder"),
            Self::NonFiniteNeutral => f.write_str("raw_develop.neutral"),
            Self::StrengthOutOfRange => f.write_str("raw_develop.strength"),
        }
    }
}

impl std::error::Error for RawDevelopError {}

impl RawDevelopSegment {
    /// 从"解码器能力/初值"建立一段新片起点。参数都是基础值，便于 I/O 层映射后传入，
    /// 不在 core 依赖 Apple 或任何平台类型。镜头项初值按状态给默认值。
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn baseline_for(
        decoder_id: impl Into<String>,
        wb_basis: WhiteBalanceBasis,
        neutral_temperature: f32,
        neutral_tint: f32,
        highlight_recovery: bool,
        luminance_denoise: u8,
        color_denoise: u8,
        sharpen: u8,
        lens_state: LensCorrectionState,
    ) -> Self {
        Self {
            version: RAW_DEVELOP_SEGMENT_VERSION,
            baseline: RawBaseline {
                version: RAW_DEVELOP_SEGMENT_VERSION,
                decoder_id: decoder_id.into(),
                wb_basis,
                neutral_temperature,
                neutral_tint,
                highlight_recovery,
                luminance_denoise,
                color_denoise,
                sharpen,
                lens_state,
            },
            overrides: RawOverrides::default(),
            lens: LensManuals::default(),
        }
    }

    /// 横向色差在独立数据下的继承默认：开；其余镜头项默认关/零。
    #[must_use]
    pub const fn inherited_lateral_ca(baseline: &RawBaseline) -> bool {
        matches!(baseline.lens_state, LensCorrectionState::Independent)
    }

    /// 一次算好全部有效值。
    #[must_use]
    pub fn effective(&self) -> RawEffective {
        let b = &self.baseline;
        let o = &self.overrides;
        let l = &self.lens;
        RawEffective {
            decoder_id: b.decoder_id.clone(),
            lens_state: b.lens_state,
            highlight_recovery: o.highlight_recovery.unwrap_or(b.highlight_recovery),
            luminance_denoise: o.luminance_denoise.unwrap_or(b.luminance_denoise),
            color_denoise: o.color_denoise.unwrap_or(b.color_denoise),
            sharpen: o.sharpen.unwrap_or(b.sharpen),
            distortion_correction: l.distortion_correction.unwrap_or(false),
            lateral_ca: l.lateral_ca.unwrap_or(Self::inherited_lateral_ca(b)),
            vignette: l.vignette.unwrap_or(0),
            defringe: l.defringe.unwrap_or(0),
        }
    }

    /// 是否等价于"基础显影未手调"（镜头项也全在继承默认上）。
    #[must_use]
    pub fn is_untouched(&self) -> bool {
        self.overrides == RawOverrides::default() && self.lens == LensManuals::default()
    }

    #[must_use]
    pub const fn version_supported(version: u32) -> bool {
        version == RAW_DEVELOP_SEGMENT_VERSION
    }

    /// 先校验后归一：拒绝未知版本/越界值；再把等于继承默认的覆盖移除，避免假修订。
    ///
    /// # Errors
    ///
    /// 段版本未知、解码器标识为空、中性基准非有限/非正、或任一强度超出 0–100 时返回对应错误。
    pub fn validate(&self) -> Result<(), RawDevelopError> {
        if !Self::version_supported(self.version) {
            return Err(RawDevelopError::UnsupportedVersion(self.version));
        }
        if self.baseline.decoder_id.is_empty() {
            return Err(RawDevelopError::EmptyDecoder);
        }
        if !self.baseline.neutral_temperature.is_finite()
            || self.baseline.neutral_temperature <= 0.0
            || !self.baseline.neutral_tint.is_finite()
        {
            return Err(RawDevelopError::NonFiniteNeutral);
        }
        for value in [
            self.baseline.luminance_denoise,
            self.baseline.color_denoise,
            self.baseline.sharpen,
        ] {
            if value > RAW_STRENGTH_MAX {
                return Err(RawDevelopError::StrengthOutOfRange);
            }
        }
        for value in [
            self.overrides.luminance_denoise,
            self.overrides.color_denoise,
            self.overrides.sharpen,
            self.lens.vignette,
            self.lens.defringe,
        ]
        .into_iter()
        .flatten()
        {
            if value > RAW_STRENGTH_MAX {
                return Err(RawDevelopError::StrengthOutOfRange);
            }
        }
        Ok(())
    }

    /// 把等于继承默认的覆盖移除。调用前须先 [`Self::validate`]。
    #[must_use]
    pub fn normalized(mut self) -> Self {
        let b = &self.baseline;
        if self.overrides.highlight_recovery == Some(b.highlight_recovery) {
            self.overrides.highlight_recovery = None;
        }
        if self.overrides.luminance_denoise == Some(b.luminance_denoise) {
            self.overrides.luminance_denoise = None;
        }
        if self.overrides.color_denoise == Some(b.color_denoise) {
            self.overrides.color_denoise = None;
        }
        if self.overrides.sharpen == Some(b.sharpen) {
            self.overrides.sharpen = None;
        }
        if self.lens.distortion_correction == Some(false) {
            self.lens.distortion_correction = None;
        }
        if self.lens.lateral_ca == Some(Self::inherited_lateral_ca(b)) {
            self.lens.lateral_ca = None;
        }
        if self.lens.vignette == Some(0) {
            self.lens.vignette = None;
        }
        if self.lens.defringe == Some(0) {
            self.lens.defringe = None;
        }
        self
    }

    /// 身份规范文本：映射版本 + 逐片初值的稳定部分 + 所有有效值。
    /// 关闭/零值与继承初值都落进同一串，重开不会因写法不同产生假修订。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let e = self.effective();
        vec![
            "raw_develop".to_string(),
            "mapping".to_string(),
            RAW_DEVELOP_MAPPING_VERSION.to_string(),
            "decoder".to_string(),
            e.decoder_id.clone(),
            "wb_basis".to_string(),
            match self.baseline.wb_basis {
                WhiteBalanceBasis::AsShot => "as_shot",
                WhiteBalanceBasis::Estimated => "estimated",
            }
            .to_string(),
            "lens_state".to_string(),
            e.lens_state.as_str().to_string(),
            "neutral".to_string(),
            canonical_f32(self.baseline.neutral_temperature),
            canonical_f32(self.baseline.neutral_tint),
            "highlight_recovery".to_string(),
            e.highlight_recovery.to_string(),
            "luminance_denoise".to_string(),
            e.luminance_denoise.to_string(),
            "color_denoise".to_string(),
            e.color_denoise.to_string(),
            "sharpen".to_string(),
            e.sharpen.to_string(),
            "distortion".to_string(),
            e.distortion_correction.to_string(),
            "lateral_ca".to_string(),
            e.lateral_ca.to_string(),
            "vignette".to_string(),
            e.vignette.to_string(),
            "defringe".to_string(),
            e.defringe.to_string(),
        ]
    }

    /// 显影缓存键规范文本：显影项改变像素，故整段进显影键。
    #[must_use]
    pub fn develop_canonical(&self) -> Vec<String> {
        self.canonical()
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }
}

fn canonical_f32(value: f32) -> String {
    if value == 0.0 {
        "0".to_string()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn baseline() -> RawBaseline {
        RawBaseline {
            version: RAW_DEVELOP_SEGMENT_VERSION,
            decoder_id: "com.nikon.raw-image|4.5.0".to_string(),
            wb_basis: WhiteBalanceBasis::AsShot,
            neutral_temperature: 5000.0,
            neutral_tint: 11.0,
            highlight_recovery: true,
            luminance_denoise: 30,
            color_denoise: 40,
            sharpen: 20,
            lens_state: LensCorrectionState::NoData,
        }
    }

    fn segment() -> RawDevelopSegment {
        RawDevelopSegment {
            version: 1,
            baseline: baseline(),
            overrides: RawOverrides::default(),
            lens: LensManuals::default(),
        }
    }

    #[test]
    fn effective_inherits_baseline_when_no_overrides() {
        let e = segment().effective();
        assert!(e.highlight_recovery);
        assert_eq!(e.luminance_denoise, 30);
        assert_eq!(e.color_denoise, 40);
        assert_eq!(e.sharpen, 20);
        assert!(!e.distortion_correction);
        assert!(!e.lateral_ca);
        assert_eq!(e.vignette, 0);
        assert_eq!(e.defringe, 0);
    }

    #[test]
    fn explicit_zero_overrides_nonzero_baseline() {
        let mut seg = segment();
        seg.overrides.color_denoise = Some(0);
        assert_eq!(seg.effective().color_denoise, 0);
        assert_eq!(seg.effective().luminance_denoise, 30);
    }

    #[test]
    fn independent_lens_defaults_lateral_ca_on() {
        let mut seg = segment();
        seg.baseline.lens_state = LensCorrectionState::Independent;
        assert!(seg.effective().lateral_ca);
    }

    #[test]
    fn explicit_lateral_ca_off_overrides_independent_default() {
        let mut seg = segment();
        seg.baseline.lens_state = LensCorrectionState::Independent;
        seg.lens.lateral_ca = Some(false);
        assert!(!seg.effective().lateral_ca);
    }

    #[test]
    fn equal_to_baseline_normalizes_to_none() {
        let mut seg = segment();
        seg.overrides.luminance_denoise = Some(30);
        let seg = seg.normalized();
        assert_eq!(seg.overrides.luminance_denoise, None);
        assert!(seg.is_untouched());
    }

    #[test]
    fn different_from_baseline_survives_normalize() {
        let mut seg = segment();
        seg.overrides.luminance_denoise = Some(55);
        let seg = seg.normalized();
        assert_eq!(seg.overrides.luminance_denoise, Some(55));
        assert!(!seg.is_untouched());
    }

    #[test]
    fn canonical_ignores_equally_written_override() {
        let a = segment();
        let mut b = segment();
        b.overrides.color_denoise = Some(40);
        assert_eq!(a.canonical(), b.canonical());
        assert_eq!(a.identity(), b.identity());
    }

    #[test]
    fn canonical_differs_on_effective_change() {
        let a = segment();
        let mut b = segment();
        b.overrides.color_denoise = Some(0);
        assert_ne!(a.canonical(), b.canonical());
    }

    #[test]
    fn validate_rejects_unknown_version_empty_decoder_and_bad_neutral() {
        let mut seg = segment();
        seg.version = 99;
        assert_eq!(seg.validate(), Err(RawDevelopError::UnsupportedVersion(99)));
        seg.version = 1;
        seg.baseline.decoder_id = String::new();
        assert_eq!(seg.validate(), Err(RawDevelopError::EmptyDecoder));
        seg.baseline.decoder_id = "uti|1".to_string();
        seg.baseline.neutral_temperature = 0.0;
        assert_eq!(seg.validate(), Err(RawDevelopError::NonFiniteNeutral));
    }

    #[test]
    fn validate_rejects_strength_out_of_range() {
        let mut seg = segment();
        seg.baseline.luminance_denoise = 101;
        assert_eq!(seg.validate(), Err(RawDevelopError::StrengthOutOfRange));
        let mut seg = segment();
        seg.lens.vignette = Some(200);
        assert_eq!(seg.validate(), Err(RawDevelopError::StrengthOutOfRange));
    }

    #[test]
    fn lens_state_contract_covers_unknown_and_keeps_legacy_no_data() {
        for (state, text) in [
            (LensCorrectionState::NoData, "no_data"),
            (LensCorrectionState::SystemLinked, "system_linked"),
            (LensCorrectionState::AlreadyApplied, "already_applied"),
            (LensCorrectionState::Independent, "independent"),
            (LensCorrectionState::Unknown, "unknown"),
        ] {
            let mut seg = segment();
            seg.baseline.lens_state = state;
            assert_eq!(state.as_str(), text);
            let json = serde_json::to_string(&seg).unwrap();
            assert!(
                json.contains(&format!("\"lens_state\":\"{text}\"")),
                "{json}"
            );
            let back: RawDevelopSegment = serde_json::from_str(&json).unwrap();
            assert_eq!(back.baseline.lens_state, state);
            assert!(seg.canonical().contains(&text.to_string()));
            // 只有可独立读取的通道位移数据才默认自动校正横向色差。
            assert_eq!(
                seg.effective().lateral_ca,
                matches!(state, LensCorrectionState::Independent)
            );
        }
        // V3-04 旧档只写 no_data；新增 unknown 不改变旧段读取与默认行为。
        let legacy = r#"{"version":1,"baseline":{"version":1,"decoder_id":"d|1","wb_basis":"estimated","neutral_temperature":5500.0,"neutral_tint":0.0,"highlight_recovery":true,"luminance_denoise":30,"color_denoise":50,"sharpen":100,"lens_state":"no_data"},"overrides":{},"lens":{}}"#;
        let parsed: RawDevelopSegment = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.baseline.lens_state, LensCorrectionState::NoData);
        assert!(!parsed.effective().lateral_ca);
        assert_eq!(parsed.baseline.sharpen, 100);
    }
}

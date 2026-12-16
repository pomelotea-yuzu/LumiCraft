//! `SourceRef`：一个已识别、可核对的源（任务 2.2）。
//!
//! 它携带的是**结论**而不是路径：内容身份、实际格式、有效尺寸、方向由谁应用、
//! 源色彩标签与版本标记。日志与 IPC 只允许使用 [`SourceRef::log_label`]。

use crate::input::ContentIdentity;
use crate::probe::Container;
use lumicraft_core::InputProfile;
use lumicraft_core::grid::Orientation;

/// 方向标签的处理状态。缺失与"显式非法"是两回事（V04）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrientationState {
    /// 标签不存在：按方向 1 处理，并记录为假设。
    Missing,
    /// 显式且合法。
    Declared(Orientation),
    /// 显式但不在 1–8：报错，不替用户修正。
    Illegal(u16),
}

/// 方向由哪一层应用。用于杜绝"适配器已转、规范化层又转一次"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppliedBy {
    /// 尚未应用（后续规范化层负责）。
    Pending,
    /// 由 `lumicraft-io` 的普通图规范化层应用。
    IoNormalize,
    /// 由 macOS RAW 适配器应用（`CIRAWFilter.outputImage` 已转向）。
    Adapter,
}

/// 源色彩解释标签（V05 的分流结果）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorLabel {
    /// 带有效 ICC，按其声明转换。
    Icc { profile_sha256: String },
    /// 标准 sRGB 标记。
    DeclaredSrgb,
    /// 仅 EXIF `ColorSpace=1` 明示 sRGB，没有嵌入 RGB ICC。
    ///
    /// V3-03/3.1：与 [`ColorLabel::DeclaredSrgb`]（来自 sRGB ICC／PNG sRGB 块）和
    /// [`ColorLabel::AssumedSrgb`]（完全没有声明）都不同——界面据此区分
    /// 「EXIF 声明 sRGB」「嵌入配置声明」「假定 sRGB」三种来源。
    ExifSrgb,
    /// 完全没有声明：按 sRGB 假设，并记录诊断。
    AssumedSrgb,
    /// 当前实现无法正确解释的声明（如仅 gAMA/cHRM）。
    Unsupported { reason: &'static str },
    /// 多个互相矛盾的声明同时存在。
    Conflicting { present: Vec<String> },
    /// ICC 存在但损坏／截断。
    Corrupt { reason: &'static str },
    /// RAW：像素由显影后端直接产出在工作空间，源侧没有可分流的 ICC 声明。
    ///
    /// 与 [`ColorLabel::AssumedSrgb`] 严格分开——后者意味着"我们没有声明只好假设"，
    /// 而 RAW 的色彩解释由适配器负责，不存在被假设的源 profile。
    RawNative,
}

impl ColorLabel {
    /// 该标签能否安全进入工作空间。只有前三类加上 RAW 的原生产出可以。
    #[must_use]
    pub fn is_actionable(&self) -> bool {
        matches!(
            self,
            Self::Icc { .. }
                | Self::DeclaredSrgb
                | Self::ExifSrgb
                | Self::AssumedSrgb
                | Self::RawNative
        )
    }
}

/// RAW 侧的诊断信息（非 RAW 源为 `None`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawInfo {
    pub uti: String,
    pub decoder_version: String,
    pub make: Option<String>,
    pub model: Option<String>,
    /// 传感器原生尺寸（**未**应用方向）。
    pub native_size: (u32, u32),
}

/// 版本标记：任一项变化都要能在计划身份上区分出来（任务 4.1）。
///
/// 定义在 `lumicraft-core::plan::ImageVersions`——版本字段只有一份真相，
/// 否则 I/O 与计划两侧会各自漂移。
pub type VersionTags = lumicraft_core::ImageVersions;

/// 已识别源的结构化结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRef {
    pub identity: ContentIdentity,
    pub container: Container,
    pub byte_len: u64,
    /// 存储网格尺寸（解码器实际看到的）。
    pub stored_size: (u32, u32),
    /// 方向校正后的有效尺寸：所有对外坐标都以此为准。
    pub effective_size: (u32, u32),
    pub orientation: OrientationState,
    pub orientation_applied_by: AppliedBy,
    pub color: ColorLabel,
    pub raw: Option<RawInfo>,
    pub versions: VersionTags,
    /// V3-03/3.2：用户在当前版本手动指定的输入解释；`None` 为自动。
    ///
    /// 只对「无可靠声明的普通图」生效（见 [`Self::profile_override_applies`]）；
    /// 不改文件声明 `color`，只在解码与缓存身份里覆盖解释。RAW／HEIC／带有效 ICC
    /// 的图忽略它。随文档保存，重开/切版按各自版本注入。
    pub input_profile: Option<InputProfile>,
}

impl SourceRef {
    /// 参数适用性判定用的源类型（选型 §3）。RAW 走显影参数，普通图走工作图增益。
    #[must_use]
    pub fn source_kind(&self) -> lumicraft_core::SourceKind {
        if self.container.is_raw() {
            lumicraft_core::SourceKind::Raw
        } else {
            lumicraft_core::SourceKind::Ordinary
        }
    }

    /// 手动输入配置是否对该源生效。
    ///
    /// 只对普通图（非 RAW／HEIC）且没有有效嵌入 ICC 的生像素生效——这些正是
    /// 「文件声明缺失、需要假定」的 JPEG/PNG。带 ICC 的源已有可靠解释，RAW／HEIC
    /// 由显影/主项决定，均不接受覆盖（V3-03/3.2）。
    #[must_use]
    pub fn profile_override_applies(&self) -> bool {
        !self.container.is_raw()
            && self.container != Container::Heic
            && !matches!(self.color, ColorLabel::Icc { .. })
    }

    /// 该源在当前手动配置下的源解释策略版本串。
    ///
    /// 缺省自动时沿用存档里的基础解释版本；明确指定时追加 `srgb`／`p3` 后缀，
    /// 使指定解释进入成像身份与底图缓存键（自动与两种指定互不复用缓存）。
    #[must_use]
    pub fn interpretation_version(&self) -> String {
        let base = &self.versions.source_interpretation;
        match self.input_profile {
            None => base.clone(),
            Some(InputProfile::Srgb) => format!("{base}:srgb"),
            Some(InputProfile::DisplayP3) => format!("{base}:p3"),
        }
    }

    /// 用于日志／IPC 的稳定标识：**只有**内容身份短前缀与容器类别。
    #[must_use]
    pub fn log_label(&self) -> String {
        format!(
            "{}#{}",
            self.identity.short_label(),
            match self.container {
                Container::Png => "png",
                Container::Jpeg => "jpeg",
                Container::Heic => "heic",
                Container::Raw(_) => "raw",
                Container::Tiff => "tiff",
                Container::Unknown => "unknown",
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::ReadOnlyInput;
    use crate::probe;

    fn sample_source() -> SourceRef {
        let input = ReadOnlyInput::from_bytes(b"\x89PNG\r\n\x1a\nfake".to_vec());
        let p = probe::probe(input.bytes());
        SourceRef {
            identity: input.identity(),
            container: p.container,
            byte_len: input.len() as u64,
            stored_size: (320, 192),
            effective_size: (320, 192),
            orientation: OrientationState::Declared(Orientation::Normal),
            orientation_applied_by: AppliedBy::IoNormalize,
            color: ColorLabel::AssumedSrgb,
            raw: None,
            versions: VersionTags {
                engine: "0.1.0".into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "1".into(),
            },
            input_profile: None,
        }
    }

    #[test]
    fn missing_declared_and_illegal_orientation_are_distinct() {
        assert_ne!(
            OrientationState::Missing,
            OrientationState::Declared(Orientation::Normal)
        );
        assert_ne!(
            OrientationState::Illegal(0),
            OrientationState::Missing,
            "非法值不能归成缺失"
        );
        assert_ne!(
            OrientationState::Illegal(9),
            OrientationState::Illegal(0),
            "不同非法值要能分别定位"
        );
    }

    #[test]
    fn color_labels_do_not_collapse_into_assumption() {
        let corrupt = ColorLabel::Corrupt {
            reason: "truncated",
        };
        let conflict = ColorLabel::Conflicting {
            present: vec!["iCCP".into(), "sRGB".into()],
        };
        let unsupported = ColorLabel::Unsupported {
            reason: "gAMA+cHRM only",
        };
        assert!(!corrupt.is_actionable());
        assert!(!conflict.is_actionable());
        assert!(!unsupported.is_actionable());
        assert!(ColorLabel::AssumedSrgb.is_actionable());
        assert!(ColorLabel::ExifSrgb.is_actionable());
        assert_ne!(ColorLabel::ExifSrgb, ColorLabel::DeclaredSrgb);
        assert_ne!(ColorLabel::ExifSrgb, ColorLabel::AssumedSrgb);
        assert_ne!(corrupt, ColorLabel::AssumedSrgb);
        assert_ne!(conflict, unsupported, "冲突与不支持必须是不同分类");
        assert_ne!(corrupt, unsupported, "损坏与不支持声明不得归为同一原因");
    }

    #[test]
    fn applied_by_records_the_single_owner() {
        let s = sample_source();
        // 普通图由规范化层应用；若同时标成 Adapter 就是双转的温床
        assert_eq!(s.orientation_applied_by, AppliedBy::IoNormalize);
        assert_ne!(s.orientation_applied_by, AppliedBy::Adapter);
    }

    #[test]
    fn log_label_carries_no_path() {
        let s = sample_source();
        let label = s.log_label();
        assert!(
            label.starts_with("sha256:") && label.ends_with("#png"),
            "{label}"
        );
        assert!(!label.contains('/'), "日志标识不得含路径: {label}");
    }
}

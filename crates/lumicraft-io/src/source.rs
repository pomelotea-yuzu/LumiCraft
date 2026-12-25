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
#[derive(Debug, Clone, PartialEq)]
pub struct RawInfo {
    pub uti: String,
    pub decoder_version: String,
    pub make: Option<String>,
    pub model: Option<String>,
    /// 传感器原生尺寸（**未**应用方向）。
    pub native_size: (u32, u32),
    /// V3-04：基础显影旋钮的可用性与系统初值（滤镜刚建好时回读）。
    pub develop_caps: crate::raw::RawDevelopCaps,
    /// V3-04：解码器原始中性基准（用户色温/色调以它为原点换算）。
    pub neutral: crate::raw::RawNeutral,
    /// V3-04：白平衡依据。当前仅在能核验拍摄记录时才置 AsShot；缺记录一律 Estimated。
    pub wb_basis: lumicraft_core::WhiteBalanceBasis,
    /// V4-12：镜头型号（来源 EXIF，未知为 `None`）。
    pub lens_model: Option<String>,
    /// V4-12：四项拍摄参数（来源 EXIF；缺失字段保持 `None`）。
    pub shooting: crate::exif::ShootingMeta,
}

/// 版本标记：任一项变化都要能在计划身份上区分出来（任务 4.1）。
///
/// 定义在 `lumicraft-core::plan::ImageVersions`——版本字段只有一份真相，
/// 否则 I/O 与计划两侧会各自漂移。
pub type VersionTags = lumicraft_core::ImageVersions;

/// V3-19：HDR 输入探测结论（跨平台数据结构，平台侧只填结论）。
///
/// 只描述「按内容探到了什么 HDR 分支、能否展开」，不碰屏幕、不碰编码器。
/// 普通 SDR 源为 `None`。首次自动选择顺序：PQ 主项 → ISO 增益图 → Apple 增益图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HdrDetection {
    /// 首选 HDR 分支。
    pub branch: lumicraft_core::HdrBranch,
    /// 该分支当前是否可展开（系统能力 + 辅助项完好）。
    pub expandable: bool,
    /// 有独立且已核实的 SDR 基底，可按 SDR 打开。
    pub sdr_base: lumicraft_core::SdrBase,
    /// 文件声明的色彩/传递函数（诊断串，如 `DisplayP3_PQ`）。
    pub declared: String,
    /// 探测受阻原因（诊断串），空表示无。
    pub reason: String,
}

impl HdrDetection {
    /// 按设计 §1 的优先级从探测到的能力里选分支：PQ 主项 → ISO 增益图 → Apple 增益图。
    ///
    /// 增益图分支的基底都可核实为 SDR（有独立基底），PQ 主项本身没有独立 SDR 基底。
    /// `color_space_name` 是主项色彩空间诊断串；含 `PQ` 视为 PQ 声明。
    #[must_use]
    pub fn select(
        color_space_name: Option<&str>,
        has_apple_gain_map: bool,
        has_iso_gain_map: bool,
    ) -> Option<Self> {
        let name = color_space_name.unwrap_or("");
        if name.contains("PQ") {
            return Some(Self {
                branch: lumicraft_core::HdrBranch::PqMaster,
                expandable: true,
                sdr_base: lumicraft_core::SdrBase::None,
                declared: name.to_string(),
                reason: String::new(),
            });
        }
        if has_iso_gain_map {
            return Some(Self {
                branch: lumicraft_core::HdrBranch::IsoGainMap,
                expandable: true,
                sdr_base: lumicraft_core::SdrBase::Verified,
                declared: "iso_gain_map".to_string(),
                reason: String::new(),
            });
        }
        if has_apple_gain_map {
            return Some(Self {
                branch: lumicraft_core::HdrBranch::AppleGainMap,
                expandable: true,
                sdr_base: lumicraft_core::SdrBase::Verified,
                declared: "apple_gain_map".to_string(),
                reason: String::new(),
            });
        }
        None
    }
}

/// 已识别源的结构化结论。
/// 「文件与色彩」详情的判定结论（V3-03/3.1）。
///
/// 全部用稳定的展示串表达，未知项一律写"未知"，不臆造、不从显示帧反推。
/// 文件声明（`declared`）与实际采用的解释（`effective`）分开：前者是文件里写了什么，
/// 后者是本版真正按什么解释码值（含手动输入配置覆盖）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorInfo {
    /// 源格式，如 JPEG / PNG / HEIC / RAW（厂商）。
    pub container: String,
    /// 可确认的位深；无法从源可靠确认时"未知"。
    pub bit_depth: String,
    /// 动态范围判定：当前均为 SDR 工作图；不从单通道>1 或 P3 推断 HDR。
    pub dynamic_range: String,
    /// 文件声明：嵌入 ICC / EXIF sRGB / 声明 sRGB / 无声明 / 冲突 / 损坏。
    pub declared: String,
    /// 实际采用的解释策略（含手动输入配置覆盖）。
    pub effective: String,
    /// 工作空间：扩展线性 sRGB 浮点。
    pub working_space: String,
}

#[derive(Debug, Clone, PartialEq)]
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
    /// V3-19：HDR 输入探测结论；普通 SDR 源为 `None`。
    pub hdr: Option<HdrDetection>,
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

    /// V3-19：HDR 输入解释是否可用于该源。
    #[must_use]
    pub const fn is_hdr(&self) -> bool {
        self.hdr.is_some()
    }

    /// V3-19：源解释策略版本串，HDR 分支与规则进入缓存键。
    /// 与 [`Self::interpretation_version`] 叠加，保证 HDR 展开结果不与 SDR 底图复用。
    #[must_use]
    pub fn hdr_interpretation_suffix(&self) -> String {
        match &self.hdr {
            None => String::new(),
            Some(info) => format!(":hdr-{}", info.branch.as_str()),
        }
    }

    /// 「文件与色彩」详情判定（V3-03/3.1）。
    ///
    /// 声明与实际解释分开；手动覆盖只在 `effective` 里体现，不改 `declared`。
    /// 位深与动态范围按"能确认才说"的口径：普通图若没有可靠位深字段就写未知，
    /// 绝不从 P3 或单通道超过 1 反推 HDR。
    #[must_use]
    pub fn color_info(&self) -> ColorInfo {
        let container = match self.container {
            Container::Png => "PNG",
            Container::Jpeg => "JPEG",
            Container::WebP => "WebP",
            Container::Heic => "HEIC",
            Container::Avif => "AVIF",
            Container::Raw(_) => "RAW",
            Container::Tiff => "TIFF",
            Container::Unknown => "未知",
        }
        .to_string();
        let mut declared = match &self.color {
            ColorLabel::Icc { .. } => "嵌入 RGB ICC".to_string(),
            ColorLabel::DeclaredSrgb => "声明 sRGB".to_string(),
            ColorLabel::ExifSrgb => "EXIF 声明 sRGB".to_string(),
            ColorLabel::AssumedSrgb => "无声明（假定 sRGB）".to_string(),
            ColorLabel::Unsupported { reason } => format!("不支持：{reason}"),
            ColorLabel::Conflicting { .. } => "声明冲突".to_string(),
            ColorLabel::Corrupt { reason } => format!("ICC 损坏：{reason}"),
            ColorLabel::RawNative => "RAW 原生（由显影解释）".to_string(),
        };
        let mut effective = if self.container.is_raw() {
            "RAW 默认显影 → 线性工作图".to_string()
        } else {
            match self.input_profile {
                None => match &self.color {
                    ColorLabel::Icc { .. } => "按嵌入 ICC 转换一次".to_string(),
                    _ => "假定 sRGB".to_string(),
                },
                Some(InputProfile::Srgb) => "手动指定 sRGB".to_string(),
                Some(InputProfile::DisplayP3) => "手动指定 Display P3".to_string(),
            }
        };
        if let Some(info) = &self.hdr {
            declared.clone_from(&info.declared);
            effective = if info.expandable {
                format!("{} → HDR 浮点工作图", info.branch.as_str())
            } else {
                info.reason.clone()
            };
        }
        // 位深：源信息里没有逐源可靠位深字段；RAW 有原生传感器数据但不在此推断位深。
        // 统一标"未知"，遵守 design「可确认的才写，未知项标未知」。
        let bit_depth = "未知".to_string();
        // V3-19：HDR 源按探测分支标注；增益图不可展开时标明受限，不冒充可编辑 HDR。
        let dynamic_range = match &self.hdr {
            None => "SDR".to_string(),
            Some(info) if info.expandable => format!("HDR·{}", info.branch.as_str()),
            Some(info) => format!("HDR·{}·受限", info.branch.as_str()),
        };
        ColorInfo {
            container,
            bit_depth,
            dynamic_range,
            declared,
            effective,
            working_space: "扩展线性 sRGB（浮点）".to_string(),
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
                Container::WebP => "webp",
                Container::Heic => "heic",
                Container::Avif => "avif",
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
            hdr: None,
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

    #[test]
    fn v319_hdr_detection_priority_and_base() {
        use lumicraft_core::{HdrBranch, SdrBase};
        // 无 HDR 声明
        assert!(HdrDetection::select(Some("kCGColorSpaceDisplayP3"), false, false).is_none());
        // PQ 主项优先于增益图，且无独立 SDR 基底
        let pq = HdrDetection::select(Some("kCGColorSpaceITUR_2100_PQ"), true, true).unwrap();
        assert_eq!(pq.branch, HdrBranch::PqMaster);
        assert_eq!(pq.sdr_base, SdrBase::None);
        // ISO 优先于 Apple
        let iso = HdrDetection::select(Some("kCGColorSpaceDisplayP3"), true, true).unwrap();
        assert_eq!(iso.branch, HdrBranch::IsoGainMap);
        assert_eq!(iso.sdr_base, SdrBase::Verified);
        // 仅 Apple 增益图
        let apple = HdrDetection::select(Some("kCGColorSpaceDisplayP3"), true, false).unwrap();
        assert_eq!(apple.branch, HdrBranch::AppleGainMap);
        assert_eq!(apple.sdr_base, SdrBase::Verified);
    }
}

#[cfg(test)]
mod v303_color_info_tests {
    use super::*;

    fn src(color: ColorLabel, profile: Option<InputProfile>) -> SourceRef {
        let input = crate::input::ReadOnlyInput::from_bytes(b"\x89PNG\r\n\x1a\nfake".to_vec());
        let p = crate::probe::probe(input.bytes());
        SourceRef {
            identity: input.identity(),
            container: p.container,
            byte_len: input.len() as u64,
            stored_size: (320, 192),
            effective_size: (320, 192),
            orientation: OrientationState::Declared(lumicraft_core::grid::Orientation::Normal),
            orientation_applied_by: AppliedBy::IoNormalize,
            color,
            raw: None,
            versions: VersionTags {
                engine: "0.1.0".into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "1".into(),
            },
            input_profile: profile,
            hdr: None,
        }
    }

    #[test]
    fn v303_color_info_separates_declared_from_effective() {
        // 无声明：声明写"无声明"，实际写"假定 sRGB"
        let auto_info = src(ColorLabel::AssumedSrgb, None).color_info();
        assert_eq!(auto_info.declared, "无声明（假定 sRGB）");
        assert_eq!(auto_info.effective, "假定 sRGB");
        assert_eq!(auto_info.dynamic_range, "SDR");
        assert_eq!(auto_info.bit_depth, "未知");

        // 仅 EXIF sRGB：声明与假定分开，两者不塌成同一句
        let exif = src(ColorLabel::ExifSrgb, None).color_info();
        assert_eq!(exif.declared, "EXIF 声明 sRGB");
        assert_ne!(exif.declared, auto_info.declared);

        // 手动指定只改实际解释，声明保持"无声明"
        let p3 = src(ColorLabel::AssumedSrgb, Some(InputProfile::DisplayP3)).color_info();
        assert_eq!(p3.declared, "无声明（假定 sRGB）");
        assert_eq!(p3.effective, "手动指定 Display P3");

        // 嵌入 ICC：声明显示 ICC，实际按其转换
        let icc = src(
            ColorLabel::Icc {
                profile_sha256: "x".into(),
            },
            None,
        )
        .color_info();
        assert_eq!(icc.declared, "嵌入 RGB ICC");
        assert_eq!(icc.effective, "按嵌入 ICC 转换一次");
    }
}

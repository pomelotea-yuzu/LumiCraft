//! 分阶段错误（设计稿 §4、选型 §7）。
//!
//! 每条失败都带 `stage + code`，让桌面与后续工作区能按稳定码分流，而不是解析中文句子。
//! **`Display` 里不得出现路径、EXIF 原文或像素**：日志与回传都会直接用它。

use core::fmt;

/// 失败发生的阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// 打开／读入源字节。
    Open,
    /// 内容身份计算与核对。
    Identity,
    /// 解码或 RAW 显影。
    Decode,
    /// 方向、尺寸、区域换算。
    Geometry,
    /// 参数校验。
    Param,
    /// 资源预算与任务状态。
    Budget,
    /// 编码。
    Encode,
    /// 落盘与发布。
    Publish,
}

impl Stage {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Identity => "identity",
            Self::Decode => "decode",
            Self::Geometry => "geometry",
            Self::Param => "param",
            Self::Budget => "budget",
            Self::Encode => "encode",
            Self::Publish => "publish",
        }
    }
}

/// 稳定错误码。新增可以，改名要走迁移。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoErrorCode {
    NotFound,
    Permission,
    UnsupportedFormat,
    Corrupt,
    SourceChanged,
    ReadFailed,
    RawDecodeFailed,
    UnsupportedColor,
    ConflictingDeclaration,
    InvalidOrientation,
    InvalidRegion,
    DimensionOverflow,
    InvalidValue,
    OutOfRange,
    UnknownKey,
    UnsupportedForSource,
    MemoryBudget,
    TaskBusy,
    Cancelled,
    EncodeFailed,
    DiskWriteFailed,
    TargetExists,
    CommitFailed,
    UnsupportedVolume,
}

impl IoErrorCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Permission => "permission",
            Self::UnsupportedFormat => "unsupported_format",
            Self::Corrupt => "corrupt",
            Self::SourceChanged => "source_changed",
            Self::ReadFailed => "read_failed",
            Self::RawDecodeFailed => "raw_decode_failed",
            Self::UnsupportedColor => "unsupported_color",
            Self::ConflictingDeclaration => "conflicting_declaration",
            Self::InvalidOrientation => "invalid_orientation",
            Self::InvalidRegion => "invalid_region",
            Self::DimensionOverflow => "dimension_overflow",
            Self::InvalidValue => "invalid_value",
            Self::OutOfRange => "out_of_range",
            Self::UnknownKey => "unknown_key",
            Self::UnsupportedForSource => "unsupported_for_source",
            Self::MemoryBudget => "memory_budget",
            Self::TaskBusy => "task_busy",
            Self::Cancelled => "cancelled",
            Self::EncodeFailed => "encode_failed",
            Self::DiskWriteFailed => "disk_write_failed",
            Self::TargetExists => "target_exists",
            Self::CommitFailed => "commit_failed",
            Self::UnsupportedVolume => "unsupported_volume",
        }
    }
}

/// 带阶段与稳定码的错误。`note` 只放不含隐私的分类补充。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IoError {
    stage: Stage,
    code: IoErrorCode,
    note: Option<&'static str>,
}

impl IoError {
    #[must_use]
    pub const fn new(stage: Stage, code: IoErrorCode) -> Self {
        Self {
            stage,
            code,
            note: None,
        }
    }

    #[must_use]
    pub const fn with_note(stage: Stage, code: IoErrorCode, note: &'static str) -> Self {
        Self {
            stage,
            code,
            note: Some(note),
        }
    }

    #[must_use]
    pub const fn stage(&self) -> Stage {
        self.stage
    }

    #[must_use]
    pub const fn code(&self) -> IoErrorCode {
        self.code
    }

    /// 给桌面适配用的稳定码，形如 `io.decode.raw_decode_failed`。
    #[must_use]
    pub fn stable_code(&self) -> String {
        format!("io.{}.{}", self.stage.as_str(), self.code.as_str())
    }
}

impl fmt::Display for IoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.stable_code())?;
        if let Some(note) = self.note {
            write!(f, " ({note})")?;
        }
        Ok(())
    }
}

impl std::error::Error for IoError {}

/// 把核心层的参数校验失败翻译成对外的 `param` 阶段稳定码。
///
/// 五类内部原因收敛到选型 §7 的四个对外码：类型不符与非有限值同属"值不合法"，
/// 细分留在 core 供诊断，不额外扩张对外契约。
#[must_use]
pub fn param_error(err: &lumicraft_core::ParamError) -> IoError {
    let code = match err {
        lumicraft_core::ParamError::UnknownKey(_) => IoErrorCode::UnknownKey,
        lumicraft_core::ParamError::TypeMismatch { .. }
        | lumicraft_core::ParamError::NotFinite { .. } => IoErrorCode::InvalidValue,
        lumicraft_core::ParamError::OutOfRange { .. } => IoErrorCode::OutOfRange,
        lumicraft_core::ParamError::UnsupportedForSource { .. } => {
            IoErrorCode::UnsupportedForSource
        }
    };
    IoError::new(Stage::Param, code)
}

/// 把 `std::io::ErrorKind` 映射到打开阶段的稳定分类。
#[must_use]
pub fn classify_open_error(kind: std::io::ErrorKind) -> IoError {
    match kind {
        std::io::ErrorKind::NotFound => IoError::new(Stage::Open, IoErrorCode::NotFound),
        std::io::ErrorKind::PermissionDenied => IoError::new(Stage::Open, IoErrorCode::Permission),
        _ => IoError::new(Stage::Open, IoErrorCode::ReadFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_code_is_three_segment() {
        let e = IoError::new(Stage::Decode, IoErrorCode::RawDecodeFailed);
        assert_eq!(e.stable_code(), "io.decode.raw_decode_failed");
    }

    #[test]
    fn display_never_carries_paths() {
        let e = IoError::with_note(Stage::Open, IoErrorCode::Permission, "read-only volume");
        let text = e.to_string();
        assert_eq!(text, "io.open.permission (read-only volume)");
        assert!(!text.contains('/'), "展示文本不应出现路径: {text}");
    }

    #[test]
    fn param_codes_cover_the_frozen_table() {
        // 选型 §7 的 param 行只有这四个码，多一个少一个都是契约变化
        for (err, want) in [
            (
                lumicraft_core::ParamError::UnknownKey("x.y".into()),
                IoErrorCode::UnknownKey,
            ),
            (
                lumicraft_core::ParamError::TypeMismatch {
                    key: "exposure.ev".into(),
                    expected: lumicraft_core::ParamType::F32,
                },
                IoErrorCode::InvalidValue,
            ),
            (
                lumicraft_core::ParamError::NotFinite {
                    key: "exposure.ev".into(),
                },
                IoErrorCode::InvalidValue,
            ),
            (
                lumicraft_core::ParamError::OutOfRange {
                    key: "exposure.ev".into(),
                    value: 9.0,
                    min: -5.0,
                    max: 5.0,
                },
                IoErrorCode::OutOfRange,
            ),
            (
                lumicraft_core::ParamError::UnsupportedForSource {
                    key: "color.tint".into(),
                    source: lumicraft_core::SourceKind::Ordinary,
                },
                IoErrorCode::UnsupportedForSource,
            ),
        ] {
            let mapped = param_error(&err);
            assert_eq!(mapped.stage(), Stage::Param);
            assert_eq!(mapped.code(), want);
            assert!(mapped.to_string().starts_with("io.param."));
            assert!(
                !mapped.to_string().contains("9.0"),
                "对外文本不得带用户数据"
            );
        }
    }

    #[test]
    fn not_found_and_permission_stay_distinct() {
        let a = classify_open_error(std::io::ErrorKind::NotFound);
        let b = classify_open_error(std::io::ErrorKind::PermissionDenied);
        let c = classify_open_error(std::io::ErrorKind::UnexpectedEof);
        assert_eq!(a.code(), IoErrorCode::NotFound);
        assert_eq!(b.code(), IoErrorCode::Permission);
        assert_eq!(c.code(), IoErrorCode::ReadFailed);
        assert_ne!(a.code(), b.code(), "找不到与权限必须是不同分类");
    }
}

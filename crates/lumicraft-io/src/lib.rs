//! 图像 I/O：只读输入、内容识别、色彩配置与编码。
//!
//! C03 的边界（设计稿 §1）：本 crate 负责识别文件、保存原片内容标识、解码／显影适配、
//! 色彩配置与临时输出／提交；**不依赖 Tauri**，也不决定 UI 调整的单位和顺序。
//!
//! 入口一律是**已核对的字节**（[`verify::VerifiedBytes`]）而不是路径：
//! 探测、身份与解码必须消费同一份不可变输入，"先校验路径再按路径重开"在类型上走不通。

pub mod declarations;
pub mod decode;
pub mod develop_preset;
pub mod dir_fs;
/// V3-18 · 六格式成片编码的统一分派入口。
pub mod encode;
pub mod error;
/// V3-10 · 导出 EXIF 四字段白名单提取与最小注入。
pub mod exif;
pub mod heif;
pub mod icc;
pub mod input;
pub mod lut;
pub mod output;
/// V3-18 · 输出规格、编码能力表与成片尺寸求解。
pub mod output_spec;
pub mod probe;
pub mod publish;
/// C32 · 跨重启可核对的本机发布记录。
pub mod publish_journal;
pub mod raw;
pub mod regress;
pub mod source;
pub mod thumbnail;
pub mod tiff;
/// V3-18 · 单页 TIFF 成片编码（8/16 位 RGB(A)）。
pub mod tiff_encode;
pub mod verify;
/// V3-18 · 文字水印覆盖图与合成。
pub mod watermark;
/// V3-18 · WebP 成片编码（有损质量 + ICCP 色彩声明）。
pub mod webp_encode;

#[cfg(target_os = "macos")]
/// V3-18 · macOS Image I/O 成片写入（HEIC/AVIF）。
pub mod bitmap_encode_apple;
#[cfg(target_os = "macos")]
pub mod heic_apple;
#[cfg(target_os = "macos")]
/// V3-19 · 10 位 BT.2020 PQ HEIC 成片写入。
pub mod heif10_apple;

#[cfg(target_os = "macos")]
pub use bitmap_encode_apple::encode_heic_avif;
pub use declarations::{
    ColorDeclaration, JpegDeclarations, PngDeclarations, jpeg_declarations, png_declarations,
    validate_icc,
};
pub use decode::{
    CODEC_POLICY_VERSION, Limits, RawAxes, SOURCE_INTERPRETATION_VERSION, exposure_plan, inspect,
    normalize, normalize_with, snapshot_for, snapshot_with_document, working_with_axes,
    working_with_exposure,
};
pub use encode::{encode_8bit, encode_hdr};
pub use error::{IoError, IoErrorCode, Stage, classify_open_error};
#[cfg(target_os = "macos")]
pub use heic_apple::{
    AppleBitmapReader, AppleHeicReader, BitmapDecodeOutput, BitmapProbeInfo, HdrFloatOutput,
    HeicDecodeOutput, HeicProbeInfo,
};
pub use heif::{HeicInfo, HeicVerdict};
#[cfg(target_os = "macos")]
pub use heif10_apple::{HdrFloatPixels, can_encode_heif10, encode_heif10};
pub use icc::{RgbProfile, display_p3_profile, encode_u16};
pub use input::{ContentIdentity, DEFAULT_MAX_SOURCE_BYTES, ReadOnlyInput};
pub use lut::{
    CUBE_MAX_FILE_BYTES, CUBE_MAX_LINE_BYTES, CubeError, CubeHeader, CubeLimits, CubeReader,
    cube_sample_bytes, cube_sample_count,
};
pub use output::{
    AlphaHandling, HdrOutput, JPEG_QUALITY, PNG_STREAM_BYTES, PNG_ZLIB_LEVEL, PngRowWriter, Rgba16,
    Srgb8, encode_alpha, encode_jpeg, encode_jpeg_rgb, encode_jpeg_rgb_with, encode_jpeg_with,
    encode_png, encode_png_with, jpeg_settings, map_hdr_output, png_settings, to_display_p3_8,
    to_rgba16_p3, to_rgba16_srgb, to_sdr8_from_hdr, to_srgb8,
};
pub use output_spec::{
    Background, CodecCapability, ColorDepth, EncodeFormat, EncodeSpec, OUTPUT_RULE_VERSION,
    OutputColor, SizeMode, SpecError, capabilities, capability, check_dimension, encoder_available,
    resolve_extent, validate as validate_encode_spec,
};
pub use probe::{Container, Probe, RawFlavor, extension_matches, probe};
pub use publish::{Faults, OutcomeJournal, Staged, TerminalState, cleanup_task_temps};
pub use publish_journal::{PublishIntent, PublishJournal, PublishSettlement, UnsettledPublish};
pub use raw::{
    RAW_MAPPING_VERSION, RawAdapterInfo, RawDevelopOutput, RawDeveloper, RawNeutral, RawRequest,
    RawSettings, TEMPERATURE_FULL_SWING_MIREDS, TINT_FULL_SWING, UnsupportedRawDeveloper,
    neutral_targets, platform_developer,
};
pub use regress::Report as RegressionReport;
pub use regress::Report;
pub use source::{
    AppliedBy, ColorInfo, ColorLabel, HdrDetection, OrientationState, RawInfo, SourceRef,
    VersionTags,
};
pub use thumbnail::{
    RECENT_THUMBNAIL_MAX_EDGE, THUMBNAIL_MAX_EDGE, recent_thumbnail_jpeg_from_verified,
    thumbnail_png, thumbnail_png_from_verified,
};
pub use tiff_encode::{encode_tiff_8, encode_tiff_16};
pub use verify::{VerifiedBytes, reopen_and_verify, reuse_session};
pub use watermark::{
    WatermarkCorner, WatermarkMask, WatermarkSpec, compose_watermark, render_watermark,
};
pub use webp_encode::encode_webp;

/// 支持的输出格式。C03 的候选只有 JPEG／PNG，其余保留给后续切片。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    WebP,
    Tiff,
}

impl ImageFormat {
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Tiff => "tiff",
        }
    }

    /// 本切片真正能编码的格式。其余必须明确报"不支持"，不得静默换成 PNG。
    #[must_use]
    pub const fn supported_in_c03(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg)
    }
}

/// C03 交接给 core 的解码契约：字节进、工作图出（实现见 `decode`，任务 2.5／2.6）。
pub trait OrdinaryDecoder {
    /// 从已核对字节解码并规范化到工作表示。
    ///
    /// # Errors
    ///
    /// 格式不支持、内容损坏、声明无法解释或超预算时返回带阶段的 [`IoError`]。
    fn decode(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
    ) -> Result<lumicraft_core::WorkingImage, IoError>;
}

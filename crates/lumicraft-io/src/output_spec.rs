//! V3-18 · 输出规格、编码能力表与成片尺寸求解。
//!
//! 这里只回答"要出什么样的成片"和"裁后画面换算成多少像素"，不碰编码、不碰会话、
//! 不碰文件。前端取能力表展示，预检／接纳／续跑共用同一份校验与同一套尺寸规则，
//! 避免三处各写一套组合判断导致预览与出片分叉。
//!
//! 能力表按本机实测填写：Image I/O 可写并回读 HEIC／AVIF／TIFF／JPEG／PNG 的 8 位
//! sRGB 小图，WebP 系统只读、由独立编码库覆盖。括号内未证实的组合（HEIC／AVIF／
//! WebP 的 P3、AVIF 的透明）不在首轮开放，开放前须由目标编码路径与独立回读证实。

use crate::output::AlphaHandling;

/// 输出规则版本。规格语义或能力表变化时递增，并随冻结规格写入队列。
pub const OUTPUT_RULE_VERSION: &str = "v3-18-1";

/// 六种成片格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EncodeFormat {
    Png,
    Jpeg,
    Tiff,
    Heic,
    Webp,
    Avif,
    /// V3-19：10 位 BT.2020 PQ HEIC（单张 HDR 成片目标）。
    Heif10,
}

impl EncodeFormat {
    /// 稳定小写名，与面板及队列冻结串一致。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Tiff => "tiff",
            Self::Heic => "heic",
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Heif10 => "heif10",
        }
    }

    /// 成片扩展名（JPEG 用 `.jpg`，与既有面板一致）。
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Tiff => "tiff",
            // HDR HEIF10 是独立目标，扩展名仍用 .heic（容器相同）。
            Self::Heic | Self::Heif10 => "heic",
            Self::Webp => "webp",
            Self::Avif => "avif",
        }
    }

    /// 该格式对 alpha 的默认处理。可覆盖的格式见能力表 `backgrounds`。
    #[must_use]
    pub const fn alpha(self) -> AlphaHandling {
        match self {
            Self::Png | Self::Tiff | Self::Webp => AlphaHandling::Keep,
            // 首轮 HDR 成片仅白底、移除来源元数据（Heif10）。
            Self::Jpeg | Self::Heic | Self::Avif | Self::Heif10 => {
                AlphaHandling::FlattenOnLinearWhite
            }
        }
    }

    /// 格式全集，顺序稳定，供前端取表与遍历。前六种是 SDR，末位是 HDR。
    #[must_use]
    pub const fn all() -> [Self; 7] {
        [
            Self::Png,
            Self::Jpeg,
            Self::Tiff,
            Self::Heic,
            Self::Webp,
            Self::Avif,
            Self::Heif10,
        ]
    }

    /// 是否 HDR 成片目标（首轮只有 HEIF10）。
    #[must_use]
    pub const fn is_hdr(self) -> bool {
        matches!(self, Self::Heif10)
    }
}

/// 成片位深。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorDepth {
    Eight,
    Sixteen,
}

impl ColorDepth {
    #[must_use]
    pub const fn bits(self) -> u8 {
        match self {
            Self::Eight => 8,
            Self::Sixteen => 16,
        }
    }
}

/// 目标色彩空间。本轮为内置 sRGB 与 Display P3。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputColor {
    Srgb,
    DisplayP3,
}

impl OutputColor {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Srgb => "srgb",
            Self::DisplayP3 => "displayP3",
        }
    }
}

/// 没有 alpha 或选择不保留透明时的背景。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Background {
    /// 按线性白合成；JPEG 等无 alpha 容器必选。
    LinearWhite,
    /// 保留透明边缘。
    KeepAlpha,
}

impl Background {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LinearWhite => "linearWhite",
            Self::KeepAlpha => "keepAlpha",
        }
    }

    #[must_use]
    pub const fn alpha(self) -> AlphaHandling {
        match self {
            Self::LinearWhite => AlphaHandling::FlattenOnLinearWhite,
            Self::KeepAlpha => AlphaHandling::Keep,
        }
    }
}

/// 归一化后的编码规格。所有字段在预检时按能力表校验，接纳后冻结。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncodeSpec {
    pub format: EncodeFormat,
    pub depth: ColorDepth,
    pub color: OutputColor,
    pub background: Background,
    /// 有损质量 1..=100；无损格式忽略。
    pub quality: u8,
    /// 无损压缩级别 1..=9；有损格式忽略。
    pub compression: u8,
}

/// 尺寸模式。裁后像素矩形是唯一基准，其余模式都从它等比换算。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeMode {
    /// 保留裁后矩形。
    Original,
    /// 长边上限（像素）。
    MaxLongEdge(u32),
    /// 短边上限（像素）。
    MaxShortEdge(u32),
    /// 等比放入宽高框，两边都不超过上限。
    FitBox { width: u32, height: u32 },
    /// 两边同时乘以比例，千分比表示（`1000` 为原尺寸）。
    ScalePermille(u32),
}

/// 规格或尺寸不合法。稳定文案，供面板定位到具体原因，不含路径或像素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecError {
    /// 尺寸参数为零或数值非法。
    InvalidSize,
    /// 换算超出 `u32` 可表达范围。
    Overflow,
    /// 组合未在本轮开放。
    UnsupportedCombination,
    /// 质量不在 1..=100。
    QualityOutOfRange,
    /// 压缩级别不在 1..=9。
    CompressionOutOfRange,
}

/// 一种格式在本轮开放的组合与已知限制。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodecCapability {
    pub format: EncodeFormat,
    pub depths: &'static [ColorDepth],
    pub colors: &'static [OutputColor],
    pub backgrounds: &'static [Background],
    /// 是否有损质量可调。
    pub quality: bool,
    /// 是否有损压缩之外的压缩级别可调（PNG）。
    pub compression: bool,
    /// 是否支持写回四项拍摄参数白名单（本轮 JPEG/PNG 已验证，其余未接）。
    pub exif_write: bool,
    /// 已知硬上限，0 表示平台相关、由预检另报。
    pub max_dimension: u32,
    /// 未开放能力或平台限制的说明，空串表示本轮无限制。
    pub note: &'static str,
}

const BW: &[ColorDepth] = &[ColorDepth::Eight];
const BW16: &[ColorDepth] = &[ColorDepth::Eight, ColorDepth::Sixteen];
const SRGB: &[OutputColor] = &[OutputColor::Srgb];
const SRGB_P3: &[OutputColor] = &[OutputColor::Srgb, OutputColor::DisplayP3];
const WHITE: &[Background] = &[Background::LinearWhite];
const WHITE_ALPHA: &[Background] = &[Background::LinearWhite, Background::KeepAlpha];

/// 唯一能力表。预检、接纳、续跑与前端展示都读这一份。
#[must_use]
pub fn capability(format: EncodeFormat) -> CodecCapability {
    match format {
        EncodeFormat::Png => CodecCapability {
            format,
            depths: BW16,
            colors: SRGB_P3,
            backgrounds: WHITE_ALPHA,
            quality: false,
            compression: true,
            exif_write: true,
            max_dimension: 100_000,
            note: "",
        },
        EncodeFormat::Jpeg => CodecCapability {
            format,
            depths: BW,
            colors: SRGB_P3,
            backgrounds: WHITE,
            quality: true,
            compression: false,
            exif_write: true,
            max_dimension: 65_535,
            note: "",
        },
        EncodeFormat::Tiff => CodecCapability {
            format,
            depths: BW16,
            colors: SRGB_P3,
            backgrounds: WHITE_ALPHA,
            quality: false,
            compression: false,
            exif_write: false,
            max_dimension: 100_000,
            note: "单页分条无压缩 RGB(A)；复用旧 16 位三通道读入",
        },
        EncodeFormat::Heic => CodecCapability {
            format,
            depths: BW,
            colors: SRGB,
            backgrounds: WHITE,
            quality: true,
            compression: false,
            exif_write: false,
            max_dimension: 8_192,
            note: "系统 Image I/O；Display P3 待独立回读证实",
        },
        EncodeFormat::Webp => CodecCapability {
            format,
            depths: BW,
            colors: SRGB,
            backgrounds: WHITE_ALPHA,
            quality: true,
            compression: false,
            exif_write: false,
            max_dimension: 16_383,
            note: "系统只读，独立编码库写入；Display P3 待独立回读证实",
        },
        EncodeFormat::Avif => CodecCapability {
            format,
            depths: BW,
            colors: SRGB,
            backgrounds: WHITE,
            quality: true,
            compression: false,
            exif_write: false,
            max_dimension: 8_192,
            note: "系统 Image I/O；Display P3 与透明待独立回读证实",
        },
        EncodeFormat::Heif10 => CodecCapability {
            format,
            depths: BW,
            colors: SRGB,
            backgrounds: WHITE,
            quality: false,
            compression: false,
            exif_write: false,
            max_dimension: 8_192,
            note: "10 位 BT.2020 PQ HEIC；工作白 203 cd/m²，峰值 1000 cd/m²；仅白底、移除来源元数据",
        },
    }
}

/// 格式能力表，顺序与 [`EncodeFormat::all`] 一致（前六 SDR，末位 HDR）。
#[must_use]
pub fn capabilities() -> [CodecCapability; 7] {
    std::array::from_fn(|i| capability(EncodeFormat::all()[i]))
}

/// System codecs are exposed only when a small SDR encode succeeds on this host.
#[must_use]
pub fn encoder_available(format: EncodeFormat) -> bool {
    match format {
        EncodeFormat::Heic | EncodeFormat::Avif => {
            #[cfg(target_os = "macos")]
            {
                crate::bitmap_encode_apple::can_encode(format == EncodeFormat::Heic)
            }
            #[cfg(not(target_os = "macos"))]
            {
                false
            }
        }
        // V3-19：HEIF10 只在小样往返成功时开放（能力门）。
        EncodeFormat::Heif10 => {
            #[cfg(target_os = "macos")]
            {
                crate::can_encode_heif10()
            }
            #[cfg(not(target_os = "macos"))]
            {
                false
            }
        }
        _ => true,
    }
}

/// 按能力表校验一份编码规格。
///
/// # Errors
///
/// 组合未开放、质量或压缩越界时返回对应 [`SpecError`]。
pub fn validate(spec: &EncodeSpec) -> Result<(), SpecError> {
    let cap = capability(spec.format);
    if !(1..=100).contains(&spec.quality) {
        return Err(SpecError::QualityOutOfRange);
    }
    if !(1..=9).contains(&spec.compression) {
        return Err(SpecError::CompressionOutOfRange);
    }
    if !cap.depths.contains(&spec.depth)
        || !cap.colors.contains(&spec.color)
        || !cap.backgrounds.contains(&spec.background)
    {
        return Err(SpecError::UnsupportedCombination);
    }
    Ok(())
}

/// 按目标色域检查解析后的尺寸是否超过格式硬上限。
///
/// # Errors
///
/// 任一边超过能力表的 `max_dimension` 时返回 [`SpecError::Overflow`]。
pub fn check_dimension(format: EncodeFormat, size: (u32, u32)) -> Result<(), SpecError> {
    let max = capability(format).max_dimension;
    if max == 0 || size.0 > max || size.1 > max {
        return Err(SpecError::Overflow);
    }
    Ok(())
}

/// 就近取整、半值向上，最小一像素，并封顶到 `u32::MAX`。
fn round_clamp(value: f64) -> Result<u32, SpecError> {
    if !value.is_finite() || value > f64::from(u32::MAX) {
        return Err(SpecError::Overflow);
    }
    // 上界已收敛到 u32::MAX，非负且半值向上后再夹一次，三次 cast 都落在 u32 内。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    {
        let rounded = (value + 0.5).floor() as u64;
        Ok(rounded.clamp(1, u64::from(u32::MAX)) as u32)
    }
}

/// 把裁后画面矩形按尺寸模式换算为成片像素尺寸。
///
/// 禁止放大时倍率封顶为 1；显式放大只在 `allow_upscale` 为真时生效。`FitBox` 先算
/// 等比倍率再取整，最后夹回框内，保证两边都不超过上限。同一套规则供预览与出片共用。
///
/// # Errors
///
/// 尺寸参数为零、换算溢出时返回对应 [`SpecError`]。
pub fn resolve_extent(
    source: (u32, u32),
    mode: SizeMode,
    allow_upscale: bool,
) -> Result<(u32, u32), SpecError> {
    let (w, h) = source;
    if w == 0 || h == 0 {
        return Err(SpecError::InvalidSize);
    }
    let scale = match mode {
        SizeMode::Original => 1.0,
        SizeMode::MaxLongEdge(edge) => {
            if edge == 0 {
                return Err(SpecError::InvalidSize);
            }
            f64::from(edge) / f64::from(w.max(h))
        }
        SizeMode::MaxShortEdge(edge) => {
            if edge == 0 {
                return Err(SpecError::InvalidSize);
            }
            f64::from(edge) / f64::from(w.min(h))
        }
        SizeMode::FitBox { width, height } => {
            if width == 0 || height == 0 {
                return Err(SpecError::InvalidSize);
            }
            (f64::from(width) / f64::from(w)).min(f64::from(height) / f64::from(h))
        }
        SizeMode::ScalePermille(permille) => {
            if permille == 0 {
                return Err(SpecError::InvalidSize);
            }
            f64::from(permille) / 1000.0
        }
    };
    let scale = if allow_upscale { scale } else { scale.min(1.0) };
    let out_w = round_clamp(f64::from(w) * scale)?;
    let out_h = round_clamp(f64::from(h) * scale)?;
    let (out_w, out_h) = match mode {
        SizeMode::FitBox { width, height } => (out_w.min(width), out_h.min(height)),
        _ => (out_w, out_h),
    };
    Ok((out_w, out_h))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn spec(format: EncodeFormat) -> EncodeSpec {
        EncodeSpec {
            format,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: if format.alpha() == AlphaHandling::Keep {
                Background::KeepAlpha
            } else {
                Background::LinearWhite
            },
            quality: 90,
            compression: 6,
        }
    }

    #[test]
    fn formats_stable_names_and_extensions() {
        assert_eq!(
            EncodeFormat::all().map(EncodeFormat::as_str),
            ["png", "jpeg", "tiff", "heic", "webp", "avif", "heif10"]
        );
        assert_eq!(
            EncodeFormat::all().map(EncodeFormat::extension),
            ["png", "jpg", "tiff", "heic", "webp", "avif", "heic"]
        );
    }

    #[test]
    fn capability_table_closes_unproven_combinations() {
        let heic = capability(EncodeFormat::Heic);
        assert!(!heic.colors.contains(&OutputColor::DisplayP3));
        assert!(!heic.backgrounds.contains(&Background::KeepAlpha));
        let avif = capability(EncodeFormat::Avif);
        assert!(!avif.colors.contains(&OutputColor::DisplayP3));
        assert!(!avif.backgrounds.contains(&Background::KeepAlpha));
        let webp = capability(EncodeFormat::Webp);
        assert!(!webp.colors.contains(&OutputColor::DisplayP3));
        let tiff = capability(EncodeFormat::Tiff);
        assert!(tiff.depths.contains(&ColorDepth::Sixteen));
        assert!(tiff.backgrounds.contains(&Background::KeepAlpha));
    }

    #[test]
    fn validate_accepts_open_and_rejects_closed() {
        for format in EncodeFormat::all() {
            assert_eq!(validate(&spec(format)), Ok(()), "{format:?}");
        }
        let mut s = spec(EncodeFormat::Heic);
        s.color = OutputColor::DisplayP3;
        assert_eq!(validate(&s), Err(SpecError::UnsupportedCombination));
        let mut s = spec(EncodeFormat::Png);
        s.depth = ColorDepth::Sixteen;
        assert_eq!(validate(&s), Ok(()));
        let mut s = spec(EncodeFormat::Jpeg);
        s.background = Background::KeepAlpha;
        assert_eq!(validate(&s), Err(SpecError::UnsupportedCombination));
    }

    #[test]
    fn validate_range_bounds() {
        let mut s = spec(EncodeFormat::Jpeg);
        s.quality = 0;
        assert_eq!(validate(&s), Err(SpecError::QualityOutOfRange));
        s.quality = 101;
        assert_eq!(validate(&s), Err(SpecError::QualityOutOfRange));
        let mut s = spec(EncodeFormat::Png);
        s.compression = 10;
        assert_eq!(validate(&s), Err(SpecError::CompressionOutOfRange));
    }

    #[test]
    fn original_preserves_rectangle_and_rejects_empty() {
        assert_eq!(
            resolve_extent((3712, 5568), SizeMode::Original, false),
            Ok((3712, 5568))
        );
        assert_eq!(
            resolve_extent((0, 10), SizeMode::Original, false),
            Err(SpecError::InvalidSize)
        );
    }

    #[test]
    fn long_and_short_edge_scale_without_upscale() {
        assert_eq!(
            resolve_extent((4000, 3000), SizeMode::MaxLongEdge(2000), false),
            Ok((2000, 1500))
        );
        // 禁止放大：小图按原尺寸，不被拉到 2048。
        assert_eq!(
            resolve_extent((400, 300), SizeMode::MaxLongEdge(2048), false),
            Ok((400, 300))
        );
        // 显式放大：同一请求按倍率放大。
        assert_eq!(
            resolve_extent((400, 300), SizeMode::MaxLongEdge(2048), true),
            Ok((2048, 1536))
        );
        assert_eq!(
            resolve_extent((4000, 3000), SizeMode::MaxShortEdge(1500), false),
            Ok((2000, 1500))
        );
    }

    #[test]
    fn odd_edges_round_half_up_and_min_one_pixel() {
        // 1001×667 长边压到 500：高 333.167→333，宽 500。
        assert_eq!(
            resolve_extent((1001, 667), SizeMode::MaxLongEdge(500), false),
            Ok((500, 333))
        );
        // 细长图按 1000 倍率仍至少一像素。
        assert_eq!(
            resolve_extent((1, 1), SizeMode::ScalePermille(500), false),
            Ok((1, 1))
        );
        // 半值向上：3×3 缩到 50% → 1.5+0.5 向下取整为 2。
        assert_eq!(
            resolve_extent((3, 3), SizeMode::ScalePermille(500), false),
            Ok((2, 2))
        );
    }

    #[test]
    fn fit_box_never_exceeds_either_bound() {
        assert_eq!(
            resolve_extent(
                (4000, 3000),
                SizeMode::FitBox {
                    width: 1024,
                    height: 768
                },
                false
            ),
            Ok((1024, 768))
        );
        // 竖幅放入横框：等比后夹在框内，不放大。
        assert_eq!(
            resolve_extent(
                (300, 400),
                SizeMode::FitBox {
                    width: 1024,
                    height: 768
                },
                false
            ),
            Ok((300, 400))
        );
        // 放大后仍不越过任一边界。
        assert_eq!(
            resolve_extent(
                (300, 400),
                SizeMode::FitBox {
                    width: 640,
                    height: 480
                },
                true
            ),
            Ok((360, 480))
        );
    }

    #[test]
    fn scale_permille_and_zero_rejection() {
        assert_eq!(
            resolve_extent((2000, 1000), SizeMode::ScalePermille(750), false),
            Ok((1500, 750))
        );
        assert_eq!(
            resolve_extent((100, 100), SizeMode::ScalePermille(0), false),
            Err(SpecError::InvalidSize)
        );
        assert_eq!(
            resolve_extent((100, 100), SizeMode::MaxLongEdge(0), false),
            Err(SpecError::InvalidSize)
        );
        assert_eq!(
            resolve_extent(
                (100, 100),
                SizeMode::FitBox {
                    width: 0,
                    height: 100
                },
                false
            ),
            Err(SpecError::InvalidSize)
        );
    }

    #[test]
    fn dimension_check_uses_capability_limit() {
        assert_eq!(check_dimension(EncodeFormat::Heic, (4096, 4096)), Ok(()));
        assert_eq!(
            check_dimension(EncodeFormat::Heic, (8193, 1)),
            Err(SpecError::Overflow)
        );
        assert_eq!(check_dimension(EncodeFormat::Png, (50_000, 1)), Ok(()));
    }
    #[test]
    fn v318_encode_spec_json_contract_matches_frontend() {
        // 前端 buildEncodeSpec 用 camelCase 字段 + 小写枚举名，必须与 IO serde 一致。
        let json = r#"{"format":"png","depth":"eight","color":"srgb","background":"keepAlpha","quality":92,"compression":6}"#;
        let spec: EncodeSpec = serde_json::from_str(json).expect("解析前端规格");
        assert_eq!(spec.format, EncodeFormat::Png);
        assert_eq!(spec.depth, ColorDepth::Eight);
        assert_eq!(spec.color, OutputColor::Srgb);
        assert_eq!(spec.background, Background::KeepAlpha);
        assert_eq!(spec.quality, 92);
        assert_eq!(spec.compression, 6);
        // P3 + 白底也要能往返。
        let json2 = r#"{"format":"jpeg","depth":"eight","color":"displayP3","background":"linearWhite","quality":90,"compression":6}"#;
        let spec2: EncodeSpec = serde_json::from_str(json2).expect("解析 P3 规格");
        assert_eq!(spec2.color, OutputColor::DisplayP3);
        assert_eq!(spec2.background, Background::LinearWhite);
    }
}

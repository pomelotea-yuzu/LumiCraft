//! 只读字节 → 规范化工作图（任务 2.4／2.5／2.6 的端到端接缝）。
//!
//! 三段职责分开，便于分别证伪：
//! 1. [`inspect`]：只看字节，给出格式、尺寸、方向状态与色彩标签；
//! 2. [`normalize`]：按标签做色彩转换、按方向**至多一次**地校正像素；
//! 3. 预算与溢出检查全部在分配之前（V17）。
//!
//! 解码走 `image` 的 16-bit 通道，绝不先落 8-bit 再升精度（V06 的直接判据）。

use std::io::Cursor;

use image::{DynamicImage, ImageFormat as ImageCrateFormat, ImageReader};
use lumicraft_core::ExposurePlan;
use lumicraft_core::grid::Orientation;
use lumicraft_core::{WorkingImage, estimate_bytes};

use crate::declarations::{
    ColorDeclaration, MAX_METADATA_BYTES, inflate_icc_profile, png_declarations_slices,
};
use crate::error::{IoError, IoErrorCode, Stage};
use crate::icc::RgbProfile;
use crate::input::DEFAULT_MAX_SOURCE_BYTES;
use crate::probe::{Container, Probe, probe};

/// RGBA 每像素样本数。
const SAMPLES: usize = 4;
use crate::raw::{RawDeveloper, RawRequest, RawSettings};
use crate::source::{AppliedBy, ColorLabel, OrientationState, RawInfo, SourceRef, VersionTags};
use crate::tiff::{TiffImageInfo, TiffMeta, parse_tiff};
use crate::verify::VerifiedBytes;

/// 资源上限。默认值来自 1.2 的暂定预算，5.5 会用实测覆盖。
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_source_bytes: u64,
    pub max_pixels: u64,
    pub max_dimension: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            // 5568×3712 ≈ 20.7 MP，留足余量到 2 亿像素
            max_pixels: 200_000_000,
            max_dimension: 32_768,
            max_source_bytes: DEFAULT_MAX_SOURCE_BYTES,
        }
    }
}

/// 只读取判定所需的元数据块（IHDR/iCCP/sRGB/gAMA/cHRM/eXIf），不复制像素数据。
/// 截断块链与超过 [`MAX_METADATA_BYTES`] 的声明总量都在分配任何解析缓冲前拒绝。
type MetadataChunk<'a> = (&'a [u8], &'a [u8]);

/// 单张图参与判定的元数据块数量上限：块链本身按字节受限，但零长块可无限重复，
/// 收集视图前先按数量限额，避免声明解析缓冲脱离元数据预算。
const MAX_METADATA_CHUNKS: usize = 1024;

fn png_metadata_chunks(bytes: &[u8]) -> Result<Vec<MetadataChunk<'_>>, &'static str> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("PNG 块链不完整");
    }
    let mut off = 8usize;
    let mut out = Vec::new();
    let mut metadata_bytes = 0usize;
    while off + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
            as usize;
        let tag = &bytes[off + 4..off + 8];
        let start = off + 8;
        let end = start.checked_add(len).ok_or("PNG 块链不完整")?;
        if end + 4 > bytes.len() {
            return Err("PNG 块链不完整"); // 声明截断：交给上层报损坏
        }
        if matches!(
            tag,
            b"IHDR" | b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM" | b"eXIf"
        ) {
            metadata_bytes = metadata_bytes.saturating_add(len);
            if metadata_bytes > MAX_METADATA_BYTES {
                return Err("PNG 元数据超过上限");
            }
            if out.len() >= MAX_METADATA_CHUNKS {
                return Err("PNG 元数据块过多");
            }
            out.push((tag, &bytes[start..end]));
        }
        let is_iend = tag == b"IEND";
        off = end + 4;
        if is_iend {
            break;
        }
    }
    Ok(out)
}

/// PNG 定长头直接读出 IHDR：不遍历后续块、不复制 IDAT，供尺寸检查先行。
fn png_ihdr_size(bytes: &[u8]) -> Option<(u32, u32, u8, u8)> {
    if bytes.len() < 33 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if len < 13 {
        return None;
    }
    let ihdr = &bytes[16..29];
    Some((
        u32::from_be_bytes([ihdr[0], ihdr[1], ihdr[2], ihdr[3]]),
        u32::from_be_bytes([ihdr[4], ihdr[5], ihdr[6], ihdr[7]]),
        ihdr[8],
        ihdr[9],
    ))
}

fn jpeg_sof_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        let len = ((u16::from(bytes[i + 2]) << 8) | u16::from(bytes[i + 3])) as usize;
        // SOF0..SOF3, SOF5..SOF7, SOF9..SOF11, SOF13..SOF15
        let is_sof = (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            let h = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
            let w = u32::from(u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]));
            return Some((w, h));
        }
        if marker == 0xDA {
            return None;
        }
        if len < 2 {
            return None;
        }
        i += 2 + len;
    }
    None
}

fn versions() -> VersionTags {
    VersionTags {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: SOURCE_INTERPRETATION_VERSION.to_string(),
        raw_mapping: None,
        codec_policy: CODEC_POLICY_VERSION.to_string(),
    }
}

/// 源解释策略版本：方向／声明分流规则变化时要一起改（V11、V16）。
pub const SOURCE_INTERPRETATION_VERSION: &str = "1";
/// 编码策略版本（选型 §6）。
// `2`：交付编码不再对 alpha 通道套用 sRGB 传输曲线（`to_srgb8` 里的 `encode_alpha`）。
// 不透明图（alpha=1）在 1 与 2 下逐位相同，只有半透明样本的成片会变。
pub const CODEC_POLICY_VERSION: &str = "2";

/// 只看字节就得出源结论（不解压像素）。
///
/// # Errors
///
/// 认不出内容报 `unsupported_format`；结构截断报 `corrupt`；
/// 声明冲突／损坏／未覆盖分别落到 [`ColorLabel`] 的对应分支。
///
/// # Panics
///
/// HEIC 容器的探测结论缺失时 panic——那是 `probe` 的不变量被破坏，属于内部错误。
pub fn inspect(bytes: &VerifiedBytes, limits: &Limits) -> Result<SourceRef, IoError> {
    let p = probe(bytes.bytes());
    let (stored_size, color, orientation) = match p.container {
        Container::Png => {
            let (w, h, _depth, _ctype) = png_ihdr_size(bytes.bytes())
                .ok_or_else(|| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
            // 先查尺寸再遍历块与解析声明：超限图不复制块数据也不进入解压。
            check_dims(w, h, limits)?;
            let chunks = png_metadata_chunks(bytes.bytes())
                .map_err(|note| IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, note))?;
            let (_, verdict) = png_declarations_slices(&chunks);
            let orient = chunks
                .iter()
                .find(|(t, _)| *t == b"eXIf".as_slice())
                .and_then(|(_, payload)| parse_tiff(payload))
                .and_then(|m| m.orientation);
            ((w, h), verdict, orient)
        }
        Container::Jpeg => {
            let (w, h) = jpeg_sof_size(bytes.bytes()).ok_or_else(|| {
                IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, "找不到 JPEG SOF 段")
            })?;
            // V3-03/3.1：并入 APP1/EXIF 的 ColorSpace。ICC 存在时以其为准，
            // 缺失声明的 JPEG 由 EXIF 决定是否标为「EXIF 声明 sRGB」。
            let exif_cs = p.meta.as_ref().and_then(|m| m.color_space);
            let (_, verdict) =
                crate::declarations::jpeg_declarations_with_exif(bytes.bytes(), exif_cs);
            ((w, h), verdict, p.meta.as_ref().and_then(|m| m.orientation))
        }
        Container::Raw(_) => return inspect_raw(&p, bytes, limits),
        // V3-05/1.3：WebP/AVIF 静态主图经通用 Apple 位图适配层探测。
        Container::WebP | Container::Avif => return inspect_bitmap(&p, bytes, limits),
        Container::Heic => {
            // 探测结论在路由前先落地：结构损坏与不支持主项在此分流（C25-04）
            let verdict = p.heic.as_ref().expect("HEIC 探测必带结论");
            match verdict {
                crate::heif::HeicVerdict::Corrupt(reason) => {
                    return Err(IoError::with_note(
                        Stage::Decode,
                        IoErrorCode::Corrupt,
                        reason,
                    ));
                }
                crate::heif::HeicVerdict::Unsupported(reason) => {
                    return Err(IoError::with_note(
                        Stage::Decode,
                        IoErrorCode::UnsupportedFormat,
                        reason,
                    ));
                }
                crate::heif::HeicVerdict::StaticMaster(_) => {}
            }
            return inspect_heic(bytes, limits);
        }
        Container::Tiff => {
            let info = p.tiff_image.as_ref().ok_or_else(|| {
                IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, "TIFF IFD0 结构不完整")
            })?;
            return inspect_tiff(info, p.meta.as_ref(), bytes, limits);
        }
        Container::Unknown => {
            return Err(IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat));
        }
    };

    let (stored, h) = stored_size;
    check_dims(stored, h, limits)?;
    let state = match orientation {
        None => OrientationState::Missing,
        Some(v) => match Orientation::from_exif(v) {
            Ok(o) => OrientationState::Declared(o),
            Err(_) => OrientationState::Illegal(v),
        },
    };
    let effective = match state {
        OrientationState::Declared(o) => o.oriented_size(stored, h),
        // 缺失按 1 处理；非法值不猜尺寸，保持存储尺寸并在 normalize 处报错
        OrientationState::Missing | OrientationState::Illegal(_) => (stored, h),
    };
    Ok(SourceRef {
        identity: bytes.identity(),
        container: p.container,
        byte_len: bytes.len() as u64,
        stored_size: (stored, h),
        effective_size: effective,
        orientation: state,
        orientation_applied_by: AppliedBy::Pending,
        color: color_label(&color),
        raw: None,
        versions: versions(),
        input_profile: None,
        hdr: (p.container == Container::Jpeg)
            .then(|| probe_jpeg_hdr(bytes.bytes()))
            .flatten(),
    })
}

// ---- 平台读片适配层 ----
//
// `heic_apple` 只在 macOS 编译（见 lib.rs 的 `#[cfg(target_os = "macos")]`）。
// 这里把四类平台调用收敛成跨平台签名：macOS 委托给 Apple 图像层，其它平台
// 明确返回 `unsupported_format`，既不引用不存在的平台类型，也不伪造成功帧。
// 与 thumbnail.rs 的 `*_apple` 双实现保持同一模式。

#[derive(Debug, Clone)]
struct PlatformProbe {
    width: u32,
    height: u32,
    orientation: Option<u16>,
    icc: Option<Vec<u8>>,
    /// V3-19：HDR 分支探测结论（跨平台类型）。
    hdr: Option<crate::source::HdrDetection>,
}

#[derive(Debug, Clone)]
struct PlatformRaster {
    width: u32,
    height: u32,
    samples: Vec<u16>,
    icc: Option<Vec<u8>>,
}

#[cfg(target_os = "macos")]
fn probe_jpeg_hdr(bytes: &[u8]) -> Option<crate::source::HdrDetection> {
    crate::source::HdrDetection::select(
        None,
        false,
        crate::heic_apple::jpeg_has_iso_gain_map(bytes),
    )
}

#[cfg(not(target_os = "macos"))]
fn probe_jpeg_hdr(_bytes: &[u8]) -> Option<crate::source::HdrDetection> {
    None
}

#[cfg(target_os = "macos")]
fn probe_heic_platform(bytes: &[u8], limits: &Limits) -> Result<PlatformProbe, IoError> {
    let info = crate::heic_apple::AppleHeicReader.probe(bytes, limits)?;
    let mut hdr = crate::source::HdrDetection::select(
        info.color_space_name.as_deref(),
        info.has_apple_gain_map,
        info.has_iso_gain_map,
    );
    if let Some(info) = hdr.as_mut()
        && info.branch != lumicraft_core::HdrBranch::PqMaster
        && !crate::heic_apple::macos_at_least(14)
    {
        info.expandable = false;
        info.reason = "此系统只能读取 SDR 基底".into();
    }
    Ok(PlatformProbe {
        width: info.native_size.0,
        height: info.native_size.1,
        orientation: info.orientation,
        icc: info.icc,
        hdr,
    })
}

#[cfg(not(target_os = "macos"))]
fn probe_heic_platform(_bytes: &[u8], _limits: &Limits) -> Result<PlatformProbe, IoError> {
    Err(IoError::with_note(
        Stage::Decode,
        IoErrorCode::UnsupportedFormat,
        "HEIC 需 Apple 平台读片层，本平台不支持",
    ))
}

#[cfg(target_os = "macos")]
fn probe_bitmap_platform(bytes: &[u8], limits: &Limits) -> Result<PlatformProbe, IoError> {
    let info = crate::heic_apple::AppleBitmapReader.probe(bytes, limits)?;
    Ok(PlatformProbe {
        width: info.native_size.0,
        height: info.native_size.1,
        orientation: info.orientation,
        icc: info.icc,
        hdr: None,
    })
}

#[cfg(not(target_os = "macos"))]
fn probe_bitmap_platform(_bytes: &[u8], _limits: &Limits) -> Result<PlatformProbe, IoError> {
    Err(IoError::with_note(
        Stage::Decode,
        IoErrorCode::UnsupportedFormat,
        "WebP/AVIF 需 Apple 平台读片层，本平台不支持",
    ))
}

#[cfg(target_os = "macos")]
fn decode_heic_platform(bytes: &[u8], limits: &Limits) -> Result<PlatformRaster, IoError> {
    let out = crate::heic_apple::AppleHeicReader.decode(bytes, limits)?;
    Ok(PlatformRaster {
        width: out.width,
        height: out.height,
        samples: out.samples,
        icc: out.icc,
    })
}

#[cfg(not(target_os = "macos"))]
fn decode_heic_platform(_bytes: &[u8], _limits: &Limits) -> Result<PlatformRaster, IoError> {
    Err(IoError::with_note(
        Stage::Decode,
        IoErrorCode::UnsupportedFormat,
        "HEIC 需 Apple 平台读片层，本平台不支持",
    ))
}

/// V3-19：HDR 浮点展开的平台接缝。macOS 委托 Core Image expandToHDR，
/// 其它平台返回不支持（不伪造 HDR 帧）。
#[cfg(target_os = "macos")]
fn decode_hdr_float_platform(
    bytes: &[u8],
    limits: &Limits,
) -> Result<(u32, u32, Vec<f32>), IoError> {
    let out = crate::heic_apple::AppleHeicReader.decode_hdr_float(bytes, limits)?;
    Ok((out.width, out.height, out.samples))
}

#[cfg(not(target_os = "macos"))]
fn decode_hdr_float_platform(
    _bytes: &[u8],
    _limits: &Limits,
) -> Result<(u32, u32, Vec<f32>), IoError> {
    Err(IoError::with_note(
        Stage::Decode,
        IoErrorCode::UnsupportedFormat,
        "HDR 展开需 Apple 平台，本平台不支持",
    ))
}

#[cfg(target_os = "macos")]
fn decode_bitmap_platform(bytes: &[u8], limits: &Limits) -> Result<PlatformRaster, IoError> {
    let out = crate::heic_apple::AppleBitmapReader.decode(bytes, limits)?;
    Ok(PlatformRaster {
        width: out.width,
        height: out.height,
        samples: out.samples,
        icc: out.icc,
    })
}

#[cfg(not(target_os = "macos"))]
fn decode_bitmap_platform(_bytes: &[u8], _limits: &Limits) -> Result<PlatformRaster, IoError> {
    Err(IoError::with_note(
        Stage::Decode,
        IoErrorCode::UnsupportedFormat,
        "WebP/AVIF 需 Apple 平台读片层，本平台不支持",
    ))
}

/// HEIC 的源结论来自平台主项属性（C25 T03、D2）。
///
/// 尺寸、方向与色彩解释都取自**同一主项索引**；ICC 字节由平台色彩空间给出，
/// 转换仍在规范化层用本仓库的 ICC 机制完成。
fn inspect_heic(bytes: &VerifiedBytes, limits: &Limits) -> Result<SourceRef, IoError> {
    let info = probe_heic_platform(bytes.bytes(), limits)?;
    let color = match &info.icc {
        Some(icc) => crate::declarations::classify_profile(icc).to_label(),
        // D2：不能独立按 SDR 解释的输入明确拒绝，不当作无配置 JPEG
        None => ColorLabel::Unsupported {
            reason: "主项没有可核实的 ICC 色彩声明",
        },
    };
    let state = match info.orientation {
        None => OrientationState::Missing,
        Some(v) => match Orientation::from_exif(v) {
            Ok(o) => OrientationState::Declared(o),
            Err(_) => OrientationState::Illegal(v),
        },
    };
    let (sw, sh) = (info.width, info.height);
    check_dims(sw, sh, limits)?;
    let effective = match state {
        OrientationState::Declared(o) => o.oriented_size(sw, sh),
        _ => (sw, sh),
    };
    Ok(SourceRef {
        identity: bytes.identity(),
        container: Container::Heic,
        byte_len: bytes.len() as u64,
        stored_size: (sw, sh),
        effective_size: effective,
        orientation: state,
        orientation_applied_by: AppliedBy::Pending,
        color,
        raw: None,
        versions: versions(),
        input_profile: None,
        hdr: info.hdr,
    })
}

/// WebP/AVIF 的源结论（V3-05/1.3）：尺寸与方向取自 Apple 位图适配层的同一主项，
/// 色彩解释按容器分别判定：
/// - WebP：只认文件内的 ICCP chunk；没有声明就按「假定 sRGB」，不把平台补出的
///   sRGB 色彩空间冒充文件声明（R4）。
/// - AVIF：nclx 声明由平台解析为可核实的 ICC，按 ICC 转换；拿不到按不支持拒绝。
fn inspect_bitmap(p: &Probe, bytes: &VerifiedBytes, limits: &Limits) -> Result<SourceRef, IoError> {
    let info = probe_bitmap_platform(bytes.bytes(), limits)?;
    let color = match p.container {
        Container::WebP => match webp_icc(bytes.bytes()) {
            Some(icc) => crate::declarations::classify_profile(icc).to_label(),
            None => ColorLabel::AssumedSrgb,
        },
        Container::Avif => match &info.icc {
            Some(icc) => crate::declarations::classify_profile(icc).to_label(),
            None => ColorLabel::Unsupported {
                reason: "AVIF 没有可核实的色彩声明（nclx/ICC）",
            },
        },
        _ => unreachable!("inspect_bitmap 只处理 WebP/AVIF"),
    };
    let state = match info.orientation {
        None => OrientationState::Missing,
        Some(v) => match Orientation::from_exif(v) {
            Ok(o) => OrientationState::Declared(o),
            Err(_) => OrientationState::Illegal(v),
        },
    };
    let (sw, sh) = (info.width, info.height);
    check_dims(sw, sh, limits)?;
    let effective = match state {
        OrientationState::Declared(o) => o.oriented_size(sw, sh),
        _ => (sw, sh),
    };
    Ok(SourceRef {
        identity: bytes.identity(),
        container: p.container,
        byte_len: bytes.len() as u64,
        stored_size: (sw, sh),
        effective_size: effective,
        orientation: state,
        orientation_applied_by: AppliedBy::Pending,
        color,
        raw: None,
        versions: versions(),
        input_profile: None,
        hdr: None,
    })
}

/// 从 WebP 的 RIFF chunk 链里取 ICCP payload（原始 ICC 字节）。没有则返回 `None`。
/// 有界遍历，chunk 越界即停（探测阶段已核对过 RIFF 结构）。
fn webp_icc(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    let declared = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let riff_end = usize::try_from(declared)
        .ok()
        .and_then(|n| n.checked_add(8))
        .map_or(bytes.len(), |end| end.min(bytes.len()));
    let mut off = 12usize;
    for _ in 0..32 {
        if off + 8 > riff_end {
            break;
        }
        let kind = [bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]];
        let size = u32::from_le_bytes([
            bytes[off + 4],
            bytes[off + 5],
            bytes[off + 6],
            bytes[off + 7],
        ]);
        let payload = off + 8;
        let end = usize::try_from(size)
            .ok()
            .and_then(|n| payload.checked_add(n))
            .is_some_and(|e| e <= riff_end);
        if !end {
            break;
        }
        if kind == *b"ICCP" {
            return bytes.get(payload..payload + size as usize);
        }
        off = payload + size as usize + (size as usize & 1);
    }
    None
}

/// TIFF 的源结论来自 IFD0 结构（C25 T04、D2）。
///
/// 只接受 T01 锁定的变体：单主图、无压缩、RGB、3 通道、16 位无符号整数、chunky。
/// 偏离即明确拒绝，不静默放宽；无 ICC 时按 sRGB 假设（与无声明 JPEG 同语义）。
fn inspect_tiff(
    info: &TiffImageInfo,
    meta: Option<&TiffMeta>,
    bytes: &VerifiedBytes,
    limits: &Limits,
) -> Result<SourceRef, IoError> {
    let unsupported =
        |why: &'static str| IoError::with_note(Stage::Decode, IoErrorCode::UnsupportedFormat, why);
    if info.next_ifd != 0 {
        return Err(unsupported("多页 TIFF 不在已测变体"));
    }
    if !info.sub_ifds.is_empty() {
        return Err(unsupported("子 IFD 结构不在已测变体"));
    }
    if info.photometric != 2 {
        return Err(unsupported("仅支持 RGB 主图（Photometric=2）"));
    }
    if info.compression != 1 {
        return Err(unsupported("仅支持无压缩 TIFF"));
    }
    // V3-18：单页无压缩 RGB(A) 的 8/16 位成片必须能在应用内重开。
    // 3 通道＝RGB，4 通道＝RGB + 非预乘 alpha（ExtraSamples 已在编码端写出）。
    if !matches!(info.samples_per_pixel, 3 | 4) {
        return Err(unsupported("仅支持 3/4 通道 RGB(A)，不猜通道语义"));
    }
    if info.planar_config != 1 {
        return Err(unsupported("仅支持 chunky 排布"));
    }
    if info.bits_per_sample.len() != usize::from(info.samples_per_pixel) {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::Corrupt,
            "BitsPerSample 数量与通道数不符",
        ));
    }
    let depth = info.bits_per_sample[0];
    if !matches!(depth, 8 | 16) || info.bits_per_sample.iter().any(|b| *b != depth) {
        return Err(unsupported("仅支持各通道一致的无符号 8/16 位样本"));
    }
    if let Some(fmt) = &info.sample_format
        && fmt.iter().any(|v| *v != 1)
    {
        return Err(unsupported("样本格式不在已测变体（仅无符号整数）"));
    }
    let color = match &info.icc {
        Some(icc) => crate::declarations::classify_profile(icc).to_label(),
        None => ColorLabel::AssumedSrgb,
    };
    let state = match meta.and_then(|m| m.orientation) {
        None => OrientationState::Missing,
        Some(v) => match Orientation::from_exif(v) {
            Ok(o) => OrientationState::Declared(o),
            Err(_) => OrientationState::Illegal(v),
        },
    };
    check_dims(info.width, info.height, limits)?;
    let effective = match state {
        OrientationState::Declared(o) => o.oriented_size(info.width, info.height),
        _ => (info.width, info.height),
    };
    Ok(SourceRef {
        identity: bytes.identity(),
        container: Container::Tiff,
        byte_len: bytes.len() as u64,
        stored_size: (info.width, info.height),
        effective_size: effective,
        orientation: state,
        orientation_applied_by: AppliedBy::Pending,
        color,
        raw: None,
        versions: versions(),
        input_profile: None,
        hdr: None,
    })
}

/// RAW 的源结论只来自显影适配器（任务 3.1、V07）。
///
/// 尺寸、方向、解码器版本与中性基准都由适配器给出；缺厂商 UTI 或平台没有后端时在这里
/// 就得到稳定错误，**不会**改走通用 ImageIO——1.4 实测那条路会把 NEF 解成一张缩略图而且
/// 不报错。
fn inspect_raw(p: &Probe, bytes: &VerifiedBytes, limits: &Limits) -> Result<SourceRef, IoError> {
    let exif_orientation = p.meta.as_ref().and_then(|m| m.orientation);
    let req = RawRequest {
        bytes,
        container: p.container,
        settings: RawSettings::default(),
        limits,
        exif_orientation,
    };
    let info = crate::raw::platform_developer().probe(&req)?;
    let state = match exif_orientation {
        None => OrientationState::Missing,
        Some(v) => match Orientation::from_exif(v) {
            Ok(o) => OrientationState::Declared(o),
            Err(_) => OrientationState::Illegal(v),
        },
    };
    Ok(SourceRef {
        identity: bytes.identity(),
        container: p.container,
        byte_len: bytes.len() as u64,
        stored_size: info.native_size,
        effective_size: info.rendered_size,
        orientation: state,
        // 显影像素已由适配器转向，规范化层不得再动
        orientation_applied_by: AppliedBy::Adapter,
        color: ColorLabel::RawNative,
        raw: Some(RawInfo {
            uti: info.uti,
            decoder_version: info.decoder_version,
            make: p.meta.as_ref().and_then(|m| m.make.clone()),
            model: p.meta.as_ref().and_then(|m| m.model.clone()),
            native_size: info.native_size,
            develop_caps: info.develop_caps,
            neutral: info.neutral,
            // V3-04/2.3：只有 DNG 明确带合法的 AsShotWhiteXY（拍摄白点）时才标 AsShot；
            // 缺记录/损坏/非 DNG 一律 Estimated，不臆造拍摄白平衡依据。
            wb_basis: if crate::tiff::dng_as_shot_white_xy(bytes.bytes()).is_some() {
                lumicraft_core::WhiteBalanceBasis::AsShot
            } else {
                lumicraft_core::WhiteBalanceBasis::Estimated
            },
            lens_model: p.meta.as_ref().and_then(|m| m.lens_model.clone()),
            shooting: crate::exif::shooting_meta_from_tiff(bytes.bytes()).unwrap_or_default(),
        }),
        versions: raw_versions(),
        input_profile: None,
        hdr: None,
    })
}

/// RAW 源要带上参数映射版本，缓存身份才能区分映射前后（选型 §7）。
fn raw_versions() -> VersionTags {
    VersionTags {
        raw_mapping: Some(crate::raw::RAW_MAPPING_VERSION.to_string()),
        ..versions()
    }
}

fn color_label(d: &ColorDeclaration) -> ColorLabel {
    d.to_label()
}

fn check_dims(w: u32, h: u32, limits: &Limits) -> Result<(), IoError> {
    if w == 0 || h == 0 {
        return Err(IoError::with_note(
            Stage::Geometry,
            IoErrorCode::InvalidRegion,
            "图像尺寸为 0",
        ));
    }
    if w > limits.max_dimension || h > limits.max_dimension {
        return Err(IoError::with_note(
            Stage::Budget,
            IoErrorCode::MemoryBudget,
            "单边尺寸超出上限",
        ));
    }
    let pixels = u64::from(w)
        .checked_mul(u64::from(h))
        .ok_or_else(|| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))?;
    if pixels > limits.max_pixels {
        return Err(IoError::with_note(
            Stage::Budget,
            IoErrorCode::MemoryBudget,
            "像素总数超出预算",
        ));
    }
    // 分配前就算清工作缓冲字节：让溢出在拿到内存之前发生
    estimate_bytes(w, h)
        .map_err(|_| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))?;
    Ok(())
}

/// Uncompressed chunky RGB16 (C25's covered TIFF class) can be read a
/// strip at a time. Never create both a full RGB16 decode and a full RGBA16
/// widening copy. Other layouts keep the existing validated reader.
fn striped_rgb16_tiff(
    source: &SourceRef,
    bytes: &VerifiedBytes,
    limits: &Limits,
) -> Result<Option<WorkingImage>, IoError> {
    use tiff::decoder::{ChunkType, Decoder, DecodingResult};
    use tiff::tags::Tag;
    let invalid = || IoError::new(Stage::Decode, IoErrorCode::Corrupt);
    let budget = || IoError::new(Stage::Budget, IoErrorCode::MemoryBudget);
    let mut reader = Decoder::new(Cursor::new(bytes.bytes())).map_err(|_| invalid())?;
    let (width, height) = reader.dimensions().map_err(|_| invalid())?;
    if (width, height) != source.stored_size {
        return Err(invalid());
    }
    if reader.get_chunk_type() != ChunkType::Strip
        || reader.colortype().map_err(|_| invalid())? != tiff::ColorType::RGB(16)
        || reader
            .find_tag_unsigned::<u16>(Tag::Compression)
            .map_err(|_| invalid())?
            .unwrap_or(1)
            != 1
        || reader
            .find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
            .map_err(|_| invalid())?
            .unwrap_or(1)
            != 1
        || reader
            .find_tag_unsigned_vec::<u16>(Tag::SampleFormat)
            .map_err(|_| invalid())?
            .is_some_and(|values| values.iter().any(|v| *v != 1))
    {
        return Ok(None);
    }
    let strip_rows = reader
        .find_tag_unsigned::<u32>(Tag::RowsPerStrip)
        .map_err(|_| invalid())?
        .unwrap_or(height);
    if strip_rows == 0 {
        return Err(invalid());
    }
    let strip_bytes = usize::try_from(u64::from(width) * u64::from(strip_rows.min(height)) * 6)
        .map_err(|_| budget())?;
    // Large single-strip files retain the existing codec behavior. On the
    // bounded path both the typed strip and codec scratch fit the sample grant.
    if strip_bytes > 4 * 1024 * 1024 || strip_rows >= height {
        return Ok(None);
    }
    let mut strip_limits = tiff::decoder::Limits::default();
    strip_limits.decoding_buffer_size = strip_bytes;
    strip_limits.intermediate_buffer_size = strip_bytes;
    let mut reader = reader.with_limits(strip_limits);
    let count = reader.strip_count().map_err(|_| invalid())?;
    if count != height.div_ceil(strip_rows) {
        return Err(invalid());
    }
    let rotation = match (source.orientation, source.orientation_applied_by) {
        (OrientationState::Declared(o), AppliedBy::Pending) => o,
        _ => Orientation::Normal,
    };
    let (cw, ch) = rotation.oriented_size(width, height);
    let profile = if matches!(&source.color, ColorLabel::Icc { .. }) {
        Some(profile_from_bytes(bytes.bytes(), source.container)?)
    } else {
        None
    };
    let mut out = WorkingImage::with_limits(cw, ch, limits.max_pixels).map_err(|_| budget())?;
    let mut row_storage = DecodingResult::U16(Vec::new());
    for strip in 0..count {
        let first = strip * strip_rows;
        let rows = (height - first).min(strip_rows);
        reader
            .read_chunk_to_buffer(&mut row_storage, strip, width as usize * 6)
            .map_err(|_| invalid())?;
        let DecodingResult::U16(values) = &row_storage else {
            return Err(invalid());
        };
        if values.len() != width as usize * rows as usize * 3 {
            return Err(invalid());
        }
        for (i, pixel) in values.as_chunks::<3>().0.iter().enumerate() {
            let x = u32::try_from(i % width as usize).map_err(|_| invalid())?;
            let y = first + u32::try_from(i / width as usize).map_err(|_| invalid())?;
            let (cx, cy) = rotation.stored_to_canonical(x, y, width, height);
            let [red, green, blue] = rgb16_to_working(profile.as_ref(), *pixel);
            if !out.set_pixel(cx, cy, [red, green, blue, 1.0]) {
                return Err(invalid());
            }
        }
    }
    Ok(Some(out))
}

fn rgb16_to_working(profile: Option<&RgbProfile>, rgb: [u16; 3]) -> [f32; 3] {
    match profile {
        Some(p) => p.code16_to_linear_srgb(rgb),
        None => rgb.map(|code| crate::icc::srgb_eotf(f32::from(code) / 65535.0)),
    }
}

fn decode_to_rgba16(bytes: &[u8], container: Container) -> Result<(u32, u32, Vec<u16>), IoError> {
    let guessed = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
    // 用内容决定解码器：后缀完全不参与
    let expect = match container {
        Container::Png => Some(ImageCrateFormat::Png),
        Container::Jpeg => Some(ImageCrateFormat::Jpeg),
        // C25：已测 16-bit 无压缩 RGB 变体走 Rust 侧解码，16 位样本原样保留
        Container::Tiff => Some(ImageCrateFormat::Tiff),
        // 关键守卫：ImageIO 一类通用解码器能"成功"解出 NEF 的内嵌预览（1.4 实测
        // type = public.tiff、160×120、无错误）。所以 RAW 必须在进解码器之前就被拒，
        // 而不是指望它报错。
        Container::Raw(_) => {
            return Err(IoError::with_note(
                Stage::Decode,
                IoErrorCode::UnsupportedFormat,
                "RAW 必须经显影适配器，不能按普通图解码",
            ));
        }
        // HEIC 必须经平台适配层（主项索引 + 源色彩空间码值），不走通用猜测解码
        Container::Heic => {
            return Err(IoError::with_note(
                Stage::Decode,
                IoErrorCode::UnsupportedFormat,
                "HEIC 必须经读片适配层，不能按普通图解码",
            ));
        }
        // WebP/AVIF 同样走 Apple 位图适配层：统一非预乘样本与方向语义。
        Container::WebP | Container::Avif => {
            return Err(IoError::with_note(
                Stage::Decode,
                IoErrorCode::UnsupportedFormat,
                "WebP/AVIF 必须经读片适配层，不能按普通图解码",
            ));
        }
        Container::Unknown => {
            return Err(IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat));
        }
    };
    if let (Some(exp), Some(got)) = (expect, guessed.format())
        && exp != got
    {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::Corrupt,
            "内容声明的格式与实际解出的格式不一致",
        ));
    }
    let img = guessed
        .decode()
        .map_err(|_| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
    // 16-bit 通道：8-bit 源会精确放大（×257），16-bit 源原样保留——绝不先降到 8-bit
    let rgba = match img {
        DynamicImage::ImageRgba16(i) => i,
        other => other.into_rgba16(),
    };
    Ok((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// 把源规范化到扩展线性 sRGB 工作图（默认预算）。
///
/// # Errors
///
/// 方向非法、声明不可解释、解码失败或超预算时报对应阶段的错误。
pub fn normalize(source: &SourceRef, bytes: &VerifiedBytes) -> Result<WorkingImage, IoError> {
    normalize_with(source, bytes, &Limits::default())
}

/// 普通图的源 profile 解析（V3-03/3.2）。
///
/// 有嵌入 ICC 时永远按 ICC（可靠声明优先）；否则若该源允许手动覆盖且当前版本指定了
/// 输入配置，就按内建 sRGB／Display P3 解释同一组码值；其余情况沿用无 profile
/// （即假定 sRGB 的 `srgb_eotf` 路径）。RAW／HEIC 不走这里。
fn profile_for_decode(
    source: &SourceRef,
    bytes: &VerifiedBytes,
) -> Result<Option<RgbProfile>, IoError> {
    if matches!(source.color, ColorLabel::Icc { .. }) {
        return Ok(Some(profile_from_bytes(bytes.bytes(), source.container)?));
    }
    if source.profile_override_applies() {
        return Ok(match source.input_profile {
            Some(lumicraft_core::InputProfile::Srgb) | None => None,
            Some(lumicraft_core::InputProfile::DisplayP3) => Some(RgbProfile::display_p3()),
        });
    }
    Ok(None)
}

/// V3-19：把 HDR 展开的扩展线性浮点样本规范化为工作图。
///
/// 展开结果已经是目标线性 sRGB 的工作白归一尺度，不再做 ICC 转换；
/// 方向只应用一次（与 SDR 路径同一 `AppliedBy::Pending` 语义）。
/// # Errors
/// 展开失败、尺寸与探测不符、方向非法或超预算时报错。
fn normalize_hdr(
    source: &SourceRef,
    bytes: &VerifiedBytes,
    limits: &Limits,
) -> Result<WorkingImage, IoError> {
    if let OrientationState::Illegal(_) = source.orientation {
        return Err(IoError::with_note(
            Stage::Geometry,
            IoErrorCode::InvalidOrientation,
            "显式非法方向值",
        ));
    }
    let (w, h, samples) = decode_hdr_float_platform(bytes.bytes(), limits)?;
    if (w, h) != source.stored_size {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::Corrupt,
            "HDR 展开尺寸与探测尺寸不符",
        ));
    }
    let rotation = match (source.orientation, source.orientation_applied_by) {
        (OrientationState::Declared(o), AppliedBy::Pending) if o != Orientation::Normal => Some(o),
        _ => None,
    };
    let (cw, ch) = rotation.map_or((w, h), |orientation| orientation.oriented_size(w, h));
    let mut work = WorkingImage::with_limits(cw, ch, limits.max_pixels)
        .map_err(|_| IoError::new(Stage::Budget, IoErrorCode::MemoryBudget))?;
    let stride = work.stride();
    let out = work.as_slice_mut();
    if let Some(orientation) = rotation {
        for canonical_y in 0..ch {
            for canonical_x in 0..cw {
                let (sx, sy) = orientation.canonical_to_stored(canonical_x, canonical_y, cw, ch);
                let src = (sy as usize * w as usize + sx as usize) * SAMPLES;
                let dst = canonical_y as usize * stride + canonical_x as usize * SAMPLES;
                out[dst..dst + SAMPLES].copy_from_slice(&samples[src..src + SAMPLES]);
            }
        }
    } else {
        let row = cw as usize * SAMPLES;
        for (output, input) in out.chunks_exact_mut(stride).zip(samples.chunks_exact(row)) {
            output[..row].copy_from_slice(input);
        }
    }
    drop(samples);
    work.normalize_fully_transparent();
    Ok(work)
}

/// [`normalize`] 的预算显式版：RAW 的 300 MiB 级工作缓冲必须按调用方上限收账（V17、5.5）。
///
/// # Errors
///
/// 与 [`normalize`] 相同。
#[allow(
    clippy::too_many_lines,
    reason = "解码分派按容器逐类核对尺寸、色彩与方向，顺序即正确性"
)]
pub fn normalize_with(
    source: &SourceRef,
    bytes: &VerifiedBytes,
    limits: &Limits,
) -> Result<WorkingImage, IoError> {
    if let OrientationState::Illegal(_) = source.orientation {
        return Err(IoError::with_note(
            Stage::Geometry,
            IoErrorCode::InvalidOrientation,
            "显式非法方向值",
        ));
    }
    if !source.color.is_actionable() && !source.hdr.as_ref().is_some_and(|info| info.expandable) {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::UnsupportedColor,
            "声明未通过分流，拒绝进入工作空间",
        ));
    }
    if source.container.is_raw() {
        return develop_raw_with(source, bytes, limits, RawSettings::default());
    }
    // V3-19：可展开的 HDR 源走系统展开路径，直接得到扩展线性工作图；
    // 超白与负通道原样保留，不走 SDR 的 RGBA16→ICC 转换。屏幕能力不参与这里。
    if source.is_hdr()
        && source.hdr.as_ref().is_some_and(|h| h.expandable)
        && matches!(source.container, Container::Heic | Container::Jpeg)
    {
        return normalize_hdr(source, bytes, limits);
    }
    if source.container == Container::Tiff
        && let Some(work) = striped_rgb16_tiff(source, bytes, limits)?
    {
        return Ok(work);
    }
    // HEIC 主项经平台适配层解码：样本是**源色彩空间码值**，ICC 由同一主项给出
    // （D2：平台已应用的变换由适配层记录；这里的变换全部来自源声明）
    let (w, h, samples, profile) = if source.container == Container::Heic {
        let out = decode_heic_platform(bytes.bytes(), limits)?;
        if (out.width, out.height) != source.stored_size {
            return Err(IoError::with_note(
                Stage::Decode,
                IoErrorCode::Corrupt,
                "解码尺寸与探测尺寸不符",
            ));
        }
        let profile = match &source.color {
            ColorLabel::Icc { .. } => {
                let Some(icc) = &out.icc else {
                    return Err(IoError::with_note(
                        Stage::Decode,
                        IoErrorCode::UnsupportedColor,
                        "声明为 ICC 但主项没有可转换的 profile",
                    ));
                };
                Some(RgbProfile::parse(icc)?)
            }
            _ => None,
        };
        (out.width, out.height, out.samples, profile)
    } else if matches!(source.container, Container::WebP | Container::Avif) {
        // V3-05/1.3：WebP/AVIF 经通用适配层解码（非预乘样本）。
        let out = decode_bitmap_platform(bytes.bytes(), limits)?;
        if (out.width, out.height) != source.stored_size {
            return Err(IoError::with_note(
                Stage::Decode,
                IoErrorCode::Corrupt,
                "解码尺寸与探测尺寸不符",
            ));
        }
        let profile = match &source.color {
            ColorLabel::Icc { .. } => {
                // WebP 的 ICC 来自文件 ICCP；AVIF 的来自适配层（nclx 解析结果）。
                let icc = if source.container == Container::WebP {
                    webp_icc(bytes.bytes())
                } else {
                    out.icc.as_deref()
                };
                let Some(icc) = icc else {
                    return Err(IoError::with_note(
                        Stage::Decode,
                        IoErrorCode::UnsupportedColor,
                        "声明为 ICC 但没有可转换的 profile",
                    ));
                };
                Some(RgbProfile::parse(icc)?)
            }
            _ => None,
        };
        (out.width, out.height, out.samples, profile)
    } else {
        let (w, h, samples) = decode_to_rgba16(bytes.bytes(), source.container)?;
        if (w, h) != source.stored_size {
            return Err(IoError::with_note(
                Stage::Decode,
                IoErrorCode::Corrupt,
                "解码尺寸与探测尺寸不符",
            ));
        }
        let profile = profile_for_decode(source, bytes)?;
        (w, h, samples, profile)
    };

    // 方向只应用一次：适配器已转过的输入直接按存储方向使用，禁止双转
    let rotation = match (source.orientation, source.orientation_applied_by) {
        (OrientationState::Declared(o), AppliedBy::Pending) if o != Orientation::Normal => Some(o),
        _ => None,
    };
    let (cw, ch) = rotation.map_or((w, h), |orientation| orientation.oriented_size(w, h));
    // 唯一一幅方向后浮点图：直接从存储方向样本按显示次序取值，不先建原方向再旋转
    let mut work = WorkingImage::with_limits(cw, ch, limits.max_pixels)
        .map_err(|_| IoError::new(Stage::Budget, IoErrorCode::MemoryBudget))?;
    let out = work.as_slice_mut();
    let convert = |codes: &[u16]| -> [f32; 4] {
        let [red, green, blue] = rgb16_to_working(profile.as_ref(), [codes[0], codes[1], codes[2]]);
        [red, green, blue, f32::from(codes[3]) / 65535.0]
    };
    match rotation {
        Some(orientation) => {
            for canonical_y in 0..ch {
                for canonical_x in 0..cw {
                    let (source_x, source_y) =
                        orientation.canonical_to_stored(canonical_x, canonical_y, cw, ch);
                    let index = (source_y as usize * w as usize + source_x as usize) * SAMPLES;
                    let target =
                        (canonical_y as usize * cw as usize + canonical_x as usize) * SAMPLES;
                    out[target..target + SAMPLES]
                        .copy_from_slice(&convert(&samples[index..index + SAMPLES]));
                }
            }
        }
        None => {
            // 样本数固定是 4 的倍数（RGBA），用 chunks 即可
            // 样本数恒为 4 的倍数（RGBA），chunks 的语义与既有实现一致
            for (dst, px) in out.chunks_mut(SAMPLES).zip(samples.chunks(SAMPLES)) {
                dst.copy_from_slice(&convert(px));
            }
        }
    }
    // 原生 RGBA16 样本到此结束：先释放，再把唯一浮点图交给调用方
    drop(samples);
    work.normalize_fully_transparent();
    Ok(work)
}

/// 把已核对的源结论翻成 core 的成像输入（任务 4.1）。
///
/// 快照里**只有**内容与编辑状态：尺寸、区域、DPR 属于 `RenderTarget`，
/// 从这条边界过不去（V11、V12）。参数必须已经按 [`lumicraft_core::ParamSpec`] 校验过，
/// 未通过的键会在 [`lumicraft_core::RenderPlan::compile`] 阶段被拒。
#[must_use]
pub fn snapshot_for(
    source: &SourceRef,
    params: lumicraft_core::ParamSet,
    revision: u64,
) -> lumicraft_core::ImagingSnapshot {
    lumicraft_core::ImagingSnapshot {
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        repair_spots: Vec::new(),
        source: lumicraft_core::SourceIdentity::new(source.identity.as_hex()),
        source_kind: source.source_kind(),
        params,
        crop: None,
        local_regions: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
        curves: lumicraft_core::Curves::default(),
        color_mix: lumicraft_core::ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: lumicraft_core::ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.to_string(),
            // V3-03/3.2：手动指定的输入配置进入解释版本，因而进入成像身份与底图缓存键。
            // V3-19：HDR 分支后缀同样进入，保证展开结果与 SDR 底图互不复用缓存。
            source_interpretation: format!(
                "{}{}",
                source.interpretation_version(),
                source.hdr_interpretation_suffix()
            ),
            raw_mapping: source.versions.raw_mapping.clone(),
            codec_policy: CODEC_POLICY_VERSION.to_string(),
        },
        revision,
    }
}

/// 按编辑文档构造快照（C04 任务 2.1）。
///
/// 全局参数、裁剪与局部选区一次带入：**成像描述只有一个来源**，导出与预览不可能
/// 各拿一份"半个文档"。版本标记仍由 io 统一持有。
#[must_use]
pub fn snapshot_with_document(
    source: &SourceRef,
    document: &lumicraft_core::EditDocument,
    revision: u64,
) -> lumicraft_core::ImagingSnapshot {
    let mut snapshot = snapshot_for(source, document.global.clone(), revision);
    let interpretation = source.interpretation_version();
    snapshot.versions.source_interpretation = document.hdr.as_ref().map_or_else(
        || interpretation.clone(),
        |hdr| format!("{interpretation}:hdr-{}", hdr.input.canonical()),
    );
    snapshot.crop = document.crop;
    snapshot.local_regions.clone_from(&document.local_regions);
    // C08：修补点几何与源网格同源，预览与导出共用同一份
    snapshot.repair_spots.clone_from(&document.repair_spots);
    // C06：构图角与两组颜色是同一份确认文档的一部分，预览与导出共用
    snapshot.framing = document.framing;
    // V3-07：构图扩展段随确认文档进快照；预览与导出共用同一份构图几何。
    snapshot.frame_extras.clone_from(&document.frame_extras);
    // V3-08：光色段随确认文档进快照；预览与导出共用同一份光色配方。
    snapshot.light_color.clone_from(&document.light_color);
    // V3-11：手动蒙版段随确认文档进快照；预览与导出共用同一份蒙版配方。
    snapshot.manual_masks.clone_from(&document.manual_masks);
    // V3-12：取样修复段随确认文档进快照；预览与导出共用同一份修复配方。
    snapshot
        .sampled_repairs
        .clone_from(&document.sampled_repairs);
    // V3-15：按人精修段随确认文档进快照；预览与导出共用同一份逐人配方。
    snapshot.portrait.clone_from(&document.portrait);
    // V3-17：形变段随确认文档进快照；预览与导出共用同一份位移场配方。
    snapshot.refine.clone_from(&document.refine);
    // V3-19：HDR 段随确认文档进快照；预览与导出共用同一份解释与高光配方。
    snapshot.hdr.clone_from(&document.hdr);
    // V3-20：创意风格段随确认文档进快照；预览与导出共用同一份顺序/参数/映射。
    snapshot.creative_style.clone_from(&document.creative_style);
    // V3-21：景深与动态模糊段随确认文档进快照；预览与导出共用同一份配方。
    snapshot.photo_blur.clone_from(&document.photo_blur);
    // V3-22：图层合成树随确认文档进快照；素材与覆盖对象本体由服务按引用绑定。
    snapshot
        .layer_composition
        .clone_from(&document.layer_composition);
    // V3-25：生成段随确认文档进快照；预览与导出共用同一份生成配方。
    snapshot.generative.clone_from(&document.generative);
    snapshot.curves = document.curves.clone();
    snapshot.color_mix = document.color_mix;
    // C13：本地 LUT 槽随确认文档一起进快照；资源本体由服务按引用另行绑定。
    snapshot.local_lut.clone_from(&document.local_lut);
    // V4-13：有序 LUT 栈随确认文档进快照；与旧单槽互斥，资源由服务按引用绑定。
    snapshot.lut_stack.clone_from(&document.lut_stack);
    // C19：合成栈随确认文档进快照；素材本体在档库，由服务按层引用绑定。
    snapshot.composition.clone_from(&document.composition);
    // C20：胶片段随确认文档进快照；只存设置，颗粒种子在配方编译时从源指纹派生。
    snapshot.film_style = document.film_style;
    // C21：镜头虚化段随确认文档进快照；深度对象由服务按引用绑定，算子身份下游追加。
    snapshot.lens_blur.clone_from(&document.lens_blur);
    // V3-04：RAW 显影段随确认文档进快照，预览与导出共用同一份显影配方。
    snapshot.raw_develop.clone_from(&document.raw_develop);
    // 存档引擎标签只随实际待写文档派生，零强度有槽也算新版本；成像／显影身份
    // 不消费这个标签，LUT 步骤另行追加算子身份。
    snapshot.versions = snapshot.versions.for_document(document);
    snapshot
}

/// 按源编译曝光计划（任务 3.5）。计划是**唯一**决定曝光落在哪一层的地方，
/// 预览与导出都必须拿同一份，否则两条路径可能各算一遍。
///
/// # Errors
///
/// 非有限 EV → `param/invalid_value`（越界归 `ParamSpec`，见 3.3）。
pub fn exposure_plan(source: &SourceRef, ev: f32) -> Result<ExposurePlan, IoError> {
    if !ev.is_finite() {
        return Err(IoError::with_note(
            Stage::Param,
            IoErrorCode::InvalidValue,
            "曝光值非有限",
        ));
    }
    Ok(ExposurePlan::compile(source.source_kind(), ev))
}

/// RAW 的两轴归一化偏移，与 [`ExposurePlan`] 一起构成一次完整的工作图请求（任务 5.1）。
///
/// 曝光仍只由 [`ExposurePlan`] 决定在哪一层生效；这里只补上"显影时要同时交给后端"的
/// 色温／色调。普通图源带着非零轴进来会被拒，不会被静默忽略。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RawAxes {
    pub temperature_offset: f32,
    pub tint_offset: f32,
    /// V3-04：从 RAW 段算出的基础显影旋钮有效值。缺省保持 V3-01 三轴行为。
    pub develop: Option<crate::raw::RawDevelopSpec>,
}

impl RawAxes {
    /// 从快照的已冻结参数取两轴，并从 RAW 段取基础显影旋钮。
    /// 缺少键按默认零值读（键已由 `ParamSet` 校验）。
    #[must_use]
    pub fn from_snapshot(snapshot: &lumicraft_core::ImagingSnapshot) -> Self {
        use lumicraft_core::ParamKey;
        Self {
            temperature_offset: snapshot
                .params
                .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
            tint_offset: snapshot
                .params
                .f32(&ParamKey::new(lumicraft_core::Domain::Color, "tint")),
            develop: snapshot
                .raw_develop
                .as_ref()
                .map(|seg| crate::raw::RawDevelopSpec::from_effective(&seg.effective())),
        }
    }

    fn validated(self, source_kind: lumicraft_core::SourceKind) -> Result<Self, IoError> {
        let settings = RawSettings {
            exposure_ev: 0.0,
            temperature_offset: self.temperature_offset,
            tint_offset: self.tint_offset,
            develop: None,
        };
        settings.validate()?;
        if source_kind == lumicraft_core::SourceKind::Ordinary
            && (self.temperature_offset != 0.0 || self.tint_offset != 0.0)
        {
            return Err(IoError::with_note(
                Stage::Param,
                IoErrorCode::UnsupportedForSource,
                "普通图不接受 RAW 白平衡偏移",
            ));
        }
        Ok(self)
    }
}

/// 用同一份计划把工作像素取出来（任务 3.5 的执行侧）。
///
/// 普通图 = 规范化 + **一次**线性增益；RAW = 把 EV 与两轴交显影后端，工作图上不再叠同一增益 op。
/// 两条分支都过 [`ExposurePlan::audit_chain`]：漏调与双调在这里就会失败，
/// 而不是留到肉眼比较"好像变亮了"。
///
/// # Errors
///
/// 沿用 [`inspect`]／[`normalize`] 的分类，外加 `param/invalid_value` 表示审计不通过。
pub fn working_with_exposure(
    source: &SourceRef,
    bytes: &VerifiedBytes,
    limits: &Limits,
    plan: &ExposurePlan,
) -> Result<WorkingImage, IoError> {
    working_with_axes(source, bytes, limits, plan, RawAxes::default())
}

/// [`working_with_exposure`] 的完整参数版：RAW 两轴在同一次显影里生效（5.1、V09）。
///
/// 这里不是第二条曝光分流：曝光在哪一层生效仍由唯一的 [`ExposurePlan`] 决定，
/// 本函数只是把**已经由计划指定的**显影旋钮连同两轴一起交给后端，避免为了加白平衡
/// 再显影一次（那会造成双调）。
///
/// # Errors
///
/// 两轴非有限／越界、普通图带 RAW 轴、计划与源不符、显影或审计失败。
pub fn working_with_axes(
    source: &SourceRef,
    bytes: &VerifiedBytes,
    limits: &Limits,
    plan: &ExposurePlan,
    axes: RawAxes,
) -> Result<WorkingImage, IoError> {
    if plan.source != source.source_kind() {
        return Err(IoError::with_note(
            Stage::Param,
            IoErrorCode::InvalidValue,
            "计划的源类型与当前源不符",
        ));
    }
    let axes = axes.validated(plan.source)?;
    ExposurePlan::audit_chain(&[plan.step])
        .map_err(|e| IoError::with_note(Stage::Param, IoErrorCode::InvalidValue, e.note()))?;
    plan.audit(plan.ev)
        .map_err(|_| IoError::with_note(Stage::Param, IoErrorCode::InvalidValue, "曝光漏调"))?;
    match plan.source {
        lumicraft_core::SourceKind::Raw => {
            if plan.working_gain_ev().is_some() {
                // 显影已经吃了 EV，这里出现工作图增益就是双调
                return Err(IoError::with_note(
                    Stage::Param,
                    IoErrorCode::InvalidValue,
                    "RAW 计划不得携带工作图增益",
                ));
            }
            develop_raw_with(
                source,
                bytes,
                limits,
                RawSettings {
                    exposure_ev: plan.develop_exposure().unwrap_or(0.0),
                    temperature_offset: axes.temperature_offset,
                    tint_offset: axes.tint_offset,
                    develop: axes.develop,
                },
            )
        }
        lumicraft_core::SourceKind::Ordinary => {
            let mut image = normalize_with(source, bytes, limits)?;
            plan.apply_working(&mut image);
            Ok(image)
        }
    }
}

/// 零调整显影：把 RAW 直接送到工作像素（任务 3.1）。
///
/// 这里**只**做三件事：把已核对的字节交给适配器、核对适配器结论与 `inspect` 一致、
/// 确认方向由适配器应用。任何不一致都报错，不用"看起来能用"糊过去。
/// 用户曝光属于成像计划（3.5），不在这一层叠加。
fn develop_raw_with(
    source: &SourceRef,
    bytes: &VerifiedBytes,
    limits: &Limits,
    settings: RawSettings,
) -> Result<WorkingImage, IoError> {
    let exif_orientation = match source.orientation {
        OrientationState::Missing => None,
        OrientationState::Declared(o) => Some(o.exif_value()),
        OrientationState::Illegal(_) => {
            return Err(IoError::new(
                Stage::Geometry,
                IoErrorCode::InvalidOrientation,
            ));
        }
    };
    // V3-04：暗角/紫边是跨平台 CPU 后处理，须在全尺寸、方向已校正的整幅图上施加
    // （邻域语义与半径都以未裁剪整图为准）。先取出配方，settings 随后 move 给后端。
    let postprocess = settings.develop;
    let req = RawRequest {
        bytes,
        container: source.container,
        settings,
        limits,
        exif_orientation,
    };
    let out = crate::raw::platform_developer().develop(&req)?;
    if out.applied_by != AppliedBy::Adapter {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::RawDecodeFailed,
            "显影后端未声明由它应用方向",
        ));
    }
    if out.info.native_size != source.stored_size
        || (out.image.width(), out.image.height()) != source.effective_size
    {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::RawDecodeFailed,
            "显影结论与源结论不一致",
        ));
    }
    let mut image = out.image;
    if let Some(spec) = postprocess {
        // 半径/中心以未裁剪整图为准：这里出图即整图（无裁剪），origin=(0,0)。
        let (w, h) = (image.width(), image.height());
        lumicraft_core::apply_vignette(image.as_slice_mut(), w, h, w, h, spec.vignette, 0, 0);
        lumicraft_core::apply_defringe(image.as_slice_mut(), w, h, spec.defringe);
    }
    Ok(image)
}

fn profile_from_bytes(bytes: &[u8], container: Container) -> Result<RgbProfile, IoError> {
    let raw: Vec<u8> = match container {
        Container::Png => {
            // 只借用元数据块；iCCP 解压受元数据独立上限约束，截断声明不切片越界。
            let chunks = png_metadata_chunks(bytes)
                .map_err(|note| IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, note))?;
            let (_, payload) = chunks
                .iter()
                .find(|(t, _)| *t == b"iCCP")
                .ok_or_else(|| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
            let nul = payload
                .iter()
                .position(|b| *b == 0)
                .ok_or_else(|| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
            if payload.get(nul + 1).copied() != Some(0) {
                return Err(IoError::new(Stage::Decode, IoErrorCode::Corrupt));
            }
            inflate_icc_profile(payload.get(nul + 2..).unwrap_or_default())
                .map_err(|note| IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, note))?
        }
        Container::Jpeg => {
            let mut out = Vec::new();
            let mut overflow = false;
            let mut i = 2usize;
            while i + 4 <= bytes.len() {
                if bytes[i] != 0xFF {
                    break;
                }
                let marker = bytes[i + 1];
                let len = ((u16::from(bytes[i + 2]) << 8) | u16::from(bytes[i + 3])) as usize;
                if len < 2 || i + 2 + len > bytes.len() {
                    break;
                }
                let body = &bytes[i + 4..i + 2 + len];
                if marker == 0xE2 && body.starts_with(b"ICC_PROFILE\x00") && body.len() > 14 {
                    if out.len().saturating_add(body.len() - 14) > MAX_METADATA_BYTES {
                        overflow = true;
                        break;
                    }
                    out.extend_from_slice(&body[14..]);
                }
                if marker == 0xDA {
                    break;
                }
                i += 2 + len;
            }
            if overflow {
                return Err(IoError::with_note(
                    Stage::Decode,
                    IoErrorCode::Corrupt,
                    "ICC 分片合计超过元数据上限",
                ));
            }
            out
        }
        // V3-18/1.4：单页 TIFF 成片的 ICC 在 tag 34675，parse_tiff_image 已解出。
        Container::Tiff => crate::tiff::parse_tiff_image(bytes)
            .and_then(|info| info.icc)
            .ok_or_else(|| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?,
        _ => return Err(IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat)),
    };
    RgbProfile::parse(&raw)
}

/// 像素级方向校正：仅作为方向映射的单测参照，生产解码直接填方向后唯一浮点图。
#[cfg(test)]
fn rotate(img: &WorkingImage, o: Orientation) -> Result<WorkingImage, IoError> {
    let (sw, sh) = (img.width(), img.height());
    let (cw, ch) = o.oriented_size(sw, sh);
    let mut out = WorkingImage::zeros(cw, ch)
        .map_err(|_| IoError::new(Stage::Budget, IoErrorCode::MemoryBudget))?;
    for v in 0..ch {
        for u in 0..cw {
            let (x, y) = o.canonical_to_stored(u, v, cw, ch);
            let px = img
                .pixel(x, y)
                .ok_or_else(|| IoError::new(Stage::Geometry, IoErrorCode::InvalidRegion))?;
            if !out.set_pixel(u, v, px) {
                return Err(IoError::new(Stage::Geometry, IoErrorCode::InvalidRegion));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod extension_tests {
    #![allow(
        clippy::unwrap_used,
        clippy::cast_possible_truncation,
        clippy::trivially_copy_pass_by_ref
    )]

    use super::*;
    use crate::input::ReadOnlyInput;
    use std::path::Path;

    /// 同一份字节，三种文件名：结论必须完全一致（V01 的"选择依据是内容"）。
    #[test]
    fn routing_is_identical_across_extension_lies() {
        let dir = std::env::temp_dir().join(format!("lumicraft-ext-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = png_2x2_shared(&[7, 8, 9, 255]);
        let names = ["noext", "lies.jpg", "notes.txt", "photo.NEJ"];
        let mut seen: Vec<SourceRef> = Vec::new();
        for n in names {
            let f = dir.join(n);
            std::fs::write(&f, &png).unwrap();
            let input = ReadOnlyInput::open(&f, DEFAULT_MAX_SOURCE_BYTES).unwrap();
            let verified = VerifiedBytes::establish(input);
            let s = inspect(&verified, &Limits::default()).unwrap();
            assert_eq!(s.container, Container::Png, "{n} 被后缀带偏了");
            seen.push(s);
        }
        for other in &seen[1..] {
            assert_eq!(other.container, seen[0].container);
            assert_eq!(other.identity, seen[0].identity);
            assert_eq!(other.stored_size, seen[0].stored_size);
        }
        // RAW 伪装成 .jpg 也不能被路由到普通图
        let mut nef = Vec::new();
        nef.extend_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
        nef.extend_from_slice(&1u16.to_le_bytes());
        let make = b"NIKON CORPORATION\0";
        nef.extend_from_slice(&0x010Fu16.to_le_bytes());
        nef.extend_from_slice(&2u16.to_le_bytes());
        nef.extend_from_slice(&(make.len() as u32).to_le_bytes());
        nef.extend_from_slice(&26u32.to_le_bytes());
        nef.extend_from_slice(&0u32.to_le_bytes());
        nef.extend_from_slice(make);
        let fake = dir.join("hidden.jpg");
        std::fs::write(&fake, &nef).unwrap();
        let verified =
            VerifiedBytes::establish(ReadOnlyInput::open(&fake, DEFAULT_MAX_SOURCE_BYTES).unwrap());
        // RAW 伪装成 .jpg：容器仍按内容判成 RAW，结论只能来自显影适配器。
        // 通用解码器对 NEF 会"成功"解出一张缩略图，所以这里要断言的是**路由**，
        // 而不是某个具体错误码（macOS 报显影失败，无后端平台报不支持）。
        assert_eq!(
            probe(&nef).container,
            Container::Raw(crate::probe::RawFlavor::Nikon)
        );
        let e = inspect(&verified, &Limits::default()).unwrap_err();
        assert_eq!(e.stage(), Stage::Decode, "RAW 不得走普通图解码: {e}");
        assert!(
            matches!(
                e.code(),
                IoErrorCode::RawDecodeFailed | IoErrorCode::UnsupportedFormat
            ),
            "实际分类 {e}"
        );
        let _ = Path::new(&dir);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 非图像内容必须叫"不支持"，而不是"损坏"或"找不到"。
    #[test]
    fn non_image_is_unsupported_not_corrupt() {
        let verified = VerifiedBytes::establish(ReadOnlyInput::from_bytes(
            b"# just a markdown file\n- not an image\n".to_vec(),
        ));
        let e = inspect(&verified, &Limits::default()).unwrap_err();
        assert_eq!(e.code(), IoErrorCode::UnsupportedFormat);
        assert_ne!(e.code(), IoErrorCode::NotFound);
        assert_ne!(e.code(), IoErrorCode::Corrupt);
    }

    fn png_2x2_shared(rgba: &[u8; 4]) -> Vec<u8> {
        super::tests::png_2x2(rgba)
    }
}

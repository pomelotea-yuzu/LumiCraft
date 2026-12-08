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

use crate::declarations::{ColorDeclaration, jpeg_declarations, png_declarations};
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

fn png_chunks(bytes: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
    // 只做块级遍历，不解压 IDAT：声明判定必须能在像素解码之前完成
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut off = 8usize;
    let mut out = Vec::new();
    while off + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
            as usize;
        let tag = bytes[off + 4..off + 8].to_vec();
        let start = off + 8;
        let end = start.checked_add(len)?;
        if end + 4 > bytes.len() {
            return None; // 声明截断：交给上层报损坏
        }
        let is_iend = tag == b"IEND";
        out.push((tag, bytes[start..end].to_vec()));
        off = end + 4;
        if is_iend {
            break;
        }
    }
    Some(out)
}

fn png_ihdr_size(bytes: &[u8]) -> Option<(u32, u32, u8, u8)> {
    let chunks = png_chunks(bytes)?;
    let (_, ihdr) = chunks.iter().find(|(t, _)| t == b"IHDR")?;
    if ihdr.len() < 13 {
        return None;
    }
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
            let chunks = png_chunks(bytes.bytes()).ok_or_else(|| {
                IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, "PNG 块链不完整")
            })?;
            let (_, verdict) = png_declarations(&chunks);
            let orient = chunks
                .iter()
                .find(|(t, _)| t == b"eXIf")
                .and_then(|(_, payload)| parse_tiff(payload))
                .and_then(|m| m.orientation);
            ((w, h), verdict, orient)
        }
        Container::Jpeg => {
            let (w, h) = jpeg_sof_size(bytes.bytes()).ok_or_else(|| {
                IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, "找不到 JPEG SOF 段")
            })?;
            let (_, verdict) = jpeg_declarations(bytes.bytes());
            ((w, h), verdict, p.meta.as_ref().and_then(|m| m.orientation))
        }
        Container::Raw(_) => return inspect_raw(&p, bytes, limits),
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
    })
}

/// HEIC 的源结论来自平台主项属性（C25 T03、D2）。
///
/// 尺寸、方向与色彩解释都取自**同一主项索引**；ICC 字节由平台色彩空间给出，
/// 转换仍在规范化层用本仓库的 ICC 机制完成。
fn inspect_heic(bytes: &VerifiedBytes, limits: &Limits) -> Result<SourceRef, IoError> {
    let info = crate::heic_apple::AppleHeicReader.probe(bytes.bytes(), limits)?;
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
    let (sw, sh) = info.native_size;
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
    })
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
    if info.samples_per_pixel != 3 {
        return Err(unsupported("仅支持 3 通道 RGB，不猜通道语义"));
    }
    if info.planar_config != 1 {
        return Err(unsupported("仅支持 chunky 排布"));
    }
    if info.bits_per_sample.len() != 3 {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::Corrupt,
            "BitsPerSample 数量与通道数不符",
        ));
    }
    if info.bits_per_sample.iter().any(|b| *b != 16) {
        return Err(unsupported("仅支持 16 位无符号样本；不降精度接入其他位深"));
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
        }),
        versions: raw_versions(),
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

/// [`normalize`] 的预算显式版：RAW 的 300 MiB 级工作缓冲必须按调用方上限收账（V17、5.5）。
///
/// # Errors
///
/// 与 [`normalize`] 相同。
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
    if !source.color.is_actionable() {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::UnsupportedColor,
            "声明未通过分流，拒绝进入工作空间",
        ));
    }
    if source.container.is_raw() {
        return develop_raw_with(source, bytes, limits, RawSettings::default());
    }
    // HEIC 主项经平台适配层解码：样本是**源色彩空间码值**，ICC 由同一主项给出
    // （D2：平台已应用的变换由适配层记录；这里的变换全部来自源声明）
    let (w, h, samples, profile) = if source.container == Container::Heic {
        let out = crate::heic_apple::AppleHeicReader.decode(bytes.bytes(), limits)?;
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
    } else {
        let (w, h, samples) = decode_to_rgba16(bytes.bytes(), source.container)?;
        if (w, h) != source.stored_size {
            return Err(IoError::with_note(
                Stage::Decode,
                IoErrorCode::Corrupt,
                "解码尺寸与探测尺寸不符",
            ));
        }
        let profile = match &source.color {
            ColorLabel::Icc { .. } => Some(profile_from_bytes(bytes.bytes(), source.container)?),
            _ => None,
        };
        (w, h, samples, profile)
    };

    // 方向只应用一次：适配器已转过的输入直接按存储方向使用，禁止双转
    let rotation = match (source.orientation, source.orientation_applied_by) {
        (OrientationState::Declared(o), AppliedBy::Pending) if o != Orientation::Normal => Some(o),
        _ => None,
    };
    let (cw, ch) = rotation.map_or((w, h), |orientation| orientation.oriented_size(w, h));
    // 唯一一幅方向后浮点图：直接从存储方向样本按显示次序取值，不先建原方向再旋转
    let mut buf = Vec::with_capacity(
        usize::try_from(u64::from(cw) * u64::from(ch) * 4)
            .map_err(|_| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))?,
    );
    let convert = |codes: &[u16]| -> [f32; 4] {
        let rgb = [codes[0], codes[1], codes[2]];
        let lin = match &profile {
            Some(p) => p.code16_to_linear_srgb(rgb),
            None => [
                crate::icc::srgb_eotf(f32::from(rgb[0]) / 65535.0),
                crate::icc::srgb_eotf(f32::from(rgb[1]) / 65535.0),
                crate::icc::srgb_eotf(f32::from(rgb[2]) / 65535.0),
            ],
        };
        [lin[0], lin[1], lin[2], f32::from(codes[3]) / 65535.0]
    };
    match rotation {
        Some(orientation) => {
            for canonical_y in 0..ch {
                for canonical_x in 0..cw {
                    let (source_x, source_y) =
                        orientation.canonical_to_stored(canonical_x, canonical_y, cw, ch);
                    let index = (source_y as usize * w as usize + source_x as usize) * SAMPLES;
                    buf.extend_from_slice(&convert(&samples[index..index + SAMPLES]));
                }
            }
        }
        None => {
            // 样本数固定是 4 的倍数（RGBA），用 chunks 即可
            // 样本数恒为 4 的倍数（RGBA），chunks 的语义与既有实现一致
            for px in samples.chunks(SAMPLES) {
                buf.extend_from_slice(&convert(px));
            }
        }
    }
    // 原生 RGBA16 样本到此结束：先释放，再把唯一浮点图交给调用方
    drop(samples);
    let mut work = WorkingImage::from_samples(cw, ch, (cw * 4) as usize, buf)
        .map_err(|_| IoError::new(Stage::Budget, IoErrorCode::MemoryBudget))?;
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
        versions: lumicraft_core::ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.to_string(),
            source_interpretation: SOURCE_INTERPRETATION_VERSION.to_string(),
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
    snapshot.crop = document.crop;
    snapshot.local_regions.clone_from(&document.local_regions);
    // C08：修补点几何与源网格同源，预览与导出共用同一份
    snapshot.repair_spots.clone_from(&document.repair_spots);
    // C06：构图角与两组颜色是同一份确认文档的一部分，预览与导出共用
    snapshot.framing = document.framing;
    snapshot.curves = document.curves.clone();
    snapshot.color_mix = document.color_mix;
    // C13：本地 LUT 槽随确认文档一起进快照；资源本体由服务按引用另行绑定。
    snapshot.local_lut.clone_from(&document.local_lut);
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
}

impl RawAxes {
    /// 从快照的已冻结参数取两轴。缺少键按默认零值读（键已由 `ParamSet` 校验）。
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
        }
    }

    fn validated(self, source_kind: lumicraft_core::SourceKind) -> Result<Self, IoError> {
        let settings = RawSettings {
            exposure_ev: 0.0,
            temperature_offset: self.temperature_offset,
            tint_offset: self.tint_offset,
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
    Ok(out.image)
}

fn profile_from_bytes(bytes: &[u8], container: Container) -> Result<RgbProfile, IoError> {
    let raw: Vec<u8> = match container {
        Container::Png => {
            let chunks = png_chunks(bytes)
                .ok_or_else(|| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
            let (_, payload) = chunks
                .iter()
                .find(|(t, _)| t == b"iCCP")
                .ok_or_else(|| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
            let nul = payload
                .iter()
                .position(|b| *b == 0)
                .ok_or_else(|| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
            inflate(payload.get(nul + 2..).unwrap_or_default()).ok_or_else(|| {
                IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, "iCCP 解不出 profile")
            })?
        }
        Container::Jpeg => {
            let mut out = Vec::new();
            let mut i = 2usize;
            while i + 4 <= bytes.len() {
                if bytes[i] != 0xFF {
                    break;
                }
                let marker = bytes[i + 1];
                let len = ((u16::from(bytes[i + 2]) << 8) | u16::from(bytes[i + 3])) as usize;
                if len < 2 {
                    break;
                }
                let body = &bytes[i + 4..i + 2 + len];
                if marker == 0xE2 && body.starts_with(b"ICC_PROFILE\x00") && body.len() > 14 {
                    out.extend_from_slice(&body[14..]);
                }
                if marker == 0xDA {
                    break;
                }
                i += 2 + len;
            }
            out
        }
        _ => return Err(IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat)),
    };
    RgbProfile::parse(&raw)
}

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    use flate2::read::ZlibDecoder;
    use std::io::Read;
    let mut out = Vec::new();
    ZlibDecoder::new(data).read_to_end(&mut out).ok()?;
    (!out.is_empty()).then_some(out)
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
mod tests {
    #![allow(
        clippy::cast_possible_truncation,
        clippy::cast_lossless,
        clippy::trivially_copy_pass_by_ref,
        clippy::map_unwrap_or
    )]
    // 测试夹具构造：把长度/偏移写成 u32、把 4 字节标签按值传递，
    // 都是本文件内自造字节缓冲的必然操作，不存在真实溢出路径。
    use super::*;
    use crate::input::ReadOnlyInput;

    fn verified(b: Vec<u8>) -> VerifiedBytes {
        VerifiedBytes::establish(ReadOnlyInput::from_bytes(b))
    }

    #[test]
    fn fake_raw_bytes_never_become_working_pixels() {
        // 1.4 的教训：把 NEF 交给通用解码会静默拿到内嵌预览。
        // 这里只有 IFD0 的 Make 标签、没有任何可显影数据：必须失败，不得给出像素。
        let v = fake_nikon_tiff();
        let e = inspect(&verified(v.clone()), &Limits::default())
            .expect_err("无数据的伪 RAW 不得被接受");
        assert_eq!(e.stage(), Stage::Decode);
        assert!(
            matches!(
                e.code(),
                IoErrorCode::RawDecodeFailed | IoErrorCode::UnsupportedFormat
            ),
            "实际分类 {e}"
        );
        // 无论后端是否可用，都不允许留下"半个源"
        assert!(!e.to_string().contains('/'), "错误文本不得含路径: {e}");
    }

    #[test]
    fn ordinary_decoder_refuses_raw_containers() {
        // 显影走适配器；普通图解码器必须从类型上就接不到 RAW
        let v = fake_nikon_tiff();
        let e = decode_to_rgba16(&v, Container::Raw(crate::probe::RawFlavor::Nikon)).unwrap_err();
        assert_eq!(e.code(), IoErrorCode::UnsupportedFormat);
    }

    #[test]
    fn ordinary_exposure_is_applied_exactly_once_on_the_working_image() {
        // V08：普通图走工作图上的一次线性增益，倍率精确 2^EV，alpha 不动
        let png = png_2x2(&[64, 64, 64, 255]);
        let bytes = verified(png);
        let source = inspect(&bytes, &Limits::default()).unwrap();
        assert_eq!(source.source_kind(), lumicraft_core::SourceKind::Ordinary);
        let base = normalize_with(&source, &bytes, &Limits::default()).unwrap();
        let base_v = base.pixel(1, 1).unwrap()[0];
        assert!(base_v > 0.0, "灰块应解出正的线性值");

        for (ev, want) in [(1.0f32, 2.0f32), (-1.0, 0.5), (2.0, 4.0)] {
            let plan = exposure_plan(&source, ev).unwrap();
            assert_eq!(plan.stages(), vec!["working.linear_gain"]);
            assert_eq!(plan.develop_exposure(), None, "普通图不得走显影旋钮");
            let got = working_with_exposure(&source, &bytes, &Limits::default(), &plan).unwrap();
            for y in 0..2 {
                for x in 0..2 {
                    let px = got.pixel(x, y).unwrap();
                    assert!(
                        (px[0] - base_v * want).abs() < 1e-6,
                        "{ev}EV 处 ({x},{y}) = {px:?}，期望 {}",
                        base_v * want
                    );
                    assert_eq!(px[3], 1.0, "增益不得动 alpha");
                }
            }
        }
    }

    #[test]
    fn ordinary_source_rejects_nonzero_raw_axes_but_accepts_zero() {
        // C03-V08 仍有效：普通图把非零 RAW 轴直接送进显影接口必须被拒
        let png = png_2x2(&[64, 64, 64, 255]);
        let bytes = verified(png);
        let source = inspect(&bytes, &Limits::default()).unwrap();
        let plan = exposure_plan(&source, 0.0).unwrap();
        for axes in [
            RawAxes {
                temperature_offset: 0.2,
                tint_offset: 0.0,
            },
            RawAxes {
                temperature_offset: 0.0,
                tint_offset: -0.3,
            },
        ] {
            let e =
                working_with_axes(&source, &bytes, &Limits::default(), &plan, axes).unwrap_err();
            assert_eq!(e.code(), IoErrorCode::UnsupportedForSource);
            assert_eq!(e.stage(), Stage::Param);
        }
        // 全零轴等价于不带轴：普通图白平衡属于下游步骤，不在这里
        let with_zero = working_with_axes(
            &source,
            &bytes,
            &Limits::default(),
            &plan,
            RawAxes::default(),
        )
        .unwrap();
        let without = working_with_exposure(&source, &bytes, &Limits::default(), &plan).unwrap();
        assert_eq!(with_zero.data(), without.data());
    }

    #[test]
    fn ev_zero_changes_nothing_and_nan_is_refused() {
        let png = png_2x2(&[128, 96, 40, 255]);
        let bytes = verified(png);
        let source = inspect(&bytes, &Limits::default()).unwrap();
        let base = normalize_with(&source, &bytes, &Limits::default()).unwrap();
        let plan = exposure_plan(&source, 0.0).unwrap();
        assert_eq!(plan.stages(), Vec::<&'static str>::new());
        let same = working_with_exposure(&source, &bytes, &Limits::default(), &plan).unwrap();
        assert_eq!(same.data(), base.data());
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let e = exposure_plan(&source, v).unwrap_err();
            assert_eq!(e.stage(), Stage::Param);
            assert_eq!(e.code(), IoErrorCode::InvalidValue);
        }
    }

    #[test]
    fn plan_built_for_the_wrong_source_is_rejected() {
        // 双调的另一种形态：拿普通图增益计划去喂 RAW 源（或反之），必须在执行前就被拒
        let png = png_2x2(&[64, 64, 64, 255]);
        let bytes = verified(png);
        let source = inspect(&bytes, &Limits::default()).unwrap();
        let wrong = ExposurePlan::compile(lumicraft_core::SourceKind::Raw, 1.0);
        let e = working_with_exposure(&source, &bytes, &Limits::default(), &wrong).unwrap_err();
        assert_eq!(e.stage(), Stage::Param);
        assert_eq!(
            e.to_string(),
            "io.param.invalid_value (计划的源类型与当前源不符)"
        );
    }

    #[test]
    fn snapshot_carries_only_content_and_edit_state() {
        // V11／V12 的分界：快照里没有任何目标几何，换了窗口大小不该产生新快照
        use lumicraft_core::{
            Domain, ParamKey, ParamSet, ParamValue, RenderPlan, RenderTarget, SourceKind,
        };

        let png = png_2x2(&[64, 128, 200, 255]);
        let bytes = verified(png);
        let source = inspect(&bytes, &Limits::default()).unwrap();
        let mut params = ParamSet::new();
        params
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(0.5),
                SourceKind::Ordinary,
            )
            .unwrap();
        let snapshot = snapshot_for(&source, params.clone(), 3);
        assert_eq!(snapshot.source_kind, SourceKind::Ordinary);
        assert_eq!(snapshot.source.as_hex().len(), 64, "身份应是完整摘要");
        assert_eq!(snapshot.source.as_hex(), {
            // 同一份字节必须翻出同一个身份，不同路径重读也一样
            let again = verified(bytes.bytes().to_vec());
            snapshot_for(
                &inspect(&again, &Limits::default()).unwrap(),
                params.clone(),
                9,
            )
            .source
            .as_hex()
            .to_string()
        });
        assert_eq!(snapshot.versions.engine, lumicraft_core::ENGINE_VERSION);
        assert_eq!(
            snapshot.versions.source_interpretation,
            SOURCE_INTERPRETATION_VERSION
        );
        assert_eq!(snapshot.versions.codec_policy, CODEC_POLICY_VERSION);
        assert_eq!(
            snapshot.versions.raw_mapping, None,
            "普通图不该带 RAW 映射版本"
        );
        assert_eq!(snapshot.revision, 3);

        // 同一快照换目标：成像身份恒定，计划身份可区分
        let full = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let fit = RenderPlan::compile(
            &snapshot,
            RenderTarget::Fit {
                width: 320,
                height: 240,
            },
        )
        .unwrap();
        assert_eq!(full.imaging_id, fit.imaging_id);
        assert_ne!(full.plan_id, fit.plan_id);
        assert_eq!(full.stages(), vec!["io.normalize", "working.linear_gain"]);
    }

    #[test]
    fn plan_identity_tracks_the_version_strings() {
        use lumicraft_core::{ImagingSnapshot, ParamSet, RenderPlan, RenderTarget};

        let png = png_2x2(&[10, 20, 30, 255]);
        let bytes = verified(png);
        let source = inspect(&bytes, &Limits::default()).unwrap();
        let snapshot = snapshot_for(&source, ParamSet::new(), 1);
        let base = snapshot.imaging_id();
        let mut moved = snapshot.clone();
        moved.versions.source_interpretation = "下一版分流规则".into();
        assert_ne!(moved.imaging_id(), base, "源解释策略变了必须换身份");
        // C05：普通图不持 RAW 映射版本；它不在身份文本里，且编译会拒绝这个非法组合
        let mut moved = snapshot.clone();
        moved.versions.raw_mapping = Some("2".into());
        assert_eq!(moved.imaging_id(), base, "普通图的 raw_mapping 不进身份");
        assert!(matches!(
            RenderPlan::compile(&moved, RenderTarget::Full),
            Err(lumicraft_core::PlanError::InvalidVersionCombination)
        ));
        // 版本串确实进了规范文本，而不是恰好没参与
        let canonical: ImagingSnapshot = snapshot.clone();
        assert!(
            canonical
                .canonical()
                .iter()
                .any(|p| p == SOURCE_INTERPRETATION_VERSION)
        );
        assert!(RenderPlan::compile(&snapshot, RenderTarget::Full).is_ok());
    }

    #[test]
    fn plain_tiff_is_still_out_of_scope() {
        let mut v = Vec::new();
        v.extend_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
        v.extend_from_slice(&1u16.to_le_bytes());
        let make = b"Generic Scanner\0";
        v.extend_from_slice(&0x010Fu16.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&(make.len() as u32).to_le_bytes());
        v.extend_from_slice(&26u32.to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(make);
        let e = inspect(&verified(v), &Limits::default()).unwrap_err();
        // C25 起结构不完整的 TIFF 报损坏（IFD0 结论缺失）；拒绝本身保持不变
        assert_eq!(e.to_string(), "io.decode.corrupt (TIFF IFD0 结构不完整)");
    }

    fn fake_nikon_tiff() -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
        v.extend_from_slice(&1u16.to_le_bytes());
        let make = b"NIKON CORPORATION\0";
        v.extend_from_slice(&0x010Fu16.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&(make.len() as u32).to_le_bytes());
        v.extend_from_slice(&26u32.to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(make);
        v
    }

    #[test]
    fn fake_extension_does_not_change_routing() {
        // 内容是 PNG 却起名 .jpg：仍按 PNG 处理（V01）
        let png = png_2x2(&[255, 0, 0, 255]);
        let s = inspect(&verified(png.clone()), &Limits::default()).unwrap();
        assert_eq!(s.container, Container::Png);
        assert_eq!(s.stored_size, (2, 2));
        assert_eq!(s.effective_size, (2, 2));
    }

    pub(super) fn png_2x2(rgba: &[u8; 4]) -> Vec<u8> {
        use std::io::Write;
        let mut ihdr = Vec::new();
        ihdr.write_all(&2u32.to_be_bytes()).unwrap();
        ihdr.write_all(&2u32.to_be_bytes()).unwrap();
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut raw = Vec::new();
        for _ in 0..2 {
            raw.push(0u8);
            raw.extend_from_slice(rgba);
            raw.extend_from_slice(rgba);
        }
        let mut out: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
        for (tag, body) in [
            (&b"IHDR"[..], &ihdr[..]),
            (&b"IDAT"[..], &compress(&raw)[..]),
            (&b"IEND"[..], &[][..]),
        ] {
            let mut c = Vec::new();
            c.extend_from_slice(&(body.len() as u32).to_be_bytes());
            c.extend_from_slice(tag);
            c.extend_from_slice(body);
            let crc = crc32(tag, body);
            c.extend_from_slice(&crc.to_be_bytes());
            out.extend_from_slice(&c);
        }
        out
    }

    fn png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) {
        out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(body);
        out.extend_from_slice(&crc32(tag, body).to_be_bytes());
    }

    /// 带方向标签的 RGBA8 PNG；`pixel` 给出每像素的编码值。
    fn png_rgba8_with_orientation(
        width: u32,
        height: u32,
        orientation: u16,
        pixel: impl Fn(u32, u32) -> [u8; 4],
    ) -> Vec<u8> {
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut raw = Vec::new();
        for y in 0..height {
            raw.push(0u8);
            for x in 0..width {
                raw.extend_from_slice(&pixel(x, y));
            }
        }
        // 小端 TIFF IFD0：一个 Orientation(0x0112) SHORT 条目
        let mut exif = b"II*\0\x08\0\0\0".to_vec();
        exif.extend_from_slice(&1u16.to_le_bytes());
        exif.extend_from_slice(&0x0112u16.to_le_bytes());
        exif.extend_from_slice(&3u16.to_le_bytes());
        exif.extend_from_slice(&1u32.to_le_bytes());
        exif.extend_from_slice(&orientation.to_le_bytes());
        exif.extend_from_slice(&[0, 0]);
        exif.extend_from_slice(&0u32.to_le_bytes());
        let mut out: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
        png_chunk(&mut out, b"IHDR", &ihdr);
        png_chunk(&mut out, b"eXIf", &exif);
        png_chunk(&mut out, b"IDAT", &compress(&raw));
        png_chunk(&mut out, b"IEND", &[]);
        out
    }

    pub(super) fn compress(raw: &[u8]) -> Vec<u8> {
        use flate2::Compression;
        use flate2::write::ZlibEncoder;
        let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
        std::io::Write::write_all(&mut e, raw).unwrap();
        e.finish().unwrap()
    }

    pub(super) fn crc32(tag: &[u8], body: &[u8]) -> u32 {
        let mut h = 0xFFFF_FFFFu32;
        for b in tag.iter().chain(body.iter()) {
            h ^= u32::from(*b);
            for _ in 0..8 {
                h = (h >> 1) ^ (0xEDB8_8320 & (h & 1).wrapping_neg());
            }
        }
        !h
    }

    #[test]
    fn undecodable_content_is_corrupt_not_missing() {
        let e = inspect(&verified(b"\x89PNG\r\n\x1a\n".to_vec()), &Limits::default()).unwrap_err();
        assert_eq!(e.stage(), Stage::Decode);
        assert_eq!(e.code(), IoErrorCode::Corrupt);
    }

    #[test]
    fn oversized_image_is_rejected_before_allocating() {
        let limits = Limits {
            max_pixels: 4,
            ..Limits::default()
        };
        // 2x2 = 4 像素刚好通过；把上限压到 3 就必须拒绝
        let png = png_2x2(&[1, 2, 3, 255]);
        assert!(inspect(&verified(png.clone()), &limits).is_ok());
        let tight = Limits {
            max_pixels: 3,
            ..Limits::default()
        };
        let e = inspect(&verified(png), &tight).unwrap_err();
        assert_eq!(e.code(), IoErrorCode::MemoryBudget);
    }

    #[test]
    fn normalize_keeps_sixteen_bit_steps_apart() {
        // V06 的核心反例：先读 RGBA8 会让相邻 16-bit 级差并档
        use std::io::Write;
        let mut ihdr = Vec::new();
        ihdr.write_all(&4u32.to_be_bytes()).unwrap();
        ihdr.write_all(&1u32.to_be_bytes()).unwrap();
        ihdr.extend_from_slice(&[16, 2, 0, 0, 0]); // 16-bit RGB
        let mut raw = vec![0u8];
        for v in [0u16, 1, 2, 3] {
            raw.extend_from_slice(&v.to_be_bytes());
            raw.extend_from_slice(&1000u16.to_be_bytes());
            raw.extend_from_slice(&65535u16.to_be_bytes());
        }
        let mut out: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
        for (tag, body) in [
            (&b"IHDR"[..], &ihdr[..]),
            (&b"IDAT"[..], &compress(&raw)[..]),
            (&b"IEND"[..], &[][..]),
        ] {
            let mut c = Vec::new();
            c.extend_from_slice(&(body.len() as u32).to_be_bytes());
            c.extend_from_slice(tag);
            c.extend_from_slice(body);
            c.extend_from_slice(&crc32(tag, body).to_be_bytes());
            out.extend_from_slice(&c);
        }
        let input = verified(out);
        let src = inspect(&input, &Limits::default()).unwrap();
        let work = normalize(&src, &input).unwrap();
        let step0 = work.pixel(0, 0).unwrap();
        let step1 = work.pixel(1, 0).unwrap();
        let step2 = work.pixel(2, 0).unwrap();
        assert_ne!(step0[0], step1[0], "16-bit 级差 0/1 在工作图里必须仍可区分");
        assert_ne!(step1[0], step2[0], "16-bit 级差 1/2 在工作图里必须仍可区分");
    }

    #[test]
    fn adapter_already_oriented_input_is_not_rotated_again() {
        // 构造一个方向 3 的源，但标记为"适配器已应用"：输出尺寸必须仍是存储尺寸
        let mut src = inspect(&verified(png_2x2(&[9, 9, 9, 255])), &Limits::default()).unwrap();
        src.orientation = OrientationState::Declared(Orientation::Rotate180);
        src.orientation_applied_by = AppliedBy::Adapter;
        src.stored_size = (4, 2);
        src.effective_size = (4, 2);
        // normalize 会因解码尺寸与探测尺寸不符而拒绝——这正说明"已转过的输入
        // 不能带着未转的尺寸进来"，防止悄悄双转
        let err = normalize(&src, &verified(png_2x2(&[9, 9, 9, 255]))).unwrap_err();
        assert_eq!(err.code(), IoErrorCode::Corrupt);
    }

    #[test]
    fn illegal_orientation_fails_at_normalize() {
        let mut src = inspect(&verified(png_2x2(&[1, 2, 3, 255])), &Limits::default()).unwrap();
        src.orientation = OrientationState::Illegal(0);
        let e = normalize(&src, &verified(png_2x2(&[1, 2, 3, 255]))).unwrap_err();
        assert_eq!(e.stage(), Stage::Geometry);
        assert_eq!(e.code(), IoErrorCode::InvalidOrientation);
    }

    #[test]
    fn normalize_applies_orientation_in_the_single_float_pass() {
        let input = verified(png_rgba8_with_orientation(3, 2, 6, |x, y| {
            [40 + x as u8 * 60, 20 + y as u8 * 90, 7, 255]
        }));
        let src = inspect(&input, &Limits::default()).unwrap();
        assert!(matches!(
            src.orientation,
            OrientationState::Declared(Orientation::Rotate90Clockwise)
        ));
        assert_eq!(src.stored_size, (3, 2));
        assert_eq!(src.effective_size, (2, 3));
        let work = normalize(&src, &input).unwrap();
        assert_eq!((work.width(), work.height()), (2, 3), "方向 6 必须交换宽高");
        for v in 0..3u32 {
            for u in 0..2u32 {
                let (x, y) = Orientation::Rotate90Clockwise.canonical_to_stored(u, v, 2, 3);
                let codes = [40 + x as u8 * 60, 20 + y as u8 * 90];
                let got = work.pixel(u, v).unwrap();
                for channel in 0..2 {
                    let expected = crate::icc::srgb_eotf(f32::from(codes[channel]) / 255.0);
                    assert!(
                        (got[channel] - expected).abs() <= 1e-6,
                        "({u},{v})[c{channel}] {} vs {expected}",
                        got[channel]
                    );
                }
                assert!((got[3] - 1.0).abs() <= 1e-6);
            }
        }
    }

    #[test]
    fn rotate_moves_corner_pixels_where_orientation_says() {
        // 180°：左上必须换到右下
        let mut img = WorkingImage::zeros(2, 2).unwrap();
        img.set_pixel(0, 0, [1.0, 0.0, 0.0, 1.0]);
        img.set_pixel(1, 1, [0.0, 0.0, 1.0, 1.0]);
        let r = rotate(&img, Orientation::Rotate180).unwrap();
        assert_eq!(r.pixel(1, 1), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(r.pixel(0, 0), Some([0.0, 0.0, 1.0, 1.0]));
        // 90°（方向 6）：宽高交换 + 存储左上角落到规范 (sh-1, 0)
        let mut rect = WorkingImage::zeros(4, 2).unwrap();
        rect.set_pixel(0, 0, [0.5, 0.5, 0.5, 1.0]);
        rect.set_pixel(3, 0, [0.25, 0.25, 0.25, 1.0]);
        let rr = rotate(&rect, Orientation::Rotate90Clockwise).unwrap();
        assert_eq!((rr.width(), rr.height()), (2, 4), "方向 6 必须交换宽高");
        assert_eq!(
            rr.pixel(1, 0),
            Some([0.5, 0.5, 0.5, 1.0]),
            "存储左上应到规范 (1,0)"
        );
        assert_eq!(
            rr.pixel(1, 3),
            Some([0.25, 0.25, 0.25, 1.0]),
            "存储右上应到规范 (1,3)"
        );
        // 镜像（方向 2）：宽高不变，但左右必须互换——只旋转不镜像的实现会在这里露馅
        let mut wide = WorkingImage::zeros(3, 2).unwrap();
        wide.set_pixel(0, 0, [1.0, 0.0, 0.0, 1.0]);
        wide.set_pixel(2, 1, [0.0, 1.0, 0.0, 1.0]);
        let m = rotate(&wide, Orientation::FlipHorizontal).unwrap();
        assert_eq!((m.width(), m.height()), (3, 2), "镜像不交换宽高");
        assert_eq!(m.pixel(2, 0), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(m.pixel(0, 1), Some([0.0, 1.0, 0.0, 1.0]));
    }
}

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

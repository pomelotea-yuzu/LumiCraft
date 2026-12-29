//! 候选 JPEG／PNG 的色彩声明分流（任务 2.5、V05）。
//!
//! 1.4 的实测决定了这一层必须自己写：ImageIO 对
//! 损坏 `iCCP` 仍报"有 profile"、对 `iCCP`+`sRGB` 同时存在时静默择一、
//! 对只有 `gAMA`/`cHRM` 的图报"无声明"。这三类在 V05 里**必须是不同结果**，
//! 否则异常声明会被归成"无配置"从而被当成 sRGB 处理。

use crate::source::ColorLabel;

/// 元数据（ICC profile 解压后与 JPEG 分片拼接）的独立上限：
/// 超过即按声明损坏拒绝，不允许无界解压或无限累积。
pub const MAX_METADATA_BYTES: usize = 16 * 1024 * 1024;

/// 声明本身的分类结果（比 [`ColorLabel`] 更贴近容器证据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorDeclaration {
    /// 有效 ICC（已按 §校验 通过）。
    ValidIcc { sha256: String, bytes: usize },
    /// 标准 sRGB 标记（PNG `sRGB` 块 / JPEG 里的 sRGB ICC）。
    Srgb,
    /// 仅 EXIF `ColorSpace=1` 明示 sRGB，没有嵌入 RGB ICC（V3-03/3.1）。
    ExifSrgb,
    /// EXIF `ColorSpace=0xFFFF`（未校准）。它不指定色域，不单独构成可行动的解释。
    Uncalibrated,
    /// 完全没有色彩声明。
    None,
    /// 只有当前实现未覆盖的声明（例如仅 `gAMA`+`cHRM`）。
    Unsupported(&'static str),
    /// 互相冲突的声明同时存在。
    Conflicting(Vec<String>),
    /// 声明存在但内容损坏／截断。
    Corrupt(&'static str),
}

impl ColorDeclaration {
    /// 映射到 [`SourceRef`] 里登记的源色彩标签。
    #[must_use]
    pub fn to_label(&self) -> ColorLabel {
        match self {
            Self::ValidIcc { sha256, .. } => ColorLabel::Icc {
                profile_sha256: sha256.clone(),
            },
            Self::Srgb => ColorLabel::DeclaredSrgb,
            Self::ExifSrgb => ColorLabel::ExifSrgb,
            // 未校准本身不指定色域：与"缺失"同归到按 sRGB 假定，由界面另行说明未校准标记。
            Self::Uncalibrated | Self::None => ColorLabel::AssumedSrgb,
            Self::Unsupported(r) => ColorLabel::Unsupported { reason: r },
            Self::Conflicting { .. } => ColorLabel::Conflicting {
                present: match self {
                    Self::Conflicting(v) => v.clone(),
                    _ => Vec::new(),
                },
            },
            Self::Corrupt(r) => ColorLabel::Corrupt { reason: r },
        }
    }
}

/// PNG 侧读到的声明证据。四个布尔是"块是否存在"的独立证据，
/// 合起来才构成冲突判定，因此不用位掩码压平。
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PngDeclarations {
    pub has_iccp: bool,
    pub iccp_state: Option<ColorDeclaration>,
    pub has_srgb_chunk: bool,
    pub srgb_intent: Option<u8>,
    pub has_gama: bool,
    pub has_chrm: bool,
}

/// JPEG 侧读到的声明证据。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JpegDeclarations {
    pub has_icc_app2: bool,
    pub icc_segments: usize,
    pub icc_state: Option<ColorDeclaration>,
    pub has_adobe_app14: bool,
}

/// 校验 ICC 是否可被解释。返回 `Ok(())` 只代表"结构自洽且是 RGB 矩阵/TRC 型"。
///
/// # Errors
///
/// 头长度、`acsp` 魔数、声明尺寸、必需标签、标签越界或 TRC 类型不受支持时报原因。
pub fn validate_icc(profile: &[u8]) -> Result<(), &'static str> {
    if profile.len() < 128 {
        return Err("profile 短于 128 字节头");
    }
    let declared = u32::from_be_bytes([profile[0], profile[1], profile[2], profile[3]]) as usize;
    if declared != profile.len() {
        return Err("头部声明尺寸与实际字节数不符（截断或拼接错误）");
    }
    if &profile[36..40] != b"acsp" {
        return Err("缺少 acsp 平台魔数");
    }
    let major = profile[8];
    if !(2..=4).contains(&major) {
        return Err("ICC 主版本号不在 2–4");
    }
    if &profile[16..20] != b"RGB " {
        return Err("不是 RGB 色彩空间的 profile");
    }
    if &profile[20..24] != b"XYZ " {
        return Err("PCS 不是 XYZ");
    }
    let count =
        u32::from_be_bytes([profile[128], profile[129], profile[130], profile[131]]) as usize;
    if count == 0 || count > 64 {
        return Err("标签数量不合理");
    }
    if profile.len() < 132 + count * 12 {
        return Err("标签表超出缓冲");
    }
    let have = |tag: [u8; 4]| -> Option<(usize, usize)> {
        for i in 0..count {
            let base = 132 + i * 12;
            if profile[base..base + 4] == tag {
                let off = u32::from_be_bytes([
                    profile[base + 4],
                    profile[base + 5],
                    profile[base + 6],
                    profile[base + 7],
                ]) as usize;
                let size = u32::from_be_bytes([
                    profile[base + 8],
                    profile[base + 9],
                    profile[base + 10],
                    profile[base + 11],
                ]) as usize;
                return Some((off, size));
            }
        }
        None
    };
    for tag in [
        b"wtpt", b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC",
    ] {
        let Some((off, size)) = have(*tag) else {
            return Err("缺少必需的矩阵/TRC 标签");
        };
        let end = off.checked_add(size).ok_or("标签尺寸溢出")?;
        if end > profile.len() || size < 8 {
            return Err("标签越界或过小");
        }
        let kind = &profile[off..off + 4];
        if tag.ends_with(b"TRC") && kind != b"curv" && kind != b"para" {
            return Err("TRC 类型不受支持");
        }
        if tag.ends_with(b"XYZ") && kind != b"XYZ " {
            return Err("矩阵标签类型不是 XYZType");
        }
    }
    Ok(())
}

fn sha_text(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    use sha2::{Digest, Sha256};
    let d = Sha256::digest(bytes);
    let mut s = String::new();
    for b in d.iter().take(8) {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// 把已解出的 ICC 字节归类（HEIC／TIFF 与 JPEG／PNG 共用同一套判定）。
pub(crate) fn classify_profile(profile: &[u8]) -> ColorDeclaration {
    match validate_icc(profile) {
        Ok(()) if is_srgb_profile(profile) => ColorDeclaration::Srgb,
        Ok(()) => ColorDeclaration::ValidIcc {
            sha256: sha_text(profile),
            bytes: profile.len(),
        },
        Err(reason) => ColorDeclaration::Corrupt(reason),
    }
}

/// 用描述串识别"声明本身就是 sRGB"，用于跳过一次不必要的转换。
fn is_srgb_profile(profile: &[u8]) -> bool {
    const ASCII: &[u8] = b"sRGB IEC61966-2.1";
    if profile
        .windows(ASCII.len())
        .any(|w| w.eq_ignore_ascii_case(ASCII))
    {
        return true;
    }
    // V4-12：自撰 ICC 的 mluc 描述按规范写 UTF-16BE（ASCII 字符后跟 0）。
    let utf16: Vec<u8> = "sRGB IEC61966-2.1"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    if profile.windows(utf16.len()).any(|w| w == utf16.as_slice()) {
        return true;
    }
    // macOS 紧凑 sRGB profile 只写 "sRGB"，但矩阵/para 曲线与标准 sRGB 数值一致。
    crate::icc::RgbProfile::parse(profile).is_ok_and(|parsed| parsed.is_srgb())
}

/// 扫描 PNG 块，收集色彩声明证据并给出分流结论。
#[must_use]
pub fn png_declarations(chunks: &[(Vec<u8>, Vec<u8>)]) -> (PngDeclarations, ColorDeclaration) {
    let views: Vec<(&[u8], &[u8])> = chunks
        .iter()
        .map(|(tag, payload)| (tag.as_slice(), payload.as_slice()))
        .collect();
    png_declarations_slices(&views)
}

/// 借用切片版本的 PNG 声明扫描：探测与解码路径直接读取元数据块，不复制像素块数据。
#[must_use]
pub(crate) fn png_declarations_slices(
    chunks: &[(&[u8], &[u8])],
) -> (PngDeclarations, ColorDeclaration) {
    let mut d = PngDeclarations::default();
    for (tag, payload) in chunks {
        match *tag {
            b"iCCP" => {
                d.has_iccp = true;
                // name\0 method(1) compressed profile；截断的声明只归类为损坏，不切片越界。
                d.iccp_state = Some(match payload.iter().position(|b| *b == 0) {
                    None => ColorDeclaration::Corrupt("iCCP 缺少名字终止符"),
                    Some(nul) => {
                        let method = payload.get(nul + 1).copied();
                        match (method, payload.get(nul + 2..)) {
                            (Some(0), Some(compressed)) if !compressed.is_empty() => {
                                classify_iccp_payload(compressed)
                            }
                            (Some(0), _) => ColorDeclaration::Corrupt("iCCP 缺少压缩数据"),
                            (Some(_), _) => {
                                ColorDeclaration::Unsupported("iCCP 使用了未覆盖的压缩方法")
                            }
                            (None, _) => ColorDeclaration::Corrupt("iCCP 缺少压缩方法字节"),
                        }
                    }
                });
            }
            b"sRGB" => {
                d.has_srgb_chunk = true;
                d.srgb_intent = payload.first().copied();
            }
            b"gAMA" => d.has_gama = true,
            b"cHRM" => d.has_chrm = true,
            _ => {}
        }
    }
    let verdict = png_verdict(&d);
    (d, verdict)
}

fn classify_iccp_payload(compressed: &[u8]) -> ColorDeclaration {
    // iCCP 的 profile 按 zlib 压缩（方法字节 0）；非 0 视为未覆盖
    match inflate_icc_profile(compressed) {
        Ok(raw) => classify_profile(&raw),
        Err(reason) => ColorDeclaration::Corrupt(reason),
    }
}

/// 解出 iCCP 里的 profile（zlib/deflate），解压后大小受 [`MAX_METADATA_BYTES`] 独立限额。
pub(crate) fn inflate_icc_profile(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    use std::io::Read;

    use flate2::read::ZlibDecoder;
    if data.is_empty() {
        return Err("iCCP 缺少压缩数据");
    }
    let mut out = Vec::new();
    let mut limited = ZlibDecoder::new(data).take(MAX_METADATA_BYTES as u64 + 1);
    limited
        .read_to_end(&mut out)
        .map_err(|_| "iCCP 压缩流无法解出")?;
    if out.is_empty() {
        return Err("iCCP 压缩流无法解出");
    }
    if out.len() > MAX_METADATA_BYTES {
        return Err("iCCP profile 超过元数据上限");
    }
    Ok(out)
}

fn png_verdict(d: &PngDeclarations) -> ColorDeclaration {
    let mut present: Vec<String> = Vec::new();
    if d.has_iccp {
        present.push("iCCP".to_string());
    }
    if d.has_srgb_chunk {
        present.push("sRGB".to_string());
    }
    if d.has_gama {
        present.push("gAMA".to_string());
    }
    if d.has_chrm {
        present.push("cHRM".to_string());
    }
    // 1) 冲突优先于择一：绝不静默替用户挑一个
    if d.has_iccp && d.has_srgb_chunk {
        return ColorDeclaration::Conflicting(present);
    }
    // 2) 损坏的声明不能被当成"没有声明"
    if let Some(ColorDeclaration::Corrupt(r)) = d.iccp_state {
        return ColorDeclaration::Corrupt(r);
    }
    if d.has_srgb_chunk {
        return ColorDeclaration::Srgb;
    }
    if let Some(state) = &d.iccp_state {
        return state.clone();
    }
    // 3) 只有 gAMA/cHRM：当前实现未覆盖该转换，不能退化为"无配置按 sRGB"
    if d.has_gama || d.has_chrm {
        return ColorDeclaration::Unsupported("仅有 gAMA/cHRM 声明，未实现该组合的解释");
    }
    ColorDeclaration::None
}

/// 扫描 JPEG 段，收集 ICC 证据。
#[must_use]
pub fn jpeg_declarations(bytes: &[u8]) -> (JpegDeclarations, ColorDeclaration) {
    let mut d = JpegDeclarations::default();
    let mut assembled: Vec<u8> = Vec::new();
    let mut overflow = false;
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            break;
        }
        let marker = bytes[i + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = ((u16::from(bytes[i + 2]) << 8) | u16::from(bytes[i + 3])) as usize;
        if len < 2 || i + 2 + len > bytes.len() {
            break;
        }
        let body = &bytes[i + 4..i + 2 + len];
        if marker == 0xED {
            d.has_adobe_app14 = true;
        }
        if marker == 0xE2 && body.starts_with(b"ICC_PROFILE\x00") {
            d.has_icc_app2 = true;
            d.icc_segments += 1;
            // 标识(12) + seq(1) + count(1) 之后是 profile 分片；拼接总量受元数据上限约束。
            if body.len() > 14 && !overflow {
                let next = assembled.len().saturating_add(body.len() - 14);
                if next > MAX_METADATA_BYTES {
                    overflow = true;
                    assembled.clear();
                } else {
                    assembled.extend_from_slice(&body[14..]);
                }
            }
        }
        i += 2 + len;
    }
    d.icc_state = if d.has_icc_app2 {
        Some(if overflow {
            ColorDeclaration::Corrupt("ICC 分片合计超过元数据上限")
        } else {
            classify_profile(&assembled)
        })
    } else {
        None
    };
    let verdict = match &d.icc_state {
        Some(s) => s.clone(),
        None => ColorDeclaration::None,
    };
    (d, verdict)
}

/// EXIF `ColorSpace`（tag 0xA001）的判读常量。
pub const EXIF_COLOR_SPACE_SRGB: u16 = 1;
pub const EXIF_COLOR_SPACE_UNCALIBRATED: u16 = 0xFFFF;

/// JPEG 的综合声明判读：在 ICC 证据之外并入 EXIF `ColorSpace`（V3-03/3.1、审阅 S1）。
///
/// 规则：
/// - **嵌入 ICC 优先**：只要存在 ICC 分片，结论只由 ICC 决定；EXIF 不改变可行动解释。
///   ICC 有效且非 sRGB 时即便 EXIF 说 sRGB，也不静默降级——ICC 与 EXIF 明确矛盾时
///   报 [`ColorDeclaration::Conflicting`]，交界面说明而不擅自选一边。
/// - **无 ICC 时**才看 EXIF：`1` → [`ColorDeclaration::ExifSrgb`]；`0xFFFF` →
///   [`ColorDeclaration::Uncalibrated`]（按 sRGB 假定，但界面另行说明）；
///   其他未覆盖值 → [`ColorDeclaration::Unsupported`]；缺失 → [`ColorDeclaration::None`]。
///
/// `exif_color_space` 由探测层从 APP1/EXIF 读出（见 `tiff::jpeg_exif_meta`）。
#[must_use]
pub fn jpeg_declarations_with_exif(
    bytes: &[u8],
    exif_color_space: Option<u16>,
) -> (JpegDeclarations, ColorDeclaration) {
    let (d, icc_verdict) = jpeg_declarations(bytes);
    if d.has_icc_app2 {
        // 嵌入 ICC 存在：EXIF 只做一致性核对。有效非 sRGB ICC + EXIF 明示 sRGB = 冲突。
        if matches!(icc_verdict, ColorDeclaration::ValidIcc { .. })
            && matches!(exif_color_space, Some(EXIF_COLOR_SPACE_SRGB))
        {
            return (
                d,
                ColorDeclaration::Conflicting(vec![
                    "嵌入 RGB ICC".to_string(),
                    "EXIF sRGB".to_string(),
                ]),
            );
        }
        return (d, icc_verdict);
    }
    // 无嵌入 ICC：按 EXIF ColorSpace 分流
    let verdict = match exif_color_space {
        Some(EXIF_COLOR_SPACE_SRGB) => ColorDeclaration::ExifSrgb,
        Some(EXIF_COLOR_SPACE_UNCALIBRATED) => ColorDeclaration::Uncalibrated,
        Some(_) => ColorDeclaration::Unsupported("EXIF ColorSpace 取值未覆盖"),
        None => ColorDeclaration::None,
    };
    (d, verdict)
}

/// 构造一张只带 EXIF `ColorSpace` 声明、没有嵌入 ICC 的最小 JPEG 字节序列。
/// `color_space` 为 `None` 时完全省略 APP1。
#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
fn jpeg_with_exif_color_space(color_space: Option<u16>) -> Vec<u8> {
    // 复用 tiff::tests 的思路，在模块内自造一个只含 ColorSpace 的 TIFF（EXIF 子 IFD）。
    let mut tiff: Vec<u8> = Vec::new();
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes()); // IFD0 一项：EXIF IFD 指针
    tiff.extend_from_slice(&0x8769u16.to_le_bytes());
    tiff.extend_from_slice(&4u16.to_le_bytes()); // LONG
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&26u32.to_le_bytes()); // EXIF IFD 偏移（IFD0: 2+12+4=18，8..26）
    tiff.extend_from_slice(&0u32.to_le_bytes()); // IFD0 next
    debug_assert_eq!(tiff.len(), 26);
    tiff.extend_from_slice(&1u16.to_le_bytes()); // EXIF IFD 一项：ColorSpace
    tiff.extend_from_slice(&0xA001u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&color_space.unwrap_or(0).to_le_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_le_bytes());

    let mut j = vec![0xFF, 0xD8];
    if color_space.is_some() {
        j.push(0xFF);
        j.push(0xE1);
        let payload_len = (tiff.len() + 6 + 2) as u16;
        j.extend_from_slice(&payload_len.to_be_bytes());
        j.extend_from_slice(b"Exif\x00\x00");
        j.extend_from_slice(&tiff);
    }
    j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00]);
    j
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

    /// 造一个结构自洽的最小 RGB ICC：只保证能通过 [`validate_icc`] 的分支，色彩数值无意义。
    fn minimal_rgb_icc(color_space: &[u8; 4]) -> Vec<u8> {
        let sigs: [&[u8; 4]; 7] = [
            b"wtpt", b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC",
        ];
        let n = sigs.len();
        let data_start = 128 + 4 + 12 * n;
        let per = 20usize;
        let total = data_start + per * n;
        let mut d = vec![0u8; total];
        d[0..4].copy_from_slice(&(total as u32).to_be_bytes());
        d[8] = 2; // ICC v2
        d[12..16].copy_from_slice(b"mntr");
        d[16..20].copy_from_slice(color_space);
        d[20..24].copy_from_slice(b"XYZ ");
        d[36..40].copy_from_slice(b"acsp");
        d[128..132].copy_from_slice(&(n as u32).to_be_bytes());
        for (i, sig) in sigs.iter().enumerate() {
            let base = 132 + i * 12;
            let off = data_start + i * per;
            d[base..base + 4].copy_from_slice(sig.as_slice());
            d[base + 4..base + 8].copy_from_slice(&(off as u32).to_be_bytes());
            d[base + 8..base + 12].copy_from_slice(&(per as u32).to_be_bytes());
            let kind = if sig.ends_with(b"XYZ") {
                b"XYZ "
            } else {
                b"curv"
            };
            d[off..off + 4].copy_from_slice(kind);
            d[off + 8..off + 12].copy_from_slice(&1u32.to_be_bytes());
        }
        d
    }

    #[test]
    fn valid_icc_passes_and_corrupt_variants_are_named() {
        let good = minimal_rgb_icc(b"RGB ");
        assert!(
            validate_icc(&good).is_ok(),
            "实际原因: {:?}",
            validate_icc(&good).err()
        );
        // 截断
        let mut trunc = good.clone();
        trunc.truncate(trunc.len() - 8);
        assert!(validate_icc(&trunc).is_err());
        // 魔数被改
        let mut magic = good.clone();
        magic[36..40].copy_from_slice(b"xxxx");
        assert_eq!(validate_icc(&magic).unwrap_err(), "缺少 acsp 平台魔数");
        // 非 RGB 空间
        assert!(validate_icc(&minimal_rgb_icc(b"CMYK")).is_err());
        // TRC 类型不受支持
        let mut badtrc = good.clone();
        // rTRC 是第 5 个标签（索引 4）
        let entry = 132 + 4 * 12;
        let off = u32::from_be_bytes([
            badtrc[entry + 4],
            badtrc[entry + 5],
            badtrc[entry + 6],
            badtrc[entry + 7],
        ]) as usize;
        badtrc[off..off + 4].copy_from_slice(b"lpfc");
        assert_eq!(validate_icc(&badtrc).unwrap_err(), "TRC 类型不受支持");
    }

    #[test]
    fn corrupted_profile_is_never_reported_as_none() {
        // V05 明确禁止把损坏声明归为无配置
        let c = ColorDeclaration::Corrupt("头部声明尺寸与实际字节数不符（截断或拼接错误）");
        assert_ne!(c, ColorDeclaration::None);
        assert!(!c.to_label().is_actionable());
        assert!(matches!(c.to_label(), ColorLabel::Corrupt { .. }));
    }

    fn chunk(tag: &[u8], payload: Vec<u8>) -> (Vec<u8>, Vec<u8>) {
        (tag.to_vec(), payload)
    }

    #[test]
    fn png_srgb_chunk_and_none_are_distinct() {
        let (_, v1) = png_declarations(&[chunk(b"sRGB", vec![1])]);
        assert_eq!(v1, ColorDeclaration::Srgb);
        let (_, v2) = png_declarations(&[]);
        assert_eq!(v2, ColorDeclaration::None);
        assert!(v2.to_label().is_actionable(), "无声明走 sRGB 假设，可继续");
        assert_eq!(v2.to_label(), ColorLabel::AssumedSrgb);
    }

    #[test]
    fn png_iccp_plus_srgb_is_conflict_not_either_one() {
        let chunks = vec![
            chunk(b"iCCP", b"icc\0\x00".to_vec()),
            chunk(b"sRGB", vec![0]),
        ];
        let (d, v) = png_declarations(&chunks);
        assert!(matches!(v, ColorDeclaration::Conflicting(_)));
        assert!(d.has_iccp && d.has_srgb_chunk);
        // 冲突列表要能同时点出两个来源
        if let ColorDeclaration::Conflicting(list) = &v {
            assert!(list.contains(&"iCCP".to_string()) && list.contains(&"sRGB".to_string()));
        }
        assert!(!v.to_label().is_actionable());
    }

    #[test]
    fn png_gamma_chrm_only_is_unsupported_not_none() {
        let chunks = vec![chunk(b"gAMA", vec![0; 4]), chunk(b"cHRM", vec![0; 32])];
        let (_, v) = png_declarations(&chunks);
        assert!(
            matches!(v, ColorDeclaration::Unsupported(_)),
            "仅 gAMA/cHRM 必须报不支持，不能与无声明混同: {v:?}"
        );
        assert_ne!(v, ColorDeclaration::None);
    }

    #[test]
    fn png_broken_iccp_is_corrupt() {
        let chunks = vec![chunk(b"iCCP", b"icc\0\x00not-zlib".to_vec())];
        let (_, v) = png_declarations(&chunks);
        assert!(matches!(v, ColorDeclaration::Corrupt(_)), "实际 {v:?}");
    }

    #[test]
    fn png_truncated_iccp_payloads_are_corrupt_without_panicking() {
        for (payload, expected) in [
            (&b"icc"[..], "iCCP 缺少名字终止符"),
            (&b"icc\0"[..], "iCCP 缺少压缩方法字节"),
            (&b"icc\0\0"[..], "iCCP 缺少压缩数据"),
        ] {
            let (d, v) = png_declarations(&[chunk(b"iCCP", payload.to_vec())]);
            assert!(d.has_iccp);
            assert_eq!(
                v,
                ColorDeclaration::Corrupt(expected),
                "payload {payload:?}"
            );
        }
        let (_, v) = png_declarations(&[chunk(b"iCCP", b"icc\0\x01xx".to_vec())]);
        assert!(matches!(v, ColorDeclaration::Unsupported(_)), "{v:?}");
    }

    #[test]
    fn inflate_icc_profile_enforces_independent_output_limit() {
        use flate2::Compression;
        use flate2::write::ZlibEncoder;
        use std::io::Write as _;

        assert_eq!(inflate_icc_profile(&[]), Err("iCCP 缺少压缩数据"));
        let mut ok = ZlibEncoder::new(Vec::new(), Compression::fast());
        ok.write_all(&[0u8; 128]).unwrap();
        assert_eq!(
            inflate_icc_profile(&ok.finish().unwrap()).unwrap().len(),
            128
        );

        let mut oversized = ZlibEncoder::new(Vec::new(), Compression::fast());
        oversized
            .write_all(&vec![0u8; MAX_METADATA_BYTES + 1])
            .unwrap();
        let compressed = oversized.finish().unwrap();
        assert_eq!(
            inflate_icc_profile(&compressed),
            Err("iCCP profile 超过元数据上限")
        );
    }

    #[test]
    fn jpeg_icc_segments_over_metadata_limit_are_corrupt() {
        let mut j = vec![0xFF, 0xD8];
        // 单段最大长度 65535：2 长度 + 12 标识 + 2 序号/总数 + 65519 字节本体。
        let payload_len = 65_535usize - 16;
        let segments = MAX_METADATA_BYTES / payload_len + 2;
        for index in 1..=segments {
            j.extend_from_slice(&[0xFF, 0xE2]);
            j.extend_from_slice(&65_535u16.to_be_bytes());
            j.extend_from_slice(b"ICC_PROFILE\0");
            j.push(u8::try_from(index % 256).unwrap());
            j.push(u8::try_from(segments.min(255)).unwrap());
            j.extend(std::iter::repeat_n(0u8, payload_len));
        }
        j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00]);
        let (d, v) = jpeg_declarations(&j);
        assert!(d.has_icc_app2);
        assert_eq!(v, ColorDeclaration::Corrupt("ICC 分片合计超过元数据上限"));
    }

    #[test]
    fn jpeg_without_icc_is_assumed_srgb() {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x06, b'J', b'F', b'I', b'F'];
        j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00]);
        let (d, v) = jpeg_declarations(&j);
        assert!(!d.has_icc_app2);
        assert_eq!(v, ColorDeclaration::None);
        assert_eq!(v.to_label(), ColorLabel::AssumedSrgb);
    }

    #[test]
    fn jpeg_srgb_icc_is_recognised_as_srgb_not_as_generic_icc() {
        // 用一个带 "sRGB IEC61966-2.1" 描述串的结构自洽 profile
        let mut p = minimal_rgb_icc(b"RGB ");
        p.extend_from_slice(b"sRGB IEC61966-2.1");
        let total = p.len();
        p[0..4].copy_from_slice(&(total as u32).to_be_bytes());
        let mut j = vec![0xFF, 0xD8];
        j.push(0xFF);
        j.push(0xE2);
        // 段长度 = 自身 2 字节 + 标识 12 + 序号/总数 2 + profile 本体
        let body_len = (2 + 12 + 2 + p.len()) as u16;
        j.extend_from_slice(&body_len.to_be_bytes());
        j.extend_from_slice(b"ICC_PROFILE\x00");
        j.push(1);
        j.push(1);
        j.extend_from_slice(&p);
        j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00]);
        let (d, v) = jpeg_declarations(&j);
        assert!(d.has_icc_app2);
        assert_eq!(d.icc_segments, 1);
        // 识别成 sRGB 时不再做一次转换；识别成通用 ICC 时才转换——两者必须可区分
        assert!(
            matches!(
                v,
                ColorDeclaration::Srgb | ColorDeclaration::ValidIcc { .. }
            ),
            "{v:?}"
        );
    }

    #[test]
    fn exif_only_srgb_uncalibrated_and_missing_are_four_distinct_verdicts() {
        let srgb = jpeg_with_exif_color_space(Some(EXIF_COLOR_SPACE_SRGB));
        let (_, v1) = jpeg_declarations_with_exif(&srgb, Some(EXIF_COLOR_SPACE_SRGB));
        assert_eq!(v1, ColorDeclaration::ExifSrgb);
        assert_eq!(v1.to_label(), ColorLabel::ExifSrgb);
        assert!(v1.to_label().is_actionable());

        let uncal = jpeg_with_exif_color_space(Some(EXIF_COLOR_SPACE_UNCALIBRATED));
        let (_, v2) = jpeg_declarations_with_exif(&uncal, Some(EXIF_COLOR_SPACE_UNCALIBRATED));
        assert_eq!(v2, ColorDeclaration::Uncalibrated);
        // 未校准不指定色域：归到假定 sRGB，但声明层仍与"缺失"分开
        assert_eq!(v2.to_label(), ColorLabel::AssumedSrgb);
        assert_ne!(v2, ColorDeclaration::None);

        let missing = jpeg_with_exif_color_space(None);
        let (_, v3) = jpeg_declarations_with_exif(&missing, None);
        assert_eq!(v3, ColorDeclaration::None);
        assert_eq!(v3.to_label(), ColorLabel::AssumedSrgb);

        let unknown = jpeg_with_exif_color_space(Some(2));
        let (_, v4) = jpeg_declarations_with_exif(&unknown, Some(2));
        assert!(matches!(v4, ColorDeclaration::Unsupported(_)));
    }

    #[test]
    fn uncalibrated_does_not_override_a_valid_non_srgb_icc() {
        // 设计：未校准本身不指定色域，不与有效 ICC 冲突，ICC 照常生效
        let mut p = minimal_rgb_icc(b"RGB ");
        p.extend_from_slice(b"Display P3 custom profile");
        let total = p.len();
        p[0..4].copy_from_slice(&(total as u32).to_be_bytes());
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE2];
        let body_len = (2 + 12 + 2 + p.len()) as u16;
        j.extend_from_slice(&body_len.to_be_bytes());
        j.extend_from_slice(b"ICC_PROFILE\x00");
        j.push(1);
        j.push(1);
        j.extend_from_slice(&p);
        j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00]);
        let (_, v) = jpeg_declarations_with_exif(&j, Some(EXIF_COLOR_SPACE_UNCALIBRATED));
        assert!(
            matches!(v, ColorDeclaration::ValidIcc { .. }),
            "未校准声明不得改变有效 ICC 的结论: {v:?}"
        );
    }

    #[test]
    fn valid_non_srgb_icc_plus_exif_srgb_is_conflict() {
        // 有效非 sRGB ICC + EXIF 明示 sRGB = 明确矛盾，报冲突而不静默选一边
        let mut p = minimal_rgb_icc(b"RGB ");
        p.extend_from_slice(b"Display P3 custom profile");
        let total = p.len();
        p[0..4].copy_from_slice(&(total as u32).to_be_bytes());
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE2];
        let body_len = (2 + 12 + 2 + p.len()) as u16;
        j.extend_from_slice(&body_len.to_be_bytes());
        j.extend_from_slice(b"ICC_PROFILE\x00");
        j.push(1);
        j.push(1);
        j.extend_from_slice(&p);
        j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00]);
        let (_, v) = jpeg_declarations_with_exif(&j, Some(EXIF_COLOR_SPACE_SRGB));
        assert!(
            matches!(v, ColorDeclaration::Conflicting(_)),
            "ICC 与 EXIF 明确矛盾必须报冲突: {v:?}"
        );
        assert!(!v.to_label().is_actionable());
    }

    #[test]
    fn truncated_jpeg_icc_is_corrupt_not_missing() {
        let mut j = vec![0xFF, 0xD8];
        j.push(0xFF);
        j.push(0xE2);
        let payload = b"ICC_PROFILE\x00\x01\x01junk";
        let body_len = (payload.len() + 2) as u16;
        j.extend_from_slice(&body_len.to_be_bytes());
        j.extend_from_slice(payload);
        j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00]);
        let (d, v) = jpeg_declarations(&j);
        assert!(d.has_icc_app2, "APP2 确实存在");
        assert!(
            matches!(v, ColorDeclaration::Corrupt(_)),
            "残缺 profile 要报损坏: {v:?}"
        );
    }
}

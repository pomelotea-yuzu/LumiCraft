//! 按内容识别格式（任务 2.1、V01）。
//!
//! 后缀**不参与判定**。1.4 的实测：ImageIO 把 NEF 报成 `public.tiff`，所以厂商 RAW
//! 必须自己从 TIFF 容器的 `Make` 里认出来，否则会被路由到普通解码并静默拿到内嵌预览。

use crate::heif::{HeicVerdict, verify_heic};
use crate::tiff::{
    DngSignature, TiffImageInfo, TiffMeta, dng_signature, jpeg_exif_meta, parse_tiff,
    parse_tiff_image, tiff_raw_evidence,
};

/// 已识别的容器类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Png,
    Jpeg,
    /// RIFF/WebP 容器，静态单帧（V3-05/1.2）。动画序列另作拒绝。
    WebP,
    /// ISO BMFF 容器，且静态主项判据已核对（C25）。
    Heic,
    /// ISO BMFF 的 AVIF 静态主图（V3-05/1.2）。`avis` 序列不在此列。
    Avif,
    /// TIFF 容器，且 `Make` 指向已知相机厂商 → 按 RAW 处理。
    Raw(RawFlavor),
    /// TIFF 容器但不是已知厂商 RAW。
    Tiff,
    /// 认不出来的内容。
    Unknown,
}

/// 厂商 RAW 变体，用于给 macOS 适配器提供 identifierHint。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawFlavor {
    Nikon,
    Canon,
    CanonCr3,
    Fuji,
    Olympus,
    Panasonic,
    Ricoh,
    SonyArw,
    /// Adobe `DNG`（含手机 DNG）：有 `DNGVersion` 原始目录，不依赖厂商名单。
    Dng,
    /// Apple `ProRAW`（`DNG` 变体，`Make`/`Model` 核实为 Apple iPhone）。
    AppleProRaw,
    /// TIFF 容器但厂商未登记。
    UnknownRaw,
}

impl RawFlavor {
    /// macOS 侧的厂商 RAW UTI。未知厂商返回 `None`：宁可报不支持，也不给一个
    /// 会让 `CIRAWFilter` 静默回退到内嵌预览的 hint。
    #[must_use]
    pub const fn ciraw_uti(self) -> Option<&'static str> {
        match self {
            Self::Nikon => Some("com.nikon.raw-image"),
            Self::Canon => Some("com.canon.cr2-raw-image"),
            Self::CanonCr3 => Some("com.canon.cr3-raw-image"),
            Self::Fuji => Some("com.fuji.raw-image"),
            Self::Olympus => Some("com.olympus.raw-image"),
            Self::Panasonic => Some("com.panasonic.raw-image"),
            Self::Ricoh => Some("com.pentax.raw-image"),
            Self::SonyArw => Some("com.sony.arw-raw-image"),
            // DNG 与 ProRAW 都是 DNG 容器，Apple 用 adobe raw-image UTI 识别。
            Self::Dng | Self::AppleProRaw => Some("com.adobe.raw-image"),
            Self::UnknownRaw => None,
        }
    }
}

/// 探测结果：容器 + 同一份字节里读到的 metadata。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub container: Container,
    pub meta: Option<TiffMeta>,
    /// 仅 `Container::Heic` 有值：静态主项验证结论。
    pub heic: Option<HeicVerdict>,
    /// 仅 `Container::Tiff`／`Raw` 有值：IFD0 主图结构（C25 探测共用）。
    pub tiff_image: Option<TiffImageInfo>,
}

/// CR3（佳能 ISO-BMFF RAW）判据。ftyp 的 major/compatible brand 含 `crx `，
/// 且 ftyp 盒长合法、其后还有至少一个边界自洽的盒（moov/uuid）——不是只写品牌两个字。
/// 有界的盒遍历，越界或矛盾按"不是 CR3"处理，交给后续分流，不猜。
#[must_use]
fn verify_cr3(bytes: &[u8]) -> bool {
    const MAX_BOXES: usize = 16;
    let be32 = |o: usize| -> Option<u32> {
        let s = bytes.get(o..o + 4)?;
        Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    };
    let Some(size) = be32(0) else {
        return false;
    };
    // ftyp 盒：长度 ≥16（size+type+major+minor），且不越界、type 必须是 ftyp。
    if size < 16 || bytes.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let ftyp_end = match usize::try_from(size) {
        Ok(v) if v <= bytes.len() => v,
        _ => return false,
    };
    // major brand（8..12）或 compatible brands（16..ftyp_end，按 4 字节步进）含 crx。
    let has_crx = bytes.get(8..12) == Some(b"crx ")
        || (16..ftyp_end)
            .step_by(4)
            .any(|o| bytes.get(o..o + 4) == Some(b"crx "));
    if !has_crx {
        return false;
    }
    // ftyp 之后至少有一个边界自洽的盒，证明有实际媒体结构而非伪造品牌。
    let mut off = ftyp_end;
    for _ in 0..MAX_BOXES {
        if off >= bytes.len() {
            return false;
        }
        let Some(next_size) = be32(off) else {
            return false;
        };
        if next_size < 8 {
            return false;
        }
        let Some(next_end) = usize::try_from(next_size)
            .ok()
            .and_then(|n| off.checked_add(n))
        else {
            return false;
        };
        if next_end > bytes.len() {
            return false;
        }
        let kind = bytes.get(off + 4..off + 8);
        if kind == Some(b"moov") || kind == Some(b"uuid") {
            return true;
        }
        off = next_end;
    }
    false
}

/// RIFF/WebP 静态单帧判据（V3-05/1.3）。只按内容结构判定：
/// `RIFF` + 声明长度自洽 + `WEBP` + 首帧为 `VP8 `/`VP8L`/`VP8X`，且不含动画 chunk
/// （`ANIM`/`ANMF`）。有界遍历 chunk 头，越界/矛盾一律按"不是静态 WebP"处理。
#[must_use]
fn verify_webp(bytes: &[u8]) -> bool {
    const MAX_CHUNKS: usize = 32;
    if bytes.len() < 16 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return false;
    }
    // RIFF size 是从偏移 8 起（含 fourcc 与 chunk 数据）的字节数；允许末尾 1 字节填充。
    let declared = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let riff_end = match usize::try_from(declared)
        .ok()
        .and_then(|n| n.checked_add(8))
    {
        Some(end) if end <= bytes.len() => end,
        _ => return false,
    };
    let mut off = 12usize;
    let mut saw_frame = false;
    for _ in 0..MAX_CHUNKS {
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
        // 动画序列明确拒绝：静态读片链不处理时间轴。
        if kind == *b"ANIM" || kind == *b"ANMF" {
            return false;
        }
        let payload_end = match usize::try_from(size)
            .ok()
            .and_then(|n| off.checked_add(8).and_then(|s| s.checked_add(n)))
        {
            Some(end) if end <= riff_end => end,
            _ => return false,
        };
        if kind == *b"VP8 " || kind == *b"VP8L" || kind == *b"VP8X" {
            saw_frame = true;
        }
        // chunk 按偶数字节对齐。
        off = payload_end + (size as usize & 1);
    }
    saw_frame
}

/// AVIF 静态主图判据（V3-05/1.2）：ftyp 的 major/compatible brand 含 `avif`，
/// 且不含 `avis`（序列）或 CR3 的 `crx`。CR3 已在调用前分流，这里只识别静态主图。
#[must_use]
fn is_avif_still(bytes: &[u8]) -> bool {
    let Some(size) = bytes
        .get(0..4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    else {
        return false;
    };
    if size < 16 || bytes.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let Ok(ftyp_end) = usize::try_from(size) else {
        return false;
    };
    if ftyp_end > bytes.len() {
        return false;
    }
    // major brand（8..12）与 compatible brands（16..ftyp_end，4 字节步进）。
    // `avis` 序列品牌一旦出现即拒绝；`avif` 静态品牌才接纳。
    let mut has_avif = false;
    for brand in bytes[8..ftyp_end].as_chunks::<4>().0 {
        if brand == b"avis" {
            return false;
        }
        if brand == b"avif" {
            has_avif = true;
        }
    }
    has_avif
}

/// RAF（富士 RAW）判据：固定文件头 `FUJIFILMCCD-RAW ` + 版本字节，且长度足够容纳头。
/// 数据区边界由 Apple 适配器在显影时核验，这里只做内容分流、不把坏文件伪装成可编辑。
#[must_use]
fn verify_raf(bytes: &[u8]) -> bool {
    bytes.len() >= 16 && bytes.starts_with(b"FUJIFILM") && bytes.get(8..16) == Some(b"CCD-RAW ")
}

/// RAF 头部 0x54/0x58 存内嵌 JPEG 预览的偏移与长度（均大端）；EXIF 方向/computed 信息
/// 位于该预览的 APP1 段。头部不完整、偏移越界或预览不是 JPEG 时返回 None，不猜方向。
const RAF_PREVIEW_OFFSET_AT: usize = 0x54;
const RAF_PREVIEW_LENGTH_AT: usize = 0x58;
const RAF_PREVIEW_HEADER_END: usize = 0x5C;
/// 只扫描预览头部的前 1 MiB 找 APP1，避免对超大/异常预览做无界遍历。
const RAF_EXIF_SCAN_LIMIT: usize = 1 << 20;

fn raf_embedded_meta(bytes: &[u8]) -> Option<TiffMeta> {
    if bytes.len() < RAF_PREVIEW_HEADER_END {
        return None;
    }
    let offset = u32::from_be_bytes(
        bytes
            .get(RAF_PREVIEW_OFFSET_AT..RAF_PREVIEW_HEADER_END - 4)?
            .try_into()
            .ok()?,
    );
    let length = u32::from_be_bytes(
        bytes
            .get(RAF_PREVIEW_LENGTH_AT..RAF_PREVIEW_HEADER_END)?
            .try_into()
            .ok()?,
    );
    let offset = usize::try_from(offset).ok()?;
    let length = usize::try_from(length).ok()?;
    if length < 4 {
        return None;
    }
    let end = offset.checked_add(length)?;
    let preview = bytes.get(offset..end)?;
    if preview.get(0..2) != Some(&[0xFF, 0xD8]) {
        return None;
    }
    let scan_end = preview.len().min(RAF_EXIF_SCAN_LIMIT);
    jpeg_exif_meta(&preview[..scan_end])
}

/// 只读前若干字节即可定类的"魔数"表。
#[allow(
    clippy::too_many_lines,
    reason = "内容分流逐类核对容器结构，顺序即正确性"
)]
#[must_use]
pub fn probe(bytes: &[u8]) -> Probe {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Probe {
            container: Container::Png,
            meta: None,
            heic: None,
            tiff_image: None,
        };
    }
    // RIFF/WebP：V3-05/1.2。后缀不参与，按 RIFF size 自洽 + WEBP fourcc + 静态单帧
    // chunk（VP8 / VP8L / VP8X 且无 ANIM/ANMF）识别；动画序列明确不当静态输入。
    if verify_webp(bytes) {
        return Probe {
            container: Container::WebP,
            meta: None,
            heic: None,
            tiff_image: None,
        };
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Probe {
            container: Container::Jpeg,
            meta: crate::tiff::jpeg_exif_meta(bytes),
            heic: None,
            tiff_image: None,
        };
    }
    // RAF（富士 RAW）：固定文件头，先于通用容器分流识别。
    // 富士 TIFF/EXIF 不独立成块（方向 8 等竖拍信息在内嵌 JPEG 预览的 APP1 里），
    // 不读预览元数据会把方向当 1，导致 CIRAWFilter 已按方向旋转后的尺寸校验失败。
    if verify_raf(bytes) {
        return Probe {
            container: Container::Raw(RawFlavor::Fuji),
            meta: raf_embedded_meta(bytes),
            heic: None,
            tiff_image: None,
        };
    }
    // ISO BMFF：4 字节盒长 + 'ftyp'。CR3（crx 品牌）先分流为 RAW，
    // 再走 HEIC 的有界结构验证；通用 ftyp 或子串匹配都不算数（D1）。
    if bytes.len() >= 8 {
        let box_size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        // V3-04/1.2：声明的 ftyp 盒长不得越界（截断/损坏文件不冒充 HEIC/CR3）。
        if box_size >= 8 && usize::try_from(box_size).is_ok_and(|n| n <= bytes.len()) {
            let kind = [bytes[4], bytes[5], bytes[6], bytes[7]];
            if kind == *b"ftyp" {
                if verify_cr3(bytes) {
                    return Probe {
                        container: Container::Raw(RawFlavor::CanonCr3),
                        meta: None,
                        heic: None,
                        tiff_image: None,
                    };
                }
                // V3-05/1.2：avif 静态主图独立分流，先于 HEIC 验证。CR3 已在上方拦走。
                // `avis` 序列品牌不当静态输入（由 is_avif_still 判定）。
                if is_avif_still(bytes) {
                    return Probe {
                        container: Container::Avif,
                        meta: None,
                        heic: None,
                        tiff_image: None,
                    };
                }
                let verdict = verify_heic(bytes);
                return Probe {
                    container: Container::Heic,
                    meta: None,
                    heic: Some(verdict),
                    tiff_image: None,
                };
            }
        }
    }
    if (bytes.starts_with(b"II\x2a\x00") || bytes.starts_with(b"MM\x00\x2a")) && bytes.len() >= 8 {
        let meta = parse_tiff(bytes);
        let image = parse_tiff_image(bytes);
        // V3-04/1.2：DNG/ProRAW 优先按 DNGVersion 原始目录识别，不依赖厂商名单。
        // 证据不足（无合法 DNGVersion）才落回下面的 Make 分流，绝不凭扩展名。
        let container = if let Some(sig) = dng_signature(bytes) {
            classify_dng(&sig)
        } else {
            // D1：相机 Make／EXIF 不是 RAW 证据。TIFF 容器路由 RAW 的判据分三层：
            // 1) 有结构性原始证据（CFA／LinearRaw）→ RAW；
            // 2) 没有原始证据、但 IFD0 就是普通 RGB 主图（已测普通 TIFF 形态）→ 普通 TIFF；
            // 3) 其余形态维持旧 Make 分流，不改变既有 RAW 行为。
            match meta.as_ref().and_then(|m| m.make.as_deref()) {
                Some(make) => {
                    if tiff_raw_evidence(bytes) {
                        match raw_flavor_for_make(make, bytes) {
                            Some(f) => Container::Raw(f),
                            None => Container::Tiff,
                        }
                    } else if is_ordinary_tiff_structure(image.as_ref()) {
                        Container::Tiff
                    } else {
                        match raw_flavor_for_make(make, bytes) {
                            Some(f) => Container::Raw(f),
                            None => Container::Tiff,
                        }
                    }
                }
                None => Container::Tiff,
            }
        };
        return Probe {
            container,
            meta,
            heic: None,
            tiff_image: image,
        };
    }
    Probe {
        container: Container::Unknown,
        meta: None,
        heic: None,
        tiff_image: None,
    }
}

/// IFD0 是否长成"普通 RGB 主图"：全尺寸 RGB、每样本 8/16 位、无压缩、chunky。
/// 结构存疑（标签缺失、类型不符）按非普通处理，维持保守的旧分流。
fn is_ordinary_tiff_structure(image: Option<&TiffImageInfo>) -> bool {
    let Some(info) = image else {
        return false;
    };
    info.width > 0
        && info.height > 0
        && info.photometric == 2
        && info.compression == 1
        && info.samples_per_pixel == 3
        && info.planar_config == 1
        && info.bits_per_sample.len() == 3
        && info.bits_per_sample.iter().all(|b| *b == 8 || *b == 16)
        && info
            .sample_format
            .as_ref()
            .is_none_or(|f| f.iter().all(|v| *v == 1))
        && info.sub_ifds.is_empty()
}

/// V3-04/1.2：按 DNG 签名分流。有合法 `DNGVersion` 即 DNG RAW（不依赖厂商名单）；
/// 仅当 `Make`/`Model` 核实为 Apple iPhone 才单列 `ProRAW`。
fn classify_dng(sig: &DngSignature) -> Container {
    if sig.pro_raw {
        Container::Raw(RawFlavor::AppleProRaw)
    } else {
        Container::Raw(RawFlavor::Dng)
    }
}

fn raw_flavor_for_make(make: &str, bytes: &[u8]) -> Option<RawFlavor> {
    let up = make.to_ascii_uppercase();
    if up.contains("NIKON") {
        return Some(RawFlavor::Nikon);
    }
    if up.contains("OLYMPUS") || up.contains("OM DIGITAL") {
        return Some(RawFlavor::Olympus);
    }
    if up.contains("PANASONIC") || (up.contains("LEICA") && bytes.windows(4).any(|w| w == b"8BPS"))
    {
        return Some(RawFlavor::Panasonic);
    }
    if up.contains("RICOH") || up.contains("PENTAX") {
        return Some(RawFlavor::Ricoh);
    }
    if up.contains("SONY") {
        return Some(RawFlavor::SonyArw);
    }
    if up.contains("FUJIFILM") {
        return Some(RawFlavor::Fuji);
    }
    if up.contains("CANON") {
        // CR3 是 ISO-BMFF 容器，不走 TIFF 分支；这里只覆盖 CR2
        return Some(RawFlavor::Canon);
    }
    None
}

impl Container {
    /// 交给 macOS 适配器的 RAW UTI；非 RAW 或未知厂商都是 `None`。
    #[must_use]
    pub const fn ciraw_uti(self) -> Option<&'static str> {
        match self {
            Self::Raw(f) => f.ciraw_uti(),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_raw(self) -> bool {
        matches!(self, Self::Raw(_))
    }
}

/// 后缀是否与内容一致（仅用于诊断，不参与路由）。
#[must_use]
pub fn extension_matches(path_ext: &str, container: Container) -> bool {
    let e = path_ext.to_ascii_lowercase();
    match container {
        Container::Png => e == "png",
        Container::Jpeg => e == "jpg" || e == "jpeg",
        Container::WebP => e == "webp",
        Container::Heic => e == "heic" || e == "heif",
        Container::Avif => e == "avif",
        Container::Raw(_) => matches!(
            e.as_str(),
            "nef" | "cr2" | "cr3" | "arw" | "raf" | "orf" | "rw2" | "dng" | "nrw"
        ),
        Container::Tiff => e == "tif" || e == "tiff",
        Container::Unknown => false,
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::trivially_copy_pass_by_ref
    )]

    use super::*;

    fn nikon_tiff() -> Vec<u8> {
        // II*\0 + IFD0 一条 Make（放 heap）
        let mut v = Vec::new();
        v.extend_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
        v.extend_from_slice(&1u16.to_le_bytes()); // 1 条
        let make = b"NIKON CORPORATION\0";
        v.extend_from_slice(&0x010Fu16.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&(make.len() as u32).to_le_bytes());
        let heap = 8 + 2 + 12 + 4;
        v.extend_from_slice(&(heap as u32).to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(make);
        v
    }

    #[test]
    fn png_and_jpeg_magic_win_over_extension() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        assert_eq!(probe(&png).container, Container::Png);
        assert!(!extension_matches("jpg", Container::Png));

        let jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, b'J', b'F'];
        assert_eq!(probe(&jpg).container, Container::Jpeg);
    }

    #[test]
    fn raw_is_not_routed_as_tiff_or_jpeg() {
        let p = probe(&nikon_tiff());
        assert_eq!(p.container, Container::Raw(RawFlavor::Nikon));
        assert_eq!(p.container.ciraw_uti(), Some("com.nikon.raw-image"));
        // 关键：伪造成 .jpg 后缀也仍然被判成 RAW（后缀不参与判定），
        // 同时 mismatch 被记下来供诊断——V01 要的就是这两件事同时成立
        assert_eq!(p.container, Container::Raw(RawFlavor::Nikon));
        assert!(
            !extension_matches("jpg", p.container),
            "jpg 后缀与 RAW 内容应报不一致"
        );
    }

    #[test]
    fn plain_tiff_stays_tiff() {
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
        let p = probe(&v);
        assert_eq!(p.container, Container::Tiff, "非厂商 TIFF 不得被当成 RAW");
        assert_eq!(p.container.ciraw_uti(), None);
    }

    /// C25 D1：带相机 EXIF 的普通 RGB TIFF（如外部堆栈输出）是普通图，不是 RAW。
    #[test]
    fn camera_exif_on_ordinary_rgb_tiff_is_not_raw() {
        // 布局：头(8) | IFD0 表 | 堆（make+model+bits）
        let entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (0x0100, 4, 1, 5600u32.to_le_bytes().to_vec()),
            (0x0101, 4, 1, 3728u32.to_le_bytes().to_vec()),
            (0x0102, 3, 3, Vec::new()), // 堆外，稍后填
            (0x0103, 3, 1, 1u16.to_le_bytes().to_vec()),
            (0x0106, 3, 1, 2u16.to_le_bytes().to_vec()),
            (0x010F, 2, 6, b"Nikon\0".to_vec()),
            (0x0110, 2, 5, b"Z fc\0".to_vec()),
            (0x0112, 3, 1, 1u16.to_le_bytes().to_vec()),
            (0x0115, 3, 1, 3u16.to_le_bytes().to_vec()),
            (0x011C, 3, 1, 1u16.to_le_bytes().to_vec()),
        ];
        let ifd_size = 2 + entries.len() * 12 + 4;
        let heap_base = 8 + ifd_size;
        // 堆顺序 = 表项顺序：make(6) + model(5) + bits(6)
        let bits_at = heap_base + 6 + 5;
        let mut v = Vec::new();
        v.extend_from_slice(b"II\x2a\x00");
        v.extend_from_slice(&8u32.to_le_bytes());
        let mut filled = entries;
        for e in &mut filled {
            if e.0 == 0x0102 {
                e.3 = (bits_at as u32).to_le_bytes().to_vec();
            }
        }
        write_ifd_at(&mut v, 8, &filled, heap_base, 0);
        for b in [16u16, 16, 16] {
            v.extend_from_slice(&b.to_le_bytes());
        }
        let p = probe(&v);
        assert_eq!(
            p.container,
            Container::Tiff,
            "相机 Make + 普通 RGB 主图必须按普通 TIFF 分流（D1）"
        );
        assert_eq!(p.container.ciraw_uti(), None);
    }

    /// C25 D1：CFA 证据存在时，即使 IFD0 是缩略图也维持 RAW 分流。
    #[test]
    fn cfa_evidence_routes_to_raw_despite_camera_make() {
        // IFD0（缩略图形态）+ SubIFD 带 CFA
        // 布局：头(8) | IFD0 表 | 堆（make+model+bits）| IFD1 表（CFA）
        let mut ifd0_entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (0x00FE, 4, 1, 1u32.to_le_bytes().to_vec()),
            (0x0100, 3, 1, 160u16.to_le_bytes().to_vec()),
            (0x0101, 3, 1, 120u16.to_le_bytes().to_vec()),
            (0x0102, 3, 3, Vec::new()), // 堆外，稍后填
            (0x010F, 2, 6, b"Nikon\0".to_vec()),
            (0x0110, 2, 5, b"Z fc\0".to_vec()),
            (0x0115, 3, 1, 3u16.to_le_bytes().to_vec()),
            (0x014A, 4, 1, Vec::new()), // SubIFD 偏移稍后填
        ];
        let ifd0_size = 2 + ifd0_entries.len() * 12 + 4;
        let heap_base = 8 + ifd0_size;
        let heap_len = 6 + 5 + 6; // make + model + bits
        let ifd1_at = heap_base + heap_len;
        for e in &mut ifd0_entries {
            if e.0 == 0x0102 {
                // bits 在堆里排 make(6)+model(5) 之后
                e.3 = ((heap_base + 11) as u32).to_le_bytes().to_vec();
            }
            if e.0 == 0x014A {
                e.3 = (ifd1_at as u32).to_le_bytes().to_vec();
            }
        }
        let mut v = Vec::new();
        v.extend_from_slice(b"II\x2a\x00");
        v.extend_from_slice(&8u32.to_le_bytes());
        write_ifd_at(&mut v, 8, &ifd0_entries, heap_base, 0);
        assert_eq!(v.len(), heap_base + 11, "堆里应有 make+model 共 11 字节");
        for b in [8u16, 8, 8] {
            v.extend_from_slice(&b.to_le_bytes());
        }
        assert_eq!(v.len(), ifd1_at);
        // IFD1：CFA
        let ifd1_entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (0x0100, 3, 1, 5568u16.to_le_bytes().to_vec()),
            (0x0102, 3, 1, 14u16.to_le_bytes().to_vec()),
            (0x0106, 3, 1, 32_803u16.to_le_bytes().to_vec()),
        ];
        write_ifd_at(&mut v, ifd1_at, &ifd1_entries, ifd1_at + 2 + 3 * 12 + 4, 0);
        let p = probe(&v);
        assert_eq!(
            p.container,
            Container::Raw(RawFlavor::Nikon),
            "CFA 证据必须维持 RAW 分流"
        );
    }

    fn write_ifd_at(
        v: &mut Vec<u8>,
        at: usize,
        entries: &[(u16, u16, u32, Vec<u8>)],
        heap_base: usize,
        next: u32,
    ) {
        if v.len() < at {
            v.resize(at, 0);
        }
        v.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        let mut heap: Vec<u8> = Vec::new();
        for (tag, typ, count, val) in entries {
            v.extend_from_slice(&tag.to_le_bytes());
            v.extend_from_slice(&typ.to_le_bytes());
            v.extend_from_slice(&count.to_le_bytes());
            if val.len() <= 4 {
                let mut pad = val.clone();
                pad.resize(4, 0);
                v.extend_from_slice(&pad);
            } else {
                v.extend_from_slice(&((heap_base + heap.len()) as u32).to_le_bytes());
                heap.extend_from_slice(val);
            }
        }
        v.extend_from_slice(&next.to_le_bytes());
        v.extend_from_slice(&heap);
    }

    #[test]
    fn unrecognised_content_is_unknown() {
        assert_eq!(
            probe(b"just some text, not an image").container,
            Container::Unknown
        );
        assert_eq!(probe(&[0x00; 8]).container, Container::Unknown);
        // C25：ftyp 盒会被认出 ISO BMFF 容器，avif 品牌曾落到 HEIC/Unsupported；
        // V3-05/1.2 起 avif 独立分流为 Container::Avif（静态主图）。
        let mut f = b"\x00\x00\x00\x18ftypavif".to_vec();
        f.resize(32, 0);
        let p = probe(&f);
        assert_eq!(p.container, Container::Avif);
        assert!(p.heic.is_none());
    }

    /// V3-05/1.2：RIFF/WebP 静态单帧按内容识别；动画序列拒绝。
    #[test]
    fn v305_webp_static_routes_and_animation_rejected() {
        // 合法静态 WebP：RIFF size 覆盖 'WEBP'+VP8L chunk。
        let frame = b"VP8L\x04\x00\x00\x00abcd";
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&((4 + frame.len()) as u32).to_le_bytes());
        v.extend_from_slice(b"WEBP");
        v.extend_from_slice(frame);
        assert_eq!(probe(&v).container, Container::WebP);

        // 动画 WebP：VP8X（10 字节 payload）+ ANIM chunk → 不作为静态输入。
        let mut body = b"WEBP".to_vec();
        body.extend_from_slice(b"VP8X");
        body.extend_from_slice(&10u32.to_le_bytes());
        body.extend_from_slice(&[0u8; 10]); // VP8X flags（bit1=ANIM 置位也可，靠 ANIM chunk 判定）
        body.extend_from_slice(b"ANIM");
        body.extend_from_slice(&6u32.to_le_bytes());
        body.extend_from_slice(&[0u8; 6]);
        let mut anim = b"RIFF".to_vec();
        anim.extend_from_slice(&((body.len()) as u32).to_le_bytes());
        anim.extend_from_slice(&body);
        assert_ne!(probe(&anim).container, Container::WebP);
    }

    /// V3-05/1.2：avif 静态品牌分流为 Avif；avis 序列品牌不接纳。
    #[test]
    fn v305_avif_still_routes_and_sequence_rejected() {
        let mut still = b"\x00\x00\x00\x18ftypavif\x00\x00\x00\x00avifmif1".to_vec();
        still.resize(32, 0);
        assert_eq!(probe(&still).container, Container::Avif);

        let mut seq = b"\x00\x00\x00\x18ftypavis\x00\x00\x00\x00avismif1".to_vec();
        seq.resize(32, 0);
        assert_ne!(probe(&seq).container, Container::Avif);
    }

    #[test]
    fn unknown_flavor_has_no_uti_hint() {
        // 没有可靠 UTI 时绝不能给 hint：1.4 实测错 hint 会静默回退内嵌预览
        assert_eq!(RawFlavor::UnknownRaw.ciraw_uti(), None);
        assert_eq!(RawFlavor::Nikon.ciraw_uti(), Some("com.nikon.raw-image"));
    }

    /// V3-04/1.2：CR3（crx 品牌 + 边界自洽的 moov）分流为 RAW，不被误认作 HEIC。
    #[test]
    fn v304_cr3_routes_to_raw_not_heic() {
        // ftyp: size=0x18, 'ftyp', 'crx ', minor=1, compatible='crx ','isom'
        let mut v = Vec::new();
        v.extend_from_slice(&0x18u32.to_be_bytes());
        v.extend_from_slice(b"ftypcrx \x00\x00\x00\x01crx isom");
        // 紧接一个合法 moov 盒（size=8, 'moov'）
        v.extend_from_slice(&0x08u32.to_be_bytes());
        v.extend_from_slice(b"moov");
        let p = probe(&v);
        assert_eq!(p.container, Container::Raw(RawFlavor::CanonCr3));
        assert_eq!(p.container.ciraw_uti(), Some("com.canon.cr3-raw-image"));
        assert!(p.heic.is_none());
    }

    /// 只有 crx 品牌、没有后续媒体盒的伪造文件不得分流为 RAW。
    #[test]
    fn v304_crx_brand_alone_is_not_cr3() {
        let mut v = Vec::new();
        v.extend_from_slice(&0x10u32.to_be_bytes());
        v.extend_from_slice(b"ftypcrx \x00\x00\x00\x01"); // ftyp 到此结束，无 moov/uuid
        let p = probe(&v);
        assert_ne!(p.container, Container::Raw(RawFlavor::CanonCr3));
    }

    /// HEIC（heic 品牌）不得被 CR3 判据抢走。
    #[test]
    fn v304_heic_not_misrouted_as_cr3() {
        let mut v = Vec::new();
        v.extend_from_slice(&0x18u32.to_be_bytes());
        v.extend_from_slice(b"ftypheic\x00\x00\x00\x00mif1MiHE");
        v.extend_from_slice(&0x08u32.to_be_bytes());
        v.extend_from_slice(b"meta");
        let p = probe(&v);
        assert_eq!(p.container, Container::Heic);
    }

    /// V3-04/1.2：RAF（富士）文件头分流为 RAW，且错后缀不影响判定。
    #[test]
    fn v304_raf_routes_to_raw_by_header() {
        let v = b"FUJIFILMCCD-RAW 0201".to_vec();
        let p = probe(&v);
        assert_eq!(p.container, Container::Raw(RawFlavor::Fuji));
        assert_eq!(p.container.ciraw_uti(), Some("com.fuji.raw-image"));
        assert!(!extension_matches("jpg", p.container));
    }

    /// RAF 内嵌 JPEG 预览带 EXIF 方向时，探测结果必须带上该方向（竖拍 `02_vv` 走此路径）。
    #[test]
    fn raf_reads_orientation_from_embedded_jpeg_exif() {
        let raf = raf_fixture_with_preview(8);
        let p = probe(&raf);
        assert_eq!(p.container, Container::Raw(RawFlavor::Fuji));
        assert_eq!(
            p.meta.as_ref().and_then(|m| m.orientation),
            Some(8),
            "RAF 方向来自内嵌预览 EXIF，而不是写死 None"
        );
        // 头极短/预览偏移越界或不是 JPEG：仍认 RAW，但没有元数据，不猜方向。
        let short = probe(b"FUJIFILMCCD-RAW 0201");
        assert_eq!(short.container, Container::Raw(RawFlavor::Fuji));
        assert!(short.meta.is_none());
        let mut bad = raf_fixture_with_preview(8);
        bad[0x54..0x58].copy_from_slice(&0x00FF_FF00u32.to_be_bytes());
        let p_bad = probe(&bad);
        assert_eq!(p_bad.container, Container::Raw(RawFlavor::Fuji));
        assert!(p_bad.meta.is_none());
        let mut not_jpeg = raf_fixture_with_preview(8);
        let offset = u32::from_be_bytes(not_jpeg[0x54..0x58].try_into().unwrap()) as usize;
        not_jpeg[offset] = 0x00;
        assert!(probe(&not_jpeg).meta.is_none());
    }

    fn raf_fixture_with_preview(orientation: u16) -> Vec<u8> {
        // 最小 TIFF：IFD0 一条 Orientation (SHORT 1)。
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II\x2a\x00");
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&orientation.to_le_bytes());
        tiff.extend_from_slice(&[0, 0]);
        tiff.extend_from_slice(&0u32.to_le_bytes());
        // JPEG SOI + APP1（Exif\0\0 + TIFF）+ EOI。
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
        jpeg.extend_from_slice(b"Exif\x00\x00");
        jpeg.extend_from_slice(&tiff);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        let mut raf = vec![0u8; 0xA0];
        raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        raf[16..20].copy_from_slice(b"0201");
        let offset = raf.len();
        raf[0x54..0x58].copy_from_slice(&(offset as u32).to_be_bytes());
        raf[0x58..0x5C].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
        raf.extend_from_slice(&jpeg);
        raf
    }

    /// 近似但错误的 RAF 头不得分流为 RAW。
    #[test]
    fn v304_bad_raf_header_is_not_raw() {
        assert_ne!(
            probe(b"FUJIFILMXXXXXXXX 0201").container,
            Container::Raw(RawFlavor::Fuji)
        );
        assert_eq!(probe(b"FUJIFILM").container, Container::Unknown);
    }

    /// 构造一个小端 TIFF：IFD0 带 DNGVersion，可选 Make/Model（走外部数据区）。
    fn dng_tiff(version: [u8; 4], make: Option<&str>, model: Option<&str>) -> Vec<u8> {
        // 条目数：DNGVersion 必带，Make/Model 按需
        let n = 1 + usize::from(make.is_some()) + usize::from(model.is_some());
        let ifd_off = 8usize;
        let entries_end = ifd_off + 2 + n * 12;
        let data_off = entries_end + 4; // next IFD offset (0)
        let mut out = Vec::new();
        out.extend_from_slice(b"II\x2a\x00");
        out.extend_from_slice(&(ifd_off as u32).to_le_bytes());
        out.extend_from_slice(&(n as u16).to_le_bytes());

        // 先写 DNGVersion（BYTE×4，内联）
        out.extend_from_slice(&0xC612u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // BYTE
        out.extend_from_slice(&4u32.to_le_bytes()); // count
        out.extend_from_slice(&version);

        // Make/Model：ASCII，值放数据区，entry 里存偏移
        let mut cursor = data_off;
        for (tag, val) in [(0x010Fu16, make), (0x0110u16, model)]
            .into_iter()
            .filter_map(|(t, v)| v.map(|s| (t, s)))
        {
            let bytes = val.as_bytes();
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&2u16.to_le_bytes()); // ASCII
            out.extend_from_slice(&(bytes.len() as u32 + 1).to_le_bytes()); // + NUL
            out.extend_from_slice(&(cursor as u32).to_le_bytes());
            cursor += bytes.len() + 1;
        }
        out.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0
        // 数据区
        for val in [make, model].into_iter().flatten() {
            out.extend_from_slice(val.as_bytes());
            out.push(0);
        }
        out
    }

    /// V3-04/1.2：带 `DNGVersion` 的 TIFF 不依赖厂商名单即判为 `Dng`。
    #[test]
    fn v304_dng_routes_to_raw_without_vendor() {
        let v = dng_tiff([1, 4, 0, 0], Some("Leica"), Some("M11"));
        let p = probe(&v);
        assert_eq!(
            p.container,
            Container::Raw(RawFlavor::Dng),
            "未知厂商但有 DNGVersion 仍是 RAW"
        );
        assert_eq!(p.container.ciraw_uti(), Some("com.adobe.raw-image"));
    }

    /// `Make`/`Model` 核实为 Apple iPhone 才单列 `ProRAW`。
    #[test]
    fn v304_proraw_only_when_apple_iphone_verified() {
        let v = dng_tiff([1, 4, 0, 0], Some("Apple"), Some("iPhone 15 Pro"));
        assert_eq!(probe(&v).container, Container::Raw(RawFlavor::AppleProRaw));
        // 同为 DNG 但非 Apple → 普通 DNG
        let v2 = dng_tiff([1, 4, 0, 0], Some("Apple"), Some("Mac"));
        assert_eq!(
            probe(&v2).container,
            Container::Raw(RawFlavor::Dng),
            "非 iPhone 的 Apple DNG 不冒充 ProRAW"
        );
    }

    /// 无 `DNGVersion` 的普通相机 TIFF 不得误判为 DNG。
    #[test]
    fn v304_plain_tiff_not_misrouted_as_dng() {
        let mut v = b"II\x2a\x00".to_vec();
        v.extend_from_slice(&8u32.to_le_bytes());
        v.extend_from_slice(&0u16.to_le_bytes()); // 空 IFD
        v.extend_from_slice(&0u32.to_le_bytes());
        assert_ne!(probe(&v).container, Container::Raw(RawFlavor::Dng));
    }

    /// V3-04/1.2：内容判定不看后缀；截断/损坏的容器头不得误判为可编辑 RAW。
    #[test]
    fn v304_content_wins_over_extension_and_damaged_headers_rejected() {
        // 真 RAF 头配 .jpg 后缀：仍按内容判 RAW(Fuji)。
        let raf = b"FUJIFILMCCD-RAW 0201".to_vec();
        let p = probe(&raf);
        assert_eq!(p.container, Container::Raw(RawFlavor::Fuji));
        assert!(
            !extension_matches("jpg", p.container),
            "错误后缀不改变内容判定"
        );

        // 截断的 TIFF/ISO-BMFF 头：不得判为 RAW/HEIC。
        assert_eq!(
            probe(b"II\x2a\x00\x08").container,
            Container::Unknown,
            "截断 TIFF 头不判 RAW"
        );
        assert_eq!(probe(b"II").container, Container::Unknown);
        assert_eq!(
            probe(b"\x00\x00\x00\x18ftyp").container,
            Container::Unknown,
            "截断 ftyp 不判 HEIC/CR3"
        );
        // 空数据/损坏目录一律 Unknown，不冒充可编辑。
        assert_eq!(probe(b"").container, Container::Unknown);
    }
}

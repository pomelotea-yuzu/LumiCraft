//! 按内容识别格式（任务 2.1、V01）。
//!
//! 后缀**不参与判定**。1.4 的实测：ImageIO 把 NEF 报成 `public.tiff`，所以厂商 RAW
//! 必须自己从 TIFF 容器的 `Make` 里认出来，否则会被路由到普通解码并静默拿到内嵌预览。

use crate::tiff::{TiffMeta, parse_tiff};

/// 已识别的容器类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Png,
    Jpeg,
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
            Self::UnknownRaw => None,
        }
    }
}

/// 探测结果：容器 + 同一份字节里读到的 metadata。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub container: Container,
    pub meta: Option<TiffMeta>,
}

/// 只读前若干字节即可定类的"魔数"表。
#[must_use]
pub fn probe(bytes: &[u8]) -> Probe {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Probe {
            container: Container::Png,
            meta: None,
        };
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Probe {
            container: Container::Jpeg,
            meta: crate::tiff::jpeg_exif_meta(bytes),
        };
    }
    if (bytes.starts_with(b"II\x2a\x00") || bytes.starts_with(b"MM\x00\x2a")) && bytes.len() >= 8 {
        let meta = parse_tiff(bytes);
        let container = match meta.as_ref().and_then(|m| m.make.as_deref()) {
            Some(make) => match raw_flavor_for_make(make, bytes) {
                Some(f) => Container::Raw(f),
                None => Container::Tiff,
            },
            None => Container::Tiff,
        };
        return Probe { container, meta };
    }
    Probe {
        container: Container::Unknown,
        meta: None,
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

    #[test]
    fn unrecognised_content_is_unknown() {
        assert_eq!(
            probe(b"just some text, not an image").container,
            Container::Unknown
        );
        assert_eq!(probe(&[0x00; 8]).container, Container::Unknown);
        // HEIF/AVIF 的 ftyp 不在 C03 候选集里
        let mut f = b"\x00\x00\x00\x18ftypavif".to_vec();
        f.resize(32, 0);
        assert_eq!(probe(&f).container, Container::Unknown);
    }

    #[test]
    fn unknown_flavor_has_no_uti_hint() {
        // 没有可靠 UTI 时绝不能给 hint：1.4 实测错 hint 会静默回退内嵌预览
        assert_eq!(RawFlavor::UnknownRaw.ciraw_uti(), None);
        assert_eq!(RawFlavor::Nikon.ciraw_uti(), Some("com.nikon.raw-image"));
    }
}

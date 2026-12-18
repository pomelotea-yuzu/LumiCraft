//! 导出 EXIF 白名单：从来源取出四项可信拍摄参数，按白名单重建一个最小 EXIF 段，
//! 注入到已编码的 JPEG/PNG 字节里。
//!
//! 设计红线（V3-10 §4 隐私）：
//! - 只搬运快门、光圈、ISO、焦距四项，缺失字段略过，不伪造；
//! - 定位、拍摄时间、设备身份、原片缩略图与来源自由文本一律不复制；
//! - 不写方向标签（像素已转向）、不写色彩声明（末端已固定 sRGB）；
//! - 默认（白名单为空）不注入任何 EXIF，字节与既有输出逐字节一致。
//!
//! 用 TIFF/EXIF 的**有界手写**实现：只构造需要的 IFD0 → ExifIFD 指针与四个标签，
//! 不依赖厂商表、不复制来源字节块，避免把来源里夹带的其它标签带出来。

#![allow(
    clippy::doc_markdown,
    clippy::collapsible_match,
    clippy::struct_excessive_bools,
    clippy::cast_possible_truncation,
    clippy::items_after_statements,
    reason = "EXIF 手写布局按标签逐项表达，长度与偏移都经有界校验"
)]

use crate::error::{IoError, IoErrorCode, Stage};

/// 一项有理数（分子/分母），EXIF RATIONAL 的原样表示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rational {
    pub numerator: u32,
    pub denominator: u32,
}

/// 从来源读取到的四项拍摄参数。`None` 表示来源没有该字段或读不出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShootingMeta {
    /// ExposureTime（EXIF 0x829A）。
    pub exposure_time: Option<Rational>,
    /// FNumber（EXIF 0x829D）。
    pub f_number: Option<Rational>,
    /// ISOSpeedRatings（EXIF 0x8827），可多值，这里取第一个。
    pub iso: Option<u16>,
    /// FocalLength（EXIF 0x920A）。
    pub focal_length: Option<Rational>,
}

impl ShootingMeta {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.exposure_time.is_none()
            && self.f_number.is_none()
            && self.iso.is_none()
            && self.focal_length.is_none()
    }
}

// EXIF SubIFD 标签。
const TAG_EXPOSURE_TIME: u16 = 0x829A; // RATIONAL
const TAG_F_NUMBER: u16 = 0x829D; // RATIONAL
const TAG_ISO: u16 = 0x8827; // SHORT
const TAG_FOCAL_LENGTH: u16 = 0x920A; // RATIONAL

/// 有界读取一个 IFD 里的四项标签。只读 SubIFD 一层；每个条目的值非法就跳过该字段，
/// 不影响其它字段，也不把坏值当"读到了"。
fn read_exif_ifd(bytes: &[u8], little: bool, off: usize, out: &mut ShootingMeta) {
    let u16at = |b: &[u8]| -> Option<u16> {
        let v = b.get(..2)?;
        Some(if little {
            u16::from_le_bytes([v[0], v[1]])
        } else {
            u16::from_be_bytes([v[0], v[1]])
        })
    };
    let u32at = |b: &[u8]| -> Option<u32> {
        let v = b.get(..4)?;
        Some(if little {
            u32::from_le_bytes([v[0], v[1], v[2], v[3]])
        } else {
            u32::from_be_bytes([v[0], v[1], v[2], v[3]])
        })
    };
    let Some(nbytes) = bytes.get(off..off.saturating_add(2)) else {
        return;
    };
    let n = usize::from(u16at(nbytes).unwrap_or(0));
    // 条目数上限，防止坏文件把循环拖长。
    for i in 0..n.min(256) {
        let Some(entry) = bytes.get(off + 2 + i * 12..off + 2 + i * 12 + 12) else {
            return;
        };
        let tag = u16at(entry).unwrap_or(0);
        let typ = u16at(&entry[2..]).unwrap_or(0);
        let count = u32at(&entry[4..]).unwrap_or(0);
        let rational = |out: &mut Option<Rational>| {
            if typ != 5 || count != 1 {
                return;
            }
            let Some(v) = u32at(&entry[8..])
                .and_then(|o| usize::try_from(o).ok())
                .and_then(|o| bytes.get(o..o + 8))
            else {
                return;
            };
            let num = u32at(&v[..4]);
            let den = u32at(&v[4..]);
            if let (Some(numerator), Some(denominator)) = (num, den)
                && denominator != 0
            {
                *out = Some(Rational {
                    numerator,
                    denominator,
                });
            }
        };
        match tag {
            TAG_EXPOSURE_TIME => rational(&mut out.exposure_time),
            TAG_F_NUMBER => rational(&mut out.f_number),
            TAG_FOCAL_LENGTH => rational(&mut out.focal_length),
            TAG_ISO => {
                if typ == 3 && count >= 1 {
                    let v = u16at(&entry[8..]);
                    if let Some(iso) = v
                        && iso != 0
                    {
                        out.iso = Some(iso);
                    }
                }
            }
            _ => {}
        }
    }
}

/// 从原始 TIFF 字节（含 "II"/"MM" 头）读四项拍摄参数。
#[must_use]
pub fn shooting_meta_from_tiff(bytes: &[u8]) -> Option<ShootingMeta> {
    if bytes.len() < 8 {
        return None;
    }
    let little = match (bytes[0], bytes[1]) {
        (b'I', b'I') => true,
        (b'M', b'M') => false,
        _ => return None,
    };
    let u16at = |b: &[u8]| -> Option<u16> {
        let v = b.get(..2)?;
        Some(if little {
            u16::from_le_bytes([v[0], v[1]])
        } else {
            u16::from_be_bytes([v[0], v[1]])
        })
    };
    let u32at = |b: &[u8]| -> Option<u32> {
        let v = b.get(..4)?;
        Some(if little {
            u32::from_le_bytes([v[0], v[1], v[2], v[3]])
        } else {
            u32::from_be_bytes([v[0], v[1], v[2], v[3]])
        })
    };
    if u16at(&bytes[2..])? != 42 {
        return None;
    }
    let ifd0 = usize::try_from(u32at(&bytes[4..])?).ok()?;
    let mut out = ShootingMeta::default();
    // 在 IFD0 里找 ExifIFD 指针（0x8769）。
    let n = usize::from(u16at(bytes.get(ifd0..ifd0 + 2)?).unwrap_or(0));
    for i in 0..n.min(256) {
        let entry = bytes.get(ifd0 + 2 + i * 12..ifd0 + 2 + i * 12 + 12)?;
        if u16at(entry)? == 0x8769
            && u16at(&entry[2..])? == 4
            && let Some(sub) = u32at(&entry[8..]).and_then(|v| usize::try_from(v).ok())
        {
            read_exif_ifd(bytes, little, sub, &mut out);
        }
    }
    Some(out)
}

/// 从 JPEG 字节的 APP1/`Exif\0\0` 段读四项拍摄参数。
#[must_use]
pub fn shooting_meta_from_jpeg(bytes: &[u8]) -> Option<ShootingMeta> {
    if bytes.len() < 4 || bytes[0..2] != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        let body_len = seg_len.checked_sub(2)?; // 段长含自身 2 字节
        let body = bytes.get(i + 4..i + 4 + body_len)?;
        if marker == 0xE1 && body.starts_with(b"Exif\0\0") {
            return shooting_meta_from_tiff(&body[6..]);
        }
        i += 2 + seg_len;
    }
    None
}

/// 从 PNG 字节的 `eXIf` 块读四项拍摄参数。
#[must_use]
pub fn shooting_meta_from_png(bytes: &[u8]) -> Option<ShootingMeta> {
    if bytes.len() < 8 || bytes[0..8] != [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A] {
        return None;
    }
    let mut i = 8;
    while i + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[i..i + 4].try_into().ok()?) as usize;
        let kind = bytes.get(i + 4..i + 8)?;
        let body = bytes.get(i + 8..i + 8 + len)?;
        if kind == b"eXIf" {
            return shooting_meta_from_tiff(body);
        }
        i = i + 12 + len;
    }
    None
}

/// 从任意已编码输出（JPEG/PNG）读四项拍摄参数。
#[must_use]
pub fn shooting_meta(bytes: &[u8]) -> Option<ShootingMeta> {
    if bytes.len() >= 2 && bytes[0..2] == [0xFF, 0xD8] {
        shooting_meta_from_jpeg(bytes)
    } else {
        shooting_meta_from_png(bytes)
    }
}

// --- 写入：把白名单字段编成最小 TIFF，再注入输出字节 ---

/// 按白名单从来源参数中挑选要保留的项。字段顺序稳定，缺失项不补位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExifWhitelist {
    pub shutter: bool,
    pub aperture: bool,
    pub iso: bool,
    pub focal_length: bool,
}

impl ExifWhitelist {
    #[must_use]
    pub fn apply(self, source: &ShootingMeta) -> ShootingMeta {
        ShootingMeta {
            exposure_time: self.shutter.then_some(source.exposure_time).flatten(),
            f_number: self.aperture.then_some(source.f_number).flatten(),
            iso: self.iso.then_some(source.iso).flatten(),
            focal_length: self.focal_length.then_some(source.focal_length).flatten(),
        }
    }
}

/// 构造一个最小 little-endian TIFF：IFD0 只有 ExifIFD 指针，ExifIFD 里只有白名单字段。
/// 布局：header(8) → IFD0(2+12+4=18) → ExifIFD(n*12+4) → 堆外 RATIONAL 值。
#[must_use]
pub fn build_exif_tiff(meta: &ShootingMeta) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes()); // IFD0 偏移

    // 先算 ExifIFD 里到底有几项，决定各偏移。
    let tags: [(u16, u16, Option<Rational>, Option<u16>); 4] = [
        (TAG_EXPOSURE_TIME, 5, meta.exposure_time, None),
        (TAG_F_NUMBER, 5, meta.f_number, None),
        (TAG_ISO, 3, None, meta.iso),
        (TAG_FOCAL_LENGTH, 5, meta.focal_length, None),
    ];
    let count = tags
        .iter()
        .filter(|(_, _, r, i)| r.is_some() || i.is_some())
        .count();
    let ifd0_size = 2 + 12 + 4;
    let exif_ifd_off = 8 + ifd0_size;
    let exif_ifd_size = 2 + count * 12 + 4;
    let mut heap_off = exif_ifd_off + exif_ifd_size;

    // IFD0：一个 ExifIFD 指针（tag 0x8769, type LONG=4, count=1）。
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0x8769u16.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(exif_ifd_off as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // 下一 IFD = 0

    // ExifIFD。
    out.extend_from_slice(&(count as u16).to_le_bytes());
    for (tag, typ, rational, short) in tags {
        let present = rational.is_some() || short.is_some();
        if !present {
            continue;
        }
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&typ.to_le_bytes());
        match (rational, short) {
            (Some(_), _) => {
                out.extend_from_slice(&1u32.to_le_bytes());
                out.extend_from_slice(&(heap_off as u32).to_le_bytes());
                // 堆外值稍后追加，这里先记录顺序。
                heap_off += 8;
            }
            (_, Some(s)) => {
                out.extend_from_slice(&1u32.to_le_bytes());
                // SHORT count=1：值内联在前 2 字节，后 2 字节补 0。
                out.extend_from_slice(&s.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
            }
            _ => {}
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes()); // 下一 IFD = 0

    // 堆外 RATIONAL 值，按 ExifIFD 中出现顺序。
    for (_, _, rational, _) in tags {
        if let Some(r) = rational {
            out.extend_from_slice(&r.numerator.to_le_bytes());
            out.extend_from_slice(&r.denominator.to_le_bytes());
        }
    }
    out
}

fn encode_error() -> IoError {
    IoError::with_note(Stage::Encode, IoErrorCode::EncodeFailed, "EXIF 段构造失败")
}

/// 给 JPEG 注入 APP1/`Exif\0\0`。插在 SOI 之后、ICC APP2 之前。
///
/// # Errors
///
/// 输入不是 JPEG、段长溢出或输入已带 APP1（不覆盖既有段）。
pub fn inject_jpeg_exif(jpeg: &[u8], meta: &ShootingMeta) -> Result<Vec<u8>, IoError> {
    if meta.is_empty() {
        return Ok(jpeg.to_vec());
    }
    if jpeg.len() < 4 || jpeg[0..2] != [0xFF, 0xD8] {
        return Err(encode_error());
    }
    // 已有 APP1 就不再注入（不覆盖来源段）。
    let mut scan = 2;
    while scan + 4 <= jpeg.len() {
        if jpeg[scan] != 0xFF {
            break;
        }
        let marker = jpeg[scan + 1];
        if marker == 0xE1 {
            // 已有 APP1：不覆盖、不重复写，保留来源段。
            return Ok(jpeg.to_vec());
        }
        if marker == 0xDA {
            break;
        }
        let seg_len = u16::from_be_bytes([jpeg[scan + 2], jpeg[scan + 3]]) as usize;
        if seg_len < 2 {
            return Err(encode_error());
        }
        scan += 2 + seg_len;
    }
    let tiff = build_exif_tiff(meta);
    let mut body = Vec::with_capacity(tiff.len() + 6);
    body.extend_from_slice(b"Exif\0\0");
    body.extend_from_slice(&tiff);
    let seg_len = u16::try_from(body.len() + 2).map_err(|_| encode_error())?;
    let mut out = Vec::with_capacity(jpeg.len() + body.len() + 4);
    out.extend_from_slice(&jpeg[..2]);
    out.push(0xFF);
    out.push(0xE1);
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(&body);
    out.extend_from_slice(&jpeg[2..]);
    Ok(out)
}

/// 给 PNG 注入 `eXIf` 块。插在 IHDR 之后、颜色块之前。
/// 使用与 output 模块相同的 CRC32（本模块自带最小实现，避免跨模块耦合）。
///
/// # Errors
///
/// 输入不是 PNG、尺寸非法或已有 eXIf。
pub fn inject_png_exif(png: &[u8], meta: &ShootingMeta) -> Result<Vec<u8>, IoError> {
    if meta.is_empty() {
        return Ok(png.to_vec());
    }
    const SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    if png.len() < 8 || png[0..8] != SIGNATURE {
        return Err(encode_error());
    }
    let ihdr_len = u32::from_be_bytes(png[8..12].try_into().map_err(|_| encode_error())?);
    // 签名(8) + IHDR 块: length(4) + type(4) + data(ihdr_len) + crc(4)。
    let ihdr_end = 8u64 + 4 + 4 + u64::from(ihdr_len) + 4;
    let insert_at = usize::try_from(ihdr_end).map_err(|_| encode_error())?;
    if insert_at > png.len() {
        return Err(encode_error());
    }
    // 已有 eXIf 则不重复注入。
    let mut i = 8;
    while i + 12 <= png.len() {
        let len = u32::from_be_bytes(png[i..i + 4].try_into().map_err(|_| encode_error())?);
        let kind = &png[i + 4..i + 8];
        if kind == b"eXIf" {
            return Ok(png.to_vec());
        }
        i += 12 + usize::try_from(len).map_err(|_| encode_error())?;
    }
    let tiff = build_exif_tiff(meta);
    let mut out = Vec::with_capacity(png.len() + tiff.len() + 12);
    out.extend_from_slice(&png[..insert_at]);
    out.extend_from_slice(&(tiff.len() as u32).to_be_bytes());
    out.extend_from_slice(b"eXIf");
    out.extend_from_slice(&tiff);
    out.extend_from_slice(&crc32_of(&[b"eXIf".as_slice(), &tiff].concat()).to_be_bytes());
    out.extend_from_slice(&png[insert_at..]);
    Ok(out)
}

/// CRC32（IEEE，PNG 块校验用）。与本 crate output 模块的 crc32 同语义。
fn crc32_of(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn sample() -> ShootingMeta {
        ShootingMeta {
            exposure_time: Some(Rational {
                numerator: 1,
                denominator: 125,
            }),
            f_number: Some(Rational {
                numerator: 28,
                denominator: 10,
            }),
            iso: Some(200),
            focal_length: Some(Rational {
                numerator: 35,
                denominator: 1,
            }),
        }
    }

    #[test]
    fn build_then_read_tiff_recovers_all_four_fields() {
        let tiff = build_exif_tiff(&sample());
        let back = shooting_meta_from_tiff(&tiff).unwrap();
        assert_eq!(back, sample());
    }

    #[test]
    fn whitelist_selects_only_requested_fields() {
        let kept = ExifWhitelist {
            shutter: true,
            iso: true,
            ..ExifWhitelist::default()
        }
        .apply(&sample());
        assert!(kept.exposure_time.is_some());
        assert!(kept.iso.is_some());
        assert!(kept.f_number.is_none());
        assert!(kept.focal_length.is_none());
        let back = shooting_meta_from_tiff(&build_exif_tiff(&kept)).unwrap();
        assert_eq!(back, kept);
    }

    #[test]
    fn empty_whitelist_builds_empty_tiff_and_injection_is_noop() {
        let empty = ExifWhitelist::default().apply(&sample());
        assert!(empty.is_empty());
        let bytes = vec![1u8, 2, 3];
        assert_eq!(inject_jpeg_exif(&bytes, &empty).unwrap(), bytes);
        assert_eq!(inject_png_exif(&bytes, &empty).unwrap(), bytes);
    }

    #[test]
    fn jpeg_roundtrip_via_real_encoder() {
        // 用本 crate 的真实 JPEG 输出，注入后再读回。
        let img = image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8, y as u8, 128]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut cursor, image::ImageFormat::Jpeg)
            .unwrap();
        let jpeg = cursor.into_inner();
        let injected = inject_jpeg_exif(&jpeg, &sample()).unwrap();
        assert_eq!(&injected[..2], &[0xFF, 0xD8]);
        let back = shooting_meta_from_jpeg(&injected).unwrap();
        assert_eq!(back, sample());
        // 不重复注入。
        assert_eq!(inject_jpeg_exif(&injected, &sample()).unwrap(), injected);
    }

    #[test]
    fn png_roundtrip_via_real_encoder() {
        let img = image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8, y as u8, 128]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        let png = cursor.into_inner();
        let injected = inject_png_exif(&png, &sample()).unwrap();
        assert_eq!(shooting_meta_from_png(&injected).unwrap(), sample());
        assert_eq!(inject_png_exif(&injected, &sample()).unwrap(), injected);
    }
}

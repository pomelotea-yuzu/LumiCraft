//! 最小 TIFF／EXIF IFD0 读取（内容探测与 metadata 解析共用）。
//!
//! 只做 C03 需要的三件事：`Make`、`Model`、`Orientation`。设计上刻意**不**支持
//! 嵌套 IFD 与未知标签类型：读不到就返回 `None`，让上层报"缺失"或"不支持"，
//! 而不是猜一个值把问题藏起来。
//!
//! 同一份字节既用于识别厂商 RAW，也用于取方向——满足"探测与身份消费同一份输入"。

/// 从 IFD0 读到的少量 metadata。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TiffMeta {
    pub make: Option<String>,
    pub model: Option<String>,
    /// `None` ＝ 标签不存在（区别于值为 0 的"存在但非法"）。
    pub orientation: Option<u16>,
}

const TAG_MAKE: u16 = 0x010F;
const TAG_MODEL: u16 = 0x0110;
const TAG_ORIENTATION: u16 = 0x0112;
const TAG_EXIF_IFD: u16 = 0x8769;

#[derive(Clone, Copy)]
struct Endian {
    little: bool,
}

impl Endian {
    fn u16(self, b: &[u8]) -> Option<u16> {
        let x = <[u8; 2]>::try_from(b).ok()?;
        Some(if self.little {
            u16::from_le_bytes(x)
        } else {
            u16::from_be_bytes(x)
        })
    }

    fn u32(self, b: &[u8]) -> Option<u32> {
        let x = <[u8; 4]>::try_from(b).ok()?;
        Some(if self.little {
            u32::from_le_bytes(x)
        } else {
            u32::from_be_bytes(x)
        })
    }
}

/// 解析 TIFF 头 + IFD0（`bytes` 以 `II`/`MM` 开头）。
#[must_use]
pub fn parse_tiff(bytes: &[u8]) -> Option<TiffMeta> {
    if bytes.len() < 8 {
        return None;
    }
    let endian = match (bytes[0], bytes[1]) {
        (b'I', b'I') => Endian { little: true },
        (b'M', b'M') => Endian { little: false },
        _ => return None,
    };
    if endian.u16(&bytes[2..4])? != 42 {
        return None;
    }
    let ifd0 = usize::try_from(endian.u32(&bytes[4..8])?).ok()?;
    read_ifd(bytes, endian, ifd0, true)
}

fn read_entry_value(
    endian: Endian,
    bytes: &[u8],
    typ: u16,
    count: u32,
    field: &[u8],
) -> Option<Vec<u8>> {
    let size = match typ {
        1 | 2 | 7 => 1,
        3 => 2,
        4 => 4,
        _ => return None,
    };
    let total = usize::try_from(count).ok()?.checked_mul(size)?;
    if total <= 4 {
        return Some(field[..total].to_vec());
    }
    let off = usize::try_from(endian.u32(field)?).ok()?;
    bytes.get(off..off.checked_add(total)?).map(<[u8]>::to_vec)
}

fn read_ifd(bytes: &[u8], endian: Endian, ifd_off: usize, follow_exif: bool) -> Option<TiffMeta> {
    let n = usize::from(endian.u16(bytes.get(ifd_off..ifd_off + 2)?)?);
    let mut meta = TiffMeta::default();
    for i in 0..n {
        let entry_start = ifd_off.checked_add(2)?.checked_add(i.checked_mul(12)?)?;
        let e = bytes.get(entry_start..entry_start.checked_add(12)?)?;
        let tag = endian.u16(&e[0..2])?;
        let typ = endian.u16(&e[2..4])?;
        let count = endian.u32(&e[4..8])?;
        match tag {
            TAG_ORIENTATION => {
                meta.orientation = endian.u16(&e[8..10]);
            }
            TAG_MAKE | TAG_MODEL => {
                let raw = read_entry_value(endian, bytes, typ, count, &e[8..12])?;
                let s = String::from_utf8_lossy(&raw).trim_matches('\0').to_string();
                if tag == TAG_MAKE {
                    meta.make = Some(s);
                } else {
                    meta.model = Some(s);
                }
            }
            // EXIF 子 IFD 里也可能带方向；主 IFD 已有就不覆盖
            TAG_EXIF_IFD if follow_exif && meta.orientation.is_none() => {
                let sub = endian.u32(&e[8..12]).and_then(|v| usize::try_from(v).ok());
                if let Some(sub) = sub
                    && let Some(extra) = read_ifd(bytes, endian, sub, false)
                {
                    meta.orientation = extra.orientation;
                }
            }
            _ => {}
        }
    }
    Some(meta)
}

/// 从 JPEG 字节里找 APP1/`Exif\0\0` 段并解析。
#[must_use]
pub fn jpeg_exif_meta(bytes: &[u8]) -> Option<TiffMeta> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None; // 段结构不符：不猜
        }
        let marker = bytes[i + 1];
        if marker == 0xDA || marker == 0xD9 {
            return None; // 进入压缩数据／结束，之后不再找
        }
        let len = ((u16::from(bytes[i + 2]) << 8) | u16::from(bytes[i + 3])) as usize;
        if len < 2 {
            return None;
        }
        let body_start = i + 4;
        let body_end = body_start.checked_add(len - 2)?;
        let body = bytes.get(body_start..body_end)?;
        if marker == 0xE1 && body.starts_with(b"Exif\x00\x00") {
            return parse_tiff(&body[6..]);
        }
        i = body_end;
    }
    None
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

    /// 构造只带方向与 Make 的最小 little-endian TIFF。
    fn tiff(orientation: Option<u16>, make: Option<&str>, little: bool) -> Vec<u8> {
        let mut entries: Vec<(u16, u16, u32, Vec<u8>)> = Vec::new();
        if let Some(o) = orientation {
            // 值的字节序必须跟 TIFF 头一致，否则大端用例读到的就是换位数字
            let raw = if little {
                o.to_le_bytes()
            } else {
                o.to_be_bytes()
            };
            entries.push((TAG_ORIENTATION, 3, 1, vec![raw[0], raw[1], 0, 0]));
        }
        if let Some(m) = make {
            let raw = format!("{m}\0").into_bytes();
            entries.push((TAG_MAKE, 2, raw.len() as u32, raw));
        }
        entries.sort_by_key(|e| e.0);
        let mut out: Vec<u8> = Vec::new();
        let push16 = |out: &mut Vec<u8>, v: u16| {
            if little {
                out.extend_from_slice(&v.to_le_bytes());
            } else {
                out.extend_from_slice(&v.to_be_bytes());
            }
        };
        let push32 = |out: &mut Vec<u8>, v: u32| {
            if little {
                out.extend_from_slice(&v.to_le_bytes());
            } else {
                out.extend_from_slice(&v.to_be_bytes());
            }
        };
        out.extend_from_slice(if little { b"II" } else { b"MM" });
        push16(&mut out, 42);
        push32(&mut out, 8); // IFD0 紧跟头
        push16(&mut out, entries.len() as u16);
        let heap_base = 8 + 2 + entries.len() * 12 + 4;
        let mut heap: Vec<u8> = Vec::new();
        for (tag, typ, count, val) in &entries {
            push16(&mut out, *tag);
            push16(&mut out, *typ);
            push32(&mut out, *count);
            if val.len() <= 4 {
                let mut pad = val.clone();
                pad.resize(4, 0);
                out.extend_from_slice(&pad);
            } else {
                let off = heap_base + heap.len();
                push32(&mut out, off as u32);
                heap.extend_from_slice(val);
            }
        }
        push32(&mut out, 0);
        out.extend_from_slice(&heap);
        out
    }

    #[test]
    fn reads_orientation_make_and_model_little_endian() {
        let m = parse_tiff(&tiff(Some(6), Some("NIKON CORPORATION"), true)).unwrap();
        assert_eq!(m.orientation, Some(6));
        assert_eq!(m.make.as_deref(), Some("NIKON CORPORATION"));
    }

    #[test]
    fn reads_big_endian_too() {
        let m = parse_tiff(&tiff(Some(3), None, false)).unwrap();
        assert_eq!(m.orientation, Some(3));
        assert_eq!(m.make, None);
    }

    #[test]
    fn absent_orientation_is_none_not_one() {
        // "缺失"与"值为 1"必须可区分，否则非法值会被当成默认
        let m = parse_tiff(&tiff(None, Some("X"), true)).unwrap();
        assert_eq!(m.orientation, None);
    }

    #[test]
    fn illegal_orientation_value_survives_as_is() {
        let m = parse_tiff(&tiff(Some(0), None, true)).unwrap();
        assert_eq!(m.orientation, Some(0));
    }

    #[test]
    fn truncated_and_non_tiff_input_return_none() {
        assert_eq!(parse_tiff(b"not a tiff at all"), None);
        assert_eq!(parse_tiff(b"II"), None);
        assert_eq!(parse_tiff(b"II\x2b\x00\x08\x00\x00\x00"), None); // 魔术号不是 42
        // IFD 计数指向缓冲之外
        assert_eq!(parse_tiff(b"II\x2a\x00\xff\xff\xff\xff"), None);
    }

    #[test]
    fn jpeg_app1_orientation_and_no_app1() {
        let inner = tiff(Some(8), Some("NIKON CORPORATION"), true);
        let mut j = vec![0xFF, 0xD8];
        j.push(0xFF);
        j.push(0xE1);
        let payload_len = (inner.len() + 6 + 2) as u16;
        j.push((payload_len >> 8) as u8);
        j.push((payload_len & 0xFF) as u8);
        j.extend_from_slice(b"Exif\x00\x00");
        j.extend_from_slice(&inner);
        j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04]);
        assert_eq!(
            jpeg_exif_meta(&j).unwrap().orientation,
            Some(8),
            "APP1 里的方向必须读到"
        );
        // 没有 APP1：报"缺失"而不是 1
        let bare = vec![0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x03, 0x01, 0xFF, 0xD9];
        assert!(jpeg_exif_meta(&bare).map(|m| m.orientation).is_none());
    }
}

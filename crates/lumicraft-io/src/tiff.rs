//! 最小 TIFF／EXIF IFD0 读取（内容探测与 metadata 解析共用）。
//!
//! 只做 C03 需要的三件事：`Make`、`Model`、`Orientation`。设计上刻意**不**支持
//! 嵌套 IFD 与未知标签类型：读不到就返回 `None`，让上层报"缺失"或"不支持"，
//! 而不是猜一个值把问题藏起来。
//!
//! 同一份字节既用于识别厂商 RAW，也用于取方向——满足"探测与身份消费同一份输入"。

/// V3-04/1.2：DNG 签名核验结果。
///
/// `version` 是 `DNGVersion`（tag 0xC612）的 4 个字节，证明这是真 `DNG` 而非凭扩展名；
/// `pro_raw` 只有在 `Make`/`Model` 能核实 Apple `ProRAW` 身份时才为真，证据不足只报 `DNG`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DngSignature {
    pub version: [u8; 4],
    pub pro_raw: bool,
}

/// 从 IFD0 读到的少量 metadata。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TiffMeta {
    pub make: Option<String>,
    pub model: Option<String>,
    /// `None` ＝ 标签不存在（区别于值为 0 的"存在但非法"）。
    pub orientation: Option<u16>,
    /// EXIF `ColorSpace`（tag 0xA001）。`None` ＝ 标签不存在。
    ///
    /// V3-03 / 3.1：仅 `1` 明示 sRGB、`0xFFFF` 为"未校准"，其余为未覆盖的声明。
    /// 该字段是**文件声明**，不等于实际采用的解释；不与 `orientation` 互相覆盖。
    pub color_space: Option<u16>,
    /// V3-05/3.1：`DateTimeOriginal`（EXIF `SubIFD` tag 0x9003），原始串
    /// `YYYY:MM:DD HH:MM:SS`。只按内容读取、不按文件修改时间推断，供双格式配对佐证。
    pub date_time_original: Option<String>,
    /// V3-05/3.1：`BodySerialNumber`（EXIF tag 0xA431），机身序号，供配对佐证。
    pub body_serial: Option<String>,
    /// V4-12：镜头型号（EXIF tag 0xA434），供「文件与色彩」说明镜头数据来源。
    pub lens_model: Option<String>,
}

const TAG_MAKE: u16 = 0x010F;
const TAG_MODEL: u16 = 0x0110;
const TAG_ORIENTATION: u16 = 0x0112;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_COLOR_SPACE: u16 = 0xA001;
const TAG_DATE_TIME_ORIGINAL: u16 = 0x9003;
const TAG_BODY_SERIAL: u16 = 0xA431;
const TAG_LENS_MODEL: u16 = 0xA434;

/// C25：IFD0 主图的像素结构结论（探测与解码共用同一份字节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffImageInfo {
    pub width: u32,
    pub height: u32,
    /// 每通道位深（按 `SamplesPerPixel` 展开；内联或堆外都已解出）。
    pub bits_per_sample: Vec<u16>,
    pub compression: u16,
    pub photometric: u16,
    pub samples_per_pixel: u16,
    /// `None` ＝ 标签不存在（TIFF 默认 unsigned integer）。
    pub sample_format: Option<Vec<u16>>,
    pub orientation: Option<u16>,
    /// `PlanarConfig`；1＝chunky（跨行连续），2＝planar。
    pub planar_config: u16,
    /// IFD0 里 `SubIFDs`（tag 330）指向的子 IFD 偏移。
    pub sub_ifds: Vec<u32>,
    /// 下一 IFD 的偏移；非 0 表示还有图像页。
    pub next_ifd: u32,
    /// 嵌入的 ICC profile（tag 34675），原样字节。
    pub icc: Option<Vec<u8>>,
}

/// V3-04/1.2：从有界 IFD 扫描里核验 `DNGVersion`，返回 DNG 签名。
///
/// 只读 `DNGVersion`（BYTE×4）与 `Make`/`Model`，不依赖厂商名单：任何带合法
/// `DNGVersion` 的 TIFF 都是 DNG。ProRAW 需同时核实 `Make`≈Apple 与 `Model`≈iPhone，
/// 证据不足只报普通 DNG。解析失败/越界一律返回 `None`（不猜）。
#[must_use]
pub fn dng_signature(bytes: &[u8]) -> Option<DngSignature> {
    let endian = endian_of(bytes)?;
    let mut off = usize::try_from(endian.u32(bytes.get(4..8)?).unwrap_or(u32::MAX)).ok()?;
    let mut visited = 0usize;
    let mut found: Option<[u8; 4]> = None;
    let mut make = String::new();
    let mut model = String::new();
    while off != 0 && visited < 8 {
        visited += 1;
        let n = usize::from(endian.u16(bytes.get(off..off.checked_add(2)?)?)?);
        for i in 0..n {
            let entry = off.checked_add(2)?.checked_add(i.checked_mul(12)?);
            let e = entry
                .and_then(|s| s.checked_add(12))
                .and_then(|end| bytes.get(entry?..end))?;
            let tag = endian.u16(&e[0..2])?;
            let typ = endian.u16(&e[2..4])?;
            let count = endian.u32(&e[4..8])?;
            match tag {
                0xC612 => {
                    // DNGVersion：BYTE×4，通常内联；count 必须 >= 4
                    if typ == 1 && count >= 4 {
                        let raw = read_entry_value(endian, bytes, typ, 4, &e[8..12])?;
                        if raw.len() >= 4 {
                            found = Some([raw[0], raw[1], raw[2], raw[3]]);
                        }
                    }
                }
                0x010F | 0x0110 => {
                    if let Some(raw) = read_entry_value(endian, bytes, typ, count, &e[8..12]) {
                        let s = String::from_utf8_lossy(&raw).trim_matches('\0').to_string();
                        if tag == 0x010F {
                            make = s;
                        } else {
                            model = s;
                        }
                    }
                }
                _ => {}
            }
        }
        off = ifd_next_offset(bytes, endian, off).unwrap_or(0);
    }
    let version = found?;
    let up_make = make.to_ascii_uppercase();
    let up_model = model.to_ascii_uppercase();
    let pro_raw = up_make.contains("APPLE") && up_model.contains("IPHONE");
    Some(DngSignature { version, pro_raw })
}

/// V3-04/2.3：读 DNG `AsShotWhiteXY`（tag 0xC629，SRATIONAL×2）核验拍摄白点。
///
/// 返回 `(x, y)` 仅当两份 SRATIONAL 的分母非零且商有限、落在合理 XY 色度范围（0..1）；
/// 否则返回 `None`——不把损坏/越界的白点当有效拍摄记录。
#[must_use]
pub fn dng_as_shot_white_xy(bytes: &[u8]) -> Option<(f64, f64)> {
    let endian = endian_of(bytes)?;
    let mut off = usize::try_from(endian.u32(bytes.get(4..8)?).unwrap_or(u32::MAX)).ok()?;
    let mut visited = 0usize;
    while off != 0 && visited < 8 {
        visited += 1;
        let n = usize::from(endian.u16(bytes.get(off..off.checked_add(2)?)?)?);
        for i in 0..n {
            let entry = off.checked_add(2)?.checked_add(i.checked_mul(12)?);
            let e = entry
                .and_then(|s| s.checked_add(12))
                .and_then(|end| bytes.get(entry?..end))?;
            if endian.u16(&e[0..2])? != 0xC629 {
                continue;
            }
            // SRATIONAL×2：8 字节。内联放不下（>4），必在数据区。
            let typ = endian.u16(&e[2..4])?;
            let count = endian.u32(&e[4..8])?;
            if typ != 10 || count != 2 {
                return None;
            }
            let data_off = usize::try_from(endian.u32(&e[8..12])?).ok()?;
            // AsShotWhiteXY = SRATIONAL×2 = 16 字节。
            let raw = bytes.get(data_off..data_off.checked_add(16)?)?;
            let rat = |i: usize| -> Option<f64> {
                // 每个 SRATIONAL 占 8 字节（分子 4 + 分母 4），字节序跟随容器。
                let base = i.checked_mul(8)?;
                let q4: [u8; 4] = raw.get(base..base.checked_add(4)?)?.try_into().ok()?;
                let d4: [u8; 4] = raw.get(base + 4..base.checked_add(8)?)?.try_into().ok()?;
                let (num, den) = if endian.little {
                    (i32::from_le_bytes(q4), i32::from_le_bytes(d4))
                } else {
                    (i32::from_be_bytes(q4), i32::from_be_bytes(d4))
                };
                if den == 0 {
                    return None;
                }
                let q = f64::from(num) / f64::from(den);
                (q.is_finite() && q > 0.0 && q < 1.0).then_some(q)
            };
            let x = rat(0)?;
            let y = rat(1)?;
            return Some((x, y));
        }
        off = ifd_next_offset(bytes, endian, off).unwrap_or(0);
    }
    None
}

/// 结构性 RAW 证据（D1：相机 `Make`／EXIF 不是 RAW 证据）。
///
/// 扫描 IFD0、IFD 链与 `SubIFDs`（有界）：
/// - 任一 IFD 的 `Photometric` 为 CFA（32803）或 LinearRaw（34892）；
/// - 任一 IFD 带 `DNGVersion`（50706）。
#[must_use]
pub fn tiff_raw_evidence(bytes: &[u8]) -> bool {
    let Some(endian) = endian_of(bytes) else {
        return false;
    };
    let mut visited = 0usize;
    let Some(mut off) = usize::try_from(endian.u32(&bytes[4..8]).unwrap_or(u32::MAX)).ok() else {
        return false;
    };
    // 有界：IFD 链最多 8 个，SubIFD 总数最多 64 个，防止构造环把扫描变成无限循环
    let mut sub_queue: Vec<usize> = Vec::new();
    while off != 0 && visited < 8 {
        visited += 1;
        if ifd_has_raw_evidence(bytes, endian, off, Some(&mut sub_queue)) {
            return true;
        }
        match ifd_next_offset(bytes, endian, off) {
            Some(next) => off = next,
            None => break,
        }
    }
    while let Some(sub) = sub_queue.pop() {
        if ifd_has_raw_evidence(bytes, endian, sub, None) {
            return true;
        }
    }
    false
}

fn endian_of(bytes: &[u8]) -> Option<Endian> {
    let endian = match (bytes.first()?, bytes.get(1)?) {
        (b'I', b'I') => Endian { little: true },
        (b'M', b'M') => Endian { little: false },
        _ => return None,
    };
    if endian.u16(&bytes[2..4])? != 42 {
        return None;
    }
    Some(endian)
}

/// 单个 IFD 内是否有 RAW 证据；可选收集 `SubIFDs` 偏移。
/// 解析失败（越界等）按"没有证据"处理，由调用方决定上层分类。
fn ifd_has_raw_evidence(
    bytes: &[u8],
    endian: Endian,
    ifd_off: usize,
    mut subs: Option<&mut Vec<usize>>,
) -> bool {
    let Some(raw_n) = bytes.get(ifd_off..ifd_off + 2).and_then(|b| endian.u16(b)) else {
        return false;
    };
    let n = usize::from(raw_n);
    for i in 0..n {
        let Some(entry) = ifd_off
            .checked_add(2)
            .and_then(|v| v.checked_add(i.checked_mul(12)?))
        else {
            return false;
        };
        let Some(e) = entry.checked_add(12).and_then(|end| bytes.get(entry..end)) else {
            return false;
        };
        let Some(tag) = endian.u16(&e[0..2]) else {
            return false;
        };
        match tag {
            // Photometric：SHORT，值内联
            0x0106 => {
                if let Some(v) = endian.u16(&e[8..10])
                    && (v == 32_803 || v == 34_892)
                {
                    return true;
                }
            }
            // DNGVersion：BYTE×4，通常内联
            0xC612 => return true,
            // SubIFDs：LONG 数组
            0x014A => {
                if let Some(queue) = subs.as_deref_mut()
                    && let Some(offsets) = read_long_array(endian, bytes, e)
                {
                    queue.extend(offsets.iter().filter_map(|v| usize::try_from(*v).ok()));
                }
            }
            _ => {}
        }
    }
    false
}

fn read_long_array(endian: Endian, bytes: &[u8], entry: &[u8]) -> Option<Vec<u32>> {
    let typ = endian.u16(&entry[2..4])?;
    let count = endian.u32(&entry[4..8])?;
    if typ != 4 || count == 0 || count > 64 {
        return None;
    }
    let mut out = Vec::with_capacity(count as usize);
    if count as usize <= 2 {
        for i in 0..count as usize {
            out.push(endian.u32(&entry[8 + i * 4..12 + i * 4])?);
        }
        return Some(out);
    }
    let off = usize::try_from(endian.u32(&entry[8..12])?).ok()?;
    for i in 0..count as usize {
        let at = off.checked_add(i * 4)?;
        out.push(endian.u32(bytes.get(at..at + 4)?)?);
    }
    Some(out)
}

fn ifd_next_offset(bytes: &[u8], endian: Endian, ifd_off: usize) -> Option<usize> {
    let n = usize::from(endian.u16(bytes.get(ifd_off..ifd_off + 2)?)?);
    let at = ifd_off.checked_add(2)?.checked_add(n.checked_mul(12)?)?;
    let v = endian.u32(bytes.get(at..at + 4)?)?;
    usize::try_from(v).ok()
}

/// 解析 IFD0 的主图结构（探测与解码共用）。
///
/// 只读标签与值，**不解压像素**。需要的标签读不到时对应字段为
/// `None`／空，由上层报损坏或不支持，不在这一层猜。
#[must_use]
pub fn parse_tiff_image(bytes: &[u8]) -> Option<TiffImageInfo> {
    let endian = endian_of(bytes)?;
    let ifd0 = usize::try_from(endian.u32(&bytes[4..8])?).ok()?;
    let n = usize::from(endian.u16(bytes.get(ifd0..ifd0 + 2)?)?);
    let mut info = TiffImageInfo {
        width: 0,
        height: 0,
        bits_per_sample: Vec::new(),
        compression: 0,
        photometric: 0,
        samples_per_pixel: 1,
        sample_format: None,
        orientation: None,
        planar_config: 1,
        sub_ifds: Vec::new(),
        next_ifd: 0,
        icc: None,
    };
    let mut saw_width = false;
    let mut saw_height = false;
    for i in 0..n {
        let entry = ifd0.checked_add(2)?.checked_add(i.checked_mul(12)?)?;
        let e = bytes.get(entry..entry.checked_add(12)?)?;
        let tag = endian.u16(&e[0..2])?;
        let typ = endian.u16(&e[2..4])?;
        let count = endian.u32(&e[4..8])?;
        match tag {
            0x0100 => {
                info.width = read_u32(endian, bytes, typ, count, e)?;
                saw_width = true;
            }
            0x0101 => {
                info.height = read_u32(endian, bytes, typ, count, e)?;
                saw_height = true;
            }
            0x0102 => info.bits_per_sample = read_short_array(endian, bytes, e)?,
            0x0103 => info.compression = endian.u16(&e[8..10])?,
            0x0106 => info.photometric = endian.u16(&e[8..10])?,
            0x0112 => info.orientation = endian.u16(&e[8..10]),
            0x0115 => info.samples_per_pixel = endian.u16(&e[8..10])?,
            0x011C => info.planar_config = endian.u16(&e[8..10])?,
            0x014A => info.sub_ifds = read_long_array(endian, bytes, e).unwrap_or_default(),
            0x0153 => info.sample_format = Some(read_short_array(endian, bytes, e)?),
            0x8773 => {
                // ICC：UNDEFINED，堆外
                let raw = read_entry_value(endian, bytes, typ, count, &e[8..12])?;
                if !raw.is_empty() {
                    info.icc = Some(raw);
                }
            }
            _ => {}
        }
    }
    if !saw_width || !saw_height {
        return None;
    }
    info.next_ifd =
        ifd_next_offset(bytes, endian, ifd0).map_or(0, |v| u32::try_from(v).unwrap_or(0));
    Some(info)
}

fn read_u32(endian: Endian, _bytes: &[u8], typ: u16, _count: u32, entry: &[u8]) -> Option<u32> {
    match typ {
        3 => Some(u32::from(endian.u16(&entry[8..10])?)),
        4 => endian.u32(&entry[8..12]),
        _ => None,
    }
}

fn read_short_array(endian: Endian, bytes: &[u8], entry: &[u8]) -> Option<Vec<u16>> {
    let typ = endian.u16(&entry[2..4])?;
    let count = endian.u32(&entry[4..8])?;
    if typ != 3 || count == 0 || count > 8 {
        return None;
    }
    let mut out = Vec::with_capacity(count as usize);
    if count as usize <= 2 {
        for i in 0..count as usize {
            out.push(endian.u16(&entry[8 + i * 2..10 + i * 2])?);
        }
        return Some(out);
    }
    let off = usize::try_from(endian.u32(&entry[8..12])?).ok()?;
    for i in 0..count as usize {
        let at = off.checked_add(i * 2)?;
        out.push(endian.u16(bytes.get(at..at + 2)?)?);
    }
    Some(out)
}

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

/// 单个 TIFF/EXIF 字段值的上限：Make/Model 等文本远超此值即视为坏元数据，
/// 不按声明长度分配无界缓冲。
const MAX_TIFF_VALUE_BYTES: usize = 1024;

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
    if total > MAX_TIFF_VALUE_BYTES {
        return None;
    }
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
            TAG_COLOR_SPACE => {
                // SHORT、count=1：内联在 e[8..10]，字节序随容器。
                meta.color_space = endian.u16(&e[8..10]);
            }
            TAG_MAKE | TAG_MODEL | TAG_DATE_TIME_ORIGINAL | TAG_BODY_SERIAL | TAG_LENS_MODEL => {
                let raw = read_entry_value(endian, bytes, typ, count, &e[8..12])?;
                let s = String::from_utf8_lossy(&raw).trim_matches('\0').to_string();
                match tag {
                    TAG_MAKE => meta.make = Some(s),
                    TAG_MODEL => meta.model = Some(s),
                    TAG_DATE_TIME_ORIGINAL if !s.is_empty() => meta.date_time_original = Some(s),
                    TAG_BODY_SERIAL if !s.is_empty() => meta.body_serial = Some(s),
                    TAG_LENS_MODEL if !s.is_empty() => meta.lens_model = Some(s),
                    _ => {}
                }
            }
            // EXIF 子 IFD 里可能带方向与色彩声明；主 IFD 已有同项就不覆盖。
            // V3-03/3.1：ColorSpace 通常只存在于 EXIF 子 IFD，因此不能像旧版那样
            // 仅当 orientation 缺失时才跟进——否则永远读不到 ColorSpace。
            TAG_EXIF_IFD if follow_exif => {
                let sub = endian.u32(&e[8..12]).and_then(|v| usize::try_from(v).ok());
                if let Some(sub) = sub
                    && let Some(extra) = read_ifd(bytes, endian, sub, false)
                {
                    if meta.orientation.is_none() {
                        meta.orientation = extra.orientation;
                    }
                    if meta.color_space.is_none() {
                        meta.color_space = extra.color_space;
                    }
                    if meta.date_time_original.is_none() {
                        meta.date_time_original = extra.date_time_original;
                    }
                    if meta.body_serial.is_none() {
                        meta.body_serial = extra.body_serial;
                    }
                    if meta.lens_model.is_none() {
                        meta.lens_model = extra.lens_model;
                    }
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
        tiff_with_color_space(orientation, make, None, little)
    }

    /// 同上，可额外在 EXIF 子 IFD 写入 ColorSpace（V3-03/3.1）。
    fn tiff_with_color_space(
        orientation: Option<u16>,
        make: Option<&str>,
        color_space: Option<u16>,
        little: bool,
    ) -> Vec<u8> {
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
        if let Some(cs) = color_space {
            let raw = if little {
                cs.to_le_bytes()
            } else {
                cs.to_be_bytes()
            };
            // EXIF ColorSpace 在正常文件里位于 EXIF 子 IFD。这里直接放 IFD0 也能
            // 测到 read_ifd 对该 tag 的读取；EXIF 子 IFD 跟进另设专门用例。
            entries.push((TAG_COLOR_SPACE, 3, 1, vec![raw[0], raw[1], 0, 0]));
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
    fn reads_exif_color_space_from_ifd0() {
        let m = parse_tiff(&tiff_with_color_space(None, None, Some(1), true)).unwrap();
        assert_eq!(m.color_space, Some(1));
        let uncal = parse_tiff(&tiff_with_color_space(None, None, Some(0xFFFF), true)).unwrap();
        assert_eq!(uncal.color_space, Some(0xFFFF));
        let absent = parse_tiff(&tiff(None, None, true)).unwrap();
        assert_eq!(absent.color_space, None, "缺失必须与 sRGB 值区分");
    }

    /// 构造 EXIF 子 IFD：IFD0 带方向 + 指向子 IFD 的指针，子 IFD 只带 `ColorSpace`。
    /// 用于验证"主 IFD 已有方向时仍跟进 EXIF 子 IFD"——这是 3.1 修复的旧缺陷。
    fn tiff_with_exif_sub_ifd(orientation: u16, color_space: u16) -> Vec<u8> {
        // 布局（little-endian）：header(8) | IFD0 | EXIF IFD
        // IFD0: 2 entries(orientation, exif-ifd ptr) => 2 + 24 + 4 = 30 bytes, at 8..38
        // EXIF IFD at 38: 1 entry(color space) => 2 + 12 + 4 = 18 bytes
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        // IFD0
        out.extend_from_slice(&2u16.to_le_bytes());
        // entry 1: orientation, SHORT, 1, inline
        out.extend_from_slice(&TAG_ORIENTATION.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&orientation.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        // entry 2: EXIF IFD pointer, LONG, 1, value = 38
        out.extend_from_slice(&TAG_EXIF_IFD.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&38u32.to_le_bytes());
        // IFD0 next = 0
        out.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(out.len(), 38, "EXIF IFD 必须恰好落在偏移 38");
        // EXIF IFD
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&TAG_COLOR_SPACE.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&color_space.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    #[test]
    fn reads_exif_color_space_from_sub_ifd_even_with_orientation_present() {
        // 旧代码仅在 orientation 缺失时跟进 EXIF IFD，导致有方向的照片读不到 ColorSpace。
        let m = parse_tiff(&tiff_with_exif_sub_ifd(6, 1)).unwrap();
        assert_eq!(m.orientation, Some(6), "主 IFD 方向保留");
        assert_eq!(m.color_space, Some(1), "EXIF 子 IFD 的 ColorSpace 必须读到");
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

    /// 构造带 AsShotWhiteXY（SRATIONAL×2）的小端 TIFF。
    fn tiff_with_as_shot_xy(x: (i32, i32), y: (i32, i32)) -> Vec<u8> {
        // IFD0@8: 1 entry; entry@10..22; next@22..26; data@26
        let mut out = Vec::new();
        out.extend_from_slice(b"II\x2a\x00");
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&0xC629u16.to_le_bytes()); // tag
        out.extend_from_slice(&10u16.to_le_bytes()); // SRATIONAL
        out.extend_from_slice(&2u32.to_le_bytes()); // count
        out.extend_from_slice(&26u32.to_le_bytes()); // value offset (data area)
        out.extend_from_slice(&0u32.to_le_bytes()); // next IFD
        out.extend_from_slice(&x.0.to_le_bytes());
        out.extend_from_slice(&x.1.to_le_bytes());
        out.extend_from_slice(&y.0.to_le_bytes());
        out.extend_from_slice(&y.1.to_le_bytes());
        out
    }

    #[test]
    fn v304_dng_as_shot_white_xy_reads_valid_and_rejects_bad() {
        let v = tiff_with_as_shot_xy((3128, 10000), (3290, 10000));
        assert_eq!(dng_as_shot_white_xy(&v), Some((0.3128, 0.329)));
        // 分母 0：不把损坏白点当有效记录
        let bad = tiff_with_as_shot_xy((3128, 0), (3290, 10000));
        assert_eq!(dng_as_shot_white_xy(&bad), None);
        // 超出合理色度范围：拒绝
        let oor = tiff_with_as_shot_xy((31280, 10000), (3290, 10000));
        assert_eq!(dng_as_shot_white_xy(&oor), None);
        // 无该 tag：None
        let mut none = b"II\x2a\x00".to_vec();
        none.extend_from_slice(&8u32.to_le_bytes());
        none.extend_from_slice(&0u16.to_le_bytes());
        none.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(dng_as_shot_white_xy(&none), None);
    }
}

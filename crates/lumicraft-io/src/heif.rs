//! ISO BMFF（HEIC）的有界结构验证（C25 D1）。
//!
//! 判定必须来自**内容结构**：`ftyp` 品牌只是入口，静态主项要一路核对
//! `meta → pitm / iinf(infe) / iprp(ipco+ipma)` 的盒长、边界与引用自洽。
//! 通用 `ftyp`、任意子串、平台猜测结果都不能单独认定为 HEIC。
//!
//! 有界：盒数量与遍历深度都有上限，越界、溢出或矛盾结构如实分类，
//! 不猜、不盲试其他解码器。

/// HEIC 探测结论（区别于 [`crate::probe::Container::Unknown`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeicVerdict {
    /// 静态主项验证通过：pitm 指向静态图像项，ispe 尺寸自洽。
    StaticMaster(HeicInfo),
    /// 结构有效但不满足静态主项判据（明确拒绝，不当 HEIC 接纳）。
    Unsupported(&'static str),
    /// 盒越界、溢出或矛盾结构（报损坏）。
    Corrupt(&'static str),
}

/// 主项信息：项 ID 与 `ispe` 声明的像素尺寸。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeicInfo {
    pub primary_item_id: u32,
    pub width: u32,
    pub height: u32,
}

/// 静态图像项类型：HEIC 编码入口帧，或 Apple 大图的 grid 派生项。
/// `grid` 必须另有 iref dimg 引用核对（见 `grid_has_dimg`）。
const STATIC_IMAGE_ITEM_TYPES: [&[u8; 4]; 3] = [b"hvc1", b"hvc2", b"grid"];

/// 入口品牌：仍图像 HEIC。`mif1`（通用 HEIF）、`avif` 等不因此成为受支持输入。
const STILL_HEIC_BRANDS: [&[u8; 4]; 2] = [b"heic", b"heix"];

fn is_still_brand(b: &[u8]) -> bool {
    b.len() == 4 && STILL_HEIC_BRANDS.iter().any(|s| s.as_slice() == b)
}

/// 解析上限：够覆盖合法 HEIC，同时把恶意结构挡在有界循环里。
const MAX_TOP_LEVEL_BOXES: usize = 64;
const MAX_CHILDREN: usize = 128;
/// 与 [`MAX_CHILDREN`] 同值的 u32 版本（ispe 属性索引用）。
const MAX_CHILDREN_COUNT: u32 = 128;
const MAX_ITEM_ENTRIES: usize = 128;

/// 对完整文件字节做有界验证。
#[must_use]
pub fn verify_heic(bytes: &[u8]) -> HeicVerdict {
    let Some((major, compatible)) = read_ftyp(bytes) else {
        return HeicVerdict::Unsupported("缺少可解析的 ftyp 盒");
    };
    let is_heic = is_still_brand(&major) || compatible.windows(4).step_by(4).any(is_still_brand);
    if !is_heic {
        return HeicVerdict::Unsupported("ftyp 品牌不含仍图像 HEIC");
    }

    // 顶层找 meta（fullbox：4 字节 version/flags 前缀）。
    // 盒头声明越出文件边界 → 损坏（D1）；扫完没有 meta → 不支持。
    let mut meta_found: Option<(usize, usize)> = None;
    let mut off = 0usize;
    for _ in 0..MAX_TOP_LEVEL_BOXES {
        match read_box(bytes, off, bytes.len()) {
            Some((next, kind, payload)) => {
                if kind == *b"meta" {
                    meta_found = Some((next, payload));
                    break;
                }
                off = next;
                if off >= bytes.len() {
                    break;
                }
            }
            None => return HeicVerdict::Corrupt("顶层盒边界越界"),
        }
    }
    let Some((meta_end, meta_box_payload)) = meta_found else {
        return HeicVerdict::Unsupported("meta 盒缺失");
    };
    let meta_payload = meta_box_payload + 4; // 跳过 fullbox 头
    if meta_payload > meta_end {
        return HeicVerdict::Corrupt("meta 盒边界越界");
    }

    let mut primary_id: Option<u32> = None;
    let mut item_types: Vec<(u32, [u8; 4])> = Vec::new();
    let mut primary_dims: Option<(u32, u32)> = None;
    let mut off = meta_payload;
    for _ in 0..MAX_CHILDREN {
        let Some((end, kind, payload)) = read_box(bytes, off, meta_end) else {
            if off < meta_end {
                return HeicVerdict::Corrupt("meta 子盒边界越界");
            }
            break;
        };
        if kind == *b"pitm" {
            let version = bytes.get(payload).copied().unwrap_or(0xFF);
            let body = &bytes[payload + 4..end];
            if version == 0 {
                if body.len() < 2 {
                    return HeicVerdict::Corrupt("pitm 数据不足");
                }
                primary_id = Some(u32::from(u16::from_be_bytes([body[0], body[1]])));
            } else if body.len() < 4 {
                return HeicVerdict::Corrupt("pitm 数据不足");
            } else {
                primary_id = Some(u32::from_be_bytes([body[0], body[1], body[2], body[3]]));
            }
        } else if kind == *b"iinf" {
            let version = bytes.get(payload).copied().unwrap_or(0xFF);
            match parse_iinf(version, &bytes[payload + 4..end]) {
                Ok(types) => item_types = types,
                Err(e) => return e,
            }
        } else if kind == *b"iprp" {
            primary_dims = primary_dims_from_iprp(bytes, payload, end, primary_id);
        }
        off = end;
        if off >= bytes.len() {
            break;
        }
    }

    let Some(primary) = primary_id else {
        return HeicVerdict::Unsupported("缺少 pitm 主项声明");
    };
    if item_types.is_empty() {
        return HeicVerdict::Unsupported("iinf 未给出任何项类型");
    }
    let Some((_, kind)) = item_types.iter().find(|(id, _)| *id == primary) else {
        // pitm 指向不存在的项：矛盾结构
        return HeicVerdict::Corrupt("pitm 指向 iinf 中不存在的项");
    };
    if !STATIC_IMAGE_ITEM_TYPES.contains(&kind) {
        return HeicVerdict::Unsupported("主项不是静态图像项");
    }
    // grid 主项（Apple 大图的标准封装）必须经 iref dimg 引用静态瓦片项；
    // 引用缺失说明结构自洽性不成立，不盲试平台解码
    if *kind == *b"grid" && !grid_has_dimg(bytes, meta_payload, meta_end, primary) {
        return HeicVerdict::Corrupt("grid 主项缺少 iref dimg 瓦片引用");
    }
    let Some((w, h)) = primary_dims else {
        return HeicVerdict::Unsupported("主项缺少可核实的 ispe 尺寸");
    };
    if w == 0 || h == 0 {
        return HeicVerdict::Unsupported("ispe 尺寸为 0");
    }
    HeicVerdict::StaticMaster(HeicInfo {
        primary_item_id: primary,
        width: w,
        height: h,
    })
}

/// 主项是否在 `iref` 里带 `dimg`（派生图 → 瓦片）引用。
///
/// `iref` 的每条引用是带长度头的盒（size + 类型 + `from_id` + count + `to_ids`）。
fn grid_has_dimg(bytes: &[u8], start: usize, end: usize, primary: u32) -> bool {
    let Some((iref_end, iref_payload)) = find_box(bytes, start, end, *b"iref", MAX_CHILDREN) else {
        return false;
    };
    let version = match bytes.get(iref_payload) {
        Some(v) => *v,
        None => return false,
    };
    // v0: from/to 是 16 位；v1+: 32 位
    let id_len = if version < 1 { 2 } else { 4 };
    let mut off = iref_payload + 4;
    for _ in 0..MAX_CHILDREN {
        let Some((next, kind, payload)) = read_box(bytes, off, iref_end) else {
            break;
        };
        if kind == *b"dimg" {
            let body = &bytes[payload..next];
            let need = id_len + 2;
            if body.len() >= need {
                let raw_from = &body[..id_len];
                let from = if id_len == 2 {
                    u32::from(u16::from_be_bytes([raw_from[0], raw_from[1]]))
                } else {
                    u32::from_be_bytes([raw_from[0], raw_from[1], raw_from[2], raw_from[3]])
                };
                let count = u32::from(u16::from_be_bytes([body[id_len], body[id_len + 1]]));
                if from == primary && count > 0 {
                    return true;
                }
            }
        }
        off = next;
        if off >= iref_end {
            break;
        }
    }
    false
}

/// 在 `[start, end)` 里找第一个指定类型的盒，返回 (盒结束位置, payload 起始)。
fn find_box(
    bytes: &[u8],
    start: usize,
    end: usize,
    kind: [u8; 4],
    max: usize,
) -> Option<(usize, usize)> {
    let mut off = start;
    for _ in 0..max {
        let (next, child_kind, payload) = read_box(bytes, off, end)?;
        if child_kind == kind {
            return Some((next, payload));
        }
        off = next;
        if off >= end {
            return None;
        }
    }
    None
}

/// 读一个盒头，返回 (盒结束位置, 类型, payload 起始)。
/// `size==0` 表示延伸到 `end`；`size==1` 用 64 位 largesize。
fn read_box(bytes: &[u8], at: usize, end: usize) -> Option<(usize, [u8; 4], usize)> {
    if at + 8 > end {
        return None;
    }
    let head = &bytes[at..at + 8];
    let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    let kind = [head[4], head[5], head[6], head[7]];
    let payload = at + 8;
    match size32 {
        0 => Some((end, kind, payload)),
        1 => {
            if at + 16 > end {
                return None;
            }
            let large = u64::from_be_bytes(bytes[at + 8..at + 16].try_into().ok()?);
            let stop = usize::try_from(large).ok()?;
            if large < 16 || stop > end {
                return None;
            }
            Some((stop, kind, at + 16))
        }
        n if n < 8 => None, // 盒头声明小于自身：矛盾
        n => {
            let stop = at + n as usize;
            if stop > end {
                return None;
            }
            Some((stop, kind, payload))
        }
    }
}

/// ftyp：主品牌 + 兼容品牌列表。
fn read_ftyp(bytes: &[u8]) -> Option<([u8; 4], Vec<u8>)> {
    let (end, kind, payload) = read_box(bytes, 0, bytes.len())?;
    if kind != *b"ftyp" {
        return None;
    }
    let body = bytes.get(payload..end)?;
    if body.len() < 8 {
        return None;
    }
    let major = [body[0], body[1], body[2], body[3]];
    Some((major, body[8..].to_vec()))
}

/// iinf（fullbox）：项数量 + infe 序列。
fn parse_iinf(version: u8, body: &[u8]) -> Result<Vec<(u32, [u8; 4])>, HeicVerdict> {
    let (count, infe_at) = if version == 0 {
        if body.len() < 2 {
            return Err(HeicVerdict::Corrupt("iinf 数据不足"));
        }
        // v0：entry_count 是 16 位，条目紧随其后
        (u32::from(u16::from_be_bytes([body[0], body[1]])), 2usize)
    } else {
        if body.len() < 4 {
            return Err(HeicVerdict::Corrupt("iinf 数据不足"));
        }
        (
            u32::from_be_bytes([body[0], body[1], body[2], body[3]]),
            4usize,
        )
    };
    if count == 0 || count as usize > MAX_ITEM_ENTRIES {
        return Err(HeicVerdict::Corrupt("iinf 项数量超出有界上界"));
    }
    let mut types = Vec::new();
    let mut off = infe_at;
    for _ in 0..count {
        let Some((end, kind, payload)) = read_box(body, off, body.len()) else {
            return Err(HeicVerdict::Corrupt("infe 盒边界越界"));
        };
        if kind != *b"infe" {
            return Err(HeicVerdict::Corrupt("iinf 内出现非 infe 盒"));
        }
        let infe_version = body.get(payload).copied().unwrap_or(0xFF);
        let box_body = body
            .get(payload + 4..end)
            .ok_or(HeicVerdict::Corrupt("infe 数据越界"))?;
        // infe v2+：item_id(2 或 4) + protection(2) + item_type(4)
        if infe_version >= 2 {
            if box_body.len() < 8 {
                return Err(HeicVerdict::Corrupt("infe 数据不足"));
            }
            let id = if infe_version == 2 {
                u32::from(u16::from_be_bytes([box_body[0], box_body[1]]))
            } else {
                u32::from_be_bytes([box_body[0], box_body[1], box_body[2], box_body[3]])
            };
            let at = if infe_version == 2 { 4 } else { 6 };
            types.push((
                id,
                [
                    box_body[at],
                    box_body[at + 1],
                    box_body[at + 2],
                    box_body[at + 3],
                ],
            ));
        }
        // v0/v1 的 item_type 是编码名称字符串，不参与静态主项判定
        off = end;
    }
    Ok(types)
}

/// 从 `iprp` 里解出主项关联的 `ispe` 尺寸。
///
/// `ipco` 是属性容器（属性按 1 起始的顺序编号），`ipma` 把项 ID 关联到属性索引。
/// 没有 `ipma` 或主项未关联 `ispe` 时返回 `None`，上层报不支持。
fn primary_dims_from_iprp(
    bytes: &[u8],
    iprp_payload: usize,
    iprp_end: usize,
    primary: Option<u32>,
) -> Option<(u32, u32)> {
    let (ipco_end, ipco_payload) = find_box(bytes, iprp_payload, iprp_end, *b"ipco", MAX_CHILDREN)?;
    // 收集 ipco 中的 ispe：属性索引 → 尺寸
    let mut ispe_by_index: Vec<(u32, (u32, u32))> = Vec::new();
    let mut off = ipco_payload;
    for index in 1..=MAX_CHILDREN_COUNT {
        let (next, kind, payload) = read_box(bytes, off, ipco_end)?;
        if kind == *b"ispe"
            && let Some(body) = bytes.get(payload + 4..payload + 12)
        {
            let w = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
            let h = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
            ispe_by_index.push((index, (w, h)));
        }
        off = next;
        if off >= ipco_end {
            break;
        }
    }
    let (ipma_end, ipma_payload) = find_box(bytes, iprp_payload, iprp_end, *b"ipma", MAX_CHILDREN)?;
    let primary = primary?;
    // ipma fullbox：version/flags + entry_count + entries
    let version = bytes.get(ipma_payload).copied()?;
    let wide_index = {
        let flags = bytes
            .get(ipma_payload + 1..ipma_payload + 4)
            .map_or(0u32, |b| {
                u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2])
            });
        flags & 1 != 0
    };
    let body = bytes.get(ipma_payload + 4..ipma_end)?;
    if body.len() < 4 {
        return None;
    }
    let entry_count = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    if entry_count as usize > MAX_CHILDREN {
        return None;
    }
    let mut at = 4usize;
    for _ in 0..entry_count {
        // item_ID：version<1 用 16 位，否则 32 位
        let (item_id, after_id) = if version < 1 {
            if at + 2 > body.len() {
                return None;
            }
            (
                u32::from(u16::from_be_bytes([body[at], body[at + 1]])),
                at + 2,
            )
        } else {
            if at + 4 > body.len() {
                return None;
            }
            (
                u32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]),
                at + 4,
            )
        };
        if item_id != primary {
            // 跳过其他项的关联：association_count + 索引序列
            let count = body.get(after_id).copied()?;
            let stride = usize::from(wide_index) + 1;
            at = after_id + 1 + count as usize * stride;
            continue;
        }
        let count = body.get(after_id).copied()?;
        let mut cur = after_id + 1;
        for _ in 0..count {
            let prop_index = if wide_index {
                if cur + 2 > body.len() {
                    return None;
                }
                let v = u16::from_be_bytes([body[cur], body[cur + 1]]);
                cur += 2;
                u32::from(v & 0x7FFF)
            } else {
                if cur >= body.len() {
                    return None;
                }
                let v = body[cur];
                cur += 1;
                u32::from(v & 0x7F)
            };
            if prop_index == 0 {
                continue; // 关联到 ItemInfoEntry，不是属性
            }
            if let Some((_, dims)) = ispe_by_index.iter().find(|(idx, _)| *idx == prop_index) {
                return Some(*dims);
            }
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::many_single_char_names,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::large_stack_arrays,
        clippy::trivially_copy_pass_by_ref,
        reason = "测试夹具自造字节缓冲与品牌常量；数值取值范围有限"
    )]
    use super::*;

    fn be32(v: u32) -> [u8; 4] {
        v.to_be_bytes()
    }

    fn push_box(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&be32((8 + payload.len()) as u32));
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
    }

    fn push_full_box(out: &mut Vec<u8>, kind: &[u8; 4], version: u8, flags: u32, payload: &[u8]) {
        let mut inner = vec![
            version,
            (flags >> 16) as u8,
            (flags >> 8) as u8,
            flags as u8,
        ];
        inner.extend_from_slice(payload);
        push_box(out, kind, &inner);
    }

    /// 最小合法 HEIC：ftyp(heic) + meta{pitm=1, iinf{infe v2 id=1 hvc1}, iprp{ipco{ispe}, ipma{1→ispe}}}
    fn heic(w: u32, h: u32, item_type: &[u8; 4]) -> Vec<u8> {
        let mut ftyp_payload = Vec::new();
        ftyp_payload.extend_from_slice(b"heic");
        ftyp_payload.extend_from_slice(&0u32.to_be_bytes());
        ftyp_payload.extend_from_slice(b"mif1");
        let mut meta_payload = Vec::new();
        // v0 的 pitm：item_id 是 16 位
        push_full_box(&mut meta_payload, b"pitm", 0, 0, &1u16.to_be_bytes());
        let mut iinf_payload = Vec::new();
        let mut infe = Vec::new();
        infe.extend_from_slice(&1u16.to_be_bytes()); // item_id
        infe.extend_from_slice(&0u16.to_be_bytes()); // protection
        infe.extend_from_slice(item_type);
        push_full_box(&mut iinf_payload, b"infe", 2, 0, &infe);
        let mut iinf_inner = 1u16.to_be_bytes().to_vec(); // count
        iinf_inner.extend_from_slice(&iinf_payload);
        push_full_box(&mut meta_payload, b"iinf", 0, 0, &iinf_inner);
        let mut iprp = Vec::new();
        let mut ipco = Vec::new();
        let mut ispe = Vec::new();
        ispe.extend_from_slice(&be32(w));
        ispe.extend_from_slice(&be32(h));
        push_full_box(&mut ipco, b"ispe", 0, 0, &ispe);
        push_box(&mut iprp, b"ipco", &ipco);
        // ipma：entry_count=1，item 1 → 属性 1
        let mut ipma_inner = Vec::new();
        ipma_inner.extend_from_slice(&be32(1)); // entry_count
        ipma_inner.push(0); // version<1：item_id 16 位
        ipma_inner.push(1); // item_id 高位
        ipma_inner.push(1); // association_count
        ipma_inner.push(1); // 属性索引 1（7 位，essential=0）
        push_full_box(&mut iprp, b"ipma", 0, 0, &ipma_inner);
        push_box(&mut meta_payload, b"iprp", &iprp);
        let mut meta_full = Vec::new();
        push_full_box(&mut meta_full, b"meta", 0, 0, &meta_payload);
        let mut out = Vec::new();
        push_box(&mut out, b"ftyp", &ftyp_payload);
        out.extend_from_slice(&meta_full);
        out
    }

    #[test]
    fn minimal_heic_verifies_with_ispe_dims() {
        let v = verify_heic(&heic(4032, 3024, b"hvc1"));
        let HeicVerdict::StaticMaster(info) = v else {
            panic!("应通过: {v:?}");
        };
        assert_eq!(info.primary_item_id, 1);
        assert_eq!((info.width, info.height), (4032, 3024));
    }

    #[test]
    fn non_heic_brands_are_not_accepted() {
        let mut v = heic(100, 100, b"hvc1");
        let start = 8;
        v[start..start + 4].copy_from_slice(b"avif");
        assert!(
            matches!(verify_heic(&v), HeicVerdict::Unsupported(_)),
            "avif 品牌不得被当作 HEIC"
        );
    }

    #[test]
    fn missing_meta_is_unsupported() {
        let mut ftyp_only = Vec::new();
        push_box(&mut ftyp_only, b"ftyp", b"heic\0\0\0\0mif1");
        assert!(matches!(
            verify_heic(&ftyp_only),
            HeicVerdict::Unsupported("meta 盒缺失")
        ));
    }

    #[test]
    fn non_static_primary_is_unsupported() {
        let v = verify_heic(&heic(100, 100, b"auxv"));
        assert!(matches!(v, HeicVerdict::Unsupported("主项不是静态图像项")));
    }

    #[test]
    fn primary_pointing_to_missing_item_is_corrupt() {
        let mut v = heic(100, 100, b"hvc1");
        // pitm 的 item id 从 1 改成 9：定位 meta 内第一个 pitm fullbox 的 body
        let pitm_body = v
            .windows(4)
            .position(|w| w == b"pitm")
            .expect("构造里有 pitm")
            + 8; // 盒头 + fullbox 4 字节
        v[pitm_body..pitm_body + 2].copy_from_slice(&9u16.to_be_bytes());
        assert!(matches!(
            verify_heic(&v),
            HeicVerdict::Corrupt("pitm 指向 iinf 中不存在的项")
        ));
    }

    #[test]
    fn oversized_box_header_is_rejected() {
        let mut v = Vec::new();
        v.extend_from_slice(&be32(0xFFFF_FFFF));
        v.extend_from_slice(b"ftyp");
        assert!(matches!(
            verify_heic(&v),
            HeicVerdict::Unsupported(_) | HeicVerdict::Corrupt(_)
        ));
    }

    #[test]
    fn missing_ipma_or_ispe_is_unsupported() {
        // ipco 有 ispe 但 ipma 不关联任何属性
        let v = heic_without_association(100, 100);
        assert!(matches!(
            verify_heic(&v),
            HeicVerdict::Unsupported("主项缺少可核实的 ispe 尺寸")
        ));
    }

    /// 同 `heic`，但 ipma 不把 ispe 关联到主项。
    fn heic_without_association(w: u32, h: u32) -> Vec<u8> {
        let mut ftyp_payload = Vec::new();
        ftyp_payload.extend_from_slice(b"heic");
        ftyp_payload.extend_from_slice(&0u32.to_be_bytes());
        ftyp_payload.extend_from_slice(b"mif1");
        let mut meta_payload = Vec::new();
        push_full_box(&mut meta_payload, b"pitm", 0, 0, &1u16.to_be_bytes());
        let mut iinf_payload = Vec::new();
        let mut infe = Vec::new();
        infe.extend_from_slice(&1u16.to_be_bytes());
        infe.extend_from_slice(&0u16.to_be_bytes());
        infe.extend_from_slice(b"hvc1");
        push_full_box(&mut iinf_payload, b"infe", 2, 0, &infe);
        let mut iinf_inner = 1u16.to_be_bytes().to_vec();
        iinf_inner.extend_from_slice(&iinf_payload);
        push_full_box(&mut meta_payload, b"iinf", 0, 0, &iinf_inner);
        let mut iprp = Vec::new();
        let mut ipco = Vec::new();
        let mut ispe = Vec::new();
        ispe.extend_from_slice(&be32(w));
        ispe.extend_from_slice(&be32(h));
        push_full_box(&mut ipco, b"ispe", 0, 0, &ispe);
        push_box(&mut iprp, b"ipco", &ipco);
        // ipma：entry_count = 0，主项没有任何属性关联
        let mut ipma_inner = Vec::new();
        ipma_inner.extend_from_slice(&be32(0));
        push_full_box(&mut iprp, b"ipma", 0, 0, &ipma_inner);
        push_box(&mut meta_payload, b"iprp", &iprp);
        let mut meta_full = Vec::new();
        push_full_box(&mut meta_full, b"meta", 0, 0, &meta_payload);
        let mut out = Vec::new();
        push_box(&mut out, b"ftyp", &ftyp_payload);
        out.extend_from_slice(&meta_full);
        out
    }
}

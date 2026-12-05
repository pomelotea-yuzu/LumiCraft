//! 可复用的合成夹具。集成测试各自是独立二进制，这里以模块形式被 `#[path]` 引进去。
//!
//! 每个二进制只用其中一部分，因此整体放宽 `dead_code`。
#![allow(dead_code)]

use std::io::Write as _;

/// 可独立计算的线性色块：`R = x/(w-1)`、`G = y/(h-1)`、`B = 128`、alpha 常数。
pub fn ramp_png(width: u32, height: u32, alpha: u8) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height {
        let g = u8::try_from(y * 255 / height.saturating_sub(1).max(1)).unwrap_or(255);
        raw.push(0u8);
        for x in 0..width {
            let r = u8::try_from(x * 255 / width.saturating_sub(1).max(1)).unwrap_or(255);
            raw.extend_from_slice(&[r, g, 128, alpha]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let idat = zlib(&raw);
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &idat[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut chunk = Vec::new();
        let len = u32::try_from(body.len()).expect("夹具远小于 4 GiB");
        chunk.extend_from_slice(&len.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

/// 均匀灰底加一个暗点方块：用来验证小点修补确实抹掉了瑕疵。
///
/// 底色固定 128，暗点固定 20；点的中心在像素 `(dot_x, dot_y)`，边长 `dot_side`。
pub fn dot_png(width: u32, height: u32, dot_x: u32, dot_y: u32, dot_side: u32) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0u8);
        for x in 0..width {
            let inside = x >= dot_x && x < dot_x + dot_side && y >= dot_y && y < dot_y + dot_side;
            let value = if inside { 20u8 } else { 128u8 };
            raw.extend_from_slice(&[value, value, value, 255]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let idat = zlib(&raw);
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &idat[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut chunk = Vec::new();
        let len = u32::try_from(body.len()).expect("夹具远小于 4 GiB");
        chunk.extend_from_slice(&len.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

/// 平坦底加确定性噪点：用来验证降噪压噪点、锐化提细节。
///
/// 噪点由坐标的哈希决定（不用随机数，保证可复跑）；底色 128，幅度 ±`amp`。
pub fn noise_png(width: u32, height: u32, amp: u8) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0u8);
        for x in 0..width {
            let hash = x
                .wrapping_mul(2_654_435_761)
                .wrapping_add(y.wrapping_mul(40_503))
                .wrapping_mul(2_246_822_519);
            let span = u32::from(amp) * 2 + 1;
            let delta = i64::from(hash % span) - i64::from(amp);
            let value = u8::try_from((128i64 + delta).clamp(0, 255)).unwrap_or(0);
            raw.extend_from_slice(&[value, value, value, 255]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let idat = zlib(&raw);
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &idat[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut chunk = Vec::new();
        let len = u32::try_from(body.len()).expect("夹具远小于 4 GiB");
        chunk.extend_from_slice(&len.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

fn zlib(raw: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    let mut e = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(raw).unwrap();
    e.finish().unwrap()
}

fn crc32(tag: &[u8], body: &[u8]) -> u32 {
    let mut h = 0xFFFF_FFFFu32;
    for b in tag.iter().chain(body.iter()) {
        h ^= u32::from(*b);
        for _ in 0..8 {
            h = (h >> 1) ^ (0xEDB8_8320 & (h & 1).wrapping_neg());
        }
    }
    !h
}

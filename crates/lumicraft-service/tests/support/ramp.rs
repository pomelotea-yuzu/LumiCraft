//! 可复用的合成夹具。集成测试各自是独立二进制，这里以模块形式被 `#[path]` 引进去。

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

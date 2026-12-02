// C03 任务 1.4 探针：Rust 侧处理候选的成本与扩展值可见性。
//
// 输入是 Swift 探针 dump 出的**原始像素**（紧凑 RGBA8 / RGBA16BE），因此本探针不需要解码器，
// 只测"扩展线性 f32 工作缓冲 → 一次增益 → 共享输出量化"这条路径。与 1.1 的口径一致：
// 这是选型测量，不是第二条成像实现。
//
//   rustc -O scripts/probes/rust_linear_path.rs -o /tmp/rustpath
//   /tmp/rustpath linearize <raw> <w> <h> <iters> [ev]
//   /tmp/rustpath resample  <raw> <w> <h> <tw> <th> <out-rgba8>

use std::fs;
use std::time::Instant;

fn srgb_to_linear(c8: u8) -> f32 {
    let c = c8 as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb_u8(v: f32) -> u8 {
    let c = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// 读入 → 线性 f32 RGBA。16-bit 输入必须保留相邻级差（V06）。
fn to_linear(raw: &[u8], w: usize, h: usize) -> (Vec<f32>, usize) {
    let n = w * h;
    let bpp = if raw.len() == n * 8 { 2 } else { 1 };
    let mut buf = vec![0f32; n * 4];
    for i in 0..n {
        for ch in 0..4 {
            buf[i * 4 + ch] = match bpp {
                2 => {
                    let j = i * 8 + ch * 2;
                    u16::from_be_bytes([raw[j], raw[j + 1]]) as f32 / 65535.0
                }
                _ => {
                    let v = raw[i * 4 + ch] as f32 / 255.0;
                    if ch == 3 {
                        v
                    } else {
                        srgb_to_linear(raw[i * 4 + ch])
                    }
                }
            };
        }
    }
    (buf, bpp)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("usage: rustpath linearize <raw> <w> <h> <iters> [ev]");
        eprintln!("       rustpath resample  <raw> <w> <h> <tw> <th> <out>");
        std::process::exit(2);
    }
    let path = args[2].as_str();
    let w: usize = args[3].parse().unwrap();
    let h: usize = args[4].parse().unwrap();
    let raw = fs::read(path).expect("read raw");

    match args[1].as_str() {
        "linearize" => {
            let iters: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(1);
            let ev: f32 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let (mut buf, bpp) = to_linear(&raw, w, h);
            let gain = 2f32.powf(ev);
            let (mut min_ms, mut max_ms) = (f64::MAX, 0f64);
            let mut r_min = f32::INFINITY;
            let mut r_max = f32::NEG_INFINITY;
            for _ in 0..iters {
                let t = Instant::now();
                for s in buf.chunks_mut(4) {
                    for v in &mut s[..3] {
                        *v *= gain;
                    }
                }
                for s in buf.chunks(4) {
                    r_min = r_min.min(s[0]);
                    r_max = r_max.max(s[0]);
                }
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                min_ms = min_ms.min(ms);
                max_ms = max_ms.max(ms);
            }
            // 16-bit 相邻级差是否在工作缓冲里仍可区分（V06 的直接证据）
            let mut adjacent_distinct = 0usize;
            let mut adjacent_total = 0usize;
            for i in 1..(w * h).min(4096) {
                adjacent_total += 1;
                if buf[i * 4] != buf[(i - 1) * 4] {
                    adjacent_distinct += 1;
                }
            }
            println!(
                "{{\"mode\":\"linearize\",\"bpp\":{bpp},\"px\":{},\"iters\":{iters},\"ev\":{ev},\"buf_bytes\":{},\"min_ms\":{min_ms:.4},\"max_ms\":{max_ms:.4},\"r_min\":{r_min:.8},\"r_max\":{r_max:.8},\"adjacent_step_distinct\":\"{adjacent_distinct}/{adjacent_total}\",\"extended_value_preserved\":{}}}",
                w * h,
                buf.len() * 4,
                r_min < 0.0 || r_max > 1.0,
            );
        }
        "resample" => {
            let tw: usize = args[5].parse().unwrap();
            let th: usize = args[6].parse().unwrap();
            let out = args[7].as_str();
            let (src, _) = to_linear(&raw, w, h);
            let t = Instant::now();
            let mut dst = vec![0u8; tw * th * 4];
            let fx = w as f64 / tw as f64;
            let fy = h as f64 / th as f64;
            for dy in 0..th {
                let sy = ((dy as f64 + 0.5) * fy - 0.5).clamp(0.0, (h - 1) as f64);
                let y0 = sy.floor() as usize;
                let y1 = (y0 + 1).min(h - 1);
                let wy = (sy - y0 as f64) as f32;
                for dx in 0..tw {
                    let sx = ((dx as f64 + 0.5) * fx - 0.5).clamp(0.0, (w - 1) as f64);
                    let x0 = sx.floor() as usize;
                    let x1 = (x0 + 1).min(w - 1);
                    let wx = (sx - x0 as f64) as f32;
                    let di = (dy * tw + dx) * 4;
                    for ch in 0..4 {
                        let s = |xx: usize, yy: usize| src[(yy * w + xx) * 4 + ch];
                        let a = |xx: usize, yy: usize| src[(yy * w + xx) * 4 + 3];
                        // 预乘后取样再还原：透明侧不得混入底色
                        let p = |xx: usize, yy: usize| s(xx, yy) * a(xx, yy);
                        let prem = (p(x0, y0) * (1.0 - wx) + p(x1, y0) * wx) * (1.0 - wy)
                            + (p(x0, y1) * (1.0 - wx) + p(x1, y1) * wx) * wy;
                        let am = (a(x0, y0) * (1.0 - wx) + a(x1, y0) * wx) * (1.0 - wy)
                            + (a(x0, y1) * (1.0 - wx) + a(x1, y1) * wx) * wy;
                        let v = if am <= 1e-9 { 0.0 } else { prem / am };
                        dst[di + ch] = if ch == 3 {
                            (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                        } else {
                            linear_to_srgb_u8(v)
                        };
                    }
                }
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            fs::write(out, &dst).unwrap();
            println!("{{\"mode\":\"resample\",\"src\":{w}x{h},\"dst\":{tw}x{th},\"ms\":{ms:.3}}}");
        }
        other => {
            eprintln!("unknown mode {other}");
            std::process::exit(2);
        }
    }
}

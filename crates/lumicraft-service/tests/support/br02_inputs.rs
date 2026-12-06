//! BR02 合成输入夹具：自研样点表、两种存储表示与独立像素参考。
//!
//! 这里的字节装配和期望像素都不调用被测的绑定器或成像链：表按固定坐标顺序写出，
//! 参考按公开的 sRGB 传递函数与样点公式独立算，测试才能分辨「正确表／错轴／错表／无效果」。

#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageFormat};
use lumicraft_core::srgb_decode;

pub const SLOT: u32 = 7;
pub const WIDTH: u32 = 8;
pub const HEIGHT: u32 = 2;
pub const CHANNELS: u32 = 2;
pub const BYTES_PER_SAMPLE: u32 = 4;
pub const TABLE_BYTES: u64 = (WIDTH as u64) * (HEIGHT as u64) * (CHANNELS as u64) * 4;

pub const fn dimensions() -> (u32, u32, u32) {
    (WIDTH, HEIGHT, CHANNELS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// 规范顺序：y 外层、x 内层、通道最内层。
    Row,
    /// 存储把 x 当作外层轴；解码后必须先还原轴序。
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    Little,
    Big,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Representation {
    pub axis: Axis,
    pub endian: Endian,
}

impl Representation {
    pub const CANONICAL: Self = Self {
        axis: Axis::Row,
        endian: Endian::Little,
    };
    /// 规范内容相同、原字节不同的第二表示：换轴序并换字节序。
    pub const EQUIVALENT: Self = Self {
        axis: Axis::Column,
        endian: Endian::Big,
    };
    pub fn label(self) -> &'static str {
        match (self.axis, self.endian) {
            (Axis::Row, Endian::Little) => "row-le",
            (Axis::Row, Endian::Big) => "row-be",
            (Axis::Column, Endian::Little) => "column-le",
            (Axis::Column, Endian::Big) => "column-be",
        }
    }
}

/// 两张受支持解释各用一行；R 与 B 的增益故意不对称，错轴/错表都改得动 8-bit 读回。
pub fn canonical_samples(interpretation: u32) -> Vec<f32> {
    let row = match interpretation {
        1 => (
            [0.00, 0.06, -0.04, 0.12, -0.10, 0.18, -0.16, 0.24],
            [0.20, -0.18, 0.14, -0.12, 0.10, -0.08, 0.06, -0.04],
        ),
        2 => (
            [-0.22, 0.16, -0.12, 0.08, -0.06, 0.04, -0.02, 0.10],
            [-0.10, 0.22, -0.18, 0.14, -0.08, 0.06, -0.04, 0.02],
        ),
        _ => panic!("夹具只定义两种受支持解释"),
    };
    let mut out = Vec::with_capacity((WIDTH * HEIGHT * CHANNELS) as usize);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            out.push(if y == 0 {
                row.0[x as usize]
            } else {
                row.1[x as usize]
            });
            out.push(if y == 0 {
                row.1[x as usize]
            } else {
                row.0[x as usize]
            });
        }
    }
    out
}

fn stored_index(x: u32, y: u32, c: u32, rep: Representation) -> usize {
    // 行优先时 y 的步长是 WIDTH；列优先时 x 的步长是 HEIGHT。
    match rep.axis {
        Axis::Row => ((y * WIDTH + x) * CHANNELS + c) as usize,
        Axis::Column => ((x * HEIGHT + y) * CHANNELS + c) as usize,
    }
}

pub fn encode(bytes: &mut [u8], value: f32, endian: Endian) {
    let raw = value.to_bits();
    let chunk = match endian {
        Endian::Little => raw.to_le_bytes(),
        Endian::Big => raw.to_be_bytes(),
    };
    bytes.copy_from_slice(&chunk);
}

/// 把规范样点按给定表示写成原字节。第二表示与原表示逐字节不同、解码后逐样本相同。
pub fn stored_bytes(samples: &[f32], rep: Representation) -> Vec<u8> {
    assert_eq!(samples.len(), (WIDTH * HEIGHT * CHANNELS) as usize);
    let mut bytes = vec![0u8; samples.len() * BYTES_PER_SAMPLE as usize];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            for c in 0..CHANNELS {
                let canonical = ((y * WIDTH + x) * CHANNELS + c) as usize;
                let target = stored_index(x, y, c, rep) * BYTES_PER_SAMPLE as usize;
                encode(
                    &mut bytes[target..target + 4],
                    samples[canonical],
                    rep.endian,
                );
            }
        }
    }
    bytes
}

pub fn write_table(dir: &Path, name: &str, samples: &[f32], rep: Representation) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, stored_bytes(samples, rep)).unwrap();
    path
}

/// 同名异内容：只改一个样点，原字节摘要与规范内容都变。
pub fn changed_samples() -> Vec<f32> {
    let mut samples = canonical_samples(1);
    let last = samples.len() - 1;
    samples[last] += 0.35;
    samples
}

/// 非对称坡度图：8-bit 读回能分辨错表、错轴、无效果与草稿/确认值。
pub fn ramp_png(w: u32, h: u32) -> Vec<u8> {
    ramp_png_seeded(w, h, 0)
}

/// 不同种子给出不同源摘要，批量夹具才能按源身份钉住不同引用。
pub fn ramp_png_seeded(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let mut image = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            image.put_pixel(
                x,
                y,
                image::Rgba([
                    ((x * 7 + 11 + seed * 3) % 251) as u8,
                    ((y * 11 + 23 + seed * 5) % 229) as u8,
                    ((x * 13 + y * 5 + 37 + seed * 7) % 241) as u8,
                    255,
                ]),
            );
        }
    }
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn encode_8bit(linear: f32) -> u8 {
    let x = linear.clamp(0.0, 1.0);
    let encoded = if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    ((encoded * 255.0 + 0.5).clamp(0.0, 255.0).floor()) as u8
}

/// 不经过被测链的逐像素参考：解码 sRGB → 按线性亮度选样点 → 只改 R/B → 再编码。
pub fn expected_rgba(source: &[u8], samples: &[f32], interpretation: u32) -> Vec<u8> {
    assert_eq!(samples.len(), (WIDTH * HEIGHT * CHANNELS) as usize);
    let row = interpretation - 1;
    let mut out = Vec::with_capacity(source.len());
    for px in source.as_chunks::<4>().0 {
        let lin = [
            srgb_decode(f32::from(px[0]) / 255.0),
            srgb_decode(f32::from(px[1]) / 255.0),
            srgb_decode(f32::from(px[2]) / 255.0),
        ];
        let y = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2];
        let index = (y.clamp(0.0, 1.0) * WIDTH as f32) as usize;
        let index = index.min(WIDTH as usize - 1);
        let gain_r = samples[((row * WIDTH + index as u32) * CHANNELS) as usize];
        let gain_b = samples[((row * WIDTH + index as u32) * CHANNELS + 1) as usize];
        out.extend_from_slice(&[
            encode_8bit(lin[0] * (1.0 + gain_r)),
            encode_8bit(lin[1]),
            encode_8bit(lin[2] * (1.0 + gain_b)),
            px[3],
        ]);
    }
    out
}

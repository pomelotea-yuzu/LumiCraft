//! 共享输出变换与编码（任务 4.3、4.4）。
//!
//! 一条链，两个动作：**先**把扩展线性工作图一次性变换到 8-bit sRGB（钳位只发生在这里），
//! **再**按格式编码。预览与导出共用同一个变换，JPEG 与 PNG 只在最后一步分叉——
//! 分叉发生在编码，不在调整算法（红线）。
//!
//! 写出的标签是硬要求，不是"顺手带上"：
//! - PNG：`sRGB` 块（渲染意图 = 相对色度）+ `gAMA`/`cHRM` 都不写，`iCCP` 不写，
//!   也不写 `eXIf` 方向——像素已经是 sRGB 且已转向，再留方向标签会被二次旋转；
//! - JPEG：APP2 `ICC_PROFILE` 装自撰的 sRGB profile，基线 4:4:4（不做色度二次采样），
//!   不写 APP1/EXIF、不写缩略图。

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lumicraft_core::work::{SAMPLES_PER_PIXEL, WorkingImage};

use crate::OutputColor;
use crate::error::{IoError, IoErrorCode, Stage};
use crate::icc::{display_p3_profile, encode_u8, srgb_profile};

/// 本切片固定的 JPEG 质量（选型 §6）。不做设置面板，值变了要评审并记进报告。
pub const JPEG_QUALITY: u8 = 92;
/// 本切片固定的 PNG zlib 等级。
pub const PNG_ZLIB_LEVEL: u8 = 6;

/// alpha 在输出时的处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlphaHandling {
    /// 保留 alpha（PNG）。
    Keep,
    /// 合成到**线性白**（JPEG：sRGB 没有 alpha 通道）。
    FlattenOnLinearWhite,
}

/// 8-bit sRGB 成品像素。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Srgb8 {
    pub width: u32,
    pub height: u32,
    /// 紧凑 RGBA，每像素 4 字节。
    pub rgba: Vec<u8>,
    /// 全部像素 alpha=255 ⇒ PNG 可以用无 alpha 的颜色类型。
    pub opaque: bool,
}

impl Srgb8 {
    #[must_use]
    pub fn rgb(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity((self.rgba.len() / 4) * 3);
        for px in self.rgba.chunks(SAMPLES_PER_PIXEL) {
            out.extend_from_slice(&px[..3]);
        }
        out
    }
}

/// 线性 alpha → 8-bit 码值：**不**经过 sRGB 传输曲线。
///
/// PNG 的 alpha 通道按规范就是线性强度，解码侧也没有对它做线性化，因此编码侧必须
/// 一一对应地线性量化。给它套颜色曲线会把 53.7% 不透明度写成 76%，半透明边缘直接偏白。
/// 编码政策版本随这条修正从 `1` 升到 `2`（`CODEC_POLICY_VERSION`）：不透明图在两者下
/// 逐位相同，只有半透明样本的成片会变。
#[must_use]
pub fn encode_alpha(linear: f32) -> u8 {
    let scaled = (linear.clamp(0.0, 1.0) * 255.0 + 0.5).floor();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        scaled.clamp(0.0, 255.0) as u8
    }
}

/// 唯一的钳位点：`[0,1]` 之外的扩展值在这里被夹住，之前任何阶段都不许夹。
///
/// 半透明像素合成到线性白时按 `c·a + 1·(1−a)` 计算——**在线性域**做，
/// 不能在编码后的码值上做，否则边缘会发灰。
#[must_use]
pub fn to_srgb8(image: &WorkingImage, alpha: AlphaHandling) -> Srgb8 {
    // 唯一的钳位点仍在 encode_u8；sRGB 目标直接把三个线性分量编码。
    encode_rgba8(image, alpha, |rgb| {
        [encode_u8(rgb[0]), encode_u8(rgb[1]), encode_u8(rgb[2])]
    })
}

/// 从扩展线性工作图生成 Display P3 的 8-bit 送显像素（V3-03/3.3）。
///
/// 走与 [`to_srgb8`] 完全相同的并行/限幅/alpha 路径，只把 RGB 目标换成线性 Display P3
/// （`sRGB → XYZ → P3`），再用 Display P3 的 sRGB 形状 TRC 编码。alpha 仍线性量化，
/// 不套颜色曲线。这是送显帧：本函数不写任何 ICC 标签，色彩空间由帧元数据携带。
#[must_use]
pub fn to_display_p3_8(image: &WorkingImage, alpha: AlphaHandling) -> Srgb8 {
    encode_rgba8(image, alpha, |rgb| {
        let p3 = crate::icc::linear_srgb_to_linear_p3(rgb);
        [encode_u8(p3[0]), encode_u8(p3[1]), encode_u8(p3[2])]
    })
}

/// V3-19：HDR 版本转 SDR 成片。先按亮度软肩把超白压入 SDR，再在目标线性空间
/// 收敛越界色，最后编码。普通 SDR 版本走 [`to_srgb8`]，逐字节不变。
///
/// 亮度软肩以工作图线性 `Y` 判定（与设计 §3 的 `K=0.75,H=1` 一致），
/// 三通道按 `Y′/Y` 同比例缩放，保持色度；目标通道范围内 `gamut_map` 消除负通道。
/// 白底/白水印由调用方在映射后的目标线性空间以参考白 1.0 单独合成（R3）。
#[must_use]
pub fn to_sdr8_from_hdr(image: &WorkingImage, alpha: AlphaHandling) -> Srgb8 {
    let mut mapped = image.clone();
    map_hdr_output(&mut mapped, HdrOutput::Sdr(crate::OutputColor::Srgb));
    to_srgb8(&mapped, alpha)
}

/// The output transform preserves the extended linear sRGB buffer representation.
/// It measures gamut limits in the actual destination primaries before compositing output white.
#[derive(Clone, Copy)]
pub enum HdrOutput {
    Sdr(crate::OutputColor),
    Pq,
    Edr(f32),
}

pub fn map_hdr_output(image: &mut WorkingImage, target: HdrOutput) {
    let width = image.width() as usize * 4;
    let stride = image.stride();
    for row in image.as_slice_mut().chunks_exact_mut(stride) {
        for pixel in row[..width].as_chunks_mut::<4>().0 {
            let rgb = [pixel[0], pixel[1], pixel[2]];
            let mapped = map_hdr_pixel(rgb, target);
            pixel[..3].copy_from_slice(&mapped);
        }
    }
}

fn map_hdr_pixel(rgb: [f32; 3], target: HdrOutput) -> [f32; 3] {
    use lumicraft_core::{
        edr_shoulder, gamut_map_at_luma, hdr_luma, pq_params, pq_shoulder, sdr_shoulder,
    };
    if rgb.iter().any(|value| !value.is_finite()) {
        return [0.0; 3];
    }
    let y = hdr_luma(&rgb);
    let (mapped, ceiling) = match target {
        HdrOutput::Sdr(_) => (sdr_shoulder(y), 1.0),
        HdrOutput::Pq => (pq_shoulder(y), pq_params().1),
        HdrOutput::Edr(headroom) => (edr_shoulder(y, headroom), headroom),
    };
    let scale = if y > 0.0 { mapped / y } else { 1.0 };
    let scaled = rgb.map(|value| value * scale);
    let destination = match target {
        HdrOutput::Sdr(crate::OutputColor::DisplayP3) => {
            crate::icc::linear_srgb_to_linear_p3(scaled)
        }
        HdrOutput::Pq => [
            0.627_404 * scaled[0] + 0.329_283 * scaled[1] + 0.043_313 * scaled[2],
            0.069_097 * scaled[0] + 0.919_540 * scaled[1] + 0.011_363 * scaled[2],
            0.016_391 * scaled[0] + 0.088_013 * scaled[1] + 0.895_596 * scaled[2],
        ],
        HdrOutput::Sdr(crate::OutputColor::Srgb) | HdrOutput::Edr(_) => {
            return gamut_map_at_luma(&scaled, mapped, ceiling);
        }
    };
    // A neutral is the same in both spaces. Derive the amount of chroma retained in the
    // destination and apply it to the original linear RGB, avoiding a second gamut matrix.
    let neutral = mapped.clamp(0.0, ceiling);
    let bounded = gamut_map_at_luma(&destination, neutral, ceiling);
    let axis = (0..3)
        .max_by(|&a, &b| {
            (destination[a] - neutral)
                .abs()
                .total_cmp(&(destination[b] - neutral).abs())
        })
        .expect("three components");
    let delta = destination[axis] - neutral;
    let chroma = if delta.abs() < 1e-6 {
        1.0
    } else {
        (bounded[axis] - neutral) / delta
    };
    scaled.map(|value| neutral + chroma * (value - neutral))
}

/// 参数化 RGB 转换的 8-bit RGBA 编码：限幅只发生在 `encode_rgb` 内。
///
/// `to_srgb8` 与 `to_display_p3_8` 共用这一份实现，保证两目标的并行、padding 跳过、
/// alpha 量化与透明标记逻辑逐字节一致（红线：预览与显示目标共用成像配方）。
fn encode_rgba8(
    image: &WorkingImage,
    alpha: AlphaHandling,
    encode_rgb: impl Fn([f32; 3]) -> [u8; 3] + Sync,
) -> Srgb8 {
    // 小图开线程反而不划算：低于约 20 万像素直接串行。
    const PARALLEL_MIN_SAMPLES: usize = 200_000;
    let width = image.width() as usize;
    let height = image.height() as usize;
    let row_samples = width * SAMPLES_PER_PIXEL;
    let total = row_samples * height;
    // 工作图行跨距按 64 B 对齐，可能宽于 width*4（例如适窗 853 px）。逐行只取有效
    // 样本，跳过 padding，保证输出恰为 width*height*4——否则帧长度校验会失败。
    let mut rgba = vec![0u8; total];
    let opaque = AtomicBool::new(true);
    let data = image.as_slice();
    let stride = image.stride();

    let rows_per_chunk = if total >= PARALLEL_MIN_SAMPLES {
        let threads = std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(height);
        height.div_ceil(threads.max(1)).max(1)
    } else {
        height
    };

    let encode_rows = |y0: usize, y1: usize, out: &mut [u8]| {
        for (y, chunk) in (y0..y1).zip(out.chunks_exact_mut(row_samples)) {
            let row = &data[y * stride..y * stride + row_samples];
            for (px, enc) in row
                .chunks(SAMPLES_PER_PIXEL)
                .zip(chunk.as_chunks_mut::<4>().0.iter_mut())
            {
                let enc = &mut enc[..];
                let a = px[3].clamp(0.0, 1.0);
                let flat = 1.0 - a;
                let (red, green, blue, out_alpha) = match alpha {
                    AlphaHandling::Keep if a == 0.0 => (0.0, 0.0, 0.0, 0.0),
                    AlphaHandling::Keep => (px[0], px[1], px[2], a),
                    AlphaHandling::FlattenOnLinearWhite => {
                        (px[0] * a + flat, px[1] * a + flat, px[2] * a + flat, 1.0)
                    }
                };
                let encoded = encode_rgb([red, green, blue]);
                enc[0] = encoded[0];
                enc[1] = encoded[1];
                enc[2] = encoded[2];
                // alpha 不跟着颜色走传输曲线：PNG 的 alpha 通道本来就是线性强度。
                enc[3] = encode_alpha(out_alpha);
                if enc[3] != 255 {
                    opaque.store(false, Ordering::Relaxed);
                }
            }
        }
    };

    if rows_per_chunk < height {
        std::thread::scope(|scope| {
            let mut rest = rgba.as_mut_slice();
            let mut y0 = 0usize;
            while y0 < height {
                let y1 = (y0 + rows_per_chunk).min(height);
                let bytes = (y1 - y0) * row_samples;
                let (chunk, tail) = rest.split_at_mut(bytes);
                rest = tail;
                scope.spawn(move || encode_rows(y0, y1, chunk));
                y0 = y1;
            }
        });
    } else {
        encode_rows(0, height, &mut rgba);
    }

    Srgb8 {
        width: image.width(),
        height: image.height(),
        rgba,
        opaque: opaque.load(Ordering::Relaxed),
    }
}

/// 16-bit RGBA 成品像素。16 位成片直接从高精度工作图量化，不借道 8 位（V3-18）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba16 {
    pub width: u32,
    pub height: u32,
    /// 紧凑 RGBA，每像素 4 个 u16（native 序，交给编码器转字节序）。
    pub rgba: Vec<u16>,
    /// 全部像素 alpha=65535。
    pub opaque: bool,
}

/// 从扩展线性工作图生成 16-bit RGBA 像素，按目标色域选择量化曲线。
///
/// `encode_rgb` 接收线性目标色域分量并返回三通道 16 位码值；alpha 独立线性量化，
/// 不套颜色曲线。alpha 处理与 [`encode_rgba8`] 逐项对应，保证 8/16 位同源。
fn encode_rgba16(
    image: &WorkingImage,
    alpha_handling: AlphaHandling,
    encode_rgb: impl Fn([f32; 3]) -> [u16; 3] + Sync,
) -> Rgba16 {
    let width = image.width() as usize;
    let height = image.height() as usize;
    let row_samples = width * SAMPLES_PER_PIXEL;
    let mut rgba = vec![0u16; row_samples * height];
    let opaque = AtomicBool::new(true);
    let data = image.as_slice();
    let stride = image.stride();
    for (y, chunk) in (0..height).zip(rgba.chunks_exact_mut(row_samples)) {
        let row = &data[y * stride..y * stride + row_samples];
        for (px, enc) in row
            .chunks(SAMPLES_PER_PIXEL)
            .zip(chunk.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = px[3].clamp(0.0, 1.0);
            let flat = 1.0 - a;
            let (red, green, blue, out_alpha) = match alpha_handling {
                AlphaHandling::Keep if a == 0.0 => (0.0, 0.0, 0.0, 0.0),
                AlphaHandling::Keep => (px[0], px[1], px[2], a),
                AlphaHandling::FlattenOnLinearWhite => {
                    (px[0] * a + flat, px[1] * a + flat, px[2] * a + flat, 1.0)
                }
            };
            let encoded = encode_rgb([red, green, blue]);
            enc[0] = encoded[0];
            enc[1] = encoded[1];
            enc[2] = encoded[2];
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let alpha_code = (out_alpha * 65535.0).round() as u16;
            enc[3] = alpha_code;
            if enc[3] != 65535 {
                opaque.store(false, Ordering::Relaxed);
            }
        }
    }
    Rgba16 {
        width: image.width(),
        height: image.height(),
        rgba,
        opaque: opaque.load(Ordering::Relaxed),
    }
}

/// 16-bit sRGB 成片像素（供 TIFF／PNG 16 位）。
#[must_use]
pub fn to_rgba16_srgb(image: &WorkingImage, alpha: AlphaHandling) -> Rgba16 {
    encode_rgba16(image, alpha, |rgb| {
        [
            crate::icc::encode_u16(rgb[0]),
            crate::icc::encode_u16(rgb[1]),
            crate::icc::encode_u16(rgb[2]),
        ]
    })
}

/// 16-bit Display P3 成片像素：从高精度工作结果直接转换，不借道 sRGB8。
#[must_use]
pub fn to_rgba16_p3(image: &WorkingImage, alpha: AlphaHandling) -> Rgba16 {
    encode_rgba16(image, alpha, |rgb| {
        let p3 = crate::icc::linear_srgb_to_linear_p3(rgb);
        [
            crate::icc::encode_u16(p3[0]),
            crate::icc::encode_u16(p3[1]),
            crate::icc::encode_u16(p3[2]),
        ]
    })
}

/// PNG 的固定设置，供测试与报告核对（选型 §6）。
#[must_use]
pub fn png_settings() -> Vec<(&'static str, String)> {
    vec![
        ("bit_depth", "8".into()),
        ("color_type", "6 (RGBA) 或 2 (RGB，全不透明时)".into()),
        ("compression", format!("zlib level {PNG_ZLIB_LEVEL}")),
        ("filter", "逐行最小字节和（None/Sub/Up/Avg/Paeth）".into()),
        ("interlace", "0".to_string()),
        ("sRGB chunk", "relative colorimetric (intent=1)".to_string()),
        ("iCCP / eXIf", "不写".to_string()),
    ]
}

/// JPEG 的固定设置，供测试与报告核对。
#[must_use]
pub fn jpeg_settings() -> Vec<(&'static str, String)> {
    vec![
        ("quality", JPEG_QUALITY.to_string()),
        ("subsampling", "4:4:4（不做色度二次采样）".into()),
        ("APP2 ICC_PROFILE", "自撰 sRGB profile".into()),
        ("APP1 / EXIF", "不写".into()),
        ("thumbnail", "不写".into()),
    ]
}

/// 编码 PNG。无损：独立重解码必须逐字节等于 [`Srgb8`] 的输入。
///
/// # Errors
///
/// 尺寸非法或压缩失败。
pub fn encode_png(pixels: &Srgb8) -> Result<Vec<u8>, IoError> {
    encode_png_with(pixels, OutputColor::Srgb, PNG_ZLIB_LEVEL)
}

/// 按目标色与压缩级别编码 8 位 PNG（V3-18）。
///
/// sRGB 沿用既有 `sRGB`/`gAMA`/`cHRM` 块；Display P3 写 `iCCP` 块（zlib 压缩的
/// profile）。`pixels` 的码值须已按 `color` 编码（P3 用 [`to_display_p3_8`]）。
/// 默认调用 [`encode_png`] 保持旧行为。
///
/// # Errors
///
/// 尺寸非法、压缩级别越界或压缩失败。
pub fn encode_png_with(
    pixels: &Srgb8,
    color: OutputColor,
    zlib_level: u8,
) -> Result<Vec<u8>, IoError> {
    if zlib_level > 9 {
        return Err(encode_failed("PNG 压缩级别越界"));
    }
    if pixels.width == 0 || pixels.height == 0 {
        return Err(IoError::with_note(
            Stage::Encode,
            IoErrorCode::EncodeFailed,
            "输出尺寸为 0",
        ));
    }
    let channels = if pixels.opaque { 3 } else { 4 };
    // PNG 的颜色类型编号不是通道数：2 = RGB，6 = RGBA
    let color_type = if pixels.opaque { 2 } else { 6 };
    let src = if pixels.opaque {
        pixels.rgb()
    } else {
        pixels.rgba.clone()
    };
    let bpp = channels;
    let row = usize::try_from(
        u64::from(pixels.width)
            * u64::try_from(channels).map_err(|_| encode_failed("通道数越界"))?,
    )
    .map_err(|_| encode_failed("行长度溢出"))?;
    let raw_len = row
        .checked_mul(usize::try_from(pixels.height).map_err(|_| encode_failed("高度溢出"))?)
        .ok_or_else(|| encode_failed("原始数据长度溢出"))?;
    if src.len() != raw_len {
        return Err(encode_failed("像素缓冲与尺寸不符"));
    }

    // 逐行挑"过滤后字节绝对值和"最小的一种，与 zlib 的固定等级一起构成可复现设置
    let mut filtered = Vec::with_capacity(raw_len + usize::try_from(pixels.height).unwrap_or(0));
    let mut prev = vec![0u8; row];
    for y in 0..pixels.height as usize {
        let line = &src[y * row..(y + 1) * row];
        let (filter, candidate) = filter_row(line, &prev, bpp);
        filtered.push(filter);
        filtered.extend_from_slice(&candidate);
        prev = line.to_vec();
    }

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(u32::from(zlib_level)));
    encoder
        .write_all(&filtered)
        .map_err(|_| encode_failed("zlib 写入失败"))?;
    let idat = encoder
        .finish()
        .map_err(|_| encode_failed("zlib 收尾失败"))?;

    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&pixels.width.to_be_bytes());
    ihdr.extend_from_slice(&pixels.height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(color_type);
    ihdr.push(0); // compression method
    ihdr.push(0); // filter method
    ihdr.push(0); // interlace: none
    write_chunk(&mut out, *b"IHDR", &ihdr);
    write_png_color(&mut out, color, zlib_level)?;
    write_chunk(&mut out, *b"IDAT", &idat);
    write_chunk(&mut out, *b"IEND", &[]);
    Ok(out)
}

fn write_png_color(writer: &mut impl Write, color: OutputColor, level: u8) -> Result<(), IoError> {
    if color == OutputColor::Srgb {
        for (kind, data) in [
            (*b"sRGB", &[1u8][..]),
            (*b"gAMA", &45_454u32.to_be_bytes()[..]),
            (*b"cHRM", &srgb_chrm()[..]),
        ] {
            write_chunk_to(writer, kind, data).map_err(|e| sink_io_error(&e))?;
        }
    } else {
        let mut compressed = ZlibEncoder::new(Vec::new(), Compression::new(u32::from(level)));
        compressed
            .write_all(&display_p3_profile())
            .map_err(|_| encode_failed("iCCP 压缩失败"))?;
        let mut iccp = b"Display P3\0\0".to_vec();
        iccp.extend(
            compressed
                .finish()
                .map_err(|_| encode_failed("iCCP 收尾失败"))?,
        );
        write_chunk_to(writer, *b"iCCP", &iccp).map_err(|e| sink_io_error(&e))?;
    }
    Ok(())
}

/// IDAT 分块大小：压缩流每积满一块就写成独立的 IDAT，不全量驻留。
const IDAT_CHUNK_BYTES: usize = 64 * 1024;
/// 流式 PNG 在 Encode 名下预留的缓冲量：IDAT 块 + zlib 内部窗口的保守估计。
pub const PNG_STREAM_BYTES: u64 = 256 * 1024;

/// PNG 的逐行写入器：IHDR/sRGB/gAMA/cHRM 后，行滤波与 zlib 流式 IDAT、IEND。
///
/// 生产 `Full` 导出用它把分带取出的行走同一量化器直接写进 `Staged` 暂存，
/// 不物化整幅 RGBA8、filtered 向量或整段 IDAT。
pub struct PngRowWriter<W: Write> {
    encoder: Option<ZlibEncoder<IdatSink<W>>>,
    width: u32,
    height: u32,
    channels: usize,
    bytes_per_pixel: usize,
    prev: Vec<u8>,
    written_rows: u32,
    /// 底层写盘失败的独立标记：zlib 的 `write` 错误既可能来自压缩器，也可能来自
    /// 我们自己的 sink。只在 sink 真的报错时把错误归到 `io.publish.*`，
    /// 否则真实 ENOSPC 会被当成 `io.encode.*`，批导因而拿不到原票重试。
    io_failed: Arc<AtomicBool>,
}

/// 压缩字节的落点：积满 `IDAT_CHUNK_BYTES` 就写一个 IDAT 块。
struct IdatSink<W: Write> {
    inner: W,
    buffer: Vec<u8>,
    io_failed: Arc<AtomicBool>,
}

impl<W: Write> IdatSink<W> {
    fn write_chunk(&mut self, kind: [u8; 4], data: &[u8]) -> std::io::Result<()> {
        let result = write_chunk_to(&mut self.inner, kind, data);
        if result.is_err() {
            self.io_failed.store(true, Ordering::Relaxed);
        }
        result
    }

    fn finish(mut self) -> std::io::Result<W> {
        if !self.buffer.is_empty() {
            let chunk = std::mem::take(&mut self.buffer);
            self.write_chunk(*b"IDAT", &chunk)?;
        }
        self.write_chunk(*b"IEND", &[])?;
        if let Err(error) = self.inner.flush() {
            self.io_failed.store(true, Ordering::Relaxed);
            return Err(error);
        }
        Ok(self.inner)
    }
}

impl<W: Write> Write for IdatSink<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buffer.extend_from_slice(data);
        while self.buffer.len() >= IDAT_CHUNK_BYTES {
            let chunk: Vec<u8> = self.buffer.drain(..IDAT_CHUNK_BYTES).collect();
            self.write_chunk(*b"IDAT", &chunk)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn write_chunk_to<W: Write>(out: &mut W, kind: [u8; 4], data: &[u8]) -> std::io::Result<()> {
    let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
    out.write_all(&len.to_be_bytes())?;
    let mut body = Vec::with_capacity(4 + data.len());
    body.extend_from_slice(&kind);
    body.extend_from_slice(data);
    out.write_all(&body)?;
    out.write_all(&crc32(&body).to_be_bytes())
}

impl<W: Write> PngRowWriter<W> {
    /// 写文件头并准备压缩流；`opaque` 决定 3（RGB）或 4（RGBA）通道。
    ///
    /// # Errors
    ///
    /// 尺寸为 0 或写头失败。
    pub fn new(writer: W, width: u32, height: u32, opaque: bool) -> Result<Self, IoError> {
        Self::new_with_exif(writer, width, height, opaque, None)
    }

    /// V3-10：带可选最小 EXIF（TIFF 字节）的构造器。eXIf 块写在 IHDR 之后、
    /// 颜色块之前；`None` 时字节与 [`Self::new`] 完全一致。
    ///
    /// # Errors
    ///
    /// 尺寸为 0 或写头失败。
    pub fn new_with_exif(
        writer: W,
        width: u32,
        height: u32,
        opaque: bool,
        exif_tiff: Option<&[u8]>,
    ) -> Result<Self, IoError> {
        Self::with_spec(
            writer,
            (width, height),
            opaque,
            (crate::ColorDepth::Eight, OutputColor::Srgb, PNG_ZLIB_LEVEL),
            exif_tiff,
        )
    }

    /// 写入按位深、目标色彩和压缩等级设定的流式 PNG。
    ///
    /// # Errors
    ///
    /// 规格非法或写头失败。
    pub fn with_spec(
        mut writer: W,
        (width, height): (u32, u32),
        opaque: bool,
        (depth, color, level): (crate::ColorDepth, OutputColor, u8),
        exif_tiff: Option<&[u8]>,
    ) -> Result<Self, IoError> {
        if width == 0 || height == 0 || level > 9 {
            return Err(encode_failed("PNG 尺寸或压缩级别无效"));
        }
        let channels = if opaque { 3 } else { 4 };
        let io_failed = Arc::new(AtomicBool::new(false));
        writer
            .write_all(b"\x89PNG\r\n\x1a\n")
            .map_err(|e| sink_io_error(&e))?;
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.push(depth.bits());
        ihdr.push(if opaque { 2 } else { 6 });
        ihdr.extend_from_slice(&[0, 0, 0]);
        write_chunk_to(&mut writer, *b"IHDR", &ihdr).map_err(|e| sink_io_error(&e))?;
        if let Some(tiff) = exif_tiff {
            write_chunk_to(&mut writer, *b"eXIf", tiff).map_err(|e| sink_io_error(&e))?;
        }
        write_png_color(&mut writer, color, level)?;
        let sink = IdatSink {
            inner: writer,
            buffer: Vec::with_capacity(IDAT_CHUNK_BYTES),
            io_failed: Arc::clone(&io_failed),
        };
        let encoder = ZlibEncoder::new(sink, Compression::new(u32::from(level)));
        let bytes_per_pixel = channels * usize::from(depth.bits() / 8);
        let row = usize::try_from(u64::from(width) * bytes_per_pixel as u64)
            .map_err(|_| encode_failed("行长度溢出"))?;
        Ok(Self {
            encoder: Some(encoder),
            width,
            height,
            channels,
            bytes_per_pixel,
            prev: vec![0u8; row],
            written_rows: 0,
            io_failed,
        })
    }

    #[must_use]
    pub const fn channels(&self) -> usize {
        self.channels
    }

    /// 写入一行紧凑像素（RGB 或 RGBA，按 `new` 的 `opaque`）。
    ///
    /// # Errors
    ///
    /// 行长度不符、行数超出或压缩流写失败。
    pub fn write_row(&mut self, row: &[u8]) -> Result<(), IoError> {
        let expected = usize::try_from(u64::from(self.width) * self.bytes_per_pixel as u64)
            .map_err(|_| encode_failed("行长度溢出"))?;
        if row.len() != expected {
            return Err(encode_failed("行长度与尺寸不符"));
        }
        if self.written_rows >= self.height {
            return Err(encode_failed("写入行数超出高度"));
        }
        let (filter, filtered) = filter_row(row, &self.prev, self.bytes_per_pixel);
        let encoder = self
            .encoder
            .as_mut()
            .ok_or_else(|| encode_failed("编码器已收尾"))?;
        encoder
            .write_all(&[filter])
            .and_then(|()| encoder.write_all(&filtered))
            .map_err(|e| {
                if self.io_failed.load(Ordering::Relaxed) {
                    sink_io_error(&e)
                } else {
                    encode_failed("zlib 写入失败")
                }
            })?;
        self.prev.copy_from_slice(row);
        self.written_rows += 1;
        Ok(())
    }

    /// 收尾：flush 压缩流、写剩余 IDAT 与 IEND，返回底层写入器。
    ///
    /// # Errors
    ///
    /// 行数不足或压缩／写块失败。
    pub fn finish(mut self) -> Result<W, IoError> {
        if self.written_rows != self.height {
            return Err(encode_failed("PNG 行数不足"));
        }
        let encoder = self
            .encoder
            .take()
            .ok_or_else(|| encode_failed("编码器已收尾"))?;
        let sink = encoder.finish().map_err(|e| {
            if self.io_failed.load(Ordering::Relaxed) {
                sink_io_error(&e)
            } else {
                encode_failed("zlib 收尾失败")
            }
        })?;
        sink.finish().map_err(|e| sink_io_error(&e))
    }
}

/// 写手返回的错误来自 `Staged` 的 sink：按写盘失败分类，保留稳定码供批导原票重试。
fn sink_io_error(error: &std::io::Error) -> IoError {
    crate::publish::classify(error, IoErrorCode::DiskWriteFailed)
}

fn srgb_chrm() -> [u8; 32] {
    // 白点 D65 (0.3127, 0.3290) 与三原色，全部乘 100000 后按标准大端写出
    let values: [u32; 8] = [
        31_270, 32_900, // 白
        64_000, 33_000, // 红
        30_000, 60_000, // 绿
        15_000, 6_000, // 蓝
    ];
    let mut out = [0u8; 32];
    for (i, v) in values.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "字节相减按模 256 回绕，正是 PNG 滤波的定义"
)]
/// 写一个 PNG 辅助块：长度 + 类型与数据 + CRC（CRC 覆盖类型与数据，不含长度）。
fn write_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = Vec::with_capacity(4 + data.len());
    body.extend_from_slice(&kind);
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

/// 逐行滤波。字节相减按模 256 回绕，正是 PNG 滤波的定义，因此这里刻意用 `wrapping_sub`。
fn apply_filter(filter: u8, line: &[u8], prev: &[u8], bpp: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    for (i, &cur) in line.iter().enumerate() {
        let left = i.checked_sub(bpp).map_or(0, |j| i32::from(line[j]));
        let up = i32::from(prev[i]);
        let up_left = i.checked_sub(bpp).map_or(0, |j| i32::from(prev[j]));
        let cur = i32::from(cur);
        let predictor = match filter {
            0 => 0,
            1 => left,
            2 => up,
            // PNG 定义：floor((left+up)/2)。两个入参都是字节量，相加不会溢出
            3 => left.midpoint(up),
            _ => paeth(left, up, up_left),
        };
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "模 256 取低字节就是滤波定义"
        )]
        out.push((cur - predictor) as u8);
    }
    out
}

/// 挑"过滤后字节绝对值和"最小的一行滤波（None/Sub/Up/Avg/Paeth），与编码器设置一致。
fn filter_row(line: &[u8], prev: &[u8], bpp: usize) -> (u8, Vec<u8>) {
    let mut best_cost = u64::MAX;
    let mut best_filter = 0u8;
    let mut best_line = Vec::new();
    for filter in 0u8..=4 {
        let candidate = apply_filter(filter, line, prev, bpp);
        let cost = candidate.iter().fold(0u64, |acc, byte| {
            // 距 0 与距 256 取较小者：这就是"逐行最小字节和"的判据
            let value = u64::from(*byte);
            acc + value.min(256 - value)
        });
        if cost < best_cost {
            best_cost = cost;
            best_filter = filter;
            best_line = candidate;
        }
    }
    (best_filter, best_line)
}

/// Paeth 预测子。三个入参都是字节量，用 i32 计算不会溢出也不会回绕。
fn paeth(left: i32, up: i32, up_left: i32) -> i32 {
    let p = left + up - up_left;
    let (near_left, near_up, near_corner) = ((p - left).abs(), (p - up).abs(), (p - up_left).abs());
    if near_left <= near_up && near_left <= near_corner {
        left
    } else if near_up <= near_corner {
        up
    } else {
        up_left
    }
}

/// IEEE CRC-32，PNG 块校验用。按位算，不建表：块数量有限，代码量比表更划算。
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// 编码 JPEG。质量与取样固定，APP2 里带自撰 sRGB profile。
///
/// # Errors
///
/// 尺寸非法或编码失败。
pub fn encode_jpeg(pixels: &Srgb8) -> Result<Vec<u8>, IoError> {
    encode_jpeg_rgb(pixels.width, pixels.height, &pixels.rgb())
}

/// 按目标色与质量编码 JPEG（V3-18）。
///
/// `pixels` 的码值必须已按 `color` 编码（P3 用 [`to_display_p3_8`] 生成）；本函数只按
/// 目标色写对应的 APP2 ICC profile，并按 `quality`（0..=100）调质量。默认调用
/// [`encode_jpeg`] 保持旧行为（sRGB、质量 [`JPEG_QUALITY`]）。
///
/// # Errors
///
/// 尺寸非法、缓冲长度不符或编码失败。
pub fn encode_jpeg_with(
    pixels: &Srgb8,
    color: OutputColor,
    quality: u8,
) -> Result<Vec<u8>, IoError> {
    encode_jpeg_rgb_with(pixels.width, pixels.height, &pixels.rgb(), color, quality)
}

/// 用已展平的紧凑 RGB8 直接编码 JPEG（生产导出按分带填这块缓冲，不再先建 RGBA8）。
///
/// # Errors
///
/// 尺寸非法、缓冲长度不符或编码失败。
pub fn encode_jpeg_rgb(width: u32, height: u32, buffer: &[u8]) -> Result<Vec<u8>, IoError> {
    encode_jpeg_rgb_with(width, height, buffer, OutputColor::Srgb, JPEG_QUALITY)
}

/// [`encode_jpeg_rgb`] 的目标色与质量参数化版本（V3-18）。
///
/// # Errors
///
/// 尺寸非法、缓冲长度不符、质量越界或编码失败。
pub fn encode_jpeg_rgb_with(
    width: u32,
    height: u32,
    buffer: &[u8],
    color: OutputColor,
    quality: u8,
) -> Result<Vec<u8>, IoError> {
    if quality > 100 {
        return Err(encode_failed("JPEG 质量越界"));
    }
    if width == 0 || height == 0 {
        return Err(IoError::with_note(
            Stage::Encode,
            IoErrorCode::EncodeFailed,
            "输出尺寸为 0",
        ));
    }
    let expected = usize::try_from(u64::from(width) * u64::from(height) * 3)
        .map_err(|_| encode_failed("RGB 缓冲长度溢出"))?;
    if buffer.len() != expected {
        return Err(encode_failed("RGB 缓冲与尺寸不符"));
    }
    let mut out = Vec::new();
    {
        // JPEG 没有 alpha：进来的必须已经是展平后的缓冲
        let rgb = image::RgbImage::from_raw(width, height, buffer.to_vec())
            .ok_or_else(|| encode_failed("RGB 缓冲与尺寸不符"))?;
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        encoder
            .encode_image(&rgb)
            .map_err(|_| encode_failed("JPEG 编码失败"))?;
    }
    if out.len() < 4 || out[0..2] != [0xFF, 0xD8] {
        return Err(encode_failed("编码器没有产出 SOI"));
    }
    let profile = match color {
        OutputColor::Srgb => srgb_profile(),
        OutputColor::DisplayP3 => display_p3_profile(),
    };
    let mut segment = Vec::with_capacity(profile.len() + 16);
    segment.extend_from_slice(b"ICC_PROFILE\0");
    segment.push(1); // 段序号
    segment.push(1); // 总段数（profile 远小于 65519，恒为单段）
    segment.extend_from_slice(&profile);
    let mut app2 = Vec::with_capacity(segment.len() + 4);
    app2.extend_from_slice(&[0xFF, 0xE2]);
    let body_len = segment.len() + 2;
    let Ok(len) = u16::try_from(body_len) else {
        return Err(encode_failed("ICC 段超出 JPEG 段长度上限"));
    };
    app2.extend_from_slice(&len.to_be_bytes());
    app2.extend_from_slice(&segment);
    // 插在第一个段（JFIF APP0）之后、量化表之前：这是 ICC 注册规范允许的位置
    let insert_at = first_segment_end(&out).ok_or_else(|| encode_failed("找不到段边界"))?;
    out.splice(insert_at..insert_at, app2);
    Ok(out)
}

fn first_segment_end(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 6 || bytes[2] != 0xFF {
        return None;
    }
    let len = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    4usize.checked_add(len)
}

fn encode_failed(note: &'static str) -> IoError {
    IoError::with_note(Stage::Encode, IoErrorCode::EncodeFailed, note)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss
    )]

    use super::*;
    use crate::declarations::{jpeg_declarations, png_declarations};

    fn working(px: [f32; 4], w: u32, h: u32) -> WorkingImage {
        let mut img = WorkingImage::zeros(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                img.set_pixel(x, y, px);
            }
        }
        img
    }

    /// 直接从已编码字节里取 PNG 块，验证"写了什么标签"而不是"我以为写了什么"。
    fn chunks(bytes: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut out = Vec::new();
        let mut off = 8usize;
        while off + 8 <= bytes.len() {
            let len =
                u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
                    as usize;
            let tag = bytes[off + 4..off + 8].to_vec();
            let data = bytes[off + 8..off + 8 + len].to_vec();
            out.push((tag, data));
            off += 12 + len;
        }
        out
    }

    #[test]
    fn clamping_happens_only_at_the_output_transform() {
        // V06：扩展值必须一路活到这里才被夹掉，之前任何阶段都不许夹
        let mut img = WorkingImage::zeros(2, 1).unwrap();
        img.set_pixel(0, 0, [-0.5, 0.0, 0.0, 1.0]);
        img.set_pixel(1, 0, [2.0, 1.0, -0.000_1, 1.0]);
        let out = to_srgb8(&img, AlphaHandling::Keep);
        assert_eq!(&out.rgba[0..4], &[0, 0, 0, 255]);
        assert_eq!(&out.rgba[4..8], &[255, 255, 0, 255]);
        assert!(out.opaque);
    }

    #[test]
    fn png_is_lossless_and_declares_srgb_without_a_direction_tag() {
        let img = working([0.25, 0.5, 0.75, 0.4], 8, 6);
        let pixels = to_srgb8(&img, AlphaHandling::Keep);
        assert!(!pixels.opaque, "带半透明时不能报成不透明");
        let bytes = encode_png(&pixels).unwrap();

        // 独立解码器重读
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!((decoded.width(), decoded.height()), (8, 6));
        for (i, got) in decoded.pixels().enumerate() {
            let want = &pixels.rgba[i * 4..i * 4 + 4];
            assert_eq!(got.0[..], want[..], "像素 {i} 不是无损往返");
        }

        let list = chunks(&bytes);
        let ihdr = &list.iter().find(|(t, _)| t == b"IHDR").unwrap().1;
        assert_eq!(ihdr[8], 8, "位深必须是 8");
        assert_eq!(ihdr[9], 6, "有 alpha 时颜色类型必须是 6 (RGBA)");
        assert_eq!(ihdr[10], 0, "压缩方法");
        assert_eq!(ihdr[11], 0, "滤波方法");
        assert_eq!(ihdr[12], 0, "不得交错");
        let srgb = list
            .iter()
            .find(|(t, _)| t == b"sRGB")
            .expect("必须写 sRGB 块");
        assert_eq!(srgb.1, vec![1], "渲染意图必须是相对色度 1");
        for forbidden in [b"iCCP".to_vec(), b"eXIf".to_vec(), b"iTXt".to_vec()] {
            assert!(
                !list.iter().any(|(t, _)| *t == forbidden),
                "不得写 {forbidden:?}：像素已是 sRGB 且已转向"
            );
        }
        // 自家分流器也要认这份声明
        let (_, verdict) = png_declarations(&list);
        assert!(
            matches!(verdict, crate::declarations::ColorDeclaration::Srgb),
            "自家分流器没把 sRGB 块认出来：{verdict:?}"
        );
    }

    #[test]
    fn streaming_png_writer_matches_in_memory_pixels_and_tags() {
        for alpha in [255u8, 137] {
            let mut img = WorkingImage::zeros(9, 5).unwrap();
            for y in 0..5 {
                for x in 0..9 {
                    let r = (x as f32) / 8.0;
                    let g = (y as f32) / 4.0;
                    img.set_pixel(x, y, [r, g, 0.5, f32::from(alpha) / 255.0]);
                }
            }
            let pixels = to_srgb8(&img, AlphaHandling::Keep);
            let mut out = Vec::new();
            {
                let mut writer = PngRowWriter::new(&mut out, 9, 5, pixels.opaque).unwrap();
                let row_len = 9 * writer.channels();
                let mut offset = 0usize;
                while offset < pixels.rgba.len() {
                    let (filtered, len) = if pixels.opaque {
                        let mut rgb = Vec::with_capacity(row_len);
                        for px in pixels.rgba[offset..offset + 36].chunks(4) {
                            rgb.extend_from_slice(&px[..3]);
                        }
                        (rgb, 27)
                    } else {
                        (pixels.rgba[offset..offset + 36].to_vec(), 36)
                    };
                    let _ = len;
                    writer.write_row(&filtered).unwrap();
                    offset += 36;
                }
                writer.finish().unwrap();
            }
            let decoded = image::load_from_memory(&out).unwrap().to_rgba8();
            for y in 0..5 {
                for x in 0..9 {
                    let got = decoded.get_pixel(x, y).0;
                    let want = &pixels.rgba[((y * 9 + x) * 4) as usize..][..4];
                    assert_eq!(got, [want[0], want[1], want[2], want[3]]);
                }
            }
            let tags: Vec<Vec<u8>> = chunks(&out).into_iter().map(|(tag, _)| tag).collect();
            assert!(tags.iter().any(|t| t == b"sRGB"));
            assert!(tags.iter().any(|t| t == b"gAMA"));
            assert!(tags.iter().any(|t| t == b"cHRM"));
            assert_eq!(tags.last().map(Vec::as_slice), Some(&b"IEND"[..]));
        }
    }

    /// 直接把真实 `ENOSPC` 交给底层 writer：不预先归类成 `publish`，
    /// 验证 `PngRowWriter` 自己能把写行／收尾失败翻译成可重试的稳定码。
    #[derive(Debug)]
    struct EnospcWriter {
        writes: usize,
        fail_on_write: Option<usize>,
        fail_on_iend: bool,
    }

    impl Write for EnospcWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.writes += 1;
            if self.fail_on_iend && buf.starts_with(b"IEND") {
                return Err(std::io::Error::from_raw_os_error(28));
            }
            if self.fail_on_write == Some(self.writes) {
                return Err(std::io::Error::from_raw_os_error(28));
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn png_row_write_enospc_is_publish_not_encode() {
        // 头块共 13 次 write（签名 1 + 四个块各 3）；第 14 次是首个 IDAT。
        let mut sink = EnospcWriter {
            writes: 0,
            fail_on_write: Some(14),
            fail_on_iend: false,
        };
        let mut png = PngRowWriter::new(&mut sink, 1024, 32, false).unwrap();
        let mut row = vec![0u8; 1024 * 4];
        let mut seed = 0x1234_5678u32;
        let error = loop {
            for byte in &mut row {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *byte = (seed >> 24) as u8;
            }
            if let Err(error) = png.write_row(&row) {
                break error;
            }
        };
        assert_eq!(error.stable_code(), "io.publish.disk_write_failed");
    }

    #[test]
    fn png_finish_enospc_is_publish_not_encode() {
        let mut sink = EnospcWriter {
            writes: 0,
            fail_on_write: None,
            fail_on_iend: true,
        };
        let mut png = PngRowWriter::new(&mut sink, 9, 5, false).unwrap();
        for _ in 0..5 {
            png.write_row(&[0u8; 36]).unwrap();
        }
        let error = png.finish().unwrap_err();
        assert_eq!(error.stable_code(), "io.publish.disk_write_failed");
    }

    #[test]
    fn opaque_png_drops_the_alpha_channel() {
        let img = working([0.1, 0.2, 0.3, 1.0], 4, 4);
        let pixels = to_srgb8(&img, AlphaHandling::Keep);
        let bytes = encode_png(&pixels).unwrap();
        let ihdr = chunks(&bytes)
            .into_iter()
            .find(|(t, _)| t == b"IHDR")
            .unwrap()
            .1;
        assert_eq!(ihdr[9], 2, "全不透明时应走颜色类型 2 (RGB)");
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_eq!(decoded.width(), 4);
    }

    #[test]
    fn jpeg_flattens_alpha_on_linear_white() {
        // 半透明纯黑：合成在线性域发生 ⇒ 0.5 → sRGB 码值 188（不是 128，也不是黑）
        let img = working([0.0, 0.0, 0.0, 0.5], 8, 8);
        let pixels = to_srgb8(&img, AlphaHandling::FlattenOnLinearWhite);
        assert!(pixels.opaque, "展平后必须全不透明");
        assert_eq!(&pixels.rgba[0..4], &[188, 188, 188, 255]);
        let bytes = encode_jpeg(&pixels).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgb8();
        for px in decoded.pixels() {
            // 平坦区有损门槛：每通道 ≤5 码值（V13）
            for c in 0..3 {
                assert!(
                    (i32::from(px.0[c]) - 188).abs() <= 5,
                    "平坦区偏差过大：{:?}",
                    px.0
                );
            }
        }
    }

    #[test]
    fn jpeg_is_444_with_app2_icc_and_no_exif() {
        let img = working([0.2, 0.6, 0.4, 1.0], 16, 16);
        let pixels = to_srgb8(&img, AlphaHandling::FlattenOnLinearWhite);
        let bytes = encode_jpeg(&pixels).unwrap();
        assert_eq!(&bytes[0..2], &[0xFF, 0xD8], "SOI");

        let mut sof = None;
        let mut app2 = None;
        let mut has_app1 = false;
        let mut off = 2usize;
        while off + 4 <= bytes.len() {
            assert_eq!(bytes[off], 0xFF, "段结构损坏");
            let marker = bytes[off + 1];
            let len = u16::from_be_bytes([bytes[off + 2], bytes[off + 3]]) as usize;
            let body = &bytes[off + 4..off + 2 + len];
            match marker {
                0xC0 | 0xC2 => sof = Some(body.to_vec()),
                0xE2 if body.starts_with(b"ICC_PROFILE\0") => app2 = Some(body.to_vec()),
                0xE1 => has_app1 = true,
                0xDA => break,
                _ => {}
            }
            off += 2 + len;
        }
        assert!(!has_app1, "不得写 EXIF/APP1：方向已由显影或规范化应用");
        let sof = sof.expect("找不到 SOF0");
        // SOF: 精度(1) 高(2) 宽(2) 分量数(1) 然后每分量 id + hv + tq
        assert_eq!(sof[5], 3, "基线 JPEG 应是三分量");
        for c in 0..3 {
            let hv = sof[6 + c * 3 + 1];
            assert_eq!(hv, 0x11, "分量 {c} 的取样因子不是 1x1");
        }
        let app2 = app2.expect("JPEG 必须带 APP2 ICC_PROFILE");
        assert_eq!(&app2[12..14], &[1, 1], "应为第 1 段、共 1 段");
        // "ICC_PROFILE\0" 占 12 字节，随后才是段序号与总段数
        let profile = &app2[14..];
        assert_eq!(&profile[16..20], b"RGB ");
        // 写出去的 profile 必须能被自家解析器收下，且等价于内置 sRGB
        let parsed = crate::icc::RgbProfile::parse(profile).expect("APP2 里的 profile 无效");
        // 断言的是"与内置 sRGB 等价"，不是三通道逐位相同：
        // s15Fixed16 只有 1/65536 的分辨率，矩阵行之间会留下 ~1e-5 的残差
        let want = crate::icc::srgb_eotf(128.0 / 255.0);
        for v in parsed.code8_to_linear_srgb([128, 128, 128]) {
            assert!(
                (f64::from(v) - f64::from(want)).abs() < 2e-4,
                "APP2 profile 与内置 sRGB 不等价：{v} vs {want}"
            );
        }
        let (_, verdict) = jpeg_declarations(&bytes);
        // 分流器把这份 APP2 ICC 认成"标准 sRGB 标记"（不是泛泛的"带 ICC"）——
        // 说明写出的 profile 与内置 sRGB 同源，导出件重开不会再被当成陌生配置空间
        assert!(
            matches!(verdict, crate::declarations::ColorDeclaration::Srgb),
            "自家分流器应把 APP2 ICC 认成 sRGB：{verdict:?}"
        );
    }

    #[test]
    fn zero_sized_output_is_refused_not_encoded() {
        let empty = Srgb8 {
            width: 0,
            height: 4,
            rgba: Vec::new(),
            opaque: true,
        };
        for e in [encode_png(&empty), encode_jpeg(&empty)] {
            let err = e.unwrap_err();
            assert_eq!(err.stage(), Stage::Encode);
            assert_eq!(err.code(), IoErrorCode::EncodeFailed);
        }
    }

    #[test]
    fn fixed_settings_are_exposed_for_the_report() {
        // 选型 §6 的固定值必须可被报告引用，而不是散落在实现里
        assert_eq!(JPEG_QUALITY, 92);
        assert_eq!(PNG_ZLIB_LEVEL, 6);
        let png: Vec<&str> = png_settings().iter().map(|(k, _)| *k).collect();
        for key in [
            "bit_depth",
            "color_type",
            "compression",
            "filter",
            "interlace",
        ] {
            assert!(png.contains(&key), "PNG 设置表缺少 {key}");
        }
        let jpeg = jpeg_settings();
        assert!(jpeg.iter().any(|(k, v)| *k == "quality" && v == "92"));
        assert!(jpeg.iter().any(|(k, _)| *k == "subsampling"));
    }

    #[test]
    fn crc32_matches_the_known_png_vector() {
        // 校验和写错的话整张 PNG 都会被解码器拒收，先用公开向量钉住实现
        assert_eq!(crc32(b"IEND"), 0xAE_42_60_82);
        assert_eq!(crc32(&[]), 0);
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod v303_tests {
    use super::*;

    /// V3-03/3.5：超白阶梯逐段核对——工作图保留扩展值，首个钳位在送显末端 `encode_u8`。
    /// 降曝光后两级重新可分辨，证明工作图没有提前截断（design「暂时超过普通白后压回」）。
    #[test]
    fn v303_superwhite_survives_until_output_and_recovers_after_exposure_down() {
        let steps = [0.5_f32, 1.0, 1.5, 2.0];
        let mut img = WorkingImage::zeros(steps.len() as u32, 1).unwrap();
        for (i, v) in steps.iter().enumerate() {
            img.set_pixel(i as u32, 0, [*v, *v, *v, 1.0]);
        }
        // 工作图阶段：四级原样保留，无提前截断
        assert_eq!(img.rgb_range(), (0.5, 2.0));

        // 送显（SDR）：1.5 与 2.0 都夹到 255，合并——这是 SDR 目标的预期限幅，不是损失点
        let before = to_srgb8(&img, AlphaHandling::Keep);
        let red_at = |out: &Srgb8, i: usize| out.rgba[i * 4];
        assert_eq!(red_at(&before, 2), 255);
        assert_eq!(red_at(&before, 3), 255);
        assert_eq!(
            red_at(&before, 2),
            red_at(&before, 3),
            "超白两级在 SDR 下合并"
        );

        // 线性降曝光到 ×0.4（约 -1.32 EV）：超白两级都回到 ≤1 的可显示范围并重新可分辨。
        // 若工作图早已截断到 1，这里两级都会是 1、无法分开——所以这是"没提前损失"的判据。
        img.apply_linear_gain(0.4);
        assert_eq!(img.rgb_range().1, 2.0 * 0.4, "增益不钳位");
        let after = to_srgb8(&img, AlphaHandling::Keep);
        assert!(
            red_at(&after, 2) < red_at(&after, 3),
            "降曝光后两级应重新可分辨: {:?}",
            (0..4).map(|i| red_at(&after, i)).collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
mod v303_p3_frame_tests {
    #![allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "测试像素来自有界小循环，必然落在 u8 内"
    )]

    use super::*;

    /// design 的判据：Display P3 目标下可辨的两个红阶，在 sRGB 送显变换后合并。
    /// 用 P3 profile 把码值解到线性工作图，再分别走 `to_srgb8` / `to_display_p3_8`。
    #[test]
    fn v303_two_reds_merge_in_srgb_frame_but_split_in_p3_frame() {
        let p3 = crate::icc::RgbProfile::display_p3();
        let a = p3.code8_to_linear_srgb([240, 0, 0]);
        let b = p3.code8_to_linear_srgb([255, 0, 0]);
        let mut img = WorkingImage::zeros(2, 1).unwrap();
        img.set_pixel(0, 0, [a[0], a[1], a[2], 1.0]);
        img.set_pixel(1, 0, [b[0], b[1], b[2], 1.0]);

        let srgb = to_srgb8(&img, AlphaHandling::Keep);
        let p3_frame = to_display_p3_8(&img, AlphaHandling::Keep);
        let red = |out: &Srgb8, i: usize| out.rgba[i * 4];

        // P3 帧应还原出两个不同的红码值（240 vs 255）
        assert!(
            red(&p3_frame, 0) < red(&p3_frame, 1),
            "P3 帧必须保留两红阶: {} vs {}",
            red(&p3_frame, 0),
            red(&p3_frame, 1)
        );
        assert!((i32::from(red(&p3_frame, 0)) - 240).abs() <= 1);
        assert_eq!(red(&p3_frame, 1), 255);
        // sRGB 帧下两者都限幅到满红，合并
        assert_eq!(red(&srgb, 0), 255);
        assert_eq!(red(&srgb, 1), 255);
    }

    #[test]
    fn v318_png_p3_writes_iccp_and_default_stays_srgb() {
        let px = Srgb8 {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
            opaque: true,
        };
        let srgb = encode_png(&px).unwrap();
        let p3 = encode_png_with(&px, OutputColor::DisplayP3, 6).unwrap();
        assert!(contains_chunk(&srgb, *b"sRGB"));
        assert!(!contains_chunk(&srgb, *b"iCCP"));
        assert!(contains_chunk(&p3, *b"iCCP"), "P3 应写 iCCP 块");
        assert!(!contains_chunk(&p3, *b"sRGB"), "P3 不应再写 sRGB 块");
        // 独立解码应成功。
        let img = image::load_from_memory_with_format(&p3, image::ImageFormat::Png).unwrap();
        assert_eq!((img.width(), img.height()), (2, 1));
    }

    #[test]
    fn v318_jpeg_quality_changes_bytes_and_p3_uses_p3_profile() {
        let px = Srgb8 {
            width: 4,
            height: 4,
            rgba: (0..16)
                .flat_map(|i| [(i * 15) as u8, (i * 7) as u8, 100, 255])
                .collect(),
            opaque: true,
        };
        let low = encode_jpeg_with(&px, OutputColor::Srgb, 30).unwrap();
        let high = encode_jpeg_with(&px, OutputColor::Srgb, 95).unwrap();
        assert_ne!(low, high, "质量应改变编码结果");
        assert!(low.len() < high.len(), "低质量成片应更小");
        let p3 = encode_jpeg_with(&px, OutputColor::DisplayP3, 90).unwrap();
        assert_ne!(p3, high);
        // 默认编码仍等于 sRGB + 默认质量。
        assert_eq!(
            encode_jpeg(&px).unwrap(),
            encode_jpeg_with(&px, OutputColor::Srgb, JPEG_QUALITY).unwrap()
        );
    }

    #[test]
    fn v318_encode_levels_out_of_range_rejected() {
        let px = Srgb8 {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
            opaque: true,
        };
        assert!(encode_png_with(&px, OutputColor::Srgb, 10).is_err());
        assert!(encode_jpeg_with(&px, OutputColor::Srgb, 101).is_err());
    }

    fn contains_chunk(bytes: &[u8], kind: [u8; 4]) -> bool {
        let mut off = 8usize;
        while off + 8 <= bytes.len() {
            let len =
                u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
                    as usize;
            if bytes[off + 4..off + 8] == kind {
                return true;
            }
            off += 12 + len;
        }
        false
    }
}

#[cfg(test)]
mod v319_hdr_sdr_output_tests {
    #![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

    use super::*;

    fn ramp() -> WorkingImage {
        let mut img = WorkingImage::zeros(4, 1).unwrap();
        let levels = [0.5f32, 1.0, 2.0, 4.0];
        for (x, &v) in levels.iter().enumerate() {
            img.set_pixel(x as u32, 0, [v, v, v, 1.0]);
        }
        img
    }

    fn red_at(p: &Srgb8, x: usize) -> u8 {
        p.rgba[x * 4]
    }

    #[test]
    fn hdr_to_sdr_compresses_superwhite_but_keeps_it_distinguishable() {
        let img = ramp();
        let out = to_sdr8_from_hdr(&img, AlphaHandling::Keep);
        // 普通亮度段与工作白按原有 sRGB 编码
        assert_eq!(
            red_at(&out, 0),
            red_at(&to_srgb8(&img, AlphaHandling::Keep), 0)
        );
        // 超白被压入 [0,1]，但仍单调递增可区分
        assert!(
            red_at(&out, 1) < 255,
            "工作白经肩部不应满白: {}",
            red_at(&out, 1)
        );
        assert!(red_at(&out, 2) > red_at(&out, 1));
        assert!(red_at(&out, 3) > red_at(&out, 2));
    }

    #[test]
    fn hdr_to_sdr_eliminates_negative_channels() {
        let mut img = WorkingImage::zeros(1, 1).unwrap();
        img.set_pixel(0, 0, [-0.3, 0.5, 0.8, 1.0]);
        let out = to_sdr8_from_hdr(&img, AlphaHandling::Keep);
        // 负通道被收敛到 0，不产生回绕的亮红
        assert!(out.rgba[0] < 16, "负通道应为近黑: {}", out.rgba[0]);
        assert!(out.rgba[1] > out.rgba[0]);
    }
}

//! 浏览用途的小图：只解码原片的小尺寸表示，不进入编辑或导出链路。
//!
//! 这里刻意不复用 `working_with_axes`：那是成像工作图，内存与语义都属于编辑会话；
//! 浏览小图只需要辨认原片，按有效 EXIF 方向校正一次即可，且不得触发 RAW 显影。

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::error::{IoError, IoErrorCode, Stage};
#[cfg(not(target_os = "macos"))]
use crate::probe::Container;
use crate::probe::probe;
use crate::verify::VerifiedBytes;

/// 浏览小图的最长边，与 C09 D5 的判据一致。
pub const THUMBNAIL_MAX_EDGE: u32 = 256;
/// FIX11：启动页最近工作封面的最长边（2 倍屏卡片宽度约 540 物理像素）。
pub const RECENT_THUMBNAIL_MAX_EDGE: u32 = 512;
/// 最近工作缩略图 JPEG 质量。
const RECENT_THUMBNAIL_JPEG_QUALITY: u8 = 85;
/// 小图解码前的输入长度上限：挡住异常大文件，不让浏览任务吃满内存。
const THUMBNAIL_MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;

/// V3-05/1.3：从已核对字节生成 PNG 小图。WebP/AVIF 走 Apple 位图适配层
/// （image crate 未启用这两种格式；且与正式读片共用同一份字节），其余沿用路径解码。
///
/// # Errors
///
/// 格式不支持、解码超出限制或编码失败时返回对应的 IO 稳定码。
pub fn thumbnail_png_from_verified(
    verified: &VerifiedBytes,
    path: &Path,
) -> Result<Vec<u8>, IoError> {
    let container = probe(verified.bytes()).container;
    #[cfg(target_os = "macos")]
    {
        let _ = path;
        // macOS 统一走 ImageIO 原生降采样：大图不必整幅解码；RAW 只取内嵌预览。
        thumbnail_bitmap_apple(verified, container.is_raw(), THUMBNAIL_MAX_EDGE)
    }
    #[cfg(not(target_os = "macos"))]
    {
        if container.is_raw()
            || matches!(
                container,
                Container::WebP | Container::Avif | Container::Heic
            )
        {
            return thumbnail_bitmap_apple(verified, container.is_raw(), THUMBNAIL_MAX_EDGE);
        }
        let _ = path;
        thumbnail_from_buf(verified.bytes())
    }
}

/// FIX11：最近工作卡片封面小图——最长边 512，JPEG 编码（比 PNG 更小、编码更快）。
/// macOS 上所有支持格式统一走 `ImageIO` 降采样（RAW 仍只用嵌入预览），避免整幅解码；
/// 其余格式与其他平台回退 `image` crate 解码缩小。
///
/// # Errors
///
/// 格式不支持、解码超出限制或编码失败时返回对应的 IO 稳定码。
#[cfg(target_os = "macos")]
pub fn recent_thumbnail_jpeg_from_verified(
    verified: &VerifiedBytes,
    _path: &Path,
) -> Result<Vec<u8>, IoError> {
    let container = probe(verified.bytes()).container;
    let (w, h, samples) = crate::heic_apple::AppleBitmapReader::browse_thumbnail_rgba16(
        verified.bytes(),
        RECENT_THUMBNAIL_MAX_EDGE,
        container.is_raw(),
    )?;
    let rgb = rgba16_to_rgb8(w, h, &samples)?;
    encode_thumbnail_jpeg(w, h, rgb)
}

/// 非 macOS 回退：`image` crate 有界解码后缩小再编码 JPEG。
///
/// # Errors
///
/// 格式不支持、解码超出限制或编码失败时返回对应的 IO 稳定码。
#[cfg(not(target_os = "macos"))]
pub fn recent_thumbnail_jpeg_from_verified(
    verified: &VerifiedBytes,
    _path: &Path,
) -> Result<Vec<u8>, IoError> {
    if probe(verified.bytes()).container.is_raw() {
        return Err(IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat));
    }
    let image = decode_bounded(verified.bytes())?;
    let small = image.thumbnail(RECENT_THUMBNAIL_MAX_EDGE, RECENT_THUMBNAIL_MAX_EDGE);
    let (w, h) = (small.width(), small.height());
    encode_thumbnail_jpeg(w, h, small.to_rgb8().into_raw())
}

/// WebP/AVIF/RAW 等浏览小图：`ImageIO` 生成有界缩略图 → RGBA16 → PNG。
#[cfg(target_os = "macos")]
fn thumbnail_bitmap_apple(
    verified: &VerifiedBytes,
    embedded_only: bool,
    max_edge: u32,
) -> Result<Vec<u8>, IoError> {
    use image::{ImageBuffer, Rgba};

    let (w, h, samples) = crate::heic_apple::AppleBitmapReader::browse_thumbnail_rgba16(
        verified.bytes(),
        max_edge,
        embedded_only,
    )?;
    let image: ImageBuffer<Rgba<u16>, Vec<u16>> = ImageBuffer::from_raw(w, h, samples)
        .ok_or_else(|| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
    let mut encoded = Cursor::new(Vec::new());
    image
        .write_to(&mut encoded, ImageFormat::Png)
        .map_err(|_| IoError::new(Stage::Encode, IoErrorCode::EncodeFailed))?;
    Ok(encoded.into_inner())
}

/// 非 macOS 不编译 Apple 适配层：明确报不支持，前端改用占位。
#[cfg(not(target_os = "macos"))]
fn thumbnail_bitmap_apple(
    _verified: &VerifiedBytes,
    _embedded_only: bool,
    _max_edge: u32,
) -> Result<Vec<u8>, IoError> {
    Err(IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat))
}

#[cfg(target_os = "macos")]
fn rgba16_to_rgb8(width: u32, height: u32, samples: &[u16]) -> Result<Vec<u8>, IoError> {
    let pixels = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
    if samples.len() != pixels.saturating_mul(4) {
        return Err(IoError::new(Stage::Decode, IoErrorCode::Corrupt));
    }
    let mut rgb = Vec::with_capacity(pixels.saturating_mul(3));
    for px in samples.as_chunks::<4>().0 {
        for &v in &px[0..3] {
            let code = u8::try_from((u32::from(v) + 128) / 257)
                .map_err(|_| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
            rgb.push(code);
        }
    }
    Ok(rgb)
}

fn encode_thumbnail_jpeg(width: u32, height: u32, rgb: Vec<u8>) -> Result<Vec<u8>, IoError> {
    let image = image::RgbImage::from_raw(width, height, rgb)
        .ok_or_else(|| IoError::new(Stage::Encode, IoErrorCode::EncodeFailed))?;
    let mut out = Vec::new();
    let mut encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, RECENT_THUMBNAIL_JPEG_QUALITY);
    encoder
        .encode_image(&image)
        .map_err(|_| IoError::new(Stage::Encode, IoErrorCode::EncodeFailed))?;
    Ok(out)
}

/// 从普通图原片生成 PNG 小图。RAW 在读入前就被拒，调用方改用文件名占位。
///
/// # Errors
///
/// 打不开、RAW、格式不支持、解码超出限制或编码失败时返回对应的 IO 稳定码。
pub fn thumbnail_png(path: &Path) -> Result<Vec<u8>, IoError> {
    let declared = File::open(path)
        .and_then(|f| f.metadata())
        .map_err(|_| IoError::new(Stage::Open, IoErrorCode::NotFound))?
        .len();
    if declared > THUMBNAIL_MAX_INPUT_BYTES {
        return Err(IoError::new(Stage::Decode, IoErrorCode::MemoryBudget));
    }
    let verified = crate::input::ReadOnlyInput::open(path, THUMBNAIL_MAX_INPUT_BYTES)?;
    thumbnail_from_buf(verified.bytes())
}

fn decode_bounded(bytes: &[u8]) -> Result<DynamicImage, IoError> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat))?
        .into_decoder()
        .map_err(|_| IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat))?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(64 * 1024 * 1024);
    decoder
        .set_limits(limits)
        .map_err(|_| IoError::new(Stage::Decode, IoErrorCode::MemoryBudget))?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|_| IoError::new(Stage::Decode, IoErrorCode::Corrupt))?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn thumbnail_from_buf(bytes: &[u8]) -> Result<Vec<u8>, IoError> {
    if probe(bytes).container.is_raw() {
        return Err(IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat));
    }
    let image = decode_bounded(bytes)?;
    let small = image.thumbnail(THUMBNAIL_MAX_EDGE, THUMBNAIL_MAX_EDGE);
    let mut encoded = Cursor::new(Vec::new());
    small
        .write_to(&mut encoded, ImageFormat::Png)
        .map_err(|_| IoError::new(Stage::Encode, IoErrorCode::EncodeFailed))?;
    Ok(encoded.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn ordinary_png_produces_a_bounded_thumbnail() {
        let dir = std::env::temp_dir().join(format!(
            "lumicraft-thumb-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wide.png");
        let big = image::DynamicImage::new_rgb8(600, 300);
        let mut bytes = Cursor::new(Vec::new());
        big.write_to(&mut bytes, ImageFormat::Png).unwrap();
        std::fs::write(&path, bytes.into_inner()).unwrap();
        let out = thumbnail_png(&path).unwrap();
        let decoded = image::load_from_memory(&out).unwrap();
        assert!(decoded.width() <= THUMBNAIL_MAX_EDGE);
        assert!(decoded.height() <= THUMBNAIL_MAX_EDGE);
        assert_eq!(decoded.width(), 256);
        assert_eq!(decoded.height(), 128);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recent_jpeg_thumbnail_is_bounded_and_jpeg() {
        let dir = std::env::temp_dir().join(format!(
            "lumicraft-recent-thumb-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wide.png");
        let big = image::DynamicImage::new_rgb8(900, 450);
        let mut bytes = Cursor::new(Vec::new());
        big.write_to(&mut bytes, ImageFormat::Png).unwrap();
        std::fs::write(&path, bytes.into_inner()).unwrap();
        let input =
            crate::input::ReadOnlyInput::open(&path, crate::DEFAULT_MAX_SOURCE_BYTES).unwrap();
        let verified = VerifiedBytes::establish(input);
        let out = recent_thumbnail_jpeg_from_verified(&verified, &path).unwrap();
        assert_eq!(&out[..2], &[0xFF, 0xD8], "最近工作缩略图应为 JPEG 输出");
        let decoded = image::load_from_memory(&out).unwrap();
        assert_eq!(decoded.width(), RECENT_THUMBNAIL_MAX_EDGE);
        assert_eq!(decoded.height(), RECENT_THUMBNAIL_MAX_EDGE / 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

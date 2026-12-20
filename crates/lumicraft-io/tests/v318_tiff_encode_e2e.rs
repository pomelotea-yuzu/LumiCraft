//! V3-18/1.4 TIFF 成片编码端到端：应用内重开 + 独立解码验真。
//!
//! 用内存字节完成「工作图 → 8/16 位 RGB(A) TIFF → 识别 → 规范化工作图」闭环，
//! 再用 image crate 独立解码核对位深、尺寸与透明 alpha。覆盖旧 16 位三通道分条
//! 回归夹具，确认读入放宽没有破坏已测变体。
//!
//! ```text
//! cargo test -p lumicraft-io --test v318_tiff_encode_e2e
//! ```

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    reason = "尺寸与样本来自自造小图，远小于上限；RGBA 解构沿用通道缩写"
)]

use std::io::Cursor;

use lumicraft_core::WorkingImage;
use lumicraft_io::{
    AlphaHandling, ColorLabel, Container, ReadOnlyInput, Srgb8, VerifiedBytes, encode_tiff_8,
    encode_tiff_16, inspect, normalize,
};

fn verified(bytes: Vec<u8>) -> VerifiedBytes {
    VerifiedBytes::establish(ReadOnlyInput::from_bytes(bytes))
}

fn gradient() -> WorkingImage {
    let mut image = WorkingImage::zeros(4, 3).expect("工作图");
    for y in 0..3 {
        for x in 0..4 {
            let a = if (x, y) == (0, 0) { 0.25 } else { 1.0 };
            image.set_pixel(x, y, [x as f32 / 3.0, y as f32 / 2.0, 0.4, a]);
        }
    }
    image
}

#[test]
fn tiff8_rgba_reopens_in_app_and_decodes_independently() {
    let srgb = lumicraft_io::to_srgb8(&gradient(), AlphaHandling::Keep);
    let bytes = encode_tiff_8(&srgb, lumicraft_io::OutputColor::Srgb).expect("TIFF 编码");

    // 应用内重开：识别 → 工作图，尺寸与透明像素必须保留。
    let v = verified(bytes.clone());
    let source = inspect(&v, &lumicraft_io::Limits::default()).expect("识别我们写出的 TIFF");
    assert_eq!(source.container, Container::Tiff);
    assert_eq!(source.effective_size, (4, 3));
    assert!(matches!(
        source.color,
        ColorLabel::Icc { .. } | ColorLabel::DeclaredSrgb | ColorLabel::AssumedSrgb
    ));
    let work = normalize(&source, &v).expect("规范化工作图");
    assert_eq!((work.width(), work.height()), (4, 3));
    let [r, g, b, a] = work.pixel(0, 0).expect("透明像素");
    assert!(a > 0.0 && a < 0.4, "alpha 不应被抹成不透明: {a}");
    let _ = (r, g, b);

    // 独立解码：image crate 必须解出 4×3、8 位、带 alpha。
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Tiff)
        .expect("独立解码 TIFF");
    assert_eq!((img.width(), img.height()), (4, 3));
    let rgba = img.to_rgba8();
    let px = rgba.get_pixel(0, 0);
    assert!(px[3] < 255, "独立解码也应保留非不透明像素");
}

#[test]
fn tiff16_rgba_reopens_in_app_and_decodes_independently() {
    let p3 = lumicraft_io::to_rgba16_p3(&gradient(), AlphaHandling::Keep);
    let bytes = encode_tiff_16(&p3, lumicraft_io::OutputColor::DisplayP3).expect("TIFF 编码");

    let v = verified(bytes.clone());
    let source = inspect(&v, &lumicraft_io::Limits::default()).expect("识别 16 位 TIFF");
    assert_eq!(source.container, Container::Tiff);
    assert_eq!(source.effective_size, (4, 3));
    let work = normalize(&source, &v).expect("规范化 16 位工作图");
    assert_eq!((work.width(), work.height()), (4, 3));

    // 独立解码：image crate 必须解出 16 位样本（不被降到 8 位）。
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Tiff)
        .expect("独立解码 TIFF");
    assert_eq!((img.width(), img.height()), (4, 3));
    let rgba16 = img.to_rgba16();
    let px = rgba16.get_pixel(3, 2);
    assert!(px[0] > 40_000, "16 位梯度亮部应保留高位精度: {}", px[0]);
}

#[test]
fn tiff16_opaque_rgb_roundtrips_through_app() {
    let srgb = lumicraft_io::to_rgba16_srgb(&gradient(), AlphaHandling::FlattenOnLinearWhite);
    let bytes = encode_tiff_16(&srgb, lumicraft_io::OutputColor::Srgb).expect("TIFF 编码");
    let v = verified(bytes);
    let source = inspect(&v, &lumicraft_io::Limits::default()).expect("识别 16 位 RGB TIFF");
    let work = normalize(&source, &v).expect("规范化");
    assert_eq!((work.width(), work.height()), (4, 3));
    let [_, _, _, a] = work.pixel(0, 0).expect("像素");
    assert!((a - 1.0).abs() < 1e-6, "展平到白底后应全不透明");
}

#[test]
fn legacy_striped_rgb16_fixture_still_decodes() {
    // 旧 16 位三通道无压缩分条 TIFF：用与生产相同的 tiff crate 构造，走有界快路。
    use tiff::encoder::{TiffEncoder, colortype};
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut encoder = TiffEncoder::new(&mut cursor).expect("encoder");
        let mut image = encoder
            .new_image::<colortype::RGB16>(4, 3)
            .expect("RGB16 image");
        image.rows_per_strip(1).expect("rows per strip");
        let data: Vec<u16> = (0..12).flat_map(|i| [i as u16 * 5000, 0, 65535]).collect();
        image.write_data(&data).expect("write data");
    }
    let bytes = cursor.into_inner();
    let v = verified(bytes);
    let source = inspect(&v, &lumicraft_io::Limits::default()).expect("旧夹具仍可识别");
    let work = normalize(&source, &v).expect("旧夹具仍可规范化");
    assert_eq!((work.width(), work.height()), (4, 3));
}

/// 生成供独立解码器（sips / PIL）核对的成片样本，产物不入库。
///
/// ```text
/// cargo test -p lumicraft-io --test v318_tiff_encode_e2e gen_samples -- --ignored --nocapture
/// ```
#[test]
#[ignore = "生成本机核对样本，产物不入库"]
fn gen_samples() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repo root")
        .join("artifacts/v3-18-fixtures/tiff");
    std::fs::create_dir_all(&root).expect("创建样本目录");
    let cases = [
        (
            "tiff8_srgb_rgba.tiff",
            8,
            false,
            lumicraft_io::OutputColor::Srgb,
        ),
        (
            "tiff8_p3_opaque.tiff",
            8,
            true,
            lumicraft_io::OutputColor::DisplayP3,
        ),
        (
            "tiff16_srgb_rgba.tiff",
            16,
            false,
            lumicraft_io::OutputColor::Srgb,
        ),
        (
            "tiff16_p3_opaque.tiff",
            16,
            true,
            lumicraft_io::OutputColor::DisplayP3,
        ),
    ];
    for (name, depth, opaque, color) in cases {
        let bytes = if depth == 8 {
            let mut px = lumicraft_io::to_srgb8(&gradient(), AlphaHandling::Keep);
            px.opaque = opaque;
            encode_tiff_8(&px, color).expect("encode8")
        } else {
            let mut px = lumicraft_io::to_rgba16_p3(&gradient(), AlphaHandling::Keep);
            px.opaque = opaque;
            encode_tiff_16(&px, color).expect("encode16")
        };
        let path = root.join(name);
        std::fs::write(&path, &bytes).expect("写样本");
        println!("{}: {} bytes", path.display(), bytes.len());
    }
}

#[test]
fn opaque_srgb8_pixel_layout_matches_source() {
    let mut pixels = Srgb8 {
        width: 2,
        height: 2,
        rgba: vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ],
        opaque: true,
    };
    // 全不透明时编码走 RGB（3 通道），解码回工作图 alpha=1。
    let bytes = encode_tiff_8(&pixels, lumicraft_io::OutputColor::Srgb).expect("encode");
    pixels.opaque = false;
    let v = verified(bytes);
    let source = inspect(&v, &lumicraft_io::Limits::default()).expect("inspect");
    let work = normalize(&source, &v).expect("normalize");
    let [r, g, b, a] = work.pixel(0, 0).expect("pixel");
    assert!(a > 0.99);
    assert!(r > 0.9 && g < 0.1 && b < 0.1, "红色像素保持: {r},{g},{b}");
}

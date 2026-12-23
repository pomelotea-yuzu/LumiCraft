//! V3-18/1.5+1.7 HEIC/AVIF 成片编码端到端：应用内重开 + 独立解码验真。
//!
//! 用内存字节走「工作图 → 带 ICC 的 `CGImage` → Image I/O 写入 → 平台读片适配器」闭环，
//! 核对容器签名、尺寸与可回读的 ICC 声明。独立验真用系统 sips（见 artifacts 内样本）。
//!
//! ```text
//! cargo test -p lumicraft-io --test v318_heic_avif_e2e
//! ```

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "测试像素来自有界小循环，远小于上限"
)]

use lumicraft_io::{
    AlphaHandling, AppleBitmapReader, AppleHeicReader, OutputColor, Srgb8, encode_heic_avif,
    to_srgb8,
};

fn gradient() -> lumicraft_core::WorkingImage {
    let mut image = lumicraft_core::WorkingImage::zeros(6, 4).expect("工作图");
    for y in 0..4 {
        for x in 0..6 {
            image.set_pixel(x, y, [x as f32 / 5.0, y as f32 / 3.0, 0.3, 1.0]);
        }
    }
    image
}

fn srgb_pixels() -> Srgb8 {
    to_srgb8(&gradient(), AlphaHandling::FlattenOnLinearWhite)
}

#[test]
fn heic_written_bytes_reopen_through_apple_reader() {
    let px = srgb_pixels();
    let bytes = encode_heic_avif(&px, OutputColor::Srgb, true).expect("写 HEIC");
    assert_eq!(&bytes[4..8], b"ftyp", "HEIC 容器签名");
    let reader = AppleHeicReader;
    let probe = reader
        .probe(&bytes, &lumicraft_io::Limits::default())
        .expect("HEIC 探测");
    assert_eq!(probe.native_size, (6, 4));
    let decoded = reader
        .decode(&bytes, &lumicraft_io::Limits::default())
        .expect("HEIC 解码");
    assert_eq!((decoded.width, decoded.height), (6, 4));
    assert!(decoded.icc.is_some(), "我们写出的 HEIC 应带回读得到的 ICC");
}

#[test]
fn avif_written_bytes_reopen_through_apple_bitmap_reader() {
    let px = srgb_pixels();
    let bytes = encode_heic_avif(&px, OutputColor::Srgb, false).expect("写 AVIF");
    assert_eq!(&bytes[4..8], b"ftyp", "AVIF 容器签名");
    let reader = AppleBitmapReader;
    let probe = reader
        .probe(&bytes, &lumicraft_io::Limits::default())
        .expect("AVIF 探测");
    assert_eq!(probe.native_size, (6, 4));
    let decoded = reader
        .decode(&bytes, &lumicraft_io::Limits::default())
        .expect("AVIF 解码");
    assert_eq!((decoded.width, decoded.height), (6, 4));
}

/// 生成供 sips 独立核对的样本，产物不入库。
///
/// ```text
/// cargo test -p lumicraft-io --test v318_heic_avif_e2e gen_samples -- --ignored --nocapture
/// ```
#[test]
#[ignore = "生成本机核对样本，产物不入库"]
fn gen_samples() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repo root")
        .join("artifacts/v3-18-fixtures/heic_avif");
    std::fs::create_dir_all(&root).expect("创建样本目录");
    let px = srgb_pixels();
    for (name, heic) in [("out.heic", true), ("out.avif", false)] {
        let bytes = encode_heic_avif(&px, OutputColor::Srgb, heic).expect("encode");
        let path = root.join(name);
        std::fs::write(&path, &bytes).expect("写样本");
        println!("{}: {} bytes", path.display(), bytes.len());
    }
}

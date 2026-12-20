//! V3-18/1.6 WebP 成片编码端到端：应用内重开 + ICCP 独立验真。
//!
//! 用内存字节走「工作图 → 带 ICCP 的 WebP → 内容识别 → 规范化工作图」闭环，
//! 并用 webp crate 独立解码核对 ICCP 声明与像素。
//!
//! ```text
//! cargo test -p lumicraft-io --test v318_webp_e2e
//! ```

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "测试像素来自有界小循环，远小于上限"
)]

use lumicraft_io::{
    AlphaHandling, Container, OutputColor, ReadOnlyInput, VerifiedBytes, encode_webp, inspect,
    normalize, to_srgb8,
};

fn gradient() -> lumicraft_core::WorkingImage {
    let mut image = lumicraft_core::WorkingImage::zeros(6, 4).expect("工作图");
    for y in 0..4 {
        for x in 0..6 {
            image.set_pixel(x, y, [x as f32 / 5.0, y as f32 / 3.0, 0.35, 1.0]);
        }
    }
    image
}

#[test]
fn webp_reopens_in_app_with_iccp_declaration() {
    let px = to_srgb8(&gradient(), AlphaHandling::FlattenOnLinearWhite);
    let bytes = encode_webp(&px, OutputColor::Srgb, 85).expect("写 WebP");
    let v = VerifiedBytes::establish(ReadOnlyInput::from_bytes(bytes.clone()));
    let source = inspect(&v, &lumicraft_io::Limits::default()).expect("识别我们写出的 WebP");
    assert_eq!(source.container, Container::WebP);
    assert_eq!(source.effective_size, (6, 4));
    // ICCP 块必须被应用识别为 ICC 声明，而不是"假定 sRGB"。
    let labeled = format!("{:?}", source.color);
    assert!(
        !labeled.contains("Assumed"),
        "ICCP 应被识别为明确声明: {labeled}"
    );
    let work = normalize(&source, &v).expect("规范化 WebP");
    assert_eq!((work.width(), work.height()), (6, 4));
}

#[test]
fn webp_iccp_decodes_independently() {
    let px = to_srgb8(&gradient(), AlphaHandling::FlattenOnLinearWhite);
    let bytes = encode_webp(&px, OutputColor::Srgb, 85).expect("写 WebP");
    // webp crate 独立解码：尺寸与像素可用；ICCP 块独立解析（非应用自身路径）。
    let decoded = webp::Decoder::new(&bytes).decode().expect("独立解码 WebP");
    assert_eq!((decoded.width(), decoded.height()), (6, 4));
    let mut off = 12usize;
    let mut icc_len = None;
    while off + 8 <= bytes.len() {
        let kind = &bytes[off..off + 4];
        let size = u32::from_le_bytes([
            bytes[off + 4],
            bytes[off + 5],
            bytes[off + 6],
            bytes[off + 7],
        ]) as usize;
        if kind == b"ICCP" {
            icc_len = Some(size);
        }
        off += 8 + size + size % 2;
    }
    assert!(icc_len.is_some_and(|n| n > 100), "独立解析应有完整 ICCP 块");
}

/// 生成供 sips / PIL 独立核对的样本，产物不入库。
#[test]
#[ignore = "生成本机核对样本，产物不入库"]
fn gen_samples() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repo root")
        .join("artifacts/v3-18-fixtures/webp");
    std::fs::create_dir_all(&root).expect("创建样本目录");
    let opaque = to_srgb8(&gradient(), AlphaHandling::FlattenOnLinearWhite);
    let bytes = encode_webp(&opaque, OutputColor::Srgb, 85).expect("encode");
    let path = root.join("out.webp");
    std::fs::write(&path, &bytes).expect("写样本");
    println!("{}: {} bytes", path.display(), bytes.len());
}

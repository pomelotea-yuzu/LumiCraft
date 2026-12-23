//! V3-05/1.3 静态 WebP/AVIF 真实读片端到端（本机生成样片，不入库）。
//!
//! 样片由 `fixtures/tools/gen_v3_05_formats.py` 生成到
//! `artifacts/v3-05-fixtures/formats/`。覆盖：内容分流、色彩标签、规范化工作图、
//! 透明边缘与非预乘 alpha、同一字节重开一致。
//!
//! ```text
//! cargo test -p lumicraft-io --test v305_formats_e2e -- --ignored --nocapture
//! ```

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "尺寸与样本来自已核对源，远小于上限"
)]

use lumicraft_io::{
    AlphaHandling, ColorLabel, Container, Limits, ReadOnlyInput, VerifiedBytes, inspect,
    normalize_with, probe, thumbnail_png_from_verified, to_srgb8,
};

fn repo_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn verified_at(rel: &str) -> VerifiedBytes {
    let path = repo_root().join(rel);
    let input = ReadOnlyInput::open(&path, lumicraft_io::DEFAULT_MAX_SOURCE_BYTES)
        .unwrap_or_else(|e| panic!("{rel} 读不出去（{e}）——先跑 gen_v3_05_formats.py"));
    VerifiedBytes::establish(input)
}

fn hashes(image: &lumicraft_core::WorkingImage) -> (u32, u32, u64) {
    use std::hash::{Hash, Hasher};
    let mut min_alpha = u32::MAX;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for y in 0..image.height() {
        for x in 0..image.width() {
            let [r, g, b, a] = image.pixel(x, y).expect("pixel");
            min_alpha = min_alpha.min((a * 255.0) as u32);
            [r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits()].hash(&mut hasher);
        }
    }
    (image.width(), image.height(), hasher.finish())
}

fn wcp(name: &str) -> String {
    format!("artifacts/v3-05-fixtures/formats/{name}")
}

#[test]
#[ignore = "需要本机生成样片（不入库）"]
fn webp_lossy_and_lossless_route_to_workspace() {
    for name in ["lossy.webp", "lossless.webp"] {
        let bytes = verified_at(&wcp(name));
        assert_eq!(
            probe(bytes.bytes()).container,
            Container::WebP,
            "{name} 内容分流"
        );
        let source = inspect(&bytes, &Limits::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(source.stored_size, (64, 48), "{name} 尺寸");
        // 无 ICC 声明的 WebP → 假定 sRGB（R4）
        assert!(
            matches!(source.color, ColorLabel::AssumedSrgb),
            "{name} 应标假定 sRGB，实际 {:?}",
            source.color
        );
        let work = normalize_with(&source, &bytes, &Limits::default())
            .unwrap_or_else(|e| panic!("{name} 规范化: {e}"));
        assert_eq!((work.width(), work.height()), (64, 48));
        let srgb = to_srgb8(&work, AlphaHandling::FlattenOnLinearWhite);
        assert_eq!((srgb.width, srgb.height), (64, 48), "{name} 成片尺寸");
    }
}

#[test]
#[ignore = "需要本机生成样片（不入库）"]
fn webp_alpha_edge_decodes_with_correct_alpha() {
    let bytes = verified_at(&wcp("alpha.webp"));
    let source = inspect(&bytes, &Limits::default()).unwrap();
    let work = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    // 左侧 8 列透明：alpha 应接近 0；右侧不透明：alpha 应为 1。
    let left = work.pixel(0, 0).unwrap();
    let right = work.pixel(60, 24).unwrap();
    assert!(left[3] < 0.02, "透明边缘 alpha 应近 0，实际 {}", left[3]);
    assert!(right[3] > 0.98, "不透明区 alpha 应近 1，实际 {}", right[3]);
    // 透明边缘不吞掉邻近不透明像素：分界列之后 alpha 保持 1。
    let after_edge = work.pixel(9, 0).unwrap();
    assert!(after_edge[3] > 0.98, "透明边缘之后应恢复不透明");
}

#[test]
#[ignore = "需要本机生成样片（不入库）"]
fn webp_and_avif_browse_thumbnails_are_bounded() {
    for name in ["lossy.webp", "alpha.webp", "sdr.avif"] {
        let bytes = verified_at(&wcp(name));
        let rel = wcp(name);
        let path = repo_root().join(&rel);
        let png = thumbnail_png_from_verified(&bytes, &path)
            .unwrap_or_else(|e| panic!("{name} 缩略图: {e}"));
        let decoded = image::load_from_memory(&png).expect("缩略图是可解码 PNG");
        assert!(
            decoded.width() <= 256 && decoded.height() <= 256,
            "{name} 缩略图有界，实际 {}x{}",
            decoded.width(),
            decoded.height()
        );
    }
}

#[test]
#[ignore = "需要本机生成样片（不入库）"]
fn avif_nclx_routes_and_reopens_identically() {
    let bytes = verified_at(&wcp("sdr.avif"));
    assert_eq!(
        probe(bytes.bytes()).container,
        Container::Avif,
        "AVIF 内容分流"
    );
    let source = inspect(&bytes, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(source.stored_size, (64, 48));
    // nclx（BT709/sRGB）由 ImageIO 解析为 sRGB ICC → 声明 sRGB
    assert!(
        matches!(
            source.color,
            ColorLabel::DeclaredSrgb | ColorLabel::Icc { .. }
        ),
        "AVIF 应按可核实声明解释，实际 {:?}",
        source.color
    );
    let a = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    // 同字节重开（新的 VerifiedBytes）必须逐位一致
    let bytes2 = verified_at(&wcp("sdr.avif"));
    let source2 = inspect(&bytes2, &Limits::default()).unwrap();
    let b = normalize_with(&source2, &bytes2, &Limits::default()).unwrap();
    assert_eq!(hashes(&a), hashes(&b), "AVIF 重开工作图逐位一致");
    let srgb = to_srgb8(&a, AlphaHandling::FlattenOnLinearWhite);
    assert_eq!((srgb.width, srgb.height), (64, 48));
}

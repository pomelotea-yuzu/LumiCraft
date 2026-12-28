//! FIX10 · 任务19：受管素材先探测尺寸再取预算再解码，坏文件提示不退化，持有期与释放对应。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::trivially_copy_pass_by_ref,
    reason = "受管素材预算与坏文件场景按顺序展开断言"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use lumicraft_service::budget::{BudgetConfig, ResourceBudget};
use lumicraft_service::compositing::CompositionAssetProvider;
use lumicraft_service::composition_asset::{
    LocalFileCompositionProvider, decode_managed_content_id,
};
use lumicraft_service::error::ServiceError;

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-fix10-asset-{tag}-{nanos}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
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

fn png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(body);
    out.extend_from_slice(&crc32(tag, body).to_be_bytes());
}

/// 只有合法头与空像素块、没有可解码像素的 PNG：探测尺寸成功，解码必然失败。
fn png_dimensions_only(width: u32, height: u32) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(&mut out, b"IDAT", &[]);
    png_chunk(&mut out, b"IEND", &[]);
    out
}

fn valid_png(width: u32, height: u32, seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
        Rgb([
            seed.wrapping_add(u8::try_from(x % 251).unwrap_or(0)),
            seed.wrapping_mul(3)
                .wrapping_add(u8::try_from(y % 241).unwrap_or(0)),
            seed.wrapping_mul(7),
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn provider(root: &Path, budget: &Arc<ResourceBudget>) -> LocalFileCompositionProvider {
    LocalFileCompositionProvider::new(root, Arc::clone(budget))
}

#[test]
fn oversize_dimensions_rejected_before_decode_and_budget() {
    let root = temp_dir("oversize");
    // 上限 4096×4096；4097×4096 只靠 IHDR 就应被拒，不进入解码也不占预算。
    let bytes = png_dimensions_only(4097, 4096);
    std::fs::write(root.join("huge.png"), &bytes).unwrap();
    let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
    let p = provider(&root, &budget);
    let err = p.load(1, "", "", "huge.png").unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.external.composition.asset_too_large"
    );
    assert_eq!(budget.snapshot().external, 0, "拒绝后不残留占用");

    // 导入同样先探测尺寸拒绝，不发布受管对象。
    let err = p.import_asset(&root.join("huge.png"), "huge").unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.external.composition.asset_too_large"
    );
    assert_eq!(budget.snapshot().external, 0);
    assert!(!root.join("composition-assets").exists());

    assert!(decode_managed_content_id(&bytes).is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn budget_refusal_precedes_decode_and_truncated_input_keeps_decode_error() {
    let root = temp_dir("order");
    let full = valid_png(64, 64, 7);
    assert!(full.len() > 64);
    // 截断在像素流中间：尺寸可探测，像素解码必失败。
    let truncated = full[..full.len() / 2].to_vec();
    std::fs::write(root.join("truncated.png"), &truncated).unwrap();

    // 大预算（默认）下先取得预算再解码，失败落在解码并归还全部租约。
    let ample = Arc::new(ResourceBudget::new(BudgetConfig::default()));
    let err = provider(&root, &ample)
        .load(1, "", "", "truncated.png")
        .unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.external.composition.asset_decode"
    );
    assert_eq!(ample.snapshot().external, 0);

    // 仅够读入压缩字节的预算：在解码前就被预算拒绝，而不是报解码失败。
    // 文件头约 57 字节，读租约 len+1 必须装得下；像素工作区/样点远超该预算。
    let tight = Arc::new(ResourceBudget::new(BudgetConfig {
        max_external_bytes: 128,
        ..BudgetConfig::default()
    }));
    let err = provider(&root, &tight)
        .load(1, "", "", "truncated.png")
        .unwrap_err();
    assert!(
        matches!(
            err,
            ServiceError::BudgetOverLimit(_) | ServiceError::Budget(_)
        ),
        "应在解码前因预算被拒，实际 {err:?}"
    );
    assert_eq!(tight.snapshot().external, 0, "预算拒绝不留占用");

    // 同预算下导入也拒绝且不产生对象。
    let err = provider(&root, &tight)
        .import_asset(&root.join("truncated.png"), "truncated")
        .unwrap_err();
    assert!(matches!(
        err,
        ServiceError::BudgetOverLimit(_) | ServiceError::Budget(_)
    ));
    assert!(!root.join("composition-assets").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn loaded_asset_holds_and_releases_external_budget() {
    let root = temp_dir("hold");
    std::fs::write(root.join("layer.png"), valid_png(4, 4, 21)).unwrap();
    let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
    let p = provider(&root, &budget);
    let asset = p.load(1, "", "", "layer.png").unwrap();
    let expected = 4 * 4 * 4 * 4;
    assert_eq!(
        budget.snapshot().external,
        expected,
        "解码完成仍持有样点租约，工作区与压缩字节已归还"
    );
    drop(asset);
    assert_eq!(budget.snapshot().external, 0, "素材释放即归还额度");

    // 导入完成后不保留样点占用；回读装配得到的素材持有到释放。
    let imported = p.import_asset(&root.join("layer.png"), "layer").unwrap();
    assert_eq!(budget.snapshot().external, 0);
    let loaded = p
        .load(1, &imported.content_id, "", &imported.locator)
        .unwrap();
    assert_eq!(budget.snapshot().external, expected);
    drop(loaded);
    assert_eq!(budget.snapshot().external, 0);
    std::fs::remove_dir_all(root).unwrap();
}

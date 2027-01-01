//! V4-21/任务3 · 资源目录的预览、核验与重连服务路径。
//!
//! 口径：核验只读不改；重连候选须与原身份一致才补回（同名错件拒绝并保留原引用，
//! 显式替换走既有导入入口另立新条目）；字体按本机探针如实标注。

#![allow(clippy::unwrap_used, clippy::cast_precision_loss)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_service::composition_asset::LocalFileCompositionProvider;
use lumicraft_service::{EditorService, LayoutAssetKind, LutQuery, WatermarkSaveRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v421-reconnect-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn new_service(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

fn cube_text(boost: f32) -> String {
    let mut out = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                use std::fmt::Write as _;
                let _ = writeln!(
                    &mut out,
                    "{:.6} {:.6} {:.6}",
                    (r as f32 * boost).min(1.0),
                    g as f32 * 0.5,
                    b as f32 * 0.5
                );
            }
        }
    }
    out
}

fn write_cube(root: &Path, name: &str, boost: f32) -> PathBuf {
    let path = root.join(name);
    fs::write(&path, cube_text(boost)).unwrap();
    path
}

fn png_bytes(width: u32, height: u32, seed: u8) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            seed.wrapping_add(u8::try_from(x).unwrap_or(255)),
            seed.wrapping_add(u8::try_from(y).unwrap_or(255)),
            seed,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn material_entry_id(page: &lumicraft_service::ResourceCatalogPage) -> String {
    if let Some(entry) = page.entries.iter().find(|entry| {
        entry.category == lumicraft_service::resource_library::ResourceCategory::Material
    }) {
        entry.id.clone()
    } else {
        panic!("目录缺少自有素材");
    }
}

fn managed_root(service: &EditorService) -> PathBuf {
    service
        .lut_library()
        .unwrap()
        .data_dir()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn preview_serves_images_and_info_by_category() {
    let root = dir("preview");
    let service = new_service(&root);
    // 预设 + 模板 + 素材 + 水印。
    let patch = lumicraft_service::style_catalog::builtin_patch("cool-clear.v1").unwrap();
    let preset = service
        .archive()
        .unwrap()
        .create_preset("清透", &patch)
        .unwrap();
    let document = lumicraft_core::LayoutDocument::blank(900, 1200);
    service
        .archive()
        .unwrap()
        .create_layout_asset(
            "tpl-preview-1",
            LayoutAssetKind::Template,
            "竖版画框",
            &document,
            "",
        )
        .unwrap();
    let provider = LocalFileCompositionProvider::new(
        &managed_root(&service),
        std::sync::Arc::new(lumicraft_service::budget::ResourceBudget::new(
            lumicraft_service::budget::BudgetConfig::default(),
        )),
    );
    let source = root.join("asset.png");
    fs::write(&source, png_bytes(64, 48, 7)).unwrap();
    let asset_ref = provider.import_asset(&source, "示例素材").unwrap();
    let watermark = service
        .resource_catalog_save_watermark(&WatermarkSaveRequest {
            name: "署名".to_string(),
            watermark_text: "(C) LC".to_string(),
            corner: "bottomRight".to_string(),
            relative_size_permille: 70,
            opacity: 178,
        })
        .unwrap();

    // 预设 / 内置 / 模板 / 素材 → 图像预览。
    for entry_id in [
        format!("preset:{}", preset.id),
        "builtin:mono-contrast.v1".to_string(),
        "template:tpl-preview-1".to_string(),
        format!(
            "material:{}",
            asset_ref.content_id.chars().take(24).collect::<String>()
        ),
    ] {
        let preview = service.resource_catalog_preview(&entry_id).unwrap();
        assert_eq!(preview.kind, "image", "{entry_id} 应有图像预览");
        assert!(preview.png_base64.as_deref().unwrap_or("").len() > 100);
    }
    // LUT / 水印 / 字体 → 信息卡。
    let cube = write_cube(&root, "look.cube", 0.4);
    let lut = service
        .lut_library()
        .unwrap()
        .import(&cube, "冷调")
        .unwrap();
    let lut_preview = service
        .resource_catalog_preview(&format!("lut:{}", lut.asset.asset_id))
        .unwrap();
    assert_eq!(lut_preview.kind, "info");
    assert!(
        lut_preview
            .info
            .as_ref()
            .unwrap()
            .iter()
            .any(|line| line.contains("规范表"))
    );
    let wm_preview = service
        .resource_catalog_preview(&format!("watermark:{}", watermark.watermark_id))
        .unwrap();
    assert!(
        wm_preview
            .info
            .as_ref()
            .unwrap()
            .iter()
            .any(|line| line.contains("(C) LC"))
    );
    let font_preview = service.resource_catalog_preview("font:Songti SC").unwrap();
    assert_eq!(font_preview.kind, "info");
}

#[test]
fn lut_reconnect_restores_same_identity_and_rejects_wrong_content() {
    let root = dir("lut");
    let service = new_service(&root);
    let same = write_cube(&root, "same.cube", 0.4);
    let lut = service
        .lut_library()
        .unwrap()
        .import(&same, "电影感")
        .unwrap();
    let entry_id = format!("lut:{}", lut.asset.asset_id);
    let digest = lut.asset.content_sha256.clone();

    // 模拟失联：删除受管对象。
    let object = service
        .lut_library()
        .unwrap()
        .data_dir()
        .join(&lut.asset.location);
    fs::remove_file(&object).unwrap();
    let page = service.resource_catalog("", false).unwrap();
    let entry = page
        .entries
        .iter()
        .find(|entry| entry.id == entry_id)
        .unwrap();
    assert_eq!(
        entry.availability,
        lumicraft_service::resource_library::Availability::Missing
    );
    let verify = service.resource_catalog_verify(&entry_id).unwrap();
    assert_eq!(verify.status, "missing");

    // 同名错件：内容不同 → 拒绝并保留原引用。
    let wrong = write_cube(&root, "wrong.cube", 0.9);
    let outcome = service
        .resource_catalog_reconnect(&entry_id, &wrong)
        .unwrap();
    assert_eq!(outcome.status, "mismatch");
    assert_eq!(outcome.content_id, digest, "原身份保留");
    let verify_after = service.resource_catalog_verify(&entry_id).unwrap();
    assert_eq!(verify_after.status, "missing", "错件不改变失联状态");

    // 同身份候选 → 补回；使用方（prepare_verified）继续按原摘要解析。
    let outcome = service
        .resource_catalog_reconnect(&entry_id, &same)
        .unwrap();
    assert_eq!(outcome.status, "reconnected");
    assert_eq!(outcome.content_id, digest);
    let list = service
        .lut_library()
        .unwrap()
        .list(&LutQuery::default())
        .unwrap();
    assert!(
        list.iter()
            .any(|row| row.asset_id == lut.asset.asset_id && row.available),
        "补回后对象可用"
    );
    let verify_ok = service.resource_catalog_verify(&entry_id).unwrap();
    assert_eq!(verify_ok.status, "ok");
    let page = service.resource_catalog("", false).unwrap();
    let entry = page
        .entries
        .iter()
        .find(|entry| entry.id == entry_id)
        .unwrap();
    assert_eq!(
        entry.availability,
        lumicraft_service::resource_library::Availability::Ready
    );
}

#[test]
fn material_reconnect_restores_file_and_mismatch_keeps_reference() {
    let root = dir("material");
    let service = new_service(&root);
    let budget = std::sync::Arc::new(lumicraft_service::budget::ResourceBudget::new(
        lumicraft_service::budget::BudgetConfig::default(),
    ));
    let provider = LocalFileCompositionProvider::new(&managed_root(&service), budget);
    let source = root.join("orig.png");
    fs::write(&source, png_bytes(48, 64, 3)).unwrap();
    let asset_ref = provider.import_asset(&source, "背景素材").unwrap();
    let prefix: String = asset_ref.content_id.chars().take(24).collect();
    let entry_id = format!("material:{prefix}");
    let object = managed_root(&service)
        .join("composition-assets")
        .join(format!("{prefix}.png"));
    assert!(object.is_file());

    // 失联 → verify missing。
    fs::remove_file(&object).unwrap();
    let verify = service.resource_catalog_verify(&entry_id).unwrap();
    assert_eq!(verify.status, "missing");

    // 同名错件：不同内容的 PNG → mismatch，不落盘。
    let wrong = root.join("wrong.png");
    fs::write(&wrong, png_bytes(48, 64, 200)).unwrap();
    let outcome = service
        .resource_catalog_reconnect(&entry_id, &wrong)
        .unwrap();
    assert_eq!(outcome.status, "mismatch");
    assert!(!object.exists(), "错件不得写入受管位置");

    // 同身份候选 → 补回受管位置；显式替换路径（既有导入）另立新条目。
    let outcome = service
        .resource_catalog_reconnect(&entry_id, &source)
        .unwrap();
    assert_eq!(outcome.status, "reconnected");
    assert!(object.is_file(), "补回受管对象");
    let verify = service.resource_catalog_verify(&entry_id).unwrap();
    assert_eq!(verify.status, "ok");
    // 预览可用。
    let preview = service.resource_catalog_preview(&entry_id).unwrap();
    assert_eq!(preview.kind, "image");

    // 显式替换：候选导入为新素材，产生新条目；旧引用（content_id）不受影响。
    let replaced = provider.import_asset(&wrong, "替换素材").unwrap();
    assert_ne!(replaced.content_id, asset_ref.content_id);
    let page = service.resource_catalog("", false).unwrap();
    assert_eq!(
        page.entries
            .iter()
            .filter(|entry| entry.category
                == lumicraft_service::resource_library::ResourceCategory::Material)
            .count(),
        2,
        "旧素材与新素材各自成条目"
    );
}

#[test]
fn font_verify_reports_system_ready_and_named_by_probe() {
    let root = dir("font");
    let service = new_service(&root);
    // 系统字体直接可用。
    let system = service.resource_catalog_verify("font:system").unwrap();
    assert_eq!(system.status, "ok");
    // 具名字体：探针可用时 ok/missing，不可用时 unverifiable——不冒充确定结论。
    let named = service.resource_catalog_verify("font:Songti SC").unwrap();
    assert!(matches!(
        named.status.as_str(),
        "ok" | "missing" | "unverifiable"
    ));
    // 重连（重新核实）返回同样的诚实结论。
    let outcome = service
        .resource_catalog_reconnect("font:Songti SC", Path::new("/nonexistent"))
        .unwrap();
    assert!(matches!(
        outcome.status.as_str(),
        "ok" | "missing" | "unverifiable"
    ));
}

#[test]
fn verify_rejects_broken_template_and_preset_reasons() {
    let root = dir("verify");
    let service = new_service(&root);
    // 缺失模板条目 → missing。
    let verify = service.resource_catalog_verify("template:none").unwrap();
    assert_eq!(verify.status, "missing");
    // 缺失素材条目 → missing。
    let verify = service
        .resource_catalog_verify("material:deadbeefdeadbeefdeadbeef")
        .unwrap();
    assert_eq!(verify.status, "missing");
    // 预设可用性沿用列表口径（内置风格始终可用）。
    let verify = service
        .resource_catalog_verify("builtin:soft-warm.v1")
        .unwrap();
    assert_eq!(verify.status, "ok");
    let _ = material_entry_id; // 保留 helper 引用
}

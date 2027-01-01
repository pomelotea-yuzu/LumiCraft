//! V4-21/任务2 · 个人资源目录服务路径：真实投影、元数据操作与旧档重开。
//!
//! 口径：目录只做投影与元数据——改名/收藏/隐藏不触碰内容身份；整理目录后
//! 已有预设、LUT 对象与模板仍按原身份解析。旧档库（无 V4-21 新表）重开后
//! 目录照常投影，消费方读取相同资源。

#![allow(clippy::unwrap_used, clippy::cast_precision_loss)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::TextContent;
use lumicraft_service::{
    EditorService, LayoutAssetKind, LutQuery, ResourceRenameRequest, WatermarkSaveRequest,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v421-catalog-{tag}-{}-{n}",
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

fn cube_path(root: &Path) -> PathBuf {
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                use std::fmt::Write as _;
                let _ = writeln!(
                    &mut text,
                    "{:.6} {:.6} {:.6}",
                    r as f32 * 0.5,
                    g as f32 * 0.5,
                    b as f32 * 0.5
                );
            }
        }
    }
    let path = root.join("look.cube");
    fs::write(&path, text).unwrap();
    path
}

fn text_document(font_family: &str) -> lumicraft_core::LayoutDocument {
    let mut document = lumicraft_core::LayoutDocument::blank(1200, 900);
    document.root.children.push(lumicraft_core::LayoutNode {
        node_id: lumicraft_core::ROOT_NODE_ID + 1,
        name: "标题".to_string(),
        kind: lumicraft_core::LayoutNodeKind::Text(TextContent {
            lines: vec!["山与湖".to_string()],
            font_family: font_family.to_string(),
            ..TextContent::default()
        }),
        transform: lumicraft_core::FrameTransform {
            x: 100,
            y: 60,
            width: 500,
            height: 80,
            ..lumicraft_core::FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    document
}

/// 建齐全部真实来源：预设、LUT、模板、素材文件、具名水印。
fn populate(service: &EditorService, root: &Path) -> (String, String, String, String) {
    // 预设：内置补丁存成个人预设。
    let patch = lumicraft_service::style_catalog::builtin_patch("soft-warm.v1").unwrap();
    let preset = service
        .archive()
        .unwrap()
        .create_preset("胶片暖调", &patch)
        .unwrap();
    // LUT：走正式导入。
    let lut = service
        .lut_library()
        .unwrap()
        .import(&cube_path(root), "电影感")
        .unwrap();
    // 模板：带 Songti SC 文字节点。
    let template_id = "tpl-catalog-1";
    service
        .archive()
        .unwrap()
        .create_layout_asset(
            template_id,
            LayoutAssetKind::Template,
            "发布画框",
            &text_document("Songti SC"),
            "",
        )
        .unwrap();
    // 自有素材：受管目录下的常规文件（文件名是 content id 前缀）。
    // 素材根是 workspace 的父目录（生产 attach 口径：data_dir = <data>/workspace）。
    let assets = root.join("data").join("composition-assets");
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join("aa11bb22cc33dd44ee11.png"), b"asset-bytes").unwrap();
    // 具名水印。
    let watermark = service
        .resource_catalog_save_watermark(&WatermarkSaveRequest {
            name: "工作室署名".to_string(),
            watermark_text: "(C) STUDIO".to_string(),
            corner: "bottomRight".to_string(),
            relative_size_permille: 70,
            opacity: 178,
        })
        .unwrap();
    (
        format!("preset:{}", preset.id),
        format!("lut:{}", lut.asset.asset_id),
        format!("template:{template_id}"),
        watermark.watermark_id,
    )
}

fn entry<'a>(
    page: &'a lumicraft_service::ResourceCatalogPage,
    id: &str,
) -> &'a lumicraft_service::ResourceCatalogEntry {
    page.entries
        .iter()
        .find(|entry| entry.id == id)
        .unwrap_or_else(|| panic!("目录缺少条目 {id}"))
}

use lumicraft_service::resource_library::{Availability, ResourceCategory};

#[test]
fn catalog_projects_real_resources_by_category() {
    let root = dir("project");
    let service = new_service(&root);
    let (preset_id, lut_id, template_id, watermark_id) = populate(&service, &root);

    let page = service.resource_catalog("", false).unwrap();
    let preset = entry(&page, &preset_id);
    assert_eq!(preset.display_name, "胶片暖调");
    assert_eq!(preset.category, ResourceCategory::Preset);
    assert_eq!(preset.availability, Availability::Ready);
    assert!(!preset.content_id.is_empty(), "预设内容身份是补丁指纹");

    let lut = entry(&page, &lut_id);
    assert_eq!(lut.display_name, "电影感");
    assert_eq!(lut.availability, Availability::Ready);

    let template = entry(&page, &template_id);
    assert_eq!(template.display_name, "发布画框");
    assert_eq!(template.summary, "修订 1");

    let watermark = entry(&page, &format!("watermark:{watermark_id}"));
    assert!(watermark.summary.contains("(C) STUDIO"));

    // 素材按受管文件投影；模板的 Songti SC 字体进字体引用（非 system 标未核验）。
    assert!(
        page.entries
            .iter()
            .any(|e| e.category == ResourceCategory::Material
                && e.content_id.starts_with("aa11bb22")),
        "自有素材应入目录"
    );
    let font = page
        .entries
        .iter()
        .find(|e| e.id == "font:Songti SC")
        .unwrap_or_else(|| panic!("模板字体应入目录"));
    assert_eq!(font.availability, Availability::Unverifiable);
    // 内置风格进目录且身份与风格选择器一致。
    assert!(page.entries.iter().any(|e| e.id == "builtin:soft-warm.v1"));
}

#[test]
fn metadata_ops_preserve_content_identity_and_consumers() {
    let root = dir("meta");
    let service = new_service(&root);
    let (preset_id, lut_id, template_id, _watermark) = populate(&service, &root);

    let before = service.resource_catalog("", false).unwrap();
    let patch_before = entry(&before, &preset_id).content_id.clone();
    let template_revision_before = entry(&before, &template_id).summary.clone();

    // 收藏与改名：目录元数据变化，内容身份不动。
    service
        .resource_catalog_set_favorite(&preset_id, true)
        .unwrap();
    service
        .resource_catalog_rename(&ResourceRenameRequest {
            entry_id: preset_id.clone(),
            display_name: "暖胶片".to_string(),
            expected_revision: 0,
        })
        .unwrap();
    let after = service.resource_catalog("", false).unwrap();
    let preset = entry(&after, &preset_id);
    assert!(preset.favorite);
    assert_eq!(preset.display_name, "暖胶片");
    assert_eq!(preset.content_id, patch_before, "预设内容身份不变");

    // 模板改名走模板元数据：修订 +1，身份与文档不变。
    let template_revision = template_revision_before
        .trim_start_matches("修订 ")
        .parse::<u64>()
        .unwrap();
    service
        .resource_catalog_rename(&ResourceRenameRequest {
            entry_id: template_id.clone(),
            display_name: "招牌画框".to_string(),
            expected_revision: template_revision,
        })
        .unwrap();
    let renamed = service.resource_catalog("", false).unwrap();
    let template = entry(&renamed, &template_id);
    assert_eq!(template.display_name, "招牌画框");
    assert_eq!(template.summary, format!("修订 {}", template_revision + 1));
    let record = service
        .archive()
        .unwrap()
        .load_layout_asset(template_id.trim_start_matches("template:"))
        .unwrap()
        .unwrap();
    assert!(
        record.document.root.children.iter().any(|node| matches!(
            &node.kind,
            lumicraft_core::LayoutNodeKind::Text(text) if text.font_family == "Songti SC"
        )),
        "模板文档原样保留"
    );

    // 隐藏 / 找回：只影响目录投影。
    service
        .resource_catalog_set_hidden(&preset_id, true)
        .unwrap();
    let hidden_page = service.resource_catalog("", false).unwrap();
    assert!(
        hidden_page.entries.iter().all(|e| e.id != preset_id),
        "隐藏条目不进可见列表"
    );
    assert!(
        hidden_page.hidden.iter().any(|e| e.id == preset_id),
        "隐藏条目进找回列表"
    );
    service
        .resource_catalog_set_hidden(&preset_id, false)
        .unwrap();
    let restored = service.resource_catalog("", false).unwrap();
    assert!(restored.entries.iter().any(|e| e.id == preset_id));

    // 消费方仍解析同一资源：预设补丁、LUT 对象、模板文档。
    let preset_row_id = preset_id.trim_start_matches("preset:").to_string();
    let loaded = service.load_preset(&preset_row_id).unwrap();
    assert_eq!(
        lumicraft_service::preset::patch_fingerprint(&loaded.patch),
        patch_before,
        "改名后预设补丁原样解析"
    );
    let lut_list = service
        .lut_library()
        .unwrap()
        .list(&LutQuery::default())
        .unwrap();
    assert!(
        lut_list
            .iter()
            .any(|row| format!("lut:{}", row.asset_id) == lut_id && row.available),
        "整理目录后 LUT 对象仍可用"
    );
}

#[test]
fn old_archive_reopen_keeps_catalog_and_consumers() {
    let root = dir("reopen");
    let service = new_service(&root);
    let (preset_id, lut_id, template_id, watermark_id) = populate(&service, &root);
    service
        .resource_catalog_set_favorite(&lut_id, true)
        .unwrap();
    service
        .resource_catalog_rename(&ResourceRenameRequest {
            entry_id: lut_id.clone(),
            display_name: "电影感 A".to_string(),
            expected_revision: 0,
        })
        .unwrap();
    let watermark_text = entry(
        &service.resource_catalog("", false).unwrap(),
        &format!("watermark:{watermark_id}"),
    )
    .content_id
    .clone();
    drop(service);

    // 正常重开：整理结果与资源原样读回。
    let reopened = new_service(&root);
    let page = reopened.resource_catalog("", false).unwrap();
    let lut = entry(&page, &lut_id);
    assert!(lut.favorite);
    assert_eq!(lut.display_name, "电影感 A");
    assert_eq!(lut.availability, Availability::Ready);
    let preset_row_id = preset_id.trim_start_matches("preset:").to_string();
    let loaded = reopened.load_preset(&preset_row_id).unwrap();
    assert_eq!(
        loaded.name, "胶片暖调",
        "预设原名不变（目录改名只进显示名）"
    );
    let template = entry(&page, &template_id);
    assert_eq!(template.display_name, "发布画框");
    let watermark = reopened
        .resource_catalog_watermarks()
        .unwrap()
        .into_iter()
        .find(|w| w.watermark_id == watermark_id)
        .unwrap();
    assert_eq!(
        watermark.content_id(),
        watermark_text,
        "具名水印内容身份稳定"
    );
    drop(reopened);

    // 模拟更旧的档库构建：删掉 V4-21 新表后重开，目录照常投影，消费方不受影响。
    let db = root
        .join("data")
        .join("workspace")
        .join("lumicraft.edits.sqlite3");
    assert!(db.exists(), "档库文件应在 workspace 下");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP TABLE IF EXISTS resource_hidden; DROP TABLE IF EXISTS watermark_resource;",
    )
    .unwrap();
    drop(conn);
    let legacy = new_service(&root);
    let page = legacy.resource_catalog("", false).unwrap();
    assert!(page.hidden.is_empty(), "旧档无隐藏记录");
    assert!(
        page.entries.iter().any(|e| e.id == lut_id),
        "旧档重开后 LUT 仍入目录"
    );
    assert!(page.entries.iter().any(|e| e.id == preset_id));
    assert!(page.entries.iter().any(|e| e.id == template_id));
    let lut_list = legacy
        .lut_library()
        .unwrap()
        .list(&LutQuery::default())
        .unwrap();
    assert!(
        lut_list.iter().any(|row| row.available),
        "旧档重开后 LUT 对象仍可用"
    );
}

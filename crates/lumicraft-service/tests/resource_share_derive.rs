//! V4-21/任务4-5 · 服务端分享派生与按预检身份发布。
//!
//! 场景：两份节点编号重合、分别含照片绑定与自动题签的模板，只授权其中一份署名
//! 与节点名。核对派生结构（照片清空、自动题签清值、未授权内容去除）、小图、
//! 分享名称、清理后素材引用（去原文件摘要、指向包内路径）、授权互不串扰，
//! 原模板可按原修订重开；发布覆盖同名目标、丢回执核对与失败清理。

#![allow(clippy::unwrap_used, clippy::cast_precision_loss)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    Caption, CaptionField, CaptionFieldValue, ExifFieldKind, FrameTransform, LayoutNode,
    LayoutNodeKind, PhotoBinding, ROOT_NODE_ID,
};
use lumicraft_service::budget::{BudgetConfig, ResourceBudget};
use lumicraft_service::composition_asset::LocalFileCompositionProvider;
use lumicraft_service::share_derive::{
    ShareAuthorization, ShareDeriveRequest, ShareManifestV2, SharePrepared,
};
use lumicraft_service::{EditorService, LayoutAssetKind};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v421-share-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fake_glyphs(dir: &Path) -> PathBuf {
    let path = dir.join("fake-glyphs.sh");
    std::fs::write(
        &path,
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\nelse\n  printf '%s' '{\"text\":\"caption\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{\"glyphs\":[{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}]}]}'\nfi\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn new_service(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service.set_coretext_binary(Some(fake_glyphs(root)));
    service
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

const PHOTO_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PHOTO_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[allow(
    clippy::unnecessary_wraps,
    reason = "模板文档的字段形状要求 Option；测试构造保持一致"
)]
fn binding(content_id: &str) -> Option<PhotoBinding> {
    Some(PhotoBinding {
        content_id: content_id.to_string(),
        variant_id: String::new(),
        revision: 2,
        crop_width: 800,
        crop_height: 600,
        input_interpretation: "srgb".to_string(),
        imaging_deps: String::new(),
    })
}

fn frame_node(node_id: u64, name: &str, photo: &str) -> LayoutNode {
    LayoutNode {
        node_id,
        name: name.to_string(),
        kind: LayoutNodeKind::Frame {
            framing: lumicraft_core::FrameFraming::default(),
            border: lumicraft_core::FrameBorder::default(),
            binding: binding(photo),
            mask: None,
        },
        transform: FrameTransform {
            x: 40,
            y: 40,
            width: 800,
            height: 600,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    }
}

fn caption_node(node_id: u64, name: &str, source_frame: u64) -> LayoutNode {
    LayoutNode {
        node_id,
        name: name.to_string(),
        kind: LayoutNodeKind::Caption(Caption {
            source_frame_id: source_frame,
            fields: vec![
                CaptionField {
                    kind: ExifFieldKind::Camera,
                    format: String::new(),
                    value: CaptionFieldValue::Auto,
                },
                CaptionField {
                    kind: ExifFieldKind::Lens,
                    format: String::new(),
                    value: CaptionFieldValue::Manual("私人镜头备注".to_string()),
                },
            ],
            style: lumicraft_core::CaptionStyle::default(),
            missing: lumicraft_core::CaptionMissingPolicy::default(),
        }),
        transform: FrameTransform {
            x: 40,
            y: 660,
            width: 700,
            height: 60,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    }
}

fn text_node(node_id: u64, name: &str, text: &str) -> LayoutNode {
    LayoutNode {
        node_id,
        name: name.to_string(),
        kind: LayoutNodeKind::Text(lumicraft_core::TextContent {
            lines: vec![text.to_string()],
            font_family: "system".to_string(),
            ..lumicraft_core::TextContent::default()
        }),
        transform: FrameTransform {
            x: 40,
            y: 10,
            width: 400,
            height: 40,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    }
}

fn badge_node(node_id: u64, name: &str, asset: lumicraft_core::CompositionAssetRef) -> LayoutNode {
    LayoutNode {
        node_id,
        name: name.to_string(),
        kind: LayoutNodeKind::Badge(lumicraft_core::BadgeContent { asset }),
        transform: FrameTransform {
            x: 900,
            y: 20,
            width: 96,
            height: 32,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    }
}

/// 建两份模板：节点号重合（2=框，3=题签/文字），A 含照片绑定与自动题签，
/// B 含文字与徽标识（署名）。返回 (asset 前缀, 模板 A 文档, 模板 B 文档)。
fn seed_templates(service: &EditorService, root: &Path) -> (String, u32) {
    let archive = service.archive().unwrap();
    // 模板 A：照片框 + 自动题签。
    let mut doc_a = lumicraft_core::LayoutDocument::blank(1200, 900);
    doc_a
        .root
        .children
        .push(frame_node(2, "署名画框 A", PHOTO_A));
    doc_a.root.children.push(caption_node(3, "题签 A", 2));
    archive
        .create_layout_asset("tpl-a", LayoutAssetKind::Template, "私人画框 A", &doc_a, "")
        .unwrap();
    // 模板 B：框 + 文字 + 徽标识（受管素材）。
    let badge_source = root.join("badge.png");
    fs::write(&badge_source, png_bytes(96, 32, 9)).unwrap();
    let provider = LocalFileCompositionProvider::new(
        root.join("data").join("workspace").parent().unwrap(),
        std::sync::Arc::new(ResourceBudget::new(BudgetConfig::default())),
    );
    let asset = provider.import_asset(&badge_source, "署名标识").unwrap();
    let mut doc_b = lumicraft_core::LayoutDocument::blank(1200, 900);
    doc_b
        .root
        .children
        .push(frame_node(2, "署名画框 B", PHOTO_B));
    doc_b
        .root
        .children
        .push(text_node(3, "标题文字 B", "私人文字 B"));
    doc_b
        .root
        .children
        .push(badge_node(4, "署名标识 B", asset.clone()));
    archive
        .create_layout_asset("tpl-b", LayoutAssetKind::Template, "私人画框 B", &doc_b, "")
        .unwrap();
    (asset.content_id.chars().take(24).collect(), asset.width)
}

fn find_node(document: &lumicraft_core::LayoutDocument, node_id: u64) -> &LayoutNode {
    fn walk(node: &LayoutNode, id: u64) -> Option<&LayoutNode> {
        if node.node_id == id {
            return Some(node);
        }
        node.children.iter().find_map(|child| walk(child, id))
    }
    walk(&document.root, node_id).unwrap_or_else(|| panic!("节点 {node_id} 缺失"))
}

#[test]
#[allow(clippy::too_many_lines, reason = "两份模板同号节点的授权隔离逐项核对")]
fn share_derive_separates_authorizations_and_cleans_private_content() {
    let root = dir("derive");
    let service = new_service(&root);
    let (asset_prefix, _width) = seed_templates(&service, &root);

    // 原模板修订读取（授权绑定确切修订）。
    let archive = service.archive().unwrap();
    let record_a = archive.load_layout_asset("tpl-a").unwrap().unwrap();
    let record_b = archive.load_layout_asset("tpl-b").unwrap().unwrap();
    assert_eq!(record_a.revision, 1);
    assert_eq!(record_b.revision, 1);

    // 授权：只给 B 署名（徽标 + 素材）与节点名；A 只授权题签手动覆盖。
    let request = ShareDeriveRequest {
        entries: vec!["template:tpl-a".to_string(), "template:tpl-b".to_string()],
        authorizations: vec![
            ShareAuthorization {
                entry_id: "template:tpl-a".to_string(),
                expected_revision: record_a.revision,
                keep_text_nodes: BTreeSet::new(),
                keep_node_names: BTreeSet::from([2]),
                keep_badge_nodes: BTreeSet::new(),
                keep_manual_overrides: BTreeSet::new(),
                keep_asset_ids: BTreeSet::new(),
            },
            ShareAuthorization {
                entry_id: "template:tpl-b".to_string(),
                expected_revision: record_b.revision,
                keep_text_nodes: BTreeSet::from([3]),
                keep_node_names: BTreeSet::new(),
                keep_badge_nodes: BTreeSet::from([4]),
                keep_manual_overrides: BTreeSet::new(),
                keep_asset_ids: BTreeSet::from([asset_prefix.clone()]),
            },
        ],
        share_names: std::collections::BTreeMap::from([
            ("template:tpl-a".to_string(), "画框分享 A".to_string()),
            ("template:tpl-b".to_string(), "画框分享 B".to_string()),
        ]),
    };
    let prepared: SharePrepared = service.share_derive(&request).unwrap();
    assert_eq!(prepared.manifest.rows.len(), 2);
    assert!(
        prepared
            .manifest
            .rows
            .iter()
            .all(|row| row.decision == "carry")
    );

    // 分享名可单独确认。
    let row_a = prepared
        .manifest
        .rows
        .iter()
        .find(|row| row.entry_id == "template:tpl-a")
        .unwrap();
    assert_eq!(row_a.share_name, "画框分享 A");

    // 模板 A：照片绑定清空、自动题签清值、手动覆盖去除、未授权内容照清单清理；
    // 授权的节点名（节点 2）保留。
    let derived_a = &prepared.manifest.templates[0];
    assert_eq!(derived_a.entry_id, "template:tpl-a");
    assert_eq!(derived_a.cleanup.emptied_frames, 1);
    assert_eq!(
        derived_a.cleanup.cleared_auto_fields, 2,
        "自动值与未授权手动覆盖都按清理计数"
    );
    let frame = find_node(&derived_a.document, 2);
    assert!(
        matches!(&frame.kind, LayoutNodeKind::Frame { binding: None, .. }),
        "照片绑定清空"
    );
    assert_eq!(frame.name, "署名画框 A", "授权节点名保留");
    let caption = find_node(&derived_a.document, 3);
    if let LayoutNodeKind::Caption(caption) = &caption.kind {
        // 模板不携带题签值：Auto 是取值模式（渲染时按绑定照片读取），
        // 未授权的手动覆盖被清回 Auto，包内没有任何拍摄参数值。
        assert!(
            caption.fields.iter().all(|field| matches!(
                field.value,
                CaptionFieldValue::Auto | CaptionFieldValue::Hidden
            )),
            "包内不携带题签值（自动模式或隐藏）"
        );
    } else {
        panic!("题签节点应保留结构");
    }

    // 模板 B：文字留用（授权）、未授权节点名换通用名（同号节点不受 A 授权影响）、
    // 徽标留用且素材载荷在场；派生引用清除原文件摘要并指向包内路径。
    let derived_b = &prepared.manifest.templates[1];
    assert!(
        matches!(
            find_node(&derived_b.document, 3).kind,
            LayoutNodeKind::Text(_)
        ),
        "授权文字留用"
    );
    let frame_b = find_node(&derived_b.document, 2);
    assert_ne!(frame_b.name, "署名画框 B", "未授权节点名换通用名");
    assert_eq!(frame_b.name, "画框 2");
    let badge = find_node(&derived_b.document, 4);
    let LayoutNodeKind::Badge(content) = &badge.kind else {
        panic!("授权徽标应保留");
    };
    assert_eq!(content.asset.byte_sha256, "", "原文件摘要清除");
    let expected_path = format!("resources/asset-{asset_prefix}.png");
    assert_eq!(content.asset.locator, expected_path, "引用指向包内路径");
    assert!(prepared.payload_bytes.contains_key(&expected_path));
    assert!(
        prepared
            .manifest
            .payloads
            .iter()
            .any(|payload| payload.path == expected_path && payload.kind == "asset")
    );
    // A 未授权素材 → A 无素材载荷；其徽标节点本就不存在。
    assert_eq!(derived_a.assets.len(), 0);
    // 字体：模板 B 的文字用 system → 无具名字体依赖。
    assert_eq!(prepared.manifest.dependencies, Vec::<String>::new());
    // 小图逐模板渲染。
    assert_eq!(prepared.thumbnails.len(), 2);
    // 两份模板同号节点：派生身份不同，授权互不串扰。
    assert_ne!(
        prepared.manifest.templates[0].derived_content_id,
        prepared.manifest.templates[1].derived_content_id
    );

    // 原模板可按原修订重开：文档与修订不变（派生不改原记录）。
    let reopened = archive.load_layout_asset("tpl-a").unwrap().unwrap();
    assert_eq!(reopened.revision, record_a.revision);
    assert!(
        matches!(
            &find_node(&reopened.document, 2).kind,
            LayoutNodeKind::Frame {
                binding: Some(_),
                ..
            }
        ),
        "原模板照片绑定保留"
    );
    let reopened_b = archive.load_layout_asset("tpl-b").unwrap().unwrap();
    assert!(
        matches!(
            &find_node(&reopened_b.document, 4).kind,
            LayoutNodeKind::Badge(_)
        ),
        "原模板徽标保留"
    );
    let _ = record_a;
    let _ = record_b;
    let _ = ROOT_NODE_ID;
}

#[test]
fn stale_authorization_is_rejected_and_missing_lut_is_rowed() {
    let root = dir("stale");
    let service = new_service(&root);
    let mut doc = lumicraft_core::LayoutDocument::blank(600, 400);
    doc.root.children.push(frame_node(2, "框", PHOTO_A));
    service
        .archive()
        .unwrap()
        .create_layout_asset("tpl-s", LayoutAssetKind::Template, "模板", &doc, "")
        .unwrap();
    // 授权修订过期 → 整笔退回。
    let stale = ShareDeriveRequest {
        entries: vec!["template:tpl-s".to_string()],
        authorizations: vec![ShareAuthorization {
            entry_id: "template:tpl-s".to_string(),
            expected_revision: 9,
            ..ShareAuthorization::default()
        }],
        share_names: std::collections::BTreeMap::new(),
    };
    let error = service.share_derive(&stale).err().unwrap();
    assert!(error.stable_code().contains("share.authorization_stale"));
    // 缺失条目按行标注（缺失 LUT 不阻断模板派生）。
    let request = ShareDeriveRequest {
        entries: vec!["lut:none".to_string()],
        authorizations: vec![],
        share_names: std::collections::BTreeMap::new(),
    };
    let prepared = service.share_derive(&request).unwrap();
    assert_eq!(prepared.manifest.rows.len(), 1);
    assert_eq!(prepared.manifest.rows[0].decision, "missing");
}

#[test]
fn publish_writes_package_and_result_check_rejects_damage() {
    let root = dir("publish");
    let service = new_service(&root);
    let (asset_prefix, _) = seed_templates(&service, &root);
    let request = ShareDeriveRequest {
        entries: vec!["template:tpl-b".to_string()],
        authorizations: vec![ShareAuthorization {
            entry_id: "template:tpl-b".to_string(),
            expected_revision: 1,
            keep_text_nodes: BTreeSet::from([3]),
            keep_node_names: BTreeSet::new(),
            keep_badge_nodes: BTreeSet::from([4]),
            keep_manual_overrides: BTreeSet::new(),
            keep_asset_ids: BTreeSet::from([asset_prefix.clone()]),
        }],
        share_names: std::collections::BTreeMap::new(),
    };
    let prepared = service.share_derive(&request).unwrap();
    let key = prepared.manifest.preview_key.clone();

    // 发布到全新目录：清单 + 载荷齐备。
    let dest = root.join("pack");
    let outcome = service.share_publish(&key, &dest).unwrap();
    assert_eq!(outcome.item_count, 1);
    assert!(dest.join("share.json").is_file());
    let manifest: ShareManifestV2 =
        serde_json::from_str(&fs::read_to_string(dest.join("share.json")).unwrap()).unwrap();
    assert_eq!(manifest.preview_key, key);
    for payload in &manifest.payloads {
        assert!(dest.join(&payload.path).is_file(), "载荷 {}", payload.path);
    }

    // 同名目标拒绝且不覆盖既有包。
    let again = service.share_publish(&key, &dest);
    assert!(
        again
            .err()
            .unwrap()
            .stable_code()
            .contains("share.target_exists")
    );
    assert!(dest.join("share.json").is_file(), "既有包不被触碰");

    // 丢回执核对：完好包通过；载荷损坏 → 未知（不冒充成功）。
    let checked = service.share_publish_result(&key, &dest).unwrap();
    assert_eq!(checked.preview_key, key);
    let payload_path = dest.join(&manifest.payloads[0].path);
    let original = fs::read(&payload_path).unwrap();
    fs::write(&payload_path, b"damaged").unwrap();
    let damaged = service.share_publish_result(&key, &dest).err().unwrap();
    assert!(damaged.stable_code().contains("share.publish_unknown"));
    fs::write(&payload_path, original).unwrap();
    let restored = service.share_publish_result(&key, &dest).unwrap();
    assert_eq!(restored.preview_key, key);

    // 预检过期（服务不保留该 key）→ 发布拒绝。
    let service2 = new_service(&root.join("data2"));
    let expired = service2.share_publish(&key, &root.join("pack2"));
    assert!(
        expired
            .err()
            .unwrap()
            .stable_code()
            .contains("share.prepared_missing")
    );
    assert!(!root.join("pack2").exists(), "过期发布不落盘");
}

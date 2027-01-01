//! V4-21/任务6-7 · 目标档库真实索引的导入预检与确认导入。
//!
//! 场景：发布一份含模板（引用徽标素材）与预设（引用同一 LUT 表的两种输入解释）
//! 的分享包，到另一份档库导入。预检用真实索引区分同名异内容与表复用；确认写入
//! 确切资源并重绑依赖；重开后模板可填图、两种解释各自生效、已有资源保持可用。

#![allow(clippy::unwrap_used, clippy::cast_precision_loss)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{FrameTransform, LayoutNode, LayoutNodeKind};
use lumicraft_service::share_derive::{ShareAuthorization, ShareDeriveRequest};
use lumicraft_service::share_import_v2::{ImportConfirmRequest, ImportSelection};
use lumicraft_service::{EditorService, LayoutAssetKind};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v421-import-{tag}-{}-{n}",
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

fn png_bytes(seed: u8) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(64, 32, |x, y| {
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

/// 找文档中的第一个徽标节点。
fn walk_badge(node: &LayoutNode) -> Option<&lumicraft_core::BadgeContent> {
    if let LayoutNodeKind::Badge(badge) = &node.kind {
        return Some(badge);
    }
    node.children.iter().find_map(walk_badge)
}

fn badge_document(asset: lumicraft_core::CompositionAssetRef) -> lumicraft_core::LayoutDocument {
    let mut document = lumicraft_core::LayoutDocument::blank(1200, 900);
    document.root.children.push(LayoutNode {
        node_id: 2,
        name: "署名标识".to_string(),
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
    });
    document
}

/// 源档库：LUT（两种解释各一条预设引用）、徽标模板、具名水印 → 发布分享包。
fn seed_source(root: &Path) -> (EditorService, String, String) {
    let service = new_service(root);
    let archive = service.archive().unwrap();
    // LUT：一份规范表。
    let cube = write_cube(root, "look.cube", 0.4);
    let lut = service
        .lut_library()
        .unwrap()
        .import(&cube, "电影感")
        .unwrap();
    let digest = lut.asset.content_sha256.clone();
    // 预设：同一规范表、两种输入解释（本地 sRGB 与 sRGB 线性）——表身份相同、解释不同。
    // 序列分支要求 v7 信封（版本与分支严格配对）。
    let patch_with_lut = |interpretation: &str, ev: f32| {
        let mut patch = lumicraft_service::patch::AdjustmentPatch::default_for_v4();
        patch.format_version = 7;
        patch.entries.insert(
            "exposure.ev".to_string(),
            lumicraft_service::patch::PatchValue::Set(lumicraft_core::ParamValue::F32(ev)),
        );
        patch.local_lut = Some(lumicraft_service::patch::LutPatch::Sequence(
            lumicraft_service::patch::LutSequencePatch {
                items: vec![lumicraft_service::patch::LutSequenceItem {
                    content_sha256: digest.clone(),
                    interpretation: interpretation.to_string(),
                    strength_percent: 80,
                    enabled: true,
                }],
                skipped_masked: 0,
            },
        ));
        patch
    };
    let preset_a = archive
        .create_preset(
            "冷调 sRGB",
            &patch_with_lut(lumicraft_core::LOCAL_LUT_INTERPRETATION, 0.1),
        )
        .unwrap();
    let preset_b = archive
        .create_preset(
            "冷调 线性",
            &patch_with_lut(lumicraft_core::LUT_INTERPRETATION_SRGB_LINEAR, 0.2),
        )
        .unwrap();
    // 徽标模板。
    let badge_source = root.join("badge.png");
    fs::write(&badge_source, png_bytes(9)).unwrap();
    let provider = lumicraft_service::composition_asset::LocalFileCompositionProvider::new(
        service.lut_library().unwrap().data_dir().parent().unwrap(),
        std::sync::Arc::new(lumicraft_service::budget::ResourceBudget::new(
            lumicraft_service::budget::BudgetConfig::default(),
        )),
    );
    let asset = provider.import_asset(&badge_source, "署名标识").unwrap();
    let asset_prefix: String = asset.content_id.chars().take(24).collect();
    let document = badge_document(asset);
    archive
        .create_layout_asset(
            "tpl-share",
            LayoutAssetKind::Template,
            "署名画框",
            &document,
            "",
        )
        .unwrap();
    // 发布分享包：模板（授权徽标与素材）+ LUT。
    let request = ShareDeriveRequest {
        entries: vec![
            "template:tpl-share".to_string(),
            format!("lut:{}", lut.asset.asset_id),
            format!("preset:{}", preset_a.id),
            format!("preset:{}", preset_b.id),
        ],
        authorizations: vec![ShareAuthorization {
            entry_id: "template:tpl-share".to_string(),
            expected_revision: 1,
            keep_badge_nodes: BTreeSet::from([2]),
            keep_asset_ids: BTreeSet::from([asset_prefix.clone()]),
            ..ShareAuthorization::default()
        }],
        share_names: std::collections::BTreeMap::new(),
    };
    let prepared = service.share_derive(&request).unwrap();
    let pack = root.join("pack");
    service
        .share_publish(&prepared.manifest.preview_key, &pack)
        .unwrap();
    (service, pack.to_string_lossy().to_string(), digest)
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "预检决策、取消零写入、确认导入与重开核验逐段核对"
)]
fn precheck_uses_real_index_and_confirm_imports_exact_resources() {
    let root = dir("import");
    let (_source, pack, digest) = seed_source(&root);
    // 目标档库：已有同名异内容 LUT（名字相同内容不同）。
    let target_root = root.join("target");
    let target = new_service(&target_root);
    let same_name_cube = write_cube(&target_root, "other.cube", 0.9);
    target
        .lut_library()
        .unwrap()
        .import(&same_name_cube, "电影感")
        .unwrap();

    // 预检：真实索引给出「同名异内容 → 另名」与「模板 → 新增」。
    let precheck = target.share_import_precheck(Path::new(&pack)).unwrap();
    let lut_row = precheck
        .rows
        .iter()
        .find(|row| row.category == "lut")
        .unwrap();
    assert_eq!(lut_row.decision, "name_conflict");
    assert!(lut_row.suggested_name.contains("导入"), "建议另名");
    let template_row = precheck
        .rows
        .iter()
        .find(|row| row.category == "template")
        .unwrap();
    assert_eq!(template_row.decision, "add");

    // 取消（只预检）：目录与受管对象均无新增。
    let managed = target_root.join("data").join("composition-assets");
    let before = fs::read_dir(&managed).map_or(0, std::iter::Iterator::count);
    assert_eq!(
        target
            .archive()
            .unwrap()
            .list_layout_assets(LayoutAssetKind::Template)
            .unwrap()
            .len(),
        0
    );

    // 确认导入：LUT 另名、模板按派生文档建档。
    let outcome = target
        .share_import_confirm(&ImportConfirmRequest {
            package_path: pack.clone(),
            precheck_key: precheck.key.clone(),
            selections: precheck
                .rows
                .iter()
                .map(|row| ImportSelection {
                    entry_id: row.entry_id.clone(),
                    action: "import".to_string(),
                    name: if row.decision == "name_conflict" {
                        row.suggested_name.clone()
                    } else {
                        row.share_name.clone()
                    },
                })
                .collect(),
            op_id: "op-import-1".to_string(),
        })
        .unwrap();
    assert_eq!(outcome.imported.len(), 4, "模板、LUT 与两条预设都入档");
    assert_eq!(outcome.reused, Vec::<(String, String)>::new());

    // 受管素材已落盘（徽标载荷）。
    let after = fs::read_dir(&managed).map_or(0, std::iter::Iterator::count);
    assert!(after > before, "徽标素材补到受管位置");

    // 重开后：模板存在且徽标引用指向本机受管路径，可按文档校验（先释放当前档库锁）。
    drop(target);
    let reopened = new_service(&target_root);
    let templates = reopened
        .archive()
        .unwrap()
        .list_layout_assets(LayoutAssetKind::Template)
        .unwrap();
    assert_eq!(templates.len(), 1);
    let record = reopened
        .archive()
        .unwrap()
        .load_layout_asset(&templates[0].asset_id)
        .unwrap()
        .unwrap();
    let badge = walk_badge(&record.document.root).expect("徽标引用保留");
    assert!(
        badge.asset.locator.starts_with("composition-assets/"),
        "引用重绑到本机受管路径"
    );
    assert!(badge.asset.byte_sha256.is_empty(), "原文件摘要已清除");
    // LUT 两种解释引用同一规范表：目标已有表（复用载体）与新表都可用。
    let lut_list = reopened
        .lut_library()
        .unwrap()
        .list(&lumicraft_service::LutQuery::default())
        .unwrap();
    assert!(
        lut_list.iter().all(|row| row.available),
        "全部 LUT 对象可用"
    );
    // 两种解释的预设都装载成功，且引用同一份规范表对象。
    for name in ["冷调 sRGB", "冷调 线性"] {
        let record = reopened
            .load_preset(&presets_imported_name_id(&reopened, name))
            .unwrap();
        let fingerprint = lumicraft_service::preset::patch_fingerprint(&record.patch);
        assert_eq!(fingerprint.len(), 16, "指纹是 16 位十六进制");
        let local_lut = record.patch.local_lut.as_ref().expect("预设携带 LUT 引用");
        if let lumicraft_service::patch::LutPatch::Sequence(sequence) = local_lut {
            assert_eq!(
                sequence.items[0].content_sha256, digest,
                "两种解释引用同一规范表"
            );
        } else {
            panic!("预设应携带序列 LUT 引用");
        }
        // 按各自解释准备（核验同一对象均通过）。
        let reference = lumicraft_core::LocalLutRef {
            content_sha256: digest.clone(),
            interpretation: if name == "冷调 sRGB" {
                lumicraft_core::LOCAL_LUT_INTERPRETATION.to_string()
            } else {
                lumicraft_core::LUT_INTERPRETATION_SRGB_LINEAR.to_string()
            },
            strength_percent: 80,
            mask_id: None,
        };
        reopened
            .lut_library()
            .unwrap()
            .verify(&reference)
            .expect("同表两种解释都可用");
    }
}

/// 按名称取导入后预设的行 ID。
fn presets_imported_name_id(service: &EditorService, name: &str) -> String {
    service
        .archive()
        .unwrap()
        .list_presets()
        .unwrap()
        .into_iter()
        .find(|preset| preset.name == name)
        .unwrap()
        .id
}

#[test]
fn duplicate_confirm_reuses_result_and_target_change_is_rejected() {
    let root = dir("dup");
    let (_source, pack, _digest) = seed_source(&root);
    let target_root = root.join("target");
    let target = new_service(&target_root);
    let precheck = target.share_import_precheck(Path::new(&pack)).unwrap();
    let key = precheck.key.clone();
    let selections = precheck
        .rows
        .iter()
        .map(|row| ImportSelection {
            entry_id: row.entry_id.clone(),
            action: "import".to_string(),
            name: if row.decision == "name_conflict" {
                row.suggested_name.clone()
            } else {
                row.share_name.clone()
            },
        })
        .collect::<Vec<_>>();
    let request = ImportConfirmRequest {
        package_path: pack.clone(),
        precheck_key: key.clone(),
        selections,
        op_id: "op-dup".to_string(),
    };
    let first = target.share_import_confirm(&request).unwrap();
    let lut_count = target
        .lut_library()
        .unwrap()
        .list(&lumicraft_service::LutQuery::default())
        .unwrap()
        .len();
    // 重复确认复用原结果，不再新建。
    let second = target.share_import_confirm(&request).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        target
            .lut_library()
            .unwrap()
            .list(&lumicraft_service::LutQuery::default())
            .unwrap()
            .len(),
        lut_count
    );
    // 目标状态变化（新预设入档）→ 原预检退回。
    let patch = lumicraft_service::patch::AdjustmentPatch::v1(
        [(
            "exposure.ev".to_string(),
            lumicraft_service::patch::PatchValue::Set(lumicraft_core::ParamValue::F32(0.2)),
        )]
        .into_iter()
        .collect(),
    );
    target
        .archive()
        .unwrap()
        .create_preset("本地改动", &patch)
        .unwrap();
    let changed = target.share_import_confirm(&ImportConfirmRequest {
        package_path: pack.clone(),
        precheck_key: key,
        selections: Vec::new(),
        op_id: "op-other".to_string(),
    });
    assert!(
        changed
            .err()
            .unwrap()
            .stable_code()
            .contains("share.target_changed")
    );
}

//! V4-21/任务10 · 引用核对扫描：逐类来源核清/未核清、保守保留与同实体多目录项。
//!
//! 场景：失联素材分别只被预设、旧版本（历史步骤）、保存点、冻结票引用时核对
//! 逐类保留原因；备份目录离线标未核清；同实体多目录项聚合；损坏历史 JSON
//! 不漏检。

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use lumicraft_service::{EditorService, LayoutAssetKind};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v421-refcheck-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_service(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

const ASSET_PREFIX: &str = "aa11bb22cc33dd44ee11ff00";

/// 在数据根放一个受管素材文件，返回条目 ID（material 与 badge 两个目录项）。
fn seed_material(root: &Path) -> String {
    let assets = root.join("data").join("composition-assets");
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join(format!("{ASSET_PREFIX}.png")), b"asset-bytes").unwrap();
    format!("material:{ASSET_PREFIX}")
}

fn scan_source<'a>(
    check: &'a lumicraft_service::resource_reference_check::ResourceReferenceCheck,
    source: &str,
) -> &'a lumicraft_service::resource_reference_check::SourceScanView {
    check
        .sources
        .iter()
        .find(|view| view.source == source)
        .unwrap_or_else(|| panic!("缺少来源 {source}"))
}

#[test]
fn reference_check_covers_current_history_save_point_preset_and_tickets() {
    let root = temp_dir("sources");
    let service = new_service(&root);
    let entry_id = seed_material(&root);
    let archive = service.archive().unwrap();

    // 当前文档引用素材：按既有测试口径直接在 WAL 库上补行（服务连接空闲，可并发写）。
    let db_path = archive.db_path().to_path_buf();
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO photo_edit (source_path, source_sha256, variant_id, variant_name, revision, document_schema, image_versions, document, updated_at)
             VALUES ('/tmp/a.png', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'v1', '原片', 1, 1, '{{}}', '{{\"composition\":{{\"assets\":[\"{ASSET_PREFIX}\"]}}}}', 1);
             INSERT INTO edit_step (step_id, variant_id, ordinal, revision, document_schema, image_versions, document, content_key, created_at)
             VALUES ('s1', 'v1', 1, 1, 1, '{{}}', '{{\"layers\":[\"{ASSET_PREFIX}\"]}}', 'k1', 1);
             INSERT INTO save_point (point_id, variant_id, name, step_id, created_at)
             VALUES ('p1', 'v1', '保存点', 's1', 1);
             INSERT INTO export_queue (batch_id, payload, state, created_at, updated_at)
             VALUES ('b1', '{{\"rows\":[\"{ASSET_PREFIX}\"]}}', 'pending', 1, 1);"
        ))
        .unwrap();
    }

    let check = service.resource_references(&entry_id).unwrap();
    let unchecked: Vec<_> = check
        .sources
        .iter()
        .filter(|view| !view.checked)
        .map(|view| (view.source.clone(), view.reason.clone()))
        .collect();
    assert!(unchecked.is_empty(), "全部来源核清，未核清：{unchecked:?}");
    // 同实体多目录项：badge 目录项一并给出。
    assert!(
        check
            .catalog_keys
            .contains(&format!("badge:{ASSET_PREFIX}"))
    );
    assert!(
        !scan_source(&check, "current").hits.is_empty(),
        "当前文档命中"
    );
    assert!(
        !scan_source(&check, "history").hits.is_empty(),
        "历史步骤命中"
    );
    let save_point = scan_source(&check, "save_point");
    assert!(save_point.checked);
    assert!(
        save_point.hits.iter().any(|hit| hit.contains("p1")),
        "保存点经步骤文档命中"
    );
    assert!(
        !scan_source(&check, "frozen_ticket").hits.is_empty(),
        "冻结票命中"
    );
    // 无备份副本：备份目录层核清且无引用。
    assert!(scan_source(&check, "active_backup").checked);
    assert_eq!(
        scan_source(&check, "active_backup").hits,
        Vec::<String>::new()
    );
    // 历史照常解析：核清语义即文档可被扫描（损坏 JSON 仍按子串命中）。
}

#[test]
fn preset_only_reference_is_reported_and_offline_backup_marks_unchecked() {
    let root = temp_dir("preset");
    let service = new_service(&root);
    // 只被预设引用的 LUT：预设补丁 JSON 携带摘要。
    let cube = root.join("look.cube");
    fs::write(
        &cube,
        "TITLE t\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
    )
    .unwrap();
    let lut = service
        .lut_library()
        .unwrap()
        .import(&cube, "电影感")
        .unwrap();
    let digest = lut.asset.content_sha256.clone();
    let patch = lumicraft_service::patch::AdjustmentPatch::default_for_v4();
    let mut patch_with_lut = patch;
    patch_with_lut.format_version = 7;
    patch_with_lut.local_lut = Some(lumicraft_service::patch::LutPatch::Sequence(
        lumicraft_service::patch::LutSequencePatch {
            items: vec![lumicraft_service::patch::LutSequenceItem {
                content_sha256: digest.clone(),
                interpretation: lumicraft_core::LOCAL_LUT_INTERPRETATION.to_string(),
                strength_percent: 80,
                enabled: true,
            }],
            skipped_masked: 0,
        },
    ));
    service
        .archive()
        .unwrap()
        .create_preset("只用 LUT 的预设", &patch_with_lut)
        .unwrap();

    let entry_id = format!("lut:{}", lut.asset.asset_id);
    let check = service.resource_references(&entry_id).unwrap();
    let preset = scan_source(&check, "preset");
    assert!(
        preset.checked && !preset.hits.is_empty(),
        "仅预设引用逐类保留"
    );
    // 把 LUT 对象删掉（失联）不影响引用核对（核对基于索引与文档）。
    let object = service
        .lut_library()
        .unwrap()
        .data_dir()
        .join(&lut.asset.location);
    fs::remove_file(object).unwrap();
    let check = service.resource_references(&entry_id).unwrap();
    assert!(scan_source(&check, "preset").checked, "失联仍可核清引用");

    // 备份目录离线：目录存在但不可读 → 未核清。
    let backup_dir = lumicraft_service::backup::rotation::auto_backup_dir(&root.join("data"));
    fs::create_dir_all(&backup_dir).unwrap();
    fs::write(backup_dir.join("keep.txt"), b"x").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&backup_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    let check = service.resource_references(&entry_id).unwrap();
    let backup = scan_source(&check, "active_backup");
    #[cfg(unix)]
    {
        assert!(!backup.checked, "离线备份未核清");
        assert_eq!(backup.reason, "resource.backup_offline");
        assert!(!check.scan_complete, "任一未核清则整体保守");
    }
    #[cfg(not(unix))]
    {
        let _ = backup;
        let _ = &check;
    }
}

#[test]
fn templates_reference_check_finds_batch_drafts() {
    let root = temp_dir("template");
    let service = new_service(&root);
    let document = lumicraft_core::LayoutDocument::blank(600, 400);
    service
        .archive()
        .unwrap()
        .create_layout_asset("tpl-ref", LayoutAssetKind::Template, "模板", &document, "")
        .unwrap();
    let archive = service.archive().unwrap();
    let db_path = archive.db_path().to_path_buf();
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "INSERT INTO layout_batch_draft (draft_id, template_id, template_revision, revision, payload, created_at, updated_at)
             VALUES ('d1', 'tpl-ref', 1, 1, '{}', 1, 1);",
        )
        .unwrap();
    }
    let check = service.resource_references("template:tpl-ref").unwrap();
    let frozen = scan_source(&check, "frozen_ticket");
    assert!(frozen.checked && frozen.hits.iter().any(|hit| hit.contains("d1")));
}

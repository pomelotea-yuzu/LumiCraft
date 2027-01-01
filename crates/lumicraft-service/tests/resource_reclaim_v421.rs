//! V4-21/任务11 · 永久回收：引用核对、使用保护、退休账本与重开复核。
//!
//! 场景：无引用受管对象回收并释放实际字节；备份已取快照未复制与活动保护阻断；
//! 已证实自足的备份不阻断；退休后新绑定须重新准备；外部文件不受触碰；
//! 仅隐藏类别拒绝回收；重开后按持久退休账本核对状态与释放量。

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;

use lumicraft_service::EditorService;
use lumicraft_service::resource_reclaim::{ReclaimRequest, load_retired};

static SEQ: AtomicU64 = AtomicU64::new(0);
static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn temp_dir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v421-reclaim-{tag}-{}-{seq}",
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

const MATERIAL_PREFIX: &str = "aa11bb22cc33dd44ee11ff00";

fn seed_material(root: &Path) -> (String, PathBuf) {
    let assets = root.join("data").join("composition-assets");
    fs::create_dir_all(&assets).unwrap();
    let object = assets.join(format!("{MATERIAL_PREFIX}.png"));
    fs::write(
        &object,
        vec![0x89u8, b'P', b'N', b'G']
            .into_iter()
            .chain(std::iter::repeat_n(7u8, 4096))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    (format!("material:{MATERIAL_PREFIX}"), object)
}

fn seed_lut(service: &EditorService, root: &Path) -> (String, PathBuf, String) {
    let cube = root.join("look.cube");
    fs::write(
        &cube,
        "TITLE t\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
    )
    .unwrap();
    let imported = service
        .lut_library()
        .unwrap()
        .import(&cube, "电影感")
        .unwrap();
    let digest = imported.asset.content_sha256.clone();
    let object = service
        .lut_library()
        .unwrap()
        .data_dir()
        .join(&imported.asset.location);
    (format!("lut:{}", imported.asset.asset_id), object, digest)
}

#[test]
fn reclaims_unreferenced_managed_objects_and_reports_actual_freed_bytes() {
    let _guard = TEST_LOCK.lock().unwrap();
    EditorService::clear_resource_protections_for_test();
    let root = temp_dir("clean");
    let service = new_service(&root);
    let (material_id, material_object) = seed_material(&root);
    let (lut_id, lut_object, digest) = seed_lut(&service, &root);
    // 外部文件：位于受管目录之外，不得因回收被触碰。
    let external = root.join("external-look.cube");
    fs::write(&external, b"external").unwrap();
    assert!(lut_object.is_file());
    assert!(material_object.is_file());

    let outcome = service
        .resource_reclaim(&ReclaimRequest {
            op_id: "op-clean-1".to_string(),
            entry_ids: vec![
                material_id.clone(),
                lut_id.clone(),
                "font:PingFang SC".to_string(),
                "builtin:soft-warm.v1".to_string(),
            ],
        })
        .unwrap();
    assert_eq!(outcome.status, "partial", "字体仅隐藏，拒绝回收");
    assert_eq!(outcome.reclaimed.len(), 2);
    assert_eq!(outcome.skipped.len(), 2);
    assert!(
        outcome
            .skipped
            .iter()
            .all(|(_, reason)| reason == "resource.hide_only")
    );
    assert!(outcome.freed_bytes > 4096, "按实际释放字节统计");
    assert!(!material_object.exists(), "受管素材文件已删");
    assert!(!lut_object.exists(), "受管 LUT 规范对象已删");
    assert!(external.is_file(), "外部文件不受触碰");
    assert!(
        service
            .resource_references(&material_id)
            .unwrap()
            .sources
            .iter()
            .all(|view| view.hits.is_empty()),
        "引用已清空"
    );
    assert!(
        service.resource_references(&lut_id).is_err(),
        "LUT 索引行已删"
    );

    // 回执丢失：重复提交复用原结果；重开后按持久退休账本显示状态与释放量。
    assert_eq!(
        service
            .resource_reclaim(&ReclaimRequest {
                op_id: "op-clean-1".to_string(),
                entry_ids: vec![material_id.clone()],
            })
            .unwrap(),
        outcome
    );
    let retired = load_retired(&root.join("data"));
    assert_eq!(retired.len(), 2);
    assert!(
        retired
            .iter()
            .all(|row| row.state == "reclaimed" && row.freed_bytes > 0)
    );
    assert!(retired.iter().any(|row| row.identity == digest));
    drop(service);
    let reopened = new_service(&root);
    assert_eq!(reopened.resource_retired_entries().len(), 2);
    assert_eq!(reopened.resource_reclaim_history().len(), 1);
    assert_eq!(
        reopened.resource_reclaim_history()[0].freed_bytes,
        outcome.freed_bytes
    );
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "备份快照、自足载荷与活动保护逐段核对"
)]
fn active_protection_and_unbundled_backup_snapshot_block_reclaim() {
    let _guard = TEST_LOCK.lock().unwrap();
    let root = temp_dir("protected");
    let service = new_service(&root);
    let (material_id, material_object) = seed_material(&root);

    // 备份已取快照但未复制所需载荷：保守保留。
    let backup_dir = lumicraft_service::backup::rotation::auto_backup_dir(&root.join("data"));
    fs::create_dir_all(&backup_dir).unwrap();
    let snapshot_only = backup_dir.join("auto-snapshot.lcbackup");
    let mut bytes = b"LCBACKUP".to_vec();
    bytes.extend_from_slice(MATERIAL_PREFIX.as_bytes());
    fs::write(&snapshot_only, &bytes).unwrap();
    let check = service.resource_references(&material_id).unwrap();
    let backup = check
        .sources
        .iter()
        .find(|view| view.source == "active_backup")
        .unwrap();
    assert!(!backup.hits.is_empty(), "未复制载荷的快照依赖保留源对象");

    let outcome = service
        .resource_reclaim(&ReclaimRequest {
            op_id: "op-blocked-1".to_string(),
            entry_ids: vec![material_id.clone()],
        })
        .unwrap();
    assert_eq!(outcome.status, "blocked");
    assert!(material_object.is_file());
    assert_eq!(
        service.resource_retired_entries().len(),
        0,
        "阻断时不得登记退休"
    );

    // 移除只留引用的快照，放一份已证实载荷自足的目录包：不再阻断。
    fs::remove_file(&snapshot_only).unwrap();
    let self_contained = backup_dir.join("bundle-self-contained");
    fs::create_dir_all(self_contained.join("payload")).unwrap();
    let payload = b"self-contained-asset";
    fs::write(
        self_contained
            .join("payload")
            .join(format!("asset-{MATERIAL_PREFIX}.png")),
        payload,
    )
    .unwrap();
    let snapshot = b"snapshot-without-external-ref";
    fs::write(self_contained.join("snapshot.sqlite3"), snapshot).unwrap();
    let manifest = lumicraft_service::backup::bundle::package::BundleManifest {
        format: lumicraft_service::backup::bundle::package::BUNDLE_FORMAT_VERSION,
        created_at: 1,
        snapshot_digest: lumicraft_service::backup::file_sha256_from_bytes(snapshot),
        snapshot_bytes: snapshot.len() as u64,
        db_version: lumicraft_service::archive::ARCHIVE_USER_VERSION as u32,
        payload: vec![lumicraft_service::backup::bundle::package::PayloadEntry {
            path: format!("payload/asset-{MATERIAL_PREFIX}.png"),
            bytes: payload.len() as u64,
            sha256: lumicraft_service::backup::file_sha256_from_bytes(payload),
        }],
        external: Vec::new(),
        missing: Vec::new(),
        has_preferences: false,
        preferences_bytes: 0,
        preferences_digest: String::new(),
    };
    fs::write(
        self_contained.join("manifest.json"),
        manifest.to_json().unwrap(),
    )
    .unwrap();
    let check = service.resource_references(&material_id).unwrap();
    let backup = check
        .sources
        .iter()
        .find(|view| view.source == "active_backup")
        .unwrap();
    assert!(backup.hits.is_empty(), "自足载荷的备份不阻断");
    assert_eq!(backup.reason, "resource.backup_self_contained");

    // 活动占用保护：装配期间保留对象，释放后可回收。
    EditorService::clear_resource_protections_for_test();
    let protection = service
        .protect_resource_identities("op-backup-copy", "backup", [MATERIAL_PREFIX.to_string()])
        .unwrap();
    let check = service.resource_references(&material_id).unwrap();
    assert!(
        check
            .sources
            .iter()
            .any(|view| view.source == "active_protection" && !view.hits.is_empty()),
        "活动占用逐类核出"
    );
    let outcome = service
        .resource_reclaim(&ReclaimRequest {
            op_id: "op-blocked-2".to_string(),
            entry_ids: vec![material_id.clone()],
        })
        .unwrap();
    assert_eq!(outcome.status, "blocked");
    assert!(material_object.is_file());
    protection.release();
    let before = service.resource_references(&material_id).unwrap();
    let _ = before;

    // 释放后再回收；退休登记后，同一身份不得再被新接纳绑定（迟到引用须重新准备）。
    let outcome = service
        .resource_reclaim(&ReclaimRequest {
            op_id: "op-clean-2".to_string(),
            entry_ids: vec![material_id.clone()],
        })
        .unwrap();
    assert_eq!(outcome.status, "reclaimed");
    assert!(!material_object.exists());
    assert!(
        service
            .protect_resource_identities("op-late-ref", "export", [MATERIAL_PREFIX.to_string()])
            .is_err(),
        "已退休身份的新引用须重新准备"
    );
}

#[test]
fn delete_failure_retry_and_reimport_identity_guard() {
    let _guard = TEST_LOCK.lock().unwrap();
    EditorService::clear_resource_protections_for_test();
    let root = temp_dir("retry");
    let service = new_service(&root);
    let (material_id, material_object) = seed_material(&root);
    let assets_dir = material_object.parent().unwrap().to_path_buf();

    // 模拟删除失败：归属目录只读（非 root 用户可复现）。
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&assets_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let err = service
            .resource_reclaim(&ReclaimRequest {
                op_id: "op-retry-1".to_string(),
                entry_ids: vec![material_id.clone()],
            })
            .unwrap_err();
        assert!(
            format!("{err}").contains("resource.delete_denied"),
            "unexpected: {err:?}"
        );
        let ledger = load_retired(&root.join("data"));
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger[0].state, "failed", "删除失败先登记退休供续跑");
        assert!(material_object.is_file());

        fs::set_permissions(&assets_dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
    // 同 op_id 重试：继续清理并释放实际字节。
    let outcome = service
        .resource_reclaim(&ReclaimRequest {
            op_id: "op-retry-1".to_string(),
            entry_ids: vec![material_id.clone()],
        })
        .unwrap();
    assert_eq!(outcome.status, "reclaimed");
    assert!(outcome.freed_bytes > 4096);
    assert!(!material_object.exists());
    assert_eq!(load_retired(&root.join("data"))[0].state, "reclaimed");

    // 重新导入后继续清理：同条目的现地身份与旧退休身份不同，跳过不删。
    let replacement = assets_dir.join(format!("{MATERIAL_PREFIX}.png"));
    fs::write(&replacement, b"reimported-different-content").unwrap();
    lumicraft_service::resource_reclaim::upsert_retired(
        &root.join("data"),
        lumicraft_service::resource_reclaim::RetiredEntry {
            op_id: "op-retry-0".to_string(),
            entry_id: material_id.clone(),
            identity: "different-content-identity".to_string(),
            retired_at: 1,
            state: "failed".to_string(),
            freed_bytes: 0,
        },
    )
    .unwrap();
    let outcome = service
        .resource_reclaim(&ReclaimRequest {
            op_id: "op-retry-2".to_string(),
            entry_ids: vec![material_id.clone()],
        })
        .unwrap();
    assert_eq!(outcome.status, "blocked");
    assert_eq!(outcome.skipped[0].1, "resource.reimported");
    assert!(replacement.is_file(), "重新导入的对象不得被旧退休记录误删");
}

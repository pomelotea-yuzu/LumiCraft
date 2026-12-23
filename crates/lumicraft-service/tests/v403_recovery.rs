//! V4-03 定向验证：清单预览暂存回收、完整包创建预检与发布后回执补记、自动副本目录包。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_io::publish_journal::{DigestKind, PublishIntent};
use lumicraft_service::{EditorService, ParamValue, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v403-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn zlib(raw: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    let mut encoder = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(raw).unwrap();
    encoder.finish().unwrap()
}

fn crc32(tag: &[u8], body: &[u8]) -> u32 {
    let mut hash = 0xFFFF_FFFFu32;
    for byte in tag.iter().chain(body.iter()) {
        hash ^= u32::from(*byte);
        for _ in 0..8 {
            hash = (hash >> 1) ^ (0xEDB8_8320 & (hash & 1).wrapping_neg());
        }
    }
    !hash
}

fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let row = [vec![0u8], rgba.repeat(width as usize)].concat();
    let raw = row.repeat(height as usize);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &zlib(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let len = u32::try_from(body.len()).unwrap();
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&len.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

fn boot(dir: &Path) -> (EditorService, PathBuf) {
    let data_root = dir.join("data");
    let service = EditorService::new();
    service.boot_and_attach(&data_root).unwrap();
    (service, data_root)
}

fn saved_session(dir: &Path) -> (EditorService, PathBuf, PathBuf) {
    let (service, data_root) = boot(dir);
    let shot = dir.join("photo.png");
    std::fs::write(&shot, png(8, 6, [40, 60, 80, 255])).unwrap();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 1 }
    );
    (service, data_root, shot)
}

fn staging_files(data_root: &Path) -> Vec<String> {
    let stage = data_root.join("workspace/backup-staging");
    let Ok(entries) = std::fs::read_dir(&stage) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| {
            e.path()
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        })
        .collect()
}

#[test]
fn repeated_inventory_previews_leave_no_staging_snapshots_after_reopen() {
    let dir = workdir("inventory");
    let (service, data_root, _) = saved_session(&dir);
    for _ in 0..3 {
        let summary = service.bundle_inventory().unwrap();
        assert_eq!(summary.snapshot_digest.len(), 64);
        assert!(summary.dependency_count >= 1);
    }
    assert!(
        staging_files(&data_root).is_empty(),
        "清单预览只交付摘要，临时快照与归属记录应立即回收：{:?}",
        staging_files(&data_root)
    );
    service.close_archive().unwrap();
    drop(service);
    let (reopened, _) = boot(&dir);
    assert!(
        staging_files(&data_root).is_empty(),
        "重开后不得遗留临时快照"
    );
    assert!(reopened.bundle_inventory().is_ok());
    reopened.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn create_preflight_and_publish_bind_volume_and_reconcile_receipt() {
    let dir = workdir("publish");
    let (service, data_root, _) = saved_session(&dir);
    let dest = dir.join("target-vol/full-backup-1");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let pre = service.bundle_create_preflight(&dest, false).unwrap();
    assert_eq!(pre.final_name, "full-backup-1");
    assert!(pre.volume.writable);
    assert!(pre.volume.name_free);
    assert_eq!(
        pre.volume.dev,
        std::fs::metadata(dest.parent().unwrap()).unwrap().dev()
    );
    assert_eq!(pre.space_verdict, "ok");
    assert!(pre.estimated_bytes.is_some());
    assert!(!pre.include_originals);
    let published = service
        .bundle_publish(&dest, false, &std::collections::BTreeMap::new())
        .unwrap();
    assert_eq!(published.path, dest);
    assert!(dest.join("manifest.json").exists());
    assert!(dest.join("snapshot.sqlite3").exists());
    let manifest = lumicraft_service::backup::bundle::package::BundleManifest::from_json(
        &std::fs::read_to_string(dest.join("manifest.json")).unwrap(),
    )
    .unwrap();
    assert!(!manifest.external.is_empty(), "默认只引用原片");
    let records = service.bundle_reconcile_creations().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, "published");
    assert!(records[0].published_at.is_some());
    // 模拟发布成功后回执未落盘：从持久创建记录核验原卷、目录归属和包内容并补回结果。
    let record_dir = data_root.join("workspace/.c29-bundle-creations");
    for entry in std::fs::read_dir(&record_dir).unwrap().flatten() {
        let path = entry.path();
        let text = std::fs::read_to_string(&path).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value["publishedAt"] = serde_json::Value::Null;
        value["receipt"] = serde_json::Value::Null;
        std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    }
    let reconciled = service.bundle_reconcile_creations().unwrap();
    assert_eq!(reconciled.len(), 1);
    assert_eq!(
        reconciled[0].status, "published",
        "应为已发布包补回回执：{reconciled:?}"
    );
    assert!(reconciled[0].reason.is_none());
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn auto_backup_uses_bundle_with_managed_assets_and_keeps_old_envelopes_readable() {
    let dir = workdir("auto");
    let (service, data_root, _) = saved_session(&dir);
    let created = service
        .auto_backup_maybe()
        .unwrap()
        .expect("当天首次自动副本");
    assert_eq!(created.kind, "bundle");
    assert!(PathBuf::from(&created.path).join("manifest.json").exists());
    assert!(
        service.auto_backup_maybe().unwrap().is_none(),
        "当天已有成功副本时不得重复启动"
    );
    let status = service.auto_backup_status();
    assert!(status.last_success.is_some());
    assert!(status.last_failure.is_none());
    assert_eq!(service.auto_backup_list().unwrap().len(), 1);
    // 旧封装副本仍可列出并进入对应预检。
    let workspace = data_root.join("workspace");
    let old = data_root.join("auto-backups/auto-1.lcbackup");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    let snap = workspace.join("backup-staging/legacy.sqlite3");
    std::fs::create_dir_all(snap.parent().unwrap()).unwrap();
    service
        .archive()
        .unwrap()
        .consistent_snapshot_into(&snap)
        .unwrap();
    lumicraft_service::backup::format::create(
        &snap,
        &old,
        1,
        lumicraft_service::archive::ARCHIVE_USER_VERSION as u32,
        None,
        "legacy.stage",
    )
    .unwrap();
    let entries = service.auto_backup_list().unwrap();
    assert!(entries.iter().any(|e| e.kind == "legacy"));
    assert!(entries.iter().any(|e| e.kind == "bundle"));
    let precheck = service.backup_precheck(&old, &workspace).unwrap();
    assert_ne!(precheck.digest, "");
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

fn write_intent(journal: &lumicraft_io::publish_journal::PublishJournal, key: &str, target: &Path) {
    let digest = lumicraft_io::publish_journal::digest_of_kind(target, DigestKind::Full).unwrap();
    journal
        .begin(&PublishIntent {
            key: key.to_string(),
            target: target.to_path_buf(),
            staging_name: format!("{key}.png"),
            digest_hex: digest,
            bytes: std::fs::metadata(target).unwrap().len(),
            digest_kind: DigestKind::Full,
        })
        .unwrap();
}

#[test]
fn publish_reconcile_repairs_missing_receipt_and_keeps_healthy_items() {
    let dir = workdir("publish-reconcile");
    let (service, data_root, _) = saved_session(&dir);
    let journal = service.publish_journal().unwrap();
    let target = dir.join("out/photo.png");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"final-image-bytes").unwrap();
    write_intent(&journal, "pub-v403-ok", &target);
    // 单条坏记录不吞掉健康项。
    let journal_dir = data_root.join("workspace/publish-journal");
    std::fs::create_dir_all(&journal_dir).unwrap();
    std::fs::write(journal_dir.join("pub-v403-bad.intent"), b"corrupt").unwrap();
    let report = service.publish_reconcile_report().unwrap();
    assert!(report.read_error.is_none());
    assert_eq!(report.damaged, vec!["pub-v403-bad"]);
    assert_eq!(report.views.len(), 1);
    assert_eq!(report.views[0].status, "published");
    assert!(report.views[0].published_at.is_some());
    assert_eq!(
        journal.settled_at("pub-v403-ok"),
        report.views[0].published_at
    );
    assert_eq!(report.views[0].path.as_deref(), target.to_str());
    assert!(
        service.publish_reconcile_report().unwrap().views.is_empty(),
        "重复核对只结算一次"
    );
    // 已有意图的成片被改动后，保持待核对，不误报成功。
    write_intent(&journal, "pub-v403-changed", &target);
    std::fs::write(&target, b"tampered-image-bytes").unwrap();
    let after = service.publish_reconcile_report().unwrap();
    let view = after
        .views
        .iter()
        .find(|v| v.key == "pub-v403-changed")
        .unwrap();
    assert_eq!(view.status, "needs_review");
    assert!(view.reason.is_some());
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

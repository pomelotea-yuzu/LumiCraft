//! FIX10 · 任务 16：创建记录、目标卷暂存、发布、补回执、轮换与完整核验。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::assert_is_empty,
    reason = "端到端备份创建核对按场景顺序展开断言"
)]

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_service::backup::bundle::package;
use lumicraft_service::{EditorService, ParamValue, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-fix10-creation-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn saved_session(dir: &Path) -> (EditorService, PathBuf) {
    let data_root = dir.join("data");
    let service = EditorService::new();
    service.boot_and_attach(&data_root).unwrap();
    let shot = dir.join("photo.png");
    let image = image::RgbaImage::from_pixel(8, 6, image::Rgba([40, 60, 80, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&shot, bytes.into_inner()).unwrap();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 1 }
    );
    (service, data_root)
}

fn record_files(data_root: &Path) -> Vec<PathBuf> {
    let dir = data_root.join("workspace/.c29-bundle-creations");
    std::fs::read_dir(&dir)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

fn set_record_fields(path: &Path, published: bool) {
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    if published {
        value["publishedAt"] = serde_json::Value::Null;
        value["receipt"] = serde_json::Value::Null;
    } else {
        value["publishedAt"] = serde_json::json!(1);
        value["receipt"] = serde_json::json!("test-receipt");
    }
    std::fs::write(path, serde_json::to_string(&value).unwrap()).unwrap();
}

fn staging_leftovers(target_parent: &Path) -> Vec<String> {
    std::fs::read_dir(target_parent)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .filter(|name| name.starts_with(".lumicraft-stage-"))
                .collect()
        })
        .unwrap_or_default()
}

/// 手动完整包：一次创建身份贯穿登记/目标卷暂存/发布；回执丢失可补记，
/// 中断遗留的本次暂存可回收，缺快照/载荷损坏不冒充已发布，重复操作不覆盖。
#[test]
fn manual_bundle_creation_identity_full_verification_and_receipt_reconcile() {
    let dir = workdir("manual");
    let (service, data_root) = saved_session(&dir);
    let target_parent = dir.join("target-vol");
    std::fs::create_dir_all(&target_parent).unwrap();
    let dest = target_parent.join("full-backup-1");
    service
        .bundle_publish(&dest, false, &BTreeMap::new())
        .unwrap();
    assert!(dest.join("manifest.json").is_file());
    assert!(dest.join("snapshot.sqlite3").is_file());
    assert_eq!(
        staging_leftovers(&target_parent),
        Vec::<String>::new(),
        "发布成功后目标卷不得残留暂存目录"
    );
    let manifest = package::verify_bundle_dir(&dest).expect("刚发布的包应通过完整核验");
    assert_eq!(
        manifest.db_version,
        lumicraft_service::archive::ARCHIVE_USER_VERSION as u32
    );

    // 创建记录与实际暂存目录同一身份：暂存名由记录 opId 派生。
    let records = record_files(&data_root);
    assert_eq!(records.len(), 1);
    let record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&records[0]).unwrap()).unwrap();
    let op_id = record["opId"].as_str().unwrap().to_string();
    assert_eq!(
        record["stagingDirName"].as_str().unwrap(),
        format!(".lumicraft-stage-{op_id}")
    );
    assert!(record["publishedAt"].is_i64());

    // 重复发布到同一目标：不得覆盖既有文件，也不留暂存。
    let before = std::fs::read(dest.join("manifest.json")).unwrap();
    assert!(
        service
            .bundle_publish(&dest, false, &BTreeMap::new())
            .is_err()
    );
    assert_eq!(std::fs::read(dest.join("manifest.json")).unwrap(), before);
    assert!(staging_leftovers(&target_parent).is_empty());

    // 模拟发布后回执未落盘：只读核验完整包并补回结果；重复核对幂等。
    set_record_fields(&records[0], true);
    let reconciled = service.bundle_reconcile_creations().unwrap();
    assert_eq!(reconciled.len(), 1);
    assert_eq!(reconciled[0].status, "published", "{reconciled:?}");
    assert!(reconciled[0].reason.is_none());
    assert!(reconciled[0].published_at.is_some());
    let again = service.bundle_reconcile_creations().unwrap();
    assert_eq!(again[0].status, "published");
    assert_eq!(again[0].published_at, reconciled[0].published_at);

    // 缺快照：不冒充已发布，给出原因，原文件不动。
    let snapshot = dest.join("snapshot.sqlite3");
    let snapshot_bytes = std::fs::read(&snapshot).unwrap();
    std::fs::rename(&snapshot, dest.join("snapshot.moved")).unwrap();
    let missing = service.bundle_reconcile_creations().unwrap();
    assert_eq!(missing[0].status, "pending");
    assert_eq!(missing[0].reason.as_deref(), Some("snapshot_missing"));
    assert!(missing[0].published_at.is_none());
    std::fs::rename(dest.join("snapshot.moved"), &snapshot).unwrap();
    let restored = service.bundle_reconcile_creations().unwrap();
    assert_eq!(restored[0].status, "published");

    // 快照损坏：逐字节摘要核验失败。
    let mut corrupted = snapshot_bytes.clone();
    corrupted[0] ^= 0xFF;
    std::fs::write(&snapshot, &corrupted).unwrap();
    let damaged = service.bundle_reconcile_creations().unwrap();
    assert_eq!(damaged[0].status, "pending");
    assert_eq!(damaged[0].reason.as_deref(), Some("snapshot_corrupt"));
    std::fs::write(&snapshot, &snapshot_bytes).unwrap();
    assert_eq!(
        service.bundle_reconcile_creations().unwrap()[0].status,
        "published"
    );

    // 模拟另一次中断的创建：登记了本次暂存名但目标未发布；
    // 只回收该名字下的本次半成品暂存，不触碰无关目录与旧库/源片。
    let interrupted_op = "bundle-c-interrupted";
    let staging_name = format!(".lumicraft-stage-{interrupted_op}");
    let canonical_parent = target_parent.canonicalize().unwrap();
    let interrupted_record = serde_json::json!({
        "opId": interrupted_op,
        "workspace": data_root.join("workspace").canonicalize().unwrap().to_string_lossy(),
        "parentDir": canonical_parent.to_string_lossy(),
        "volumeDev": std::fs::metadata(&canonical_parent).unwrap().dev(),
        "finalName": "never-published",
        "stagingDirName": staging_name,
        "snapshotDigest": "a".repeat(64),
        "manifestDigest": "",
        "createdAt": 1,
        "publishedAt": null,
        "receipt": null,
    });
    std::fs::write(
        data_root
            .join("workspace/.c29-bundle-creations")
            .join(format!("{interrupted_op}.json")),
        serde_json::to_string(&interrupted_record).unwrap(),
    )
    .unwrap();
    let partial = target_parent.join(&staging_name);
    std::fs::create_dir_all(partial.join("payload")).unwrap();
    std::fs::write(partial.join("snapshot.sqlite3"), b"partial-snapshot").unwrap();
    let foreign = target_parent.join(".lumicraft-stage-unrelated");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join("keep.txt"), b"not ours").unwrap();
    let reconciled_all = service.bundle_reconcile_creations().unwrap();
    let interrupted = reconciled_all
        .iter()
        .find(|row| row.op_id == interrupted_op)
        .unwrap();
    assert_eq!(interrupted.status, "pending");
    assert_eq!(interrupted.reason.as_deref(), Some("target_missing"));
    assert!(!partial.exists(), "本次创建的半成品暂存应被回收");
    assert!(foreign.join("keep.txt").exists(), "无关目录不得被清理");
    assert!(dir.join("photo.png").exists(), "源目录文件不动");
    // 旧库仍可继续工作。
    assert!(service.export_preview(true).is_ok());
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

/// 自动目录包：同一份完整核验用于轮换；当天重复请求不重跑；损坏的新副本不挤掉可验证副本。
#[test]
fn auto_backup_bundle_and_rotation_use_complete_verification() {
    let dir = workdir("auto");
    let (service, data_root) = saved_session(&dir);
    let created = service
        .auto_backup_maybe()
        .unwrap()
        .expect("当天首次自动副本");
    assert_eq!(created.kind, "bundle");
    let auto_path = PathBuf::from(&created.path);
    assert!(
        package::verify_bundle_dir(&auto_path).is_ok(),
        "自动目录包应通过完整核验"
    );
    assert!(
        service.auto_backup_maybe().unwrap().is_none(),
        "当天已有成功副本时重复请求不得重跑"
    );

    // 最新但损坏的自动目录包不进保留，也不挤掉可验证副本。
    let auto_dir = data_root.join("auto-backups");
    let damaged = auto_dir.join("auto-9999999999");
    std::fs::create_dir_all(damaged.join("payload")).unwrap();
    let manifest = package::verify_bundle_dir(&auto_path).unwrap();
    let mut stale = manifest.clone();
    stale.created_at = 9_999_999_999;
    std::fs::write(damaged.join("manifest.json"), stale.to_json().unwrap()).unwrap();
    std::fs::write(damaged.join("snapshot.sqlite3"), b"tampered").unwrap();
    lumicraft_service::backup::rotation::rotate(&auto_dir).unwrap();
    assert!(!damaged.exists(), "损坏自动副本应被轮换清理");
    assert!(auto_path.exists(), "现有可验证自动副本必须保留");
    let listed = service.auto_backup_list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, created.path);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

//! V4-22/任务 2 · 选择性恢复服务入口：目录包与旧单文件候选读取、身份核对与暂存释放。

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::ParamValue;
use lumicraft_service::{EditorService, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v422-candidate-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let img = RgbaImage::from_fn(width, height, |_, _| image::Rgba(rgba));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn saved_session(dir: &Path) -> (EditorService, PathBuf) {
    let data_root = dir.join("data");
    let service = EditorService::new();
    service.boot_and_attach(&data_root).unwrap();
    let shot = dir.join("photo.png");
    fs::write(&shot, png(8, 6, [40, 60, 80, 255])).unwrap();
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

fn selective_entry_names(data_root: &Path) -> Vec<String> {
    let dir = data_root.join("workspace/backup-staging/selective");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect()
}

fn owner_record_names(data_root: &Path) -> Vec<String> {
    let dir = data_root.join("workspace/backup-staging");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.ends_with(".owner.json"))
        .collect()
}

#[test]
fn service_opens_bundle_and_legacy_candidates_and_releases_staging() {
    let dir = workdir("open");
    let (service, data_root) = saved_session(&dir);

    // 目录包候选。
    let bundle = dir.join("exports/bundle-1");
    fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    service
        .bundle_publish_with_groups(&bundle, false, &[])
        .unwrap();
    let bundle_view = service.selective_restore_open(&bundle, "bundle").unwrap();
    assert_eq!(bundle_view.kind, "bundle");
    assert_eq!(bundle_view.verification_basis, "manifest_sha256");
    assert_eq!(bundle_view.photo_count, 1);
    assert_eq!(bundle_view.variant_count, 1);
    assert_eq!(bundle_view.work_count, 0);
    assert_eq!(bundle_view.snapshot_digest.len(), 64);
    assert!(bundle_view.candidate_id.starts_with("sel-"));
    assert_eq!(
        bundle_view.target_library_path,
        data_root.join("workspace").to_string_lossy()
    );
    let first_id = bundle_view.candidate_id.clone();
    let first_staged = data_root
        .join("workspace/backup-staging/selective")
        .join(&first_id)
        .join("snapshot.sqlite3");
    assert!(first_staged.exists());
    assert_eq!(
        service.selective_restore_candidate_id().as_deref(),
        Some(first_id.as_str())
    );
    assert_eq!(owner_record_names(&data_root).len(), 1);

    // 未知候选标识的迟到释放不影响当前候选。
    service.selective_restore_close(Some("sel-not-current"));
    assert_eq!(
        service.selective_restore_candidate_id().as_deref(),
        Some(first_id.as_str())
    );
    assert!(first_staged.exists());

    // 换选旧单文件候选：旧候选暂存立即释放，新候选成为当前。
    let legacy = dir.join("manual.lcbackup");
    let summary = service.backup_create(&legacy).unwrap();
    assert_eq!(
        summary.db_version,
        u32::try_from(lumicraft_service::archive::ARCHIVE_USER_VERSION).unwrap()
    );
    let legacy_view = service.selective_restore_open(&legacy, "auto").unwrap();
    assert_eq!(legacy_view.kind, "legacy");
    assert_eq!(legacy_view.verification_basis, "envelope_sha256");
    assert_eq!(legacy_view.photo_count, 1);
    assert_eq!(legacy_view.variant_count, 1);
    assert_eq!(legacy_view.payload_count, 0);
    let second_id = legacy_view.candidate_id.clone();
    assert_ne!(first_id, second_id);
    assert!(!first_staged.exists(), "换候选释放旧候选私有暂存");
    assert_eq!(selective_entry_names(&data_root), vec![second_id.clone()]);
    assert_eq!(owner_record_names(&data_root).len(), 1);
    let second_staged = data_root
        .join("workspace/backup-staging/selective")
        .join(&second_id)
        .join("snapshot.sqlite3");
    assert!(second_staged.exists());

    // 迟到释放旧候选标识不得关闭新候选。
    service.selective_restore_close(Some(&first_id));
    assert_eq!(
        service.selective_restore_candidate_id().as_deref(),
        Some(second_id.as_str())
    );
    assert!(second_staged.exists());

    // 显式关闭当前候选：暂存与归属记录一并清理。
    service.selective_restore_close(Some(&second_id));
    assert!(service.selective_restore_candidate_id().is_none());
    assert!(!second_staged.exists());
    assert_eq!(selective_entry_names(&data_root), Vec::<String>::new());
    assert_eq!(owner_record_names(&data_root), Vec::<String>::new());

    // 损坏候选：稳定错误码，且不留暂存。
    let bad = dir.join("bad.lcbackup");
    fs::write(&bad, b"not a backup").unwrap();
    let error = service.selective_restore_open(&bad, "legacy").unwrap_err();
    assert!(matches!(error, ServiceError::Backup(_)));
    assert_eq!(error.stable_code(), "service.backup.rejected");
    assert!(service.selective_restore_candidate_id().is_none());
    assert_eq!(selective_entry_names(&data_root), Vec::<String>::new());
    assert_eq!(owner_record_names(&data_root), Vec::<String>::new());

    service.close_archive().unwrap();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn service_rejects_directory_used_as_legacy_and_stale_kind_mismatch() {
    let dir = workdir("kind");
    let (service, data_root) = saved_session(&dir);
    let bundle = dir.join("exports/bundle-mismatch");
    fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    service
        .bundle_publish_with_groups(&bundle, false, &[])
        .unwrap();
    let error = service
        .selective_restore_open(&bundle, "legacy")
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.backup.rejected");
    assert!(service.selective_restore_candidate_id().is_none());
    assert_eq!(selective_entry_names(&data_root), Vec::<String>::new());

    // 按 auto 识别同一目录包仍可打开。
    let view = service.selective_restore_open(&bundle, "auto").unwrap();
    assert_eq!(view.kind, "bundle");
    service.selective_restore_close(None);
    assert!(service.selective_restore_candidate_id().is_none());
    assert_eq!(selective_entry_names(&data_root), Vec::<String>::new());

    service.close_archive().unwrap();
    let _ = fs::remove_dir_all(&dir);
}

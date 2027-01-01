//! V4-21/任务14 · 恢复预检偏好状态、独立应用/换选/重试与异常偏好边界。
//!
//! 场景：预检展示时间、照片数、编辑差异、缺件、可能移出内容与偏好可用性/待重设项；
//! 独立应用选定组、取消候选使待应用失效、写失败后可重试；旧包无偏好、字节受损
//! 与完整但版本未知的偏好分别标状态而不阻断整库预检；原有编辑与队列不受影响。

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use lumicraft_core::ParamValue;
use lumicraft_service::backup::bundle::package::{BundleManifest, MANIFEST_FILE, PREFERENCES_FILE};
use lumicraft_service::{EditorService, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v421-restore-{tag}-{}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(width: u32, height: u32, rgb: [u8; 4]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let img = RgbaImage::from_fn(width, height, |_, _| image::Rgba(rgb));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn boot(dir: &Path) -> (EditorService, PathBuf) {
    let data_root = dir.join("data");
    let service = EditorService::new();
    service.boot_and_attach(&data_root).unwrap();
    (service, data_root)
}

fn saved_session(dir: &Path, ev: f32) -> (EditorService, PathBuf, PathBuf) {
    let (service, data_root) = boot(dir);
    let shot = dir.join("photo.png");
    let shot2 = dir.join("photo2.png");
    fs::write(&shot, png(8, 6, [40, 60, 80, 255])).unwrap();
    fs::write(&shot2, png(8, 6, [90, 60, 80, 255])).unwrap();
    service.open_group(&[shot.clone(), shot2]).unwrap();
    let first_id = service.workspace_snapshot().unwrap().entries[0]
        .photo_id
        .clone();
    service.activate_photo_verified(&first_id, None).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(ev))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 1 }
    );
    (service, data_root, shot)
}

/// 用真实发布路径构造一份可核验的完整备份目录包。
fn publish_bundle(source: &EditorService, dest: &Path, groups: &[&str]) {
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let groups: Vec<String> = groups.iter().map(|s| (*s).to_string()).collect();
    source
        .bundle_publish_with_groups(dest, false, &groups)
        .unwrap();
}

fn rewrite_preferences(dest: &Path, text: &str) {
    let bytes = text.as_bytes();
    let digest = lumicraft_service::backup::file_sha256_from_bytes(bytes);
    fs::write(dest.join(PREFERENCES_FILE), bytes).unwrap();
    let mut manifest =
        BundleManifest::from_json(&fs::read_to_string(dest.join(MANIFEST_FILE)).unwrap()).unwrap();
    manifest.has_preferences = true;
    manifest.preferences_bytes = bytes.len() as u64;
    manifest.preferences_digest = digest;
    fs::write(dest.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
}

#[test]
fn precheck_shows_preference_status_and_independent_apply_respects_groups() {
    let source_dir = workdir("source");
    let (source, _, _) = saved_session(&source_dir, 0.75);
    source
        .user_prefs_commit(&BTreeMap::from([
            ("lumicraft.theme".into(), "dark".into()),
            (
                "lumicraft.export.defaults.v1".into(),
                r#"{"format":"jpeg","size":"fit2048"}"#.into(),
            ),
        ]))
        .unwrap();
    let bundle = source_dir.join("target/full-backup");
    publish_bundle(&source, &bundle, &["appearance", "export"]);
    source.close_archive().unwrap();
    drop(source);

    let target_dir = workdir("target");
    let (target, _) = boot(&target_dir);
    let shot = target_dir.join("photo.png");
    fs::write(&shot, png(8, 6, [40, 60, 80, 255])).unwrap();
    target.open(&shot).unwrap();
    target
        .set_param("exposure.ev", ParamValue::F32(0.25))
        .unwrap();
    target.commit().unwrap();
    assert_eq!(
        target.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 1 }
    );
    target
        .user_prefs_commit(&BTreeMap::from([(
            "lumicraft.theme".into(),
            "light".into(),
        )]))
        .unwrap();

    let summary = target.bundle_precheck(&bundle).unwrap();
    assert!(summary.created_at > 0, "展示备份时间");
    assert!(summary.source_count >= 1, "展示照片来源数");
    assert!(
        !summary.impact.backup_only.is_empty() && !summary.impact.current_only.is_empty(),
        "展示编辑差异与可能移出的本机内容"
    );
    let status = &summary.preferences_status;
    assert_eq!(status.status, "ready");
    assert_eq!(status.digest.len(), 64);
    assert_eq!(status.groups, vec!["appearance", "export"]);
    assert_eq!(status.target_reset.len(), 3, "单列目标机待重设项");

    // 未经确认（尚未独立应用）目标偏好不变。
    assert_eq!(
        target
            .user_prefs_view()
            .snapshot
            .values
            .get("lumicraft.theme")
            .map(String::as_str),
        Some("light")
    );
    // 独立应用只选外观组。
    let view = target
        .bundle_preferences_apply(&summary.ticket, &status.digest, &["appearance".into()])
        .unwrap();
    assert_eq!(
        view.snapshot
            .values
            .get("lumicraft.theme")
            .map(String::as_str),
        Some("dark")
    );
    assert!(
        !view
            .snapshot
            .values
            .contains_key("lumicraft.export.defaults.v1"),
        "换选仅应用选定组"
    );
    // 原有编辑与档库身份不受影响。
    assert_eq!(
        target.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 1 },
        "原有编辑保持"
    );

    // 取消候选后重开仍不可应用（回退/重启后候选失效）。
    target.bundle_preferences_cancel(&summary.ticket).unwrap();
    assert!(
        target
            .bundle_preferences_apply(&summary.ticket, &status.digest, &["appearance".into()])
            .is_err()
    );
    target.close_archive().unwrap();
}

#[test]
fn damaged_and_unknown_version_preferences_do_not_block_whole_precheck() {
    let source_dir = workdir("edge-source");
    let target_dir = workdir("edge-target");
    let (target, _) = boot(&target_dir);

    let (source, _, _) = saved_session(&source_dir, 0.5);
    // 旧包无偏好：unavailable。
    let old_bundle = source_dir.join("target/old");
    publish_bundle(&source, &old_bundle, &[]);
    let summary = target.bundle_precheck(&old_bundle).unwrap();
    assert_eq!(summary.preferences_status.status, "unavailable");
    assert_eq!(summary.preferences_status.target_reset.len(), 3);

    // 字节受损（清单仍声明原摘要）：damaged，整库预检照常返回。
    source
        .user_prefs_commit(&BTreeMap::from([("lumicraft.theme".into(), "dark".into())]))
        .unwrap();
    let damaged = source_dir.join("target/damaged");
    publish_bundle(&source, &damaged, &["appearance"]);
    fs::write(damaged.join(PREFERENCES_FILE), b"not valid json").unwrap();
    let summary = target.bundle_precheck(&damaged).unwrap();
    assert_eq!(summary.preferences_status.status, "damaged");
    assert_eq!(summary.preferences_status.reason, "preferences_corrupt");
    assert!(
        target
            .bundle_preferences_apply(
                &summary.ticket,
                &summary.preferences_status.digest,
                &["appearance".into()]
            )
            .is_err()
    );

    // 完整但版本未知：unsupported_version，整库预检仍通过。
    let unknown = source_dir.join("target/unknown-version");
    publish_bundle(&source, &unknown, &["appearance"]);
    let text = r#"{"schema":99,"favoriteTools":[],"shortcuts":{},"preferredFormat":null,"theme":"dark","exportFormat":null,"exportSize":null}"#;
    let digest = lumicraft_service::backup::file_sha256_from_bytes(text.as_bytes());
    rewrite_preferences(&unknown, text);
    let summary = target.bundle_precheck(&unknown).unwrap();
    assert_eq!(summary.preferences_status.status, "unsupported_version");
    assert_eq!(
        summary.preferences_status.reason,
        "preferences_version_unsupported"
    );
    assert!(
        target
            .bundle_preferences_apply(&summary.ticket, &digest, &["appearance".into()])
            .is_err()
    );
    target.close_archive().unwrap();
}

#[test]
fn candidate_survives_write_failure_and_retry_after_reopen() {
    use std::os::unix::fs::PermissionsExt;
    let dir = workdir("retry");
    let (service, data_root) = boot(&dir);
    let values = BTreeMap::from([("lumicraft.theme".into(), "dark".into())]);
    service
        .user_prefs_stage_candidate("archive-retry", "digest-retry", &values)
        .unwrap();

    fs::set_permissions(&data_root, fs::Permissions::from_mode(0o555)).unwrap();
    assert!(
        service
            .user_prefs_apply_candidate("archive-retry", "digest-retry", &["appearance".into()])
            .is_err()
    );
    fs::set_permissions(&data_root, fs::Permissions::from_mode(0o755)).unwrap();
    // 候选仍为 pending，同摘要重试可成功；重开后可读回已应用状态。
    let view = service
        .user_prefs_apply_candidate("archive-retry", "digest-retry", &["appearance".into()])
        .unwrap();
    assert_eq!(
        view.snapshot
            .values
            .get("lumicraft.theme")
            .map(String::as_str),
        Some("dark")
    );
    service.close_archive().unwrap();
    drop(service);

    let (reopened, _) = boot(&dir);
    let persisted = reopened.user_prefs_view();
    assert_eq!(
        persisted
            .snapshot
            .values
            .get("lumicraft.theme")
            .map(String::as_str),
        Some("dark")
    );
    assert!(
        persisted.candidates.iter().all(|c| c.state == "applied"),
        "重开后显示已应用候选，可核对但不重复待应用"
    );
    reopened.close_archive().unwrap();
}

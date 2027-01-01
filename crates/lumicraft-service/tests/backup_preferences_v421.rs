//! V4-21/任务13 · 完整备份按组偏好、可选原片、清单摘要核对与替换偏好后补回执拒绝。

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use lumicraft_core::ParamValue;
use lumicraft_service::backup::bundle::package::{BundleManifest, PREFERENCES_FILE};
use lumicraft_service::backup::bundle::preferences::MigratablePreferences;
use lumicraft_service::{EditorService, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v421-backup-{tag}-{}-{seq}",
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

fn saved_session(dir: &Path) -> (EditorService, PathBuf, PathBuf) {
    let (service, data_root) = boot(dir);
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
    (service, data_root, shot)
}

#[test]
fn full_backup_carries_selected_groups_and_excludes_machine_fields() {
    let dir = workdir("groups");
    let (service, _, _) = saved_session(&dir);
    let mut values = BTreeMap::new();
    values.insert("lumicraft.theme".into(), "dark".into());
    values.insert(
        "lumicraft.toolPrefs.v1".into(),
        r#"{"favorites":[],"recent":[],"shortcuts":{}}"#.into(),
    );
    values.insert(
        "lumicraft.export.defaults.v1".into(),
        r#"{"format":"jpeg","size":"fit2048"}"#.into(),
    );
    values.insert("lumicraft.exportDir".into(), "/Volumes/private".into());
    values.insert("serviceEnabled".into(), "true".into());
    let (portable, _) = lumicraft_service::user_preferences::normalize_values(&values);
    assert!(!portable.contains_key("lumicraft.exportDir"));
    assert!(!portable.contains_key("serviceEnabled"));
    let view = service.user_prefs_commit(&portable).unwrap();
    assert_eq!(view.conflicts.len(), 0);

    let dest = dir.join("target-vol/full-backup-1");
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let published = service
        .bundle_publish_with_groups(&dest, false, &["appearance".into(), "tools".into()])
        .unwrap();
    let manifest =
        BundleManifest::from_json(&fs::read_to_string(dest.join("manifest.json")).unwrap())
            .unwrap();
    assert!(manifest.has_preferences);
    assert!(manifest.preferences_bytes > 0);
    assert_eq!(manifest.preferences_digest.len(), 64);

    let prefs_bytes = fs::read(dest.join(PREFERENCES_FILE)).unwrap();
    assert_eq!(prefs_bytes.len() as u64, manifest.preferences_bytes);
    assert_eq!(
        lumicraft_service::backup::file_sha256_from_bytes(&prefs_bytes),
        manifest.preferences_digest
    );
    let text = String::from_utf8(prefs_bytes).unwrap();
    assert!(text.contains("dark"), "已选外观组携带");
    assert!(text.contains("lumicraft.toolPrefs.v1"), "显式空收藏保留");
    assert!(!text.contains("export.defaults.v1"), "未选导出组不携带");
    assert!(!text.contains("/Volumes/private"), "机器路径排除");
    assert!(!text.contains("serviceEnabled"), "服务开关排除");

    // 回读偏好：显式空集合与未选字段可区分；旧版空值（无 values 字段）按未携带读。
    let restored = MigratablePreferences::from_json(&text).unwrap();
    assert_eq!(
        restored.values.get("lumicraft.theme").map(String::as_str),
        Some("dark")
    );
    assert_eq!(
        restored
            .values
            .get("lumicraft.toolPrefs.v1")
            .map(String::as_str),
        Some(r#"{"favorites":[],"recent":[],"shortcuts":{}}"#)
    );
    assert!(!restored.values.contains_key("lumicraft.export.defaults.v1"));
    let legacy_empty = r#"{"schema":1,"favoriteTools":[],"shortcuts":{},"preferredFormat":null,"theme":null,"exportFormat":null,"exportSize":null}"#;
    let old = MigratablePreferences::from_json(legacy_empty).unwrap();
    assert_eq!(old.values.len(), 0, "旧版空值按未携带");
    let mut applied = BTreeMap::new();
    restored.apply_to(&mut applied);
    assert_eq!(
        applied.get("lumicraft.theme").map(String::as_str),
        Some("dark")
    );
    assert!(!applied.contains_key("lumicraft.export.defaults.v1"));

    // 原片仅引用 vs 随包携带：归集载荷实际改变。
    assert!(
        !published.manifest.external.is_empty(),
        "未含原片时外部引用非空"
    );
    let with_originals = dir.join("target-vol/full-backup-2");
    let carried = service
        .bundle_publish_with_groups(&with_originals, true, &["appearance".into()])
        .unwrap();
    assert!(carried.manifest.external.is_empty(), "携带原片后无外部引用");
    assert!(
        carried
            .manifest
            .payload
            .iter()
            .any(|entry| entry.path.starts_with("payload/"))
    );
    service.close_archive().unwrap();
}

#[test]
fn replacing_published_preferences_prevents_receipt_reconciliation() {
    let dir = workdir("replace-prefs");
    let (service, _, _) = saved_session(&dir);
    service
        .user_prefs_commit(&BTreeMap::from([("lumicraft.theme".into(), "dark".into())]))
        .unwrap();
    let dest = dir.join("target-vol/full-backup-3");
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let published = service
        .bundle_publish_with_groups(&dest, false, &["appearance".into()])
        .unwrap();
    assert_eq!(service.bundle_reconcile_creations().unwrap().len(), 1);

    // 清除完成回执后，用另一份格式合法的偏好文件替换已发布内容。
    let creations = dir.join("data/workspace/.c29-bundle-creations");
    for entry in fs::read_dir(&creations).unwrap().flatten() {
        let text = fs::read_to_string(entry.path()).unwrap();
        let mut record: serde_json::Value = serde_json::from_str(&text).unwrap();
        record["publishedAt"] = serde_json::Value::Null;
        record["receipt"] = serde_json::Value::Null;
        fs::write(entry.path(), serde_json::to_string(&record).unwrap()).unwrap();
    }
    let replacement = MigratablePreferences::from_json(
        r#"{"schema":1,"favoriteTools":[],"shortcuts":{},"preferredFormat":null,"theme":"light","exportFormat":null,"exportSize":null}"#,
    )
    .unwrap();
    fs::write(dest.join(PREFERENCES_FILE), replacement.to_json().unwrap()).unwrap();

    let records = service.bundle_reconcile_creations().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].status, "pending",
        "替换偏好后无法补记本次发布成功"
    );
    assert!(records[0].reason.is_some());
    assert!(published.manifest.has_preferences);
    service.close_archive().unwrap();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "必要资源回读、损坏剔除与轮换上限逐段核对"
)]
fn auto_backup_carries_necessary_resources_and_rotates_after_failure() {
    let dir = workdir("auto");
    let (service, data_root, _) = saved_session(&dir);
    // 一个真实受管素材依赖（模板徽标）：自动副本应把库外受管资源随包携带。
    let badge_source = dir.join("badge.png");
    fs::write(&badge_source, png(8, 8, [90, 80, 70, 255])).unwrap();
    let provider = lumicraft_service::composition_asset::LocalFileCompositionProvider::new(
        &data_root,
        std::sync::Arc::new(lumicraft_service::budget::ResourceBudget::new(
            lumicraft_service::budget::BudgetConfig::default(),
        )),
    );
    let asset = provider.import_asset(&badge_source, "署名标识").unwrap();
    let asset_prefix: String = asset.content_id.chars().take(24).collect();
    let mut document = lumicraft_core::LayoutDocument::blank(600, 400);
    document.root.children.push(lumicraft_core::LayoutNode {
        node_id: 2,
        name: "署名标识".to_string(),
        kind: lumicraft_core::LayoutNodeKind::Badge(lumicraft_core::BadgeContent { asset }),
        transform: lumicraft_core::FrameTransform {
            x: 10,
            y: 10,
            width: 32,
            height: 32,
            ..Default::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    service
        .archive()
        .unwrap()
        .create_layout_asset(
            "tpl-badge",
            lumicraft_service::LayoutAssetKind::Template,
            "徽标模板",
            &document,
            "",
        )
        .unwrap();

    let entry = service.auto_backup_maybe().unwrap().unwrap();
    let bundle = PathBuf::from(&entry.path);
    assert!(bundle.is_dir());
    let manifest =
        BundleManifest::from_json(&fs::read_to_string(bundle.join("manifest.json")).unwrap())
            .unwrap();
    let carried_asset = manifest
        .payload
        .iter()
        .find(|p| p.path.starts_with("payload/composition_asset-"))
        .unwrap_or_else(|| panic!("自动副本携带必要受管资源：{:?}", manifest.payload));
    let managed_bytes = fs::read(
        data_root
            .join("composition-assets")
            .join(format!("{asset_prefix}.png")),
    )
    .unwrap();
    assert_eq!(
        fs::read(bundle.join(&carried_asset.path)).unwrap(),
        managed_bytes,
        "按载体回读副本资源与本机一致"
    );
    assert!(!manifest.external.is_empty(), "原片仍为外部引用");
    let status = service.auto_backup_status();
    assert_eq!(
        status.last_success.as_ref().map(|e| e.path.clone()),
        Some(entry.path.clone())
    );
    assert!(status.last_failure.is_none());

    // 损坏一份副本后轮换：损坏副本被剔除，其他有效副本不受影响。
    let backup_dir = lumicraft_service::backup::rotation::auto_backup_dir(&data_root);
    let healthy = backup_dir.join("auto-1700000000");
    fs::create_dir_all(&healthy).unwrap();
    let healthy_manifest = BundleManifest {
        format: lumicraft_service::backup::bundle::package::BUNDLE_FORMAT_VERSION,
        created_at: 1_700_000_000,
        snapshot_digest: lumicraft_service::backup::file_sha256_from_bytes(b"snapshot"),
        snapshot_bytes: 8,
        db_version: lumicraft_service::archive::ARCHIVE_USER_VERSION as u32,
        payload: vec![],
        external: vec![],
        missing: vec![],
        has_preferences: false,
        preferences_bytes: 0,
        preferences_digest: String::new(),
    };
    fs::write(healthy.join("snapshot.sqlite3"), b"snapshot").unwrap();
    fs::write(
        healthy.join("manifest.json"),
        healthy_manifest.to_json().unwrap(),
    )
    .unwrap();
    fs::write(bundle.join("manifest.json"), "corrupt").unwrap();
    lumicraft_service::backup::rotation::rotate(&backup_dir).unwrap();
    assert!(!bundle.exists(), "损坏副本剔除");
    assert!(healthy.exists(), "有效副本不受失败影响");
    // 手工放置多份有效副本后轮换只留 KEEP_LATEST 份。
    for stamp in [
        1_700_000_100i64,
        1_700_000_200,
        1_700_000_300,
        1_700_000_400,
        1_700_000_500,
        1_700_000_600,
        1_700_000_700,
        1_700_000_800,
    ] {
        let path = backup_dir.join(format!("auto-{stamp}"));
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("snapshot.sqlite3"), b"snapshot").unwrap();
        let m = BundleManifest {
            format: lumicraft_service::backup::bundle::package::BUNDLE_FORMAT_VERSION,
            created_at: stamp,
            snapshot_digest: lumicraft_service::backup::file_sha256_from_bytes(b"snapshot"),
            snapshot_bytes: 8,
            db_version: lumicraft_service::archive::ARCHIVE_USER_VERSION as u32,
            payload: vec![],
            external: vec![],
            missing: vec![],
            has_preferences: false,
            preferences_bytes: 0,
            preferences_digest: String::new(),
        };
        fs::write(path.join("manifest.json"), m.to_json().unwrap()).unwrap();
    }
    lumicraft_service::backup::rotation::rotate(&backup_dir).unwrap();
    let valid = service.auto_backup_list().unwrap();
    assert_eq!(
        valid.len(),
        lumicraft_service::backup::rotation::KEEP_LATEST
    );
    service.close_archive().unwrap();
}

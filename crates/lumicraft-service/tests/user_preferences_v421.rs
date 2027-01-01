//! V4-21/任务12 · 本机偏好快照：白名单迁入、冲突快捷键、按组恢复默认值与写失败。

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;

use lumicraft_service::EditorService;
use lumicraft_service::user_preferences::{PREF_GROUPS, PREFS_FILE, group_of_key};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v421-prefs-{tag}-{}-{seq}",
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

fn pairs(items: &[(&str, &str)]) -> BTreeMap<String, String> {
    items
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

#[test]
fn whitelist_migration_keeps_explicit_empty_and_rejects_machine_keys() {
    let root = temp_dir("migrate");
    let service = new_service(&root);
    let legacy = pairs(&[
        ("lumicraft.theme", "dark"),
        (
            "lumicraft.toolPrefs.v1",
            r#"{"favorites":[],"recent":[],"shortcuts":{}}"#,
        ),
        ("lumicraft.culling.autoAdvance", "0"),
        ("lumicraft.culling.thumbSize", "320"),
        (
            "lumicraft.export.defaults.v1",
            r#"{"format":"jpeg","size":"fit"}"#,
        ),
        ("lumicraft.exportDir", "/Volumes/private"),
        ("serviceEnabled", "true"),
        ("apiKey", "sk-secret"),
        ("cacheDir", "/tmp/other"),
    ]);
    assert!(
        service.user_prefs_commit(&legacy).is_err(),
        "非白名单键拒绝提交"
    );

    let view = service
        .user_prefs_commit(&pairs(&[
            ("lumicraft.theme", "dark"),
            (
                "lumicraft.toolPrefs.v1",
                r#"{"favorites":[],"recent":[],"shortcuts":{}}"#,
            ),
            ("lumicraft.culling.autoAdvance", "0"),
            (
                "lumicraft.export.defaults.v1",
                r#"{"format":"jpeg","size":"fit"}"#,
            ),
        ]))
        .unwrap();
    assert_eq!(view.snapshot.values.len(), 4);
    assert_eq!(view.groups, PREF_GROUPS);
    // 显式空收藏存在键中，区别于未携带。
    assert!(view.snapshot.values.contains_key("lumicraft.toolPrefs.v1"));
    assert!(!view.snapshot.values.contains_key("lumicraft.exportDir"));
    assert_eq!(group_of_key("lumicraft.theme"), Some("appearance"));
    assert_eq!(group_of_key("apiKey"), None);

    drop(service);
    let reopened = new_service(&root);
    assert_eq!(reopened.user_prefs_view().snapshot, view.snapshot);
    assert!(root.join("data").join(PREFS_FILE).is_file());
}

#[test]
fn conflict_shortcuts_are_reported_and_dropped_deterministically() {
    let root = temp_dir("conflict");
    let service = new_service(&root);
    let view = service.user_prefs_commit(&pairs(&[
        ("lumicraft.toolPrefs.v1", r#"{"favorites":["crop","curve"],"recent":[],"shortcuts":{"crop":"C","curve":"C","undo":"Z"}}"#),
    ])).unwrap();
    assert_eq!(view.conflicts.len(), 1);
    assert!(
        view.conflicts[0].contains("curve"),
        "冲突说明指向被忽略操作"
    );
    let saved: serde_json::Value =
        serde_json::from_str(&view.snapshot.values["lumicraft.toolPrefs.v1"]).unwrap();
    assert_eq!(saved["shortcuts"]["crop"], "C");
    assert!(saved["shortcuts"].get("curve").is_none());
    assert_eq!(saved["shortcuts"]["undo"], "Z");
}

#[test]
fn reset_by_groups_is_independent_and_write_failure_keeps_previous_state() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_dir("reset");
    let service = new_service(&root);
    let full = pairs(&[
        ("lumicraft.theme", "dark"),
        (
            "lumicraft.toolPrefs.v1",
            r#"{"favorites":["crop"],"recent":[],"shortcuts":{"crop":"C"}}"#,
        ),
        ("lumicraft.culling.autoAdvance", "0"),
        ("lumicraft.workspace.v1", r#"{"panelCollapsed":true}"#),
        (
            "lumicraft.export.defaults.v1",
            r#"{"format":"tiff","size":"fit"}"#,
        ),
    ]);
    let committed = service.user_prefs_commit(&full).unwrap();

    // 多个待应用组一次提交。
    let view = service
        .user_prefs_reset_groups(&["appearance".into(), "export".into()])
        .unwrap();
    assert!(!view.snapshot.values.contains_key("lumicraft.theme"));
    assert!(
        !view
            .snapshot
            .values
            .contains_key("lumicraft.export.defaults.v1")
    );
    assert!(view.snapshot.values.contains_key("lumicraft.toolPrefs.v1"));
    assert!(
        view.snapshot
            .values
            .contains_key("lumicraft.culling.autoAdvance")
    );
    assert!(view.snapshot.values.contains_key("lumicraft.workspace.v1"));

    // 一次持久化写失败：内存与实际消费者保持原值，可重试。
    let data_root = root.join("data");
    fs::set_permissions(&data_root, fs::Permissions::from_mode(0o555)).unwrap();
    assert!(service.user_prefs_commit(&full).is_err());
    fs::set_permissions(&data_root, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(service.user_prefs_view().snapshot, view.snapshot);
    let retried = service.user_prefs_commit(&full).unwrap();
    assert_eq!(retried.snapshot, committed.snapshot);
}

#[test]
fn restore_candidates_bind_archive_digest_and_cancel_invalidates() {
    let root = temp_dir("candidate");
    let service = new_service(&root);
    let values = pairs(&[("lumicraft.theme", "light")]);
    let view = service
        .user_prefs_stage_candidate("archive-b", "digest-1", &values)
        .unwrap();
    assert_eq!(view.candidates.len(), 1);
    assert!(
        service
            .user_prefs_apply_candidate("archive-b", "digest-other", &["appearance".into()])
            .is_err()
    );
    let applied = service
        .user_prefs_apply_candidate("archive-b", "digest-1", &["appearance".into()])
        .unwrap();
    assert_eq!(
        applied
            .snapshot
            .values
            .get("lumicraft.theme")
            .map(String::as_str),
        Some("light")
    );
    assert!(
        service
            .user_prefs_apply_candidate("archive-b", "digest-1", &["appearance".into()])
            .is_err(),
        "已应用候选不可重复应用"
    );

    service
        .user_prefs_stage_candidate("archive-b", "digest-2", &values)
        .unwrap();
    let cancelled = service.user_prefs_cancel_candidate("archive-b").unwrap();
    assert_eq!(cancelled.candidates.len(), 0);
    assert!(
        service
            .user_prefs_apply_candidate("archive-b", "digest-2", &["appearance".into()])
            .is_err(),
        "回退后候选失效"
    );
}

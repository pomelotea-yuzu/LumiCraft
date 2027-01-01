//! V4-23 任务 2.1：只读档库查询、精确修订读取与无业务写入核对。

#![allow(clippy::unwrap_used, reason = "CLI 契约测试按退出码与输出逐项断言")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{EditDocument, ImageVersions, SourceKind};
use lumicraft_service::archive::{Archive, DB_FILE_NAME, SourceBinding};
use lumicraft_service::cli_archive::ReadOnlyArchive;

const BIN: &str = env!("CARGO_BIN_EXE_lumicraft");

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v423-query-{tag}-{nanos}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).unwrap()
}

fn versions() -> ImageVersions {
    ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    }
}

/// 逻辑业务状态指纹：SQLite 读取 WAL 时可能做协调侧检查点，
/// 但不改变任何业务记录；按表内容比对才是"无档库业务写入"的准确口径。
fn db_fingerprint(dir: &Path) -> Vec<String> {
    let conn = rusqlite::Connection::open_with_flags(
        dir.join(DB_FILE_NAME),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut out = Vec::new();
    for sql in [
        "SELECT * FROM photo_source ORDER BY source_id",
        "SELECT * FROM photo_edit ORDER BY photo_id",
        "SELECT * FROM preset ORDER BY preset_id",
        "SELECT * FROM archive_instance ORDER BY id",
    ] {
        let mut stmt = conn.prepare(sql).unwrap();
        let cols = stmt.column_count();
        let rows = stmt
            .query_map([], |row| {
                (0..cols)
                    .map(|i| row.get_ref(i).map(|v| format!("{v:?}")))
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        out.push(format!("{sql} => {rows:?}"));
    }
    out
}

fn fixture() -> (PathBuf, String, String, String) {
    let root = temp_dir("fixture");
    let archive_dir = root.join("workspace");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let png = root.join("离线原片.png");
    std::fs::write(&png, b"not-a-real-image-but-offline-path").unwrap();
    let archive = Archive::open(&archive_dir).unwrap();
    let binding = SourceBinding::new(png.clone(), "a".repeat(64));
    let first = archive
        .save_variant(&binding, None, 1, &EditDocument::baseline(), &versions())
        .unwrap();
    let created = archive
        .create_variant(&binding, "第二版", SourceKind::Ordinary, (24, 16), None)
        .unwrap();
    let second = archive
        .save_variant(
            &binding,
            Some(&created.variant_id),
            2,
            &EditDocument::baseline(),
            &versions(),
        )
        .unwrap();
    let mut patch = lumicraft_service::patch::AdjustmentPatch::default_for_v4();
    patch.format_version = 1;
    patch.entries.insert(
        "exposure.ev".to_owned(),
        lumicraft_service::patch::PatchValue::Set(lumicraft_core::ParamValue::F32(0.5)),
    );
    let preset = archive.create_preset("柔光", &patch).unwrap();
    drop(archive);
    (archive_dir, first.variant_id, second.variant_id, preset.id)
}

#[test]
fn queries_list_photos_versions_presets_and_leave_business_data_unchanged() {
    let (archive_dir, variant_a, variant_b, preset_id) = fixture();
    let dir_s = archive_dir.to_string_lossy().to_string();
    let before = db_fingerprint(&archive_dir);

    let photos = run(&["archive", "photos", "--archive", &dir_s, "--json"]);
    assert_eq!(photos.status.code(), Some(0));
    let pj = json(&photos);
    assert_eq!(pj["status"], "ok");
    assert_eq!(pj["result"]["photos"].as_array().unwrap().len(), 1);
    assert_eq!(pj["result"]["photos"][0]["currentVariantId"], variant_b);
    assert_eq!(pj["result"]["photos"][0]["revision"], 2);
    assert!(pj["result"]["photos"][0]["revisionToken"].is_string());
    assert!(pj["result"]["photos"][0]["pathUtf8"].as_bool().unwrap());
    assert!(pj["result"]["archiveIdentity"]["generation"].is_string());

    let versions_out = run(&[
        "archive",
        "versions",
        "--archive",
        &dir_s,
        "--photo",
        "1",
        "--json",
    ]);
    assert_eq!(versions_out.status.code(), Some(0));
    let vj = json(&versions_out);
    assert_eq!(vj["result"]["versions"].as_array().unwrap().len(), 2);
    let current = vj["result"]["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["current"] == true)
        .unwrap();
    assert_eq!(current["variantId"], variant_b);

    let presets = run(&["archive", "presets", "--archive", &dir_s, "--json"]);
    assert_eq!(presets.status.code(), Some(0));
    let sj = json(&presets);
    assert_eq!(sj["result"]["presets"][0]["id"], preset_id);
    assert_eq!(sj["result"]["presets"][0]["usable"], true);

    assert_eq!(
        db_fingerprint(&archive_dir),
        before,
        "只读查询不得改变档库业务数据或 WAL 内容"
    );

    // 只读层按确切修订解析与冻结。
    let ro = ReadOnlyArchive::open(&archive_dir).unwrap();
    let selector = format!("1:{variant_a}");
    let resolved = ro.resolve_selector(&selector).unwrap();
    assert_eq!(resolved.revision, 1);
    assert_eq!(resolved.variant_id, variant_a);
    let frozen = ro.freeze(std::slice::from_ref(&resolved)).unwrap();
    assert_eq!(frozen.len(), 1);
    assert_eq!(frozen[0].frozen.revision, 1);
    assert_eq!(frozen[0].identity, *ro.identity());
    let stale = format!("1:{variant_a}:wrong-token");
    assert_eq!(
        ro.resolve_selector(&stale).unwrap_err().code(),
        "archive.invalid_selection"
    );
    assert_eq!(db_fingerprint(&archive_dir), before);

    std::fs::remove_dir_all(archive_dir.parent().unwrap()).unwrap();
}

#[test]
fn missing_and_old_archive_report_diagnosable_failures() {
    let root = temp_dir("diag");
    let missing = root.join("nope");
    let out = run(&[
        "archive",
        "photos",
        "--archive",
        missing.to_string_lossy().as_ref(),
        "--json",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json(&out)["error"]["code"], "archive.not_found");

    let old = root.join("old");
    std::fs::create_dir_all(&old).unwrap();
    {
        let conn = rusqlite::Connection::open(old.join(DB_FILE_NAME)).unwrap();
        conn.pragma_update(None, "user_version", 1_i32).unwrap();
    }
    let out = run(&[
        "archive",
        "photos",
        "--archive",
        old.to_string_lossy().as_ref(),
        "--json",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json(&out)["error"]["code"], "archive.upgrade_required");

    std::fs::remove_dir_all(root).unwrap();
}

#![allow(clippy::unwrap_used)]

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::backup::bundle::package::{BUNDLE_FORMAT_VERSION, PayloadEntry};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn current_version() -> u32 {
    u32::try_from(crate::archive::ARCHIVE_USER_VERSION).unwrap()
}

fn temp(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lc-v422-selective-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 最小 v15 档库夹具（与整库恢复测试同一份结构基线；成熟路径在暂存上升级）。
fn minimal_v15_db(path: &Path) {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(
        "PRAGMA user_version=15;
         CREATE TABLE photo_source (source_id INTEGER PRIMARY KEY, source_path BLOB, source_sha256 TEXT, current_variant_id TEXT DEFAULT '');
         CREATE TABLE photo_edit (photo_id INTEGER PRIMARY KEY, source_id INTEGER, source_path BLOB, source_sha256 TEXT, variant_id TEXT, variant_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, image_versions TEXT, document TEXT, updated_at INTEGER);
         CREATE TABLE preset (preset_id INTEGER, name TEXT, patch_format INTEGER, patch TEXT, created_at INTEGER);
         CREATE TABLE local_lut (asset_id TEXT, name TEXT, content_sha256 TEXT, interpretation TEXT, size_bytes INTEGER, location TEXT, created_at INTEGER);
         CREATE TABLE warp_object (object_id TEXT, schema INTEGER, interpretation INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, person_object_id TEXT, person_content_id TEXT, content_id TEXT, object_json TEXT, created_at INTEGER);
         CREATE TABLE person_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, provider_version TEXT, os_version TEXT, samples BLOB, created_at INTEGER);
         CREATE TABLE skin_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, person_object_id TEXT, person_content_id TEXT, samples BLOB, exclusion BLOB, created_at INTEGER);
         CREATE TABLE makeup_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, lip_content_id TEXT, blush_content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, person_object_id TEXT, person_content_id TEXT, person_range_id TEXT, interpretation INTEGER, lip_samples BLOB, blush_samples BLOB, lip_exclusion BLOB, blush_exclusion BLOB, created_at INTEGER);
         CREATE TABLE auto_mask (object_id TEXT, kind TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, samples BLOB, created_at INTEGER);
         CREATE TABLE range_object (object_id TEXT, kind TEXT, schema INTEGER, source_hex TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, geometry_interpretation INTEGER, object_version INTEGER, samples BLOB, created_at INTEGER);
         CREATE TABLE depth_object (object_id TEXT, version INTEGER, interpretation INTEGER, model_signature TEXT, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, content_hex TEXT, cells INTEGER, raster BLOB, created_at INTEGER);
         CREATE TABLE project (project_id TEXT, display_name TEXT, root_path BLOB, last_member_id TEXT, binding_generation INTEGER, state_generation INTEGER, opened_at INTEGER);
         CREATE TABLE project_member (project_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, rel_path BLOB, starred INTEGER);
         CREATE TABLE edit_step (step_id TEXT, variant_id TEXT, ordinal INTEGER, revision INTEGER, document_schema INTEGER, image_versions TEXT, document TEXT, content_key TEXT, created_at INTEGER);
         CREATE TABLE history_position (variant_id TEXT, current_step_id TEXT, undo_stack TEXT, redo_stack TEXT, next_step INTEGER, revision INTEGER, revision_token TEXT, updated_at INTEGER);
         CREATE TABLE save_point (point_id TEXT, variant_id TEXT, name TEXT, step_id TEXT, created_at INTEGER);
         CREATE TABLE pair_group (pair_id TEXT, raw_path BLOB, raw_sha256 TEXT, jpeg_path BLOB, jpeg_sha256 TEXT, shared_flag INTEGER, edit_source TEXT, revision INTEGER, created_at INTEGER);
         CREATE TABLE pair_exclusion (raw_sha256 TEXT, jpeg_sha256 TEXT, created_at INTEGER);
         CREATE TABLE photo_mark (path_bytes BLOB, source_sha256 TEXT, flag INTEGER, revision INTEGER, updated_at INTEGER);
         CREATE TABLE mark_undo (scope TEXT, payload TEXT, created_at INTEGER);
         CREATE TABLE photo_set (set_id TEXT, display_name TEXT, revision INTEGER, per_page INTEGER, aspect_mode TEXT, target_ratio TEXT, last_member_id TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE photo_set_member (set_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, variant_id TEXT, rel_path BLOB);
         CREATE TABLE sync_undo (batch_id TEXT, payload TEXT, created_at INTEGER);
         CREATE TABLE export_queue (batch_id TEXT, payload TEXT, state TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_asset (asset_id TEXT, kind TEXT, display_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, engine TEXT, document TEXT, content_key TEXT, view_state TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_step (step_id TEXT, asset_id TEXT, ordinal INTEGER, revision INTEGER, document_schema INTEGER, engine TEXT, document TEXT, content_key TEXT, created_at INTEGER);
         CREATE TABLE layout_position (asset_id TEXT, current_step_id TEXT, undo_stack TEXT, redo_stack TEXT, next_step INTEGER, revision INTEGER, updated_at INTEGER);
         CREATE TABLE layout_ticket (batch_id TEXT, payload TEXT, state TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_batch_draft (draft_id TEXT, template_id TEXT, template_revision INTEGER, revision INTEGER, payload TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_confirmed_document (content_id TEXT, variant_id TEXT, revision INTEGER, document_schema INTEGER, document TEXT, created_at INTEGER);
         CREATE TABLE generative_config (service TEXT, enabled INTEGER, model TEXT, updated_at INTEGER);
         CREATE TABLE generative_object (object_id TEXT, kind TEXT, width INTEGER, height INTEGER, chunk_size INTEGER, chunks_x INTEGER, chunks_y INTEGER, pixel_format TEXT, content_id TEXT, provider TEXT, model TEXT, request_id TEXT, provenance TEXT, created_at INTEGER);
         CREATE TABLE generative_chunk (object_id TEXT, chunk_x INTEGER, chunk_y INTEGER, codec TEXT, raw_len INTEGER, data BLOB);
         CREATE TABLE style_meta (kind TEXT, resource_id TEXT, favorite INTEGER, display_name TEXT, source_note TEXT, import_report TEXT, created_at INTEGER);",
    )
    .unwrap();
}

/// 把 v15 夹具放进一张有方案的照片和一个作品，再经正式迁移链升到当前版本。
///
/// `db` 的父目录是迁移备份的落点；调用方把它放在包外，避免迁移备份污染包目录。
fn current_db_with_catalog(db: &Path) {
    minimal_v15_db(db);
    let versions = serde_json::json!({
        "engine": lumicraft_core::GENERATIVE_ENGINE_VERSION,
        "source_interpretation": "1",
        "raw_mapping": null,
        "codec_policy": "2",
    })
    .to_string();
    let schema = i64::from(lumicraft_core::GENERATIVE_DOCUMENT_SCHEMA_VERSION);
    {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute(
            "INSERT INTO photo_source (source_id, source_path, source_sha256, current_variant_id) \
             VALUES (1, X'2f61', 'sha-a', 'v-a')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photo_edit (photo_id, source_id, source_path, source_sha256, variant_id, \
             variant_name, revision, revision_token, document_schema, image_versions, document, updated_at) \
             VALUES (1, 1, X'2f61', 'sha-a', 'v-a', '方案A', 2, 'token-a', ?1, ?2, '', 0)",
            rusqlite::params![schema, versions],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO layout_asset (asset_id, kind, display_name, revision, revision_token, \
             document_schema, engine, document, content_key, view_state, created_at, updated_at) \
             VALUES ('w1', 'work', '作品A', 1, 'tok-w', 2, '0.30.0', '', 'key-w', '', 0, 0)",
            [],
        )
        .unwrap();
    }
    crate::archive::upgrade_restore_candidate(db).unwrap();
    assert_eq!(
        read_user_version(db).unwrap(),
        crate::archive::ARCHIVE_USER_VERSION
    );
}

fn file_digest(path: &Path) -> String {
    crate::backup::file_sha256(path).unwrap()
}

struct BundleFixture {
    dir: PathBuf,
    bundle: PathBuf,
    snapshot_digest: String,
}

/// 构造目录包夹具：`extra` 在包内放置载荷文件并返回清单中的载荷条目。
fn write_bundle(
    tag: &str,
    db_version: u32,
    extra: impl FnOnce(&Path) -> Vec<PayloadEntry>,
) -> BundleFixture {
    let dir = temp(tag);
    let source_dir = dir.join("db-src");
    std::fs::create_dir_all(&source_dir).unwrap();
    let db = source_dir.join("source.sqlite3");
    if db_version == u32::try_from(crate::archive::ARCHIVE_USER_VERSION).unwrap() {
        current_db_with_catalog(&db);
    } else {
        minimal_v15_db(&db);
    }
    let bundle = dir.join("backup.lcbundle");
    std::fs::create_dir_all(bundle.join(PAYLOAD_DIR)).unwrap();
    let snapshot = bundle.join(SNAPSHOT_FILE);
    std::fs::copy(&db, &snapshot).unwrap();
    let snapshot_digest = file_digest(&snapshot);
    let snapshot_bytes = std::fs::metadata(&snapshot).unwrap().len();
    let payload = extra(&bundle);
    let manifest = BundleManifest {
        format: BUNDLE_FORMAT_VERSION,
        created_at: 1_700_000_000,
        snapshot_digest: snapshot_digest.clone(),
        snapshot_bytes,
        db_version,
        payload,
        external: vec!["ext-identity".into()],
        missing: vec![],
        has_preferences: false,
        preferences_bytes: 0,
        preferences_digest: String::new(),
    };
    std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
    BundleFixture {
        dir,
        bundle,
        snapshot_digest,
    }
}

fn workspace(root: &Path) -> PathBuf {
    let ws = root.join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    ws
}

fn selective_staging_entries(ws: &Path) -> Vec<PathBuf> {
    let dir = ws.join(STAGE_DIR).join(SELECTIVE_STAGE_DIR);
    match std::fs::read_dir(dir) {
        Ok(entries) => entries.flatten().map(|e| e.path()).collect(),
        Err(_) => Vec::new(),
    }
}

fn payload_entry(path: &str, bytes: &[u8]) -> PayloadEntry {
    PayloadEntry {
        path: path.into(),
        bytes: bytes.len() as u64,
        sha256: crate::backup::file_sha256_from_bytes(bytes),
    }
}

#[test]
fn bundle_candidate_verifies_identity_counts_and_cleans_staging_on_drop() {
    let fx = write_bundle("bundle-ok", current_version(), |bundle| {
        std::fs::write(bundle.join("payload/lut-0000"), b"lut-bytes").unwrap();
        vec![payload_entry("payload/lut-0000", b"lut-bytes")]
    });
    let ws = workspace(&fx.dir);
    let opened = open_candidate(&ws, &fx.bundle, "bundle").unwrap();
    assert_eq!(opened.kind, CandidateKind::Bundle);
    assert_eq!(opened.view.kind, "bundle");
    assert_eq!(opened.view.created_at, 1_700_000_000);
    assert_eq!(opened.view.db_version, current_version());
    assert_eq!(opened.view.snapshot_digest, fx.snapshot_digest);
    assert_eq!(opened.view.verification_basis, "manifest_sha256");
    assert_eq!(opened.view.photo_count, 1);
    assert_eq!(opened.view.work_count, 1);
    assert_eq!(opened.view.variant_count, 1);
    assert_eq!(opened.view.source_count, 1);
    assert_eq!(opened.view.payload_count, 1);
    assert_eq!(opened.view.external_count, 1);
    assert_eq!(opened.view.upgraded_from_version, None);
    assert_eq!(
        opened.view.target_library_name,
        fx.dir.file_name().unwrap().to_string_lossy()
    );
    assert!(opened.view.candidate_id.starts_with("sel-"));
    assert_eq!(opened.verification_basis, VerificationBasis::ManifestSha256);
    assert!(opened.staged_snapshot.exists());
    assert!(opened.payload_present.contains("payload/lut-0000"));
    let candidate_id = opened.view.candidate_id.clone();
    assert!(
        selective_staging_entries(&ws)
            .iter()
            .any(|p| p.ends_with(&candidate_id)),
        "候选暂存在 backup-staging/selective/<candidateId>"
    );
    let staged = opened.staged_snapshot.clone();
    drop(opened);
    assert!(!staged.exists(), "丢弃候选时清理私有暂存");
    assert_eq!(selective_staging_entries(&ws), Vec::<PathBuf>::new());
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[test]
fn rejects_bad_snapshot_digest_length_and_schema() {
    // 摘要不符：清单写好后篡改快照字节。
    let fx = write_bundle("bad-digest", current_version(), |_| Vec::new());
    let snapshot = fx.bundle.join(SNAPSHOT_FILE);
    let mut bytes = std::fs::read(&snapshot).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xFF;
    std::fs::write(&snapshot, &bytes).unwrap();
    let ws = workspace(&fx.dir);
    assert_eq!(
        open_candidate(&ws, &fx.bundle, "bundle").unwrap_err(),
        BackupError::Rejected("snapshot_digest")
    );
    assert!(selective_staging_entries(&ws).is_empty(), "失败不留暂存");
    let _ = std::fs::remove_dir_all(&fx.dir);

    // 长度不符：快照短于清单声明。
    let dir = temp("bad-length");
    let bundle = dir.join("backup.lcbundle");
    std::fs::create_dir_all(bundle.join(PAYLOAD_DIR)).unwrap();
    std::fs::write(bundle.join(SNAPSHOT_FILE), b"not-a-sqlite-file").unwrap();
    let mut manifest = BundleManifest {
        format: BUNDLE_FORMAT_VERSION,
        created_at: 1,
        snapshot_digest: crate::backup::file_sha256_from_bytes(b"not-a-sqlite-file"),
        snapshot_bytes: 999,
        db_version: 17,
        payload: vec![],
        external: vec![],
        missing: vec![],
        has_preferences: false,
        preferences_bytes: 0,
        preferences_digest: String::new(),
    };
    std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
    let ws2 = workspace(&dir);
    assert_eq!(
        open_candidate(&ws2, &bundle, "bundle").unwrap_err(),
        BackupError::Rejected("snapshot_length")
    );

    // 结构不是受支持档库：长度与摘要吻合但 schema 不符。
    manifest.snapshot_bytes = b"not-a-sqlite-file".len() as u64;
    std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
    let ws3 = workspace(&dir);
    assert_eq!(
        open_candidate(&ws3, &bundle, "bundle").unwrap_err(),
        BackupError::Rejected("snapshot_schema")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rejects_duplicate_canonical_paths_and_out_of_payload_paths() {
    let fx = write_bundle("dup-canonical", current_version(), |bundle| {
        std::fs::write(bundle.join("payload/a"), b"one").unwrap();
        vec![
            payload_entry("payload/a", b"one"),
            payload_entry("payload/./a", b"one"),
        ]
    });
    let ws = workspace(&fx.dir);
    assert_eq!(
        open_candidate(&ws, &fx.bundle, "bundle").unwrap_err(),
        BackupError::Rejected("payload_duplicate_canonical")
    );
    assert_eq!(selective_staging_entries(&ws), Vec::<PathBuf>::new());
    let _ = std::fs::remove_dir_all(&fx.dir);

    // 路径越界与非 payload 位置在清单层即拒绝。
    for (raw, expected) in [
        ("../outside", "payload_traversal"),
        ("payload/../../outside", "payload_traversal"),
        ("/etc/passwd", "payload_absolute"),
        ("snapshot.sqlite3", "payload_path"),
        ("payload", "payload_path"),
    ] {
        assert_eq!(
            canonical_payload_path(raw).unwrap_err(),
            BackupError::Rejected(expected),
            "路径 {raw}"
        );
    }
}

#[test]
fn rejects_symlink_escaping_root_and_special_files() {
    // 载荷文件是指向包外的符号链接。
    let dir = temp("symlink-file");
    let outside = dir.join("outside-secret.txt");
    std::fs::write(&outside, b"secret").unwrap();
    let bundle = dir.join("backup.lcbundle");
    std::fs::create_dir_all(bundle.join(PAYLOAD_DIR)).unwrap();
    let db = dir.join("source.sqlite3");
    current_db_with_catalog(&db);
    std::fs::copy(&db, bundle.join(SNAPSHOT_FILE)).unwrap();
    symlink(&outside, bundle.join("payload/lut-0000")).unwrap();
    let manifest = manifest_for(&bundle, 17, Vec::new());
    std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
    let ws = workspace(&dir);
    assert_eq!(
        open_candidate(&ws, &bundle, "bundle").unwrap_err(),
        BackupError::Rejected("bundle_symlink")
    );
    let _ = std::fs::remove_dir_all(&dir);

    // 目录链接指向包外目录（链出包根）。
    let dir = temp("symlink-dir");
    let outside_dir = dir.join("outside-dir");
    std::fs::create_dir_all(&outside_dir).unwrap();
    std::fs::write(outside_dir.join("a"), b"outside").unwrap();
    let bundle = dir.join("backup.lcbundle");
    std::fs::create_dir_all(bundle.join(PAYLOAD_DIR)).unwrap();
    let db = dir.join("source.sqlite3");
    current_db_with_catalog(&db);
    std::fs::copy(&db, bundle.join(SNAPSHOT_FILE)).unwrap();
    symlink(&outside_dir, bundle.join("payload/escape")).unwrap();
    let manifest = manifest_for(&bundle, 17, Vec::new());
    std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
    let ws2 = workspace(&dir);
    assert_eq!(
        open_candidate(&ws2, &bundle, "bundle").unwrap_err(),
        BackupError::Rejected("bundle_symlink")
    );
    let _ = std::fs::remove_dir_all(&dir);

    // 特殊文件：FIFO 放在包内任意位置都拒绝候选。
    let dir = temp("fifo");
    let bundle = dir.join("backup.lcbundle");
    std::fs::create_dir_all(bundle.join(PAYLOAD_DIR)).unwrap();
    let db = dir.join("source.sqlite3");
    current_db_with_catalog(&db);
    std::fs::copy(&db, bundle.join(SNAPSHOT_FILE)).unwrap();
    let fifo = bundle.join("payload/pipe-0000");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success(), "创建测试 FIFO 失败");
    let manifest = manifest_for(&bundle, 17, Vec::new());
    std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
    let ws3 = workspace(&dir);
    assert_eq!(
        open_candidate(&ws3, &bundle, "bundle").unwrap_err(),
        BackupError::Rejected("bundle_special_file")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn manifest_for(bundle: &Path, db_version: u32, payload: Vec<PayloadEntry>) -> BundleManifest {
    let snapshot = bundle.join(SNAPSHOT_FILE);
    let digest = file_digest(&snapshot);
    let bytes = std::fs::metadata(&snapshot).unwrap().len();
    BundleManifest {
        format: BUNDLE_FORMAT_VERSION,
        created_at: 1_700_000_000,
        snapshot_digest: digest,
        snapshot_bytes: bytes,
        db_version,
        payload,
        external: vec!["ext-identity".into()],
        missing: vec![],
        has_preferences: false,
        preferences_bytes: 0,
        preferences_digest: String::new(),
    }
}

#[test]
fn legacy_candidate_verifies_envelope_and_rejects_tampering() {
    let dir = temp("legacy");
    let db = dir.join("source.sqlite3");
    current_db_with_catalog(&db);
    let dest = dir.join("auto-1700000000.lcbackup");
    format::create(
        &db,
        &dest,
        1_700_000_000,
        current_version(),
        None,
        "stage.tmp",
    )
    .unwrap();
    let digest = file_digest(&db);
    let ws = workspace(&dir);
    let opened = open_candidate(&ws, &dest, "legacy").unwrap();
    assert_eq!(opened.kind, CandidateKind::Legacy);
    assert_eq!(opened.view.kind, "legacy");
    assert_eq!(opened.view.created_at, 1_700_000_000);
    assert_eq!(opened.view.db_version, current_version());
    assert_eq!(opened.view.verification_basis, "envelope_sha256");
    assert_eq!(opened.view.snapshot_digest, digest);
    assert_eq!(opened.view.photo_count, 1);
    assert_eq!(opened.view.work_count, 1);
    assert_eq!(opened.view.variant_count, 1);
    assert_eq!(opened.view.payload_count, 0);
    assert!(opened.manifest.is_none());
    // auto 按路径类型识别同一文件。
    let auto = open_candidate(&ws, &dest, "auto").unwrap();
    assert_eq!(auto.kind, CandidateKind::Legacy);
    let staged = auto.staged_snapshot.clone();
    drop(opened);
    drop(auto);
    assert!(!staged.exists());

    // 篡改负载字节：封装尾摘要拒绝。
    let bytes = std::fs::read(&dest).unwrap();
    let mut tampered = bytes.clone();
    let mid = format::HEADER_LEN + 8;
    tampered[mid] ^= 0xFF;
    let bad = dir.join("tampered.lcbackup");
    std::fs::write(&bad, &tampered).unwrap();
    assert_eq!(
        open_candidate(&ws, &bad, "legacy").unwrap_err(),
        BackupError::Rejected("digest")
    );

    // 截断：长度与头声明不符。
    let trunc = dir.join("truncated.lcbackup");
    std::fs::write(&trunc, &bytes[..bytes.len() - 1]).unwrap();
    assert_eq!(
        open_candidate(&ws, &trunc, "legacy").unwrap_err(),
        BackupError::Rejected("length")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn old_snapshot_is_upgraded_only_in_private_staging() {
    // 目录包内 v15 快照：清单版本与结构一致，升级只在暂存副本上发生。
    let fx = write_bundle("old-bundle", 15, |_| Vec::new());
    let ws = workspace(&fx.dir);
    let opened = open_candidate(&ws, &fx.bundle, "bundle").unwrap();
    assert_eq!(opened.view.db_version, 15);
    assert_eq!(opened.view.upgraded_from_version, Some(15));
    assert_eq!(
        read_user_version(&opened.staged_snapshot).unwrap(),
        crate::archive::ARCHIVE_USER_VERSION
    );
    assert_eq!(
        read_user_version(&fx.bundle.join(SNAPSHOT_FILE)).unwrap(),
        15,
        "原备份快照不得被改写"
    );
    let _ = std::fs::remove_dir_all(&fx.dir);

    // 旧单文件封装内同样是 v15 快照。
    let dir = temp("old-legacy");
    let db = dir.join("v15.sqlite3");
    minimal_v15_db(&db);
    let dest = dir.join("old.lcbackup");
    format::create(&db, &dest, 1_500_000_000, 15, None, "stage.tmp").unwrap();
    let digest = file_digest(&db);
    let ws2 = workspace(&dir);
    let legacy = open_candidate(&ws2, &dest, "legacy").unwrap();
    assert_eq!(legacy.view.verification_basis, "envelope_sha256");
    assert_eq!(legacy.view.snapshot_digest, digest);
    assert_eq!(legacy.view.db_version, 15);
    assert_eq!(legacy.view.upgraded_from_version, Some(15));
    assert_eq!(
        read_user_version(&legacy.staged_snapshot).unwrap(),
        crate::archive::ARCHIVE_USER_VERSION
    );
    assert_eq!(
        read_user_version(&db).unwrap(),
        15,
        "用户原快照文件保持原样"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rejects_unsupported_version_kind_mismatch_and_keeps_missing_payload_non_blocking() {
    // 不受支持的档库版本：结构白名单拒绝。
    let dir = temp("future");
    let db = dir.join("future.sqlite3");
    current_db_with_catalog(&db);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
    }
    let dest = dir.join("future.lcbackup");
    format::create(&db, &dest, 1, 99, None, "stage.tmp").unwrap();
    let ws = workspace(&dir);
    assert_eq!(
        open_candidate(&ws, &dest, "legacy").unwrap_err(),
        BackupError::Rejected("db_version")
    );
    // 类型与路径实际不符或路径不存在：
    assert_eq!(
        open_candidate(&ws, &dest, "bundle").unwrap_err(),
        BackupError::Rejected("not_bundle_dir")
    );
    assert_eq!(
        open_candidate(&ws, &db, "legacy").unwrap_err(),
        BackupError::Rejected("magic")
    );
    assert_eq!(
        open_candidate(&ws, &dir.join("nope.lcbackup"), "auto").unwrap_err(),
        BackupError::Rejected("candidate_missing")
    );
    let _ = std::fs::remove_dir_all(&dir);

    // 清单声明但包内缺失的载荷只记录为未随包存在，不拒绝整候选。
    let fx = write_bundle("missing-payload", current_version(), |_bundle| {
        vec![payload_entry("payload/missing-0000", b"12345")]
    });
    let ws2 = workspace(&fx.dir);
    let opened = open_candidate(&ws2, &fx.bundle, "bundle").unwrap();
    assert_eq!(opened.view.payload_count, 1);
    assert!(opened.payload_present.is_empty());
    // 目录包也可按 auto 识别。
    let auto = open_candidate(&ws2, &fx.bundle, "auto").unwrap();
    assert_eq!(auto.kind, CandidateKind::Bundle);
    let _ = std::fs::remove_dir_all(&fx.dir);
}

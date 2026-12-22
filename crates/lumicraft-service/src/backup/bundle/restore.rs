//! V3-26/2.2 · 目录包恢复预检与一次性确认票。
//!
//! 先验证实际格式与空间，把选择的内容读入目标卷私有暂存，逐条核验档库快照、清单与载荷：
//! 清单声明已携带的文件若未通过核验，整包失败；声明为外部或缺件的引用另显示状态。
//! 预检只产生展示摘要与一次性票；确认阶段只消费票指向的已验暂存，不重读用户选择路径。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use super::BundleError;
use super::package::{BundleManifest, MANIFEST_FILE, PREFERENCES_FILE, SNAPSHOT_FILE};

/// 单条载荷的核验状态（面向界面展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadCheck {
    /// 已随包携带且核验通过。
    Verified { path: String, bytes: u64 },
    /// 清单声明为外部引用，不随包携带。
    ExternalReference,
    /// 清单声明缺件。
    DeclaredMissing,
    /// 声明携带但核验失败（摘要不符或实际损坏）。
    Damaged,
}

/// 预检摘要，供界面逐条展示并一次性确认。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleCandidate {
    pub ticket: String,
    pub created_at: i64,
    pub db_version: u32,
    pub snapshot_digest: String,
    /// 当前档库记录数（来自快照 inspect），仅展示。
    pub variant_count: u64,
    pub project_count: u64,
    pub source_count: u64,
    pub checks: Vec<(String, PayloadCheck)>,
    pub has_preferences: bool,
    /// 固定影响说明：界面必须逐字展示。
    pub impact_notice: &'static str,
}

/// 完整备份恢复的固定影响说明。
pub const IMPACT_NOTICE: &str = "整库替换全部本机已保存的编辑（含项目外编辑），不合并；备份之后的编辑不会出现在恢复结果中；完成后应用退出，需重新打开。携带的原片放到你指定的 Finder 目录，未携带的依赖按身份重连。";

/// 一次性恢复票：绑定已验暂存、摘要与本次界面操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleTicket {
    pub id: String,
    pub created_at: i64,
    pub snapshot_digest: String,
    /// 校验通过的私有暂存快照路径。
    pub staged_snapshot: PathBuf,
    /// 已验证的载荷暂存目录（源为包内路径 → 暂存绝对位置）。
    pub staged_payload: Vec<(String, PathBuf)>,
    /// 偏好文件（如携带）。
    pub staged_preferences: Option<PathBuf>,
    pub issued_at_ms: u128,
    pub manifest: BundleManifest,
    /// 用户选择的来源包路径（仅提示，确认阶段不重读）。
    pub source_path: PathBuf,
}

/// 票有效期：超时后确认必须拒绝，用户需重新选择。
pub const TICKET_TTL: std::time::Duration = std::time::Duration::from_secs(180);

impl BundleTicket {
    #[must_use]
    pub fn is_expired(&self) -> bool {
        now_ms().saturating_sub(self.issued_at_ms) > TICKET_TTL.as_millis()
    }
}

#[must_use]
pub fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// 一次性票消费：ID 不符、过期或摘要不符都拒绝。
///
/// # Errors
///
/// 票缺失、过期或摘要不符返回 [`BundleError::Stale`]。
pub fn consume(
    ticket: Option<&BundleTicket>,
    id: &str,
    digest: &str,
) -> Result<BundleTicket, BundleError> {
    let ticket = ticket.ok_or(BundleError::Stale("no_ticket"))?;
    if ticket.id != id {
        return Err(BundleError::Stale("ticket_id"));
    }
    if ticket.is_expired() {
        return Err(BundleError::Stale("ticket_expired"));
    }
    if !ticket.snapshot_digest.eq_ignore_ascii_case(digest) {
        return Err(BundleError::Stale("ticket_digest"));
    }
    Ok(ticket.clone())
}

/// 预检选项：私有暂存目录与操作 ID 由调用方提供，便于仲裁与清理。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrecheckOptions {
    pub staging_dir: PathBuf,
    pub op_id: String,
    pub ticket_id: String,
}

/// 对一份目录包做只读预检，把已验内容拷入私有暂存并返回一次性票。
///
/// `candidate` 是用户选择的目录包；`staging_dir` 是目标卷私有暂存。逐项核验清单、快照与
/// 载荷；声明缺件与外部引用不阻断，声明携带但未通过核验的载荷使整包失败。
///
/// # Errors
///
/// 不是目录包、版本不兼容、清单非法、载荷损坏或快照摘要不符。
pub fn precheck(
    candidate: &Path,
    options: &PrecheckOptions,
) -> Result<(BundleCandidate, BundleTicket), BundleError> {
    // 1. 清单：实际格式与版本。
    if !candidate.is_dir() {
        return Err(BundleError::Incompatible("not_bundle_dir"));
    }
    let manifest_path = candidate.join(MANIFEST_FILE);
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .map_err(|_| BundleError::Incompatible("manifest_unreadable"))?;
    let manifest = BundleManifest::from_json(&manifest_text)
        .map_err(|e| BundleError::Incompatible(e.stage()))?;

    // 2. 暂存准备：本次操作独占子目录。
    std::fs::create_dir_all(&options.staging_dir)
        .map_err(|_| BundleError::Target("staging_dir"))?;
    let staging = options.staging_dir.join(&options.op_id);
    if staging.exists() {
        return Err(BundleError::Target("staging_exists"));
    }
    std::fs::create_dir_all(&staging).map_err(|_| BundleError::Target("staging_create"))?;

    let result = precheck_into(candidate, &staging, &manifest, options);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

fn precheck_into(
    candidate: &Path,
    staging: &Path,
    manifest: &BundleManifest,
    options: &PrecheckOptions,
) -> Result<(BundleCandidate, BundleTicket), BundleError> {
    // 快照：拷入暂存并核对字节摘要与长度。
    let snapshot_src = candidate.join(SNAPSHOT_FILE);
    let staged_snapshot = staging.join(SNAPSHOT_FILE);
    let (snapshot_digest, _) = copy_into(&snapshot_src, &staged_snapshot)?;
    if !snapshot_digest.eq_ignore_ascii_case(&manifest.snapshot_digest) {
        return Err(BundleError::Damaged("snapshot_digest"));
    }
    let actual_len = std::fs::metadata(&staged_snapshot)
        .map_err(|_| BundleError::Damaged("snapshot_meta"))?
        .len();
    if actual_len != manifest.snapshot_bytes {
        return Err(BundleError::Damaged("snapshot_length"));
    }

    // 快照结构与内容：schema + 关系检查；不可读/不兼容不激活。
    crate::backup::schema::validate_schema(&staged_snapshot)
        .map_err(|_| BundleError::Damaged("snapshot_schema"))?;
    let inspection = crate::backup::inspect::inspect(&staged_snapshot)
        .map_err(|_| BundleError::Damaged("snapshot_content"))?;

    // 载荷：逐项核验。声明携带的失败 → 整包失败；声明外部/缺件 → 记录状态。
    let mut staged_payload = Vec::new();
    let mut checks: Vec<(String, PayloadCheck)> = Vec::new();
    for entry in &manifest.payload {
        super::package::validate_payload_path(&entry.path)?;
        let src = candidate.join(&entry.path);
        let dest = staging.join(&entry.path);
        let (digest, bytes) =
            copy_into(&src, &dest).map_err(|_| BundleError::Damaged("payload_unreadable"))?;
        if bytes != entry.bytes
            || (entry.sha256.len() == 64 && !digest.eq_ignore_ascii_case(&entry.sha256))
        {
            checks.push((entry.path.clone(), PayloadCheck::Damaged));
            return Err(BundleError::Damaged("payload_digest"));
        }
        staged_payload.push((entry.path.clone(), dest));
        checks.push((
            entry.path.clone(),
            PayloadCheck::Verified {
                path: entry.path.clone(),
                bytes,
            },
        ));
    }
    for identity in &manifest.external {
        checks.push((identity.clone(), PayloadCheck::ExternalReference));
    }
    for identity in &manifest.missing {
        checks.push((identity.clone(), PayloadCheck::DeclaredMissing));
    }

    // 偏好：如携带则拷入暂存并核对可解析。
    let staged_preferences = if manifest.has_preferences {
        let src = candidate.join(PREFERENCES_FILE);
        let dest = staging.join(PREFERENCES_FILE);
        copy_into(&src, &dest)?;
        let text = std::fs::read_to_string(&dest)
            .map_err(|_| BundleError::Damaged("preferences_unreadable"))?;
        super::preferences::MigratablePreferences::from_json(&text)
            .map_err(|_| BundleError::Damaged("preferences_invalid"))?;
        Some(dest)
    } else {
        None
    };

    let candidate_summary = BundleCandidate {
        ticket: options.ticket_id.clone(),
        created_at: manifest.created_at,
        db_version: manifest.db_version,
        snapshot_digest: manifest.snapshot_digest.clone(),
        variant_count: inspection.variant_count,
        project_count: inspection.project_count,
        source_count: inspection.source_count,
        checks,
        has_preferences: manifest.has_preferences,
        impact_notice: IMPACT_NOTICE,
    };
    let ticket = BundleTicket {
        id: options.ticket_id.clone(),
        created_at: manifest.created_at,
        snapshot_digest: manifest.snapshot_digest.clone(),
        staged_snapshot,
        staged_payload,
        staged_preferences,
        issued_at_ms: now_ms(),
        manifest: manifest.clone(),
        source_path: candidate.to_path_buf(),
    };
    Ok((candidate_summary, ticket))
}

/// 拷入暂存并同时计算摘要，返回 (小写十六进制摘要, 字节数)。
fn copy_into(src: &Path, dest: &Path) -> Result<(String, u64), BundleError> {
    use sha2::{Digest, Sha256};
    let mut input = std::fs::File::open(src).map_err(|_| BundleError::Damaged("copy_open"))?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|_| BundleError::Target("copy_dir"))?;
    }
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|_| BundleError::Target("copy_create"))?;
    let mut hasher = Sha256::new();
    let mut bytes = 0_u64;
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        let n = input
            .read(&mut buf)
            .map_err(|_| BundleError::Damaged("copy_read"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|_| BundleError::Damaged("copy_write"))?;
        bytes = bytes
            .checked_add(n as u64)
            .ok_or(BundleError::Damaged("copy_overflow"))?;
    }
    out.sync_all()
        .map_err(|_| BundleError::Damaged("copy_sync"))?;
    let mut hex = String::with_capacity(64);
    for b in hasher.finalize() {
        let _ = write!(hex, "{b:02x}");
    }
    Ok((hex, bytes))
}

use std::io::{Read, Write};

/// 稳定序列化候选摘要，供界面展示。
///
/// # Errors
///
/// 序列化失败（当前定义下不会发生）。
pub fn candidate_to_json(candidate: &BundleCandidate) -> Result<String, BundleError> {
    let mut checks = Vec::new();
    for (identity, status) in &candidate.checks {
        let (kind, detail) = match status {
            PayloadCheck::Verified { path, bytes } => (
                "verified",
                format!(
                    "{{\"path\":\"{}\",\"bytes\":{}}}",
                    super::package::escape_for_json(path),
                    bytes
                ),
            ),
            PayloadCheck::ExternalReference => ("external", "{}".to_string()),
            PayloadCheck::DeclaredMissing => ("missing", "{}".to_string()),
            PayloadCheck::Damaged => ("damaged", "{}".to_string()),
        };
        checks.push(format!(
            "{{\"identity\":\"{}\",\"kind\":\"{}\",\"detail\":{}}}",
            super::package::escape_for_json(identity),
            kind,
            detail
        ));
    }
    Ok(format!(
        "{{\"ticket\":\"{}\",\"createdAt\":{},\"dbVersion\":{},\"snapshotDigest\":\"{}\",\"variantCount\":{},\"projectCount\":{},\"sourceCount\":{},\"checks\":[{}],\"hasPreferences\":{},\"impactNotice\":\"{}\"}}",
        super::package::escape_for_json(&candidate.ticket),
        candidate.created_at,
        candidate.db_version,
        candidate.snapshot_digest,
        candidate.variant_count,
        candidate.project_count,
        candidate.source_count,
        checks.join(","),
        candidate.has_preferences,
        super::package::escape_for_json(candidate.impact_notice),
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::backup::bundle::package::{BUNDLE_FORMAT_VERSION, PayloadEntry};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-restore-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn minimal_db(path: &Path) {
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
             CREATE TABLE layout_confirmed_document (content_id TEXT, variant_id TEXT, revision INTEGER, document_schema INTEGER, document TEXT, created_at INTEGER);
             CREATE TABLE generative_config (service TEXT, enabled INTEGER, model TEXT, updated_at INTEGER);
             CREATE TABLE generative_object (object_id TEXT, kind TEXT, width INTEGER, height INTEGER, chunk_size INTEGER, chunks_x INTEGER, chunks_y INTEGER, pixel_format TEXT, content_id TEXT, provider TEXT, model TEXT, request_id TEXT, provenance TEXT, created_at INTEGER);
             CREATE TABLE generative_chunk (object_id TEXT, chunk_x INTEGER, chunk_y INTEGER, codec TEXT, raw_len INTEGER, data BLOB);
             CREATE TABLE style_meta (kind TEXT, resource_id TEXT, favorite INTEGER, display_name TEXT, source_note TEXT, import_report TEXT, created_at INTEGER);",
        )
        .unwrap();
        drop(conn);
    }

    struct Fixture {
        bundle: PathBuf,
        staging: PathBuf,
        snapshot_digest: String,
    }

    fn fixture(tag: &str) -> Fixture {
        let dir = temp(tag);
        let bundle = dir.join("backup.bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        let db = bundle.join(SNAPSHOT_FILE);
        minimal_db(&db);
        let digest = super::super::super::file_sha256(&db).unwrap();
        let bytes = std::fs::metadata(&db).unwrap().len();
        let manifest = BundleManifest {
            format: BUNDLE_FORMAT_VERSION,
            created_at: 100,
            snapshot_digest: digest.clone(),
            snapshot_bytes: bytes,
            db_version: 15,
            payload: vec![],
            external: vec!["ext-identity".to_string()],
            missing: vec!["miss-identity".to_string()],
            has_preferences: false,
        };
        std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
        Fixture {
            bundle,
            staging: temp(&format!("{tag}-stage")),
            snapshot_digest: digest,
        }
    }

    fn options(f: &Fixture, id: &str) -> PrecheckOptions {
        PrecheckOptions {
            staging_dir: f.staging.clone(),
            op_id: format!("op-{id}"),
            ticket_id: format!("t-{id}"),
        }
    }

    #[test]
    fn precheck_valid_bundle_issues_ticket() {
        let f = fixture("valid");
        let o = options(&f, "valid");
        let (candidate, ticket) = precheck(&f.bundle, &o).unwrap();
        assert_eq!(candidate.snapshot_digest, f.snapshot_digest);
        assert!(
            candidate
                .checks
                .iter()
                .any(|(_, c)| *c == PayloadCheck::ExternalReference)
        );
        assert!(
            candidate
                .checks
                .iter()
                .any(|(_, c)| *c == PayloadCheck::DeclaredMissing)
        );
        assert_eq!(ticket.snapshot_digest, f.snapshot_digest);
        assert!(ticket.staged_snapshot.exists());
        let json = candidate_to_json(&candidate).unwrap();
        assert!(json.contains("\"ticket\":\"t-valid\""));
        assert!(json.contains("\"kind\":\"external\""));
    }

    #[test]
    fn damaged_snapshot_is_rejected() {
        let f = fixture("damage");
        // 篡改快照一个字节，摘要不符。
        let db = f.bundle.join(SNAPSHOT_FILE);
        let mut bytes = std::fs::read(&db).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xFF;
        std::fs::write(&db, bytes).unwrap();
        let o = options(&f, "damage");
        assert_eq!(
            precheck(&f.bundle, &o).unwrap_err(),
            BundleError::Damaged("snapshot_digest")
        );
    }

    #[test]
    fn non_bundle_directory_is_incompatible() {
        let dir = temp("notbundle");
        let o = PrecheckOptions {
            staging_dir: dir.join("stage"),
            op_id: "op".into(),
            ticket_id: "t".into(),
        };
        // 普通目录没有清单，按清单不可读拒绝；非目录路径按 not_bundle_dir 拒绝。
        assert_eq!(
            precheck(&dir, &o).unwrap_err(),
            BundleError::Incompatible("manifest_unreadable")
        );
        let file = dir.join("plain.txt");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(
            precheck(&file, &o).unwrap_err(),
            BundleError::Incompatible("not_bundle_dir")
        );
    }

    #[test]
    fn declared_payload_mismatch_fails_whole_bundle() {
        let f = fixture("payload");
        // 在清单里声明一个载荷，但包内缺失该文件。
        let manifest_path = f.bundle.join(MANIFEST_FILE);
        let mut manifest =
            BundleManifest::from_json(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
        manifest.payload.push(PayloadEntry {
            path: "payload/lut-0000".into(),
            bytes: 4,
            sha256: f.snapshot_digest.clone(),
        });
        std::fs::write(&manifest_path, manifest.to_json().unwrap()).unwrap();
        let o = options(&f, "payload");
        assert_eq!(
            precheck(&f.bundle, &o).unwrap_err(),
            BundleError::Damaged("payload_unreadable")
        );
    }

    #[test]
    fn ticket_consume_rejects_mismatch_and_expiry() {
        let f = fixture("ticket");
        let o = options(&f, "ticket");
        let (_c, ticket) = precheck(&f.bundle, &o).unwrap();
        assert_eq!(
            consume(Some(&ticket), "t-ticket", &f.snapshot_digest)
                .unwrap()
                .id,
            ticket.id
        );
        assert!(consume(Some(&ticket), "wrong", &f.snapshot_digest).is_err());
        let expired = BundleTicket {
            issued_at_ms: now_ms() - TICKET_TTL.as_millis() - 1000,
            ..ticket.clone()
        };
        assert_eq!(
            consume(Some(&expired), "t-ticket", &f.snapshot_digest).unwrap_err(),
            BundleError::Stale("ticket_expired")
        );
    }
}

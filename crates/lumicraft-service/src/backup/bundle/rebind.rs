//! V3-26/2.3 · 候选库原片与受管素材重绑定。
//!
//! 恢复时把携带的原片副本放到用户选定的 Finder 目录（应用数据不接管），并在**候选库副本**
//! 上批量应用路径映射：只更新定位，保留排序、来源 ID、版本/修订、RAW 与 JPEG 各自身份和
//! 对象摘要。同名异内容、尚未核验的文件保持原引用；部分离线配对不误接。
//!
//! 本模块作用于暂存的候选 SQLite 副本，不碰活跃档库；事务内任一冲突整份退回，
//! 由 2.4 的切换流程在确认后原子安装。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, TransactionBehavior, params};

use super::BundleError;

/// 一条原片重绑定映射：旧字节身份 → 新位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginalMapping {
    /// 旧路径的原生字节（与档库 BLOB 一致）。
    pub old_path: Vec<u8>,
    /// 字节摘要（内容身份）。
    pub sha256: String,
    /// 新位置的原生字节。携带原片复制到此位置并核验后映射。
    pub new_path: Vec<u8>,
    /// 该映射是否已有可核验的新文件（false 表示仍离线，保持原引用）。
    pub verified: bool,
}

/// 重绑定选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebindOptions {
    /// 携带原片的落地根目录（本次专属 Finder 子目录）。
    pub originals_dir: PathBuf,
    /// 是否把携带的原片复制到 `originals_dir`。
    pub copy_originals: bool,
}

/// 重绑定报告：按表统计迁移行数与跳过的离线项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebindReport {
    pub photo_source_rows: u64,
    pub photo_edit_rows: u64,
    pub project_member_rows: u64,
    pub photo_set_member_rows: u64,
    pub pair_group_rows: u64,
    pub photo_mark_rows: u64,
    /// 因未核验/缺件而保持原引用的映射数。
    pub skipped_unverified: u64,
}

impl RebindReport {
    #[must_use]
    pub fn total_rows(&self) -> u64 {
        self.photo_source_rows
            + self.photo_edit_rows
            + self.project_member_rows
            + self.photo_set_member_rows
            + self.pair_group_rows
            + self.photo_mark_rows
    }
}

/// 为携带的原片在目标目录准备可辨认的落点，避免同名、大小写与重复内容冲突。
///
/// 落点名由摘要前缀 + 序号组成，扩展名沿用旧路径；同一摘要只落一份。
#[must_use]
pub fn plan_original_destination(
    originals_dir: &Path,
    sha256: &str,
    old_path: &[u8],
    ordinal: usize,
) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let old = Path::new(std::ffi::OsStr::from_bytes(old_path));
    let ext = old
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let prefix: String = sha256
        .chars()
        .take(16)
        .collect::<String>()
        .to_ascii_lowercase();
    originals_dir.join(format!("{prefix}-{ordinal:04}{ext}"))
}

/// 在候选库上批量应用原片重绑定。
///
/// `mappings` 中 `verified=false` 的项被跳过（保持原引用），计入 `skipped_unverified`。
/// 每条映射按 (旧路径, 摘要) 精确匹配更新各表路径列；摘要列不动，保证内容身份不变。
/// 同名异内容因摘要不匹配天然不更新；目标路径被其他绑定占用时整份退回。
///
/// # Errors
///
/// 候选库不可写、目标路径冲突或事务失败。
pub fn rebind_originals(
    candidate_db: &Path,
    mappings: &[OriginalMapping],
) -> Result<RebindReport, BundleError> {
    let mut conn = Connection::open(candidate_db).map_err(|_| BundleError::Scan("rebind_open"))?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| BundleError::Scan("rebind_begin"))?;

    let mut report = RebindReport {
        photo_source_rows: 0,
        photo_edit_rows: 0,
        project_member_rows: 0,
        photo_set_member_rows: 0,
        pair_group_rows: 0,
        photo_mark_rows: 0,
        skipped_unverified: 0,
    };
    for mapping in mappings {
        if !mapping.verified {
            report.skipped_unverified += 1;
            continue;
        }
        // 目标路径不得被另一条不同摘要的绑定占用（同摘要复用是幂等的）。
        assert_target_free(&tx, &mapping.new_path, &mapping.sha256)?;

        report.photo_source_rows +=
            tx.execute(
                "UPDATE photo_source SET source_path = ?1
                  WHERE source_path = ?2 AND source_sha256 = ?3",
                params![mapping.new_path, mapping.old_path, mapping.sha256],
            )
            .map_err(|_| BundleError::Scan("rebind_source"))? as u64;
        report.photo_edit_rows +=
            tx.execute(
                "UPDATE photo_edit SET source_path = ?1
                  WHERE source_path = ?2 AND source_sha256 = ?3",
                params![mapping.new_path, mapping.old_path, mapping.sha256],
            )
            .map_err(|_| BundleError::Scan("rebind_edit"))? as u64;
        report.project_member_rows +=
            tx.execute(
                "UPDATE project_member SET path_bytes = ?1
                  WHERE path_bytes = ?2 AND expected_sha256 = ?3",
                params![mapping.new_path, mapping.old_path, mapping.sha256],
            )
            .map_err(|_| BundleError::Scan("rebind_project_member"))? as u64;
        report.photo_set_member_rows +=
            tx.execute(
                "UPDATE photo_set_member SET path_bytes = ?1
                  WHERE path_bytes = ?2 AND expected_sha256 = ?3",
                params![mapping.new_path, mapping.old_path, mapping.sha256],
            )
            .map_err(|_| BundleError::Scan("rebind_set_member"))? as u64;
        // 配对表两列都可能有绑定：按各自摘要精确更新。
        report.pair_group_rows +=
            tx.execute(
                "UPDATE pair_group SET raw_path = ?1
                  WHERE raw_path = ?2 AND raw_sha256 = ?3",
                params![mapping.new_path, mapping.old_path, mapping.sha256],
            )
            .map_err(|_| BundleError::Scan("rebind_pair_raw"))? as u64;
        report.pair_group_rows +=
            tx.execute(
                "UPDATE pair_group SET jpeg_path = ?1
                  WHERE jpeg_path = ?2 AND jpeg_sha256 = ?3",
                params![mapping.new_path, mapping.old_path, mapping.sha256],
            )
            .map_err(|_| BundleError::Scan("rebind_pair_jpeg"))? as u64;
        report.photo_mark_rows +=
            tx.execute(
                "UPDATE photo_mark SET path_bytes = ?1
                  WHERE path_bytes = ?2 AND source_sha256 = ?3",
                params![mapping.new_path, mapping.old_path, mapping.sha256],
            )
            .map_err(|_| BundleError::Scan("rebind_mark"))? as u64;
    }

    tx.commit()
        .map_err(|_| BundleError::Scan("rebind_commit"))?;
    Ok(report)
}

/// 目标路径占用核对：若已被不同摘要占用则拒绝；相同摘要视为幂等复用。
fn assert_target_free(
    tx: &rusqlite::Transaction<'_>,
    new_path: &[u8],
    sha256: &str,
) -> Result<(), BundleError> {
    let checks = [
        ("photo_source", "source_path", "source_sha256"),
        ("photo_edit", "source_path", "source_sha256"),
        ("project_member", "path_bytes", "expected_sha256"),
        ("photo_set_member", "path_bytes", "expected_sha256"),
        ("pair_group", "raw_path", "raw_sha256"),
        ("pair_group", "jpeg_path", "jpeg_sha256"),
        ("photo_mark", "path_bytes", "source_sha256"),
    ];
    for (table, path_col, sha_col) in checks {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE {path_col} = ?1 AND {sha_col} <> ?2");
        let count: i64 = tx
            .query_row(&sql, params![new_path, sha256], |row| row.get(0))
            .map_err(|_| BundleError::Scan("rebind_target_probe"))?;
        if count > 0 {
            return Err(BundleError::Target("rebind_target_occupied"));
        }
    }
    Ok(())
}

/// 核验一组候选原片文件：按摘要确认，返回哪些映射可标记为 `verified`。
///
/// 只读取并计算摘要，不移动文件；离线或缺件的映射保持未核验。
#[must_use]
pub fn verify_originals(
    source_dir: &Path,
    mappings: &[(Vec<u8>, String)],
) -> BTreeMap<String, bool> {
    use std::os::unix::ffi::OsStrExt;
    let mut out = BTreeMap::new();
    for (path_bytes, sha) in mappings {
        let path = Path::new(std::ffi::OsStr::from_bytes(path_bytes));
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            source_dir.join(path)
        };
        let ok =
            super::super::file_sha256(&full).is_ok_and(|digest| digest.eq_ignore_ascii_case(sha));
        out.insert(sha.clone(), ok);
    }
    out
}

/// 稳定序列化报告，供界面展示"已接回多少、哪些仍离线"。
///
/// # Errors
///
/// 序列化失败（当前定义下不会发生）。
pub fn report_to_json(report: &RebindReport) -> Result<String, BundleError> {
    Ok(format!(
        "{{\"photoSource\":{},\"photoEdit\":{},\"projectMember\":{},\"photoSetMember\":{},\"pairGroup\":{},\"photoMark\":{},\"skippedUnverified\":{}}}",
        report.photo_source_rows,
        report.photo_edit_rows,
        report.project_member_rows,
        report.photo_set_member_rows,
        report.pair_group_rows,
        report.photo_mark_rows,
        report.skipped_unverified
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-rebind-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn candidate_db(dir: &Path) -> PathBuf {
        let db = dir.join("candidate.sqlite3");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE photo_source (source_id INTEGER PRIMARY KEY, source_path BLOB, source_sha256 TEXT, current_variant_id TEXT DEFAULT '');
             CREATE TABLE photo_edit (photo_id INTEGER PRIMARY KEY, source_id INTEGER, source_path BLOB, source_sha256 TEXT, variant_id TEXT, variant_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, image_versions TEXT, document TEXT, updated_at INTEGER);
             CREATE TABLE project_member (project_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, rel_path BLOB, starred INTEGER);
             CREATE TABLE photo_set_member (set_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, variant_id TEXT, rel_path BLOB);
             CREATE TABLE pair_group (pair_id TEXT, raw_path BLOB, raw_sha256 TEXT, jpeg_path BLOB, jpeg_sha256 TEXT, shared_flag INTEGER, edit_source TEXT, revision INTEGER, created_at INTEGER);
             CREATE TABLE photo_mark (path_bytes BLOB, source_sha256 TEXT, flag INTEGER, revision INTEGER, updated_at INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photo_source VALUES (1, ?1, 'sha-1', 'v1')",
            [b"/old/photo.jpg".as_slice()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photo_edit VALUES (1, 1, ?1, 'sha-1', 'v1', 'n', 3, 'tok', 1, '', '', 0)",
            [b"/old/photo.jpg".as_slice()],
        )
        .unwrap();
        drop(conn);
        db
    }

    #[test]
    fn rebinds_verified_mapping_and_preserves_identity() {
        let dir = temp("ok");
        let db = candidate_db(&dir);
        let mapping = OriginalMapping {
            old_path: b"/old/photo.jpg".to_vec(),
            sha256: "sha-1".to_string(),
            new_path: b"/new/photo.jpg".to_vec(),
            verified: true,
        };
        let report = rebind_originals(&db, &[mapping]).unwrap();
        assert_eq!(report.photo_source_rows, 1);
        assert_eq!(report.photo_edit_rows, 1);
        assert_eq!(report.total_rows(), 2);

        let conn = Connection::open(&db).unwrap();
        let (path, sha, variant): (Vec<u8>, String, String) = conn
            .query_row(
                "SELECT source_path, source_sha256, current_variant_id FROM photo_source",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(path, b"/new/photo.jpg");
        assert_eq!(sha, "sha-1");
        assert_eq!(variant, "v1");
        let revision: i64 = conn
            .query_row("SELECT revision FROM photo_edit", [], |r| r.get(0))
            .unwrap();
        assert_eq!(revision, 3, "修订身份不变");
    }

    #[test]
    fn unverified_mapping_is_skipped() {
        let dir = temp("skip");
        let db = candidate_db(&dir);
        let mapping = OriginalMapping {
            old_path: b"/old/photo.jpg".to_vec(),
            sha256: "sha-1".to_string(),
            new_path: b"/new/photo.jpg".to_vec(),
            verified: false,
        };
        let report = rebind_originals(&db, &[mapping]).unwrap();
        assert_eq!(report.skipped_unverified, 1);
        assert_eq!(report.total_rows(), 0);
        let conn = Connection::open(&db).unwrap();
        let path: Vec<u8> = conn
            .query_row("SELECT source_path FROM photo_source", [], |r| r.get(0))
            .unwrap();
        assert_eq!(path, b"/old/photo.jpg");
    }

    #[test]
    fn target_occupied_by_other_digest_is_rejected() {
        let dir = temp("conflict");
        let db = candidate_db(&dir);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO photo_source VALUES (2, ?1, 'sha-other', '')",
                [b"/new/photo.jpg".as_slice()],
            )
            .unwrap();
        }
        let mapping = OriginalMapping {
            old_path: b"/old/photo.jpg".to_vec(),
            sha256: "sha-1".to_string(),
            new_path: b"/new/photo.jpg".to_vec(),
            verified: true,
        };
        assert_eq!(
            rebind_originals(&db, &[mapping]).unwrap_err(),
            BundleError::Target("rebind_target_occupied")
        );
    }

    #[test]
    fn destination_names_avoid_collisions() {
        let dir = temp("dest");
        let a = plan_original_destination(&dir, "abcdef0123456789", b"/x/one.JPG", 0);
        let b = plan_original_destination(&dir, "abcdef0123456789", b"/y/two.jpg", 1);
        assert_ne!(a, b);
        assert!(a.to_string_lossy().ends_with(".jpg"), "扩展名小写");
    }

    #[test]
    fn verify_originals_checks_digest() {
        let dir = temp("verify");
        let file = dir.join("p.jpg");
        std::fs::write(&file, b"photo-bytes").unwrap();
        let digest = super::super::super::file_sha256(&file).unwrap();
        let mappings = vec![(b"p.jpg".to_vec(), digest.clone())];
        let result = verify_originals(&dir, &mappings);
        assert_eq!(result.get(&digest), Some(&true));
    }
}

//! V3-05/3.2 · RAW + JPEG 配对关系、共享标记与解除记录的持久化。
//!
//! 身份只用**已验源的绑定**（规范路径原生字节 + 内容摘要），文件名/目录不进身份。
//! 一份配对占一条 `pair_group`，两侧绑定各自唯一；共享标记与续修来源随配对存，
//! 解除配对写 `pair_exclusion` 防止重扫自动重合。所有写都在同一 `BEGIN IMMEDIATE`
//! 事务内条件更新，`revision` 做乐观锁，冲突整笔退回、不产生半状态。

use std::path::PathBuf;

use rusqlite::OptionalExtension;

use super::{Archive, ArchiveError, SourceBinding};

/// 配对表 + 解除记录表 + 索引，幂等可重复执行（v12 迁移与同版本补齐共用）。
pub(crate) const PAIRING_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS pair_group (
     pair_id TEXT PRIMARY KEY,
     raw_path BLOB NOT NULL,
     raw_sha256 TEXT NOT NULL COLLATE NOCASE,
     jpeg_path BLOB NOT NULL,
     jpeg_sha256 TEXT NOT NULL COLLATE NOCASE,
     shared_flag INTEGER NOT NULL DEFAULT 0,
     edit_source TEXT NOT NULL DEFAULT '',
     revision INTEGER NOT NULL DEFAULT 1,
     created_at INTEGER NOT NULL
 );
 CREATE INDEX IF NOT EXISTS pair_group_raw ON pair_group (raw_sha256);
 CREATE INDEX IF NOT EXISTS pair_group_jpeg ON pair_group (jpeg_sha256);
 CREATE TABLE IF NOT EXISTS pair_exclusion (
     raw_sha256 TEXT NOT NULL COLLATE NOCASE,
     jpeg_sha256 TEXT NOT NULL COLLATE NOCASE,
     created_at INTEGER NOT NULL,
     PRIMARY KEY (raw_sha256, jpeg_sha256)
 );";

/// 共享标记：与清单一致的四态，0＝未标记。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i64)]
pub enum SharedFlag {
    #[default]
    None = 0,
    Picked = 1,
    Selected = 2,
    Rejected = 3,
}

impl SharedFlag {
    pub(crate) fn from_i64(v: i64) -> Self {
        match v {
            1 => Self::Picked,
            2 => Self::Selected,
            3 => Self::Rejected,
            _ => Self::None,
        }
    }
}

/// 一条持久化配对。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairGroupRecord {
    pub pair_id: String,
    pub raw: SourceBinding,
    pub jpeg: SourceBinding,
    pub shared_flag: SharedFlag,
    /// 已确认的续修来源：`"raw"` / `"jpeg"` / 空（尚无续修记录）。
    pub edit_source: String,
    pub revision: u64,
    pub created_at: i64,
}

/// 新建配对输入（两侧须已正式验源）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPairGroup {
    pub pair_id: String,
    pub raw: SourceBinding,
    pub jpeg: SourceBinding,
    pub shared_flag: SharedFlag,
}

/// 条件写结果：`revision` 冲突或关系已变时返回 `false`，调用方保留原状重试。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairWrite {
    Ok { revision: u64 },
    Conflict,
}

fn path_bytes(binding: &SourceBinding) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    binding.canonical_path.as_os_str().as_bytes().to_vec()
}

fn binding_from_row(row: &rusqlite::Row<'_>, raw: bool) -> rusqlite::Result<SourceBinding> {
    use std::os::unix::ffi::OsStrExt;
    let (path_idx, sha_idx) = if raw { (1, 2) } else { (3, 4) };
    let bytes: Vec<u8> = row.get(path_idx)?;
    let sha: String = row.get(sha_idx)?;
    Ok(SourceBinding::new(
        PathBuf::from(std::ffi::OsStr::from_bytes(&bytes)),
        sha,
    ))
}

impl Archive {
    /// 任一路径是否已是某条已确认配对的一侧（候选建议据此让位，单侧在场同样优先）。
    ///
    /// # Errors
    ///
    /// 档库连接或查询失败时返回错误。
    pub fn pair_confirmed_for_paths(
        &self,
        raw_path: &std::path::Path,
        jpeg_path: &std::path::Path,
    ) -> Result<bool, ArchiveError> {
        use std::os::unix::ffi::OsStrExt;
        let conn = self.connection()?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pair_group
                  WHERE raw_path = ?1 OR jpeg_path = ?1 OR raw_path = ?2 OR jpeg_path = ?2",
                rusqlite::params![
                    raw_path.as_os_str().as_bytes(),
                    jpeg_path.as_os_str().as_bytes()
                ],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("pair_confirmed_paths"))?;
        Ok(count > 0)
    }

    /// 是否已有解除配对排除记录（有才需要为候选计算摘要核对）。
    ///
    /// # Errors
    ///
    /// 档库连接或查询失败时返回错误。
    pub fn has_pair_exclusions(&self) -> Result<bool, ArchiveError> {
        let conn = self.connection()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM pair_exclusion", [], |row| row.get(0))
            .map_err(|_| ArchiveError::Write("pair_exclusions_count"))?;
        Ok(count > 0)
    }

    /// 记录配对的续修侧（raw/jpeg），不推进配对修订：换侧保留共享标记及其撤回资格。
    ///
    /// # Errors
    ///
    /// 档库连接或更新失败时返回错误；非法侧名返回拒绝。
    pub fn record_pair_edit_source(
        &self,
        pair_id: &str,
        edit_source: &str,
    ) -> Result<bool, ArchiveError> {
        if edit_source != "raw" && edit_source != "jpeg" {
            return Err(ArchiveError::Rejected);
        }
        let conn = self.connection()?;
        let changed = conn
            .execute(
                "UPDATE pair_group SET edit_source = ?2 WHERE pair_id = ?1",
                rusqlite::params![pair_id, edit_source],
            )
            .map_err(|_| ArchiveError::Write("pair_edit_source"))?;
        Ok(changed == 1)
    }

    /// 按配对 ID 读回一条持久化配对（标记提交核对绑定与修订用）。
    ///
    /// # Errors
    ///
    /// 档库连接或查询失败时返回错误。
    pub fn load_pair_by_id(&self, pair_id: &str) -> Result<Option<PairGroupRecord>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT pair_id, raw_path, raw_sha256, jpeg_path, jpeg_sha256,
                    shared_flag, edit_source, revision, created_at
               FROM pair_group WHERE pair_id = ?1",
            [pair_id],
            |row| {
                Ok(PairGroupRecord {
                    pair_id: row.get(0)?,
                    raw: binding_from_row(row, true)?,
                    jpeg: binding_from_row(row, false)?,
                    shared_flag: SharedFlag::from_i64(row.get::<_, i64>(5)?),
                    edit_source: row.get(6)?,
                    revision: u64::try_from(row.get::<_, i64>(7)?).unwrap_or(u64::MAX),
                    created_at: row.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|_| ArchiveError::Write("pair_load_by_id"))
    }

    /// 按任一侧摘要找配对（用于配对续修与共享标记）。未找到返回 `None`。
    ///
    /// # Errors
    ///
    /// 档库连接或查询失败时返回错误。
    pub fn load_pair_by_sha(&self, sha: &str) -> Result<Option<PairGroupRecord>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT pair_id, raw_path, raw_sha256, jpeg_path, jpeg_sha256,
                    shared_flag, edit_source, revision, created_at
               FROM pair_group WHERE raw_sha256 = ?1 OR jpeg_sha256 = ?1 LIMIT 1",
            [sha],
            |row| {
                Ok(PairGroupRecord {
                    pair_id: row.get(0)?,
                    raw: binding_from_row(row, true)?,
                    jpeg: binding_from_row(row, false)?,
                    shared_flag: SharedFlag::from_i64(row.get::<_, i64>(5)?),
                    edit_source: row.get(6)?,
                    revision: u64::try_from(row.get::<_, i64>(7)?).unwrap_or(u64::MAX),
                    created_at: row.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|_| ArchiveError::Write("pair_load"))
    }

    /// 是否已记录这对的解除排除。刷新重扫据此不自动重合。
    ///
    /// # Errors
    ///
    /// 档库连接或查询失败时返回错误。
    pub fn is_pair_excluded(&self, raw_sha: &str, jpeg_sha: &str) -> Result<bool, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT 1 FROM pair_exclusion
              WHERE (raw_sha256 = ?1 AND jpeg_sha256 = ?2)
                 OR (raw_sha256 = ?2 AND jpeg_sha256 = ?1)",
            rusqlite::params![raw_sha, jpeg_sha],
            |_| Ok(()),
        )
        .optional()
        .map(|v| v.is_some())
        .map_err(|_| ArchiveError::Write("pair_excluded_read"))
    }

    /// 新建配对：两侧绑定与已有关系/排除记录在同一事务核对，冲突整笔退回。
    ///
    /// # Errors
    ///
    /// 档库连接或事务失败时返回错误；关系冲突返回 [`PairWrite::Conflict`]。
    pub fn create_pair(&self, input: &NewPairGroup, now: i64) -> Result<PairWrite, ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("pair_create_begin"))?;
        let raw_sha = &input.raw.sha256;
        let jpeg_sha = &input.jpeg.sha256;
        // 任一侧已属于别的配对，或这对已解除 → 不新建。
        let occupied: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM pair_group
                  WHERE raw_sha256 = ?1 OR jpeg_sha256 = ?1
                     OR raw_sha256 = ?2 OR jpeg_sha256 = ?2",
                rusqlite::params![raw_sha, jpeg_sha],
                |r| r.get(0),
            )
            .unwrap_or(1);
        let excluded: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM pair_exclusion
                  WHERE (raw_sha256 = ?1 AND jpeg_sha256 = ?2)
                     OR (raw_sha256 = ?2 AND jpeg_sha256 = ?1)",
                rusqlite::params![raw_sha, jpeg_sha],
                |r| r.get(0),
            )
            .unwrap_or(1);
        if occupied > 0 || excluded > 0 {
            let _ = tx.rollback();
            return Ok(PairWrite::Conflict);
        }
        let flag = input.shared_flag as i64;
        let result = tx.execute(
            "INSERT INTO pair_group
                (pair_id, raw_path, raw_sha256, jpeg_path, jpeg_sha256,
                 shared_flag, edit_source, revision, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', 1, ?7)",
            rusqlite::params![
                input.pair_id,
                path_bytes(&input.raw),
                raw_sha,
                path_bytes(&input.jpeg),
                jpeg_sha,
                flag,
                now,
            ],
        );
        if result.is_err() {
            let _ = tx.rollback();
            return Ok(PairWrite::Conflict);
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("pair_create_commit"))?;
        Ok(PairWrite::Ok { revision: 1 })
    }

    /// 条件更新共享标记、续修来源或解除配对。任一字段变化都同事务写、递增 revision。
    /// `edit_source` 传 `Some` 表示设置，`None` 表示不改；`unpair` 为真时解除并写排除。
    ///
    /// # Errors
    ///
    /// 档库连接或事务失败时返回错误；版本冲突返回 [`PairWrite::Conflict`]。
    #[allow(
        clippy::too_many_arguments,
        reason = "条件写字段与守卫显式展开，避免结构体歧义"
    )]
    pub fn update_pair(
        &self,
        pair_id: &str,
        expected_revision: u64,
        shared_flag: Option<SharedFlag>,
        edit_source: Option<&str>,
        unpair: bool,
        now: i64,
    ) -> Result<PairWrite, ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("pair_update_begin"))?;
        let current: Option<(String, String, i64)> = tx
            .query_row(
                "SELECT raw_sha256, jpeg_sha256, revision FROM pair_group WHERE pair_id = ?1",
                [pair_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("pair_update_read"))?;
        let Some((raw_sha, jpeg_sha, rev)) = current else {
            let _ = tx.rollback();
            return Ok(PairWrite::Conflict);
        };
        if u64::try_from(rev).unwrap_or(u64::MAX) != expected_revision {
            let _ = tx.rollback();
            return Ok(PairWrite::Conflict);
        }
        let next_revision = expected_revision.saturating_add(1);
        if unpair {
            if let Err(e) = tx.execute(
                "INSERT OR REPLACE INTO pair_exclusion (raw_sha256, jpeg_sha256, created_at)
                 VALUES (?1, ?2, ?3)",
                rusqlite::params![raw_sha, jpeg_sha, now],
            ) {
                let _ = tx.rollback();
                return Err(e).map_err(|_| ArchiveError::Write("pair_exclusion_write"));
            }
            if let Err(e) = tx.execute("DELETE FROM pair_group WHERE pair_id = ?1", [pair_id]) {
                let _ = tx.rollback();
                return Err(e).map_err(|_| ArchiveError::Write("pair_delete"));
            }
        } else {
            let flag = shared_flag.map_or(-1, |f| f as i64);
            if let Err(e) = tx.execute(
                "UPDATE pair_group SET
                    shared_flag = CASE WHEN ?2 < 0 THEN shared_flag ELSE ?2 END,
                    edit_source = COALESCE(?3, edit_source),
                    revision = ?4
                 WHERE pair_id = ?1",
                rusqlite::params![
                    pair_id,
                    flag,
                    edit_source,
                    i64::try_from(next_revision).unwrap_or(i64::MAX)
                ],
            ) {
                let _ = tx.rollback();
                return Err(e).map_err(|_| ArchiveError::Write("pair_update_exec"));
            }
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("pair_update_commit"))?;
        Ok(PairWrite::Ok {
            revision: next_revision,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn dir() -> std::path::PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("lumicraft-pair-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn binding(dir: &std::path::Path, name: &str, sha: &str) -> SourceBinding {
        SourceBinding::new(dir.join(name), sha)
    }

    fn input(raw: SourceBinding, jpeg: SourceBinding) -> NewPairGroup {
        NewPairGroup {
            pair_id: "pair-1".into(),
            raw,
            jpeg,
            shared_flag: SharedFlag::None,
        }
    }

    #[test]
    fn create_and_load_pair_by_either_binding() {
        let d = dir();
        let a = Archive::open(&d).unwrap();
        let raw = binding(&d, "a.NEF", "rawhash");
        let jpeg = binding(&d, "a.JPG", "jpeghash");
        assert_eq!(
            a.create_pair(&input(raw.clone(), jpeg.clone()), 100),
            Ok(PairWrite::Ok { revision: 1 })
        );

        let by_raw = a.load_pair_by_sha("rawhash").unwrap().expect("按 RAW 查到");
        let by_jpeg = a
            .load_pair_by_sha("jpeghash")
            .unwrap()
            .expect("按 JPEG 查到");
        assert_eq!(by_raw.pair_id, "pair-1");
        assert_eq!(by_jpeg.pair_id, "pair-1");
        assert_eq!(by_raw.raw, raw);
        assert_eq!(by_raw.jpeg, jpeg);
    }

    #[test]
    fn conditional_update_bumps_revision_and_rejects_stale() {
        let d = dir();
        let a = Archive::open(&d).unwrap();
        let raw = binding(&d, "a.NEF", "rawhash");
        let jpeg = binding(&d, "a.JPG", "jpeghash");
        a.create_pair(&input(raw, jpeg), 100).unwrap();

        // 共享标记随 revision 走
        assert_eq!(
            a.update_pair("pair-1", 1, Some(SharedFlag::Selected), None, false, 101),
            Ok(PairWrite::Ok { revision: 2 })
        );
        // 续修来源单独写，标记不变
        assert_eq!(
            a.update_pair("pair-1", 2, None, Some("raw"), false, 102),
            Ok(PairWrite::Ok { revision: 3 })
        );
        let rec = a.load_pair_by_sha("rawhash").unwrap().unwrap();
        assert_eq!(rec.shared_flag, SharedFlag::Selected);
        assert_eq!(rec.edit_source, "raw");
        assert_eq!(rec.revision, 3);
        // 过期 revision 被拒，状态不变
        assert_eq!(
            a.update_pair("pair-1", 1, Some(SharedFlag::Rejected), None, false, 103),
            Ok(PairWrite::Conflict)
        );
        assert_eq!(
            a.load_pair_by_sha("rawhash").unwrap().unwrap().shared_flag,
            SharedFlag::Selected
        );
    }

    #[test]
    fn unpair_writes_exclusion_and_recreate_conflicts() {
        let d = dir();
        let a = Archive::open(&d).unwrap();
        let raw = binding(&d, "a.NEF", "rawhash");
        let jpeg = binding(&d, "a.JPG", "jpeghash");
        a.create_pair(&input(raw.clone(), jpeg.clone()), 100)
            .unwrap();

        assert_eq!(
            a.update_pair("pair-1", 1, None, None, true, 200),
            Ok(PairWrite::Ok { revision: 2 })
        );
        assert!(a.load_pair_by_sha("rawhash").unwrap().is_none());
        assert!(a.is_pair_excluded("rawhash", "jpeghash").unwrap());
        // 反向查排除也命中
        assert!(a.is_pair_excluded("jpeghash", "rawhash").unwrap());
        // 重扫再建被拒
        assert_eq!(
            a.create_pair(&input(raw, jpeg), 300),
            Ok(PairWrite::Conflict)
        );
    }

    #[test]
    fn one_member_cannot_join_two_pairs() {
        let d = dir();
        let a = Archive::open(&d).unwrap();
        let raw = binding(&d, "a.NEF", "rawhash");
        let jpeg1 = binding(&d, "a.JPG", "jpeg1");
        let jpeg2 = binding(&d, "a2.JPG", "jpeg2");
        a.create_pair(&input(raw.clone(), jpeg1), 100).unwrap();
        let mut second = input(raw, jpeg2);
        second.pair_id = "pair-2".into();
        assert_eq!(a.create_pair(&second, 101), Ok(PairWrite::Conflict));
    }
}

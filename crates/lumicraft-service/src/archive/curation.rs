//! V3-06/3.1 · 普通文件选片标记与命名组图的持久化。
//!
//! 两套记录共用已验源的绑定（规范路径原生字节 + 内容摘要）做身份，文件名不进身份：
//! - `photo_mark` 是**独立文件**的四态标记。已确认配对的一侧由 `pair_group.shared_flag`
//!   承载共享标记，不在这里重复；只有未配对／已解除配对的文件写本表。
//! - `photo_set` / `photo_set_member` 是命名组图：稳定组 ID、有序成员、可核对的文件绑定、
//!   `原片`（空 variant_id）或确切版本引用、布局与最近位置。与 V3-05 的 `project` 分开，
//!   避免把"文件夹项目的浏览状态"与"手工编排的命名组图"混成一套语义。
//!
//! 批量标记把普通标记、配对共享标记、本次生效的配对与 undo 记录放进同一 `BEGIN IMMEDIATE`
//! 事务；写时按修订条件更新，任一失配整笔退回。撤回按某来源最近一次成功批次的旧值整批
//! 恢复，且只恢复标记、不改已确认的配对关系。
#![allow(
    clippy::missing_errors_doc,
    clippy::doc_markdown,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::unused_self,
    clippy::type_complexity,
    clippy::too_many_lines
)]

use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Archive, ArchiveError, SharedFlag, SourceBinding};

/// 标记表 + undo 表 + 组图表 + 成员表 + 索引，随 v13 一次提交，幂等可重复执行。
pub(crate) const CURATION_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS photo_mark (
     path_bytes BLOB NOT NULL,
     source_sha256 TEXT NOT NULL COLLATE NOCASE,
     flag INTEGER NOT NULL DEFAULT 0,
     revision INTEGER NOT NULL DEFAULT 1,
     updated_at INTEGER NOT NULL,
     PRIMARY KEY (path_bytes, source_sha256)
 );
 CREATE TABLE IF NOT EXISTS mark_undo (
     scope TEXT PRIMARY KEY,
     payload TEXT NOT NULL,
     created_at INTEGER NOT NULL
 );
 CREATE TABLE IF NOT EXISTS photo_set (
     set_id TEXT PRIMARY KEY,
     display_name TEXT NOT NULL,
     revision INTEGER NOT NULL DEFAULT 1,
     per_page INTEGER NOT NULL DEFAULT 9,
     aspect_mode TEXT NOT NULL DEFAULT 'original',
     target_ratio TEXT NOT NULL DEFAULT '1:1',
     last_member_id TEXT,
     created_at INTEGER NOT NULL,
     updated_at INTEGER NOT NULL
 );
 CREATE TABLE IF NOT EXISTS photo_set_member (
     set_id TEXT NOT NULL,
     member_id TEXT NOT NULL,
     ordinal INTEGER NOT NULL,
     path_bytes BLOB NOT NULL,
     expected_sha256 TEXT,
     display_name TEXT NOT NULL,
     variant_id TEXT NOT NULL DEFAULT '',
     rel_path BLOB,
     PRIMARY KEY (set_id, member_id)
 );
 CREATE INDEX IF NOT EXISTS photo_set_member_order
     ON photo_set_member (set_id, ordinal);
 CREATE INDEX IF NOT EXISTS photo_set_member_path
     ON photo_set_member (path_bytes);
 CREATE INDEX IF NOT EXISTS photo_set_member_variant
     ON photo_set_member (set_id, variant_id);";

fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

fn path_bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

// ---- 普通文件标记与配对共享标记 ----

/// 标记写入目标。文件用已验源绑定，配对用 `pair_id`（两侧共享一次改标）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkEntity {
    File {
        binding: SourceBinding,
        /// 调用方读到的修订；新文件为 0。
        expected_revision: u64,
    },
    Pair {
        pair_id: String,
        expected_revision: u64,
    },
    /// 首次对建议配对改标时一并确认关系：同事务建 `pair_group` 并写入共享标记。
    /// 任一侧已属于别的配对或已解除时整批退回。
    ConfirmPair {
        pair_id: String,
        raw: SourceBinding,
        jpeg: SourceBinding,
    },
}

/// 一批标记中的一条目标与新值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkItem {
    pub entity: MarkEntity,
    pub flag: SharedFlag,
}

/// 读回的一条独立文件标记。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoMarkRecord {
    pub binding: SourceBinding,
    pub flag: SharedFlag,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum UndoKind {
    File,
    Pair,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UndoEntry {
    kind: UndoKind,
    /// File：路径原生字节；Pair：空。
    path: Vec<u8>,
    /// File：摘要；Pair：pair_id。
    key: String,
    old_flag: i64,
    committed_revision: i64,
}

impl Archive {
    /// 读取一条独立文件的标记；未写过返回 `None`。
    pub fn load_mark(
        &self,
        binding: &SourceBinding,
    ) -> Result<Option<PhotoMarkRecord>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT path_bytes, source_sha256, flag, revision FROM photo_mark
              WHERE path_bytes = ?1 AND source_sha256 = ?2",
            params![path_bytes(&binding.canonical_path), binding.sha256],
            |row| {
                let bytes: Vec<u8> = row.get(0)?;
                let sha: String = row.get(1)?;
                Ok(PhotoMarkRecord {
                    binding: SourceBinding::new(path_from_bytes(&bytes), sha),
                    flag: SharedFlag::from_i64(row.get::<_, i64>(2)?),
                    revision: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(u64::MAX),
                })
            },
        )
        .optional()
        .map_err(|_| ArchiveError::Write("mark_load"))
    }

    /// # Errors
    /// 读取已有标记及配对的文件定位失败时返回错误。
    pub fn curation_known_paths(
        &self,
    ) -> Result<std::collections::HashSet<std::path::PathBuf>, ArchiveError> {
        let conn = self.connection()?;
        let mut stmt = conn.prepare(
            "SELECT path_bytes FROM photo_mark UNION SELECT raw_path FROM pair_group UNION SELECT jpeg_path FROM pair_group",
        ).map_err(|_| ArchiveError::Write("curation_paths"))?;
        let paths = stmt
            .query_map([], |row| row.get::<_, Vec<u8>>(0))
            .map_err(|_| ArchiveError::Write("curation_paths"))?;
        paths
            .map(|path| {
                path.map(|path| path_from_bytes(&path))
                    .map_err(|_| ArchiveError::Write("curation_paths"))
            })
            .collect()
    }

    /// 读取已核验文件的选片标记。
    ///
    /// # Errors
    /// 无法读取档库时返回错误。
    pub fn load_marks(
        &self,
        bindings: &[SourceBinding],
    ) -> Result<BTreeMap<String, SharedFlag>, ArchiveError> {
        let conn = self.connection()?;
        let mut out = BTreeMap::new();
        for binding in bindings {
            let flag: Option<i64> = conn
                .query_row(
                    "SELECT flag FROM photo_mark WHERE path_bytes = ?1 AND source_sha256 = ?2",
                    params![path_bytes(&binding.canonical_path), binding.sha256],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("marks_load"))?;
            if let Some(f) = flag {
                out.insert(binding.sha256.clone(), SharedFlag::from_i64(f));
            }
        }
        Ok(out)
    }

    /// 一次事务写入一批标记（普通文件 + 配对共享标记），并为 `scope` 记录 undo。
    /// 每条按调用方读到的修订条件更新；任一不符整笔退回，不产生半状态。
    pub fn apply_marks(&self, scope: &str, items: &[MarkItem]) -> Result<(), ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("mark_apply_begin"))?;
        let mut undo: Vec<UndoEntry> = Vec::with_capacity(items.len());
        for item in items {
            match &item.entity {
                MarkEntity::File {
                    binding,
                    expected_revision,
                } => {
                    let path = path_bytes(&binding.canonical_path);
                    let row: Option<(i64, i64)> = tx
                        .query_row(
                            "SELECT flag, revision FROM photo_mark
                              WHERE path_bytes = ?1 AND source_sha256 = ?2",
                            params![path, binding.sha256],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()
                        .map_err(|_| ArchiveError::Write("mark_apply_probe"))?;
                    let (old_flag, current_revision) = row.unwrap_or((0, 0));
                    if (current_revision as u64) != *expected_revision {
                        return Err(ArchiveError::Rejected);
                    }
                    let next = (current_revision as u64).saturating_add(1);
                    if current_revision == 0 {
                        tx.execute(
                            "INSERT INTO photo_mark
                                 (path_bytes, source_sha256, flag, revision, updated_at)
                             VALUES (?1, ?2, ?3, ?4, ?5)",
                            params![
                                path,
                                binding.sha256,
                                item.flag as i64,
                                next as i64,
                                super::now_seconds(),
                            ],
                        )
                        .map_err(|_| ArchiveError::Write("mark_apply_insert"))?;
                    } else {
                        tx.execute(
                            "UPDATE photo_mark SET flag = ?3, revision = ?4, updated_at = ?5
                              WHERE path_bytes = ?1 AND source_sha256 = ?2",
                            params![
                                path,
                                binding.sha256,
                                item.flag as i64,
                                next as i64,
                                super::now_seconds(),
                            ],
                        )
                        .map_err(|_| ArchiveError::Write("mark_apply_update"))?;
                    }
                    undo.push(UndoEntry {
                        kind: UndoKind::File,
                        path: path.to_vec(),
                        key: binding.sha256.clone(),
                        old_flag,
                        committed_revision: next as i64,
                    });
                }
                MarkEntity::Pair {
                    pair_id,
                    expected_revision,
                } => {
                    let row: Option<(i64, i64)> = tx
                        .query_row(
                            "SELECT shared_flag, revision FROM pair_group WHERE pair_id = ?1",
                            params![pair_id],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()
                        .map_err(|_| ArchiveError::Write("mark_apply_pair_probe"))?;
                    let Some((old_flag, current_revision)) = row else {
                        return Err(ArchiveError::Rejected);
                    };
                    if (current_revision as u64) != *expected_revision {
                        return Err(ArchiveError::Rejected);
                    }
                    let next = (current_revision as u64).saturating_add(1);
                    tx.execute(
                        "UPDATE pair_group SET shared_flag = ?2, revision = ?3 WHERE pair_id = ?1",
                        params![pair_id, item.flag as i64, next as i64],
                    )
                    .map_err(|_| ArchiveError::Write("mark_apply_pair_update"))?;
                    undo.push(UndoEntry {
                        kind: UndoKind::Pair,
                        path: Vec::new(),
                        key: pair_id.clone(),
                        old_flag,
                        committed_revision: next as i64,
                    });
                }
                MarkEntity::ConfirmPair { pair_id, raw, jpeg } => {
                    // 两侧任一方已被配对或已解除 → 整批退回，不产生半关系。
                    let occupied: i64 = tx
                        .query_row(
                            "SELECT COUNT(*) FROM pair_group
                              WHERE raw_sha256 = ?1 OR jpeg_sha256 = ?1
                                 OR raw_sha256 = ?2 OR jpeg_sha256 = ?2",
                            params![raw.sha256, jpeg.sha256],
                            |row| row.get(0),
                        )
                        .map_err(|_| ArchiveError::Write("mark_confirm_pair_probe"))?;
                    let excluded: i64 = tx
                        .query_row(
                            "SELECT COUNT(*) FROM pair_exclusion
                              WHERE (raw_sha256 = ?1 AND jpeg_sha256 = ?2)
                                 OR (raw_sha256 = ?2 AND jpeg_sha256 = ?1)",
                            params![raw.sha256, jpeg.sha256],
                            |row| row.get(0),
                        )
                        .map_err(|_| ArchiveError::Write("mark_confirm_pair_exclusion"))?;
                    if occupied > 0 || excluded > 0 {
                        return Err(ArchiveError::Rejected);
                    }
                    tx.execute(
                        "INSERT INTO pair_group
                             (pair_id, raw_path, raw_sha256, jpeg_path, jpeg_sha256,
                              shared_flag, edit_source, revision, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', 1, ?7)",
                        params![
                            pair_id,
                            path_bytes(&raw.canonical_path),
                            raw.sha256,
                            path_bytes(&jpeg.canonical_path),
                            jpeg.sha256,
                            item.flag as i64,
                            super::now_seconds(),
                        ],
                    )
                    .map_err(|_| ArchiveError::Write("mark_confirm_pair_insert"))?;
                    // 撤回只恢复共享标记（回到未标记），已确认的配对关系保留。
                    undo.push(UndoEntry {
                        kind: UndoKind::Pair,
                        path: Vec::new(),
                        key: pair_id.clone(),
                        old_flag: SharedFlag::None as i64,
                        committed_revision: 1,
                    });
                }
            }
        }
        let payload =
            serde_json::to_string(&undo).map_err(|_| ArchiveError::Write("mark_undo_enc"))?;
        tx.execute(
            "INSERT INTO mark_undo (scope, payload, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(scope) DO UPDATE SET payload = excluded.payload, created_at = excluded.created_at",
            params![scope, payload, super::now_seconds()],
        )
        .map_err(|_| ArchiveError::Write("mark_undo_write"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("mark_apply_commit"))
    }

    /// 撤回 `scope` 最近一次成功改标：按提交后的修订整批恢复旧标记，不改配对关系。
    /// 任一目标已被新提交改动则整笔保留现状并返回 `false`（调用方提示冲突）。无记录返回 `false`。
    pub fn undo_marks(&self, scope: &str) -> Result<bool, ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("mark_undo_begin"))?;
        let payload: Option<String> = tx
            .query_row(
                "SELECT payload FROM mark_undo WHERE scope = ?1",
                params![scope],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("mark_undo_load"))?;
        let Some(payload) = payload else {
            return Ok(false);
        };
        let undo: Vec<UndoEntry> =
            serde_json::from_str(&payload).map_err(|_| ArchiveError::Write("mark_undo_dec"))?;
        for entry in &undo {
            match entry.kind {
                UndoKind::File => {
                    let changed = tx
                        .execute(
                            "UPDATE photo_mark SET flag = ?3, revision = revision + 1, updated_at = ?4
                              WHERE path_bytes = ?1 AND source_sha256 = ?2 AND revision = ?5",
                            params![
                                entry.path,
                                entry.key,
                                entry.old_flag,
                                super::now_seconds(),
                                entry.committed_revision,
                            ],
                        )
                        .map_err(|_| ArchiveError::Write("mark_undo_file"))?;
                    if changed != 1 {
                        return Err(ArchiveError::Rejected);
                    }
                }
                UndoKind::Pair => {
                    let changed = tx
                        .execute(
                            "UPDATE pair_group SET shared_flag = ?2, revision = revision + 1
                              WHERE pair_id = ?1 AND revision = ?3",
                            params![entry.key, entry.old_flag, entry.committed_revision],
                        )
                        .map_err(|_| ArchiveError::Write("mark_undo_pair"))?;
                    if changed != 1 {
                        return Err(ArchiveError::Rejected);
                    }
                }
            }
        }
        tx.execute("DELETE FROM mark_undo WHERE scope = ?1", params![scope])
            .map_err(|_| ArchiveError::Write("mark_undo_clear"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("mark_undo_commit"))?;
        Ok(true)
    }

    // ---- 命名组图 ----
}

/// 命名组图成员的一条输入，绑定须已验源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPhotoSetMember {
    pub member_id: String,
    pub path: PathBuf,
    pub expected_sha256: Option<String>,
    pub display_name: String,
    /// 空串表示原片；否则为确切 variant_id。
    pub variant_id: String,
    pub rel_path: Option<PathBuf>,
}

/// 组图布局。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoSetLayout {
    pub per_page: u32,
    pub aspect_mode: String,
    pub target_ratio: String,
}

impl Default for PhotoSetLayout {
    fn default() -> Self {
        Self {
            per_page: 9,
            aspect_mode: "original".to_string(),
            target_ratio: "1:1".to_string(),
        }
    }
}

/// 一条组图成员读回值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoSetMemberRecord {
    pub member_id: String,
    pub ordinal: usize,
    pub path: PathBuf,
    pub expected_sha256: Option<String>,
    pub display_name: String,
    pub variant_id: String,
    pub rel_path: Option<PathBuf>,
}

/// 一份完整组图快照（只读）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoSetRecord {
    pub set_id: String,
    pub display_name: String,
    pub revision: u64,
    pub layout: PhotoSetLayout,
    pub last_member_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub members: Vec<PhotoSetMemberRecord>,
}

/// 组图列表的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoSetListEntry {
    pub set_id: String,
    pub display_name: String,
    pub member_count: usize,
    pub updated_at: i64,
}

impl PhotoSetMemberRecord {
    /// 还原预期绑定；未核验占位返回 `None`，绝不按路径造绑定。
    #[must_use]
    pub fn expected_binding(&self) -> Option<SourceBinding> {
        self.expected_sha256
            .as_ref()
            .map(|sha| SourceBinding::new(self.path.clone(), sha.clone()))
    }
}

impl Archive {
    /// 新建命名组图与全部成员，一次 `BEGIN IMMEDIATE` 全成全退。
    pub fn create_photo_set(
        &self,
        set_id: &str,
        display_name: &str,
        layout: &PhotoSetLayout,
        members: &[NewPhotoSetMember],
    ) -> Result<(), ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("set_create_begin"))?;
        tx.execute(
            "INSERT INTO photo_set
                 (set_id, display_name, revision, per_page, aspect_mode, target_ratio,
                  last_member_id, created_at, updated_at)
             VALUES (?1, ?2, 1, ?3, ?4, ?5, NULL, ?6, ?6)",
            params![
                set_id,
                display_name,
                i64::from(layout.per_page),
                layout.aspect_mode,
                layout.target_ratio,
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("set_create_insert"))?;
        for (index, member) in members.iter().enumerate() {
            tx.execute(
                "INSERT INTO photo_set_member
                     (set_id, member_id, ordinal, path_bytes, expected_sha256,
                      display_name, variant_id, rel_path)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    set_id,
                    member.member_id,
                    index as i64,
                    path_bytes(&member.path),
                    member.expected_sha256,
                    member.display_name,
                    member.variant_id,
                    member.rel_path.as_deref().map(path_bytes),
                ],
            )
            .map_err(|_| ArchiveError::Write("set_create_member"))?;
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("set_create_commit"))
    }

    /// 只读组图列表，按最近更新降序。
    pub fn list_photo_sets(&self) -> Result<Vec<PhotoSetListEntry>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT s.set_id, s.display_name,
                        (SELECT COUNT(*) FROM photo_set_member m WHERE m.set_id = s.set_id),
                        s.updated_at
                   FROM photo_set s ORDER BY s.updated_at DESC, s.set_id",
            )
            .map_err(|_| ArchiveError::Write("set_list_prepare"))?;
        let rows = statement
            .query_map([], |row| {
                let count: i64 = row.get(2)?;
                Ok(PhotoSetListEntry {
                    set_id: row.get(0)?,
                    display_name: row.get(1)?,
                    member_count: usize::try_from(count).unwrap_or(usize::MAX),
                    updated_at: row.get(3)?,
                })
            })
            .map_err(|_| ArchiveError::Write("set_list_query"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("set_list_rows"))
    }

    /// 只读完整快照；不存在返回 `None`。成员按 `ordinal` 升序。
    pub fn load_photo_set(&self, set_id: &str) -> Result<Option<PhotoSetRecord>, ArchiveError> {
        let conn = self.connection()?;
        let head: Option<(String, i64, i64, String, String, Option<String>, i64, i64)> = conn
            .query_row(
                "SELECT display_name, revision, per_page, aspect_mode, target_ratio,
                        last_member_id, created_at, updated_at
                   FROM photo_set WHERE set_id = ?1",
                params![set_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("set_load_head"))?;
        let Some((name, revision, per_page, aspect, ratio, last, created, updated)) = head else {
            return Ok(None);
        };
        let mut statement = conn
            .prepare(
                "SELECT member_id, ordinal, path_bytes, expected_sha256, display_name,
                        variant_id, rel_path
                   FROM photo_set_member WHERE set_id = ?1 ORDER BY ordinal",
            )
            .map_err(|_| ArchiveError::Write("set_members_prepare"))?;
        let members = statement
            .query_map(params![set_id], |row| {
                let ordinal: i64 = row.get(1)?;
                let path: Vec<u8> = row.get(2)?;
                let rel: Option<Vec<u8>> = row.get(6)?;
                Ok(PhotoSetMemberRecord {
                    member_id: row.get(0)?,
                    ordinal: usize::try_from(ordinal).unwrap_or(usize::MAX),
                    path: path_from_bytes(&path),
                    expected_sha256: row.get(3)?,
                    display_name: row.get(4)?,
                    variant_id: row.get(5)?,
                    rel_path: rel.map(|b| path_from_bytes(&b)),
                })
            })
            .map_err(|_| ArchiveError::Write("set_members_query"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("set_members_rows"))?;
        Ok(Some(PhotoSetRecord {
            set_id: set_id.to_string(),
            display_name: name,
            revision: revision as u64,
            layout: PhotoSetLayout {
                per_page: u32::try_from(per_page).unwrap_or(u32::MAX),
                aspect_mode: aspect,
                target_ratio: ratio,
            },
            last_member_id: last,
            created_at: created,
            updated_at: updated,
            members,
        }))
    }

    /// 条件重写组图成员与布局。`expected_revision` 必须等于当前修订；每次成功推进一代。
    /// 成员整体替换，顺序按传入下标；`last_member_id` 为 `Some` 时一并更新。
    pub fn rewrite_photo_set(
        &self,
        set_id: &str,
        expected_revision: u64,
        name: &str,
        layout: &PhotoSetLayout,
        last_member_id: Option<&str>,
        members: &[NewPhotoSetMember],
    ) -> Result<u64, ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("set_rewrite_begin"))?;
        let current: Option<i64> = tx
            .query_row(
                "SELECT revision FROM photo_set WHERE set_id = ?1",
                params![set_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("set_rewrite_probe"))?;
        if current.map(|v| v as u64) != Some(expected_revision) {
            return Err(ArchiveError::Rejected);
        }
        tx.execute(
            "DELETE FROM photo_set_member WHERE set_id = ?1",
            params![set_id],
        )
        .map_err(|_| ArchiveError::Write("set_rewrite_clear"))?;
        for (index, member) in members.iter().enumerate() {
            tx.execute(
                "INSERT INTO photo_set_member
                     (set_id, member_id, ordinal, path_bytes, expected_sha256,
                      display_name, variant_id, rel_path)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    set_id,
                    member.member_id,
                    index as i64,
                    path_bytes(&member.path),
                    member.expected_sha256,
                    member.display_name,
                    member.variant_id,
                    member.rel_path.as_deref().map(path_bytes),
                ],
            )
            .map_err(|_| ArchiveError::Write("set_rewrite_member"))?;
        }
        let next = expected_revision.saturating_add(1);
        tx.execute(
            "UPDATE photo_set
                SET display_name = ?2, revision = ?3, per_page = ?4, aspect_mode = ?5,
                    target_ratio = ?6, last_member_id = COALESCE(?7, last_member_id),
                    updated_at = ?8
              WHERE set_id = ?1",
            params![
                set_id,
                name,
                next as i64,
                i64::from(layout.per_page),
                layout.aspect_mode,
                layout.target_ratio,
                last_member_id,
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("set_rewrite_head"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("set_rewrite_commit"))?;
        Ok(next)
    }

    /// 删除组图及其成员，条件写。
    pub fn delete_photo_set(
        &self,
        set_id: &str,
        expected_revision: u64,
    ) -> Result<(), ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("set_delete_begin"))?;
        let current: Option<i64> = tx
            .query_row(
                "SELECT revision FROM photo_set WHERE set_id = ?1",
                params![set_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("set_delete_probe"))?;
        if current.map(|v| v as u64) != Some(expected_revision) {
            return Err(ArchiveError::Rejected);
        }
        tx.execute(
            "DELETE FROM photo_set_member WHERE set_id = ?1",
            params![set_id],
        )
        .map_err(|_| ArchiveError::Write("set_delete_members"))?;
        tx.execute("DELETE FROM photo_set WHERE set_id = ?1", params![set_id])
            .map_err(|_| ArchiveError::Write("set_delete_head"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("set_delete_commit"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn dir() -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("lumicraft-curation-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn bind(name: &str, sha: &str) -> SourceBinding {
        SourceBinding::new(
            PathBuf::from(format!("/tmp/lumicraft-curation/{name}")),
            sha,
        )
    }

    fn archive() -> Archive {
        Archive::open(&dir()).unwrap()
    }

    #[test]
    fn mark_apply_reads_revisions_and_undo_restores_whole_batch() {
        let a = archive();
        let b1 = bind("a.png", "sha-a");
        let b2 = bind("b.png", "sha-b");
        // 首次写入：两份新文件，expected revision 都是 0。
        a.apply_marks(
            "src-1",
            &[
                MarkItem {
                    entity: MarkEntity::File {
                        binding: b1.clone(),
                        expected_revision: 0,
                    },
                    flag: SharedFlag::Picked,
                },
                MarkItem {
                    entity: MarkEntity::File {
                        binding: b2.clone(),
                        expected_revision: 0,
                    },
                    flag: SharedFlag::Selected,
                },
            ],
        )
        .unwrap();
        assert_eq!(a.load_mark(&b1).unwrap().unwrap().flag, SharedFlag::Picked);
        assert_eq!(
            a.load_mark(&b2).unwrap().unwrap().flag,
            SharedFlag::Selected
        );
        assert_eq!(a.load_mark(&b1).unwrap().unwrap().revision, 1);

        // 用过期修订写：整批拒绝，已提交值保留。
        let rejected = a.apply_marks(
            "src-1",
            &[MarkItem {
                entity: MarkEntity::File {
                    binding: b1.clone(),
                    expected_revision: 0,
                },
                flag: SharedFlag::Rejected,
            }],
        );
        assert!(matches!(rejected, Err(ArchiveError::Rejected)));
        assert_eq!(a.load_mark(&b1).unwrap().unwrap().flag, SharedFlag::Picked);

        // 撤回最近一次成功批次：整批恢复为未标记。
        assert!(a.undo_marks("src-1").unwrap());
        assert_eq!(a.load_mark(&b1).unwrap().unwrap().flag, SharedFlag::None);
        assert_eq!(a.load_mark(&b2).unwrap().unwrap().flag, SharedFlag::None);
        // 再撤回无记录返回 false。
        assert!(!a.undo_marks("src-1").unwrap());
    }

    #[test]
    fn confirm_pair_in_mark_batch_is_atomic_and_undo_keeps_relation() {
        let a = archive();
        let raw = bind("r.NEF", "sha-raw");
        let jpeg = bind("r.JPG", "sha-jpg");
        a.apply_marks(
            "src-pair",
            &[MarkItem {
                entity: MarkEntity::ConfirmPair {
                    pair_id: "pair-1".into(),
                    raw: raw.clone(),
                    jpeg: jpeg.clone(),
                },
                flag: SharedFlag::Selected,
            }],
        )
        .unwrap();
        let pair = a.load_pair_by_sha("sha-raw").unwrap().unwrap();
        assert_eq!(pair.shared_flag, SharedFlag::Selected);
        // 再确认同一对：被占用，整批拒绝。
        let dup = a.apply_marks(
            "src-pair-2",
            &[MarkItem {
                entity: MarkEntity::ConfirmPair {
                    pair_id: "pair-2".into(),
                    raw: raw.clone(),
                    jpeg: jpeg.clone(),
                },
                flag: SharedFlag::Picked,
            }],
        );
        assert!(matches!(dup, Err(ArchiveError::Rejected)));
        // 撤回：共享标记回未标记，配对关系仍在。
        assert!(a.undo_marks("src-pair").unwrap());
        let pair = a.load_pair_by_sha("sha-raw").unwrap().unwrap();
        assert_eq!(pair.shared_flag, SharedFlag::None);
        assert_eq!(pair.pair_id, "pair-1");
    }

    #[test]
    fn mark_load_reads_subset_and_skips_unwritten() {
        let a = archive();
        let b1 = bind("c.png", "sha-c");
        let b2 = bind("d.png", "sha-d");
        a.apply_marks(
            "src-2",
            &[MarkItem {
                entity: MarkEntity::File {
                    binding: b1.clone(),
                    expected_revision: 0,
                },
                flag: SharedFlag::Selected,
            }],
        )
        .unwrap();
        let map = a.load_marks(&[b1.clone(), b2.clone()]).unwrap();
        assert_eq!(map.get("sha-c"), Some(&SharedFlag::Selected));
        assert_eq!(map.get("sha-d"), None);
    }

    fn member(id: &str, name: &str, sha: &str, variant: &str) -> NewPhotoSetMember {
        NewPhotoSetMember {
            member_id: id.into(),
            path: PathBuf::from(format!("/tmp/lumicraft-curation/{name}")),
            expected_sha256: Some(sha.into()),
            display_name: name.into(),
            variant_id: variant.into(),
            rel_path: None,
        }
    }

    #[test]
    fn photo_set_create_load_rewrite_and_conditional_delete() {
        let a = archive();
        let members = vec![
            member("m1", "one.NEF", "sha-1", ""),
            member("m2", "two.NEF", "sha-2", "v-look"),
        ];
        a.create_photo_set("set-1", "整组 A", &PhotoSetLayout::default(), &members)
            .unwrap();
        let loaded = a.load_photo_set("set-1").unwrap().unwrap();
        assert_eq!(loaded.revision, 1);
        assert_eq!(loaded.members.len(), 2);
        assert_eq!(loaded.members[1].variant_id, "v-look");
        assert_eq!(loaded.layout.per_page, 9);

        let list = a.list_photo_sets().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].member_count, 2);

        // 条件写：错误修订拒绝，成员与布局不变。
        let bad = a.rewrite_photo_set(
            "set-1",
            9,
            "改名",
            &PhotoSetLayout::default(),
            None,
            &members[..1],
        );
        assert!(matches!(bad, Err(ArchiveError::Rejected)));
        assert_eq!(a.load_photo_set("set-1").unwrap().unwrap().members.len(), 2);

        // 正确重写：换序、改每页张数、选原片版本。
        let next = a
            .rewrite_photo_set(
                "set-1",
                1,
                "整组 B",
                &PhotoSetLayout {
                    per_page: 4,
                    aspect_mode: "target".into(),
                    target_ratio: "4:5".into(),
                },
                Some("m2"),
                &[members[1].clone(), members[0].clone()],
            )
            .unwrap();
        assert_eq!(next, 2);
        let loaded = a.load_photo_set("set-1").unwrap().unwrap();
        assert_eq!(loaded.display_name, "整组 B");
        assert_eq!(loaded.members[0].member_id, "m2");
        assert_eq!(loaded.layout.per_page, 4);
        assert_eq!(loaded.layout.aspect_mode, "target");
        assert_eq!(loaded.last_member_id.as_deref(), Some("m2"));

        a.delete_photo_set("set-1", 2).unwrap();
        assert!(a.load_photo_set("set-1").unwrap().is_none());
    }

    #[test]
    fn relocate_migrates_set_members_marks_and_pairs_atomically() {
        use super::super::Relocation;
        let a = archive();
        let old = bind("old.png", "sha-old");
        let new = bind("new-dir/old.png", "sha-new");
        // 两个组图引用同一已移动文件；普通标记 + 配对也引用它。
        a.create_photo_set(
            "set-1",
            "A",
            &PhotoSetLayout::default(),
            &[member("m1", "old.png", "sha-old", "")],
        )
        .unwrap();
        a.create_photo_set(
            "set-2",
            "B",
            &PhotoSetLayout::default(),
            &[member("m2", "old.png", "sha-old", "v-look")],
        )
        .unwrap();
        a.apply_marks(
            "scope",
            &[MarkItem {
                entity: MarkEntity::File {
                    binding: old.clone(),
                    expected_revision: 0,
                },
                flag: SharedFlag::Selected,
            }],
        )
        .unwrap();
        let relocation = Relocation {
            old_binding: old.clone(),
            source_id: None,
            new_binding: new.clone(),
        };
        a.relocate_bindings("", None, &[relocation]).unwrap();
        // 两个组图的成员绑定都迁到新位置，版本引用保留。
        let s1 = a.load_photo_set("set-1").unwrap().unwrap();
        let s2 = a.load_photo_set("set-2").unwrap().unwrap();
        assert_eq!(s1.members[0].expected_sha256.as_deref(), Some("sha-new"));
        assert_eq!(s2.members[0].expected_sha256.as_deref(), Some("sha-new"));
        assert_eq!(s2.members[0].variant_id, "v-look");
        assert_eq!(s1.revision, 2, "重连推进组图代次使在途失效");
        // 普通标记摘要随迁，flag 保留。
        let mark = a.load_mark(&new).unwrap().unwrap();
        assert_eq!(mark.flag, SharedFlag::Selected);
        assert!(a.load_mark(&old).unwrap().is_none());
    }

    #[test]
    fn expected_binding_of_unverified_member_is_none() {
        let m = member("m1", "x.png", "", "");
        // 直接构造读回值验证：空摘要不造绑定。
        let rec = PhotoSetMemberRecord {
            member_id: m.member_id,
            ordinal: 0,
            path: m.path,
            expected_sha256: None,
            display_name: m.display_name,
            variant_id: String::new(),
            rel_path: None,
        };
        assert!(rec.expected_binding().is_none());
    }
}

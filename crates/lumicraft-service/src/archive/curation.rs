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
     preview_mode TEXT NOT NULL DEFAULT 'pages',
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
     preview_cx REAL,
     preview_cy REAL,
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
        /// 当前工作区成员解析出的配对两侧预期绑定（仅在场侧给出）；
        /// 档案核对配对仍关联这些绑定，重连/换源后不符整笔退回。
        expected_raw: Option<SourceBinding>,
        expected_jpeg: Option<SourceBinding>,
    },
    /// 首次对建议配对改标时一并确认关系：同事务建 `pair_group` 并写入共享标记。
    /// 任一侧已属于别的配对或已解除时整批退回；核对两侧独立标记的预期修订；
    /// 不写普通改标撤回记录（保留此前撤回资格）。
    ConfirmPair {
        pair_id: String,
        raw: SourceBinding,
        jpeg: SourceBinding,
        expected_raw_revision: u64,
        expected_jpeg_revision: u64,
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
    /// Pair 撤回时核对配对仍指向提交时那对绑定；旧记录缺省为空则只按修订。
    #[serde(default)]
    raw_sha256: String,
    #[serde(default)]
    jpeg_sha256: String,
}

fn binding_matches_bytes(expected: &SourceBinding, stored_path: &[u8], stored_sha: &str) -> bool {
    path_bytes(&expected.canonical_path) == stored_path
        && expected.sha256.eq_ignore_ascii_case(stored_sha)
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
    /// 同值提交不改写、不推进修订，也不覆盖已有撤回记录；返回实际变更条数。
    pub fn apply_marks(&self, scope: &str, items: &[MarkItem]) -> Result<usize, ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("mark_apply_begin"))?;
        let mut undo: Vec<UndoEntry> = Vec::with_capacity(items.len());
        let mut mutated = 0usize;
        for item in items {
            match &item.entity {
                MarkEntity::File {
                    binding,
                    expected_revision,
                } => {
                    // 形态核对：已配对的成员改由共享标记承载，旧独立写入必须退回。
                    let paired: i64 = tx
                        .query_row(
                            "SELECT COUNT(*) FROM pair_group
                              WHERE (raw_path = ?1 AND raw_sha256 = ?2)
                                 OR (jpeg_path = ?1 AND jpeg_sha256 = ?2)",
                            params![path_bytes(&binding.canonical_path), binding.sha256],
                            |row| row.get(0),
                        )
                        .map_err(|_| ArchiveError::Write("mark_apply_file_form"))?;
                    if paired > 0 {
                        return Err(ArchiveError::Rejected);
                    }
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
                    if old_flag == item.flag as i64 {
                        continue;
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
                    mutated += 1;
                    undo.push(UndoEntry {
                        kind: UndoKind::File,
                        path: path.to_vec(),
                        key: binding.sha256.clone(),
                        old_flag,
                        committed_revision: next as i64,
                        raw_sha256: String::new(),
                        jpeg_sha256: String::new(),
                    });
                }
                MarkEntity::Pair {
                    pair_id,
                    expected_revision,
                    expected_raw,
                    expected_jpeg,
                } => {
                    let row: Option<(i64, i64, Vec<u8>, String, Vec<u8>, String)> = tx
                        .query_row(
                            "SELECT shared_flag, revision, raw_path, raw_sha256,
                                    jpeg_path, jpeg_sha256
                               FROM pair_group WHERE pair_id = ?1",
                            params![pair_id],
                            |row| {
                                Ok((
                                    row.get(0)?,
                                    row.get(1)?,
                                    row.get(2)?,
                                    row.get(3)?,
                                    row.get(4)?,
                                    row.get(5)?,
                                ))
                            },
                        )
                        .optional()
                        .map_err(|_| ArchiveError::Write("mark_apply_pair_probe"))?;
                    let Some((old_flag, current_revision, raw_path, raw_sha, jpeg_path, jpeg_sha)) =
                        row
                    else {
                        return Err(ArchiveError::Rejected);
                    };
                    if (current_revision as u64) != *expected_revision {
                        return Err(ArchiveError::Rejected);
                    }
                    // 配对目标仍须关联预期绑定：任一侧绑定变化（换源/重连未同步）整笔退回。
                    if let Some(expected) = expected_raw
                        && !binding_matches_bytes(expected, &raw_path, &raw_sha)
                    {
                        return Err(ArchiveError::Rejected);
                    }
                    if let Some(expected) = expected_jpeg
                        && !binding_matches_bytes(expected, &jpeg_path, &jpeg_sha)
                    {
                        return Err(ArchiveError::Rejected);
                    }
                    if old_flag == item.flag as i64 {
                        continue;
                    }
                    let next = (current_revision as u64).saturating_add(1);
                    tx.execute(
                        "UPDATE pair_group SET shared_flag = ?2, revision = ?3 WHERE pair_id = ?1",
                        params![pair_id, item.flag as i64, next as i64],
                    )
                    .map_err(|_| ArchiveError::Write("mark_apply_pair_update"))?;
                    mutated += 1;
                    undo.push(UndoEntry {
                        kind: UndoKind::Pair,
                        path: Vec::new(),
                        key: pair_id.clone(),
                        old_flag,
                        committed_revision: next as i64,
                        raw_sha256: raw_sha,
                        jpeg_sha256: jpeg_sha,
                    });
                }
                MarkEntity::ConfirmPair {
                    pair_id,
                    raw,
                    jpeg,
                    expected_raw_revision,
                    expected_jpeg_revision,
                } => {
                    // 两侧任一方已被配对或已解除 → 整批退回，不产生半关系。
                    if raw.sha256 == jpeg.sha256 || raw.canonical_path == jpeg.canonical_path {
                        return Err(ArchiveError::Rejected);
                    }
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
                    // 核对两侧独立标记的当前修订，晚到确认按冲突退回。
                    for (binding, expected) in [
                        (raw, *expected_raw_revision),
                        (jpeg, *expected_jpeg_revision),
                    ] {
                        let current: Option<i64> = tx
                            .query_row(
                                "SELECT revision FROM photo_mark
                                  WHERE path_bytes = ?1 AND source_sha256 = ?2",
                                params![path_bytes(&binding.canonical_path), binding.sha256],
                                |row| row.get(0),
                            )
                            .optional()
                            .map_err(|_| ArchiveError::Write("mark_confirm_pair_rev"))?;
                        let current = current.map_or(0, |v| u64::try_from(v).unwrap_or(u64::MAX));
                        if current != expected {
                            return Err(ArchiveError::Rejected);
                        }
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
                    // 关系确认独立于普通改标：不进入也不覆盖普通改标撤回记录。
                    mutated += 1;
                }
            }
        }
        // 无实际变更（含仅确认关系）的提交保留此前的撤回资格。
        if !undo.is_empty() {
            let payload =
                serde_json::to_string(&undo).map_err(|_| ArchiveError::Write("mark_undo_enc"))?;
            tx.execute(
                "INSERT INTO mark_undo (scope, payload, created_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(scope) DO UPDATE SET payload = excluded.payload, created_at = excluded.created_at",
                params![scope, payload, super::now_seconds()],
            )
            .map_err(|_| ArchiveError::Write("mark_undo_write"))?;
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("mark_apply_commit"))?;
        Ok(mutated)
    }

    /// 撤回 `scope` 最近一次成功改标：按提交后的修订整批恢复旧标记，不改配对关系。
    /// 任一目标已被新提交改动、独立文件已配对或旧配对已解除则整笔保留现状并返回拒绝。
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
                    // 旧独立标记所属文件若已配对，恢复独立值会和共享状态冲突。
                    let paired: i64 = tx
                        .query_row(
                            "SELECT COUNT(*) FROM pair_group
                              WHERE (raw_path = ?1 AND raw_sha256 = ?2)
                                 OR (jpeg_path = ?1 AND jpeg_sha256 = ?2)",
                            params![entry.path, entry.key],
                            |row| row.get(0),
                        )
                        .map_err(|_| ArchiveError::Write("mark_undo_file_form"))?;
                    if paired > 0 {
                        return Err(ArchiveError::Rejected);
                    }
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
                    let changed = if entry.raw_sha256.is_empty() || entry.jpeg_sha256.is_empty() {
                        tx.execute(
                            "UPDATE pair_group SET shared_flag = ?2, revision = revision + 1
                              WHERE pair_id = ?1 AND revision = ?3",
                            params![entry.key, entry.old_flag, entry.committed_revision],
                        )
                    } else {
                        tx.execute(
                            "UPDATE pair_group SET shared_flag = ?2, revision = revision + 1
                              WHERE pair_id = ?1 AND revision = ?3
                                AND raw_sha256 = ?4 AND jpeg_sha256 = ?5",
                            params![
                                entry.key,
                                entry.old_flag,
                                entry.committed_revision,
                                entry.raw_sha256,
                                entry.jpeg_sha256,
                            ],
                        )
                    }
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
#[derive(Debug, Clone, PartialEq)]
pub struct NewPhotoSetMember {
    pub member_id: String,
    pub path: PathBuf,
    pub expected_sha256: Option<String>,
    pub display_name: String,
    /// 空串表示原片；否则为确切 variant_id。
    pub variant_id: String,
    pub rel_path: Option<PathBuf>,
    /// V4-09：组图预览取景中心（相对成像画幅的归一化坐标）；缺省为居中。
    pub preview_center: Option<(f64, f64)>,
}

/// 组图布局。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoSetLayout {
    pub per_page: u32,
    pub aspect_mode: String,
    pub target_ratio: String,
    /// V4-09：`pages` 既有分页／`small_square` 小屏方形／`small_original` 小屏原比例。
    pub preview_mode: String,
}

/// 合法预览模式常量。
pub const PREVIEW_MODE_PAGES: &str = "pages";
pub const PREVIEW_MODE_SMALL_SQUARE: &str = "small_square";
pub const PREVIEW_MODE_SMALL_ORIGINAL: &str = "small_original";

impl PhotoSetLayout {
    /// 旧组与未指定时保持既有分页；新建组由调用方显式选小屏方形。
    #[must_use]
    pub fn normalized_preview_mode(&self, default: &str) -> String {
        match self.preview_mode.as_str() {
            PREVIEW_MODE_PAGES | PREVIEW_MODE_SMALL_SQUARE | PREVIEW_MODE_SMALL_ORIGINAL => {
                self.preview_mode.clone()
            }
            _ => default.to_string(),
        }
    }
}

impl Default for PhotoSetLayout {
    fn default() -> Self {
        Self {
            per_page: 9,
            aspect_mode: "original".to_string(),
            target_ratio: "1:1".to_string(),
            preview_mode: PREVIEW_MODE_PAGES.to_string(),
        }
    }
}

/// 一条组图成员读回值。
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoSetMemberRecord {
    pub member_id: String,
    pub ordinal: usize,
    pub path: PathBuf,
    pub expected_sha256: Option<String>,
    pub display_name: String,
    pub variant_id: String,
    pub rel_path: Option<PathBuf>,
    pub preview_center: Option<(f64, f64)>,
}

/// 一份完整组图快照（只读）。
#[derive(Debug, Clone, PartialEq)]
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

fn checked_preview_center(
    center: Option<(f64, f64)>,
) -> Result<(Option<f64>, Option<f64>), ArchiveError> {
    match center {
        None => Ok((None, None)),
        Some((cx, cy))
            if cx.is_finite()
                && cy.is_finite()
                && (0.0..=1.0).contains(&cx)
                && (0.0..=1.0).contains(&cy) =>
        {
            Ok((Some(cx), Some(cy)))
        }
        Some(_) => Err(ArchiveError::Write("set_preview_center")),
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
                  preview_mode, last_member_id, created_at, updated_at)
             VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, NULL, ?7, ?7)",
            params![
                set_id,
                display_name,
                i64::from(layout.per_page),
                layout.aspect_mode,
                layout.target_ratio,
                layout.normalized_preview_mode(PREVIEW_MODE_PAGES),
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("set_create_insert"))?;
        for (index, member) in members.iter().enumerate() {
            let (cx, cy) = checked_preview_center(member.preview_center)?;
            tx.execute(
                "INSERT INTO photo_set_member
                     (set_id, member_id, ordinal, path_bytes, expected_sha256,
                      display_name, variant_id, rel_path, preview_cx, preview_cy)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    set_id,
                    member.member_id,
                    index as i64,
                    path_bytes(&member.path),
                    member.expected_sha256,
                    member.display_name,
                    member.variant_id,
                    member.rel_path.as_deref().map(path_bytes),
                    cx,
                    cy,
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

    /// 只读完整快照；不存在返回 `None`。组头、预览模式与成员在同一读事务中取得，成员按 `ordinal` 升序。
    pub fn load_photo_set(&self, set_id: &str) -> Result<Option<PhotoSetRecord>, ArchiveError> {
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("set_load_begin"))?;
        let head: Option<(
            String,
            i64,
            i64,
            String,
            String,
            String,
            Option<String>,
            i64,
            i64,
        )> = tx
            .query_row(
                "SELECT display_name, revision, per_page, aspect_mode, target_ratio,
                        preview_mode, last_member_id, created_at, updated_at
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
                        row.get(8)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("set_load_head"))?;
        let Some((name, revision, per_page, aspect, ratio, preview_mode, last, created, updated)) =
            head
        else {
            tx.commit()
                .map_err(|_| ArchiveError::Write("set_load_end"))?;
            return Ok(None);
        };
        let mut statement = tx
            .prepare(
                "SELECT member_id, ordinal, path_bytes, expected_sha256, display_name,
                        variant_id, rel_path, preview_cx, preview_cy
                   FROM photo_set_member WHERE set_id = ?1 ORDER BY ordinal",
            )
            .map_err(|_| ArchiveError::Write("set_members_prepare"))?;
        let members = statement
            .query_map(params![set_id], |row| {
                let ordinal: i64 = row.get(1)?;
                let path: Vec<u8> = row.get(2)?;
                let rel: Option<Vec<u8>> = row.get(6)?;
                let cx: Option<f64> = row.get(7)?;
                let cy: Option<f64> = row.get(8)?;
                let preview_center = match (cx, cy) {
                    (Some(cx), Some(cy)) if cx.is_finite() && cy.is_finite() => {
                        Some((cx.clamp(0.0, 1.0), cy.clamp(0.0, 1.0)))
                    }
                    _ => None,
                };
                Ok(PhotoSetMemberRecord {
                    member_id: row.get(0)?,
                    ordinal: usize::try_from(ordinal).unwrap_or(usize::MAX),
                    path: path_from_bytes(&path),
                    expected_sha256: row.get(3)?,
                    display_name: row.get(4)?,
                    variant_id: row.get(5)?,
                    rel_path: rel.map(|b| path_from_bytes(&b)),
                    preview_center,
                })
            })
            .map_err(|_| ArchiveError::Write("set_members_query"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("set_members_rows"))?;
        drop(statement);
        tx.commit()
            .map_err(|_| ArchiveError::Write("set_load_end"))?;
        Ok(Some(PhotoSetRecord {
            set_id: set_id.to_string(),
            display_name: name,
            revision: revision as u64,
            layout: PhotoSetLayout {
                per_page: u32::try_from(per_page).unwrap_or(u32::MAX),
                aspect_mode: aspect,
                target_ratio: ratio,
                preview_mode,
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
            let (cx, cy) = checked_preview_center(member.preview_center)?;
            tx.execute(
                "INSERT INTO photo_set_member
                     (set_id, member_id, ordinal, path_bytes, expected_sha256,
                      display_name, variant_id, rel_path, preview_cx, preview_cy)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    set_id,
                    member.member_id,
                    index as i64,
                    path_bytes(&member.path),
                    member.expected_sha256,
                    member.display_name,
                    member.variant_id,
                    member.rel_path.as_deref().map(path_bytes),
                    cx,
                    cy,
                ],
            )
            .map_err(|_| ArchiveError::Write("set_rewrite_member"))?;
        }
        let next = expected_revision.saturating_add(1);
        tx.execute(
            "UPDATE photo_set
                SET display_name = ?2, revision = ?3, per_page = ?4, aspect_mode = ?5,
                    target_ratio = ?6, preview_mode = ?7, last_member_id = COALESCE(?8, last_member_id),
                    updated_at = ?9
              WHERE set_id = ?1",
            params![
                set_id,
                name,
                next as i64,
                i64::from(layout.per_page),
                layout.aspect_mode,
                layout.target_ratio,
                layout.normalized_preview_mode(PREVIEW_MODE_PAGES),
                last_member_id,
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("set_rewrite_head"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("set_rewrite_commit"))?;
        Ok(next)
    }

    /// V4-09：最近位置轻量写：按已读组修订与成员存在性核对，只更新 `last_member_id`，
    /// 不推进组修订、不改成员与布局。
    pub fn update_photo_set_position(
        &self,
        set_id: &str,
        expected_revision: u64,
        last_member_id: Option<&str>,
    ) -> Result<u64, ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("set_position_begin"))?;
        let current: Option<i64> = tx
            .query_row(
                "SELECT revision FROM photo_set WHERE set_id = ?1",
                params![set_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("set_position_probe"))?;
        let Some(current) = current else {
            return Err(ArchiveError::Rejected);
        };
        let current = u64::try_from(current).unwrap_or(u64::MAX);
        if current != expected_revision {
            return Err(ArchiveError::Rejected);
        }
        if let Some(member_id) = last_member_id {
            let present: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM photo_set_member WHERE set_id = ?1 AND member_id = ?2",
                    params![set_id, member_id],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("set_position_member"))?;
            if present == 0 {
                return Err(ArchiveError::Rejected);
            }
        }
        tx.execute(
            "UPDATE photo_set SET last_member_id = ?2 WHERE set_id = ?1 AND revision = ?3",
            params![set_id, last_member_id, current as i64],
        )
        .map_err(|_| ArchiveError::Write("set_position_update"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("set_position_commit"))?;
        Ok(current)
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
    fn confirm_pair_in_mark_batch_is_atomic_and_keeps_prior_undo() {
        let a = archive();
        let raw = bind("r.NEF", "sha-raw");
        let jpeg = bind("r.JPG", "sha-jpg");
        let solo = bind("solo.JPG", "sha-solo");
        // 先留一条普通改标的撤回记录，供确认配对后核对仍有效。
        a.apply_marks(
            "src-pair",
            &[MarkItem {
                entity: MarkEntity::File {
                    binding: solo.clone(),
                    expected_revision: 0,
                },
                flag: SharedFlag::Picked,
            }],
        )
        .unwrap();
        let confirmed = a
            .apply_marks(
                "src-pair",
                &[MarkItem {
                    entity: MarkEntity::ConfirmPair {
                        pair_id: "pair-1".into(),
                        raw: raw.clone(),
                        jpeg: jpeg.clone(),
                        expected_raw_revision: 0,
                        expected_jpeg_revision: 0,
                    },
                    flag: SharedFlag::Selected,
                }],
            )
            .unwrap();
        assert_eq!(confirmed, 1);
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
                    expected_raw_revision: 0,
                    expected_jpeg_revision: 0,
                },
                flag: SharedFlag::Picked,
            }],
        );
        assert!(matches!(dup, Err(ArchiveError::Rejected)));
        // 确认不覆盖普通改标撤回记录：撤回恢复先前那份独立标记，配对关系与共享值保留。
        assert!(a.undo_marks("src-pair").unwrap());
        assert_eq!(a.load_mark(&solo).unwrap().unwrap().flag, SharedFlag::None);
        let pair = a.load_pair_by_sha("sha-raw").unwrap().unwrap();
        assert_eq!(
            pair.shared_flag,
            SharedFlag::Selected,
            "确认关系不在普通改标撤回中"
        );
        assert_eq!(pair.pair_id, "pair-1");

        // 仅确认关系、没有先前的普通改标：无撤回记录。
        let raw2 = bind("r2.NEF", "sha-raw-2");
        let jpeg2 = bind("r2.JPG", "sha-jpg-2");
        a.apply_marks(
            "src-pair-only",
            &[MarkItem {
                entity: MarkEntity::ConfirmPair {
                    pair_id: "pair-3".into(),
                    raw: raw2,
                    jpeg: jpeg2,
                    expected_raw_revision: 0,
                    expected_jpeg_revision: 0,
                },
                flag: SharedFlag::Picked,
            }],
        )
        .unwrap();
        assert!(!a.undo_marks("src-pair-only").unwrap());
        assert_eq!(
            a.load_pair_by_sha("sha-raw-2")
                .unwrap()
                .unwrap()
                .shared_flag,
            SharedFlag::Picked
        );
    }

    #[test]
    fn confirm_pair_checks_side_revisions_and_keeps_shared_data_on_conflict() {
        let a = archive();
        let raw = bind("c.NEF", "sha-craw");
        let jpeg = bind("c.JPG", "sha-cjpg");
        a.apply_marks(
            "src-c",
            &[MarkItem {
                entity: MarkEntity::File {
                    binding: jpeg.clone(),
                    expected_revision: 0,
                },
                flag: SharedFlag::Picked,
            }],
        )
        .unwrap();
        // JPEG 修订已推进到 1：拿旧修订 0 确认整笔退回。
        let stale = a.apply_marks(
            "src-c",
            &[MarkItem {
                entity: MarkEntity::ConfirmPair {
                    pair_id: "pair-c".into(),
                    raw: raw.clone(),
                    jpeg: jpeg.clone(),
                    expected_raw_revision: 0,
                    expected_jpeg_revision: 0,
                },
                flag: SharedFlag::Picked,
            }],
        );
        assert!(matches!(stale, Err(ArchiveError::Rejected)));
        assert!(a.load_pair_by_sha("sha-craw").unwrap().is_none());
        // 携带最新两侧修订：成功。
        a.apply_marks(
            "src-c",
            &[MarkItem {
                entity: MarkEntity::ConfirmPair {
                    pair_id: "pair-c".into(),
                    raw,
                    jpeg,
                    expected_raw_revision: 0,
                    expected_jpeg_revision: 1,
                },
                flag: SharedFlag::Picked,
            }],
        )
        .unwrap();
        assert_eq!(
            a.load_pair_by_sha("sha-craw").unwrap().unwrap().pair_id,
            "pair-c"
        );
    }

    #[test]
    fn mark_form_checks_reject_stale_file_pair_and_undo_conflicts() {
        let a = archive();
        let raw = bind("f.NEF", "sha-fraw");
        let jpeg = bind("f.JPG", "sha-fjpg");
        let other = bind("g.JPG", "sha-gjpg");
        // 先给独立文件写标记并留下撤回记录。
        a.apply_marks(
            "src-f",
            &[MarkItem {
                entity: MarkEntity::File {
                    binding: jpeg.clone(),
                    expected_revision: 0,
                },
                flag: SharedFlag::Picked,
            }],
        )
        .unwrap();
        // 文件后来成为配对成员：再按独立文件写整笔退回（连同批内另一文件也不落盘）。
        a.apply_marks(
            "src-f",
            &[MarkItem {
                entity: MarkEntity::ConfirmPair {
                    pair_id: "pair-f".into(),
                    raw: raw.clone(),
                    jpeg: jpeg.clone(),
                    expected_raw_revision: 0,
                    expected_jpeg_revision: 1,
                },
                flag: SharedFlag::Picked,
            }],
        )
        .unwrap();
        let stale = a.apply_marks(
            "src-f",
            &[
                MarkItem {
                    entity: MarkEntity::File {
                        binding: other.clone(),
                        expected_revision: 0,
                    },
                    flag: SharedFlag::Selected,
                },
                MarkItem {
                    entity: MarkEntity::File {
                        binding: jpeg.clone(),
                        expected_revision: 1,
                    },
                    flag: SharedFlag::Selected,
                },
            ],
        );
        assert!(matches!(stale, Err(ArchiveError::Rejected)));
        assert!(
            a.load_mark(&other).unwrap().is_none(),
            "整批退回不产生半状态"
        );
        assert_eq!(
            a.load_mark(&jpeg).unwrap().unwrap().flag,
            SharedFlag::Picked
        );

        // 撤回先前独立标记：文件已配对，返回冲突并保留共享值。
        assert!(matches!(a.undo_marks("src-f"), Err(ArchiveError::Rejected)));
        assert_eq!(
            a.load_pair_by_sha("sha-fraw").unwrap().unwrap().shared_flag,
            SharedFlag::Picked
        );

        // 配对目标：预期绑定不符 / 修订过期整笔退回。
        let wrong_binding = SourceBinding::new(raw.canonical_path.clone(), "sha-other");
        let stale_pair = a.apply_marks(
            "src-f2",
            &[MarkItem {
                entity: MarkEntity::Pair {
                    pair_id: "pair-f".into(),
                    expected_revision: 1,
                    expected_raw: Some(wrong_binding),
                    expected_jpeg: None,
                },
                flag: SharedFlag::Selected,
            }],
        );
        assert!(matches!(stale_pair, Err(ArchiveError::Rejected)));
        let observed = a
            .apply_marks(
                "src-f2",
                &[MarkItem {
                    entity: MarkEntity::Pair {
                        pair_id: "pair-f".into(),
                        expected_revision: 1,
                        expected_raw: Some(raw.clone()),
                        expected_jpeg: Some(jpeg.clone()),
                    },
                    flag: SharedFlag::Selected,
                }],
            )
            .unwrap();
        assert_eq!(observed, 1);
        // 同值提交不改写、不推进修订，也不覆盖撤回记录。
        let same = a
            .apply_marks(
                "src-f2",
                &[MarkItem {
                    entity: MarkEntity::Pair {
                        pair_id: "pair-f".into(),
                        expected_revision: 2,
                        expected_raw: Some(raw),
                        expected_jpeg: Some(jpeg),
                    },
                    flag: SharedFlag::Selected,
                }],
            )
            .unwrap();
        assert_eq!(same, 0);
        assert_eq!(a.load_pair_by_sha("sha-fraw").unwrap().unwrap().revision, 2);

        // 配对后来被解除：撤回旧共享标记整笔退回，不凭过期撤回强写。
        assert_eq!(
            a.update_pair("pair-f", 2, None, None, true, 111).unwrap(),
            super::super::pairing::PairWrite::Ok { revision: 3 }
        );
        assert!(matches!(
            a.undo_marks("src-f2"),
            Err(ArchiveError::Rejected)
        ));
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
            preview_center: None,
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
                    preview_mode: "small_square".into(),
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
            preview_center: None,
        };
        assert!(rec.expected_binding().is_none());
    }
}

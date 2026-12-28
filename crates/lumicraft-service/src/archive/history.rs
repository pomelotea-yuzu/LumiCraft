//! V3-02 · 版本内历史步骤、历史位置与命名保存点。
//!
//! `photo_edit` 仍只保存**一份当前确认文档**；本模块在同一个写事务里额外保存可回读的
//! 近期步骤与当前位置，让重开后能继续撤销／重做。三条边界：
//! 1. 步骤 ID 只在版本内有意义，与写入凭据（revision／token）分开：撤销到旧步复用其
//!    文档和 ID，但每次落盘仍换新的revision／token。
//! 2. 历史步骤是不可变记录，一旦被位置或保存点引用就不再原地改写；清理只能回收
//!    当前步、两栈、保存点与在用快照都不再引用的内容。
//! 3. 无法解释的历史不猜：整段历史读不回时只恢复到当前文档，不伪造栈、不静默覆盖。
//!
//! SQL 值都来自本构建写入的列或稳定 ID，错误分类由 [`ArchiveError`] 承载。

#![allow(
    clippy::missing_errors_doc,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::too_many_lines
)]

use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, Connection, SourceBinding};
#[cfg(test)]
use lumicraft_core::DOCUMENT_SCHEMA_VERSION;
use lumicraft_core::{EditDocument, ImageVersions};

/// 历史表最初随 `user_version=11` 建立，新库直建仍走同一 SQL，幂等可重复执行。
pub(crate) const HISTORY_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS edit_step (
    step_id TEXT NOT NULL,
    variant_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    document_schema INTEGER NOT NULL,
    image_versions TEXT NOT NULL,
    document TEXT NOT NULL,
    content_key TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (variant_id, step_id)
);
CREATE INDEX IF NOT EXISTS edit_step_order ON edit_step (variant_id, ordinal);
CREATE TABLE IF NOT EXISTS history_position (
    variant_id TEXT PRIMARY KEY,
    current_step_id TEXT NOT NULL,
    undo_stack TEXT NOT NULL,
    redo_stack TEXT NOT NULL,
    next_step INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    revision_token TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS save_point (
    point_id TEXT PRIMARY KEY,
    variant_id TEXT NOT NULL,
    name TEXT NOT NULL,
    step_id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (variant_id, name)
);
CREATE INDEX IF NOT EXISTS save_point_variant ON save_point (variant_id);
";

/// 一个可落盘的历史步骤。
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryStepRecord {
    pub step_id: String,
    pub revision: u64,
    pub document: EditDocument,
    pub versions: ImageVersions,
    pub content_key: String,
}

/// 落盘的历史位置：当前步骤、按顺序排列的撤销／重做步骤 ID 与下一步序号。
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryPosition {
    pub current_step_id: String,
    pub undo: Vec<String>,
    pub redo: Vec<String>,
    pub next_step: u64,
}

/// 从存档读回的一整套历史：当前步之外还带可恢复的撤销／重做步骤。
#[derive(Debug, Clone, PartialEq)]
pub struct HistorySnapshot {
    pub position: HistoryPosition,
    pub current: HistoryStepRecord,
    pub undo: Vec<HistoryStepRecord>,
    pub redo: Vec<HistoryStepRecord>,
    pub save_points: Vec<SavePointRecord>,
}

/// 读回历史的结果：区分真实缺失与可达记录损坏，孤立坏行不参与读取。
#[derive(Debug, Clone, PartialEq)]
pub enum HistoryLoad {
    Loaded(Box<HistorySnapshot>),
    Missing,
    Corrupt(&'static str),
}

/// 按原绑定与版本读取一个历史步骤的核验结论：区分可达但损坏与不可达，供界面给出原因。
#[derive(Debug, Clone, PartialEq)]
pub enum HistoryStepLookup {
    Found(Box<HistoryStepRecord>),
    Unreachable,
    Unreadable(&'static str),
}

/// 命名保存点。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePointRecord {
    pub point_id: String,
    pub name: String,
    pub step_id: String,
    pub created_at: i64,
}

impl Archive {
    /// 在既有写事务内落盘一整套历史：先写步骤（按 ID 幂等），再写位置。
    ///
    /// 调用方必须已经在同一事务里写过 `photo_edit` 的当前文档与修订。
    pub(crate) fn write_history_in(
        tx: &rusqlite::Transaction<'_>,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
        revision_token: &str,
        steps: &[HistoryStepRecord],
        position: &HistoryPosition,
    ) -> Result<(), ArchiveError> {
        let now = super::now_seconds();
        // 历史步骤不可变：已落库步骤不重复序列化或覆盖，只插入本次新增步骤。
        let mut existing: std::collections::HashSet<String> = {
            let mut statement = tx
                .prepare("SELECT step_id FROM edit_step WHERE variant_id = ?1")
                .map_err(|_| ArchiveError::Write("history_existing_prepare"))?;
            let rows = statement
                .query_map(params![variant_id], |row| row.get::<_, String>(0))
                .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
                .map_err(|_| ArchiveError::Write("history_existing_read"))?;
            drop(statement);
            rows.into_iter().collect()
        };
        let mut ordinal: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(ordinal), -1) + 1 FROM edit_step WHERE variant_id = ?1",
                params![variant_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("history_ordinal"))?;
        for step in steps {
            if existing.contains(&step.step_id) {
                continue;
            }
            let json = step
                .document
                .to_json()
                .map_err(|_| ArchiveError::Write("history_step_encode"))?;
            let versions = serde_json::to_string(&step.versions)
                .map_err(|_| ArchiveError::Write("history_versions"))?;
            tx.execute(
                "INSERT OR IGNORE INTO edit_step (
                     step_id, variant_id, ordinal, revision, document_schema,
                     image_versions, document, content_key, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    step.step_id,
                    variant_id,
                    ordinal,
                    step.revision as i64,
                    i64::from(step.document.schema),
                    versions,
                    json,
                    step.content_key,
                    now,
                ],
            )
            .map_err(|_| ArchiveError::Write("history_step_insert"))?;
            existing.insert(step.step_id.clone());
            ordinal = ordinal.saturating_add(1);
        }
        let undo = serde_json::to_string(&position.undo)
            .map_err(|_| ArchiveError::Write("history_undo_encode"))?;
        let redo = serde_json::to_string(&position.redo)
            .map_err(|_| ArchiveError::Write("history_redo_encode"))?;
        tx.execute(
            "INSERT INTO history_position (
                 variant_id, current_step_id, undo_stack, redo_stack,
                 next_step, revision, revision_token, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(variant_id) DO UPDATE SET
                 current_step_id = excluded.current_step_id,
                 undo_stack = excluded.undo_stack,
                 redo_stack = excluded.redo_stack,
                 next_step = excluded.next_step,
                 revision = excluded.revision,
                 revision_token = excluded.revision_token,
                 updated_at = excluded.updated_at",
            params![
                variant_id,
                position.current_step_id,
                undo,
                redo,
                position.next_step as i64,
                revision as i64,
                revision_token,
                now,
            ],
        )
        .map_err(|_| ArchiveError::Write("history_position_insert"))?;
        let _ = binding;
        Ok(())
    }

    /// 在同步事务里追加一步，保留原有保存点和可用撤销历史。
    pub(super) fn append_sync_history_in(
        tx: &rusqlite::Transaction<'_>,
        binding: &SourceBinding,
        variant_id: &str,
        saved: &super::VariantSave,
        document: &EditDocument,
        versions: &ImageVersions,
        before: Option<(&EditDocument, &ImageVersions, u64)>,
    ) -> Result<(), ArchiveError> {
        let history = match Self::load_history_outcome_in(tx, binding, variant_id)? {
            HistoryLoad::Loaded(snapshot) => Some(*snapshot),
            HistoryLoad::Missing | HistoryLoad::Corrupt(_) => None,
        };
        let mut steps = Vec::new();
        let floor: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(CAST(substr(step_id, 2) AS INTEGER)), -1) + 1
             FROM edit_step WHERE variant_id = ?1",
                params![variant_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("sync_history_step"))?;
        let floor = u64::try_from(floor).map_err(|_| ArchiveError::Rejected)?;
        let (mut undo, next) = if let Some(history) = history {
            let mut undo = history.position.undo;
            undo.push(history.current.step_id);
            (undo, history.position.next_step.max(floor))
        } else if let Some((document, versions, revision)) = before {
            let id = format!("s{floor}");
            steps.push(HistoryStepRecord {
                step_id: id.clone(),
                revision,
                document: document.clone(),
                versions: versions.clone(),
                content_key: document.content_key(),
            });
            (
                vec![id],
                floor.checked_add(1).ok_or(ArchiveError::Rejected)?,
            )
        } else {
            (Vec::new(), floor)
        };
        let overflow = undo.len().saturating_sub(crate::gesture::MAX_UNDO_HISTORY);
        undo.drain(..overflow);
        let step_id = format!("s{next}");
        steps.push(HistoryStepRecord {
            step_id: step_id.clone(),
            revision: saved.revision,
            document: document.clone(),
            versions: versions.clone(),
            content_key: document.content_key(),
        });
        Self::write_history_in(
            tx,
            binding,
            variant_id,
            saved.revision,
            &saved.revision_token,
            &steps,
            &HistoryPosition {
                current_step_id: step_id,
                undo,
                redo: Vec::new(),
                next_step: next.checked_add(1).ok_or(ArchiveError::Rejected)?,
            },
        )
    }

    /// 读回指定方案的可达历史；缺失或可达步骤损坏都返回 `None`（兼容调用方）。
    pub(crate) fn load_history(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
    ) -> Result<Option<HistorySnapshot>, ArchiveError> {
        match self.load_history_outcome(binding, variant_id)? {
            HistoryLoad::Loaded(snapshot) => Ok(Some(*snapshot)),
            HistoryLoad::Missing | HistoryLoad::Corrupt(_) => Ok(None),
        }
    }

    /// 区分「无历史」与「可达记录损坏」的读取入口。
    pub fn load_history_outcome(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
    ) -> Result<HistoryLoad, ArchiveError> {
        let conn = self.connection()?;
        Self::load_history_outcome_in(&conn, binding, variant_id)
    }

    /// 仅按当前步、两栈与保存点目标读回；版本内孤立坏行不参与解析。
    fn load_history_outcome_in(
        conn: &Connection,
        binding: &SourceBinding,
        variant_id: &str,
    ) -> Result<HistoryLoad, ArchiveError> {
        // 先核对该方案仍属于这条原片绑定，避免换片后把历史附到别的图。
        let owner: Option<String> = conn
            .query_row(
                "SELECT source_sha256 FROM photo_edit
                  WHERE source_path = ?1 AND variant_id = ?2 LIMIT 1",
                params![binding.path_bytes(), variant_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Corrupt("history_owner_read"))?;
        if owner.as_deref() != Some(binding.sha256.as_str()) {
            return Ok(HistoryLoad::Missing);
        }
        let pos: Option<(String, String, String, i64, i64, String)> = conn
            .query_row(
                "SELECT current_step_id, undo_stack, redo_stack, next_step, revision, revision_token
                  FROM history_position WHERE variant_id = ?1",
                params![variant_id],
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
            .map_err(|_| ArchiveError::Corrupt("history_position_read"))?;
        let Some((current_id, undo_json, redo_json, next_step, _revision, _token)) = pos else {
            return Ok(HistoryLoad::Missing);
        };
        let Ok(undo_ids) = serde_json::from_str::<Vec<String>>(&undo_json) else {
            return Ok(HistoryLoad::Corrupt("history_position_corrupt"));
        };
        let Ok(redo_ids) = serde_json::from_str::<Vec<String>>(&redo_json) else {
            return Ok(HistoryLoad::Corrupt("history_position_corrupt"));
        };
        let mut ids = Vec::with_capacity(undo_ids.len() + redo_ids.len() + 1);
        ids.push(current_id.clone());
        ids.extend(undo_ids.iter().cloned());
        ids.extend(redo_ids.iter().cloned());

        // 只读可达 ID，孤立坏行不会被解析；任一可达行缺失或损坏明确报告。
        let mut rows: std::collections::HashMap<String, HistoryStepRecord> =
            std::collections::HashMap::new();
        let mut statement = conn
            .prepare(
                "SELECT revision, document_schema, image_versions, document, content_key
                  FROM edit_step WHERE variant_id = ?1 AND step_id = ?2",
            )
            .map_err(|_| ArchiveError::Corrupt("history_step_prepare"))?;
        for step_id in &ids {
            if rows.contains_key(step_id) {
                continue;
            }
            let row: Option<(i64, i64, String, String, String)> = statement
                .query_row(params![variant_id, step_id], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                })
                .optional()
                .map_err(|_| ArchiveError::Corrupt("history_step_read"))?;
            let Some((revision, schema, versions_json, json, content_key)) = row else {
                return Ok(HistoryLoad::Corrupt("history_step_missing"));
            };
            let Ok(document) = EditDocument::from_json(&json) else {
                return Ok(HistoryLoad::Corrupt("history_step_corrupt"));
            };
            let Ok(versions) = serde_json::from_str::<ImageVersions>(&versions_json) else {
                return Ok(HistoryLoad::Corrupt("history_step_versions"));
            };
            if i64::from(document.schema) != schema
                || !versions.accepts_document_schema(document.schema)
            {
                return Ok(HistoryLoad::Corrupt("history_step_incompatible"));
            }
            rows.insert(
                step_id.clone(),
                HistoryStepRecord {
                    step_id: step_id.clone(),
                    revision: revision as u64,
                    document,
                    versions,
                    content_key,
                },
            );
        }
        drop(statement);
        let take = |id: &str| -> Option<HistoryStepRecord> { rows.get(id).cloned() };
        let Some(current) = take(&current_id) else {
            return Ok(HistoryLoad::Corrupt("history_step_missing"));
        };
        let Some(undo) = undo_ids
            .iter()
            .map(|id| take(id))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(HistoryLoad::Corrupt("history_step_missing"));
        };
        let Some(redo) = redo_ids
            .iter()
            .map(|id| take(id))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(HistoryLoad::Corrupt("history_step_missing"));
        };
        let save_points = Self::list_save_points_in(conn, variant_id)
            .map_err(|_| ArchiveError::Corrupt("history_save_points"))?;
        Ok(HistoryLoad::Loaded(Box::new(HistorySnapshot {
            position: HistoryPosition {
                current_step_id: current_id,
                undo: undo_ids,
                redo: redo_ids,
                next_step: next_step as u64,
            },
            current,
            undo,
            redo,
            save_points,
        })))
    }

    /// 在指定绑定与版本内读取「可达步骤」：当前步、两栈引用或命名保存点目标。
    /// 区分不可达、记录损坏与读取失败，读取失败不会被当成空结果。
    pub(crate) fn reachable_step(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        step_id: &str,
    ) -> Result<HistoryStepLookup, ArchiveError> {
        let conn = self.connection()?;
        let owner: Option<String> = conn
            .query_row(
                "SELECT source_sha256 FROM photo_edit
                  WHERE source_path = ?1 AND variant_id = ?2 LIMIT 1",
                params![binding.path_bytes(), variant_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Corrupt("history_owner"))?;
        if owner.as_deref() != Some(binding.sha256.as_str()) {
            return Ok(HistoryStepLookup::Unreachable);
        }
        let mut reachable: std::collections::HashSet<String> = std::collections::HashSet::new();
        let pos: Option<(String, String, String)> = conn
            .query_row(
                "SELECT current_step_id, undo_stack, redo_stack
                  FROM history_position WHERE variant_id = ?1",
                params![variant_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Corrupt("history_position"))?;
        if let Some((current, undo, redo)) = pos {
            reachable.insert(current);
            for raw in [undo, redo] {
                let ids: Vec<String> = serde_json::from_str(&raw)
                    .map_err(|_| ArchiveError::Corrupt("history_position_corrupt"))?;
                reachable.extend(ids);
            }
        }
        let mut points = conn
            .prepare("SELECT step_id FROM save_point WHERE variant_id = ?1")
            .map_err(|_| ArchiveError::Corrupt("save_point_prepare"))?;
        let saved_steps = points
            .query_map(params![variant_id], |row| row.get::<_, String>(0))
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|_| ArchiveError::Corrupt("save_point_read"))?;
        drop(points);
        reachable.extend(saved_steps);
        if !reachable.contains(step_id) {
            return Ok(HistoryStepLookup::Unreachable);
        }
        let row: Option<(i64, i64, String, String, String)> = conn
            .query_row(
                "SELECT revision, document_schema, image_versions, document, content_key
                  FROM edit_step WHERE variant_id = ?1 AND step_id = ?2",
                params![variant_id, step_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Corrupt("history_step_read"))?;
        let Some((revision, schema, versions_json, json, content_key)) = row else {
            return Ok(HistoryStepLookup::Unreachable);
        };
        let Ok(document) = EditDocument::from_json(&json) else {
            return Ok(HistoryStepLookup::Unreadable("step_corrupt"));
        };
        let Ok(versions) = serde_json::from_str::<ImageVersions>(&versions_json) else {
            return Ok(HistoryStepLookup::Unreadable("step_versions"));
        };
        if i64::from(document.schema) != schema
            || !versions.accepts_document_schema(document.schema)
        {
            return Ok(HistoryStepLookup::Unreadable("step_incompatible"));
        }
        Ok(HistoryStepLookup::Found(Box::new(HistoryStepRecord {
            step_id: step_id.to_string(),
            revision: revision as u64,
            document,
            versions,
            content_key,
        })))
    }

    /// 在指定绑定与版本内建立命名保存点。步骤必须存在、名称同一版本内唯一；失败不改库。
    pub fn create_save_point(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        name: &str,
        step_id: &str,
    ) -> Result<SavePointRecord, ArchiveError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.contains(['\0', '\n', '\r']) {
            return Err(ArchiveError::PresetName);
        }
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("save_point_begin"))?;
        // 归属与步骤存在性都在事务内核对，坏档不借保存点洗白。
        let owner: Option<String> = tx
            .query_row(
                "SELECT source_sha256 FROM photo_edit
                  WHERE source_path = ?1 AND variant_id = ?2 LIMIT 1",
                params![binding.path_bytes(), variant_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("save_point_owner"))?;
        if owner.as_deref() != Some(binding.sha256.as_str()) {
            drop(tx);
            return Err(ArchiveError::Rejected);
        }
        let exists: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM edit_step WHERE variant_id = ?1 AND step_id = ?2",
                params![variant_id, step_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("save_point_step_probe"))?;
        if exists != 1 {
            drop(tx);
            return Err(ArchiveError::Rejected);
        }
        let duplicate: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM save_point WHERE variant_id = ?1 AND name = ?2",
                params![variant_id, name],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("save_point_dup_probe"))?;
        if duplicate != 0 {
            drop(tx);
            return Err(ArchiveError::PresetDuplicate);
        }
        let point_id = super::variants::new_id("sp");
        let now = super::now_seconds();
        tx.execute(
            "INSERT INTO save_point (point_id, variant_id, name, step_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![point_id, variant_id, name, step_id, now],
        )
        .map_err(|_| ArchiveError::Write("save_point_insert"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("save_point_commit"))?;
        Ok(SavePointRecord {
            point_id,
            name: name.to_string(),
            step_id: step_id.to_string(),
            created_at: now,
        })
    }

    /// 删除命名保存点；不存在也按成功处理，便于幂等重试。
    pub fn delete_save_point(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        point_id: &str,
    ) -> Result<(), ArchiveError> {
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("save_point_delete_begin"))?;
        let owner: Option<String> = tx
            .query_row(
                "SELECT source_sha256 FROM photo_edit
                  WHERE source_path = ?1 AND variant_id = ?2 LIMIT 1",
                params![binding.path_bytes(), variant_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("save_point_delete_owner"))?;
        if owner.as_deref() != Some(binding.sha256.as_str()) {
            drop(tx);
            return Err(ArchiveError::Rejected);
        }
        tx.execute(
            "DELETE FROM save_point WHERE variant_id = ?1 AND point_id = ?2",
            params![variant_id, point_id],
        )
        .map_err(|_| ArchiveError::Write("save_point_delete"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("save_point_delete_commit"))?;
        Ok(())
    }

    /// 列出方案的命名保存点。归属由 [`Archive::load_history`] 在同一绑定下核对。
    pub fn list_save_points(&self, variant_id: &str) -> Result<Vec<SavePointRecord>, ArchiveError> {
        let conn = self.connection()?;
        Self::list_save_points_in(&conn, variant_id)
    }

    /// 按原照片绑定与版本列出保存点：先核对版本归属，再把读取失败与真实空表分开。
    pub fn list_save_points_for_variant(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
    ) -> Result<Vec<SavePointRecord>, ArchiveError> {
        let conn = self.connection()?;
        if variant_id.is_empty() {
            return Ok(Vec::new());
        }
        let owned: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3",
                params![binding.path_bytes(), binding.sha256, variant_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Corrupt("save_point_owner"))?;
        if owned == 0 {
            return Ok(Vec::new());
        }
        Self::list_save_points_in(&conn, variant_id)
            .map_err(|_| ArchiveError::Corrupt("save_point_read"))
    }

    /// 为一个刚建成、尚无历史的版本建立起始步 s0（幂等）。
    /// 从 `photo_edit` 读该版本的确认文档与成像版本；历史缺失时补一条起始步与空两栈，
    /// 让「另存后立即建保存点」等读取历史的入口可用。已有历史不动。
    ///
    /// # Errors
    ///
    /// 归属不符或写入失败时返回 [`ArchiveError`]。
    pub fn init_history_if_missing(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
    ) -> Result<(), ArchiveError> {
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("history_init_begin"))?;
        let owner: Option<String> = tx
            .query_row(
                "SELECT source_sha256 FROM photo_edit
                  WHERE source_path = ?1 AND variant_id = ?2 LIMIT 1",
                params![binding.path_bytes(), variant_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("history_init_owner"))?;
        if owner.as_deref() != Some(binding.sha256.as_str()) {
            drop(tx);
            return Err(ArchiveError::Rejected);
        }
        // 已有位置就不重复初始化。
        let has: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM history_position WHERE variant_id = ?1",
                params![variant_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("history_init_probe"))?;
        if has > 0 {
            drop(tx);
            return Ok(());
        }
        let row: Option<(i64, i64, String, String, String)> = tx
            .query_row(
                "SELECT revision, document_schema, image_versions, document, revision_token
                  FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3",
                params![binding.path_bytes(), binding.sha256, variant_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("history_init_row"))?;
        let Some((revision, schema, versions_json, json, token)) = row else {
            drop(tx);
            return Ok(());
        };
        let Ok(document) = EditDocument::from_json(&json) else {
            drop(tx);
            return Ok(());
        };
        let Ok(versions) = serde_json::from_str::<ImageVersions>(&versions_json) else {
            drop(tx);
            return Ok(());
        };
        if i64::from(document.schema) != schema
            || !versions.accepts_document_schema(document.schema)
        {
            return Ok(());
        }
        let now = super::now_seconds();
        let content_key = document.content_key();
        tx.execute(
            "INSERT OR IGNORE INTO edit_step (
                 step_id, variant_id, ordinal, revision, document_schema,
                 image_versions, document, content_key, created_at
             ) VALUES ('s0', ?1, 0, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                variant_id,
                revision,
                schema,
                versions_json,
                json,
                content_key,
                now,
            ],
        )
        .map_err(|_| ArchiveError::Write("history_init_step"))?;
        tx.execute(
            "INSERT OR IGNORE INTO history_position (
                 variant_id, current_step_id, undo_stack, redo_stack,
                 next_step, revision, revision_token, updated_at
             ) VALUES (?1, 's0', '[]', '[]', 1, ?2, ?3, ?4)",
            params![variant_id, revision, token, now],
        )
        .map_err(|_| ArchiveError::Write("history_init_position"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("history_init_commit"))
    }

    /// 回收方案内不再被引用的历史步骤，返回删除行数。
    ///
    /// 被当前步、撤销栈、重做栈或命名保存点引用的步骤一律保留：命名保存点即使已离开
    /// 近期两栈，其目标步骤与文档仍必须可回读。只删除 `edit_step` 行；步骤文档引用的
    /// 库内对象由各自表按其生命周期管理，这里不触碰，避免误删仍在用的附件。
    /// 归属在同一事务内核对，坏档不借清理洗白。
    pub fn gc_history(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
    ) -> Result<usize, ArchiveError> {
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("history_gc_begin"))?;
        let owner: Option<String> = tx
            .query_row(
                "SELECT source_sha256 FROM photo_edit
                  WHERE source_path = ?1 AND variant_id = ?2 LIMIT 1",
                params![binding.path_bytes(), variant_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("history_gc_owner"))?;
        if owner.as_deref() != Some(binding.sha256.as_str()) {
            drop(tx);
            return Err(ArchiveError::Rejected);
        }
        // 位置与保存点是保留集的权威来源；缺位置时保守不清理。
        let pos: Option<(String, String, String)> = tx
            .query_row(
                "SELECT current_step_id, undo_stack, redo_stack
                  FROM history_position WHERE variant_id = ?1",
                params![variant_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("history_gc_position"))?;
        let Some((current, undo_json, redo_json)) = pos else {
            drop(tx);
            return Ok(0);
        };
        let mut keep: std::collections::HashSet<String> = std::collections::HashSet::new();
        keep.insert(current);
        for json in [undo_json, redo_json] {
            let ids: Vec<String> = serde_json::from_str(&json)
                .map_err(|_| ArchiveError::Write("history_gc_stack_decode"))?;
            keep.extend(ids);
        }
        let mut statement = tx
            .prepare("SELECT step_id FROM save_point WHERE variant_id = ?1")
            .map_err(|_| ArchiveError::Write("history_gc_sp_prepare"))?;
        let point_steps = statement
            .query_map(params![variant_id], |row| row.get::<_, String>(0))
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|_| ArchiveError::Write("history_gc_sp_read"))?;
        drop(statement);
        keep.extend(point_steps);

        // 逐行判断保留集：SQL 参数上限不随历史规模增长。
        let all: Vec<String> = {
            let mut statement = tx
                .prepare("SELECT step_id FROM edit_step WHERE variant_id = ?1")
                .map_err(|_| ArchiveError::Write("history_gc_steps_prepare"))?;
            let rows = statement
                .query_map(params![variant_id], |row| row.get::<_, String>(0))
                .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
                .map_err(|_| ArchiveError::Write("history_gc_steps_read"))?;
            drop(statement);
            rows
        };
        let mut removed = 0usize;
        for step_id in all {
            if !keep.contains(&step_id) {
                tx.execute(
                    "DELETE FROM edit_step WHERE variant_id = ?1 AND step_id = ?2",
                    params![variant_id, step_id],
                )
                .map_err(|_| ArchiveError::Write("history_gc_delete"))?;
                removed += 1;
            }
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("history_gc_commit"))?;
        Ok(removed)
    }

    fn list_save_points_in(
        conn: &Connection,
        variant_id: &str,
    ) -> Result<Vec<SavePointRecord>, ArchiveError> {
        let mut statement = conn
            .prepare(
                "SELECT point_id, name, step_id, created_at FROM save_point
                  WHERE variant_id = ?1 ORDER BY created_at ASC, point_id ASC",
            )
            .map_err(|_| ArchiveError::Write("save_point_prepare"))?;
        let rows = statement
            .query_map(params![variant_id], |row| {
                Ok(SavePointRecord {
                    point_id: row.get(0)?,
                    name: row.get(1)?,
                    step_id: row.get(2)?,
                    created_at: row.get(3)?,
                })
            })
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|_| ArchiveError::Write("save_point_read"))?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::archive::{Archive, DB_FILE_NAME, SourceBinding};
    use std::path::PathBuf;

    fn dir(tag: &str) -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("lumicraft-history-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn binding(tag: &str) -> SourceBinding {
        SourceBinding::new(PathBuf::from(format!("/tmp/{tag}.jpg")), tag.repeat(64))
    }

    fn versions() -> ImageVersions {
        ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        }
    }

    #[test]
    fn schema_includes_history_tables() {
        let d = dir("schema");
        let archive = Archive::open(&d).unwrap();
        let conn = archive.connection().unwrap();
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, crate::archive::ARCHIVE_USER_VERSION);
        for table in ["edit_step", "history_position", "save_point"] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    params![table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "缺失历史表 {table}");
        }
        assert!(d.join(DB_FILE_NAME).exists());
    }

    #[test]
    fn history_round_trip_restores_steps_and_position() {
        let d = dir("roundtrip");
        let archive = Archive::open(&d).unwrap();
        let b = binding("roundtrip");
        let mut guard = archive.connection().unwrap();
        let conn: &mut Connection = &mut guard;
        let tx = conn.transaction().unwrap();
        // 造一条 photo_edit 让归属核对通过。
        tx.execute(
            "INSERT INTO photo_source (source_path, source_sha256, current_variant_id)
             VALUES (?1, ?2, 'v-round')",
            params![b.path_bytes(), b.sha256],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO photo_edit (
                 source_id, source_path, source_sha256, variant_id, variant_name,
                 revision, revision_token, document_schema, image_versions, document, updated_at
             ) SELECT source_id, ?1, ?2, ?3, '默认方案', 3, 'tok', ?4, ?5, ?6, 0
                 FROM photo_source WHERE source_path = ?1 AND source_sha256 = ?2",
            params![
                b.path_bytes(),
                b.sha256,
                "v-round",
                i64::from(DOCUMENT_SCHEMA_VERSION),
                serde_json::to_string(&versions()).unwrap(),
                lumicraft_core::EditDocument::baseline().to_json().unwrap(),
            ],
        )
        .unwrap();
        let steps: Vec<_> = ["s0", "s1", "s2"]
            .iter()
            .enumerate()
            .map(|(i, id)| HistoryStepRecord {
                step_id: (*id).to_string(),
                revision: i as u64 + 1,
                document: lumicraft_core::EditDocument::baseline(),
                versions: versions(),
                content_key: format!("ck{i}"),
            })
            .collect();
        let position = HistoryPosition {
            current_step_id: "s2".into(),
            undo: vec!["s0".into(), "s1".into()],
            redo: vec![],
            next_step: 2,
        };
        Archive::write_history_in(&tx, &b, "v-round", 3, "tok", &steps, &position).unwrap();
        tx.commit().unwrap();
        drop(guard);

        let snapshot = archive.load_history(&b, "v-round").unwrap().unwrap();
        assert_eq!(snapshot.position.current_step_id, "s2");
        assert_eq!(snapshot.position.undo, vec!["s0", "s1"]);
        assert_eq!(snapshot.undo.len(), 2);
        assert_eq!(snapshot.current.step_id, "s2");
        assert_eq!(snapshot.redo.len(), 0);
    }

    #[test]
    fn foreign_variant_history_is_not_attached() {
        let d = dir("foreign");
        let archive = Archive::open(&d).unwrap();
        assert!(
            archive
                .load_history(&binding("foreign"), "missing")
                .unwrap()
                .is_none()
        );
    }
}

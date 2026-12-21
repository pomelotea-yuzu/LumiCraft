//! V3-23 · 排版作品与个人模板的持久化。
//!
//! 排版作品是独立文档（不是照片 `EditDocument` 的段），因此有独立记录、独立修订、
//! 独立历史。作品与模板共用一套表，以 `kind` 区分：
//! - `layout_asset`：作品／模板的稳定 ID、标题、修订、schema、engine、文档 JSON、
//!   最近选择与视口（视图状态，不进成像修订）。
//! - `layout_step`：每次确认产生一步的历史文档（含冻结文档与内容身份）。
//! - `layout_position`：当前步骤、撤销／重做栈与下一步序号。
//!
//! 写入沿用档库一致口径：条件写（修订/token 失配整笔退回）、一笔事务发布修订 + 步骤 +
//! 位置，`BEGIN IMMEDIATE` 下强杀要么完整落下要么一点没有。已有失联引用原样保留。

#![allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::missing_errors_doc,
    clippy::too_many_lines,
    reason = "修订号与时间戳在 i64 范围内安全；落盘记录集中在此纯数据层"
)]

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::{Archive, ArchiveError, now_seconds};

use lumicraft_core::LayoutDocument;

/// 三张表随 v14 建立，幂等可重复执行。
pub(crate) const LAYOUT_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS layout_asset (
    asset_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    display_name TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    revision_token TEXT NOT NULL DEFAULT '',
    document_schema INTEGER NOT NULL,
    engine TEXT NOT NULL,
    document TEXT NOT NULL,
    content_key TEXT NOT NULL,
    view_state TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS layout_asset_kind ON layout_asset (kind);
CREATE TABLE IF NOT EXISTS layout_step (
    step_id TEXT NOT NULL,
    asset_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    document_schema INTEGER NOT NULL,
    engine TEXT NOT NULL,
    document TEXT NOT NULL,
    content_key TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (asset_id, step_id)
);
CREATE INDEX IF NOT EXISTS layout_step_order ON layout_step (asset_id, ordinal);
CREATE TABLE IF NOT EXISTS layout_position (
    asset_id TEXT PRIMARY KEY,
    current_step_id TEXT NOT NULL,
    undo_stack TEXT NOT NULL,
    redo_stack TEXT NOT NULL,
    next_step INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
";

/// 作品或模板类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum LayoutAssetKind {
    Work,
    Template,
}

impl LayoutAssetKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Template => "template",
        }
    }

    fn parse(s: &str) -> Result<Self, ArchiveError> {
        match s {
            "work" => Ok(Self::Work),
            "template" => Ok(Self::Template),
            _ => Err(ArchiveError::Write("layout_kind")),
        }
    }
}

/// 列表项：只暴露身份与标题，不读文档正文。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAssetEntry {
    pub asset_id: String,
    pub kind: LayoutAssetKind,
    pub display_name: String,
    pub revision: u64,
    pub updated_at: u64,
}

/// 一份作品／模板的完整记录。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutAssetRecord {
    pub asset_id: String,
    pub kind: LayoutAssetKind,
    pub display_name: String,
    pub revision: u64,
    pub revision_token: String,
    pub document: LayoutDocument,
    pub view_state: String,
}

/// 历史步骤记录。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutStepRecord {
    pub step_id: String,
    pub revision: u64,
    pub document: LayoutDocument,
    pub content_key: String,
}

/// 落盘的历史位置。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayoutHistoryPosition {
    pub current_step_id: String,
    pub undo: Vec<String>,
    pub redo: Vec<String>,
    pub next_step: u64,
}

/// 读回的一整套历史。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutHistorySnapshot {
    pub position: LayoutHistoryPosition,
    pub current: LayoutStepRecord,
    pub undo: Vec<LayoutStepRecord>,
    pub redo: Vec<LayoutStepRecord>,
}

fn now() -> i64 {
    now_seconds()
}

fn parse_document(text: &str, schema: i64, engine: &str) -> Result<LayoutDocument, ArchiveError> {
    if schema != i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION)
        || engine != lumicraft_core::LAYOUT_ENGINE_VERSION
    {
        return Err(ArchiveError::Write("layout_version"));
    }
    let document: LayoutDocument =
        serde_json::from_str(text).map_err(|_| ArchiveError::Write("layout_document"))?;
    document
        .validate()
        .map_err(|_| ArchiveError::Write("layout_document_invalid"))?;
    Ok(document)
}

impl Archive {
    /// 列出作品或模板（不读文档正文），按最近更新排序。
    pub fn list_layout_assets(
        &self,
        kind: LayoutAssetKind,
    ) -> Result<Vec<LayoutAssetEntry>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT asset_id, kind, display_name, revision, updated_at
                   FROM layout_asset WHERE kind = ?1 ORDER BY updated_at DESC",
            )
            .map_err(|_| ArchiveError::Write("layout_list_prepare"))?;
        let rows = statement
            .query_map([kind.as_str()], |row| {
                Ok(LayoutAssetEntry {
                    asset_id: row.get(0)?,
                    kind: LayoutAssetKind::parse(&row.get::<_, String>(1)?)
                        .unwrap_or(LayoutAssetKind::Work),
                    display_name: row.get(2)?,
                    revision: row.get::<_, i64>(3)? as u64,
                    updated_at: row.get::<_, i64>(4)? as u64,
                })
            })
            .map_err(|_| ArchiveError::Write("layout_list_query"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("layout_list_row"))
    }

    /// 读取一份作品／模板（含文档与视图状态）。
    pub fn load_layout_asset(
        &self,
        asset_id: &str,
    ) -> Result<Option<LayoutAssetRecord>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT asset_id, kind, display_name, revision, revision_token,
                    document_schema, engine, document, view_state
               FROM layout_asset WHERE asset_id = ?1",
            params![asset_id],
            |row| {
                let schema: i64 = row.get(5)?;
                let engine: String = row.get(6)?;
                let text: String = row.get(7)?;
                let document = parse_document(&text, schema, &engine)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                Ok(LayoutAssetRecord {
                    asset_id: row.get(0)?,
                    kind: LayoutAssetKind::parse(&row.get::<_, String>(1)?)
                        .unwrap_or(LayoutAssetKind::Work),
                    display_name: row.get(2)?,
                    revision: row.get::<_, i64>(3)? as u64,
                    revision_token: row.get(4)?,
                    document,
                    view_state: row.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|_| ArchiveError::Write("layout_load"))
    }

    /// 首次创建一份作品／模板：一笔事务落记录、起始步骤与位置。
    ///
    /// `expected_revision = 0` 表示新建；已存在的 ID 一律拒绝，不覆盖。
    pub fn create_layout_asset(
        &self,
        asset_id: &str,
        kind: LayoutAssetKind,
        display_name: &str,
        document: &LayoutDocument,
        view_state: &str,
    ) -> Result<(), ArchiveError> {
        document
            .validate()
            .map_err(|_| ArchiveError::Write("layout_create_invalid"))?;
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("layout_create_begin"))?;
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM layout_asset WHERE asset_id = ?1)",
                params![asset_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("layout_create_probe"))?;
        if exists {
            return Err(ArchiveError::Write("layout_create_exists"));
        }
        let token = format!("l{}", now());
        let text = serde_json::to_string(document)
            .map_err(|_| ArchiveError::Write("layout_create_serialize"))?;
        let key = document.identity();
        let step_id = "s0".to_string();
        let timestamp = now();
        tx.execute(
            "INSERT INTO layout_asset (
                 asset_id, kind, display_name, revision, revision_token,
                 document_schema, engine, document, content_key, view_state, created_at, updated_at
             ) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![
                asset_id,
                kind.as_str(),
                display_name,
                token,
                i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION),
                lumicraft_core::LAYOUT_ENGINE_VERSION,
                text,
                key,
                view_state,
                timestamp,
            ],
        )
        .map_err(|_| ArchiveError::Write("layout_create_asset"))?;
        tx.execute(
            "INSERT INTO layout_step (
                 step_id, asset_id, ordinal, revision, document_schema, engine, document, content_key, created_at
             ) VALUES (?1, ?2, 0, 1, ?3, ?4, ?5, ?6, ?7)",
            params![
                step_id,
                asset_id,
                i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION),
                lumicraft_core::LAYOUT_ENGINE_VERSION,
                text,
                key,
                timestamp,
            ],
        )
        .map_err(|_| ArchiveError::Write("layout_create_step"))?;
        tx.execute(
            "INSERT INTO layout_position (
                 asset_id, current_step_id, undo_stack, redo_stack, next_step, revision, updated_at
             ) VALUES (?1, ?2, '[]', '[]', 1, 1, ?3)",
            params![asset_id, step_id, timestamp],
        )
        .map_err(|_| ArchiveError::Write("layout_create_position"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("layout_create_commit"))
    }

    /// 一步确认：条件写当前修订，追加历史步骤并把上一步压入撤销栈。
    ///
    /// `expected_revision` 与库内不符时整笔退回，返回 `Write`。
    pub fn commit_layout_step(
        &self,
        asset_id: &str,
        expected_revision: u64,
        display_name: &str,
        document: &LayoutDocument,
        view_state: &str,
    ) -> Result<u64, ArchiveError> {
        document
            .validate()
            .map_err(|_| ArchiveError::Write("layout_commit_invalid"))?;
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("layout_commit_begin"))?;
        let current: Option<(i64, String)> = tx
            .query_row(
                "SELECT revision, current_step_id FROM layout_position WHERE asset_id = ?1",
                params![asset_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("layout_commit_probe"))?;
        let Some((revision_i64, current_step)) = current else {
            return Err(ArchiveError::Write("layout_commit_missing"));
        };
        if revision_i64 as u64 != expected_revision {
            return Err(ArchiveError::Write("layout_commit_stale"));
        }
        let new_revision = expected_revision + 1;
        let token = format!("l{}", now());
        let text = serde_json::to_string(document)
            .map_err(|_| ArchiveError::Write("layout_commit_serialize"))?;
        let key = document.identity();
        let timestamp = now();

        // 位置：取当前撤销栈，把当前步压入；清空重做栈。
        let undo_json: String = tx
            .query_row(
                "SELECT undo_stack FROM layout_position WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("layout_commit_undo_read"))?;
        let mut undo: Vec<String> = serde_json::from_str(&undo_json)
            .map_err(|_| ArchiveError::Write("layout_commit_undo_parse"))?;
        undo.push(current_step);
        let undo_json = serde_json::to_string(&undo)
            .map_err(|_| ArchiveError::Write("layout_commit_undo_serialize"))?;
        let next_step: i64 = tx
            .query_row(
                "SELECT next_step FROM layout_position WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("layout_commit_next_read"))?;
        let step_id = format!("s{next_step}");

        tx.execute(
            "UPDATE layout_asset SET
                 display_name = ?2, revision = ?3, revision_token = ?4,
                 document = ?5, content_key = ?6, view_state = ?7, updated_at = ?8
              WHERE asset_id = ?1",
            params![
                asset_id,
                display_name,
                new_revision as i64,
                token,
                text,
                key,
                view_state,
                timestamp,
            ],
        )
        .map_err(|_| ArchiveError::Write("layout_commit_asset"))?;
        tx.execute(
            "INSERT INTO layout_step (
                 step_id, asset_id, ordinal, revision, document_schema, engine, document, content_key, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                step_id,
                asset_id,
                next_step,
                new_revision as i64,
                i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION),
                lumicraft_core::LAYOUT_ENGINE_VERSION,
                text,
                key,
                timestamp,
            ],
        )
        .map_err(|_| ArchiveError::Write("layout_commit_step"))?;
        tx.execute(
            "UPDATE layout_position SET
                 current_step_id = ?2, undo_stack = ?3, redo_stack = '[]',
                 next_step = ?4, revision = ?5, updated_at = ?6
              WHERE asset_id = ?1",
            params![
                asset_id,
                step_id,
                undo_json,
                next_step + 1,
                new_revision as i64,
                timestamp,
            ],
        )
        .map_err(|_| ArchiveError::Write("layout_commit_position"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("layout_commit_commit"))?;
        Ok(new_revision)
    }

    /// 只更新视图状态（选择、视口），不产生修订、不写历史。
    pub fn touch_layout_view_state(
        &self,
        asset_id: &str,
        view_state: &str,
    ) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        conn.execute(
            "UPDATE layout_asset SET view_state = ?2 WHERE asset_id = ?1",
            params![asset_id, view_state],
        )
        .map_err(|_| ArchiveError::Write("layout_touch_view"))?;
        Ok(())
    }

    /// 读取一整套历史（当前步 + 撤销 + 重做），供重开恢复。
    pub fn load_layout_history(
        &self,
        asset_id: &str,
    ) -> Result<Option<LayoutHistorySnapshot>, ArchiveError> {
        let conn = self.connection()?;
        let pos: Option<(String, String, String, i64, i64)> = conn
            .query_row(
                "SELECT current_step_id, undo_stack, redo_stack, next_step, revision
                   FROM layout_position WHERE asset_id = ?1",
                params![asset_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("layout_history_pos"))?;
        let Some((current_step, undo_json, redo_json, next_step, revision)) = pos else {
            return Ok(None);
        };
        let undo: Vec<String> = serde_json::from_str(&undo_json)
            .map_err(|_| ArchiveError::Write("layout_history_undo"))?;
        let redo: Vec<String> = serde_json::from_str(&redo_json)
            .map_err(|_| ArchiveError::Write("layout_history_redo"))?;
        let load_step = |step_id: &str| -> Result<LayoutStepRecord, ArchiveError> {
            conn.query_row(
                "SELECT revision, document_schema, engine, document, content_key
                   FROM layout_step WHERE asset_id = ?1 AND step_id = ?2",
                params![asset_id, step_id],
                |row| {
                    let revision: i64 = row.get(0)?;
                    let schema: i64 = row.get(1)?;
                    let engine: String = row.get(2)?;
                    let text: String = row.get(3)?;
                    let document = parse_document(&text, schema, &engine)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?;
                    Ok(LayoutStepRecord {
                        step_id: step_id.to_string(),
                        revision: revision as u64,
                        document,
                        content_key: row.get(4)?,
                    })
                },
            )
            .map_err(|_| ArchiveError::Write("layout_history_step"))
        };
        let current = load_step(&current_step)?;
        let mut undo_steps = Vec::new();
        for id in &undo {
            undo_steps.push(load_step(id)?);
        }
        let mut redo_steps = Vec::new();
        for id in &redo {
            redo_steps.push(load_step(id)?);
        }
        let _ = revision;
        Ok(Some(LayoutHistorySnapshot {
            position: LayoutHistoryPosition {
                current_step_id: current_step.clone(),
                undo,
                redo,
                next_step: next_step as u64,
            },
            current,
            undo: undo_steps,
            redo: redo_steps,
        }))
    }

    /// 删除一份作品／模板及其历史；已发布的库外对象由上层保留，不在此清理。
    pub fn delete_layout_asset(&self, asset_id: &str) -> Result<(), ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("layout_delete_begin"))?;
        tx.execute(
            "DELETE FROM layout_position WHERE asset_id = ?1",
            params![asset_id],
        )
        .map_err(|_| ArchiveError::Write("layout_delete_pos"))?;
        tx.execute(
            "DELETE FROM layout_step WHERE asset_id = ?1",
            params![asset_id],
        )
        .map_err(|_| ArchiveError::Write("layout_delete_steps"))?;
        tx.execute(
            "DELETE FROM layout_asset WHERE asset_id = ?1",
            params![asset_id],
        )
        .map_err(|_| ArchiveError::Write("layout_delete_asset"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("layout_delete_commit"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_archive(tag: &str) -> (PathBuf, Archive) {
        let dir = std::env::temp_dir().join(format!(
            "lc-v323-layout-{tag}-{}-{}",
            std::process::id(),
            now()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let archive = Archive::open(&dir).unwrap();
        (dir, archive)
    }

    #[test]
    fn create_load_list_roundtrip() {
        let (_dir, archive) = temp_archive("roundtrip");
        let doc = LayoutDocument::blank(1920, 1080);
        archive
            .create_layout_asset("w1", LayoutAssetKind::Work, "作品一", &doc, "")
            .unwrap();
        let loaded = archive.load_layout_asset("w1").unwrap().unwrap();
        assert_eq!(loaded.revision, 1);
        assert_eq!(loaded.document, doc);
        let list = archive.list_layout_assets(LayoutAssetKind::Work).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].asset_id, "w1");
        assert_eq!(
            archive
                .list_layout_assets(LayoutAssetKind::Template)
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn commit_step_advances_revision_and_history() {
        let (_dir, archive) = temp_archive("commit");
        let doc = LayoutDocument::blank(800, 600);
        archive
            .create_layout_asset("w2", LayoutAssetKind::Work, "作品二", &doc, "")
            .unwrap();
        let mut changed = doc.clone();
        changed.canvas_width = 1200;
        let rev = archive
            .commit_layout_step("w2", 1, "作品二改", &changed, "sel:v1")
            .unwrap();
        assert_eq!(rev, 2);
        let loaded = archive.load_layout_asset("w2").unwrap().unwrap();
        assert_eq!(loaded.revision, 2);
        assert_eq!(loaded.document.canvas_width, 1200);
        assert_eq!(loaded.view_state, "sel:v1");
        let history = archive.load_layout_history("w2").unwrap().unwrap();
        assert_eq!(history.undo.len(), 1);
        assert_eq!(history.current.document.canvas_width, 1200);
    }

    #[test]
    fn stale_revision_rejected_without_write() {
        let (_dir, archive) = temp_archive("stale");
        let doc = LayoutDocument::blank(100, 100);
        archive
            .create_layout_asset("w3", LayoutAssetKind::Work, "作品三", &doc, "")
            .unwrap();
        let mut changed = doc.clone();
        changed.canvas_height = 200;
        assert!(
            archive
                .commit_layout_step("w3", 5, "x", &changed, "")
                .is_err()
        );
        let loaded = archive.load_layout_asset("w3").unwrap().unwrap();
        assert_eq!(loaded.document.canvas_height, 100, "失败不写入");
    }

    #[test]
    fn touch_view_state_does_not_change_revision() {
        let (_dir, archive) = temp_archive("view");
        let doc = LayoutDocument::blank(100, 100);
        archive
            .create_layout_asset("w4", LayoutAssetKind::Work, "作品四", &doc, "")
            .unwrap();
        archive
            .touch_layout_view_state("w4", "viewport:2.0")
            .unwrap();
        let loaded = archive.load_layout_asset("w4").unwrap().unwrap();
        assert_eq!(loaded.revision, 1);
        assert_eq!(loaded.view_state, "viewport:2.0");
    }

    #[test]
    fn templates_are_separate_kind() {
        let (_dir, archive) = temp_archive("template");
        let doc = LayoutDocument::blank(100, 100);
        archive
            .create_layout_asset("t1", LayoutAssetKind::Template, "模板一", &doc, "")
            .unwrap();
        assert_eq!(
            archive
                .list_layout_assets(LayoutAssetKind::Template)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            archive
                .list_layout_assets(LayoutAssetKind::Work)
                .unwrap()
                .len(),
            0
        );
        archive.delete_layout_asset("t1").unwrap();
        assert!(archive.load_layout_asset("t1").unwrap().is_none());
    }
}

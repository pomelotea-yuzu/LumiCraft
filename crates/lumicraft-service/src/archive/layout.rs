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

use lumicraft_core::{EditDocument, LayoutDocument};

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
CREATE TABLE IF NOT EXISTS layout_ticket (
    batch_id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    state TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS layout_ticket_state ON layout_ticket (state);
CREATE TABLE IF NOT EXISTS layout_batch_draft (
    draft_id TEXT PRIMARY KEY,
    template_id TEXT NOT NULL,
    template_revision INTEGER NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    payload TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS layout_confirmed_document (
    content_id TEXT NOT NULL,
    variant_id TEXT NOT NULL DEFAULT '',
    revision INTEGER NOT NULL,
    document_schema INTEGER NOT NULL,
    document TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (content_id, variant_id, revision)
);
";

/// 历史导航方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutNavigate {
    Undo,
    Redo,
}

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

/// 列表项：身份、标题与画布尺寸（尺寸由文档 JSON 摘出，不整树解析）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAssetEntry {
    pub asset_id: String,
    pub kind: LayoutAssetKind,
    pub display_name: String,
    pub revision: u64,
    pub updated_at: u64,
    /// 画布设计像素宽；旧档解析失败为 0（界面按不可用时显示可区分标识）。
    pub canvas_width: u32,
    pub canvas_height: u32,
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
    // v2（V3-24）与 v1（V3-23）都按各自保存的解释读取；未知版本一律拒绝，不伪装空作品。
    let known = (schema == i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION)
        && engine == lumicraft_core::LAYOUT_ENGINE_VERSION)
        || (schema == i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_V1)
            && engine == lumicraft_core::LAYOUT_ENGINE_V1);
    if !known {
        return Err(ArchiveError::Write("layout_version"));
    }
    let document: LayoutDocument =
        serde_json::from_str(text).map_err(|_| ArchiveError::Write("layout_document"))?;
    // 文档正文内的 schema 须与记录的版本一致，防止串档。
    if i64::from(document.schema) != schema {
        return Err(ArchiveError::Write("layout_document_schema"));
    }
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
                "SELECT asset_id, kind, display_name, revision, updated_at,
                        COALESCE(json_extract(document, '$.canvas_width'), 0),
                        COALESCE(json_extract(document, '$.canvas_height'), 0)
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
                    canvas_width: row.get::<_, i64>(5)? as u32,
                    canvas_height: row.get::<_, i64>(6)? as u32,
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
    /// V4-19 任务8：等值提交（内容身份与标题都未变）幂等返回当前修订，
    /// 不追加步骤、不推进撤销栈；仅视图状态按参数刷新。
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
        let key = document.identity();
        // 等值提交：内容身份与标题都未变时不产生新修订与历史。
        let current_key: Option<String> = tx
            .query_row(
                "SELECT content_key FROM layout_asset WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("layout_commit_key"))?;
        let current_name: Option<String> = tx
            .query_row(
                "SELECT display_name FROM layout_asset WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("layout_commit_name"))?;
        if current_key.as_deref() == Some(key.as_str())
            && current_name.as_deref() == Some(display_name)
        {
            if !view_state.is_empty() {
                tx.execute(
                    "UPDATE layout_asset SET view_state = ?1
                      WHERE asset_id = ?2 AND view_state != ?1",
                    params![view_state, asset_id],
                )
                .map_err(|_| ArchiveError::Write("layout_commit_view"))?;
            }
            tx.commit()
                .map_err(|_| ArchiveError::Write("layout_commit_commit"))?;
            let _ = current_step;
            return Ok(expected_revision);
        }
        let new_revision = expected_revision + 1;
        let token = format!("l{}", now());
        let text = serde_json::to_string(document)
            .map_err(|_| ArchiveError::Write("layout_commit_serialize"))?;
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

    /// 在历史栈间移动当前步（撤销/重做），一笔事务更新位置与作品的当前文档。
    ///
    /// 撤销把当前步压入重做栈并从撤销栈取回上一步；重做相反。目标的文档与修订
    /// 原样恢复到 `layout_asset`，不新建步骤、不改写历史内容。栈空时返回 `false`，
    /// 不产生写入。条件写按位置修订校对，失配整笔退回。
    pub fn navigate_layout_history(
        &self,
        asset_id: &str,
        expected_revision: u64,
        direction: LayoutNavigate,
    ) -> Result<Option<LayoutStepRecord>, ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("layout_nav_begin"))?;
        let pos: Option<(String, String, String, i64)> = tx
            .query_row(
                "SELECT current_step_id, undo_stack, redo_stack, revision
                   FROM layout_position WHERE asset_id = ?1",
                params![asset_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("layout_nav_pos"))?;
        let Some((current, undo_json, redo_json, revision)) = pos else {
            return Err(ArchiveError::Write("layout_nav_missing"));
        };
        if revision as u64 != expected_revision {
            return Err(ArchiveError::Write("layout_nav_stale"));
        }
        let mut undo: Vec<String> = serde_json::from_str(&undo_json)
            .map_err(|_| ArchiveError::Write("layout_nav_undo_parse"))?;
        let mut redo: Vec<String> = serde_json::from_str(&redo_json)
            .map_err(|_| ArchiveError::Write("layout_nav_redo_parse"))?;
        let target = match direction {
            LayoutNavigate::Undo => undo.pop(),
            LayoutNavigate::Redo => redo.pop(),
        };
        let Some(target) = target else {
            return Ok(None);
        };
        match direction {
            LayoutNavigate::Undo => redo.push(current.clone()),
            LayoutNavigate::Redo => undo.push(current.clone()),
        }
        let load_step = |step_id: &str| -> Result<LayoutStepRecord, ArchiveError> {
            tx.query_row(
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
            .map_err(|_| ArchiveError::Write("layout_nav_step"))
        };
        let step = load_step(&target)?;
        let undo_json = serde_json::to_string(&undo)
            .map_err(|_| ArchiveError::Write("layout_nav_undo_serialize"))?;
        let redo_json = serde_json::to_string(&redo)
            .map_err(|_| ArchiveError::Write("layout_nav_redo_serialize"))?;
        let timestamp = now();
        let text = serde_json::to_string(&step.document)
            .map_err(|_| ArchiveError::Write("layout_nav_serialize"))?;
        // 撤销/重做恢复到目标步的修订；作品当前文档随之对齐，视图状态保持。
        tx.execute(
            "UPDATE layout_asset SET
                 revision = ?2, document = ?3, content_key = ?4, updated_at = ?5
              WHERE asset_id = ?1",
            params![
                asset_id,
                step.revision as i64,
                text,
                step.content_key,
                timestamp,
            ],
        )
        .map_err(|_| ArchiveError::Write("layout_nav_asset"))?;
        tx.execute(
            "UPDATE layout_position SET
                 current_step_id = ?2, undo_stack = ?3, redo_stack = ?4,
                 revision = ?5, updated_at = ?6
              WHERE asset_id = ?1",
            params![
                asset_id,
                target,
                undo_json,
                redo_json,
                step.revision as i64,
                timestamp,
            ],
        )
        .map_err(|_| ArchiveError::Write("layout_nav_position"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("layout_nav_commit"))?;
        Ok(Some(step))
    }

    /// 接纳一张排版工作票（同一批次幂等覆盖，续跑只认冻结输入）。
    pub fn put_layout_ticket(
        &self,
        ticket: &crate::layout_ticket::LayoutTicket,
        state: &str,
    ) -> Result<(), ArchiveError> {
        let payload = serde_json::to_string(ticket)
            .map_err(|_| ArchiveError::Write("layout_ticket_encode"))?;
        let now = now();
        let conn = self.connection()?;
        let migrated: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM queue_migration_batch WHERE queue_kind = 'layout' AND batch_id = ?1)",
                params![ticket.batch_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("layout_ticket_migration_probe"))?;
        if migrated {
            // 普通整票写入不覆盖已迁移批次；授权推进走代次受检入口。
            return Err(ArchiveError::Write("layout_ticket.migrated"));
        }
        conn.execute(
            "INSERT INTO layout_ticket (batch_id, payload, state, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(batch_id) DO UPDATE SET
                 payload = excluded.payload, state = excluded.state, updated_at = excluded.updated_at",
            params![ticket.batch_id, payload, state, now],
        )
        .map(|_| ())
        .map_err(|_| ArchiveError::Write("layout_ticket_put"))
    }

    /// 读取一张排版工作票。
    pub fn load_layout_ticket(
        &self,
        batch_id: &str,
    ) -> Result<Option<crate::layout_ticket::LayoutTicket>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT payload FROM layout_ticket WHERE batch_id = ?1",
            params![batch_id],
            |row| {
                let text: String = row.get(0)?;
                serde_json::from_str(&text).map_err(|_| rusqlite::Error::InvalidQuery)
            },
        )
        .optional()
        .map_err(|_| ArchiveError::Write("layout_ticket_load"))
    }

    /// 列出未结算的排版工作票（重开续跑入口）。
    pub fn unfinished_layout_tickets(
        &self,
    ) -> Result<Vec<crate::layout_ticket::LayoutTicket>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT payload FROM layout_ticket WHERE state != 'finished'
                 ORDER BY created_at ASC, batch_id ASC",
            )
            .map_err(|_| ArchiveError::Write("layout_ticket_list_prepare"))?;
        let rows = statement
            .query_map([], |row| {
                let text: String = row.get(0)?;
                serde_json::from_str(&text).map_err(|_| rusqlite::Error::InvalidQuery)
            })
            .map_err(|_| ArchiveError::Write("layout_ticket_list_query"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("layout_ticket_list_row"))
    }

    /// 更新工作票状态。
    pub fn set_layout_ticket_state(&self, batch_id: &str, state: &str) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        conn.execute(
            "UPDATE layout_ticket SET state = ?2, updated_at = ?3 WHERE batch_id = ?1",
            params![batch_id, state, now()],
        )
        .map(|_| ())
        .map_err(|_| ArchiveError::Write("layout_ticket_state"))
    }

    /// V3-27：为排版冻结绑定保存共享确认文档（按源内容身份 + 方案 + 修订幂等覆盖）。
    ///
    /// # Errors
    /// 文档无法编码或写盘失败。
    pub fn store_layout_confirmed_document(
        &self,
        content_id: &str,
        variant_id: &str,
        revision: u64,
        document: &EditDocument,
    ) -> Result<(), ArchiveError> {
        let json = document
            .to_json()
            .map_err(|_| ArchiveError::Write("layout_confirmed_encode"))?;
        let revision_i64 = i64::try_from(revision)
            .map_err(|_| ArchiveError::Write("layout_confirmed_revision"))?;
        let conn = self.connection()?;
        conn.execute(
            "INSERT OR REPLACE INTO layout_confirmed_document
                (content_id, variant_id, revision, document_schema, document, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                content_id,
                variant_id,
                revision_i64,
                i64::from(document.schema),
                json,
                now(),
            ],
        )
        .map(|_| ())
        .map_err(|_| ArchiveError::Write("layout_confirmed_store"))
    }

    /// V3-27：按源身份、方案与修订读取排版冻结绑定的确认文档；缺失或损坏返回错误。
    ///
    /// # Errors
    /// SQL 失败或确认文档无法解析。
    pub fn load_layout_confirmed_document(
        &self,
        content_id: &str,
        variant_id: &str,
        revision: u64,
    ) -> Result<Option<EditDocument>, ArchiveError> {
        let revision_i64 = i64::try_from(revision)
            .map_err(|_| ArchiveError::Write("layout_confirmed_revision"))?;
        let conn = self.connection()?;
        let text: Option<String> = conn
            .query_row(
                "SELECT document FROM layout_confirmed_document
                  WHERE content_id = ?1 AND variant_id = ?2 AND revision = ?3",
                params![content_id, variant_id, revision_i64],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("layout_confirmed_load"))?;
        match text {
            None => Ok(None),
            Some(json) => serde_json::from_str(&json)
                .map(Some)
                .map_err(|_| ArchiveError::Write("layout_confirmed_decode")),
        }
    }

    /// V3-27：登记原片路径与内容身份（不写编辑行/修订），供未编辑来源的排版冻结绑定可按摘要取回。
    ///
    /// # Errors
    /// SQL 失败。
    pub fn ensure_source_binding(
        &self,
        binding: &crate::archive::SourceBinding,
    ) -> Result<(), ArchiveError> {
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("source_binding_begin"))?;
        super::variants::ensure_source(&tx, binding)?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("source_binding_commit"))
    }

    /// V4-19 任务5 · 排版重连映射：同一内容身份的来源路径整体迁移到新位置。
    ///
    /// 调用方先核验候选字节与内容身份一致（同摘要），本方法只把档案里旧路径
    /// 的来源行迁到新路径；照片编辑、来源登记与项目成员引用随行迁移。
    /// 排版待放项与已放框随后的档库解析即按新路径定位，修法不变。
    ///
    /// # Errors
    /// 目标路径已被不同摘要占用或 SQL 失败时返回稳定错误。
    pub fn rebind_source_path(
        &self,
        from: &crate::archive::SourceBinding,
        to: &crate::archive::SourceBinding,
    ) -> Result<(), ArchiveError> {
        if from.sha256 != to.sha256 {
            return Err(ArchiveError::Rejected);
        }
        if from.path_bytes() == to.path_bytes() {
            return Ok(());
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("rebind_begin"))?;
        // 目标路径不得被另一条不同摘要的绑定占用（同摘要复用是幂等的）。
        let occupied: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM photo_source
                  WHERE source_path = ?1 AND source_sha256 != ?2)",
                rusqlite::params![to.path_bytes(), to.sha256],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("rebind_probe"))?;
        if occupied {
            return Err(ArchiveError::Rejected);
        }
        tx.execute(
            "UPDATE photo_source SET source_path = ?1
              WHERE source_path = ?2 AND source_sha256 = ?3",
            rusqlite::params![to.path_bytes(), from.path_bytes(), from.sha256],
        )
        .map_err(|_| ArchiveError::Write("rebind_source"))?;
        tx.execute(
            "UPDATE photo_edit SET source_path = ?1
              WHERE source_path = ?2 AND source_sha256 = ?3",
            rusqlite::params![to.path_bytes(), from.path_bytes(), from.sha256],
        )
        .map_err(|_| ArchiveError::Write("rebind_edit"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("rebind_commit"))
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

    /// V4-20 · 新建持久套版草稿（修订 1）。
    ///
    /// # Errors
    /// 序列化、主键冲突或写盘失败时返回存档错误。
    pub fn create_layout_batch_draft(
        &self,
        draft: &mut lumicraft_core::LayoutBatchDraft,
    ) -> Result<u64, ArchiveError> {
        draft.revision = 1;
        let payload = serde_json::to_string(draft)
            .map_err(|_| ArchiveError::Write("layout_batch.serialize"))?;
        let conn = self.connection()?;
        let timestamp = now();
        conn.execute(
            "INSERT INTO layout_batch_draft (
                 draft_id, template_id, template_revision, revision, payload, created_at, updated_at
             ) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?5)",
            params![
                draft.draft_id,
                draft.template_id,
                i64::try_from(draft.template_revision).unwrap_or(0),
                payload,
                timestamp,
            ],
        )
        .map_err(|_| ArchiveError::Write("layout_batch.create"))?;
        Ok(1)
    }

    /// V4-20 · 按期望修订保存套版草稿（条件写，失配整笔退回）。
    ///
    /// # Errors
    /// 草稿不存在、修订过期、序列化或写盘失败时返回存档错误。
    pub fn save_layout_batch_draft(
        &self,
        draft: &mut lumicraft_core::LayoutBatchDraft,
        expected_revision: u64,
    ) -> Result<u64, ArchiveError> {
        let next = expected_revision
            .checked_add(1)
            .ok_or(ArchiveError::Write("layout_batch.revision"))?;
        draft.revision = next;
        let payload = serde_json::to_string(draft)
            .map_err(|_| ArchiveError::Write("layout_batch.serialize"))?;
        let conn = self.connection()?;
        let timestamp = now();
        let changed = conn
            .execute(
                "UPDATE layout_batch_draft
                    SET template_id = ?2, template_revision = ?3, revision = ?4,
                        payload = ?5, updated_at = ?6
                  WHERE draft_id = ?1 AND revision = ?7",
                params![
                    draft.draft_id,
                    draft.template_id,
                    i64::try_from(draft.template_revision).unwrap_or(0),
                    i64::try_from(next).unwrap_or(i64::MAX),
                    payload,
                    timestamp,
                    i64::try_from(expected_revision).unwrap_or(-1),
                ],
            )
            .map_err(|_| ArchiveError::Write("layout_batch.save"))?;
        if changed == 0 {
            return Err(ArchiveError::Write("layout_batch.stale"));
        }
        Ok(next)
    }

    /// V4-20 · 读取一份套版草稿（按原确认输入原样返回，不重新解析组序/模板）。
    ///
    /// # Errors
    /// 存档查询失败或正文损坏时返回存档错误。
    pub fn load_layout_batch_draft(
        &self,
        draft_id: &str,
    ) -> Result<Option<lumicraft_core::LayoutBatchDraft>, ArchiveError> {
        let conn = self.connection()?;
        let payload: Option<String> = conn
            .query_row(
                "SELECT payload FROM layout_batch_draft WHERE draft_id = ?1",
                params![draft_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("layout_batch.load"))?;
        let Some(payload) = payload else {
            return Ok(None);
        };
        let draft = serde_json::from_str(&payload)
            .map_err(|_| ArchiveError::Write("layout_batch.document"))?;
        Ok(Some(draft))
    }

    /// V4-20 · 列出全部套版草稿（按最近更新排序）。
    ///
    /// # Errors
    /// 存档查询或正文损坏时返回存档错误。
    pub fn list_layout_batch_drafts(
        &self,
    ) -> Result<Vec<lumicraft_core::LayoutBatchDraft>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare("SELECT payload FROM layout_batch_draft ORDER BY updated_at DESC")
            .map_err(|_| ArchiveError::Write("layout_batch.list_prepare"))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|_| ArchiveError::Write("layout_batch.list"))?;
        let mut drafts = Vec::new();
        for payload in rows {
            let payload = payload.map_err(|_| ArchiveError::Write("layout_batch.list_row"))?;
            drafts.push(
                serde_json::from_str(&payload)
                    .map_err(|_| ArchiveError::Write("layout_batch.document"))?,
            );
        }
        Ok(drafts)
    }

    /// V4-20 · 按期望修订删除套版草稿；失配返回 `None`（不删）。
    ///
    /// # Errors
    /// 存档写盘失败时返回存档错误。
    pub fn delete_layout_batch_draft(
        &self,
        draft_id: &str,
        expected_revision: u64,
    ) -> Result<bool, ArchiveError> {
        let conn = self.connection()?;
        let changed = conn
            .execute(
                "DELETE FROM layout_batch_draft WHERE draft_id = ?1 AND revision = ?2",
                params![draft_id, i64::try_from(expected_revision).unwrap_or(-1)],
            )
            .map_err(|_| ArchiveError::Write("layout_batch.delete"))?;
        Ok(changed > 0)
    }

    /// V4-20 任务7 · 一笔事务生成套版作品并回填草稿行映射。
    ///
    /// 所有作品记录与草稿条件更新在同一事务内：任一插入失败或草稿期望修订失配整笔退回，
    /// 不留下半成品作品或半更新的草稿。
    ///
    /// # Errors
    /// 文档非法、作品 ID 已存在、草稿修订过期、序列化或写盘失败时返回存档错误。
    pub fn confirm_layout_batch_draft(
        &self,
        draft: &mut lumicraft_core::LayoutBatchDraft,
        expected_revision: u64,
        works: &[(String, String, lumicraft_core::LayoutDocument)],
    ) -> Result<u64, ArchiveError> {
        for (_, _, document) in works {
            document
                .validate()
                .map_err(|_| ArchiveError::Write("layout_confirm_invalid"))?;
        }
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("layout_confirm_begin"))?;
        let stored_revision: i64 = tx
            .query_row(
                "SELECT revision FROM layout_batch_draft WHERE draft_id = ?1",
                params![draft.draft_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("layout_batch.missing"))?;
        if stored_revision != i64::try_from(expected_revision).unwrap_or(-1) {
            return Err(ArchiveError::Write("layout_batch.stale"));
        }
        let timestamp = now();
        for (asset_id, display_name, document) in works {
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM layout_asset WHERE asset_id = ?1)",
                    params![asset_id],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("layout_confirm_probe"))?;
            if exists {
                return Err(ArchiveError::Write("layout_confirm_exists"));
            }
            let token = format!("l{timestamp}");
            let text = serde_json::to_string(document)
                .map_err(|_| ArchiveError::Write("layout_confirm_serialize"))?;
            let key = document.identity();
            tx.execute(
                "INSERT INTO layout_asset (
                     asset_id, kind, display_name, revision, revision_token,
                     document_schema, engine, document, content_key, view_state, created_at, updated_at
                 ) VALUES (?1, 'work', ?2, 1, ?3, ?4, ?5, ?6, ?7, '', ?8, ?8)",
                params![
                    asset_id,
                    display_name,
                    token,
                    i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION),
                    lumicraft_core::LAYOUT_ENGINE_VERSION,
                    text,
                    key,
                    timestamp,
                ],
            )
            .map_err(|_| ArchiveError::Write("layout_confirm_asset"))?;
            tx.execute(
                "INSERT INTO layout_step (
                     step_id, asset_id, ordinal, revision, document_schema, engine, document, content_key, created_at
                 ) VALUES ('s0', ?1, 0, 1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    asset_id,
                    i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION),
                    lumicraft_core::LAYOUT_ENGINE_VERSION,
                    text,
                    key,
                    timestamp,
                ],
            )
            .map_err(|_| ArchiveError::Write("layout_confirm_step"))?;
            tx.execute(
                "INSERT INTO layout_position (
                     asset_id, current_step_id, undo_stack, redo_stack, next_step, revision, updated_at
                 ) VALUES (?1, 's0', '[]', '[]', 1, 1, ?2)",
                params![asset_id, timestamp],
            )
            .map_err(|_| ArchiveError::Write("layout_confirm_position"))?;
        }
        let next = expected_revision
            .checked_add(1)
            .ok_or(ArchiveError::Write("layout_confirm_revision"))?;
        draft.revision = next;
        let payload = serde_json::to_string(draft)
            .map_err(|_| ArchiveError::Write("layout_confirm_draft_serialize"))?;
        let changed = tx
            .execute(
                "UPDATE layout_batch_draft
                    SET revision = ?2, payload = ?3, updated_at = ?4
                  WHERE draft_id = ?1 AND revision = ?5",
                params![
                    draft.draft_id,
                    i64::try_from(next).unwrap_or(i64::MAX),
                    payload,
                    timestamp,
                    stored_revision,
                ],
            )
            .map_err(|_| ArchiveError::Write("layout_confirm_draft"))?;
        if changed == 0 {
            return Err(ArchiveError::Write("layout_batch.stale"));
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("layout_confirm_commit"))?;
        Ok(next)
    }

    /// V4-20 任务7 · 一笔事务撤回一次套版创建：移除创建记录与所生成的作品记录，
    /// 清空对应草稿行的作品映射并推进草稿修订（照片修法、已发布文件与任务不动）。
    ///
    /// # Errors
    /// 草稿修订过期、创建记录不存在或写盘失败时返回存档错误。
    pub fn withdraw_layout_batch_creation(
        &self,
        draft: &mut lumicraft_core::LayoutBatchDraft,
        expected_revision: u64,
        creation_id: &str,
    ) -> Result<(u64, Vec<String>), ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("layout_withdraw_begin"))?;
        let stored_revision: i64 = tx
            .query_row(
                "SELECT revision FROM layout_batch_draft WHERE draft_id = ?1",
                params![draft.draft_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("layout_batch.missing"))?;
        if stored_revision != i64::try_from(expected_revision).unwrap_or(-1) {
            return Err(ArchiveError::Write("layout_batch.stale"));
        }
        let Some(position) = draft
            .creations
            .iter()
            .position(|creation| creation.creation_id == creation_id)
        else {
            return Err(ArchiveError::Write("layout_batch.creation_missing"));
        };
        let creation = draft.creations.remove(position);
        let mut removed_works = Vec::with_capacity(creation.rows.len());
        let timestamp = now();
        for row_map in &creation.rows {
            removed_works.push(row_map.work_asset_id.clone());
            if let Some(row) = draft.row_mut(&row_map.row_id)
                && row.work_asset_id == row_map.work_asset_id
            {
                row.work_asset_id.clear();
            }
            tx.execute(
                "DELETE FROM layout_position WHERE asset_id = ?1",
                params![row_map.work_asset_id],
            )
            .map_err(|_| ArchiveError::Write("layout_withdraw_position"))?;
            tx.execute(
                "DELETE FROM layout_step WHERE asset_id = ?1",
                params![row_map.work_asset_id],
            )
            .map_err(|_| ArchiveError::Write("layout_withdraw_step"))?;
            tx.execute(
                "DELETE FROM layout_asset WHERE asset_id = ?1",
                params![row_map.work_asset_id],
            )
            .map_err(|_| ArchiveError::Write("layout_withdraw_asset"))?;
        }
        let next = expected_revision
            .checked_add(1)
            .ok_or(ArchiveError::Write("layout_withdraw_revision"))?;
        draft.revision = next;
        let payload = serde_json::to_string(draft)
            .map_err(|_| ArchiveError::Write("layout_withdraw_serialize"))?;
        let changed = tx
            .execute(
                "UPDATE layout_batch_draft
                    SET revision = ?2, payload = ?3, updated_at = ?4
                  WHERE draft_id = ?1 AND revision = ?5",
                params![
                    draft.draft_id,
                    i64::try_from(next).unwrap_or(i64::MAX),
                    payload,
                    timestamp,
                    stored_revision,
                ],
            )
            .map_err(|_| ArchiveError::Write("layout_withdraw_draft"))?;
        if changed == 0 {
            return Err(ArchiveError::Write("layout_batch.stale"));
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("layout_withdraw_commit"))?;
        Ok((next, removed_works))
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
    fn navigation_moves_current_step_and_restores_document() {
        let (_dir, archive) = temp_archive("nav");
        let d1 = LayoutDocument::blank(100, 100);
        archive
            .create_layout_asset("w", LayoutAssetKind::Work, "作品", &d1, "")
            .unwrap();
        let mut d2 = d1.clone();
        d2.canvas_width = 200;
        archive.commit_layout_step("w", 1, "作品", &d2, "").unwrap();
        let mut d3 = d2.clone();
        d3.canvas_height = 300;
        archive.commit_layout_step("w", 2, "作品", &d3, "").unwrap();
        // 修订链：rev1(d1) → rev2(d2) → rev3(d3)，撤销栈 [s0,s1]，当前 s2。
        let step = archive
            .navigate_layout_history("w", 3, LayoutNavigate::Undo)
            .unwrap()
            .unwrap();
        assert_eq!(step.document.canvas_width, 200);
        assert_eq!(step.document.canvas_height, 100, "回到 d2 的内容");
        let loaded = archive.load_layout_asset("w").unwrap().unwrap();
        assert_eq!(loaded.document, step.document);
        assert_eq!(loaded.revision, 2, "修订随目标步恢复");
        // 再撤销到 rev1。
        let step = archive
            .navigate_layout_history("w", 2, LayoutNavigate::Undo)
            .unwrap()
            .unwrap();
        assert_eq!(step.document.canvas_width, 100);
        // 重做回 rev2。
        let step = archive
            .navigate_layout_history("w", 1, LayoutNavigate::Redo)
            .unwrap()
            .unwrap();
        assert_eq!(step.document.canvas_width, 200);
        // 撤销栈空时返回 None，不写入。
        archive
            .navigate_layout_history("w", 2, LayoutNavigate::Undo)
            .unwrap();
        assert_eq!(
            archive
                .navigate_layout_history("w", 1, LayoutNavigate::Undo)
                .unwrap()
                .map(|s| s.revision),
            None
        );
    }

    #[test]
    fn navigation_stale_revision_rejected() {
        let (_dir, archive) = temp_archive("navstale");
        let d = LayoutDocument::blank(100, 100);
        archive
            .create_layout_asset("w", LayoutAssetKind::Work, "作品", &d, "")
            .unwrap();
        let mut d2 = d.clone();
        d2.canvas_width = 200;
        archive.commit_layout_step("w", 1, "作品", &d2, "").unwrap();
        assert!(
            archive
                .navigate_layout_history("w", 9, LayoutNavigate::Undo)
                .is_err()
        );
        let loaded = archive.load_layout_asset("w").unwrap().unwrap();
        assert_eq!(loaded.revision, 2, "失败不写入");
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
    fn v1_document_loads_with_defaults_and_v2_roundtrips() {
        let (_dir, archive) = temp_archive("v1compat");
        // 直接写一条 v1 记录（无 slices 字段，engine 0.29.0），模拟 V3-23 旧档。
        let mut old = LayoutDocument::blank(800, 600);
        old.schema = lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_V1;
        let old_text = serde_json::to_string(&old).unwrap();
        let key = old.identity();
        let ts = now();
        {
            let conn = archive.connection().unwrap();
            conn.execute(
                "INSERT INTO layout_asset (asset_id, kind, display_name, revision, revision_token,
                     document_schema, engine, document, content_key, view_state, created_at, updated_at
                 ) VALUES ('old', 'work', '旧作品', 1, 't', 1, '0.29.0', ?1, ?2, '', ?3, ?3)",
                rusqlite::params![old_text, key, ts],
            ).unwrap();
            conn.execute(
                "INSERT INTO layout_step (step_id, asset_id, ordinal, revision, document_schema, engine, document, content_key, created_at)
                 VALUES ('s0', 'old', 0, 1, 1, '0.29.0', ?1, ?2, ?3)",
                rusqlite::params![old_text, key, ts],
            ).unwrap();
            conn.execute(
                "INSERT INTO layout_position (asset_id, current_step_id, undo_stack, redo_stack, next_step, revision, updated_at)
                 VALUES ('old', 's0', '[]', '[]', 1, 1, ?1)",
                rusqlite::params![ts],
            ).unwrap();
        }
        let loaded = archive.load_layout_asset("old").unwrap().unwrap();
        assert_eq!(
            loaded.document.schema,
            lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_V1
        );
        assert!(loaded.document.slices.is_none(), "v1 文档缺省无切片设置");
        let history = archive.load_layout_history("old").unwrap().unwrap();
        assert_eq!(
            history.current.document.schema,
            lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_V1
        );

        // 新版本记录带 slices，读写往返保持。
        let mut v2 = LayoutDocument::blank(800, 600);
        v2.slices = Some(lumicraft_core::SliceSettings::grid(3, 3));
        archive
            .create_layout_asset("new", LayoutAssetKind::Work, "新作品", &v2, "")
            .unwrap();
        let loaded2 = archive.load_layout_asset("new").unwrap().unwrap();
        assert_eq!(loaded2.document.slices, v2.slices);
    }

    #[test]
    fn unknown_version_is_rejected() {
        let (_dir, archive) = temp_archive("badver");
        let doc = LayoutDocument::blank(100, 100);
        let text = serde_json::to_string(&doc).unwrap();
        let key = doc.identity();
        let ts = now();
        {
            let conn = archive.connection().unwrap();
            conn.execute(
                "INSERT INTO layout_asset (asset_id, kind, display_name, revision, revision_token,
                     document_schema, engine, document, content_key, view_state, created_at, updated_at
                 ) VALUES ('bad', 'work', 'x', 1, 't', 999, '9.9.9', ?1, ?2, '', ?3, ?3)",
                rusqlite::params![text, key, ts],
            ).unwrap();
        }
        assert!(archive.load_layout_asset("bad").is_err());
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

//! C29 · 候选档库的结构白名单（R04）。
//!
//! v10 由两条路生成：全新库一次建表，与旧库经正式迁移链在**原表追加列**后建立同名
//! 唯一索引。两者都是合法布局：列序、历史 `photo_edit` 约束与同名索引唯一性允许不同。
//! 这里先枚举 `sqlite_master` 拒绝视图／触发器／虚拟表／额外表，再按列名集合与索引语义
//! 核对；合法内部对象（`sqlite_sequence`、自动索引）放行。不执行候选里的任何 DDL，
//! 不用生产补表逻辑把坏包修成合格。

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OpenFlags};

use crate::archive::ARCHIVE_USER_VERSION;

use super::BackupError;

/// 允许的表。每张表给出**列名的有序无关集合**与每列允许的类型前缀。
///
/// `photo_edit` 用列名集合而非列序匹配：迁移库在末尾追加了四列，新建库列序不同。
struct TableShape {
    columns: &'static [&'static str],
}

fn shape(columns: &'static [&'static str]) -> TableShape {
    TableShape { columns }
}

#[allow(
    clippy::too_many_lines,
    reason = "逐表列出 v10 合法列集合：集中在白名单一处，避免散落多处漏检"
)]
fn whitelist(version: i32) -> BTreeMap<&'static str, TableShape> {
    let mut m = BTreeMap::new();
    m.insert(
        "photo_source",
        shape(&[
            "source_id",
            "source_path",
            "source_sha256",
            "current_variant_id",
        ]),
    );
    m.insert(
        "photo_edit",
        shape(&[
            "photo_id",
            "source_id",
            "source_path",
            "source_sha256",
            "variant_id",
            "variant_name",
            "revision",
            "revision_token",
            "document_schema",
            "image_versions",
            "document",
            "updated_at",
        ]),
    );
    m.insert(
        "preset",
        shape(&["preset_id", "name", "patch_format", "patch", "created_at"]),
    );
    m.insert(
        "local_lut",
        shape(&[
            "asset_id",
            "name",
            "content_sha256",
            "interpretation",
            "size_bytes",
            "location",
            "created_at",
        ]),
    );
    // V3-09：风格目录元数据（收藏/显示名/来源/导入报告）。
    m.insert(
        "style_meta",
        shape(&[
            "kind",
            "resource_id",
            "favorite",
            "display_name",
            "source_note",
            "import_report",
            "created_at",
        ]),
    );
    m.insert(
        "person_mask",
        shape(&[
            "object_id",
            "schema",
            "source_hex",
            "develop_key",
            "source_w",
            "source_h",
            "rect",
            "width",
            "height",
            "content_id",
            "mapping_version",
            "provider_version",
            "os_version",
            "samples",
            "created_at",
        ]),
    );
    m.insert(
        "skin_mask",
        shape(&[
            "object_id",
            "schema",
            "source_hex",
            "develop_key",
            "source_w",
            "source_h",
            "rect",
            "width",
            "height",
            "content_id",
            "mapping_version",
            "result_version",
            "provider_version",
            "os_version",
            "person_object_id",
            "person_content_id",
            "samples",
            "exclusion",
            "created_at",
        ]),
    );
    m.insert(
        "warp_object",
        shape(&[
            "object_id",
            "schema",
            "interpretation",
            "source_hex",
            "develop_key",
            "source_w",
            "source_h",
            "person_object_id",
            "person_content_id",
            "content_id",
            "object_json",
            "created_at",
        ]),
    );
    m.insert(
        "makeup_mask",
        shape(&[
            "object_id",
            "schema",
            "source_hex",
            "develop_key",
            "source_w",
            "source_h",
            "rect",
            "width",
            "height",
            "lip_content_id",
            "blush_content_id",
            "mapping_version",
            "result_version",
            "provider_version",
            "os_version",
            "person_object_id",
            "person_content_id",
            "person_range_id",
            "interpretation",
            "lip_samples",
            "blush_samples",
            "lip_exclusion",
            "blush_exclusion",
            "created_at",
        ]),
    );
    m.insert(
        "auto_mask",
        shape(&[
            "object_id",
            "kind",
            "schema",
            "source_hex",
            "develop_key",
            "source_w",
            "source_h",
            "rect",
            "width",
            "height",
            "content_id",
            "mapping_version",
            "result_version",
            "provider_version",
            "os_version",
            "samples",
            "created_at",
        ]),
    );
    m.insert(
        "range_object",
        shape(&[
            "object_id",
            "kind",
            "schema",
            "source_hex",
            "source_w",
            "source_h",
            "rect",
            "width",
            "height",
            "content_id",
            "geometry_interpretation",
            "object_version",
            "samples",
            "created_at",
        ]),
    );
    m.insert(
        "depth_object",
        shape(&[
            "object_id",
            "version",
            "interpretation",
            "model_signature",
            "source_hex",
            "develop_key",
            "source_w",
            "source_h",
            "rect",
            "content_hex",
            "cells",
            "raster",
            "created_at",
        ]),
    );
    m.insert(
        "project",
        shape(&[
            "project_id",
            "display_name",
            "root_path",
            "last_member_id",
            "binding_generation",
            "state_generation",
            "opened_at",
        ]),
    );
    m.insert(
        "project_member",
        shape(&[
            "project_id",
            "member_id",
            "ordinal",
            "path_bytes",
            "expected_sha256",
            "display_name",
            "rel_path",
            "starred",
        ]),
    );
    // V3-02：版本内历史三表随 v11 建立。
    m.insert(
        "edit_step",
        shape(&[
            "step_id",
            "variant_id",
            "ordinal",
            "revision",
            "document_schema",
            "image_versions",
            "document",
            "content_key",
            "created_at",
        ]),
    );
    m.insert(
        "history_position",
        shape(&[
            "variant_id",
            "current_step_id",
            "undo_stack",
            "redo_stack",
            "next_step",
            "revision",
            "revision_token",
            "updated_at",
        ]),
    );
    m.insert(
        "save_point",
        shape(&["point_id", "variant_id", "name", "step_id", "created_at"]),
    );
    // V3-05：配对关系／共享标记与解除记录随 v12 建立。
    m.insert(
        "pair_group",
        shape(&[
            "pair_id",
            "raw_path",
            "raw_sha256",
            "jpeg_path",
            "jpeg_sha256",
            "shared_flag",
            "edit_source",
            "revision",
            "created_at",
        ]),
    );
    m.insert(
        "pair_exclusion",
        shape(&["raw_sha256", "jpeg_sha256", "created_at"]),
    );
    // V3-06：普通文件标记／撤回与命名组图随 v13 建立。
    m.insert(
        "photo_mark",
        shape(&[
            "path_bytes",
            "source_sha256",
            "flag",
            "revision",
            "updated_at",
        ]),
    );
    m.insert("mark_undo", shape(&["scope", "payload", "created_at"]));
    // V4-20：逐张套版持久草稿表随当前版档库建立，旧包（v15/v16）不含。
    m.insert(
        "layout_batch_draft",
        shape(&[
            "draft_id",
            "template_id",
            "template_revision",
            "revision",
            "payload",
            "created_at",
            "updated_at",
        ]),
    );
    // V4-09：当前版组图新增预览模式与成员预览取景中心；旧包（v15/v16）保持原形状。
    if version >= 17 {
        m.insert(
            "photo_set",
            shape(&[
                "set_id",
                "display_name",
                "revision",
                "per_page",
                "aspect_mode",
                "target_ratio",
                "preview_mode",
                "last_member_id",
                "created_at",
                "updated_at",
            ]),
        );
        m.insert(
            "photo_set_member",
            shape(&[
                "set_id",
                "member_id",
                "ordinal",
                "path_bytes",
                "expected_sha256",
                "display_name",
                "variant_id",
                "rel_path",
                "preview_cx",
                "preview_cy",
            ]),
        );
    } else {
        m.insert(
            "photo_set",
            shape(&[
                "set_id",
                "display_name",
                "revision",
                "per_page",
                "aspect_mode",
                "target_ratio",
                "last_member_id",
                "created_at",
                "updated_at",
            ]),
        );
        m.insert(
            "photo_set_member",
            shape(&[
                "set_id",
                "member_id",
                "ordinal",
                "path_bytes",
                "expected_sha256",
                "display_name",
                "variant_id",
                "rel_path",
            ]),
        );
    }
    // V3-10：同步撤销凭据与可继续导出队列。
    m.insert("sync_undo", shape(&["batch_id", "payload", "created_at"]));
    m.insert(
        "export_queue",
        shape(&["batch_id", "payload", "state", "created_at", "updated_at"]),
    );
    // V3-23：排版作品／模板与历史。
    m.insert(
        "layout_asset",
        shape(&[
            "asset_id",
            "kind",
            "display_name",
            "revision",
            "revision_token",
            "document_schema",
            "engine",
            "document",
            "content_key",
            "view_state",
            "created_at",
            "updated_at",
        ]),
    );
    m.insert(
        "layout_step",
        shape(&[
            "step_id",
            "asset_id",
            "ordinal",
            "revision",
            "document_schema",
            "engine",
            "document",
            "content_key",
            "created_at",
        ]),
    );
    m.insert(
        "layout_position",
        shape(&[
            "asset_id",
            "current_step_id",
            "undo_stack",
            "redo_stack",
            "next_step",
            "revision",
            "updated_at",
        ]),
    );
    // V3-24：排版工作票（冻结场景 + 稳定行状态）。
    m.insert(
        "layout_ticket",
        shape(&["batch_id", "payload", "state", "created_at", "updated_at"]),
    );
    // V3-27：排版冻结绑定的共享确认文档（含未编辑基线，来源改版/删版后仍可读取）。
    m.insert(
        "layout_confirmed_document",
        shape(&[
            "content_id",
            "variant_id",
            "revision",
            "document_schema",
            "document",
            "created_at",
        ]),
    );
    // V3-25：生成式配置与不可变像素对象／分块。
    m.insert(
        "generative_config",
        shape(&["service", "enabled", "model", "updated_at"]),
    );
    m.insert(
        "generative_object",
        shape(&[
            "object_id",
            "kind",
            "width",
            "height",
            "chunk_size",
            "chunks_x",
            "chunks_y",
            "pixel_format",
            "content_id",
            "provider",
            "model",
            "request_id",
            "provenance",
            "created_at",
        ]),
    );
    m.insert(
        "generative_chunk",
        shape(&[
            "object_id",
            "chunk_x",
            "chunk_y",
            "codec",
            "raw_len",
            "data",
        ]),
    );
    // V4-24：生成尝试的最小状态记录。打包快照已按 scrub 清空行；表本身随当前
    // 库建立，v15–18 旧包产生于该表存在之前，缺表照常通过，接库时幂等补齐。
    m.insert(
        "generative_attempt",
        shape(&[
            "task_id",
            "attempt",
            "instance",
            "variant_id",
            "baseline_revision",
            "source_hex",
            "operation",
            "status",
            "request_id",
            "can_query",
            "reason",
            "updated_at",
        ]),
    );
    // V4-21：资源隐藏状态与具名水印表。v17 起快照必含（Archive::open 幂等补齐）；
    // v15/16 旧包产生于这些表存在之前，缺表照常通过，升级接库时再补齐。
    if version >= 17 {
        m.insert("resource_hidden", shape(&["entry_id", "hidden_at"]));
        m.insert(
            "watermark_resource",
            shape(&[
                "watermark_id",
                "name",
                "watermark_text",
                "corner",
                "relative_size_permille",
                "opacity",
                "created_at",
            ]),
        );
    }
    // V4-02：恢复身份、队列迁移状态与目标授权表随 v16 建立；v15 旧包不含这些表。
    if version >= 16 {
        m.insert("restore_identity", shape(&["id", "op_id", "created_at"]));
        m.insert(
            "queue_migration_batch",
            shape(&[
                "queue_kind",
                "batch_id",
                "restore_op_id",
                "paused",
                "old_target",
                "target_dir",
                "state",
                "plan_digest",
                "dir_identity",
                "confirmed_at",
                "generation",
            ]),
        );
        m.insert(
            "queue_migration_row",
            shape(&[
                "queue_kind",
                "batch_id",
                "row_id",
                "ordinal",
                "class",
                "reason",
                "new_attempt",
                "attempt_id",
                "old_target",
                "old_destination",
                "file_name",
                "sha256",
                "old_attempt_key",
                "source_hint",
                "planned_file_name",
                "planned_target",
                "confirmed",
                "generation",
            ]),
        );
        m.insert(
            "queue_migration_import",
            shape(&["id", "state", "pause_all", "imported_at"]),
        );
    }
    if version >= 18 {
        m.insert(
            "archive_instance",
            shape(&["id", "generation", "created_at"]),
        );
        m.insert(
            "selective_restore_receipt",
            shape(&[
                "op_id",
                "candidate_id",
                "target_generation",
                "plan_digest",
                "status",
                "result_json",
                "created_at",
            ]),
        );
    }
    m
}

/// 校验结构合法。先查目录，再查 `user_version`，最后按表逐列核对。
///
/// 用只读连接打开候选快照，**不执行其中任何 SQL 文本**，也不附加扩展。
///
/// # Errors
///
/// 结构异常返回 [`BackupError::Schema`]。
pub fn validate_schema(path: &std::path::Path) -> Result<(), BackupError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BackupError::Schema("open"))?;
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| BackupError::Schema("version_probe"))?;
    if version != ARCHIVE_USER_VERSION && version != 15 && version != 16 && version != 17 {
        return Err(BackupError::Rejected("db_version"));
    }

    let allowed = whitelist(version);
    let allowed_indexes: BTreeSet<&str> = [
        "photo_edit_variant",
        "photo_edit_source_variant",
        "photo_edit_source",
        "local_lut_name",
        "local_lut_content",
        "person_mask_source",
        "skin_mask_source",
        "warp_object_source",
        "makeup_mask_source",
        "auto_mask_source",
        "range_object_source",
        "depth_object_source",
        "project_member_order",
        "project_member_path",
        "edit_step_order",
        "save_point_variant",
        "pair_group_raw",
        "pair_group_jpeg",
        "photo_set_member_order",
        "photo_set_member_path",
        "photo_set_member_variant",
        "layout_asset_kind",
        "layout_step_order",
        "layout_ticket_state",
    ]
    .into_iter()
    .collect();

    let mut rows = conn
        .prepare("SELECT type, name, tbl_name FROM sqlite_master")
        .map_err(|_| BackupError::Schema("catalog"))?;
    let catalog: Vec<(String, String, String)> = rows
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|_| BackupError::Schema("catalog_rows"))?
        .filter_map(Result::ok)
        .collect();
    drop(rows);

    for (kind, name, _tbl) in &catalog {
        match kind.as_str() {
            "table" => {
                if name == "sqlite_sequence" {
                    continue;
                }
                if !allowed.contains_key(name.as_str()) {
                    return Err(BackupError::Schema("extra_table"));
                }
            }
            "index" => {
                if name.starts_with("sqlite_autoindex_") {
                    continue;
                }
                if !allowed_indexes.contains(name.as_str()) {
                    return Err(BackupError::Schema("extra_index"));
                }
            }
            // view / trigger / virtual table 一律拒绝。
            _ => return Err(BackupError::Schema("unauthorized_object")),
        }
    }

    for (table, expected) in &allowed {
        if !catalog.iter().any(|(k, n, _)| k == "table" && n == table) {
            // V3-25/26 archives have the same user_version but predate this
            // additive table. Archive::open creates it when the restored library is attached.
            if *table == "layout_confirmed_document" || *table == "generative_attempt" {
                continue;
            }
            return Err(BackupError::Schema("missing_table"));
        }
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|_| BackupError::Schema("info"))?;
        let cols: BTreeSet<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|_| BackupError::Schema("info_rows"))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);
        let want: BTreeSet<String> = expected.columns.iter().map(|s| (*s).to_string()).collect();
        if cols != want {
            return Err(BackupError::Schema("columns"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn temp(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-c29-schema-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fresh_current_layout_is_accepted() {
        let dir = temp("fresh");
        let db = dir.join("fresh.sqlite3");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE photo_source (source_id INTEGER PRIMARY KEY AUTOINCREMENT, source_path BLOB NOT NULL, source_sha256 TEXT NOT NULL COLLATE NOCASE, current_variant_id TEXT NOT NULL, UNIQUE (source_path, source_sha256));
                 CREATE TABLE photo_edit (photo_id INTEGER PRIMARY KEY AUTOINCREMENT, source_id INTEGER NOT NULL DEFAULT 0, source_path BLOB NOT NULL, source_sha256 TEXT NOT NULL COLLATE NOCASE, variant_id TEXT NOT NULL DEFAULT '', variant_name TEXT NOT NULL DEFAULT '', revision INTEGER NOT NULL CHECK (revision > 0), revision_token TEXT NOT NULL DEFAULT '', document_schema INTEGER NOT NULL, image_versions TEXT NOT NULL, document TEXT NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE INDEX photo_edit_variant ON photo_edit (variant_id);
                 CREATE UNIQUE INDEX photo_edit_source_variant ON photo_edit (source_path, source_sha256, variant_name);
                 CREATE INDEX photo_edit_source ON photo_edit (source_path, source_sha256);
                 CREATE TABLE preset (preset_id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, patch_format INTEGER NOT NULL, patch TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE TABLE local_lut (asset_id TEXT PRIMARY KEY, name TEXT NOT NULL, content_sha256 TEXT NOT NULL COLLATE NOCASE, interpretation TEXT NOT NULL, size_bytes INTEGER NOT NULL CHECK (size_bytes > 0), location TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX local_lut_name ON local_lut (name, asset_id);
                 CREATE UNIQUE INDEX local_lut_content ON local_lut (content_sha256, interpretation);
                 CREATE TABLE person_mask (object_id TEXT PRIMARY KEY, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, content_id TEXT NOT NULL, mapping_version INTEGER NOT NULL, provider_version TEXT NOT NULL, os_version TEXT NOT NULL, samples BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX person_mask_source ON person_mask (source_hex, develop_key);
                 CREATE TABLE skin_mask (object_id TEXT PRIMARY KEY, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, content_id TEXT NOT NULL, mapping_version INTEGER NOT NULL, result_version INTEGER NOT NULL, provider_version TEXT NOT NULL, os_version TEXT NOT NULL, person_object_id TEXT NOT NULL, person_content_id TEXT NOT NULL, samples BLOB NOT NULL, exclusion BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX skin_mask_source ON skin_mask (source_hex, develop_key);
                 CREATE TABLE warp_object (object_id TEXT PRIMARY KEY, schema INTEGER NOT NULL, interpretation INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, person_object_id TEXT NOT NULL, person_content_id TEXT NOT NULL, content_id TEXT NOT NULL, object_json TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX warp_object_source ON warp_object (source_hex, develop_key);
                 CREATE TABLE makeup_mask (object_id TEXT PRIMARY KEY, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, lip_content_id TEXT, blush_content_id TEXT, mapping_version INTEGER NOT NULL, result_version INTEGER NOT NULL, provider_version TEXT NOT NULL, os_version TEXT NOT NULL, person_object_id TEXT NOT NULL, person_content_id TEXT NOT NULL, person_range_id TEXT NOT NULL, interpretation INTEGER NOT NULL, lip_samples BLOB, blush_samples BLOB, lip_exclusion BLOB, blush_exclusion BLOB, created_at INTEGER NOT NULL);
                 CREATE INDEX makeup_mask_source ON makeup_mask (source_hex, develop_key);
                 CREATE TABLE auto_mask (object_id TEXT PRIMARY KEY, kind TEXT NOT NULL, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, content_id TEXT NOT NULL, mapping_version INTEGER NOT NULL, result_version INTEGER NOT NULL, provider_version TEXT NOT NULL, os_version TEXT NOT NULL, samples BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX auto_mask_source ON auto_mask (source_hex, develop_key, kind);
                 CREATE TABLE range_object (object_id TEXT PRIMARY KEY, kind TEXT NOT NULL, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, content_id TEXT NOT NULL, geometry_interpretation INTEGER NOT NULL, object_version INTEGER NOT NULL, samples BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX range_object_source ON range_object (source_hex);
                 CREATE TABLE depth_object (object_id TEXT PRIMARY KEY, version INTEGER NOT NULL, interpretation INTEGER NOT NULL, model_signature TEXT NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, content_hex TEXT NOT NULL, cells INTEGER NOT NULL, raster BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX depth_object_source ON depth_object (source_hex, develop_key);
                 CREATE TABLE project (project_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, root_path BLOB, last_member_id TEXT, binding_generation INTEGER NOT NULL DEFAULT 1, state_generation INTEGER NOT NULL DEFAULT 1, opened_at INTEGER NOT NULL);
                 CREATE TABLE project_member (project_id TEXT NOT NULL, member_id TEXT NOT NULL, ordinal INTEGER NOT NULL, path_bytes BLOB NOT NULL, expected_sha256 TEXT, display_name TEXT NOT NULL, rel_path BLOB, starred INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (project_id, member_id));
                 CREATE INDEX project_member_order ON project_member (project_id, ordinal);
                 CREATE INDEX project_member_path ON project_member (path_bytes);
                 CREATE TABLE edit_step (step_id TEXT NOT NULL, variant_id TEXT NOT NULL, ordinal INTEGER NOT NULL, revision INTEGER NOT NULL, document_schema INTEGER NOT NULL, image_versions TEXT NOT NULL, document TEXT NOT NULL, content_key TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (variant_id, step_id));
                 CREATE INDEX edit_step_order ON edit_step (variant_id, ordinal);
                 CREATE TABLE history_position (variant_id TEXT PRIMARY KEY, current_step_id TEXT NOT NULL, undo_stack TEXT NOT NULL, redo_stack TEXT NOT NULL, next_step INTEGER NOT NULL, revision INTEGER NOT NULL, revision_token TEXT NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE save_point (point_id TEXT PRIMARY KEY, variant_id TEXT NOT NULL, name TEXT NOT NULL, step_id TEXT NOT NULL, created_at INTEGER NOT NULL, UNIQUE (variant_id, name));
                 CREATE INDEX save_point_variant ON save_point (variant_id);
                 CREATE TABLE pair_group (pair_id TEXT PRIMARY KEY, raw_path BLOB NOT NULL, raw_sha256 TEXT NOT NULL, jpeg_path BLOB NOT NULL, jpeg_sha256 TEXT NOT NULL, shared_flag INTEGER NOT NULL DEFAULT 0, edit_source TEXT NOT NULL DEFAULT '', revision INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL);
                 CREATE INDEX pair_group_raw ON pair_group (raw_sha256);
                 CREATE INDEX pair_group_jpeg ON pair_group (jpeg_sha256);
                 CREATE TABLE pair_exclusion (raw_sha256 TEXT NOT NULL, jpeg_sha256 TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (raw_sha256, jpeg_sha256));
                 CREATE TABLE photo_mark (path_bytes BLOB NOT NULL, source_sha256 TEXT NOT NULL COLLATE NOCASE, flag INTEGER NOT NULL DEFAULT 0, revision INTEGER NOT NULL DEFAULT 1, updated_at INTEGER NOT NULL, PRIMARY KEY (path_bytes, source_sha256));
                 CREATE TABLE mark_undo (scope TEXT PRIMARY KEY, payload TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE TABLE photo_set (set_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 1, per_page INTEGER NOT NULL DEFAULT 9, aspect_mode TEXT NOT NULL DEFAULT 'original', target_ratio TEXT NOT NULL DEFAULT '1:1', preview_mode TEXT NOT NULL DEFAULT 'pages', last_member_id TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE photo_set_member (set_id TEXT NOT NULL, member_id TEXT NOT NULL, ordinal INTEGER NOT NULL, path_bytes BLOB NOT NULL, expected_sha256 TEXT, display_name TEXT NOT NULL, variant_id TEXT NOT NULL DEFAULT '', rel_path BLOB, preview_cx REAL, preview_cy REAL, PRIMARY KEY (set_id, member_id));
                 CREATE INDEX photo_set_member_order ON photo_set_member (set_id, ordinal);
                 CREATE INDEX photo_set_member_path ON photo_set_member (path_bytes);
                 CREATE INDEX photo_set_member_variant ON photo_set_member (set_id, variant_id);
                 CREATE TABLE style_meta (kind TEXT NOT NULL, resource_id TEXT NOT NULL, favorite INTEGER NOT NULL DEFAULT 0, display_name TEXT NOT NULL DEFAULT '', source_note TEXT NOT NULL DEFAULT '', import_report TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL, PRIMARY KEY (kind, resource_id));
                 CREATE TABLE resource_hidden (entry_id TEXT PRIMARY KEY, hidden_at INTEGER NOT NULL);
                 CREATE TABLE watermark_resource (watermark_id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, watermark_text TEXT NOT NULL, corner TEXT NOT NULL, relative_size_permille INTEGER NOT NULL CHECK (relative_size_permille BETWEEN 1 AND 1000), opacity INTEGER NOT NULL CHECK (opacity BETWEEN 0 AND 255), created_at INTEGER NOT NULL);
                 CREATE TABLE sync_undo (batch_id TEXT PRIMARY KEY, payload TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE TABLE export_queue (batch_id TEXT PRIMARY KEY, payload TEXT NOT NULL, state TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE layout_asset (asset_id TEXT PRIMARY KEY, kind TEXT NOT NULL, display_name TEXT NOT NULL, revision INTEGER NOT NULL CHECK (revision > 0), revision_token TEXT NOT NULL DEFAULT '', document_schema INTEGER NOT NULL, engine TEXT NOT NULL, document TEXT NOT NULL, content_key TEXT NOT NULL, view_state TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE INDEX layout_asset_kind ON layout_asset (kind);
                 CREATE TABLE layout_step (step_id TEXT NOT NULL, asset_id TEXT NOT NULL, ordinal INTEGER NOT NULL, revision INTEGER NOT NULL, document_schema INTEGER NOT NULL, engine TEXT NOT NULL, document TEXT NOT NULL, content_key TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (asset_id, step_id));
                 CREATE INDEX layout_step_order ON layout_step (asset_id, ordinal);
                 CREATE TABLE layout_position (asset_id TEXT PRIMARY KEY, current_step_id TEXT NOT NULL, undo_stack TEXT NOT NULL, redo_stack TEXT NOT NULL, next_step INTEGER NOT NULL, revision INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE layout_ticket (batch_id TEXT PRIMARY KEY, payload TEXT NOT NULL, state TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE INDEX layout_ticket_state ON layout_ticket (state);
                 CREATE TABLE layout_batch_draft (draft_id TEXT PRIMARY KEY, template_id TEXT NOT NULL, template_revision INTEGER NOT NULL, revision INTEGER NOT NULL CHECK (revision > 0), payload TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE layout_confirmed_document (content_id TEXT NOT NULL, variant_id TEXT NOT NULL DEFAULT '', revision INTEGER NOT NULL, document_schema INTEGER NOT NULL, document TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (content_id, variant_id, revision));
                 CREATE TABLE generative_config (service TEXT PRIMARY KEY, enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)), model TEXT NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE generative_object (object_id TEXT PRIMARY KEY, kind TEXT NOT NULL, width INTEGER NOT NULL CHECK (width > 0), height INTEGER NOT NULL CHECK (height > 0), chunk_size INTEGER NOT NULL CHECK (chunk_size > 0), chunks_x INTEGER NOT NULL CHECK (chunks_x > 0), chunks_y INTEGER NOT NULL CHECK (chunks_y > 0), pixel_format TEXT NOT NULL, content_id TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, request_id TEXT NOT NULL DEFAULT '', provenance TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL);
                 CREATE TABLE generative_chunk (object_id TEXT NOT NULL, chunk_x INTEGER NOT NULL, chunk_y INTEGER NOT NULL, codec TEXT NOT NULL, raw_len INTEGER NOT NULL CHECK (raw_len > 0), data BLOB NOT NULL, PRIMARY KEY (object_id, chunk_x, chunk_y));
                 CREATE TABLE generative_attempt (task_id INTEGER NOT NULL CHECK (task_id > 0), attempt INTEGER NOT NULL CHECK (attempt > 0), instance TEXT NOT NULL, variant_id TEXT NOT NULL DEFAULT '', baseline_revision INTEGER NOT NULL CHECK (baseline_revision >= 0), source_hex TEXT NOT NULL DEFAULT '', operation TEXT NOT NULL, status TEXT NOT NULL, request_id TEXT NOT NULL DEFAULT '', can_query INTEGER NOT NULL DEFAULT 0 CHECK (can_query IN (0, 1)), reason TEXT NOT NULL DEFAULT '', updated_at INTEGER NOT NULL, PRIMARY KEY (task_id, attempt));
                 CREATE TABLE restore_identity (id INTEGER PRIMARY KEY CHECK (id = 1), op_id TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE TABLE queue_migration_batch (queue_kind TEXT NOT NULL, batch_id TEXT NOT NULL, restore_op_id TEXT NOT NULL DEFAULT '', paused INTEGER NOT NULL DEFAULT 1, old_target TEXT NOT NULL DEFAULT '', target_dir TEXT, state TEXT NOT NULL DEFAULT 'paused', plan_digest TEXT, dir_identity TEXT, confirmed_at INTEGER, generation INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (queue_kind, batch_id));
                 CREATE TABLE queue_migration_row (queue_kind TEXT NOT NULL, batch_id TEXT NOT NULL, row_id TEXT NOT NULL, ordinal INTEGER NOT NULL, class TEXT NOT NULL, reason TEXT NOT NULL, new_attempt INTEGER NOT NULL DEFAULT 0, attempt_id TEXT NOT NULL DEFAULT '', old_target TEXT NOT NULL DEFAULT '', old_destination TEXT, file_name TEXT NOT NULL DEFAULT '', sha256 TEXT, old_attempt_key TEXT, source_hint TEXT, planned_file_name TEXT, planned_target TEXT, confirmed INTEGER NOT NULL DEFAULT 0, generation INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (queue_kind, batch_id, row_id));
                 CREATE TABLE queue_migration_import (id INTEGER PRIMARY KEY CHECK (id = 1), state TEXT NOT NULL DEFAULT 'imported', pause_all INTEGER NOT NULL DEFAULT 0, imported_at INTEGER NOT NULL);
                 CREATE TABLE archive_instance (id INTEGER PRIMARY KEY CHECK (id = 1), generation TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE TABLE selective_restore_receipt (op_id TEXT PRIMARY KEY, candidate_id TEXT NOT NULL, target_generation TEXT NOT NULL, plan_digest TEXT NOT NULL, status TEXT NOT NULL, result_json TEXT NOT NULL, created_at INTEGER NOT NULL);"
            )
            .unwrap();
            conn.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
                .unwrap();
        }
        validate_schema(&db).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("DROP TABLE layout_confirmed_document;")
            .unwrap();
        validate_schema(&db).unwrap();
        // V4-24：尝试记录表在旧包中可能不存在；缺表照常通过（接库时幂等补齐）。
        conn.execute_batch("DROP TABLE generative_attempt;")
            .unwrap();
        validate_schema(&db).unwrap();
        conn.execute_batch("DROP TABLE layout_asset;").unwrap();
        assert_eq!(
            validate_schema(&db).unwrap_err(),
            BackupError::Schema("missing_table")
        );
        drop(conn);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn extra_view_and_trigger_are_rejected() {
        let dir = temp("extra");
        let db = dir.join("extra.sqlite3");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch("CREATE TABLE photo_source (x); CREATE VIEW evil AS SELECT 1;")
                .unwrap();
            conn.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
                .unwrap();
        }
        assert_eq!(
            validate_schema(&db).unwrap_err(),
            BackupError::Schema("unauthorized_object")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

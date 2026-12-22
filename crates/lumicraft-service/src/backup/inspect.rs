//! C29 · 候选档库的内容预检（R05／R06）。
//!
//! 只核对**存档自身可静态判定**的部分：先取 `LENGTH()`、版本与尺寸元数据，对所有可变长
//! 字段和宽高乘积执行产品上限，再取文本／BLOB；然后核正向关系（当前方案属于同一原片、
//! 上次成员属于同项目、对象内实际存在的类型化引用可解析）。保留合法历史原文、无编辑
//! 成员与无当前入边的对象。需要真实源类型／尺寸的判据留到激活，不从文件名推断。
//!
//! 这里不调用会先物化整段 BLOB 的正式读取器，避免坏包在预检阶段先耗尽内存。

use rusqlite::{Connection, OpenFlags, params};

use lumicraft_core::ImageVersions;

use super::BackupError;

/// 单个文本字段上限：文档、版本标记。留足历史文档余量，远超产品可写大小。
const MAX_TEXT: u64 = 8 * 1024 * 1024;
/// 单个 BLOB 上限：确认对象样点／栅格。与产品可写合法上限（2M 样点 ×8 或 518²×3）同量级并留余量。
const MAX_BLOB: u64 = 16 * 1024 * 1024;
/// 栅格边长乘积上限：覆盖所有确认代理网格（长边 ≤1024），留一倍余量。
const MAX_CELLS: u64 = 2 * 1024 * 1024;

/// 预检摘要：给界面展示与一次性票绑定。不含任何用户路径或文档正文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub project_count: u64,
    pub variant_count: u64,
    pub source_count: u64,
}

/// 对私有暂存的快照做静态预检。结构白名单应由调用方先跑过（[`super::schema`]）。
///
/// # Errors
///
/// 字段超限或断链返回 [`BackupError`]；SQLite 读取故障按损坏处理。
pub fn inspect(path: &std::path::Path) -> Result<Inspection, BackupError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BackupError::Rejected("inspect_open"))?;
    check_budgets(&conn)?;
    check_version_combinations(&conn)?;
    check_generative(&conn)?;
    check_relations(&conn)
}

/// V3-25：生成对象与分块的静态一致性（块不悬空、在网格内且载荷不超单块上限）。
fn check_generative(conn: &Connection) -> Result<(), BackupError> {
    const MAX_CHUNK_RAW: i64 = 256 * 256 * 16;
    let bad_objects: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM generative_object
              WHERE width <= 0 OR height <= 0 OR width > 65536 OR height > 65536
                 OR width * height > 64000000
                 OR chunk_size <> 256
                 OR chunks_x <> (width + chunk_size - 1) / chunk_size
                 OR chunks_y <> (height + chunk_size - 1) / chunk_size",
            [],
            |row| row.get(0),
        )
        .map_err(|_| BackupError::Rejected("generative_probe"))?;
    if bad_objects > 0 {
        return Err(BackupError::Rejected("generative_geometry"));
    }
    let orphan_chunks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM generative_chunk c
              WHERE NOT EXISTS (
                  SELECT 1 FROM generative_object o WHERE o.object_id = c.object_id)",
            [],
            |row| row.get(0),
        )
        .map_err(|_| BackupError::Rejected("generative_probe"))?;
    if orphan_chunks > 0 {
        return Err(BackupError::BrokenRef("generative_chunk"));
    }
    let bad_chunks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM generative_chunk c
               LEFT JOIN generative_object o ON o.object_id = c.object_id
              WHERE c.codec <> 'zlib'
                 OR c.raw_len <= 0 OR c.raw_len > ?1
                 OR c.chunk_x < 0 OR c.chunk_y < 0
                 OR o.object_id IS NULL
                 OR c.chunk_x >= o.chunks_x OR c.chunk_y >= o.chunks_y",
            params![MAX_CHUNK_RAW],
            |row| row.get(0),
        )
        .map_err(|_| BackupError::Rejected("generative_probe"))?;
    if bad_chunks > 0 {
        return Err(BackupError::Budget("generative_chunk"));
    }
    Ok(())
}

/// 物化前核对每行的可变长字段实长与尺寸乘积。用 `LENGTH()` 取字节数，不取正文。
fn check_budgets(conn: &Connection) -> Result<(), BackupError> {
    let text_fields = [
        ("photo_edit", "image_versions"),
        ("photo_edit", "document"),
        ("photo_edit", "revision_token"),
        ("preset", "patch"),
        ("local_lut", "location"),
        ("warp_object", "object_json"),
        ("generative_object", "provider"),
        ("generative_object", "model"),
        ("generative_object", "provenance"),
    ];
    for (table, column) in text_fields {
        let sql = format!("SELECT MAX(LENGTH({column})) FROM {table}");
        let max: Option<i64> = conn
            .query_row(&sql, [], |row| row.get(0))
            .map_err(|_| BackupError::Rejected("budget_probe"))?;
        if max.is_some_and(|n| n > i64::try_from(MAX_TEXT).unwrap_or(i64::MAX)) {
            return Err(BackupError::Budget("text"));
        }
    }
    let blob_fields = [
        ("person_mask", "samples"),
        ("skin_mask", "samples"),
        ("skin_mask", "exclusion"),
        ("makeup_mask", "lip_samples"),
        ("makeup_mask", "blush_samples"),
        ("auto_mask", "samples"),
        ("depth_object", "raster"),
        ("generative_chunk", "data"),
    ];
    for (table, column) in blob_fields {
        let sql = format!("SELECT MAX(LENGTH({column})) FROM {table}");
        let max: Option<i64> = conn
            .query_row(&sql, [], |row| row.get(0))
            .map_err(|_| BackupError::Rejected("budget_probe"))?;
        if max.is_some_and(|n| n > i64::try_from(MAX_BLOB).unwrap_or(i64::MAX)) {
            return Err(BackupError::Budget("blob"));
        }
    }
    // 尺寸乘积：对每个确认对象表，先核 width*height 与声明的 BLOB 实长是否相符，且都在上限内。
    let grids = [
        ("person_mask", "width", "height", "samples", 4_u64),
        ("skin_mask", "width", "height", "samples", 4_u64),
        ("auto_mask", "width", "height", "samples", 4_u64),
    ];
    for (table, w, h, blob, per_cell) in grids {
        let sql = format!("SELECT {w}, {h}, LENGTH({blob}) FROM {table}");
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|_| BackupError::Rejected("grid_probe"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|_| BackupError::Rejected("grid_rows"))?;
        for row in rows {
            let (w, h, blob_len) = row.map_err(|_| BackupError::Rejected("grid_row"))?;
            let (w, h, blob_len) = (
                u64::try_from(w).map_err(|_| BackupError::Budget("cells"))?,
                u64::try_from(h).map_err(|_| BackupError::Budget("cells"))?,
                u64::try_from(blob_len).map_err(|_| BackupError::Rejected("grid_length"))?,
            );
            let cells = w
                .checked_mul(h)
                .ok_or(BackupError::Budget("cells_overflow"))?;
            if cells == 0 || cells > MAX_CELLS {
                return Err(BackupError::Budget("cells"));
            }
            let expected = cells
                .checked_mul(per_cell)
                .ok_or(BackupError::Budget("cells_overflow"))?;
            if blob_len != expected {
                return Err(BackupError::Rejected("grid_length"));
            }
        }
    }
    Ok(())
}

/// 版本组合：复用 core 的静态 API 核版本组与 schema 配对，不解释文档正文几何。
fn check_version_combinations(conn: &Connection) -> Result<(), BackupError> {
    let mut stmt = conn
        .prepare("SELECT image_versions, document_schema FROM photo_edit")
        .map_err(|_| BackupError::Rejected("version_probe"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|_| BackupError::Rejected("version_rows"))?;
    for row in rows {
        let (versions_text, schema) = row.map_err(|_| BackupError::Rejected("version_row"))?;
        let versions: ImageVersions =
            serde_json::from_str(&versions_text).map_err(|_| BackupError::Rejected("versions"))?;
        if !versions.is_supported_group() {
            return Err(BackupError::Rejected("versions_group"));
        }
        let schema = u32::try_from(schema).map_err(|_| BackupError::Rejected("schema"))?;
        if !versions.accepts_document_schema(schema) {
            return Err(BackupError::Rejected("version_combination"));
        }
    }
    Ok(())
}

/// 正向关系：当前方案属于同一原片、上次成员属于同项目、对象内引用可解析。
/// 允许：无摘要／无编辑行的项目成员、替换后不再被当前文档引用的旧对象。
fn check_relations(conn: &Connection) -> Result<Inspection, BackupError> {
    let source_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM photo_source", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|_| BackupError::Rejected("count_source"))?;
    let variant_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM photo_edit", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|_| BackupError::Rejected("count_variant"))?;
    let project_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM project", [], |r| r.get::<_, i64>(0))
        .map_err(|_| BackupError::Rejected("count_project"))?;

    // photo_source.current_variant_id 必须指向同一 (source_path, source_sha256) 下的一条方案；
    // 空串是迁移前尚未物化的合法过渡值。
    let dangling_source: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM photo_source s
              WHERE s.current_variant_id <> ''
                AND NOT EXISTS (
                  SELECT 1 FROM photo_edit e
                   WHERE e.source_id = s.source_id
                     AND e.variant_id = s.current_variant_id)",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|_| BackupError::Rejected("relation_source"))?;
    if dangling_source > 0 {
        return Err(BackupError::BrokenRef("current_variant"));
    }

    // project.last_member_id 属于同一项目；空值合法。
    let dangling_member: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM project p
              WHERE p.last_member_id IS NOT NULL AND p.last_member_id <> ''
                AND NOT EXISTS (
                  SELECT 1 FROM project_member m
                   WHERE m.project_id = p.project_id
                     AND m.member_id = p.last_member_id)",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|_| BackupError::Rejected("relation_member"))?;
    if dangling_member > 0 {
        return Err(BackupError::BrokenRef("last_member"));
    }

    // 对象内确实存在的类型化引用必须能解析到同表对象；空的可选引用（如未上妆的唇色）合法。
    check_object_ref(conn, "skin_mask", "person_object_id", "person_mask")?;
    check_object_ref(conn, "makeup_mask", "person_object_id", "person_mask")?;
    check_object_ref(conn, "warp_object", "person_object_id", "person_mask")?;

    // 项目成员必须属于确有记录的项目（无编辑行允许，无项目行才是断链）。
    let orphan_member: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM project_member m
              WHERE NOT EXISTS (
                SELECT 1 FROM project p WHERE p.project_id = m.project_id)",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|_| BackupError::Rejected("relation_project"))?;
    if orphan_member > 0 {
        return Err(BackupError::BrokenRef("member_project"));
    }

    Ok(Inspection {
        project_count: u64::try_from(project_count).unwrap_or(u64::MAX),
        variant_count: u64::try_from(variant_count).unwrap_or(u64::MAX),
        source_count: u64::try_from(source_count).unwrap_or(u64::MAX),
    })
}

fn check_object_ref(
    conn: &Connection,
    table: &str,
    column: &str,
    target: &str,
) -> Result<(), BackupError> {
    let sql = format!(
        "SELECT COUNT(*) FROM {table} o
          WHERE o.{column} <> ''
            AND NOT EXISTS (SELECT 1 FROM {target} t WHERE t.object_id = o.{column})"
    );
    let dangling: i64 = conn
        .query_row(&sql, params![], |r| r.get(0))
        .map_err(|_| BackupError::Rejected("object_ref"))?;
    if dangling > 0 {
        return Err(BackupError::BrokenRef("object"));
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
        let dir = std::env::temp_dir().join(format!("lc-c29-inspect-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn minimal_db(dir: &std::path::Path) -> std::path::PathBuf {
        let db = dir.join("db.sqlite3");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE photo_source (source_id INTEGER PRIMARY KEY, source_path BLOB, source_sha256 TEXT, current_variant_id TEXT NOT NULL DEFAULT '');
             CREATE TABLE photo_edit (photo_id INTEGER PRIMARY KEY, source_id INTEGER, source_path BLOB, source_sha256 TEXT, variant_id TEXT, variant_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, image_versions TEXT, document TEXT, updated_at INTEGER);
             CREATE TABLE preset (preset_id INTEGER, name TEXT, patch_format INTEGER, patch TEXT, created_at INTEGER);
             CREATE TABLE local_lut (asset_id TEXT, name TEXT, content_sha256 TEXT, interpretation TEXT, size_bytes INTEGER, location TEXT, created_at INTEGER);
             CREATE TABLE warp_object (object_id TEXT, schema INTEGER, interpretation INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, person_object_id TEXT, person_content_id TEXT, content_id TEXT, object_json TEXT, created_at INTEGER);
             CREATE TABLE person_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, provider_version TEXT, os_version TEXT, samples BLOB, created_at INTEGER);
             CREATE TABLE skin_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, person_object_id TEXT, person_content_id TEXT, samples BLOB, exclusion BLOB, created_at INTEGER);
             CREATE TABLE makeup_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, lip_content_id TEXT, blush_content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, person_object_id TEXT, person_content_id TEXT, person_range_id TEXT, interpretation INTEGER, lip_samples BLOB, blush_samples BLOB, lip_exclusion BLOB, blush_exclusion BLOB, created_at INTEGER);
             CREATE TABLE auto_mask (object_id TEXT, kind TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, samples BLOB, created_at INTEGER);
             CREATE TABLE depth_object (object_id TEXT, version INTEGER, interpretation INTEGER, model_signature TEXT, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, content_hex TEXT, cells INTEGER, raster BLOB, created_at INTEGER);
             CREATE TABLE project (project_id TEXT, display_name TEXT, root_path BLOB, last_member_id TEXT, binding_generation INTEGER, state_generation INTEGER, opened_at INTEGER);
             CREATE TABLE project_member (project_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, rel_path BLOB, starred INTEGER);
             CREATE TABLE generative_config (service TEXT, enabled INTEGER, model TEXT, updated_at INTEGER);
             CREATE TABLE generative_object (object_id TEXT, kind TEXT, width INTEGER, height INTEGER, chunk_size INTEGER, chunks_x INTEGER, chunks_y INTEGER, pixel_format TEXT, content_id TEXT, provider TEXT, model TEXT, request_id TEXT, provenance TEXT, created_at INTEGER);
             CREATE TABLE generative_chunk (object_id TEXT, chunk_x INTEGER, chunk_y INTEGER, codec TEXT, raw_len INTEGER, data BLOB);",
        )
        .unwrap();
        db
    }

    #[test]
    fn empty_but_valid_db_passes() {
        let dir = temp("empty");
        let db = minimal_db(&dir);
        let result = inspect(&db).unwrap();
        assert_eq!(result.project_count, 0);
        assert_eq!(result.variant_count, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dangling_current_variant_and_last_member_are_rejected() {
        let dir = temp("ref");
        let db = minimal_db(&dir);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO photo_source (source_id, source_path, source_sha256, current_variant_id) VALUES (1, X'00', 'aa', 'missing')",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            inspect(&db).unwrap_err(),
            BackupError::BrokenRef("current_variant")
        );
        std::fs::remove_dir_all(dir).unwrap();

        let dir2 = temp("member");
        let db2 = minimal_db(&dir2);
        {
            let conn = Connection::open(&db2).unwrap();
            conn.execute(
                "INSERT INTO project (project_id, display_name, last_member_id, binding_generation, state_generation, opened_at) VALUES ('p', 'P', 'gone', 1, 1, 0)",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            inspect(&db2).unwrap_err(),
            BackupError::BrokenRef("last_member")
        );
        std::fs::remove_dir_all(dir2).unwrap();
    }

    #[test]
    fn generative_object_chunks_are_checked() {
        let dir = temp("gen");
        let db = minimal_db(&dir);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO generative_object (object_id, kind, width, height, chunk_size, chunks_x, chunks_y, pixel_format, content_id, provider, model, request_id, provenance, created_at)
                 VALUES ('o1', 'patch', 256, 256, 256, 1, 1, 'rgba_f32_linear_v1', 'c1', 'p', 'm', '', '', 0)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO generative_chunk (object_id, chunk_x, chunk_y, codec, raw_len, data)
                 VALUES ('o1', 0, 0, 'zlib', 16, X'00')",
                [],
            )
            .unwrap();
        }
        inspect(&db).unwrap();

        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO generative_chunk (object_id, chunk_x, chunk_y, codec, raw_len, data)
                 VALUES ('gone', 0, 0, 'zlib', 16, X'00')",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            inspect(&db).unwrap_err(),
            BackupError::BrokenRef("generative_chunk")
        );

        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM generative_chunk WHERE object_id = 'gone'", [])
                .unwrap();
            conn.execute(
                "UPDATE generative_chunk SET chunk_x = 1 WHERE object_id = 'o1'",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            inspect(&db).unwrap_err(),
            BackupError::Budget("generative_chunk")
        );

        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE generative_chunk SET chunk_x = 0 WHERE object_id = 'o1'",
                [],
            )
            .unwrap();
            conn.execute(
                "UPDATE generative_object SET chunk_size = 128 WHERE object_id = 'o1'",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            inspect(&db).unwrap_err(),
            BackupError::Rejected("generative_geometry")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn oversize_blob_is_rejected_before_materialization() {
        let dir = temp("budget");
        let db = minimal_db(&dir);
        {
            let conn = Connection::open(&db).unwrap();
            let big = vec![0_u8; usize::try_from(MAX_BLOB + 1).unwrap()];
            conn.execute(
                "INSERT INTO person_mask (object_id, schema, source_hex, develop_key, source_w, source_h, rect, width, height, content_id, mapping_version, provider_version, os_version, samples, created_at) VALUES ('o', 1, '', '', 1, 1, '', 1, 1, 'c', 1, '', '', ?1, 0)",
                params![big],
            )
            .unwrap();
        }
        assert_eq!(inspect(&db).unwrap_err(), BackupError::Budget("blob"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

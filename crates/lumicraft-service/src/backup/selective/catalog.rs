//! V4-22/任务 3 · 选择性恢复目录：列出已保存的照片方案与排版作品，支持按名称查找。
//!
//! 只读候选暂存快照的索引列，不物化文档正文、不解析像素；分页返回并限制单页大小，
//! 供代表性大列表稳定首屏。每条返回确切修订与修订令牌，预览与后续预检据此确认修订。

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension as _};

use crate::backup::BackupError;

/// 单页默认条数与上限。
pub const DEFAULT_PAGE_LIMIT: usize = 80;
/// 单页最大条数。
pub const MAX_PAGE_LIMIT: usize = 200;

/// 目录条目：照片已保存方案或排版作品已保存修订。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    /// 稳定条目键：`photo:<photo_id>` 或 `layout:<asset_id>`。
    pub item_id: String,
    /// `photo` / `layout`。
    pub item_kind: String,
    pub display_name: String,
    /// 照片的原片文件显示名；排版作品为空串。
    pub source_name: String,
    pub variant_id: String,
    /// 已保存修订号。
    pub revision: u64,
    /// 修订令牌：预览与后续步骤据此确认修订未变。
    pub revision_token: String,
    /// 最近保存时间（UTC 秒）。
    pub saved_at: i64,
    /// 照片的内容身份（原片字节摘要）；排版作品为空串。
    pub source_sha256: String,
}

/// 目录分页结果。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPage {
    pub candidate_id: String,
    pub kind: String,
    pub created_at: i64,
    pub photo_count: u64,
    pub work_count: u64,
    pub variant_count: u64,
    /// 全部可恢复条目数（照片方案 + 排版作品）。
    pub total_items: usize,
    /// 当前查找匹配的条目数。
    pub matched_items: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
    pub query: String,
    pub items: Vec<CatalogItem>,
}

/// 照片方案显示名：空名按是否有方案标识回退为「默认方案／未命名方案」。
#[must_use]
pub fn photo_display_name(variant_name: &str, variant_id: &str) -> String {
    let trimmed = variant_name.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if variant_id.trim().is_empty() {
        "默认方案".to_string()
    } else {
        "未命名方案".to_string()
    }
}

/// 原片显示名：取记录路径的最后一段；无文件名时用完整路径文本。
#[must_use]
pub fn source_display_name(source_path: &[u8]) -> String {
    let text = std::ffi::OsStr::from_bytes(source_path);
    Path::new(text)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| text.to_string_lossy().to_string())
}

/// 照片方案行（预览按 `photo_id` 定位时复用同一选取口径）。
pub(crate) struct PhotoRow {
    pub source_path: Vec<u8>,
    pub source_sha256: String,
    pub variant_id: String,
    pub variant_name: String,
    pub revision: u64,
    pub revision_token: String,
    pub document_schema: i64,
    pub image_versions: String,
    pub document: String,
    pub updated_at: i64,
}

/// 读取一条照片方案行（只读候选暂存快照）。
pub(crate) fn read_photo_row(
    conn: &Connection,
    photo_id: i64,
) -> Result<Option<PhotoRow>, BackupError> {
    conn.query_row(
        "SELECT source_path, source_sha256, variant_id, variant_name, revision, \
                revision_token, document_schema, image_versions, document, updated_at \
           FROM photo_edit WHERE photo_id = ?1",
        rusqlite::params![photo_id],
        |row| {
            Ok(PhotoRow {
                source_path: row.get(0)?,
                source_sha256: row.get(1)?,
                variant_id: row.get(2)?,
                variant_name: row.get(3)?,
                revision: u64::try_from(row.get::<_, i64>(4)?.max(0)).unwrap_or(0),
                revision_token: row.get(5)?,
                document_schema: row.get(6)?,
                image_versions: row.get(7)?,
                document: row.get(8)?,
                updated_at: row.get(9)?,
            })
        },
    )
    .optional()
    .map_err(|_| BackupError::Rejected("catalog_read"))
}

/// 列出目录条目并按名称查找（大小写不敏感子串）；返回（匹配总数, 当前页）。
///
/// 查询只读索引列，不读取文档正文；`query` 同时匹配展示名、原片名与方案标识。
///
/// # Errors
///
/// 候选快照不可读或索引列异常。
#[allow(
    clippy::too_many_lines,
    reason = "两段只读索引查询与查找分页集中展示目录口径"
)]
pub fn catalog(
    snapshot: &Path,
    query: &str,
    offset: usize,
    limit: usize,
) -> Result<(usize, Vec<CatalogItem>), BackupError> {
    let conn = Connection::open_with_flags(
        snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BackupError::Rejected("catalog_open"))?;

    let mut items = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT photo_id, source_path, source_sha256, variant_id, variant_name, \
                        revision, revision_token, updated_at \
                   FROM photo_edit ORDER BY updated_at DESC, photo_id DESC",
            )
            .map_err(|_| BackupError::Rejected("catalog_query"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            })
            .map_err(|_| BackupError::Rejected("catalog_query"))?;
        for row in rows {
            let (photo_id, source_path, sha, variant_id, variant_name, revision, token, saved) =
                row.map_err(|_| BackupError::Rejected("catalog_row"))?;
            items.push(CatalogItem {
                item_id: format!("photo:{photo_id}"),
                item_kind: "photo".to_string(),
                display_name: photo_display_name(&variant_name, &variant_id),
                source_name: source_display_name(&source_path),
                variant_id,
                revision: u64::try_from(revision.max(0)).unwrap_or(0),
                revision_token: token,
                saved_at: saved,
                source_sha256: sha,
            });
        }
    }
    {
        let mut stmt = conn
            .prepare(
                "SELECT asset_id, display_name, revision, revision_token, updated_at \
                   FROM layout_asset WHERE kind = 'work' \
                  ORDER BY updated_at DESC, asset_id",
            )
            .map_err(|_| BackupError::Rejected("catalog_query"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(|_| BackupError::Rejected("catalog_query"))?;
        for row in rows {
            let (asset_id, display_name, revision, token, saved) =
                row.map_err(|_| BackupError::Rejected("catalog_row"))?;
            items.push(CatalogItem {
                item_id: format!("layout:{asset_id}"),
                item_kind: "layout".to_string(),
                display_name: if display_name.trim().is_empty() {
                    "未命名作品".to_string()
                } else {
                    display_name
                },
                source_name: String::new(),
                variant_id: String::new(),
                revision: u64::try_from(revision.max(0)).unwrap_or(0),
                revision_token: token,
                saved_at: saved,
                source_sha256: String::new(),
            });
        }
    }

    let needle = query.trim().to_lowercase();
    if !needle.is_empty() {
        items.retain(|item| {
            item.display_name.to_lowercase().contains(&needle)
                || item.source_name.to_lowercase().contains(&needle)
                || item.variant_id.to_lowercase().contains(&needle)
        });
    }
    let matched = items.len();
    let limit = if limit == 0 {
        DEFAULT_PAGE_LIMIT
    } else {
        limit.min(MAX_PAGE_LIMIT)
    };
    let page = items
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect::<Vec<_>>();
    Ok((matched, page))
}

/// 候选内照片方案与排版作品总数（不查找、不分页）。
///
/// # Errors
///
/// 候选快照不可读。
pub fn count_items(snapshot: &Path) -> Result<usize, BackupError> {
    let conn = Connection::open_with_flags(
        snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BackupError::Rejected("catalog_open"))?;
    let photos: i64 = conn
        .query_row("SELECT COUNT(*) FROM photo_edit", [], |row| row.get(0))
        .map_err(|_| BackupError::Rejected("catalog_count"))?;
    let works: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM layout_asset WHERE kind = 'work'",
            [],
            |row| row.get(0),
        )
        .map_err(|_| BackupError::Rejected("catalog_count"))?;
    usize::try_from(photos.max(0).saturating_add(works.max(0))).map_or(Ok(usize::MAX), Ok)
}

/// 规范化分页参数：缺省/零取默认页长，超过上限截断。
#[must_use]
pub fn normalize_page(offset: usize, limit: usize) -> (usize, usize) {
    let limit = if limit == 0 {
        DEFAULT_PAGE_LIMIT
    } else {
        limit.min(MAX_PAGE_LIMIT)
    };
    (offset, limit)
}

/// 预览临时目录下使用的工作区路径（仅内部构造，不落盘到候选）。
#[must_use]
pub fn preview_workspace_path(base: &Path, id: &str) -> PathBuf {
    base.join(format!("preview-{id}")).join("workspace")
}

//! V4-22/任务 3 · 按需预览：用备份内选中修订生成小图，不触碰当前档库与会话。
//!
//! 照片方案：从候选暂存快照读取确切修订的文档与版本组，原片优先取目录包内的已核验
//! 原片载荷，其次按记录位置读取外部原片并核对摘要；两者都不可用时预览失败并给出原因，
//! 目录文字列表仍可用。排版作品：在候选暂存的隔离临时工作区打开只读副本渲染整幅，
//! 目录包内的原片载荷与 LUT 载荷按记录映射到临时工作区，渲染后即清理临时目录。

use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, OpenFlags, OptionalExtension as _};

use crate::archive::{Archive, LayoutAssetKind};
use crate::backup::bundle::package::{BundleManifest, PAYLOAD_DIR};
use crate::backup::selective::catalog::{photo_display_name, read_photo_row, source_display_name};
use crate::error::ServiceError;
use crate::{EditorService, RenderTarget, SourceBinding};

/// 预览请求：绑定候选与确切的条目修订。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectivePreviewReq {
    pub candidate_id: Option<String>,
    /// 目录条目键：`photo:<photo_id>` 或 `layout:<asset_id>`。
    pub item_id: String,
    pub expected_revision: Option<u64>,
    pub expected_revision_token: Option<String>,
    pub max_edge: Option<u32>,
}

/// 预览回执元数据（与实际 PNG 字节同回）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectivePreviewMeta {
    pub item_id: String,
    pub item_kind: String,
    pub display_name: String,
    pub source_name: String,
    pub revision: u64,
    pub revision_token: String,
    pub saved_at: i64,
    /// `backup_payload` / `external_source` / `layout_render`。
    pub preview_source: String,
    pub output_width: u32,
    pub output_height: u32,
}

/// 预览所需的候选常量快照（锁外渲染用）。
#[derive(Debug, Clone)]
pub struct PreviewCandidate {
    pub candidate_id: String,
    pub staged_snapshot: PathBuf,
    pub staging_dir: PathBuf,
    pub bundle_root: Option<PathBuf>,
    pub manifest: Option<BundleManifest>,
    pub payload_present: std::collections::BTreeSet<String>,
}

struct TempPreviewDir(PathBuf);

impl Drop for TempPreviewDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 渲染一条目录条目的按需预览；失败不影响候选与目录。
///
/// # Errors
///
/// 条目不存在、修订已变化（过期）、预览资源缺失或渲染失败、预算不足。
pub fn render_preview(
    service: &EditorService,
    candidate: &PreviewCandidate,
    req: &SelectivePreviewReq,
) -> Result<(SelectivePreviewMeta, Vec<u8>), ServiceError> {
    let edge = req.max_edge.unwrap_or(320).clamp(96, 1024);
    if let Some(photo_id) = req.item_id.strip_prefix("photo:") {
        let photo_id = photo_id
            .parse::<i64>()
            .map_err(|_| ServiceError::Fault("selective.preview_item"))?;
        render_photo(service, candidate, req, photo_id, edge)
    } else if let Some(asset_id) = req.item_id.strip_prefix("layout:") {
        render_layout(service, candidate, req, asset_id, edge)
    } else {
        Err(ServiceError::Fault("selective.preview_item"))
    }
}

fn check_revision(
    req: &SelectivePreviewReq,
    revision: u64,
    token: &str,
) -> Result<(), ServiceError> {
    if let Some(expected) = req.expected_revision
        && expected != revision
    {
        return Err(ServiceError::Stale("selective.preview_stale"));
    }
    if let Some(expected) = req.expected_revision_token.as_deref()
        && !expected.is_empty()
        && expected != token
    {
        return Err(ServiceError::Stale("selective.preview_stale"));
    }
    Ok(())
}

fn render_photo(
    service: &EditorService,
    candidate: &PreviewCandidate,
    req: &SelectivePreviewReq,
    photo_id: i64,
    edge: u32,
) -> Result<(SelectivePreviewMeta, Vec<u8>), ServiceError> {
    let conn = Connection::open_with_flags(
        &candidate.staged_snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?;
    let row = read_photo_row(&conn, photo_id)
        .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?
        .ok_or(ServiceError::Fault("selective.preview_missing"))?;
    drop(conn);
    check_revision(req, row.revision, &row.revision_token)?;

    let versions: lumicraft_core::ImageVersions = serde_json::from_str(&row.image_versions)
        .map_err(|_| ServiceError::Fault("selective.preview_invalid"))?;
    let schema = u32::try_from(row.document_schema)
        .map_err(|_| ServiceError::Fault("selective.preview_invalid"))?;
    if !versions.is_supported_group() || !versions.accepts_document_schema(schema) {
        return Err(ServiceError::Fault("selective.preview_invalid"));
    }
    let document: crate::EditDocument = serde_json::from_str(&row.document)
        .map_err(|_| ServiceError::Fault("selective.preview_invalid"))?;

    let (prepared, preview_source) =
        resolve_source(service, candidate, &row.source_sha256, &row.source_path)?;
    let mut session = prepared.session;
    if let Some(open) = Arc::get_mut(&mut session) {
        open.set_input_profile(document.input_profile);
    }
    let snapshot = lumicraft_io::snapshot_with_document(&session.source, &document, row.revision);
    snapshot
        .validate_params()
        .map_err(|_| ServiceError::Fault("selective.preview_invalid"))?;
    let target = RenderTarget::Fit {
        width: edge,
        height: edge,
    };
    let pixels = service
        .render_document_preview(&session, &document, row.revision, target, &[], None, None)
        .map_err(|error| match error {
            ServiceError::Budget(_) | ServiceError::BudgetOverLimit(_) => error,
            _ => ServiceError::Fault("selective.preview_unavailable"),
        })?;
    let png = lumicraft_io::encode_png(&pixels)
        .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?;
    let meta = SelectivePreviewMeta {
        item_id: req.item_id.clone(),
        item_kind: "photo".to_string(),
        display_name: photo_display_name(&row.variant_name, &row.variant_id),
        source_name: source_display_name(&row.source_path),
        revision: row.revision,
        revision_token: row.revision_token,
        saved_at: row.updated_at,
        preview_source: preview_source.to_string(),
        output_width: pixels.width,
        output_height: pixels.height,
    };
    Ok((meta, png))
}

/// 原片解析：优先目录包内已核验的原片载荷，其次记录位置的外部原片。
fn resolve_source(
    service: &EditorService,
    candidate: &PreviewCandidate,
    source_sha256: &str,
    source_path: &[u8],
) -> Result<(crate::PreparedSource, &'static str), ServiceError> {
    let expected = SourceBinding::new(
        PathBuf::from(std::ffi::OsStr::from_bytes(source_path)),
        source_sha256.to_string(),
    );
    if let (Some(root), Some(manifest)) = (&candidate.bundle_root, &candidate.manifest) {
        let prefix = format!("{PAYLOAD_DIR}/original-");
        for entry in &manifest.payload {
            if !entry.path.starts_with(&prefix)
                || !candidate.payload_present.contains(&entry.path)
                || !entry.sha256.eq_ignore_ascii_case(source_sha256)
            {
                continue;
            }
            let path = root.join(&entry.path);
            if let Ok(prepared) = service.prepare_source_expected(&path, Some(&expected)) {
                return Ok((prepared, "backup_payload"));
            }
        }
    }
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(source_path));
    match service.prepare_source_expected(&path, Some(&expected)) {
        Ok(prepared) => Ok((prepared, "external_source")),
        Err(_) => Err(ServiceError::Fault("selective.preview_source_missing")),
    }
}

fn render_layout(
    service: &EditorService,
    candidate: &PreviewCandidate,
    req: &SelectivePreviewReq,
    asset_id: &str,
    edge: u32,
) -> Result<(SelectivePreviewMeta, Vec<u8>), ServiceError> {
    let conn = Connection::open_with_flags(
        &candidate.staged_snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?;
    let row = conn
        .query_row(
            "SELECT display_name, revision, revision_token, updated_at \
               FROM layout_asset WHERE asset_id = ?1 AND kind = 'work'",
            rusqlite::params![asset_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    u64::try_from(row.get::<_, i64>(1)?.max(0)).unwrap_or(0),
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()
        .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?
        .ok_or(ServiceError::Fault("selective.preview_missing"))?;
    drop(conn);
    let (display_name, revision, revision_token, saved_at) = row;
    check_revision(req, revision, &revision_token)?;

    let temp = TempPreviewDir(
        candidate
            .staging_dir
            .join(format!("preview-{}", crate::backup::flow::new_id("p"))),
    );
    let ws = temp.0.join("workspace");
    std::fs::create_dir_all(&ws)
        .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?;
    let temp_db = ws.join(crate::archive::DB_FILE_NAME);
    std::fs::copy(&candidate.staged_snapshot, &temp_db)
        .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?;
    prepare_layout_workspace(candidate, &temp_db, &ws)?;

    let png = {
        let archive =
            Archive::open(&ws).map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?
            .ok_or(ServiceError::Fault("selective.preview_missing"))?;
        if record.kind != LayoutAssetKind::Work {
            return Err(ServiceError::Fault("selective.preview_missing"));
        }
        service
            .render_layout_document_png(&archive, &record.document, None, edge)
            .map_err(|error| match error {
                ServiceError::Budget(_) | ServiceError::BudgetOverLimit(_) => error,
                _ => ServiceError::Fault("selective.preview_unavailable"),
            })?
    };
    let (width, height) = png_dimensions(&png);
    let meta = SelectivePreviewMeta {
        item_id: req.item_id.clone(),
        item_kind: "layout".to_string(),
        display_name: if display_name.trim().is_empty() {
            "未命名作品".to_string()
        } else {
            display_name
        },
        source_name: String::new(),
        revision,
        revision_token,
        saved_at,
        preview_source: "layout_render".to_string(),
        output_width: width,
        output_height: height,
    };
    Ok((meta, png))
}

/// 为临时工作区准备可解析的依赖：包内原片载荷映射到记录来源位置，LUT 载荷按记录位置落位。
fn prepare_layout_workspace(
    candidate: &PreviewCandidate,
    temp_db: &Path,
    ws: &Path,
) -> Result<(), ServiceError> {
    let (Some(root), Some(manifest)) = (&candidate.bundle_root, &candidate.manifest) else {
        return Ok(());
    };
    if manifest.payload.is_empty() && candidate.payload_present.is_empty() {
        return Ok(());
    }
    let conn = Connection::open(temp_db)
        .map_err(|_| ServiceError::Fault("selective.preview_unavailable"))?;
    for entry in &manifest.payload {
        if !candidate.payload_present.contains(&entry.path) {
            continue;
        }
        let payload_path = root.join(&entry.path);
        if entry.path.starts_with("payload/original-") {
            let bytes = payload_path.as_os_str().as_bytes();
            for table in ["photo_source", "photo_edit"] {
                let sql = format!(
                    "UPDATE {table} SET source_path = ?1 WHERE source_sha256 = ?2 COLLATE NOCASE"
                );
                let _ = conn.execute(&sql, rusqlite::params![bytes, entry.sha256]);
            }
        }
    }
    // 本地 LUT：按 local_lut 记录的位置把匹配内容身份（或内容摘要）的载荷复制到临时工作区。
    if let Ok(mut stmt) = conn.prepare("SELECT location, content_sha256 FROM local_lut") {
        let rows: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        for (location, content_sha) in rows {
            let Some(rel) = safe_relative(&location) else {
                continue;
            };
            let Some(entry) = manifest.payload.iter().find(|entry| {
                candidate.payload_present.contains(&entry.path)
                    && entry.path.starts_with("payload/lut-")
                    && (entry.sha256.eq_ignore_ascii_case(&content_sha)
                        || entry
                            .path
                            .contains(&content_sha.chars().take(24).collect::<String>()))
            }) else {
                continue;
            };
            let dest = ws.join(&rel);
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::copy(root.join(&entry.path), &dest);
        }
    }
    drop(conn);
    Ok(())
}

fn safe_relative(text: &str) -> Option<PathBuf> {
    let path = Path::new(text);
    if text.is_empty() || path.is_absolute() {
        return None;
    }
    for component in path.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            _ => return None,
        }
    }
    Some(path.to_path_buf())
}

fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
    if bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        (width, height)
    } else {
        (0, 0)
    }
}

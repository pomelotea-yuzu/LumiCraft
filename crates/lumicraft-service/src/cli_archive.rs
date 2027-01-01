//! V4-23 · 档库只读查询与精确修订读取。
//!
//! 与 [`crate::archive::Archive`] 分开：只用 `SQLITE_OPEN_READ_ONLY` 读已提交数据，
//! 不取工作区独占锁，不建库、不迁移、不启动保存线程、不写发布日志。
//! SQLite 为读取 WAL 可能维护协调侧文件；档库业务记录与应用持久状态保持原样。

use std::fmt;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use sha2::Digest as _;

use crate::archive::{
    ARCHIVE_USER_VERSION, DB_FILE_NAME, FrozenRow, PresetRecord, preset_default_keys,
};
use crate::patch;

#[derive(Debug, Clone)]
pub enum ReadOnlyError {
    NotFound(String),
    UpgradeRequired { found: i32, expected: i32 },
    UnsupportedVersion(i32),
    MissingTable(&'static str),
    Invalid(String),
    Sql(String),
}

impl ReadOnlyError {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "archive.not_found",
            Self::UpgradeRequired { .. } => "archive.upgrade_required",
            Self::UnsupportedVersion(_) => "archive.unsupported_version",
            Self::MissingTable(_) => "archive.missing_table",
            Self::Invalid(_) => "archive.invalid_selection",
            Self::Sql(_) => "archive.unavailable",
        }
    }
}

impl fmt::Display for ReadOnlyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(path) => write!(f, "档库不存在: {path}"),
            Self::UpgradeRequired { found, expected } => write!(
                f,
                "档库结构 v{found} 需要先用桌面流程升级到 v{expected} 后再查询"
            ),
            Self::UnsupportedVersion(version) => {
                write!(f, "档库结构 v{version} 高于本构建支持的版本")
            }
            Self::MissingTable(table) => write!(f, "档库缺少必要的表: {table}"),
            Self::Invalid(message) => write!(f, "{message}"),
            Self::Sql(message) => write!(f, "档库读取失败: {message}"),
        }
    }
}

impl std::error::Error for ReadOnlyError {}

type EditRow = (i64, String, String, String, i64, i64, String, String);

/// 实例代号 + 数据库文件身份；整库替换或换代后变化。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveIdentity {
    pub generation: String,
    pub file_identity: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliPhotoRow {
    pub source_id: i64,
    pub file_name: String,
    /// 仅当原生路径能完整表示为 UTF-8 时给出，禁止从有损字符串重建源路径。
    pub source_path: Option<String>,
    pub path_utf8: bool,
    pub current_variant_id: String,
    pub revision: u64,
    pub revision_token: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliVersionRow {
    pub source_id: i64,
    pub variant_id: String,
    pub variant_name: String,
    pub revision: u64,
    pub revision_token: String,
    pub current: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliPresetRow {
    pub id: String,
    pub name: String,
    pub usable: bool,
    pub reason: Option<&'static str>,
}

/// 按选择器解析出的确切已提交修订（尚未冻结）。
#[derive(Debug, Clone)]
pub struct ResolvedSelector {
    pub selector: String,
    pub source_id: i64,
    /// 原生路径字节，不用有损显示字符串。
    pub source_path_bytes: Vec<u8>,
    pub source_sha256: String,
    pub variant_id: String,
    pub variant_name: String,
    pub revision: u64,
    pub revision_token: String,
    pub document: String,
    pub document_schema: i64,
    pub image_versions: String,
}

/// 冻结后的已提交行，带档库实例身份绑定。
#[derive(Debug, Clone)]
pub struct FrozenSelection {
    pub resolved: ResolvedSelector,
    pub frozen: FrozenRow,
    pub identity: ArchiveIdentity,
}

#[derive(Debug)]
pub struct ReadOnlyArchive {
    conn: Mutex<Connection>,
    db_path: PathBuf,
    identity: ArchiveIdentity,
}

impl ReadOnlyArchive {
    /// 只读打开指定工作区目录中的档库。
    ///
    /// # Errors
    ///
    /// 库不存在、结构需升级、缺表或无法只读查询。
    pub fn open(workspace_dir: &Path) -> Result<Self, ReadOnlyError> {
        let db_path = workspace_dir.join(DB_FILE_NAME);
        if !db_path.exists() {
            return Err(ReadOnlyError::NotFound(db_path.display().to_string()));
        }
        let conn = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        if version < ARCHIVE_USER_VERSION {
            return Err(ReadOnlyError::UpgradeRequired {
                found: version,
                expected: ARCHIVE_USER_VERSION,
            });
        }
        if version > ARCHIVE_USER_VERSION {
            return Err(ReadOnlyError::UnsupportedVersion(version));
        }
        for table in [
            "photo_source",
            "photo_edit",
            "preset",
            "style_meta",
            "archive_instance",
        ] {
            let found: Option<String> = conn
                .query_row(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
            if found.is_none() {
                return Err(ReadOnlyError::MissingTable(table));
            }
        }
        let identity = Self::identity_from(&conn, &db_path)?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path,
            identity,
        })
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>, ReadOnlyError> {
        self.conn
            .lock()
            .map_err(|_| ReadOnlyError::Sql("conn_lock".into()))
    }

    #[must_use]
    pub const fn identity(&self) -> &ArchiveIdentity {
        &self.identity
    }

    fn identity_from(conn: &Connection, db_path: &Path) -> Result<ArchiveIdentity, ReadOnlyError> {
        let generation: String = conn
            .query_row(
                "SELECT generation FROM archive_instance WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let canonical = db_path
            .canonicalize()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let meta = std::fs::metadata(&canonical).map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let file_identity = format!(
            "{}:{}:{}",
            canonical.to_string_lossy(),
            meta.len(),
            modified
        );
        Ok(ArchiveIdentity {
            generation,
            file_identity,
        })
    }

    /// 核对档库实例代号与数据库文件身份均未变化。
    ///
    /// # Errors
    ///
    /// 整库被替换、换代或文件身份变化时返回 [`ReadOnlyError::Invalid`]。
    pub fn ensure_identity(&self) -> Result<(), ReadOnlyError> {
        let fresh = Self::open(self.db_path.parent().unwrap_or(Path::new(".")))?;
        if fresh.identity != self.identity {
            return Err(ReadOnlyError::Invalid("archive.changed".into()));
        }
        Ok(())
    }

    /// 以原片 ID 稳定分页列出已提交照片及其当前修订。
    ///
    /// # Errors
    ///
    /// 只读查询失败。
    pub fn photos(
        &self,
        after: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CliPhotoRow>, ReadOnlyError> {
        let cursor = after.unwrap_or(0);
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT s.source_id, s.source_path, s.current_variant_id,
                        e.revision, e.revision_token, e.updated_at
                   FROM photo_source s
                   LEFT JOIN photo_edit e
                     ON e.source_id = s.source_id
                    AND e.variant_id = s.current_variant_id
                    AND e.source_sha256 = s.source_sha256
                  WHERE s.source_id > ?1
                  ORDER BY s.source_id ASC LIMIT ?2",
            )
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let rows = statement
            .query_map(
                params![cursor, i64::try_from(limit).unwrap_or(i64::MAX)],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Vec<u8>>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                    ))
                },
            )
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(id, bytes, variant, revision, token, updated)| {
                let path = std::ffi::OsStr::from_bytes(&bytes)
                    .to_string_lossy()
                    .to_string();
                let path_utf8 = std::str::from_utf8(&bytes).is_ok();
                CliPhotoRow {
                    source_id: id,
                    file_name: Path::new(std::ffi::OsStr::from_bytes(&bytes))
                        .file_name()
                        .map_or_else(|| path.clone(), |n| n.to_string_lossy().to_string()),
                    source_path: path_utf8.then_some(path),
                    path_utf8,
                    current_variant_id: variant,
                    revision: revision.and_then(|r| u64::try_from(r).ok()).unwrap_or(0),
                    revision_token: token.unwrap_or_default(),
                    updated_at: updated.unwrap_or(0),
                }
            })
            .collect())
    }

    /// 列出某原片的所有已提交版本及当前标记。
    ///
    /// # Errors
    ///
    /// 只读查询失败。
    pub fn versions(&self, source_id: i64) -> Result<Vec<CliVersionRow>, ReadOnlyError> {
        let conn = self.connection()?;
        let current: String = conn
            .query_row(
                "SELECT current_variant_id FROM photo_source WHERE source_id = ?1",
                [source_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?
            .unwrap_or_default();
        let mut statement = conn
            .prepare(
                "SELECT source_id, variant_id, variant_name, revision, revision_token, updated_at
                   FROM photo_edit WHERE source_id = ?1 ORDER BY photo_id ASC",
            )
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let rows = statement
            .query_map([source_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(
                |(id, variant_id, variant_name, revision, token, updated)| CliVersionRow {
                    source_id: id,
                    current: !current.is_empty() && variant_id == current,
                    variant_id,
                    variant_name,
                    revision: u64::try_from(revision).unwrap_or(u64::MAX),
                    revision_token: token,
                    updated_at: updated,
                },
            )
            .collect())
    }

    /// 列出可用与个人预设目录。
    ///
    /// # Errors
    ///
    /// 只读查询失败。
    pub fn presets(&self) -> Result<Vec<CliPresetRow>, ReadOnlyError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT preset_id, name, patch_format, patch FROM preset ORDER BY preset_id ASC",
            )
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(id, name, format, text)| {
                let usable = serde_json::from_str::<crate::AdjustmentPatch>(&text).is_ok()
                    && patch::is_supported_preset_version(format)
                    && patch::from_json(&text).is_ok();
                CliPresetRow {
                    id: id.to_string(),
                    name,
                    usable,
                    reason: (!usable).then_some("service.preset.corrupt"),
                }
            })
            .collect())
    }

    /// 读取一条预设及其默认选中项。
    ///
    /// # Errors
    ///
    /// 预设不存在、不可用或查询失败。
    pub fn load_preset(&self, id: &str) -> Result<PresetRecord, ReadOnlyError> {
        let preset_id: i64 = id
            .parse()
            .map_err(|_| ReadOnlyError::Invalid(format!("预设 ID 不合法: {id}")))?;
        let conn = self.connection()?;
        let row: Option<(String, i64, String)> = conn
            .query_row(
                "SELECT name, patch_format, patch FROM preset WHERE preset_id = ?1",
                [preset_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let Some((name, format, text)) = row else {
            return Err(ReadOnlyError::Invalid(format!("预设不存在: {id}")));
        };
        if !patch::is_supported_preset_version(format) {
            return Err(ReadOnlyError::Invalid(format!("预设版本不支持: {id}")));
        }
        let patch = patch::from_json(&text)
            .map_err(|_| ReadOnlyError::Invalid(format!("预设不可用: {id}")))?;
        if i64::from(patch.format_version) != format {
            return Err(ReadOnlyError::Invalid(format!("预设版本不符: {id}")));
        }
        let default_keys = preset_default_keys(&conn, id)
            .map_err(|_| ReadOnlyError::Invalid(format!("预设默认项不可读: {id}")))?;
        Ok(PresetRecord {
            id: id.to_string(),
            name,
            patch,
            default_keys,
        })
    }

    /// 解析 `source-id[:variant-id[:revision-token]]` 选择器，短读事务内取得确切修订。
    ///
    /// 省略版本 ID 时取 `photo_source.current_variant_id`；给令牌时要求精确匹配。
    ///
    /// # Errors
    ///
    /// 选择器语法错、档库变化、版本缺失或令牌不符。
    pub fn resolve_selector(&self, selector: &str) -> Result<ResolvedSelector, ReadOnlyError> {
        let parts: Vec<&str> = selector.split(':').collect();
        if parts.is_empty() || parts.len() > 3 || parts[0].is_empty() {
            return Err(ReadOnlyError::Invalid(format!(
                "已保存选择器不合法: {selector}"
            )));
        }
        let source_id: i64 = parts[0]
            .parse()
            .map_err(|_| ReadOnlyError::Invalid(format!("照片 ID 不合法: {selector}")))?;
        let mut conn = self.connection()?;
        let tx = conn
            .transaction()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let current_identity = Self::identity_from(&tx, &self.db_path)?;
        if current_identity != self.identity {
            return Err(ReadOnlyError::Invalid("archive.changed".into()));
        }
        let source: Option<(Vec<u8>, String, String)> = tx
            .query_row(
                "SELECT source_path, source_sha256, current_variant_id
                   FROM photo_source WHERE source_id = ?1",
                [source_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let Some((source_path_bytes, source_sha256, current_variant)) = source else {
            return Err(ReadOnlyError::Invalid(format!("照片不存在: {source_id}")));
        };
        let variant_id = parts
            .get(1)
            .copied()
            .filter(|s| !s.is_empty())
            .unwrap_or(&current_variant);
        if variant_id.is_empty() {
            return Err(ReadOnlyError::Invalid(format!(
                "照片 {source_id} 没有当前已保存版本"
            )));
        }
        let row: Option<EditRow> = tx
            .query_row(
                "SELECT photo_id, variant_id, variant_name, revision_token, revision,
                        document_schema, image_versions, document
                   FROM photo_edit
                  WHERE source_id = ?1 AND source_sha256 = ?2 AND variant_id = ?3
                  ORDER BY revision DESC LIMIT 1",
                params![source_id, &source_sha256, variant_id],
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
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let Some((
            _photo_id,
            variant_id,
            variant_name,
            revision_token,
            revision,
            schema,
            versions,
            document,
        )) = row
        else {
            return Err(ReadOnlyError::Invalid(format!(
                "版本不存在: {source_id}:{variant_id}"
            )));
        };
        if let Some(expected) = parts.get(2).copied().filter(|s| !s.is_empty())
            && expected != revision_token
        {
            return Err(ReadOnlyError::Invalid("variant.stale".into()));
        }
        // 只读事务结束即释放重资源，文档仅保留在当前解析结果中。
        drop(tx);
        Ok(ResolvedSelector {
            selector: selector.to_owned(),
            source_id,
            source_path_bytes,
            source_sha256,
            variant_id,
            variant_name,
            revision: u64::try_from(revision).unwrap_or(u64::MAX),
            revision_token,
            document,
            document_schema: schema,
            image_versions: versions,
        })
    }

    /// 执行前按已固定令牌重读确切文档与依赖描述，并核对档库实例身份。
    ///
    /// # Errors
    ///
    /// 档库换代或替换、令牌已变化或查询失败。
    pub fn freeze(
        &self,
        selections: &[ResolvedSelector],
    ) -> Result<Vec<FrozenSelection>, ReadOnlyError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let identity = Self::identity_from(&tx, &self.db_path)?;
        if identity != self.identity {
            return Err(ReadOnlyError::Invalid("archive.changed".into()));
        }
        let mut out = Vec::with_capacity(selections.len());
        for item in selections {
            let row: Option<EditRow> = tx
                .query_row(
                    "SELECT photo_id, variant_id, variant_name, revision_token, revision,
                            document_schema, image_versions, document
                       FROM photo_edit
                      WHERE source_id = ?1 AND source_sha256 = ?2 AND variant_id = ?3
                        AND revision_token = ?4",
                    params![
                        item.source_id,
                        &item.source_sha256,
                        &item.variant_id,
                        &item.revision_token
                    ],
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
                .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
            let Some((
                photo_id,
                variant_id,
                variant_name,
                token,
                revision,
                schema,
                versions,
                document,
            )) = row
            else {
                return Err(ReadOnlyError::Invalid(format!(
                    "variant.stale: {}",
                    item.selector
                )));
            };
            out.push(FrozenSelection {
                resolved: item.clone(),
                frozen: FrozenRow {
                    photo_id,
                    revision,
                    document_schema: schema,
                    image_versions: versions,
                    document,
                    variant_id,
                    variant_name,
                    revision_token: token,
                },
                identity: identity.clone(),
            });
        }
        drop(tx);
        Ok(out)
    }

    /// 只读绑定一条档库受管的 LUT 引用；失联、损坏或解释不符返回 `Ok(None)`。
    ///
    /// # Errors
    ///
    /// 档库查询失败。
    pub fn load_lut(
        &self,
        reference: &lumicraft_core::LocalLutRef,
    ) -> Result<Option<lumicraft_core::VerifiedLut>, ReadOnlyError> {
        let conn = self.connection()?;
        let row: Option<(i64, String)> = conn
            .query_row(
                "SELECT size_bytes, location FROM local_lut
                  WHERE content_sha256 = ?1 AND interpretation = ?2",
                params![reference.content_sha256, reference.interpretation],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| ReadOnlyError::Sql(e.to_string()))?;
        let Some((size_bytes, location)) = row else {
            return Ok(None);
        };
        let Some(data_root) = self.db_path.parent().and_then(Path::parent) else {
            return Ok(None);
        };
        let path = data_root.join(location);
        let Ok(bytes) = std::fs::read(&path) else {
            return Ok(None);
        };
        if i64::try_from(bytes.len()).unwrap_or(i64::MAX) != size_bytes {
            return Ok(None);
        }
        let digest = hex_digest(sha2::Sha256::digest(&bytes));
        if digest != reference.content_sha256 {
            return Ok(None);
        }
        let Ok(cube) = lumicraft_core::LutCube::from_canonical_bytes(&bytes) else {
            return Ok(None);
        };
        Ok(lumicraft_core::VerifiedLut::new(
            std::sync::Arc::new(cube),
            digest,
            reference.interpretation.clone(),
            None,
        )
        .ok())
    }

    #[must_use]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }
}

fn hex_digest(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

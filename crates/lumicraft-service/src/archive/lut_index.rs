//! C13 · 本机 LUT 索引（档库 v4）。
//!
//! 索引只存应用自己管理的规范对象位置与内容身份，不存用户来源路径，也不读表内容。
//! 引用以「规范内容 SHA-256 + 解释」为身份；同名异内容分成不同条目，重绑只在索引
//! 事务内把指针切到旧索引不能寻址的新管理位置，失败保留旧指针与不可用状态。

use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};

use lumicraft_core::{LOCAL_LUT_INTERPRETATION, LOCAL_LUT_SHA256_LEN};

use super::{Archive, ArchiveError, now_seconds};

/// 私有对象目录（相对应用数据根）。
pub const LUT_ASSET_DIR: &str = "local-luts";
/// 目录分页上限。
pub const LUT_INDEX_PAGE_SIZE: usize = 64;

/// 索引建表 SQL；只加表，不迁写已有方案行或当前方案指针。
pub(crate) const LUT_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS local_lut (
         asset_id TEXT PRIMARY KEY,
         name TEXT NOT NULL,
         content_sha256 TEXT NOT NULL COLLATE NOCASE,
         interpretation TEXT NOT NULL,
         size_bytes INTEGER NOT NULL CHECK (size_bytes > 0),
         location TEXT NOT NULL,
         created_at INTEGER NOT NULL
     );
     CREATE INDEX IF NOT EXISTS local_lut_name ON local_lut (name, asset_id);
     CREATE UNIQUE INDEX IF NOT EXISTS local_lut_content
         ON local_lut (content_sha256, interpretation);";

/// 一条索引记录。`location` 是相对应用数据根的应用管理位置，不含用户来源路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LutAsset {
    pub asset_id: String,
    pub name: String,
    pub content_sha256: String,
    pub interpretation: String,
    pub size_bytes: u64,
    /// 相对应用数据根的路径（`/` 分隔）；重绑会换成旧索引不可寻址的新位置。
    pub location: String,
}

impl LutAsset {
    /// 按规范摘要与解释建立一条记录；校验身份字段后才能入库。
    ///
    /// # Errors
    ///
    /// 身份不合法。
    pub fn new(
        asset_id: impl Into<String>,
        name: impl Into<String>,
        content_sha256: impl Into<String>,
        size_bytes: u64,
        location: impl Into<String>,
    ) -> Result<Self, LutIssue> {
        let record = Self {
            asset_id: asset_id.into(),
            name: name.into(),
            content_sha256: content_sha256.into(),
            interpretation: LOCAL_LUT_INTERPRETATION.to_string(),
            size_bytes,
            location: location.into(),
        };
        record.validate()?;
        Ok(record)
    }

    /// 摘要格式、名称与管理位置自检。
    ///
    /// # Errors
    ///
    /// 见 [`LutIssue`]。
    pub fn validate(&self) -> Result<(), LutIssue> {
        let valid_digest = self.content_sha256.len() == LOCAL_LUT_SHA256_LEN
            && self
                .content_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !valid_digest {
            return Err(LutIssue::InvalidDigest);
        }
        if self.interpretation != LOCAL_LUT_INTERPRETATION {
            return Err(LutIssue::UnsupportedInterpretation);
        }
        if self.asset_id.is_empty() || self.name.is_empty() || self.size_bytes == 0 {
            return Err(LutIssue::InvalidAsset);
        }
        let path = Path::new(&self.location);
        if path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::ParentDir | std::path::Component::RootDir
                )
            })
        {
            return Err(LutIssue::InvalidLocation);
        }
        Ok(())
    }

    /// 在应用数据根下解析实际对象路径（仅索引自己写入的相对位置）。
    #[must_use]
    pub fn absolute_location(&self, data_dir: &Path) -> PathBuf {
        data_dir.join(&self.location)
    }
}

/// 目录条目：只含元数据，不带表内容或来源路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LutListEntry {
    pub asset_id: String,
    pub name: String,
    /// 完整内容标识与解释：面板从列表进入试用时要按它们构造正式引用。
    pub digest: String,
    pub interpretation: String,
    /// 短内容标识：同名异表用来区分。
    pub short_digest: String,
    pub size_bytes: u64,
    pub available: bool,
}

/// 失联与导入诊断的稳定码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LutIssue {
    InvalidDigest,
    UnsupportedInterpretation,
    InvalidAsset,
    InvalidLocation,
    MissingObject,
    TamperedObject,
    DuplicateContent,
}

impl LutIssue {
    #[must_use]
    pub const fn stable_code(self) -> &'static str {
        match self {
            Self::InvalidDigest => "lut.invalid_digest",
            Self::UnsupportedInterpretation => "lut.unsupported_interpretation",
            Self::InvalidAsset => "lut.invalid_asset",
            Self::InvalidLocation => "lut.invalid_location",
            Self::MissingObject => "lut.missing_object",
            Self::TamperedObject => "lut.tampered_object",
            Self::DuplicateContent => "lut.duplicate_content",
        }
    }
}

/// 目录查询条件：筛选只查元数据，不取表。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LutQuery {
    pub name_contains: String,
    /// 从第几项开始；页大小固定为 [`LUT_INDEX_PAGE_SIZE`]。
    pub offset: usize,
}

impl Archive {
    /// 删除一条 LUT 索引（永久回收：仅在引用核对通过且已登记退休后调用）。
    ///
    /// # Errors
    ///
    /// SQL 失败时返回写入错误。
    pub fn delete_lut_asset(&self, asset_id: &str) -> Result<bool, ArchiveError> {
        let conn = self.connection()?;
        let changed = conn
            .execute(
                "DELETE FROM local_lut WHERE asset_id = ?1",
                params![asset_id],
            )
            .map_err(|_| ArchiveError::Write("lut_delete"))?;
        Ok(changed > 0)
    }

    /// 插入一条索引；同一内容与解释已有有效对象时复用旧条目，不重复建对象。
    ///
    /// # Errors
    ///
    /// 身份不合法、SQL 失败或重复条目与期望不符。
    pub fn insert_lut_asset(&self, asset: &LutAsset) -> Result<(), ArchiveError> {
        asset
            .validate()
            .map_err(|_| ArchiveError::Lut(LutIssue::InvalidAsset))?;
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("lut_insert_begin"))?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT asset_id FROM local_lut WHERE content_sha256 = ?1 AND interpretation = ?2",
                params![asset.content_sha256, asset.interpretation],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("lut_insert_probe"))?;
        if existing.is_some() {
            return Err(ArchiveError::Lut(LutIssue::DuplicateContent));
        }
        tx.execute(
            "INSERT INTO local_lut (asset_id, name, content_sha256, interpretation,
                                    size_bytes, location, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                asset.asset_id,
                asset.name,
                asset.content_sha256,
                asset.interpretation,
                i64::try_from(asset.size_bytes).unwrap_or(i64::MAX),
                asset.location,
                now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("lut_insert_row"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("lut_insert_commit"))
    }

    /// 按条目身份取一条记录。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn lut_asset(&self, asset_id: &str) -> Result<Option<LutAsset>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT asset_id, name, content_sha256, interpretation, size_bytes, location
               FROM local_lut WHERE asset_id = ?1",
            params![asset_id],
            |row| {
                Ok(LutAsset {
                    asset_id: row.get(0)?,
                    name: row.get(1)?,
                    content_sha256: row.get(2)?,
                    interpretation: row.get(3)?,
                    size_bytes: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    location: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(|_| ArchiveError::Write("lut_asset_query"))
    }

    /// 按规范内容与解释找条目：重绑与等价复用的唯一入口。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn lut_asset_by_content(
        &self,
        content_sha256: &str,
        interpretation: &str,
    ) -> Result<Option<LutAsset>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT asset_id, name, content_sha256, interpretation, size_bytes, location
               FROM local_lut WHERE content_sha256 = ?1 AND interpretation = ?2",
            params![content_sha256, interpretation],
            |row| {
                Ok(LutAsset {
                    asset_id: row.get(0)?,
                    name: row.get(1)?,
                    content_sha256: row.get(2)?,
                    interpretation: row.get(3)?,
                    size_bytes: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    location: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(|_| ArchiveError::Write("lut_content_query"))
    }

    /// 分页目录：按名称与稳定身份排序，只查元数据；`available` 由调用方按文件现状判定。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn list_lut_assets(&self, query: &LutQuery) -> Result<Vec<LutAsset>, ArchiveError> {
        let conn = self.connection()?;
        let pattern = format!("%{}%", query.name_contains);
        let limit = i64::try_from(LUT_INDEX_PAGE_SIZE).unwrap_or(64);
        let offset = i64::try_from(query.offset).unwrap_or(i64::MAX);
        let mut statement = conn
            .prepare(
                "SELECT asset_id, name, content_sha256, interpretation, size_bytes, location
                   FROM local_lut WHERE name LIKE ?1
                  ORDER BY name, asset_id LIMIT ?2 OFFSET ?3",
            )
            .map_err(|_| ArchiveError::Write("lut_list_prepare"))?;
        let rows = statement
            .query_map(params![pattern, limit, offset], |row| {
                Ok(LutAsset {
                    asset_id: row.get(0)?,
                    name: row.get(1)?,
                    content_sha256: row.get(2)?,
                    interpretation: row.get(3)?,
                    size_bytes: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    location: row.get(5)?,
                })
            })
            .map_err(|_| ArchiveError::Write("lut_list_query"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("lut_list_row"))
    }

    /// V4-13：全量 LUT 元数据（只读索引表，不打开对象文件），供统一目录在分页前
    /// 搜索、分类与收藏过滤；排序稳定为名称 + 身份。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn all_lut_assets(&self) -> Result<Vec<LutAsset>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT asset_id, name, content_sha256, interpretation, size_bytes, location
                   FROM local_lut ORDER BY name, asset_id",
            )
            .map_err(|_| ArchiveError::Write("lut_all_prepare"))?;
        let rows = statement
            .query_map([], |row| {
                Ok(LutAsset {
                    asset_id: row.get(0)?,
                    name: row.get(1)?,
                    content_sha256: row.get(2)?,
                    interpretation: row.get(3)?,
                    size_bytes: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    location: row.get(5)?,
                })
            })
            .map_err(|_| ArchiveError::Write("lut_all_query"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("lut_all_row"))
    }

    /// 重绑：只在同一索引事务里把指针切到新管理位置；内容与解释必须与原条目一致。
    /// 失败保留旧指针，不原地覆盖，也不失效旧准备。
    ///
    /// # Errors
    ///
    /// 条目不存在、身份不符或 SQL 失败。
    pub fn rebind_lut_asset(
        &self,
        asset_id: &str,
        expected_sha256: &str,
        new_location: &str,
        new_size: u64,
    ) -> Result<(), ArchiveError> {
        let candidate = Path::new(new_location);
        if candidate.is_absolute()
            || candidate.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::ParentDir | std::path::Component::RootDir
                )
            })
        {
            return Err(ArchiveError::Lut(LutIssue::InvalidLocation));
        }
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("lut_rebind_begin"))?;
        let current: Option<String> = tx
            .query_row(
                "SELECT content_sha256 FROM local_lut WHERE asset_id = ?1",
                params![asset_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("lut_rebind_probe"))?;
        match current {
            None => return Err(ArchiveError::Rejected),
            Some(sha) if sha != expected_sha256 => {
                return Err(ArchiveError::Lut(LutIssue::TamperedObject));
            }
            Some(_) => {}
        }
        let changed = tx
            .execute(
                "UPDATE local_lut SET location = ?2, size_bytes = ?3 WHERE asset_id = ?1",
                params![
                    asset_id,
                    new_location,
                    i64::try_from(new_size).unwrap_or(i64::MAX)
                ],
            )
            .map_err(|_| ArchiveError::Write("lut_rebind_update"))?;
        if changed != 1 {
            return Err(ArchiveError::Rejected);
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("lut_rebind_commit"))
    }
}

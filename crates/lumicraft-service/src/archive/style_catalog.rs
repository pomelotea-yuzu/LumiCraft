//! V3-09 · 风格目录元数据：预设与 LUT 的收藏、显示名、来源说明与导入报告。
//!
//! 用独立表按 `(kind, resource_id)` 关联既有的 `preset` / `local_lut` 条目，不改这两张
//! 现有表与其读写路径——旧条目无 meta 行时取合理缺省，旧构建忽略新表照常工作。
//! 新表 `CREATE TABLE IF NOT EXISTS` 幂等创建，不需要升档库版本。

use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError};

/// 幂等建表 SQL；同时供新库初始化与旧库打开时补齐。
pub(crate) const STYLE_META_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS style_meta (
         kind TEXT NOT NULL,
         resource_id TEXT NOT NULL,
         favorite INTEGER NOT NULL DEFAULT 0,
         display_name TEXT NOT NULL DEFAULT '',
         source_note TEXT NOT NULL DEFAULT '',
         import_report TEXT NOT NULL DEFAULT '',
         created_at INTEGER NOT NULL,
         PRIMARY KEY (kind, resource_id)
     );";

/// 资源类别，与 `preset` 数字 id / LUT `asset_id` 字符串配对。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleKind {
    Preset,
    Lut,
    /// V4-13：随应用附的自研风格（稳定内置身份）；收藏/显示名走同一元数据表。
    Builtin,
    /// V4-21：资源目录扩展类别（模板收藏、具名水印、标识、素材、字体引用）；
    /// 模板改名仍走模板元数据，这里只承载收藏与显示名覆盖。
    Template,
    Badge,
    Watermark,
    Material,
    Font,
}

impl StyleKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preset => "preset",
            Self::Lut => "lut",
            Self::Builtin => "builtin",
            Self::Template => "template",
            Self::Badge => "badge",
            Self::Watermark => "watermark",
            Self::Material => "material",
            Self::Font => "font",
        }
    }
}

/// 一条目录元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleMeta {
    pub kind: StyleKind,
    pub resource_id: String,
    pub favorite: bool,
    /// 用户改名后的显示名；空表示沿用资源原名。
    pub display_name: String,
    /// 来源说明（导入文件类型/文件名，不含完整路径）。
    pub source_note: String,
    /// 冻结的导入报告 JSON（逐项兼容性）。
    pub import_report: String,
}

fn kind_from_str(value: &str) -> StyleKind {
    match value {
        "lut" => StyleKind::Lut,
        "builtin" => StyleKind::Builtin,
        "template" => StyleKind::Template,
        "badge" => StyleKind::Badge,
        "watermark" => StyleKind::Watermark,
        "material" => StyleKind::Material,
        "font" => StyleKind::Font,
        _ => StyleKind::Preset,
    }
}

impl Archive {
    /// 读一条元数据；无行时返回合理缺省（非收藏、空显示名）。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn style_meta(
        &self,
        kind: StyleKind,
        resource_id: &str,
    ) -> Result<StyleMeta, ArchiveError> {
        let conn = self.connection()?;
        let row = conn
            .query_row(
                "SELECT favorite, display_name, source_note, import_report
                 FROM style_meta WHERE kind = ?1 AND resource_id = ?2",
                params![kind.as_str(), resource_id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("style_meta_read"))?;
        Ok(match row {
            Some((fav, name, note, report)) => StyleMeta {
                kind,
                resource_id: resource_id.to_string(),
                favorite: fav != 0,
                display_name: name,
                source_note: note,
                import_report: report,
            },
            None => StyleMeta {
                kind,
                resource_id: resource_id.to_string(),
                favorite: false,
                display_name: String::new(),
                source_note: String::new(),
                import_report: String::new(),
            },
        })
    }

    /// 写入或更新一条元数据（`UPSERT`，整行一次提交）。
    ///
    /// # Errors
    ///
    /// SQL 失败或字段非法。
    pub fn put_style_meta(&self, meta: &StyleMeta) -> Result<(), ArchiveError> {
        validate_display_name(&meta.display_name)?;
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("style_meta_begin"))?;
        tx.execute(
            "INSERT INTO style_meta (kind, resource_id, favorite, display_name, source_note, import_report, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(kind, resource_id) DO UPDATE SET
               favorite = excluded.favorite,
               display_name = excluded.display_name,
               source_note = excluded.source_note,
               import_report = excluded.import_report",
            params![
                meta.kind.as_str(),
                meta.resource_id,
                i64::from(meta.favorite),
                meta.display_name,
                meta.source_note,
                meta.import_report,
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("style_meta_put"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("style_meta_commit"))
    }

    /// 删除一条元数据（资源永久回收时连带清理收藏与显示名）。
    ///
    /// # Errors
    ///
    /// SQL 失败时返回写入错误。
    pub fn delete_style_meta(
        &self,
        kind: StyleKind,
        resource_id: &str,
    ) -> Result<bool, ArchiveError> {
        let conn = self.connection()?;
        let changed = conn
            .execute(
                "DELETE FROM style_meta WHERE kind = ?1 AND resource_id = ?2",
                params![kind.as_str(), resource_id],
            )
            .map_err(|_| ArchiveError::Write("style_meta_delete"))?;
        Ok(changed > 0)
    }

    /// 只改收藏位（不碰其它元数据）。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn set_style_favorite(
        &self,
        kind: StyleKind,
        resource_id: &str,
        favorite: bool,
    ) -> Result<(), ArchiveError> {
        let mut meta = self.style_meta(kind, resource_id)?;
        meta.favorite = favorite;
        self.put_style_meta(&meta)
    }

    /// 全部元数据行（供目录一次装载，避免逐条查询）。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn list_style_meta(&self) -> Result<Vec<StyleMeta>, ArchiveError> {
        let conn = self.connection()?;
        let mut stmt = conn
            .prepare(
                "SELECT kind, resource_id, favorite, display_name, source_note, import_report
                 FROM style_meta ORDER BY kind, resource_id",
            )
            .map_err(|_| ArchiveError::Write("style_meta_list"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(StyleMeta {
                    kind: kind_from_str(&r.get::<_, String>(0)?),
                    resource_id: r.get(1)?,
                    favorite: r.get::<_, i64>(2)? != 0,
                    display_name: r.get(3)?,
                    source_note: r.get(4)?,
                    import_report: r.get(5)?,
                })
            })
            .map_err(|_| ArchiveError::Write("style_meta_list_rows"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| ArchiveError::Write("style_meta_list_row"))?);
        }
        Ok(out)
    }
}

fn validate_display_name(name: &str) -> Result<(), ArchiveError> {
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(ArchiveError::PresetName);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::manual_assert_eq)]

    use super::*;

    #[test]
    fn display_name_validation() {
        assert!(validate_display_name("暖调").is_ok());
        assert!(validate_display_name("").is_ok());
        assert!(validate_display_name(&"x".repeat(65)).is_err());
        assert!(validate_display_name("a\nb").is_err());
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!(
            "lumicraft-style-catalog-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn meta_roundtrip_and_favorite_persist() {
        let dir = temp_dir("roundtrip");
        let archive = Archive::open(&dir).unwrap();
        let meta = StyleMeta {
            kind: StyleKind::Preset,
            resource_id: "1".to_string(),
            favorite: false,
            display_name: String::new(),
            source_note: "xmp:warm.xmp".to_string(),
            import_report: "[{\"compatibility\":\"direct\"}]".to_string(),
        };
        archive.put_style_meta(&meta).unwrap();
        // 缺省行与写入行都可区分。
        let missing = archive.style_meta(StyleKind::Lut, "nope").unwrap();
        assert!(!missing.favorite);
        assert_eq!(missing.display_name, "");
        archive
            .set_style_favorite(StyleKind::Preset, "1", true)
            .unwrap();
        let read = archive.style_meta(StyleKind::Preset, "1").unwrap();
        assert!(read.favorite);
        assert_eq!(read.source_note, "xmp:warm.xmp");
        assert_eq!(read.import_report, meta.import_report);
        drop(archive);
        // 重开仍保留（持久化到档库，随备份/迁移走）。
        let reopened = Archive::open(&dir).unwrap();
        assert!(
            reopened
                .style_meta(StyleKind::Preset, "1")
                .unwrap()
                .favorite
        );
        assert_eq!(reopened.list_style_meta().unwrap().len(), 1);
    }

    #[test]
    fn rename_only_changes_display_name() {
        let dir = temp_dir("rename");
        let archive = Archive::open(&dir).unwrap();
        let meta = StyleMeta {
            kind: StyleKind::Lut,
            resource_id: "asset-1".to_string(),
            favorite: false,
            display_name: String::new(),
            source_note: "cube:look.cube".to_string(),
            import_report: String::new(),
        };
        archive.put_style_meta(&meta).unwrap();
        let mut updated = archive.style_meta(StyleKind::Lut, "asset-1").unwrap();
        updated.display_name = "暖调".to_string();
        archive.put_style_meta(&updated).unwrap();
        let read = archive.style_meta(StyleKind::Lut, "asset-1").unwrap();
        assert_eq!(read.display_name, "暖调");
        assert_eq!(read.source_note, "cube:look.cube");
    }
}

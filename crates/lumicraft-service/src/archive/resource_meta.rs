//! V4-21/任务2 · 资源目录的隐藏状态与具名文字水印。
//!
//! 隐藏状态按**稳定目录条目**（`<category>:<resource_id>`，与 `resource_library` 投影
//! 同一 ID 口径）持久化：只影响目录投影，不触碰内容身份与使用方绑定，隐藏后可找回。
//! 具名水印是显式另存的文字与样式四元组（文本、角位、字号千分比、不透明度），
//! 内容身份由字段派生；导出表单按名称取回同一组值，不改导出既有成像路径。
//!
//! 两张表幂等 `CREATE TABLE IF NOT EXISTS`，旧档打开补齐，不需要升档库版本。

use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, now_seconds};

/// 幂等建表 SQL；同时供新库初始化、旧库打开补齐与迁移路径使用。
pub(crate) const RESOURCE_META_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS resource_hidden (
    entry_id TEXT PRIMARY KEY,
    hidden_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS watermark_resource (
    watermark_id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    watermark_text TEXT NOT NULL,
    corner TEXT NOT NULL,
    relative_size_permille INTEGER NOT NULL CHECK (relative_size_permille BETWEEN 1 AND 1000),
    opacity INTEGER NOT NULL CHECK (opacity BETWEEN 0 AND 255),
    created_at INTEGER NOT NULL
);";

/// 一条具名文字水印资源。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatermarkResource {
    pub watermark_id: String,
    pub name: String,
    pub watermark_text: String,
    /// 导出表单与 `WatermarkCorner` 共用的角位键（`topLeft` 等 camelCase）。
    pub corner: String,
    /// 字号占成片短边的千分比（1..=1000）。
    pub relative_size_permille: i64,
    /// 不透明度 0..=255。
    pub opacity: i64,
    pub created_at: i64,
}

impl WatermarkResource {
    /// 由文本与样式派生的稳定内容身份（分享与目录投影共用）。
    #[must_use]
    pub fn content_id(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for part in [
            self.watermark_text.as_str(),
            self.corner.as_str(),
            self.relative_size_permille.to_string().as_str(),
            self.opacity.to_string().as_str(),
        ] {
            hasher.update(part.as_bytes());
            hasher.update([0x1f]);
        }
        let digest = hasher.finalize();
        let mut out = String::with_capacity(16);
        for byte in &digest[..8] {
            use std::fmt::Write as _;
            let _ = out.write_fmt(format_args!("{byte:02x}"));
        }
        out
    }

    fn validate(&self) -> Result<(), ArchiveError> {
        normalized_name(&self.name).ok_or(ArchiveError::PresetName)?;
        let text = self.watermark_text.trim();
        if text.is_empty()
            || text.chars().count() > 120
            || text.chars().any(char::is_control)
            || self.watermark_text != text
        {
            return Err(ArchiveError::PresetName);
        }
        if !matches!(
            self.corner.as_str(),
            "topLeft" | "topRight" | "bottomLeft" | "bottomRight"
        ) {
            return Err(ArchiveError::Write("watermark_corner"));
        }
        if !(1..=1000).contains(&self.relative_size_permille) || !(0..=255).contains(&self.opacity)
        {
            return Err(ArchiveError::Write("watermark_range"));
        }
        Ok(())
    }
}

/// 名称去首尾空白；1–64 个字符且不含控制字符（与预设名同一口径）。
fn normalized_name(name: &str) -> Option<&str> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed)
}

/// 新具名水印的稳定 ID：`wm-` 前缀 + 时间纳秒，一次生成不复用。
fn new_watermark_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("wm-{nanos}")
}

impl Archive {
    // ---- 隐藏状态 ------------------------------------------------------------------

    /// 隐藏一条目录条目（按稳定 ID；重复隐藏幂等）。
    ///
    /// # Errors
    ///
    /// SQL 失败或条目 ID 非法。
    pub fn hide_resource(&self, entry_id: &str) -> Result<(), ArchiveError> {
        validate_entry_id(entry_id)?;
        let conn = self.connection()?;
        conn.execute(
            "INSERT INTO resource_hidden (entry_id, hidden_at) VALUES (?1, ?2)
             ON CONFLICT(entry_id) DO UPDATE SET hidden_at = excluded.hidden_at",
            params![entry_id, now_seconds()],
        )
        .map_err(|_| ArchiveError::Write("resource_hidden_put"))?;
        Ok(())
    }

    /// 找回一条隐藏条目；返回此前是否确实处于隐藏状态。
    ///
    /// # Errors
    ///
    /// SQL 失败或条目 ID 非法。
    pub fn restore_hidden_resource(&self, entry_id: &str) -> Result<bool, ArchiveError> {
        validate_entry_id(entry_id)?;
        let conn = self.connection()?;
        let changed = conn
            .execute(
                "DELETE FROM resource_hidden WHERE entry_id = ?1",
                params![entry_id],
            )
            .map_err(|_| ArchiveError::Write("resource_hidden_restore"))?;
        Ok(changed > 0)
    }

    /// 全部隐藏条目（稳定 ID 列表）。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn list_hidden_resources(&self) -> Result<Vec<String>, ArchiveError> {
        let conn = self.connection()?;
        let mut stmt = conn
            .prepare("SELECT entry_id FROM resource_hidden ORDER BY entry_id")
            .map_err(|_| ArchiveError::Write("resource_hidden_list"))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| ArchiveError::Write("resource_hidden_list_rows"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| ArchiveError::Write("resource_hidden_list_row"))?);
        }
        Ok(out)
    }

    /// 单条目是否处于隐藏状态。
    ///
    /// # Errors
    ///
    /// SQL 失败或条目 ID 非法。
    pub fn resource_is_hidden(&self, entry_id: &str) -> Result<bool, ArchiveError> {
        validate_entry_id(entry_id)?;
        let conn = self.connection()?;
        let row = conn
            .query_row(
                "SELECT 1 FROM resource_hidden WHERE entry_id = ?1",
                params![entry_id],
                |_| Ok(()),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("resource_hidden_get"))?;
        Ok(row.is_some())
    }

    // ---- 具名文字水印 ----------------------------------------------------------------

    /// 另存一份具名文字水印；精确同名已存在时拒绝（不覆盖旧项）。
    ///
    /// # Errors
    ///
    /// 名称或字段非法、重名或 SQL 失败。
    pub fn create_watermark_resource(
        &self,
        name: &str,
        watermark_text: &str,
        corner: &str,
        relative_size_permille: i64,
        opacity: i64,
    ) -> Result<WatermarkResource, ArchiveError> {
        let record = WatermarkResource {
            watermark_id: new_watermark_id(),
            name: normalized_name(name)
                .ok_or(ArchiveError::PresetName)?
                .to_string(),
            watermark_text: watermark_text.trim().to_string(),
            corner: corner.to_string(),
            relative_size_permille,
            opacity,
            created_at: now_seconds(),
        };
        record.validate()?;
        let conn = self.connection()?;
        conn.execute(
            "INSERT INTO watermark_resource
             (watermark_id, name, watermark_text, corner, relative_size_permille, opacity, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                record.watermark_id,
                record.name,
                record.watermark_text,
                record.corner,
                record.relative_size_permille,
                record.opacity,
                record.created_at,
            ],
        )
        .map_err(|err| {
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
                ArchiveError::PresetDuplicate
            } else {
                ArchiveError::Write("watermark_create")
            }
        })?;
        Ok(record)
    }

    /// 全部具名水印（按名称排序）。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn list_watermark_resources(&self) -> Result<Vec<WatermarkResource>, ArchiveError> {
        let conn = self.connection()?;
        let mut stmt = conn
            .prepare(
                "SELECT watermark_id, name, watermark_text, corner, relative_size_permille,
                        opacity, created_at
                 FROM watermark_resource ORDER BY name",
            )
            .map_err(|_| ArchiveError::Write("watermark_list"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(WatermarkResource {
                    watermark_id: r.get(0)?,
                    name: r.get(1)?,
                    watermark_text: r.get(2)?,
                    corner: r.get(3)?,
                    relative_size_permille: r.get(4)?,
                    opacity: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })
            .map_err(|_| ArchiveError::Write("watermark_list_rows"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| ArchiveError::Write("watermark_list_row"))?);
        }
        Ok(out)
    }

    /// 删除一条具名水印；返回此前是否存在。使用方（导出表单）按值取用，
    /// 删除不影响已经填进表单的内容。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn delete_watermark_resource(&self, watermark_id: &str) -> Result<bool, ArchiveError> {
        let conn = self.connection()?;
        let changed = conn
            .execute(
                "DELETE FROM watermark_resource WHERE watermark_id = ?1",
                params![watermark_id],
            )
            .map_err(|_| ArchiveError::Write("watermark_delete"))?;
        Ok(changed > 0)
    }
}

/// 稳定目录条目 ID：`<category>:<resource_id>`，两侧非空；字体族名允许内部
/// 空白（如 `PingFang SC`），只拒绝控制字符与首尾空白。
fn validate_entry_id(entry_id: &str) -> Result<(), ArchiveError> {
    let (category, resource_id) = entry_id
        .split_once(':')
        .ok_or(ArchiveError::Write("resource_entry_id"))?;
    if category.is_empty()
        || resource_id.is_empty()
        || entry_id.starts_with(':')
        || entry_id.ends_with(':')
        || entry_id.starts_with(' ')
        || entry_id.ends_with(' ')
        || entry_id.chars().any(char::is_control)
        // 资源 ID 自身不以空白开头或结尾（内部空白仅字体族名等合法标识允许）。
        || resource_id.starts_with(char::is_whitespace)
        || resource_id.ends_with(char::is_whitespace)
    {
        return Err(ArchiveError::Write("resource_entry_id"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::manual_assert_eq)]

    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!(
            "lumicraft-resource-meta-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn entry_id_validation() {
        assert!(validate_entry_id("preset:1").is_ok());
        assert!(validate_entry_id("lut:asset-9").is_ok());
        assert!(validate_entry_id("template:t-1").is_ok());
        assert!(validate_entry_id("no-colon").is_err());
        assert!(validate_entry_id(":id").is_err());
        assert!(validate_entry_id("preset:").is_err());
        assert!(validate_entry_id("preset: a b").is_err());
    }

    #[test]
    fn hide_and_restore_roundtrip() {
        let dir = temp_dir("hide");
        let archive = Archive::open(&dir).unwrap();
        assert!(!archive.resource_is_hidden("preset:1").unwrap());
        archive.hide_resource("preset:1").unwrap();
        archive.hide_resource("preset:1").unwrap();
        assert!(archive.resource_is_hidden("preset:1").unwrap());
        assert_eq!(
            archive.list_hidden_resources().unwrap(),
            vec!["preset:1".to_string()]
        );
        assert!(archive.restore_hidden_resource("preset:1").unwrap());
        assert!(
            !archive.restore_hidden_resource("preset:1").unwrap(),
            "重复找回返回 false"
        );
        assert_eq!(
            archive.list_hidden_resources().unwrap(),
            Vec::<String>::new()
        );
        drop(archive);
        let reopened = Archive::open(&dir).unwrap();
        assert!(!reopened.resource_is_hidden("preset:1").unwrap());
        reopened.hide_resource("lut:asset-9").unwrap();
        assert_eq!(
            reopened.list_hidden_resources().unwrap(),
            vec!["lut:asset-9".to_string()]
        );
    }

    #[test]
    fn hide_rejects_bad_entry_id() {
        let dir = temp_dir("bad-id");
        let archive = Archive::open(&dir).unwrap();
        assert!(archive.hide_resource("no-colon").is_err());
        assert!(archive.resource_is_hidden("preset: a b").is_err());
    }

    #[test]
    fn watermark_roundtrip_and_duplicate_name() {
        let dir = temp_dir("wm");
        let archive = Archive::open(&dir).unwrap();
        let created = archive
            .create_watermark_resource("署名", "© Studio", "bottomRight", 70, 178)
            .unwrap();
        assert_eq!(created.name, "署名");
        assert_eq!(created.corner, "bottomRight");
        assert!(created.watermark_id.starts_with("wm-"));
        let list = archive.list_watermark_resources().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0], created);
        // 精确同名拒绝，不覆盖旧项。
        assert!(matches!(
            archive.create_watermark_resource("署名", "other", "topLeft", 70, 178),
            Err(ArchiveError::PresetDuplicate)
        ));
        // 字段范围校验。
        assert!(
            archive
                .create_watermark_resource("范围外", "x", "bottomRight", 0, 178)
                .is_err()
        );
        assert!(
            archive
                .create_watermark_resource("范围外", "x", "bottomRight", 70, 256)
                .is_err()
        );
        assert!(
            archive
                .create_watermark_resource("非法角位", "x", "middle", 70, 178)
                .is_err()
        );
        assert!(
            archive
                .create_watermark_resource("", "x", "topLeft", 70, 178)
                .is_err()
        );
        // 内容身份由字段派生，字段同则同。
        let same = archive
            .create_watermark_resource("另一名", "© Studio", "bottomRight", 70, 178)
            .unwrap();
        assert_eq!(same.content_id(), created.content_id());
        let changed = archive
            .create_watermark_resource("再一名", "© Studio", "bottomLeft", 70, 178)
            .unwrap();
        assert_ne!(changed.content_id(), created.content_id());
        // 删除后列表为空；重复删除返回 false。
        assert!(
            archive
                .delete_watermark_resource(&created.watermark_id)
                .unwrap()
        );
        assert!(
            !archive
                .delete_watermark_resource(&created.watermark_id)
                .unwrap()
        );
        assert_eq!(archive.list_watermark_resources().unwrap().len(), 2);
        drop(archive);
        let reopened = Archive::open(&dir).unwrap();
        assert_eq!(reopened.list_watermark_resources().unwrap().len(), 2);
    }

    #[test]
    fn watermark_name_normalizes_strictly() {
        let dir = temp_dir("wm-name");
        let archive = Archive::open(&dir).unwrap();
        // 与预设同口径：名称去首尾空白后入库。
        let created = archive
            .create_watermark_resource(" 带空白 ", "x", "topLeft", 70, 178)
            .unwrap();
        assert_eq!(created.name, "带空白");
        // 控制字符与超长拒绝。
        assert!(
            archive
                .create_watermark_resource("含控制\u{7}字", "x", "topLeft", 70, 178)
                .is_err()
        );
        assert!(
            archive
                .create_watermark_resource(&"长".repeat(65), "x", "topLeft", 70, 178)
                .is_err()
        );
    }
}

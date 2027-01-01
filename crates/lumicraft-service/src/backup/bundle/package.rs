//! V3-26/2.1 · 版本化目录包与无覆盖发布。
//!
//! 目录包是一份可在 Finder 整体复制的普通目录：`manifest.json`（版本化清单）、
//! `snapshot.sqlite3`（一致快照）、`payload/`（库外素材与原片副本）、`preferences.json`。
//! 清单只记录包内的普通文件相对位置、长度与摘要，拒绝绝对路径、越界、链接与重复归一化
//! 位置；旧绝对路径只作为记录的定位提示，不参与落点。
//!
//! 发布在目的地**同卷独占暂存**：先写齐并逐项校验，再无覆盖原子发布整个目录。目标已存在、
//! 落在应用数据内部、空间不足或断盘都不产生可恢复目录包。

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

use super::BundleError;
use super::collect::{CollectionPlan, PayloadStatus};
use super::manifest::BundleInventory;
use super::preferences::MigratablePreferences;

/// 目录包格式版本。布局或字段变化时递增。
pub const BUNDLE_FORMAT_VERSION: u32 = 1;
/// 清单文件名。
pub const MANIFEST_FILE: &str = "manifest.json";
/// 快照文件名。
pub const SNAPSHOT_FILE: &str = "snapshot.sqlite3";
/// 偏好文件名。
pub const PREFERENCES_FILE: &str = "preferences.json";
/// 载荷根目录。
pub const PAYLOAD_DIR: &str = "payload";

/// 清单里的一条载荷记录：包内相对位置、字节长度与摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadEntry {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// 目录包清单。稳定序列化，恢复按版本分派。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleManifest {
    pub format: u32,
    pub created_at: i64,
    pub snapshot_digest: String,
    pub snapshot_bytes: u64,
    pub db_version: u32,
    /// 已随包携带的载荷（含摘要）。
    pub payload: Vec<PayloadEntry>,
    /// 声明为外部或缺件的依赖身份（不带载荷）。
    pub external: Vec<String>,
    /// 声明缺件的依赖身份。
    pub missing: Vec<String>,
    /// 是否携带偏好文件。
    pub has_preferences: bool,
    /// V4-21：偏好文件长度与摘要（发布内容、补回执与恢复预检核对）。
    pub preferences_bytes: u64,
    pub preferences_digest: String,
}

impl BundleManifest {
    /// 稳定序列化。字段顺序固定，列表按路径排序，摘要可复现。
    ///
    /// # Errors
    ///
    /// 序列化失败（当前定义下不会发生）。
    pub fn to_json(&self) -> Result<String, BundleError> {
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"format\":{},\"createdAt\":{},\"snapshotDigest\":\"{}\",\"snapshotBytes\":{},\"dbVersion\":{},\"payload\":[",
            self.format,
            self.created_at,
            escape_for_json(&self.snapshot_digest),
            self.snapshot_bytes,
            self.db_version
        );
        let mut payload = self.payload.clone();
        payload.sort_by(|a, b| a.path.cmp(&b.path));
        for (i, entry) in payload.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"path\":\"{}\",\"bytes\":{},\"sha256\":\"{}\"}}",
                escape_for_json(&entry.path),
                entry.bytes,
                escape_for_json(&entry.sha256)
            );
        }
        out.push_str("],\"external\":[");
        write_string_array(&mut out, &self.external);
        out.push_str("],\"missing\":[");
        write_string_array(&mut out, &self.missing);
        let _ = write!(
            out,
            "],\"hasPreferences\":{},\"preferencesBytes\":{},\"preferencesDigest\":\"{}\"}}",
            self.has_preferences,
            self.preferences_bytes,
            escape_for_json(&self.preferences_digest)
        );
        Ok(out)
    }

    /// 从清单 JSON 解析。格式版本不符或字段非法时拒绝，不用默认值伪装。
    ///
    /// # Errors
    ///
    /// JSON 非法、版本不受支持或字段类型错误。
    pub fn from_json(text: &str) -> Result<Self, BundleError> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|_| BundleError::Scan("manifest_json"))?;
        let format = value
            .get("format")
            .and_then(serde_json::Value::as_u64)
            .ok_or(BundleError::Scan("manifest_format"))?;
        if format != u64::from(BUNDLE_FORMAT_VERSION) {
            return Err(BundleError::Scan("manifest_version"));
        }
        let num = |key: &str| -> Result<u64, BundleError> {
            value
                .get(key)
                .and_then(serde_json::Value::as_u64)
                .ok_or(BundleError::Scan("manifest_number"))
        };
        let string = |key: &str| -> Result<String, BundleError> {
            value
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
                .ok_or(BundleError::Scan("manifest_string"))
        };
        let mut payload = Vec::new();
        if let Some(arr) = value.get("payload").and_then(serde_json::Value::as_array) {
            for item in arr {
                let path = item
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(BundleError::Scan("payload_path"))?;
                validate_payload_path(path)?;
                payload.push(PayloadEntry {
                    path: path.to_string(),
                    bytes: item
                        .get("bytes")
                        .and_then(serde_json::Value::as_u64)
                        .ok_or(BundleError::Scan("payload_bytes"))?,
                    sha256: item
                        .get("sha256")
                        .and_then(serde_json::Value::as_str)
                        .ok_or(BundleError::Scan("payload_sha"))?
                        .to_string(),
                });
            }
        }
        let mut seen = BTreeSet::new();
        for entry in &payload {
            if !seen.insert(entry.path.clone()) {
                return Err(BundleError::Scan("payload_duplicate"));
            }
        }
        Ok(Self {
            format: BUNDLE_FORMAT_VERSION,
            created_at: i64::try_from(num("createdAt")?).unwrap_or(i64::MAX),
            snapshot_digest: string("snapshotDigest")?,
            snapshot_bytes: num("snapshotBytes")?,
            db_version: u32::try_from(num("dbVersion")?)
                .map_err(|_| BundleError::Scan("manifest_number"))?,
            payload,
            external: string_array(value.get("external"))?,
            missing: string_array(value.get("missing"))?,
            has_preferences: value
                .get("hasPreferences")
                .and_then(serde_json::Value::as_bool)
                .ok_or(BundleError::Scan("manifest_bool"))?,
            preferences_bytes: value
                .get("preferencesBytes")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            preferences_digest: value
                .get("preferencesDigest")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    }
}

fn string_array(value: Option<&serde_json::Value>) -> Result<Vec<String>, BundleError> {
    let Some(arr) = value.and_then(serde_json::Value::as_array) else {
        return Ok(Vec::new());
    };
    arr.iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .ok_or(BundleError::Scan("manifest_string"))
        })
        .collect()
}

fn write_string_array(out: &mut String, values: &[String]) {
    let mut sorted = values.to_vec();
    sorted.sort();
    sorted.dedup();
    for (i, v) in sorted.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", escape_for_json(v));
    }
}

/// JSON 字符串转义，供同包模块复用稳定序列化。
pub(crate) fn escape_for_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// 校验包内相对位置：普通相对路径、无绝对路径、无 `..`、无重复归一化。
///
/// # Errors
///
/// 路径不合法时返回 [`BundleError`]。
pub fn validate_payload_path(path: &str) -> Result<(), BundleError> {
    if path.is_empty() {
        return Err(BundleError::Scan("payload_path_empty"));
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return Err(BundleError::Scan("payload_absolute"));
    }
    let mut normalized = Vec::new();
    for component in p.components() {
        match component {
            Component::Normal(part) => normalized.push(part.to_string_lossy().to_string()),
            Component::CurDir => {}
            Component::RootDir | Component::ParentDir | Component::Prefix(_) => {
                return Err(BundleError::Scan("payload_traversal"));
            }
        }
    }
    if normalized.is_empty() {
        return Err(BundleError::Scan("payload_path_empty"));
    }
    Ok(())
}

/// 完整核验已发布的目录包：清单可解析且格式合法，快照、偏好与全部载荷存在且逐字节吻合。
///
/// 返回解析出的清单供调用方继续核对操作身份；不改动目标文件。
///
/// # Errors
///
/// 清单缺失/损坏、快照或载荷缺失/损坏、偏好缺失时返回稳定原因码。
pub fn verify_bundle_dir(path: &Path) -> Result<BundleManifest, &'static str> {
    let text = std::fs::read_to_string(path.join(MANIFEST_FILE)).map_err(|_| "manifest_missing")?;
    let manifest = BundleManifest::from_json(&text).map_err(|_| "manifest_corrupt")?;
    let snapshot = path.join(SNAPSHOT_FILE);
    let meta = std::fs::metadata(&snapshot).map_err(|_| "snapshot_missing")?;
    if meta.len() != manifest.snapshot_bytes {
        return Err("snapshot_corrupt");
    }
    let digest = super::super::file_sha256(&snapshot).map_err(|_| "snapshot_corrupt")?;
    if !digest.eq_ignore_ascii_case(&manifest.snapshot_digest) {
        return Err("snapshot_corrupt");
    }
    if manifest.has_preferences {
        let prefs_path = path.join(PREFERENCES_FILE);
        let meta = std::fs::metadata(&prefs_path).map_err(|_| "preferences_missing")?;
        if !manifest.preferences_digest.is_empty() {
            if meta.len() != manifest.preferences_bytes {
                return Err("preferences_corrupt");
            }
            let digest =
                super::super::file_sha256(&prefs_path).map_err(|_| "preferences_corrupt")?;
            if !digest.eq_ignore_ascii_case(&manifest.preferences_digest) {
                return Err("preferences_corrupt");
            }
        }
    }
    for entry in &manifest.payload {
        validate_payload_path(&entry.path).map_err(|_| "payload_corrupt")?;
        let file = path.join(&entry.path);
        let meta = std::fs::metadata(&file).map_err(|_| "payload_missing")?;
        if meta.len() != entry.bytes {
            return Err("payload_corrupt");
        }
        let digest = super::super::file_sha256(&file).map_err(|_| "payload_corrupt")?;
        if !digest.eq_ignore_ascii_case(&entry.sha256) {
            return Err("payload_corrupt");
        }
    }
    Ok(manifest)
}

/// 发布选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishOptions {
    pub created_at: i64,
}

/// 发布结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedBundle {
    pub path: PathBuf,
    pub manifest: BundleManifest,
    /// 暂存目录（成功后已清空，保留字段供失败清理路径复用）。
    pub staging: PathBuf,
}

/// 从归集规划与偏好构造清单。纯函数，便于单独核验清单口径。
#[must_use]
pub fn build_manifest(
    inventory: &BundleInventory,
    plan: &CollectionPlan,
    preferences: Option<&MigratablePreferences>,
    options: PublishOptions,
) -> BundleManifest {
    let mut payload = Vec::new();
    let mut external = Vec::new();
    let mut missing = Vec::new();
    let mut seen_payload = BTreeSet::new();
    let mut seen_external = BTreeSet::new();
    let mut seen_missing = BTreeSet::new();
    for item in &plan.items {
        match &item.status {
            PayloadStatus::Verified {
                bytes,
                payload_digest,
                ..
            } => {
                // V4-03：包内摘要一律取载荷文件的真实字节摘要；逻辑身份（如合成素材的
                // 解码 content_id）留在清单依赖侧，不混作文件摘要。重复引用只写一份载荷。
                if seen_payload.insert(item.package_path.clone()) {
                    payload.push(PayloadEntry {
                        path: item.package_path.clone(),
                        bytes: *bytes,
                        sha256: payload_digest.clone(),
                    });
                }
            }
            PayloadStatus::ExternalReference => {
                if seen_external.insert(item.identity.clone()) {
                    external.push(item.identity.clone());
                }
            }
            PayloadStatus::Missing | PayloadStatus::Changed => {
                if seen_missing.insert(item.identity.clone()) {
                    missing.push(item.identity.clone());
                }
            }
        }
    }
    let prefs_json = preferences
        .map(super::preferences::MigratablePreferences::to_json)
        .transpose()
        .unwrap_or(None);
    let preferences_bytes = prefs_json.as_ref().map_or(0, |text| text.len() as u64);
    let preferences_digest = prefs_json
        .as_ref()
        .map(|text| super::super::file_sha256_from_bytes(text.as_bytes()))
        .unwrap_or_default();
    BundleManifest {
        format: BUNDLE_FORMAT_VERSION,
        created_at: options.created_at,
        snapshot_digest: inventory.snapshot_digest.clone(),
        snapshot_bytes: inventory.snapshot_bytes,
        db_version: inventory.db_version,
        payload,
        external,
        missing,
        has_preferences: preferences.is_some(),
        preferences_bytes,
        preferences_digest,
    }
}

/// 计算快照文件的实际字节数并回填清单（在发布阶段调用）。
fn snapshot_bytes(manifest: &mut BundleManifest, snapshot: &Path) -> Result<(), BundleError> {
    manifest.snapshot_bytes = std::fs::metadata(snapshot)
        .map_err(|_| BundleError::Scan("snapshot_meta"))?
        .len();
    Ok(())
}

/// 把一份载荷文件写入暂存目录并回读核对摘要，返回实际字节数。
///
/// 用 `create_new` 无覆盖写入；写后逐块回读计算摘要，与期望不符即失败。
fn copy_verified(source: &Path, dest: &Path, expected_digest: &str) -> Result<u64, BundleError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|_| BundleError::Scan("payload_dir"))?;
    }
    let mut input = File::open(source).map_err(|_| BundleError::Scan("payload_open"))?;
    {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dest)
            .map_err(|_| BundleError::Scan("payload_create"))?;
        io::copy(&mut input, &mut out).map_err(|_| BundleError::Scan("payload_copy"))?;
        out.sync_all()
            .map_err(|_| BundleError::Scan("payload_sync"))?;
    }
    let digest = super::super::file_sha256(dest).map_err(|_| BundleError::Scan("payload_hash"))?;
    let bytes = std::fs::metadata(dest)
        .map_err(|_| BundleError::Scan("payload_meta"))?
        .len();
    // V4-03：期望摘要来自归集阶段的载荷文件字节摘要，合成素材的逻辑身份另行核验。
    if !expected_digest.is_empty() && !digest.eq_ignore_ascii_case(expected_digest) {
        let _ = std::fs::remove_file(dest);
        return Err(BundleError::Scan("payload_digest"));
    }
    Ok(bytes)
}

/// 在目的地同卷独占暂存写出目录包，校验后无覆盖发布。
///
/// `dest` 是用户选择的目录包路径（尚不存在）；`staging_root` 必须与 `dest` 同卷，
/// 用于独占暂存。`inventory.snapshot` 是已提交快照，`plan` 来自 1.2，`preferences` 可选。
///
/// # Errors
///
/// 目标已存在、落在应用数据内部、清单/载荷校验失败或写出失败。
pub fn publish(
    dest: &Path,
    staging_root: &Path,
    inventory: &BundleInventory,
    plan: &CollectionPlan,
    preferences: Option<&MigratablePreferences>,
    options: PublishOptions,
) -> Result<PublishedBundle, BundleError> {
    let staging_name = format!(
        ".lumicraft-stage-{}",
        super::super::flow::new_id("bundle-pub-")
    );
    publish_with_staging(
        dest,
        staging_root,
        inventory,
        plan,
        preferences,
        options,
        &staging_name,
    )
}

/// 以调用方持有的操作身份（暂存目录名）完成同卷暂存与发布：创建记录登记的暂存名
/// 与实际暂存目录一致，中断后可凭同一身份核对与回收本次暂存。
///
/// # Errors
///
/// 暂存名非法、目标已存在、落在应用数据内部、清单/载荷校验失败或写出失败。
pub fn publish_with_staging(
    dest: &Path,
    staging_root: &Path,
    inventory: &BundleInventory,
    plan: &CollectionPlan,
    preferences: Option<&MigratablePreferences>,
    options: PublishOptions,
    staging_dir_name: &str,
) -> Result<PublishedBundle, BundleError> {
    if dest.exists() {
        return Err(BundleError::Scan("publish_exists"));
    }
    if !staging_dir_name.starts_with(".lumicraft-stage-")
        || staging_dir_name.len() <= ".lumicraft-stage-".len()
        || staging_dir_name.contains('/')
        || staging_dir_name.contains("..")
    {
        return Err(BundleError::Scan("publish_stage_name"));
    }
    let parent = dest
        .parent()
        .ok_or(BundleError::Scan("publish_no_parent"))?;
    if !parent.exists() {
        return Err(BundleError::Scan("publish_no_parent"));
    }
    std::fs::create_dir_all(staging_root).map_err(|_| BundleError::Scan("publish_stage"))?;
    let staging = staging_root.join(staging_dir_name);
    if staging.exists() {
        return Err(BundleError::Scan("publish_stage_exists"));
    }
    std::fs::create_dir_all(&staging).map_err(|_| BundleError::Scan("publish_stage"))?;
    let result = publish_into(&staging, inventory, plan, preferences, options);
    match result {
        Ok(manifest) => {
            // 无覆盖发布：目录 rename 在 POSIX 目标不存在时原子生效；目标存在则 rename
            // 会替换空目录，因此先用 create_dir 占位保证并发下不覆盖。
            match std::fs::create_dir(dest) {
                Ok(()) => {
                    let _ = std::fs::remove_dir(dest);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let _ = std::fs::remove_dir_all(&staging);
                    return Err(BundleError::Scan("publish_exists"));
                }
                Err(_) => {
                    let _ = std::fs::remove_dir_all(&staging);
                    return Err(BundleError::Scan("publish_create"));
                }
            }
            if std::fs::rename(&staging, dest).is_err() {
                let _ = std::fs::remove_dir_all(&staging);
                let _ = std::fs::remove_dir(dest);
                return Err(BundleError::Scan("publish_rename"));
            }
            Ok(PublishedBundle {
                path: dest.to_path_buf(),
                manifest,
                staging,
            })
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(error)
        }
    }
}

fn publish_into(
    staging: &Path,
    inventory: &BundleInventory,
    plan: &CollectionPlan,
    preferences: Option<&MigratablePreferences>,
    options: PublishOptions,
) -> Result<BundleManifest, BundleError> {
    let mut manifest = build_manifest(inventory, plan, preferences, options);

    // 快照：复制到暂存并核对摘要。
    let snapshot_dest = staging.join(SNAPSHOT_FILE);
    copy_verified(
        &inventory.snapshot,
        &snapshot_dest,
        &inventory.snapshot_digest,
    )?;
    snapshot_bytes(&mut manifest, &snapshot_dest)?;

    // 载荷：按去重后的复制计划每份只写一次；同字节多引用的绑定仍各自留在清单与档库。
    for (source, package_path) in &plan.copies {
        validate_payload_path(package_path)?;
        let dest = staging.join(package_path);
        let entry = manifest
            .payload
            .iter()
            .find(|e| e.path == *package_path)
            .ok_or(BundleError::Scan("payload_entry"))?;
        let bytes = copy_verified(source, &dest, &entry.sha256)?;
        debug_assert_eq!(bytes, entry.bytes);
    }

    // 偏好。
    if let Some(prefs) = preferences {
        let text = prefs.to_json()?;
        std::fs::write(staging.join(PREFERENCES_FILE), text)
            .map_err(|_| BundleError::Scan("preferences_write"))?;
    }

    // 清单最后写：只有其他内容都已落稳才让目录成为有效包。
    let manifest_text = manifest.to_json()?;
    std::fs::write(staging.join(MANIFEST_FILE), manifest_text)
        .map_err(|_| BundleError::Scan("manifest_write"))?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::backup::bundle::manifest::{Dependency, DependencyKind, DependencyManifest};
    use std::os::unix::ffi::OsStrExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-pkg-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn snapshot_with_digest(dir: &Path) -> (PathBuf, String) {
        let path = dir.join("snap.sqlite3");
        std::fs::write(&path, b"consistent-snapshot-bytes").unwrap();
        let digest = super::super::super::file_sha256(&path).unwrap();
        (path, digest)
    }

    fn inventory(dir: &Path) -> (BundleInventory, String) {
        let (snap, digest) = snapshot_with_digest(dir);
        (
            BundleInventory {
                snapshot: snap,
                snapshot_digest: digest.clone(),
                snapshot_bytes: std::fs::metadata(dir.join("snap.sqlite3")).unwrap().len(),
                db_version: 15,
                manifest: DependencyManifest {
                    schema: 1,
                    dependencies: vec![],
                },
            },
            digest,
        )
    }

    #[test]
    fn manifest_roundtrip_is_stable() {
        let m = BundleManifest {
            format: BUNDLE_FORMAT_VERSION,
            created_at: 1_700_000_000,
            snapshot_digest: "abc".to_string(),
            snapshot_bytes: 42,
            db_version: 15,
            payload: vec![PayloadEntry {
                path: "payload/lut-0000".to_string(),
                bytes: 10,
                sha256: "def".to_string(),
            }],
            external: vec!["sha-ext".to_string()],
            missing: vec!["lut-miss".to_string()],
            has_preferences: true,
            preferences_bytes: 0,
            preferences_digest: String::new(),
        };
        let json = m.to_json().unwrap();
        assert_eq!(BundleManifest::from_json(&json).unwrap(), m);
        assert_eq!(BundleManifest::from_json(&m.to_json().unwrap()).unwrap(), m);
    }

    #[test]
    fn rejects_traversal_absolute_and_duplicate_paths() {
        for bad in ["/etc/passwd", "../escape", "payload/../../x", ""] {
            assert!(validate_payload_path(bad).is_err(), "应拒绝：{bad}");
        }
        assert!(validate_payload_path("payload/lut-0000").is_ok());

        let json = BundleManifest {
            format: 1,
            created_at: 0,
            snapshot_digest: "a".into(),
            snapshot_bytes: 0,
            db_version: 15,
            payload: vec![
                PayloadEntry {
                    path: "payload/a".into(),
                    bytes: 1,
                    sha256: "x".into(),
                },
                PayloadEntry {
                    path: "payload/a".into(),
                    bytes: 1,
                    sha256: "y".into(),
                },
            ],
            external: vec![],
            missing: vec![],
            has_preferences: false,
            preferences_bytes: 0,
            preferences_digest: String::new(),
        }
        .to_json()
        .unwrap();
        // 清单里两条相同路径（to_json 不去重），from_json 必须拒绝重复归一化位置。
        assert!(BundleManifest::from_json(&json).is_err());
    }

    #[test]
    fn publish_creates_no_overwrite_bundle() {
        let dir = temp("publish");
        let (inv, digest) = inventory(&dir);
        // 造一个受管 LUT 载荷。
        let lut = dir.join("lut.bin");
        std::fs::write(&lut, b"lut-bytes").unwrap();
        let lut_digest = super::super::super::file_sha256(&lut).unwrap();
        let plan = CollectionPlan {
            items: vec![super::super::collect::PayloadItem {
                kind: DependencyKind::Lut,
                identity: lut_digest.clone(),
                package_path: "payload/lut-0000".to_string(),
                status: PayloadStatus::Verified {
                    source: lut.clone(),
                    bytes: 9,
                    payload_digest: lut_digest.clone(),
                },
            }],
            copies: vec![(lut, "payload/lut-0000".to_string())],
        };
        let dest = dir.join("full-backup");
        let staging = dir.join("staging");
        let prefs = super::super::preferences::defaults();
        let published = publish(
            &dest,
            &staging,
            &inv,
            &plan,
            Some(&prefs),
            PublishOptions { created_at: 1 },
        )
        .unwrap();
        assert_eq!(published.manifest.snapshot_digest, digest);
        assert!(dest.join(MANIFEST_FILE).exists());
        assert!(dest.join(SNAPSHOT_FILE).exists());
        assert!(dest.join(PREFERENCES_FILE).exists());
        assert!(dest.join("payload/lut-0000").exists());

        // 再次发布到同一路径必须失败（无覆盖）。
        assert!(
            publish(
                &dest,
                &staging,
                &inv,
                &plan,
                None,
                PublishOptions { created_at: 2 }
            )
            .is_err()
        );
    }

    #[test]
    fn publish_deduplicates_shared_payload_path_for_twin_originals() {
        let dir = temp("twin-publish");
        let (inv, digest) = inventory(&dir);
        // 两颗同字节原片位于不同路径：归集把它们归到同一包内落点。
        let src_a = dir.join("origin-a.png");
        let src_b = dir.join("origin-b.png");
        std::fs::write(&src_a, b"twin-original-bytes").unwrap();
        std::fs::write(&src_b, b"twin-original-bytes").unwrap();
        let sha = super::super::super::file_sha256(&src_a).unwrap();
        let manifest = DependencyManifest {
            schema: 1,
            dependencies: vec![
                Dependency {
                    kind: DependencyKind::Original,
                    identity: sha.clone(),
                    location_hint: Some(src_a.as_os_str().as_bytes().to_vec()),
                    referenced_by: vec![],
                },
                Dependency {
                    kind: DependencyKind::Original,
                    identity: sha.clone(),
                    location_hint: Some(src_b.as_os_str().as_bytes().to_vec()),
                    referenced_by: vec![],
                },
            ],
        };
        let plan = super::super::collect::plan(
            &manifest,
            &dir,
            super::super::collect::CollectOptions {
                include_originals: true,
            },
        )
        .unwrap();
        assert_eq!(plan.items.len(), 2, "两条原片绑定各自保留");
        assert_eq!(plan.items[0].package_path, plan.items[1].package_path);
        assert_eq!(plan.copies.len(), 1, "同字节只复制一次");

        let dest = dir.join("twin-backup");
        let staging = dir.join("twin-staging");
        let published = publish(
            &dest,
            &staging,
            &inv,
            &plan,
            None,
            PublishOptions { created_at: 1 },
        )
        .expect("同字节两条引用共享包内落点时不得重复写出");
        let originals: Vec<_> = published
            .manifest
            .payload
            .iter()
            .filter(|entry| entry.path.starts_with("payload/original-"))
            .collect();
        assert_eq!(originals.len(), 1);
        assert_eq!(originals[0].sha256, sha);
        assert_eq!(
            std::fs::read(dest.join(&originals[0].path)).unwrap(),
            b"twin-original-bytes"
        );
        assert_eq!(published.manifest.snapshot_digest, digest);
    }

    #[test]
    fn build_manifest_classifies_statuses() {
        let dir = temp("classify");
        let (inv, _digest) = inventory(&dir);
        let plan = CollectionPlan {
            items: vec![
                super::super::collect::PayloadItem {
                    kind: DependencyKind::Font,
                    identity: "Serif".into(),
                    package_path: "payload/font-0000".into(),
                    status: PayloadStatus::ExternalReference,
                },
                super::super::collect::PayloadItem {
                    kind: DependencyKind::Lut,
                    identity: "absent".into(),
                    package_path: "payload/lut-0001".into(),
                    status: PayloadStatus::Missing,
                },
            ],
            copies: vec![],
        };
        let m = build_manifest(&inv, &plan, None, PublishOptions { created_at: 0 });
        assert_eq!(m.external, vec!["Serif"]);
        assert_eq!(m.missing, vec!["absent"]);
        assert_eq!(m.payload.len(), 0);
    }

    #[test]
    fn rejects_unknown_manifest_version() {
        let bad = "{\"format\":99,\"createdAt\":0,\"snapshotDigest\":\"a\",\"snapshotBytes\":0,\"dbVersion\":15,\"payload\":[],\"external\":[],\"missing\":[],\"hasPreferences\":false}";
        assert_eq!(
            BundleManifest::from_json(bad).unwrap_err(),
            BundleError::Scan("manifest_version")
        );
    }
}

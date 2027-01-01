//! V4-03 · 完整包创建预检、同卷发布与发布后回执补记。
//!
//! 创建前以服务端实际打开的父目录确认卷身份、可写性与可用空间，用与打包同一份去重
//! 复制计划估算空间。发布前持久登记创建意图（父目录、卷身份、最终名称、暂存目录与
//! 包清单摘要）；最终目录已发布但回执缺失时，重开后从该记录只读核验并补回结果。

use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use super::BundleError;
use super::collect::{CollectionPlan, PayloadStatus};
use super::manifest::{BundleInventory, DependencyManifest};
use super::package::{BundleManifest, MANIFEST_FILE, PAYLOAD_DIR, PREFERENCES_FILE, SNAPSHOT_FILE};

const CREATIONS_DIR: &str = ".c29-bundle-creations";
/// 目录包封装的固定开销上界（清单、快照头与目录项），空间估算保守计入。
const PACKAGE_OVERHEAD_BYTES: u64 = 64 * 1024;
/// 每个载荷条目的目录与清单开销。
const PER_PAYLOAD_OVERHEAD_BYTES: u64 = 512;

/// 目标父目录的卷身份与写入条件。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetVolume {
    pub parent: String,
    /// `st_dev`，用于确认最终目录仍在同一卷上。
    pub dev: u64,
    pub available_bytes: Option<u64>,
    pub writable: bool,
    pub name_free: bool,
}

/// 一次创建预检：绑定本次快照、目标父目录与卷身份、去重复制计划与空间估算。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePreflight {
    pub snapshot_digest: String,
    pub snapshot_bytes: u64,
    pub manifest_digest: String,
    pub include_originals: bool,
    pub target_parent: String,
    pub final_name: String,
    pub volume: TargetVolume,
    pub estimated_bytes: Option<u64>,
    pub space_verdict: String,
    pub carried_count: usize,
    pub external_count: usize,
    pub missing_count: usize,
}

/// 发布前落盘的创建意图；不随迁移包带走，只属于本档库。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreationRecord {
    pub op_id: String,
    pub workspace: String,
    pub parent_dir: String,
    pub volume_dev: u64,
    pub final_name: String,
    pub staging_dir_name: String,
    pub snapshot_digest: String,
    pub manifest_digest: String,
    pub created_at: i64,
    pub published_at: Option<i64>,
    pub receipt: Option<String>,
}

/// 重开后核对一条创建记录的结果。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreationReconcile {
    pub op_id: String,
    pub final_path: String,
    pub status: String,
    pub reason: Option<String>,
    pub published_at: Option<i64>,
}

/// 实际打开父目录确认卷、可用空间、可写性与重名。
///
/// # Errors
///
/// 父目录不存在或不可读时返回 [`BundleError::Scan`]。
pub fn inspect_target(parent: &Path, final_name: &str) -> Result<TargetVolume, BundleError> {
    let meta = std::fs::metadata(parent).map_err(|_| BundleError::Scan("target_parent_open"))?;
    if !meta.is_dir() {
        return Err(BundleError::Scan("target_parent_not_dir"));
    }
    let available_bytes = available_space(parent);
    let writable = probe_writable(parent);
    let name_free = !parent.join(final_name).exists();
    Ok(TargetVolume {
        parent: parent.to_string_lossy().to_string(),
        dev: meta.dev(),
        available_bytes,
        writable,
        name_free,
    })
}

#[allow(unsafe_code, reason = "仅调用 libc::statfs 读取目标卷可用空间")]
fn available_space(parent: &Path) -> Option<u64> {
    let path = std::ffi::CString::new(parent.to_string_lossy().as_bytes()).ok()?;
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(path.as_ptr(), &raw mut stat) } != 0 {
        return None;
    }
    Some(u64::from(stat.f_bsize).saturating_mul(stat.f_bavail))
}

fn probe_writable(parent: &Path) -> bool {
    let probe = parent.join(format!(
        ".lumicraft-write-probe-{}-{}",
        std::process::id(),
        super::super::flow::now_ms()
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// 空间估算：与打包共用同一份去重复制计划。
#[must_use]
pub fn estimate_bytes(inventory: &BundleInventory, plan: &CollectionPlan) -> Option<u64> {
    let mut known = inventory
        .snapshot_bytes
        .saturating_add(PACKAGE_OVERHEAD_BYTES);
    for (source, _) in &plan.copies {
        known = known
            .saturating_add(std::fs::metadata(source).ok()?.len())
            .saturating_add(PER_PAYLOAD_OVERHEAD_BYTES);
    }
    Some(known)
}

fn manifest_digest(manifest: &DependencyManifest) -> String {
    manifest
        .to_json()
        .map(|text| super::super::file_sha256_from_bytes(text.as_bytes()))
        .unwrap_or_default()
}

/// 生成绑定本次快照与目标的单次创建预检。
///
/// # Errors
///
/// 父目录不可读或目标不合法时返回错误。
pub fn preflight(
    inventory: &BundleInventory,
    plan: &CollectionPlan,
    dest: &Path,
    include_originals: bool,
) -> Result<CreatePreflight, BundleError> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or(BundleError::Scan("target_no_parent"))?;
    let final_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(BundleError::Scan("target_name"))?;
    if final_name.is_empty() || final_name.contains('/') || final_name == ".." {
        return Err(BundleError::Scan("target_name"));
    }
    let volume = inspect_target(parent, final_name)?;
    let estimated_bytes = estimate_bytes(inventory, plan);
    let space_verdict = match (estimated_bytes, volume.available_bytes) {
        (Some(need), Some(available)) if need > available => "insufficient".to_string(),
        (Some(_), Some(_)) => "ok".to_string(),
        _ => "unknown".to_string(),
    };
    let carried_count = plan
        .items
        .iter()
        .filter(|item| matches!(item.status, PayloadStatus::Verified { .. }))
        .count();
    let external_count = plan
        .items
        .iter()
        .filter(|item| item.status == PayloadStatus::ExternalReference)
        .count();
    let missing_count = plan
        .items
        .iter()
        .filter(|item| matches!(item.status, PayloadStatus::Missing | PayloadStatus::Changed))
        .count();
    Ok(CreatePreflight {
        snapshot_digest: inventory.snapshot_digest.clone(),
        snapshot_bytes: inventory.snapshot_bytes,
        manifest_digest: manifest_digest(&inventory.manifest),
        include_originals,
        target_parent: volume.parent.clone(),
        final_name: final_name.to_string(),
        volume,
        estimated_bytes,
        space_verdict,
        carried_count,
        external_count,
        missing_count,
    })
}

fn creations_dir(workspace: &Path) -> PathBuf {
    workspace.join(CREATIONS_DIR)
}

fn record_path(workspace: &Path, op_id: &str) -> PathBuf {
    creations_dir(workspace).join(format!("{op_id}.json"))
}

/// 发布前落盘创建意图；成功返回记录，供后续补回执。
///
/// # Errors
///
/// 记录目录不可写时返回错误。
pub fn record_pending(
    workspace: &Path,
    preflight: &CreatePreflight,
    op_id: &str,
    staging_dir_name: &str,
    expected_manifest_digest: &str,
) -> Result<CreationRecord, BundleError> {
    let dir = creations_dir(workspace);
    std::fs::create_dir_all(&dir).map_err(|_| BundleError::Target("creation_record_dir"))?;
    let canonical = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let record = CreationRecord {
        op_id: op_id.to_string(),
        workspace: canonical.to_string_lossy().to_string(),
        parent_dir: preflight.target_parent.clone(),
        volume_dev: preflight.volume.dev,
        final_name: preflight.final_name.clone(),
        staging_dir_name: staging_dir_name.to_string(),
        snapshot_digest: preflight.snapshot_digest.clone(),
        manifest_digest: expected_manifest_digest.to_string(),
        created_at: super::super::flow::now_secs(),
        published_at: None,
        receipt: None,
    };
    let text =
        serde_json::to_string(&record).map_err(|_| BundleError::Target("creation_serialize"))?;
    std::fs::write(record_path(workspace, op_id), text)
        .map_err(|_| BundleError::Target("creation_record_write"))?;
    Ok(record)
}

/// 最终发布成功后写入完成回执；失败不删除成片，留给重开核对补回结果。
pub fn finish(workspace: &Path, record: &CreationRecord, manifest: &BundleManifest) {
    let mut next = record.clone();
    next.published_at = Some(super::super::flow::now_secs());
    next.receipt = Some(manifest_digest_from_bundle(manifest));
    if let Ok(text) = serde_json::to_string(&next) {
        let _ = std::fs::write(record_path(workspace, &record.op_id), text);
    }
}

fn manifest_digest_from_bundle(manifest: &BundleManifest) -> String {
    manifest
        .to_json()
        .map(|text| super::super::file_sha256_from_bytes(text.as_bytes()))
        .unwrap_or_default()
}

#[must_use]
pub fn records(workspace: &Path) -> Vec<CreationRecord> {
    let Ok(entries) = std::fs::read_dir(creations_dir(workspace)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(record) = serde_json::from_str::<CreationRecord>(&text)
        {
            out.push(record);
        }
    }
    out
}

/// 重开后核对所有创建记录：完整核验原卷、最终目录归属与包内快照/偏好/载荷；
/// 已发布但回执缺失时补回结果，未发布或核验失败时回收可确认归属的本次暂存。
#[must_use]
pub fn reconcile(workspace: &Path) -> Vec<CreationReconcile> {
    let canonical = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf())
        .to_string_lossy()
        .to_string();
    let mut out = Vec::new();
    for record in records(workspace) {
        if record.workspace != canonical {
            continue;
        }
        let final_path = PathBuf::from(&record.parent_dir).join(&record.final_name);
        let mut published_at = record.published_at;
        let mut reason = None;
        match verify_published(&record, &final_path) {
            Ok(()) => {
                if published_at.is_none() {
                    let mut next = record.clone();
                    next.published_at = Some(super::super::flow::now_secs());
                    next.receipt = Some("reconciled".to_string());
                    if let Ok(text) = serde_json::to_string(&next) {
                        let _ = std::fs::write(record_path(workspace, &record.op_id), text);
                    }
                    published_at = next.published_at;
                }
            }
            Err(cause) => {
                reason = Some(cause.to_string());
                // 未发布或核验失败：仅回收可确认归属的本次暂存目录；目标文件与其他目录不动。
                reclaim_owned_staging(&record);
            }
        }
        let published = reason.is_none() && published_at.is_some();
        out.push(CreationReconcile {
            op_id: record.op_id,
            final_path: final_path.to_string_lossy().to_string(),
            status: if published {
                "published".to_string()
            } else {
                "pending".to_string()
            },
            reason,
            published_at: if published { published_at } else { None },
        });
    }
    out
}

/// 回收可确认归本次创建的暂存目录：位于登记的父目录、名字与创建意图一致，
/// 且只含发布器写出的包内布局；已写出清单时还须与创建意图的身份吻合。
fn reclaim_owned_staging(record: &CreationRecord) {
    if !record.staging_dir_name.starts_with(".lumicraft-stage-")
        || record.staging_dir_name.len() <= ".lumicraft-stage-".len()
        || record.staging_dir_name.contains('/')
        || record.staging_dir_name.contains("..")
    {
        return;
    }
    let staging = PathBuf::from(&record.parent_dir).join(&record.staging_dir_name);
    let Ok(meta) = std::fs::symlink_metadata(&staging) else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    if staging.join(MANIFEST_FILE).exists() {
        let Ok(text) = std::fs::read_to_string(staging.join(MANIFEST_FILE)) else {
            return;
        };
        let Ok(manifest) = BundleManifest::from_json(&text) else {
            return;
        };
        let identity_matches = manifest
            .snapshot_digest
            .eq_ignore_ascii_case(&record.snapshot_digest)
            && (record.manifest_digest.is_empty()
                || manifest_digest_from_bundle(&manifest)
                    .eq_ignore_ascii_case(&record.manifest_digest));
        if !identity_matches {
            return;
        }
    } else if !staging_contents_are_bundle_shape(&staging) {
        return;
    }
    let _ = std::fs::remove_dir_all(&staging);
}

/// 未写出清单的暂存只可能是发布器写了一半的布局：未知条目一律不认领。
fn staging_contents_are_bundle_shape(staging: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(staging) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        let known = matches!(
            name,
            MANIFEST_FILE | SNAPSHOT_FILE | PREFERENCES_FILE | PAYLOAD_DIR
        ) || name.starts_with(".lumicraft-");
        if !known {
            return false;
        }
    }
    true
}

/// 核验最终目录确实属于本次创建且包内容完整：卷与目录归属、清单身份，以及
/// 快照、偏好与每个载荷的存在性和逐字节摘要；不改动目标文件。
///
/// # Errors
///
/// 卷离线、目录被换成其他包、清单缺失/损坏、快照或载荷缺失/损坏时返回具体原因。
pub fn verify_published(record: &CreationRecord, final_path: &Path) -> Result<(), &'static str> {
    let parent = final_path.parent().ok_or("no_parent")?;
    let meta = std::fs::metadata(parent).map_err(|_| "volume_offline")?;
    if meta.dev() != record.volume_dev {
        return Err("volume_changed");
    }
    if !final_path.is_dir() {
        return Err("target_missing");
    }
    let manifest = super::package::verify_bundle_dir(final_path)?;
    let actual_digest = manifest_digest_from_bundle(&manifest);
    // 原卷、最终目录归属与包清单摘要都与创建意图吻合才算本次发布。
    if !manifest
        .snapshot_digest
        .eq_ignore_ascii_case(&record.snapshot_digest)
        || (!record.manifest_digest.is_empty()
            && !actual_digest.eq_ignore_ascii_case(&record.manifest_digest))
    {
        return Err("package_mismatch");
    }
    Ok(())
}

/// 预检展示用的去重载荷摘要集合，供界面列出将携带的类别。
#[must_use]
pub fn carried_kinds(manifest: &DependencyManifest) -> BTreeSet<String> {
    manifest
        .dependencies
        .iter()
        .map(|d| d.kind.as_str().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lc-v403-create-{tag}-{}-{}",
            std::process::id(),
            super::super::super::flow::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const SNAPSHOT_BYTES: &[u8] = b"consistent-snapshot-bytes";
    const PAYLOAD_BYTES: &[u8] = b"payload-lut-bytes";
    const PAYLOAD_PATH: &str = "payload/lut-0000";

    /// 在 `dest` 写入一份完整可核验的目录包并登记创建记录，返回记录。
    fn write_complete_bundle(
        root: &Path,
        dest: &Path,
        preferences: bool,
    ) -> (BundleManifest, CreationRecord) {
        std::fs::create_dir_all(dest.join("payload")).unwrap();
        std::fs::write(dest.join(SNAPSHOT_FILE), SNAPSHOT_BYTES).unwrap();
        std::fs::write(dest.join(PAYLOAD_PATH), PAYLOAD_BYTES).unwrap();
        if preferences {
            std::fs::write(dest.join(PREFERENCES_FILE), b"{\"theme\":\"dark\"}").unwrap();
        }
        let snapshot_digest = super::super::super::file_sha256_from_bytes(SNAPSHOT_BYTES);
        let payload_digest = super::super::super::file_sha256_from_bytes(PAYLOAD_BYTES);
        let manifest = BundleManifest {
            format: super::super::package::BUNDLE_FORMAT_VERSION,
            created_at: 100,
            snapshot_digest: snapshot_digest.clone(),
            snapshot_bytes: SNAPSHOT_BYTES.len() as u64,
            db_version: 1,
            payload: vec![super::super::package::PayloadEntry {
                path: PAYLOAD_PATH.to_string(),
                bytes: PAYLOAD_BYTES.len() as u64,
                sha256: payload_digest,
            }],
            external: vec![],
            missing: vec![],
            has_preferences: preferences,
            preferences_bytes: 0,
            preferences_digest: String::new(),
        };
        std::fs::write(dest.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
        let manifest_digest = manifest_digest_from_bundle(&manifest);
        let record = CreationRecord {
            op_id: "op-1".into(),
            workspace: root.canonicalize().unwrap().to_string_lossy().to_string(),
            parent_dir: dest.parent().unwrap().to_string_lossy().to_string(),
            volume_dev: std::fs::metadata(dest.parent().unwrap()).unwrap().dev(),
            final_name: dest.file_name().unwrap().to_string_lossy().to_string(),
            staging_dir_name: ".lumicraft-stage-op-1".into(),
            snapshot_digest,
            manifest_digest,
            created_at: 100,
            published_at: None,
            receipt: None,
        };
        let dir = creations_dir(root);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            record_path(root, &record.op_id),
            serde_json::to_string(&record).unwrap(),
        )
        .unwrap();
        (manifest, record)
    }

    fn register_record(root: &Path, record: &CreationRecord) {
        let dir = creations_dir(root);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            record_path(root, &record.op_id),
            serde_json::to_string(record).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn preflight_reports_volume_space_and_name_status() {
        let root = temp("preflight");
        let dest = root.join("backup-bundle");
        let inventory = BundleInventory {
            snapshot: root.join("snapshot.sqlite3"),
            snapshot_digest: "s".repeat(64),
            snapshot_bytes: 128,
            db_version: 1,
            manifest: DependencyManifest {
                schema: super::super::manifest::MANIFEST_SCHEMA,
                dependencies: vec![],
            },
        };
        let plan = CollectionPlan {
            items: vec![],
            copies: vec![],
        };
        let pre = preflight(&inventory, &plan, &dest, false).unwrap();
        assert!(pre.volume.writable);
        assert!(pre.volume.name_free);
        assert_eq!(pre.volume.dev, std::fs::metadata(&root).unwrap().dev());
        assert_eq!(pre.space_verdict, "ok");
        assert_eq!(pre.estimated_bytes, Some(128 + PACKAGE_OVERHEAD_BYTES));
        std::fs::create_dir_all(&dest).unwrap();
        let occupied = preflight(&inventory, &plan, &dest, false).unwrap();
        assert!(!occupied.volume.name_free);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reconcile_fills_receipt_only_when_package_identity_matches() {
        let root = temp("reconcile");
        let dest = root.join("out/bundle-1");
        let (_manifest, _record) = write_complete_bundle(&root, &dest, false);
        let result = reconcile(&root);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].status, "published");
        assert!(result[0].reason.is_none());
        assert!(result[0].published_at.is_some());
        // 重复核对幂等：仍报告同一已发布结果。
        let again = reconcile(&root);
        assert_eq!(again[0].status, "published");
        assert_eq!(again[0].published_at, result[0].published_at);

        // 清单被替换后核验失败：不冒充已发布并给出原因，不误删目标。
        std::fs::write(dest.join(MANIFEST_FILE), "{}").unwrap();
        let damaged = reconcile(&root);
        assert_eq!(damaged[0].status, "pending");
        assert_eq!(damaged[0].reason.as_deref(), Some("manifest_corrupt"));
        assert!(damaged[0].published_at.is_none());
        assert!(dest.join(MANIFEST_FILE).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn verify_published_requires_intact_snapshot_preferences_and_payloads() {
        let root = temp("intact");
        let dest = root.join("out/bundle-1");
        let (_manifest, record) = write_complete_bundle(&root, &dest, true);
        assert!(verify_published(&record, &dest).is_ok());

        // 缺偏好：已声明携带时必须存在。
        std::fs::remove_file(dest.join(PREFERENCES_FILE)).unwrap();
        assert_eq!(verify_published(&record, &dest), Err("preferences_missing"));
        std::fs::write(dest.join(PREFERENCES_FILE), b"{}").unwrap();

        // 缺快照与快照内容损坏分别标出。
        std::fs::remove_file(dest.join(SNAPSHOT_FILE)).unwrap();
        assert_eq!(verify_published(&record, &dest), Err("snapshot_missing"));
        std::fs::write(dest.join(SNAPSHOT_FILE), b"tampered-snapshot").unwrap();
        assert_eq!(verify_published(&record, &dest), Err("snapshot_corrupt"));
        std::fs::write(dest.join(SNAPSHOT_FILE), SNAPSHOT_BYTES).unwrap();
        assert!(verify_published(&record, &dest).is_ok());

        // 缺载荷与载荷内容损坏分别标出。
        std::fs::remove_file(dest.join(PAYLOAD_PATH)).unwrap();
        assert_eq!(verify_published(&record, &dest), Err("payload_missing"));
        std::fs::write(dest.join(PAYLOAD_PATH), b"tampered-payload").unwrap();
        assert_eq!(verify_published(&record, &dest), Err("payload_corrupt"));
        std::fs::write(dest.join(PAYLOAD_PATH), PAYLOAD_BYTES).unwrap();
        assert!(verify_published(&record, &dest).is_ok());

        // 身份不符（另一份包的摘要）不算本次发布。
        let mut other = record.clone();
        other.snapshot_digest = "b".repeat(64);
        assert_eq!(verify_published(&other, &dest), Err("package_mismatch"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reconcile_reclaims_owned_staging_and_rejects_foreign_contents() {
        let root = temp("staging");
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let canonical_out = out.canonicalize().unwrap();
        let record = CreationRecord {
            op_id: "op-stage".into(),
            workspace: root.canonicalize().unwrap().to_string_lossy().to_string(),
            parent_dir: canonical_out.to_string_lossy().to_string(),
            volume_dev: std::fs::metadata(&canonical_out).unwrap().dev(),
            final_name: "bundle-1".into(),
            staging_dir_name: ".lumicraft-stage-op-stage".into(),
            snapshot_digest: "a".repeat(64),
            manifest_digest: String::new(),
            created_at: 100,
            published_at: None,
            receipt: None,
        };
        register_record(&root, &record);
        // 本次创建留下的半成品暂存（只含发布器布局）与其他目录。
        let owned = out.join(".lumicraft-stage-op-stage");
        std::fs::create_dir_all(owned.join("payload")).unwrap();
        std::fs::write(owned.join(SNAPSHOT_FILE), b"partial").unwrap();
        let foreign = out.join(".lumicraft-stage-other");
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(foreign.join("keep.txt"), b"not ours").unwrap();

        let result = reconcile(&root);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].status, "pending");
        // 最终目录不存在：包未发布。
        assert_eq!(result[0].reason.as_deref(), Some("target_missing"));
        assert!(!owned.exists(), "可确认归属的本次暂存应被回收");
        assert!(foreign.join("keep.txt").exists(), "未登记的目录不得触碰");

        // 同名暂存若含未知内容或清单身份不符，不认领、不删除。
        let suspicious = out.join(".lumicraft-stage-op-stage");
        std::fs::create_dir_all(&suspicious).unwrap();
        std::fs::write(suspicious.join("notes.txt"), b"user data").unwrap();
        let _ = reconcile(&root);
        assert!(suspicious.join("notes.txt").exists(), "未知内容不得删除");
        std::fs::remove_file(suspicious.join("notes.txt")).unwrap();
        std::fs::write(suspicious.join(MANIFEST_FILE), "{\"format\":1}").unwrap();
        let _ = reconcile(&root);
        assert!(suspicious.exists(), "清单身份不符不得删除");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

//! V4-22/任务 2 · 选择性恢复候选读取与身份核对。
//!
//! 现行目录包：先核对包根目录本身是普通目录、整棵目录树没有链接或特殊文件，再按规范
//! 相对路径从包根内打开清单与快照，核对清单、快照长度与摘要、档库结构和关系。快照从
//! 同一打开对象流式拷入私有暂存并同步累计摘要；受支持的旧版本只在私有暂存副本上升级，
//! 升级后再核对结构与关系。单文件 `.lcbackup` 走既有 v1 封装校验（头／长度／尾摘要／
//! 尾随），同样在私有暂存上完成升级与复核。
//!
//! 清单里重复的规范路径、越出包根的路径、任何链接与特殊文件都拒绝候选；单个载荷文件
//! 缺失不拒绝候选，留待按所选依赖核对时再报（只阻塞真正需要它的项）。

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use crate::archive;
use crate::backup::bundle::BundleError;
use crate::backup::bundle::package::{
    BundleManifest, MANIFEST_FILE, PAYLOAD_DIR, SNAPSHOT_FILE, validate_payload_path,
};
use crate::backup::inspect::Inspection;
use crate::backup::stage::{OwnedStage, STAGE_DIR};
use crate::backup::{BackupError, flow, format};

/// 选择性恢复候选所在私有暂存子目录（相对 `backup-staging`）。
pub const SELECTIVE_STAGE_DIR: &str = "selective";
/// 目录树扫描上限：文件条目数与递归深度，防止异常包耗尽资源。
const MAX_SCAN_ENTRIES: usize = 200_000;
const MAX_SCAN_DEPTH: usize = 32;
const COPY_BUF: usize = 64 * 1024;

/// 候选实际格式：现行目录包或受支持的旧单文件 `.lcbackup`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    /// 现行完整备份目录包。
    Bundle,
    /// 旧 `.lcbackup` 单文件封装（v1）。
    Legacy,
}

impl CandidateKind {
    /// 对外稳定字符串：`bundle` / `legacy`。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bundle => "bundle",
            Self::Legacy => "legacy",
        }
    }
}

/// 候选身份核对依据的验证方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationBasis {
    /// 目录包清单记录的快照长度与 SHA-256。
    ManifestSha256,
    /// 旧单文件封装尾部的整文件 SHA-256 与流式负载摘要。
    EnvelopeSha256,
}

impl VerificationBasis {
    /// 对外稳定字符串，界面据此标明验证依据。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ManifestSha256 => "manifest_sha256",
            Self::EnvelopeSha256 => "envelope_sha256",
        }
    }
}

/// 候选头部视图（界面展示与后续目录/预检绑定用）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateView {
    pub candidate_id: String,
    /// `bundle` / `legacy`。
    pub kind: String,
    pub created_at: i64,
    /// 备份内记录的档库版本（升级前）。
    pub db_version: u32,
    /// 已核验的原始快照摘要（小写十六进制）。
    pub snapshot_digest: String,
    /// 验证依据：`manifest_sha256` / `envelope_sha256`。
    pub verification_basis: String,
    /// 有已保存照片方案的照片总数（按照片来源去重）。
    pub photo_count: u64,
    /// 已保存排版作品数（`layout_asset` 中 `kind='work'`）。
    pub work_count: u64,
    /// 已保存照片方案修订行数。
    pub variant_count: u64,
    /// 档库照片来源记录数（含无编辑来源）。
    pub source_count: u64,
    pub payload_count: u64,
    pub external_count: u64,
    pub missing_count: u64,
    pub has_preferences: bool,
    /// 旧快照在私有暂存升级时的原始版本；无需升级为 `None`。
    pub upgraded_from_version: Option<u32>,
    pub target_library_name: String,
    pub target_library_path: String,
}

/// 一份已核对并落在私有暂存中的选择性恢复候选。丢弃即清理本次暂存。
#[derive(Debug)]
pub struct OpenedCandidate {
    pub view: CandidateView,
    pub kind: CandidateKind,
    /// 用户选择的原始备份位置（只作身份记录；确认阶段不重读）。
    pub source_path: PathBuf,
    /// 已核验的私有暂存快照（可能已在暂存上升级到当前结构）。
    pub staged_snapshot: PathBuf,
    /// 升级后暂存快照的摘要（后续操作记录与计划绑定用）。
    pub staged_digest: String,
    /// 原始快照摘要（即 `view.snapshot_digest`）。
    pub source_digest: String,
    pub verification_basis: VerificationBasis,
    /// 目录包解析后的清单（路径已规范化为规范相对路径）；旧单文件为 `None`。
    pub manifest: Option<BundleManifest>,
    /// 清单声明且实际存在于包内的载荷（规范相对路径）。
    pub payload_present: BTreeSet<String>,
    /// 目录包根目录（按需读取所选载荷时使用）；旧单文件为 `None`。
    pub bundle_root: Option<PathBuf>,
    /// 本次候选的私有暂存目录（预览临时工作区等只在此目录内创建与清理）。
    pub staging_dir: PathBuf,
    /// 私有暂存所有权；丢弃时清理候选目录与归属记录。
    _stage: OwnedStage,
}

struct OpenedParts {
    created_at: i64,
    db_version: u32,
    source_digest: String,
    verification_basis: VerificationBasis,
    upgraded_from_version: Option<u32>,
    manifest: Option<BundleManifest>,
    inspection: Inspection,
    photo_count: u64,
    work_count: u64,
    payload_present: BTreeSet<String>,
    exposed_payload_count: u64,
    staged_snapshot: PathBuf,
    bundle_root: Option<PathBuf>,
}

/// 打开一份候选：核对身份、结构、旧快照升级与关系，把已验内容放进本次操作的私有暂存。
///
/// `requested_kind` 可为 `bundle`、`legacy` 或 `auto`（按实际路径类型识别）。
///
/// # Errors
///
/// 不是受支持的备份、包内出现链接或特殊文件、清单重复规范路径、快照摘要或结构不符、
/// 版本不受支持、私有暂存不可写。
pub fn open_candidate(
    workspace: &Path,
    source: &Path,
    requested_kind: &str,
) -> Result<OpenedCandidate, BackupError> {
    let kind = resolve_kind(source, requested_kind)?;
    let candidate_id = flow::new_id("sel-");
    let stage_root = workspace.join(STAGE_DIR);
    std::fs::create_dir_all(&stage_root).map_err(|_| BackupError::Io("stage_dir"))?;
    let mut stage = OwnedStage::begin(
        workspace,
        &format!("candidate-{candidate_id}"),
        "selective-candidate",
    )?;
    let selective_root = stage_root.join(SELECTIVE_STAGE_DIR);
    std::fs::create_dir_all(&selective_root).map_err(|_| BackupError::Io("selective_stage_dir"))?;
    let candidate_dir = selective_root.join(&candidate_id);
    stage.track(&candidate_dir);
    std::fs::create_dir_all(&candidate_dir)
        .map_err(|_| BackupError::Io("selective_stage_create"))?;

    let parts = match kind {
        CandidateKind::Bundle => open_bundle(source, &candidate_dir)?,
        CandidateKind::Legacy => open_legacy(source, &candidate_dir)?,
    };
    let staged_digest = super::super::file_sha256(&parts.staged_snapshot)?;
    let source_digest = parts.source_digest.to_ascii_lowercase();
    let view = CandidateView {
        candidate_id: candidate_id.clone(),
        kind: kind.as_str().to_string(),
        created_at: parts.created_at,
        db_version: parts.db_version,
        snapshot_digest: source_digest.clone(),
        verification_basis: parts.verification_basis.as_str().to_string(),
        photo_count: parts.photo_count,
        work_count: parts.work_count,
        variant_count: parts.inspection.variant_count,
        source_count: parts.inspection.source_count,
        payload_count: parts.exposed_payload_count,
        external_count: parts
            .manifest
            .as_ref()
            .map_or(0, |m| m.external.len() as u64),
        missing_count: parts
            .manifest
            .as_ref()
            .map_or(0, |m| m.missing.len() as u64),
        has_preferences: parts.manifest.as_ref().is_some_and(|m| m.has_preferences),
        upgraded_from_version: parts.upgraded_from_version,
        target_library_name: target_library_name(workspace),
        target_library_path: workspace.to_string_lossy().to_string(),
    };
    Ok(OpenedCandidate {
        view,
        kind,
        source_path: source.to_path_buf(),
        staged_snapshot: parts.staged_snapshot,
        staged_digest,
        source_digest,
        verification_basis: parts.verification_basis,
        manifest: parts.manifest,
        payload_present: parts.payload_present,
        bundle_root: parts.bundle_root,
        staging_dir: candidate_dir,
        _stage: stage,
    })
}

impl OpenedCandidate {
    /// 供锁外预览使用的候选常量快照。
    #[must_use]
    pub fn preview_candidate(&self) -> super::preview::PreviewCandidate {
        super::preview::PreviewCandidate {
            candidate_id: self.view.candidate_id.clone(),
            staged_snapshot: self.staged_snapshot.clone(),
            staging_dir: self.staging_dir.clone(),
            bundle_root: self.bundle_root.clone(),
            manifest: self.manifest.clone(),
            payload_present: self.payload_present.clone(),
        }
    }

    /// 供锁外依赖解析使用的只读候选视图。
    #[must_use]
    pub fn dependency_candidate(&self) -> super::deps::DependencyCandidate {
        super::deps::DependencyCandidate {
            candidate_id: self.view.candidate_id.clone(),
            staged_snapshot: self.staged_snapshot.clone(),
            manifest: self.manifest.clone(),
            payload_present: self.payload_present.clone(),
            bundle_root: self.bundle_root.clone(),
        }
    }
}

/// 从包根内按已核对规范相对路径安全打开载荷普通文件（逐级拒绝链接与特殊文件）。
pub(super) fn open_payload_file_path(root: &Path, rel: &str) -> Result<PathBuf, BackupError> {
    let canonical = canonical_payload_path(rel)?;
    if !payload_entry_present(root, &canonical)? {
        return Err(BackupError::Rejected("payload_missing"));
    }
    Ok(root.join(canonical))
}

pub(super) fn open_payload_file(root: &Path, rel: &str) -> Result<File, BackupError> {
    let canonical = canonical_payload_path(rel)?;
    if !payload_entry_present(root, &canonical)? {
        return Err(BackupError::Rejected("payload_missing"));
    }
    open_regular(
        &root.join(&canonical),
        "payload_missing",
        "bundle_symlink",
        "bundle_special_file",
    )
}

fn target_library_name(workspace: &Path) -> String {
    workspace
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("LumiCraft")
        .to_string()
}

fn resolve_kind(source: &Path, requested: &str) -> Result<CandidateKind, BackupError> {
    match requested {
        "bundle" => {
            let meta = std::fs::symlink_metadata(source)
                .map_err(|_| BackupError::Rejected("not_bundle_dir"))?;
            if !meta.is_dir() {
                return Err(BackupError::Rejected("not_bundle_dir"));
            }
            Ok(CandidateKind::Bundle)
        }
        "legacy" => {
            let meta =
                std::fs::metadata(source).map_err(|_| BackupError::Rejected("not_backup_file"))?;
            if !meta.is_file() {
                return Err(BackupError::Rejected("not_backup_file"));
            }
            Ok(CandidateKind::Legacy)
        }
        "" | "auto" => {
            let meta = std::fs::symlink_metadata(source)
                .map_err(|_| BackupError::Rejected("candidate_missing"))?;
            if meta.is_dir() {
                return Ok(CandidateKind::Bundle);
            }
            let resolved =
                std::fs::metadata(source).map_err(|_| BackupError::Rejected("not_backup_file"))?;
            if resolved.is_file() {
                Ok(CandidateKind::Legacy)
            } else {
                Err(BackupError::Rejected("not_backup_file"))
            }
        }
        _ => Err(BackupError::Rejected("candidate_kind")),
    }
}

fn open_bundle(source: &Path, candidate_dir: &Path) -> Result<OpenedParts, BackupError> {
    let root_meta =
        std::fs::symlink_metadata(source).map_err(|_| BackupError::Rejected("not_bundle_dir"))?;
    if !root_meta.is_dir() {
        return Err(BackupError::Rejected("not_bundle_dir"));
    }
    scan_bundle_tree(source)?;

    // 清单：从包根内普通文件打开并读取，不用跟随链接的读取路径。
    let mut manifest_file = open_regular(
        &source.join(MANIFEST_FILE),
        "manifest_missing",
        "bundle_symlink",
        "manifest_special_file",
    )?;
    let mut text = String::new();
    manifest_file
        .read_to_string(&mut text)
        .map_err(|_| BackupError::Rejected("manifest_corrupt"))?;
    let manifest =
        BundleManifest::from_json(&text).map_err(|_| BackupError::Rejected("manifest_corrupt"))?;

    // 载荷路径：规范相对路径、包内唯一且位于 payload/ 下；记录实际存在的文件。
    let mut seen = BTreeSet::new();
    let mut payload_present = BTreeSet::new();
    let mut normalized = manifest.clone();
    for entry in &mut normalized.payload {
        let key = canonical_payload_path(&entry.path)?;
        if !seen.insert(key.clone()) {
            return Err(BackupError::Rejected("payload_duplicate_canonical"));
        }
        if payload_entry_present(source, &key)? {
            payload_present.insert(key.clone());
        }
        entry.path = key;
    }
    let exposed_payload_count = normalized.payload.len() as u64;

    // 快照：从同一打开对象流式暂存并累计摘要；长度与摘要必须与清单一致。
    let mut snapshot_file = open_regular(
        &source.join(SNAPSHOT_FILE),
        "snapshot_missing",
        "snapshot_symlink",
        "snapshot_special_file",
    )?;
    let staged_snapshot = candidate_dir.join(SNAPSHOT_FILE);
    let (bytes, digest) = stage_copy(&mut snapshot_file, &staged_snapshot)?;
    if bytes != manifest.snapshot_bytes {
        return Err(BackupError::Rejected("snapshot_length"));
    }
    if !digest.eq_ignore_ascii_case(&manifest.snapshot_digest) {
        return Err(BackupError::Rejected("snapshot_digest"));
    }
    let actual_version = read_user_version(&staged_snapshot)?;
    if i64::from(actual_version) != i64::from(manifest.db_version) {
        return Err(BackupError::Rejected("db_version"));
    }
    let (inspection, upgraded_from_version) = validate_upgrade_inspect(&staged_snapshot)?;
    let (photo_count, work_count) = count_catalog(&staged_snapshot)?;

    Ok(OpenedParts {
        created_at: manifest.created_at,
        db_version: manifest.db_version,
        source_digest: digest,
        verification_basis: VerificationBasis::ManifestSha256,
        upgraded_from_version,
        manifest: Some(normalized),
        inspection,
        photo_count,
        work_count,
        payload_present,
        exposed_payload_count,
        staged_snapshot,
        bundle_root: Some(source.to_path_buf()),
    })
}

fn open_legacy(source: &Path, candidate_dir: &Path) -> Result<OpenedParts, BackupError> {
    let meta = std::fs::metadata(source).map_err(|_| BackupError::Rejected("not_backup_file"))?;
    if !meta.is_file() {
        return Err(BackupError::Rejected("not_backup_file"));
    }
    // 既有封装校验：从同一句柄读头、核长度、流式拷入私有暂存并同时累计摘要、读尾比对。
    let opened = format::open_into_staging(source, candidate_dir, SNAPSHOT_FILE)?;
    let staged_snapshot = opened.staged_snapshot;
    let actual_version = read_user_version(&staged_snapshot)?;
    if i64::from(actual_version) != i64::from(opened.header.db_version) {
        return Err(BackupError::Rejected("db_version"));
    }
    let (inspection, upgraded_from_version) = validate_upgrade_inspect(&staged_snapshot)?;
    let (photo_count, work_count) = count_catalog(&staged_snapshot)?;
    Ok(OpenedParts {
        created_at: opened.header.created_at,
        db_version: opened.header.db_version,
        source_digest: opened.digest,
        verification_basis: VerificationBasis::EnvelopeSha256,
        upgraded_from_version,
        manifest: None,
        inspection,
        photo_count,
        work_count,
        payload_present: BTreeSet::new(),
        exposed_payload_count: 0,
        staged_snapshot,
        bundle_root: None,
    })
}

/// 逐级核对目录树：任何链接、特殊文件（FIFO／套接字／设备）或异常规模都拒绝候选。
fn scan_bundle_tree(root: &Path) -> Result<(), BackupError> {
    let mut stack = vec![(root.to_path_buf(), 0_usize)];
    let mut seen = 0_usize;
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_SCAN_DEPTH {
            return Err(BackupError::Rejected("bundle_too_deep"));
        }
        let entries = std::fs::read_dir(&dir).map_err(|_| BackupError::Io("bundle_read_dir"))?;
        for entry in entries {
            let entry = entry.map_err(|_| BackupError::Io("bundle_read_dir"))?;
            seen += 1;
            if seen > MAX_SCAN_ENTRIES {
                return Err(BackupError::Rejected("bundle_too_large"));
            }
            let path = entry.path();
            let meta =
                std::fs::symlink_metadata(&path).map_err(|_| BackupError::Io("bundle_stat"))?;
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                return Err(BackupError::Rejected("bundle_symlink"));
            }
            if file_type.is_dir() {
                stack.push((path, depth + 1));
            } else if !file_type.is_file() {
                return Err(BackupError::Rejected("bundle_special_file"));
            }
        }
    }
    Ok(())
}

/// 清单载荷路径的规范相对路径：只接受位于 `payload/` 下的普通相对路径。
fn canonical_payload_path(path: &str) -> Result<String, BackupError> {
    validate_payload_path(path).map_err(|error| match error {
        BundleError::Scan(code) => BackupError::Rejected(code),
        _ => BackupError::Rejected("payload_path"),
    })?;
    let mut parts = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().to_string()),
            Component::CurDir => {}
            _ => return Err(BackupError::Rejected("payload_traversal")),
        }
    }
    if parts.len() < 2 || parts.first().map(String::as_str) != Some(PAYLOAD_DIR) {
        return Err(BackupError::Rejected("payload_path"));
    }
    Ok(parts.join("/"))
}

/// 逐级解析包内相对路径：父目录必须是包根内真实目录，链接与特殊文件一律拒绝。
fn payload_entry_present(root: &Path, canonical: &str) -> Result<bool, BackupError> {
    let components: Vec<Component<'_>> = Path::new(canonical).components().collect();
    let mut current = root.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(part) = component else {
            return Err(BackupError::Rejected("payload_traversal"));
        };
        current.push(part);
        let meta = match std::fs::symlink_metadata(&current) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(BackupError::Io("payload_stat")),
        };
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            return Err(BackupError::Rejected("bundle_symlink"));
        }
        let last = index + 1 == components.len();
        if last {
            if file_type.is_file() {
                return Ok(true);
            }
            if file_type.is_dir() {
                return Ok(false);
            }
            return Err(BackupError::Rejected("bundle_special_file"));
        }
        if !file_type.is_dir() {
            return Ok(false);
        }
    }
    Ok(false)
}

/// 以不跟随链接、非阻塞方式打开包内普通文件，并用 fstat 复核文件类型。
fn open_regular(
    path: &Path,
    missing: &'static str,
    symlink: &'static str,
    special: &'static str,
) -> Result<File, BackupError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| {
            let raw = error.raw_os_error();
            if raw == Some(libc::ELOOP) {
                BackupError::Rejected(symlink)
            } else if error.kind() == std::io::ErrorKind::NotFound {
                BackupError::Rejected(missing)
            } else {
                BackupError::Io("open_regular")
            }
        })?;
    let meta = file
        .metadata()
        .map_err(|_| BackupError::Io("stat_regular"))?;
    if !meta.is_file() {
        return Err(BackupError::Rejected(special));
    }
    Ok(file)
}

/// 从同一打开对象流式拷入私有暂存并同步累计 SHA-256；返回实际字节数与摘要。
fn stage_copy(file: &mut File, dest: &Path) -> Result<(u64, String), BackupError> {
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|_| BackupError::Io("stage_create"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; COPY_BUF];
    let mut total = 0_u64;
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|_| BackupError::Io("stage_read"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        out.write_all(&buf[..read])
            .map_err(|_| BackupError::Io("stage_write"))?;
        total = total
            .checked_add(read as u64)
            .ok_or(BackupError::Rejected("snapshot_length"))?;
    }
    out.sync_all().map_err(|_| BackupError::Io("stage_sync"))?;
    Ok((total, format::hex_digest(hasher.finalize())))
}

fn read_user_version(snapshot: &Path) -> Result<i32, BackupError> {
    let conn = Connection::open_with_flags(
        snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BackupError::Rejected("snapshot_schema"))?;
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| BackupError::Rejected("snapshot_schema"))?;
    drop(conn);
    Ok(version)
}

/// 结构白名单与内容关系核对；受支持的旧版本只在私有暂存副本上升级后复核。
fn validate_upgrade_inspect(snapshot: &Path) -> Result<(Inspection, Option<u32>), BackupError> {
    crate::backup::schema::validate_schema(snapshot).map_err(|e| map_schema_error(&e))?;
    let version = read_user_version(snapshot)?;
    let mut upgraded_from = None;
    if version != archive::ARCHIVE_USER_VERSION {
        archive::upgrade_restore_candidate(snapshot)
            .map_err(|_| BackupError::Rejected("upgrade_failed"))?;
        crate::backup::schema::validate_schema(snapshot).map_err(|e| map_schema_error(&e))?;
        if read_user_version(snapshot)? != archive::ARCHIVE_USER_VERSION {
            return Err(BackupError::Rejected("upgrade_failed"));
        }
        upgraded_from = u32::try_from(version).ok();
    }
    let inspection = crate::backup::inspect::inspect(snapshot)
        .map_err(|_| BackupError::Rejected("snapshot_content"))?;
    Ok((inspection, upgraded_from))
}

fn map_schema_error(error: &BackupError) -> BackupError {
    match error {
        BackupError::Rejected(code) => BackupError::Rejected(code),
        _ => BackupError::Rejected("snapshot_schema"),
    }
}

/// 头部计数：有已保存方案的照片总数与已保存排版作品数。
fn count_catalog(snapshot: &Path) -> Result<(u64, u64), BackupError> {
    let conn = Connection::open_with_flags(
        snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BackupError::Rejected("snapshot_content"))?;
    let photos: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM (SELECT DISTINCT source_path, source_sha256 FROM photo_edit)",
            [],
            |row| row.get(0),
        )
        .map_err(|_| BackupError::Rejected("snapshot_content"))?;
    let works: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM layout_asset WHERE kind = 'work'",
            [],
            |row| row.get(0),
        )
        .map_err(|_| BackupError::Rejected("snapshot_content"))?;
    drop(conn);
    Ok((
        u64::try_from(photos).unwrap_or(0),
        u64::try_from(works).unwrap_or(0),
    ))
}

#[cfg(test)]
mod tests;

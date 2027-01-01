//! V3-26/2.2 · 目录包恢复预检与一次性确认票。
//!
//! 先验证实际格式与空间，把选择的内容读入目标卷私有暂存，逐条核验档库快照、清单与载荷：
//! 清单声明已携带的文件若未通过核验，整包失败；声明为外部或缺件的引用另显示状态。
//! 预检只产生展示摘要与一次性票；确认阶段只消费票指向的已验暂存，不重读用户选择路径。
//!
//! V4-02：预检同时在同一只读视图内按内容身份与稳定版本 ID 对比当前库，给出两边独有与
//! 已保存修订不同的版本、无法比较的范围，以及逐项依赖的名称、来源提示与受影响项。
//! 摘要绑定当前库已保存位置；确认切库时复验该位置，变化后需重新预检再确认。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use super::BundleError;
use super::manifest::DependencyKind;
use super::package::{BundleManifest, MANIFEST_FILE, PREFERENCES_FILE, SNAPSHOT_FILE};
use super::{apply, migration, provenance, rebind};
use crate::backup::{BackupError, switch};
use crate::error::ServiceError;

/// 单条载荷的核验状态（面向界面展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadCheck {
    /// 已随包携带且核验通过。
    Verified { path: String, bytes: u64 },
    /// 清单声明为外部引用，不随包携带。
    ExternalReference,
    /// 清单声明缺件。
    DeclaredMissing,
    /// 声明携带但核验失败（摘要不符或实际损坏）。
    Damaged,
}

/// 当前本机库相对候选快照的状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CurrentLibraryState {
    /// 本机还没有已保存档库（首次恢复）。
    Absent,
    /// 本机库可读；内容为已保存位置摘要。
    Present(String),
    /// 本机库存在但无法读取；不按空库比较。
    Unreadable(String),
}

impl CurrentLibraryState {
    /// 确认切库时复验：同一种状态且已保存位置一致。
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Absent, Self::Absent) | (Self::Unreadable(_), Self::Unreadable(_)) => true,
            (Self::Present(a), Self::Present(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
    }

    #[must_use]
    pub fn position(&self) -> Option<&str> {
        match self {
            Self::Present(position) => Some(position),
            Self::Absent | Self::Unreadable(_) => None,
        }
    }
}

/// 一条用于编辑差异摘要的版本记录（只含索引字段与展示字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantEntry {
    /// 照片内容身份（原片字节摘要）。
    pub content_sha256: String,
    /// 稳定版本 ID。
    pub variant_id: String,
    /// 仅用于展示。
    pub variant_name: String,
    pub revision: u64,
    pub revision_token: String,
    /// 仅用于展示。
    pub source_path: String,
}

/// 两边都存在但已保存修订不同的版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantChange {
    pub backup: VariantEntry,
    pub current: VariantEntry,
}

/// 无法比较的范围（旧格式缺身份或读取失败）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomparableRange {
    /// "backup" 或 "current"。
    pub side: &'static str,
    /// 稳定原因：`legacy_identity` / `legacy_schema` / `unreadable`。
    pub reason: &'static str,
    pub count: u64,
}

/// 整库恢复影响摘要。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RestoreImpact {
    /// 仅备份有的版本（恢复后出现的编辑）。
    pub backup_only: Vec<VariantEntry>,
    /// 仅当前库有的版本（恢复后从工作库移出）。
    pub current_only: Vec<VariantEntry>,
    /// 两边同内容同版本但已保存修订不同的版本。
    pub changed: Vec<VariantChange>,
    /// 两边已保存修订一致的版本数。
    pub same_count: u64,
    /// 无法比较的范围。
    pub incomparable: Vec<IncomparableRange>,
}

/// 逐项依赖明细：名称、来源提示、状态与受影响项（仅展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyDetail {
    pub kind: String,
    pub identity: String,
    pub name: String,
    pub source_hint: Option<String>,
    /// verified / external / missing / damaged。
    pub status: &'static str,
    /// 引用它的记录（table:row:role）。
    pub affected: Vec<String>,
}

/// 预检摘要，供界面逐条展示并一次性确认。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleCandidate {
    pub ticket: String,
    pub created_at: i64,
    pub db_version: u32,
    pub snapshot_digest: String,
    /// 当前档库记录数（来自快照 inspect），仅展示。
    pub variant_count: u64,
    pub project_count: u64,
    /// 照片来源数：按档库来源记录统计，含无编辑的来源。
    pub source_count: u64,
    pub checks: Vec<(String, PayloadCheck)>,
    /// 当前本机库状态；摘要据此绑定已保存位置。
    pub current_state: CurrentLibraryState,
    /// 备份与当前库的编辑差异及替换影响。
    pub impact: RestoreImpact,
    /// 逐项依赖明细。
    pub dependencies: Vec<DependencyDetail>,
    pub has_preferences: bool,
    /// V4-21/任务14：偏好可用性、摘要、可应用组与目标机待重设项。
    pub preferences_status: PreferenceStatusView,
    /// 固定影响说明：界面必须逐字展示。
    pub impact_notice: &'static str,
}

/// 恢复预检的偏好状态视图（独立于整库校验，单列展示并支持独立重试）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreferenceStatusView {
    /// `unavailable` / `ready` / `empty` / `damaged` / `unsupported_version`。
    pub status: String,
    pub reason: String,
    pub digest: String,
    pub groups: Vec<String>,
    /// 目标机必须自行重设的类别（路径授权、服务开关与凭据、缓存位置）。
    pub target_reset: Vec<String>,
}

/// 目标机待重设项（固定口径，不随包携带）。
#[must_use]
pub fn target_reset_categories() -> Vec<String> {
    vec![
        "原片与导出目录授权".to_string(),
        "缓存位置与机器路径".to_string(),
        "外部服务开关与凭据".to_string(),
    ]
}

fn inspect_preferences_status(
    manifest: &BundleManifest,
    staged: Option<&std::path::Path>,
) -> PreferenceStatusView {
    let mut view = PreferenceStatusView {
        status: "unavailable".to_string(),
        reason: String::new(),
        digest: String::new(),
        groups: Vec::new(),
        target_reset: target_reset_categories(),
    };
    if !manifest.has_preferences {
        return view;
    }
    let Some(path) = staged else {
        view.status = "damaged".to_string();
        view.reason = "preferences_missing".to_string();
        return view;
    };
    let Ok(bytes) = std::fs::read(path) else {
        view.status = "damaged".to_string();
        view.reason = "preferences_unreadable".to_string();
        return view;
    };
    view.digest = super::super::file_sha256_from_bytes(&bytes);
    if !manifest.preferences_digest.is_empty()
        && (bytes.len() as u64 != manifest.preferences_bytes
            || !view
                .digest
                .eq_ignore_ascii_case(&manifest.preferences_digest))
    {
        view.status = "damaged".to_string();
        view.reason = "preferences_corrupt".to_string();
        return view;
    }
    let Ok(text) = std::string::String::from_utf8(bytes) else {
        view.status = "damaged".to_string();
        view.reason = "preferences_unreadable".to_string();
        return view;
    };
    match super::preferences::MigratablePreferences::from_json(&text) {
        Ok(prefs) => {
            let mut groups: Vec<String> = prefs
                .values
                .keys()
                .filter_map(|key| crate::user_preferences::group_of_key(key))
                .map(str::to_string)
                .collect();
            if prefs.theme.is_some()
                || prefs.preferred_format.is_some()
                || prefs.export_format.is_some()
                || prefs.export_size.is_some()
                || !prefs.favorite_tools.is_empty()
                || !prefs.shortcuts.is_empty()
            {
                groups.push("legacy".to_string());
            }
            groups.sort();
            groups.dedup();
            view.groups.clone_from(&groups);
            view.status = if groups.is_empty() { "empty" } else { "ready" }.to_string();
        }
        Err(error) => {
            view.status = if format!("{error:?}").contains("preferences_version") {
                "unsupported_version".to_string()
            } else {
                "damaged".to_string()
            };
            view.reason = if view.status == "unsupported_version" {
                "preferences_version_unsupported".to_string()
            } else {
                "preferences_invalid".to_string()
            };
        }
    }
    view
}

/// 完整备份恢复的固定影响说明。
pub const IMPACT_NOTICE: &str = "整库替换全部本机已保存的编辑（含项目外编辑），不合并；备份之后的编辑和仅存在于本机的作品与素材会从恢复结果中移出；完成后应用退出，需重新打开。携带的原片放到你指定的 Finder 目录，未携带的依赖按身份重连。";

/// 一次性恢复票：绑定已验暂存、摘要与本次界面操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleTicket {
    pub id: String,
    pub created_at: i64,
    pub snapshot_digest: String,
    /// 校验通过的私有暂存快照路径。
    pub staged_snapshot: PathBuf,
    /// 已验证的载荷暂存目录（源为包内路径 → 暂存绝对位置）。
    pub staged_payload: Vec<(String, PathBuf)>,
    /// 偏好文件（如携带）。
    pub staged_preferences: Option<PathBuf>,
    pub issued_at_ms: u128,
    pub manifest: BundleManifest,
    /// 预检时的当前库状态；确认切库前复验同一已保存位置。
    pub current_state: CurrentLibraryState,
    /// 用户选择的来源包路径（仅提示，确认阶段不重读）。
    pub source_path: PathBuf,
}

/// 票有效期：超时后确认必须拒绝，用户需重新选择。
pub const TICKET_TTL: std::time::Duration = std::time::Duration::from_secs(180);

impl BundleTicket {
    #[must_use]
    pub fn is_expired(&self) -> bool {
        now_ms().saturating_sub(self.issued_at_ms) > TICKET_TTL.as_millis()
    }
}

#[must_use]
pub fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// 一次性票消费：ID 不符、过期或摘要不符都拒绝。
///
/// # Errors
///
/// 票缺失、过期或摘要不符返回 [`BundleError::Stale`]。
pub fn consume(
    ticket: Option<&BundleTicket>,
    id: &str,
    digest: &str,
) -> Result<BundleTicket, BundleError> {
    let ticket = ticket.ok_or(BundleError::Stale("no_ticket"))?;
    if ticket.id != id {
        return Err(BundleError::Stale("ticket_id"));
    }
    if ticket.is_expired() {
        return Err(BundleError::Stale("ticket_expired"));
    }
    if !ticket.snapshot_digest.eq_ignore_ascii_case(digest) {
        return Err(BundleError::Stale("ticket_digest"));
    }
    Ok(ticket.clone())
}

/// 预检选项：私有暂存目录与操作 ID 由调用方提供，便于仲裁与清理。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrecheckOptions {
    pub staging_dir: PathBuf,
    pub op_id: String,
    pub ticket_id: String,
    /// 当前本机库路径（不存在即视为首次恢复）。
    pub current_db: Option<PathBuf>,
}

/// 对一份目录包做只读预检，把已验内容拷入私有暂存并返回一次性票。
///
/// `candidate` 是用户选择的目录包；`staging_dir` 是目标卷私有暂存。逐项核验清单、快照与
/// 载荷；声明缺件与外部引用不阻断，声明携带但未通过核验的载荷使整包失败。
///
/// # Errors
///
/// 不是目录包、版本不兼容、清单非法、载荷损坏或快照摘要不符。
pub fn precheck(
    candidate: &Path,
    options: &PrecheckOptions,
) -> Result<(BundleCandidate, BundleTicket), BundleError> {
    // 1. 清单：实际格式与版本。
    if !candidate.is_dir() {
        return Err(BundleError::Incompatible("not_bundle_dir"));
    }
    let manifest_path = candidate.join(MANIFEST_FILE);
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .map_err(|_| BundleError::Incompatible("manifest_unreadable"))?;
    let manifest = BundleManifest::from_json(&manifest_text)
        .map_err(|e| BundleError::Incompatible(e.stage()))?;

    // 2. 暂存准备：本次操作独占子目录。
    std::fs::create_dir_all(&options.staging_dir)
        .map_err(|_| BundleError::Target("staging_dir"))?;
    let staging = options.staging_dir.join(&options.op_id);
    if staging.exists() {
        return Err(BundleError::Target("staging_exists"));
    }
    std::fs::create_dir_all(&staging).map_err(|_| BundleError::Target("staging_create"))?;

    let result = precheck_into(candidate, &staging, &manifest, options);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

fn precheck_into(
    candidate: &Path,
    staging: &Path,
    manifest: &BundleManifest,
    options: &PrecheckOptions,
) -> Result<(BundleCandidate, BundleTicket), BundleError> {
    // 快照：拷入暂存并核对字节摘要与长度。
    let snapshot_src = candidate.join(SNAPSHOT_FILE);
    let staged_snapshot = staging.join(SNAPSHOT_FILE);
    let (snapshot_digest, _) = copy_into(&snapshot_src, &staged_snapshot)?;
    if !snapshot_digest.eq_ignore_ascii_case(&manifest.snapshot_digest) {
        return Err(BundleError::Damaged("snapshot_digest"));
    }
    let actual_len = std::fs::metadata(&staged_snapshot)
        .map_err(|_| BundleError::Damaged("snapshot_meta"))?
        .len();
    if actual_len != manifest.snapshot_bytes {
        return Err(BundleError::Damaged("snapshot_length"));
    }

    // 快照结构与内容：schema + 关系检查；不可读/不兼容不激活。
    crate::backup::schema::validate_schema(&staged_snapshot)
        .map_err(|_| BundleError::Damaged("snapshot_schema"))?;
    let inspection = crate::backup::inspect::inspect(&staged_snapshot)
        .map_err(|_| BundleError::Damaged("snapshot_content"))?;

    // 载荷：逐项核验。声明携带的失败 → 整包失败；声明外部/缺件 → 记录状态。
    let mut staged_payload = Vec::new();
    let mut checks: Vec<(String, PayloadCheck)> = Vec::new();
    for entry in &manifest.payload {
        super::package::validate_payload_path(&entry.path)?;
        let src = candidate.join(&entry.path);
        let dest = staging.join(&entry.path);
        let (digest, bytes) =
            copy_into(&src, &dest).map_err(|_| BundleError::Damaged("payload_unreadable"))?;
        // V4-03：新包以真实文件字节摘要核对；旧包曾把合成素材的解码 content_id 记在
        // sha256 字段，保留按解码内容身份核实的兼容分支，避免旧包被误判损坏。
        let digest_ok = if entry.sha256.len() == 64 && !digest.eq_ignore_ascii_case(&entry.sha256) {
            super::apply::payload_kind(&entry.path) == Some("composition_asset")
                && std::fs::read(&dest)
                    .ok()
                    .and_then(|raw| crate::composition_asset::decode_content_id(&raw))
                    .is_some_and(|cid| cid.eq_ignore_ascii_case(&entry.sha256))
        } else {
            true
        };
        if bytes != entry.bytes || !digest_ok {
            checks.push((entry.path.clone(), PayloadCheck::Damaged));
            return Err(BundleError::Damaged("payload_digest"));
        }
        staged_payload.push((entry.path.clone(), dest));
        checks.push((
            entry.path.clone(),
            PayloadCheck::Verified {
                path: entry.path.clone(),
                bytes,
            },
        ));
    }
    for identity in &manifest.external {
        checks.push((identity.clone(), PayloadCheck::ExternalReference));
    }
    for identity in &manifest.missing {
        checks.push((identity.clone(), PayloadCheck::DeclaredMissing));
    }

    // 偏好：拷入暂存并单独判定可用性；损坏或版本未知不阻断整库预检。
    let staged_preferences = if manifest.has_preferences {
        let src = candidate.join(PREFERENCES_FILE);
        let dest = staging.join(PREFERENCES_FILE);
        copy_into(&src, &dest).ok().map(|_| dest)
    } else {
        None
    };
    let preferences_status = inspect_preferences_status(manifest, staged_preferences.as_deref());

    // 依赖明细与当前库对比：在一致只读视图里按内容身份与稳定版本 ID 配对比较索引列。
    let (dependencies, current_state, impact) =
        analyze_precheck(&staged_snapshot, manifest, &checks, options)?;

    let candidate_summary = BundleCandidate {
        ticket: options.ticket_id.clone(),
        created_at: manifest.created_at,
        db_version: manifest.db_version,
        snapshot_digest: manifest.snapshot_digest.clone(),
        variant_count: inspection.variant_count,
        project_count: inspection.project_count,
        source_count: inspection.source_count,
        checks,
        current_state: current_state.clone(),
        impact,
        dependencies,
        has_preferences: manifest.has_preferences,
        preferences_status,
        impact_notice: IMPACT_NOTICE,
    };
    let ticket = BundleTicket {
        id: options.ticket_id.clone(),
        created_at: manifest.created_at,
        snapshot_digest: manifest.snapshot_digest.clone(),
        staged_snapshot,
        staged_payload,
        staged_preferences,
        issued_at_ms: now_ms(),
        manifest: manifest.clone(),
        current_state,
        source_path: candidate.to_path_buf(),
    };
    Ok((candidate_summary, ticket))
}

/// 当前库状态：不存在视为首次恢复，读取失败不冒充空库。
#[must_use]
pub fn library_state(db: &Path) -> CurrentLibraryState {
    if !db.exists() {
        return CurrentLibraryState::Absent;
    }
    match read_index_view(db) {
        Ok(view) => CurrentLibraryState::Present(view.position),
        Err(error) => {
            CurrentLibraryState::Unreadable(format!("{}:{}", error.stable_code(), error.stage()))
        }
    }
}

/// 预检的依赖明细与当前库影响摘要（不解析文档正文、不解码照片或比较像素）。
fn analyze_precheck(
    snapshot: &Path,
    manifest: &BundleManifest,
    checks: &[(String, PayloadCheck)],
    options: &PrecheckOptions,
) -> Result<(Vec<DependencyDetail>, CurrentLibraryState, RestoreImpact), BundleError> {
    let dependency_manifest = super::manifest::collect(snapshot)
        .map_err(|_| BundleError::Damaged("dependency_manifest"))?;
    let dependencies = build_dependency_details(&dependency_manifest, manifest, checks);
    let backup_view = read_index_view(snapshot)?;
    let current_state = match options.current_db.as_deref() {
        Some(db) => library_state(db),
        None => CurrentLibraryState::Absent,
    };
    let current_view = match &current_state {
        CurrentLibraryState::Present(_) => options
            .current_db
            .as_deref()
            .and_then(|db| read_index_view(db).ok()),
        CurrentLibraryState::Absent | CurrentLibraryState::Unreadable(_) => None,
    };
    let impact = diff_views(
        &backup_view,
        current_view.as_ref(),
        matches!(current_state, CurrentLibraryState::Unreadable(_)),
    );
    Ok((dependencies, current_state, impact))
}

/// 只读索引视图：档库已保存位置的轻量摘要 + 版本索引列。
struct IndexView {
    position: String,
    variants: Vec<VariantEntry>,
    legacy_rows: u64,
}

/// 供确认切库后复验：同一路径按索引列计算已保存位置摘要（只读）。
///
/// # Errors
///
/// 档库不存在、不可读或索引查询失败。
pub fn saved_position(db: &Path) -> Result<String, BundleError> {
    read_index_view(db).map(|view| view.position)
}

fn open_read_only(db: &Path) -> Result<Connection, BundleError> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BundleError::Scan("index_open"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(2));
    Ok(conn)
}

/// 已保存位置摘要覆盖的可写内容索引列；只读索引字段，不解析文档正文与像素。
const POSITION_QUERIES: &[(&str, &str)] = &[
    (
        "photo_source",
        "SELECT source_id, source_path, source_sha256, current_variant_id \
         FROM photo_source ORDER BY source_id",
    ),
    (
        "photo_edit",
        "SELECT photo_id, source_id, source_path, source_sha256, variant_id, variant_name, \
                revision, revision_token, document_schema, updated_at \
         FROM photo_edit ORDER BY photo_id",
    ),
    (
        "preset",
        "SELECT preset_id, name, patch_format, length(patch), created_at \
         FROM preset ORDER BY preset_id",
    ),
    (
        "local_lut",
        "SELECT asset_id, name, content_sha256, interpretation, size_bytes, location, created_at \
         FROM local_lut ORDER BY asset_id",
    ),
    (
        "style_meta",
        "SELECT kind, resource_id, favorite, display_name, source_note, import_report, created_at \
         FROM style_meta ORDER BY kind, resource_id",
    ),
    (
        "person_mask",
        "SELECT object_id, schema, develop_key, content_id, mapping_version, created_at \
         FROM person_mask ORDER BY object_id",
    ),
    (
        "skin_mask",
        "SELECT object_id, schema, develop_key, content_id, mapping_version, result_version, \
                created_at FROM skin_mask ORDER BY object_id",
    ),
    (
        "warp_object",
        "SELECT object_id, schema, interpretation, develop_key, content_id, created_at \
         FROM warp_object ORDER BY object_id",
    ),
    (
        "makeup_mask",
        "SELECT object_id, schema, develop_key, lip_content_id, blush_content_id, mapping_version, \
                result_version, created_at FROM makeup_mask ORDER BY object_id",
    ),
    (
        "auto_mask",
        "SELECT object_id, kind, schema, develop_key, content_id, mapping_version, result_version, \
                created_at FROM auto_mask ORDER BY object_id",
    ),
    (
        "range_object",
        "SELECT object_id, kind, schema, source_hex, content_id, geometry_interpretation, \
                object_version, created_at FROM range_object ORDER BY object_id",
    ),
    (
        "depth_object",
        "SELECT object_id, version, interpretation, source_hex, content_hex, cells, created_at \
         FROM depth_object ORDER BY object_id",
    ),
    (
        "project",
        "SELECT project_id, display_name, root_path, last_member_id, binding_generation, \
                state_generation, opened_at FROM project ORDER BY project_id",
    ),
    (
        "project_member",
        "SELECT project_id, member_id, ordinal, path_bytes, expected_sha256, display_name, \
                rel_path, starred FROM project_member ORDER BY project_id, member_id",
    ),
    (
        "edit_step",
        "SELECT step_id, variant_id, ordinal, revision, document_schema, content_key, \
                length(document), created_at FROM edit_step ORDER BY variant_id, step_id",
    ),
    (
        "history_position",
        "SELECT variant_id, current_step_id, length(undo_stack), length(redo_stack), next_step, \
                revision, revision_token, updated_at FROM history_position ORDER BY variant_id",
    ),
    (
        "save_point",
        "SELECT point_id, variant_id, name, step_id, created_at FROM save_point ORDER BY point_id",
    ),
    (
        "pair_group",
        "SELECT pair_id, raw_path, raw_sha256, jpeg_path, jpeg_sha256, shared_flag, edit_source, \
                revision, created_at FROM pair_group ORDER BY pair_id",
    ),
    (
        "pair_exclusion",
        "SELECT raw_sha256, jpeg_sha256, created_at FROM pair_exclusion \
         ORDER BY raw_sha256, jpeg_sha256",
    ),
    (
        "photo_mark",
        "SELECT path_bytes, source_sha256, flag, revision, updated_at FROM photo_mark \
         ORDER BY path_bytes, source_sha256",
    ),
    (
        "mark_undo",
        "SELECT scope, length(payload), created_at FROM mark_undo ORDER BY scope",
    ),
    (
        "photo_set",
        "SELECT set_id, display_name, revision, per_page, aspect_mode, target_ratio, \
                preview_mode, last_member_id, created_at, updated_at FROM photo_set ORDER BY set_id",
    ),
    (
        "photo_set_member",
        "SELECT set_id, member_id, ordinal, path_bytes, expected_sha256, display_name, variant_id, \
                rel_path, preview_cx, preview_cy FROM photo_set_member ORDER BY set_id, member_id",
    ),
    (
        "sync_undo",
        "SELECT batch_id, length(payload), created_at FROM sync_undo ORDER BY batch_id",
    ),
    (
        "export_queue",
        "SELECT batch_id, state, length(payload), created_at, updated_at FROM export_queue \
         ORDER BY batch_id",
    ),
    (
        "layout_asset",
        "SELECT asset_id, kind, display_name, revision, revision_token, document_schema, engine, \
                content_key, updated_at FROM layout_asset ORDER BY asset_id",
    ),
    (
        "layout_step",
        "SELECT step_id, asset_id, ordinal, revision, document_schema, engine, content_key, \
                created_at FROM layout_step ORDER BY asset_id, step_id",
    ),
    (
        "layout_position",
        "SELECT asset_id, current_step_id, length(undo_stack), length(redo_stack), next_step, \
                revision, updated_at FROM layout_position ORDER BY asset_id",
    ),
    (
        "layout_ticket",
        "SELECT batch_id, state, length(payload), created_at, updated_at FROM layout_ticket \
         ORDER BY batch_id",
    ),
    (
        "layout_batch_draft",
        "SELECT draft_id, template_id, template_revision, revision, length(payload), created_at, \
                updated_at FROM layout_batch_draft ORDER BY draft_id",
    ),
    (
        "layout_confirmed_document",
        "SELECT content_id, variant_id, revision, document_schema, length(document), created_at \
         FROM layout_confirmed_document ORDER BY content_id, variant_id, revision",
    ),
    (
        "generative_config",
        "SELECT service, enabled, model, updated_at FROM generative_config ORDER BY service",
    ),
    (
        "generative_object",
        "SELECT object_id, kind, width, height, chunks_x, chunks_y, content_id, provider, model, \
                request_id, created_at FROM generative_object ORDER BY object_id",
    ),
    (
        "generative_chunk",
        "SELECT object_id, chunk_x, chunk_y, codec, raw_len, length(data) FROM generative_chunk \
         ORDER BY object_id, chunk_x, chunk_y",
    ),
];

fn hash_cell(hasher: &mut Sha256, value: rusqlite::types::ValueRef<'_>) {
    use rusqlite::types::ValueRef;
    match value {
        ValueRef::Null => hasher.update([0_u8]),
        ValueRef::Integer(number) => {
            hasher.update([1_u8]);
            hasher.update(number.to_le_bytes());
        }
        ValueRef::Real(number) => {
            hasher.update([2_u8]);
            hasher.update(number.to_bits().to_le_bytes());
        }
        ValueRef::Text(bytes) => {
            hasher.update([3_u8]);
            hasher.update(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
            hasher.update(bytes);
        }
        ValueRef::Blob(bytes) => {
            hasher.update([4_u8]);
            hasher.update(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
            hasher.update(bytes);
        }
    }
}

fn table_has_column(conn: &Connection, table: &str, column: &str) -> bool {
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info({table})")) else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) else {
        return false;
    };
    rows.filter_map(Result::ok).any(|name| name == column)
}

/// 旧结构（v15/v16）的组图表缺预览列，按迁移后的等价缺省投影：旧组预览模式为
/// `pages`、成员取景居中（NULL）。这样恢复前后位置摘要一致，也不会把新列误判为缺失表。
fn legacy_position_projection(conn: &Connection, table: &str) -> Option<&'static str> {
    if table != "photo_set" && table != "photo_set_member" {
        return None;
    }
    if table == "photo_set" {
        if table_has_column(conn, "photo_set", "preview_mode") {
            return None;
        }
        return Some(
            "SELECT set_id, display_name, revision, per_page, aspect_mode, target_ratio, \
                    'pages', last_member_id, created_at, updated_at FROM photo_set ORDER BY set_id",
        );
    }
    if table_has_column(conn, "photo_set_member", "preview_cx")
        && table_has_column(conn, "photo_set_member", "preview_cy")
    {
        return None;
    }
    Some(
        "SELECT set_id, member_id, ordinal, path_bytes, expected_sha256, display_name, variant_id, \
                rel_path, NULL, NULL FROM photo_set_member ORDER BY set_id, member_id",
    )
}

fn saved_position_in(conn: &Connection) -> Result<String, &'static str> {
    let mut hasher = Sha256::new();
    for (table, sql) in POSITION_QUERIES {
        hasher.update(b"table:");
        hasher.update(table.as_bytes());
        let projected = legacy_position_projection(conn, table);
        let Ok(mut stmt) = conn.prepare(projected.unwrap_or(sql)) else {
            // 旧结构缺表：用明显标记保留版本边界，不把缺表当成空表。
            hasher.update(b":missing");
            continue;
        };
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).map_err(|_| "position_query")?;
        loop {
            let row = rows.next().map_err(|_| "position_row")?;
            let Some(row) = row else { break };
            hasher.update(b"row");
            for index in 0..columns {
                let value = row.get_ref(index).map_err(|_| "position_cell")?;
                hash_cell(&mut hasher, value);
            }
        }
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

/// 读取挂载指针的轻量索引视图：位置摘要 + 版本索引列 + 无法比较的旧格式行数。
fn read_index_view(db: &Path) -> Result<IndexView, BundleError> {
    let conn = open_read_only(db)?;
    let tx = conn
        .unchecked_transaction()
        .map_err(|_| BundleError::Scan("index_tx"))?;
    let position = saved_position_in(&tx).map_err(BundleError::Scan)?;
    let mut variants = Vec::new();
    let mut legacy_rows = 0_u64;
    {
        let prepared = tx.prepare(
            "SELECT source_sha256, variant_id, variant_name, revision, revision_token, source_path \
             FROM photo_edit ORDER BY photo_id",
        );
        if let Ok(mut stmt) = prepared {
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<Vec<u8>>>(5)?,
                    ))
                })
                .map_err(|_| BundleError::Scan("index_query"))?;
            for row in rows {
                let (sha, variant_id, variant_name, revision, token, source_path) =
                    row.map_err(|_| BundleError::Scan("index_row"))?;
                let sha = sha.unwrap_or_default().to_ascii_lowercase();
                let variant_id = variant_id.unwrap_or_default();
                let token = token.unwrap_or_default();
                if sha.is_empty() || variant_id.is_empty() || token.is_empty() {
                    legacy_rows += 1;
                    continue;
                }
                let source_path = source_path
                    .map(|bytes| {
                        PathBuf::from(std::ffi::OsStr::from_bytes(&bytes))
                            .to_string_lossy()
                            .to_string()
                    })
                    .unwrap_or_default();
                variants.push(VariantEntry {
                    content_sha256: sha,
                    variant_id,
                    variant_name: variant_name.unwrap_or_default(),
                    revision: u64::try_from(revision.unwrap_or(0)).unwrap_or(0),
                    revision_token: token,
                    source_path,
                });
            }
        } else {
            // 更早结构没有稳定版本 ID 列：整表列为无法比较，不猜配对。
            let count: i64 = tx
                .query_row("SELECT COUNT(*) FROM photo_edit", [], |row| row.get(0))
                .map_err(|_| BundleError::Scan("index_legacy"))?;
            legacy_rows = u64::try_from(count).unwrap_or(0);
        }
    }
    tx.commit().map_err(|_| BundleError::Scan("index_end"))?;
    Ok(IndexView {
        position,
        variants,
        legacy_rows,
    })
}

fn sort_variants(entries: &mut [VariantEntry]) {
    entries.sort_by(|a, b| {
        (&a.content_sha256, &a.variant_id).cmp(&(&b.content_sha256, &b.variant_id))
    });
}

/// 对比备份与当前视图：配对键为内容身份 + 稳定版本 ID，修订以 `revision_token` 比较。
fn diff_views(
    backup: &IndexView,
    current: Option<&IndexView>,
    current_unreadable: bool,
) -> RestoreImpact {
    let mut impact = RestoreImpact::default();
    if backup.legacy_rows > 0 {
        impact.incomparable.push(IncomparableRange {
            side: "backup",
            reason: "legacy_identity",
            count: backup.legacy_rows,
        });
    }
    let Some(current) = current else {
        impact.backup_only.clone_from(&backup.variants);
        sort_variants(&mut impact.backup_only);
        if current_unreadable {
            impact.incomparable.push(IncomparableRange {
                side: "current",
                reason: "unreadable",
                count: 0,
            });
        }
        return impact;
    };
    if current.legacy_rows > 0 {
        impact.incomparable.push(IncomparableRange {
            side: "current",
            reason: "legacy_identity",
            count: current.legacy_rows,
        });
    }
    let key = |entry: &VariantEntry| (entry.content_sha256.clone(), entry.variant_id.clone());
    let backup_map: BTreeMap<(String, String), &VariantEntry> =
        backup.variants.iter().map(|v| (key(v), v)).collect();
    let current_map: BTreeMap<(String, String), &VariantEntry> =
        current.variants.iter().map(|v| (key(v), v)).collect();
    for (k, backup_entry) in &backup_map {
        match current_map.get(k) {
            None => impact.backup_only.push((*backup_entry).clone()),
            Some(current_entry) => {
                if current_entry
                    .revision_token
                    .eq_ignore_ascii_case(&backup_entry.revision_token)
                {
                    impact.same_count += 1;
                } else {
                    impact.changed.push(VariantChange {
                        backup: (*backup_entry).clone(),
                        current: (*current_entry).clone(),
                    });
                }
            }
        }
    }
    for (k, current_entry) in &current_map {
        if !backup_map.contains_key(k) {
            impact.current_only.push((*current_entry).clone());
        }
    }
    sort_variants(&mut impact.backup_only);
    sort_variants(&mut impact.current_only);
    impact.changed.sort_by(|a, b| {
        (&a.backup.content_sha256, &a.backup.variant_id)
            .cmp(&(&b.backup.content_sha256, &b.backup.variant_id))
    });
    impact
}

/// 把快照归集的依赖与清单里的核验状态合并成逐项明细（名称与提示只用于展示）。
fn build_dependency_details(
    dependencies: &super::manifest::DependencyManifest,
    manifest: &BundleManifest,
    checks: &[(String, PayloadCheck)],
) -> Vec<DependencyDetail> {
    let verified_paths: BTreeSet<&str> = checks
        .iter()
        .filter(|(_, check)| matches!(check, PayloadCheck::Verified { .. }))
        .map(|(path, _)| path.as_str())
        .collect();
    let mut verified: BTreeSet<String> = BTreeSet::new();
    for entry in &manifest.payload {
        if verified_paths.contains(entry.path.as_str()) {
            verified.insert(entry.sha256.to_ascii_lowercase());
        }
    }
    let missing: BTreeSet<String> = manifest
        .missing
        .iter()
        .map(|identity| identity.to_ascii_lowercase())
        .collect();
    dependencies
        .dependencies
        .iter()
        .map(|dep| {
            let key = dep.identity.to_ascii_lowercase();
            let status = if verified.contains(&key) {
                "verified"
            } else if missing.contains(&key) {
                "missing"
            } else {
                // 外部引用（原片未携带、字体、模型、生成对象本体随快照走）。
                "external"
            };
            let hint_path = dep
                .location_hint
                .as_ref()
                .map(|bytes| PathBuf::from(std::ffi::OsStr::from_bytes(bytes)));
            let source_hint = hint_path
                .as_ref()
                .map(|path| path.to_string_lossy().to_string())
                .filter(|text| !text.is_empty());
            let name = hint_path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().to_string())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| dep.identity.chars().take(16).collect());
            let affected = dep
                .referenced_by
                .iter()
                .map(|reference| {
                    format!("{}:{}:{}", reference.table, reference.row, reference.role)
                })
                .collect();
            DependencyDetail {
                kind: dep.kind.as_str().to_string(),
                identity: dep.identity.clone(),
                name,
                source_hint,
                status,
                affected,
            }
        })
        .collect()
}

/// 拷入暂存并同时计算摘要，返回 (小写十六进制摘要, 字节数)。
fn copy_into(src: &Path, dest: &Path) -> Result<(String, u64), BundleError> {
    use sha2::{Digest, Sha256};
    let mut input = std::fs::File::open(src).map_err(|_| BundleError::Damaged("copy_open"))?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|_| BundleError::Target("copy_dir"))?;
    }
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|_| BundleError::Target("copy_create"))?;
    let mut hasher = Sha256::new();
    let mut bytes = 0_u64;
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        let n = input
            .read(&mut buf)
            .map_err(|_| BundleError::Damaged("copy_read"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|_| BundleError::Damaged("copy_write"))?;
        bytes = bytes
            .checked_add(n as u64)
            .ok_or(BundleError::Damaged("copy_overflow"))?;
    }
    out.sync_all()
        .map_err(|_| BundleError::Damaged("copy_sync"))?;
    let mut hex = String::with_capacity(64);
    for b in hasher.finalize() {
        let _ = write!(hex, "{b:02x}");
    }
    Ok((hex, bytes))
}

use std::io::{Read, Write};

/// 稳定序列化候选摘要，供界面展示。
///
/// # Errors
///
/// 序列化失败（当前定义下不会发生）。
pub fn candidate_to_json(candidate: &BundleCandidate) -> Result<String, BundleError> {
    let mut checks = Vec::new();
    for (identity, status) in &candidate.checks {
        let (kind, detail) = match status {
            PayloadCheck::Verified { path, bytes } => (
                "verified",
                format!(
                    "{{\"path\":\"{}\",\"bytes\":{}}}",
                    super::package::escape_for_json(path),
                    bytes
                ),
            ),
            PayloadCheck::ExternalReference => ("external", "{}".to_string()),
            PayloadCheck::DeclaredMissing => ("missing", "{}".to_string()),
            PayloadCheck::Damaged => ("damaged", "{}".to_string()),
        };
        checks.push(format!(
            "{{\"identity\":\"{}\",\"kind\":\"{}\",\"detail\":{}}}",
            super::package::escape_for_json(identity),
            kind,
            detail
        ));
    }
    let current_state = match &candidate.current_state {
        CurrentLibraryState::Absent => "{\"kind\":\"absent\"}".to_string(),
        CurrentLibraryState::Present(position) => format!(
            "{{\"kind\":\"present\",\"position\":\"{}\"}}",
            super::package::escape_for_json(position)
        ),
        CurrentLibraryState::Unreadable(reason) => format!(
            "{{\"kind\":\"unreadable\",\"reason\":\"{}\"}}",
            super::package::escape_for_json(reason)
        ),
    };
    let impact = impact_to_json(&candidate.impact);
    let dependencies: Vec<String> = candidate
        .dependencies
        .iter()
        .map(|dep| {
            let hint = dep.source_hint.as_ref().map_or_else(
                || "null".to_string(),
                |hint| format!("\"{}\"", super::package::escape_for_json(hint)),
            );
            let affected: Vec<String> = dep
                .affected
                .iter()
                .map(|item| format!("\"{}\"", super::package::escape_for_json(item)))
                .collect();
            format!(
                "{{\"kind\":\"{}\",\"identity\":\"{}\",\"name\":\"{}\",\"sourceHint\":{},\"status\":\"{}\",\"affected\":[{}]}}",
                super::package::escape_for_json(&dep.kind),
                super::package::escape_for_json(&dep.identity),
                super::package::escape_for_json(&dep.name),
                hint,
                dep.status,
                affected.join(",")
            )
        })
        .collect();
    Ok(format!(
        "{{\"ticket\":\"{}\",\"createdAt\":{},\"dbVersion\":{},\"snapshotDigest\":\"{}\",\"variantCount\":{},\"projectCount\":{},\"sourceCount\":{},\"checks\":[{}],\"currentState\":{},\"impact\":{},\"dependencies\":[{}],\"hasPreferences\":{},\"impactNotice\":\"{}\"}}",
        super::package::escape_for_json(&candidate.ticket),
        candidate.created_at,
        candidate.db_version,
        candidate.snapshot_digest,
        candidate.variant_count,
        candidate.project_count,
        candidate.source_count,
        checks.join(","),
        current_state,
        impact,
        dependencies.join(","),
        candidate.has_preferences,
        super::package::escape_for_json(candidate.impact_notice),
    ))
}

fn variant_to_json(entry: &VariantEntry) -> String {
    format!(
        "{{\"contentSha256\":\"{}\",\"variantId\":\"{}\",\"variantName\":\"{}\",\"revision\":{},\"revisionToken\":\"{}\",\"sourcePath\":\"{}\"}}",
        super::package::escape_for_json(&entry.content_sha256),
        super::package::escape_for_json(&entry.variant_id),
        super::package::escape_for_json(&entry.variant_name),
        entry.revision,
        super::package::escape_for_json(&entry.revision_token),
        super::package::escape_for_json(&entry.source_path),
    )
}

fn impact_to_json(impact: &RestoreImpact) -> String {
    let list = |entries: &[VariantEntry]| -> String {
        entries
            .iter()
            .map(variant_to_json)
            .collect::<Vec<_>>()
            .join(",")
    };
    let backup_only = list(&impact.backup_only);
    let current_only = list(&impact.current_only);
    let changed: Vec<String> = impact
        .changed
        .iter()
        .map(|change| {
            format!(
                "{{\"backup\":{},\"current\":{}}}",
                variant_to_json(&change.backup),
                variant_to_json(&change.current)
            )
        })
        .collect();
    let incomparable: Vec<String> = impact
        .incomparable
        .iter()
        .map(|range| {
            format!(
                "{{\"side\":\"{}\",\"reason\":\"{}\",\"count\":{}}}",
                range.side, range.reason, range.count
            )
        })
        .collect();
    format!(
        "{{\"backupOnly\":[{}],\"currentOnly\":[{}],\"changed\":[{}],\"sameCount\":{},\"incomparable\":[{}]}}",
        backup_only,
        current_only,
        changed.join(","),
        impact.same_count,
        incomparable.join(",")
    )
}

/// 恢复计划落地的一份已验载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    pub target: PathBuf,
    pub staged: PathBuf,
    pub expected: String,
}

/// 装配好的完整恢复输入：候选副本、原片重绑定与载荷计划（尚未触碰活动档库）。
#[derive(Debug, Clone)]
pub struct RestoreAssembly {
    pub op_id: String,
    pub workspace: PathBuf,
    pub data_root: PathBuf,
    pub candidate_path: PathBuf,
    pub candidate_sha: String,
    pub rebound_rows: u64,
    /// 写入候选档库的迁移暂停批次数（无待续队列为 0，但仍记录恢复身份）。
    pub migration_batches: usize,
    pub plans: Vec<PlannedFile>,
    /// 与 `plans` 对齐：目标已存在同摘要文件（复用，不发布）。
    pub reused: Vec<bool>,
}

impl RestoreAssembly {
    fn cleanup_candidate_copy(&self, staged_snapshot: &Path) {
        if self.candidate_path != staged_snapshot {
            let _ = std::fs::remove_file(&self.candidate_path);
        }
    }
}

/// 在私有暂存上装配恢复候选：原片重绑定、载荷落点与目标占用预检；不碰活动档库。
///
/// # Errors
///
/// 原片目录非法、依赖定位缺失、目标冲突、重绑定或暂存失败。
#[allow(
    clippy::too_many_lines,
    reason = "按原片、受管素材与占用预检顺序装配一次恢复输入"
)]
pub fn assemble_restore(
    ticket: &BundleTicket,
    op_id: &str,
    workspace: &Path,
    data_root: &Path,
    originals_dir: Option<&Path>,
) -> Result<RestoreAssembly, ServiceError> {
    let manifest = super::manifest::collect(&ticket.staged_snapshot)?;
    let mut original_paths: BTreeMap<String, Vec<Vec<u8>>> = BTreeMap::new();
    for dep in &manifest.dependencies {
        if dep.kind == DependencyKind::Original
            && let Some(hint) = &dep.location_hint
        {
            original_paths
                .entry(dep.identity.clone())
                .or_default()
                .push(hint.clone());
        }
    }
    let mut plans: Vec<PlannedFile> = Vec::new();
    let mut mappings: Vec<rebind::OriginalMapping> = Vec::new();
    let mut seen_targets: BTreeSet<PathBuf> = BTreeSet::new();
    for (rel, staged) in &ticket.staged_payload {
        let Some(kind) = apply::payload_kind(rel) else {
            continue;
        };
        let entry = ticket
            .manifest
            .payload
            .iter()
            .find(|e| &e.path == rel)
            .ok_or(ServiceError::Fault("bundle.payload_entry"))?;
        let identity = entry.sha256.clone();
        match kind {
            "original" => {
                let Some(dir) = originals_dir else {
                    return Err(ServiceError::Fault("bundle.originals_dir_required"));
                };
                if dir.exists() && !dir.is_dir() {
                    return Err(ServiceError::Fault("bundle.originals_dir_invalid"));
                }
                std::fs::create_dir_all(dir)
                    .map_err(|_| ServiceError::Fault("bundle.originals_dir_invalid"))?;
                // 档库记录规范路径：恢复落点同样取规范路径，重开后按同一身份接回。
                let dir = std::fs::canonicalize(dir)
                    .map_err(|_| ServiceError::Fault("bundle.originals_dir_invalid"))?;
                let old_paths = original_paths.get(&identity).cloned().unwrap_or_default();
                // FIX10：同字节的两张独立照片可共享包内载荷，但恢复后的档库按 (路径, 摘要)
                // 区分绑定；每个旧路径各得一个独立落点，绝不把两条来源并到同一路径。
                let mut old_paths = old_paths;
                if old_paths.is_empty() {
                    old_paths.push(Vec::new());
                }
                for (index, old) in old_paths.into_iter().enumerate() {
                    let dest = (index..10_000_usize)
                        .find_map(|step| {
                            let candidate =
                                rebind::plan_original_destination(&dir, &identity, &old, step);
                            if seen_targets.contains(&candidate) {
                                return None;
                            }
                            if !candidate.exists()
                                || apply::file_sha256(&candidate)
                                    .is_some_and(|h| h.eq_ignore_ascii_case(&identity))
                            {
                                Some(candidate)
                            } else {
                                None
                            }
                        })
                        .ok_or(ServiceError::Fault("bundle.originals_target"))?;
                    if !old.is_empty() {
                        mappings.push(rebind::OriginalMapping {
                            old_path: old,
                            sha256: identity.clone(),
                            new_path: apply::native_path_bytes(&dest),
                            verified: true,
                        });
                    }
                    if seen_targets.insert(dest.clone()) {
                        plans.push(PlannedFile {
                            target: dest,
                            staged: staged.clone(),
                            expected: identity.clone(),
                        });
                    }
                }
            }
            "lut" => {
                let hints: Vec<Vec<u8>> = manifest
                    .dependencies
                    .iter()
                    .filter(|d| d.kind == DependencyKind::Lut && d.identity == identity)
                    .filter_map(|d| d.location_hint.clone())
                    .collect();
                if hints.is_empty() {
                    return Err(ServiceError::Fault("bundle.lut_location"));
                }
                for hint in hints {
                    // LUT 索引位置相对工作区（LutLibrary 根），恢复到同一布局。
                    let Some(target) = apply::safe_relative_target(workspace, &hint) else {
                        return Err(ServiceError::Fault("bundle.lut_location"));
                    };
                    if seen_targets.insert(target.clone()) {
                        plans.push(PlannedFile {
                            target,
                            staged: staged.clone(),
                            expected: identity.clone(),
                        });
                    }
                }
            }
            "composition_asset" => {
                let raw = std::fs::read(staged)
                    .map_err(|_| ServiceError::Fault("bundle.payload_staged"))?;
                let legacy = crate::composition_asset::decode_content_id(&raw);
                let complete = crate::composition_asset::decode_managed_content_id(&raw);
                let dependency = manifest
                    .dependencies
                    .iter()
                    .find(|dependency| {
                        dependency.kind == DependencyKind::CompositionAsset
                            && legacy
                                .iter()
                                .chain(complete.iter())
                                .any(|id| id.eq_ignore_ascii_case(&dependency.identity))
                    })
                    .ok_or(ServiceError::Fault("bundle.asset_location"))?;
                let name = format!(
                    "{}.png",
                    dependency.identity.chars().take(24).collect::<String>()
                );
                let target = data_root.join("composition-assets").join(name);
                let expected = apply::file_sha256(staged)
                    .ok_or(ServiceError::Fault("bundle.payload_staged"))?;
                if seen_targets.insert(target.clone()) {
                    plans.push(PlannedFile {
                        target,
                        staged: staged.clone(),
                        expected,
                    });
                }
            }
            "version_snapshot" => {
                let raw = std::fs::read(staged)
                    .map_err(|_| ServiceError::Fault("bundle.payload_staged"))?;
                let object = manifest
                    .dependencies
                    .iter()
                    .find(|dependency| {
                        dependency.kind == DependencyKind::VersionSnapshot
                            && crate::version_snapshot::snapshot_bytes_match_identity(
                                &raw,
                                &dependency.identity,
                            )
                    })
                    .and_then(|dependency| dependency.location_hint.as_ref())
                    .map(|hint| {
                        std::ffi::OsStr::from_bytes(hint)
                            .to_string_lossy()
                            .to_string()
                    })
                    .ok_or(ServiceError::Fault("bundle.snapshot_location"))?;
                if object.is_empty() || object.contains('/') || object.contains("..") {
                    return Err(ServiceError::Fault("bundle.snapshot_location"));
                }
                let target = data_root
                    .join("version-snapshots")
                    .join(format!("{object}.bin"));
                let expected = apply::file_sha256(staged)
                    .ok_or(ServiceError::Fault("bundle.payload_staged"))?;
                if seen_targets.insert(target.clone()) {
                    plans.push(PlannedFile {
                        target,
                        staged: staged.clone(),
                        expected,
                    });
                }
            }
            _ => {}
        }
    }

    // 候选库重绑定：在私有副本上按 (旧路径, 摘要) 精确迁移，保留来源身份与修订。
    let (rebound_rows, candidate_path) = if mappings.is_empty() {
        (0_u64, ticket.staged_snapshot.clone())
    } else {
        let staging = workspace.join("backup-staging");
        std::fs::create_dir_all(&staging).map_err(|_| ServiceError::Fault("bundle.staging"))?;
        let rebound = staging.join(format!("rebound-{op_id}.sqlite3"));
        std::fs::copy(&ticket.staged_snapshot, &rebound)
            .map_err(|_| ServiceError::Fault("bundle.rebind_copy"))?;
        match rebind::rebind_originals(&rebound, &mappings) {
            Ok(report) => (report.total_rows(), rebound),
            Err(error) => {
                let _ = std::fs::remove_file(&rebound);
                return Err(ServiceError::from(error));
            }
        }
    };
    // V4-02：旧包（v15）先在私有候选中升级到当前结构并复核；任何失败都清理私有副本。
    if let Err(error) = crate::archive::upgrade_restore_candidate(&candidate_path) {
        if candidate_path != ticket.staged_snapshot {
            let _ = std::fs::remove_file(&candidate_path);
        }
        return Err(ServiceError::Archive(error));
    }
    if let Err(error) = crate::backup::schema::validate_schema(&candidate_path) {
        if candidate_path != ticket.staged_snapshot {
            let _ = std::fs::remove_file(&candidate_path);
        }
        return Err(ServiceError::Backup(error));
    }
    // V4-02：恢复候选复用同一清理规则（含重绑定副本与旧包），在计算切换身份前清除
    // 机器级服务启用状态；源库与目标机钥匙串不受影响。
    if let Err(error) = super::scrub_service_state(&candidate_path) {
        if candidate_path != ticket.staged_snapshot {
            let _ = std::fs::remove_file(&candidate_path);
        }
        return Err(ServiceError::from(error));
    }
    // V4-02：在候选私有副本上写入本次恢复身份与逐批暂停分类（旧授权失效）；无待续队列也记身份。
    let migration_batches =
        match migration::write_restore_state(&candidate_path, workspace, op_id, "pub-mig") {
            Ok(count) => count,
            Err(error) => {
                if candidate_path != ticket.staged_snapshot {
                    let _ = std::fs::remove_file(&candidate_path);
                }
                return Err(ServiceError::from(error));
            }
        };
    // 候选改动已提交，再计算切库用的身份（准备与安装都认这份最终副本）。
    let candidate_sha =
        crate::backup::file_sha256(&candidate_path).map_err(ServiceError::Backup)?;

    // 目标占用预检：同摘要复用，异内容拒绝（发布前发现，不产生任何可见文件）。
    let mut reused = Vec::with_capacity(plans.len());
    for plan in &plans {
        let reuse = if plan.target.exists() {
            let existing = apply::file_sha256(&plan.target)
                .ok_or(ServiceError::Fault("bundle.target_conflict"))?;
            if !existing.eq_ignore_ascii_case(&plan.expected) {
                if candidate_path != ticket.staged_snapshot {
                    let _ = std::fs::remove_file(&candidate_path);
                }
                return Err(ServiceError::Fault("bundle.target_conflict"));
            }
            true
        } else {
            false
        };
        reused.push(reuse);
    }
    Ok(RestoreAssembly {
        op_id: op_id.to_string(),
        workspace: workspace.to_path_buf(),
        data_root: data_root.to_path_buf(),
        candidate_path,
        candidate_sha,
        rebound_rows,
        migration_batches,
        plans,
        reused,
    })
}

/// 完整恢复可注入的中断点（测试脚手架模拟强杀与同进程故障；生产路径全为 `None`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreBreakpoint {
    /// 切库准备记录落盘之后、归属登记之前。
    AfterPrepare,
    /// 归属记录登记之后、首份载荷发布之前。
    AfterProvenance,
    /// 载荷发布成功但创建归属尚未落盘。
    AfterPublishBeforeAttribution,
    /// 候选已安装、提交收尾之前。
    AfterInstall,
    /// 提交与归属标记完成之后。
    AfterCommit,
}

/// 完整恢复的中断／故障注入钩子。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RestoreHooks {
    /// 命中即 `abort()`（子进程模拟强杀，重启后由启动裁决恢复）。
    pub break_at: Option<RestoreBreakpoint>,
    /// 命中返回可报告失败（同进程故障注入，验证中止清理与旧服务恢复）。
    pub fail_at: Option<RestoreBreakpoint>,
}

impl RestoreHooks {
    fn hit(self, point: RestoreBreakpoint, fault: &'static str) -> Result<(), ServiceError> {
        if self.fail_at == Some(point) {
            return Err(ServiceError::Fault(fault));
        }
        if self.break_at == Some(point) {
            std::process::abort();
        }
        Ok(())
    }
}

/// 持锁安装的终态，供服务决定恢复旧服务还是保留门槛。
#[derive(Debug)]
pub enum InstallOutcome {
    /// 候选已安装并提交，归属已标记提交。
    Committed {
        published_files: usize,
        reused_files: usize,
        migration_batches: usize,
    },
    /// 安装前失败：旧库未动，本次载荷与记录已回收，可重新接回旧库。
    Aborted(ServiceError),
    /// 已尝试安装但结果未定或留下待裁决记录：保留记录与文件，交由启动裁决／重新检查。
    Pending(ServiceError),
}

/// 无已接档库时在持锁下处理旧库 WAL 并关闭连接（首次恢复无库则跳过）。
///
/// # Errors
///
/// 旧库无法 checkpoint 或关闭。
pub fn prepare_db_for_install(db: &Path) -> Result<(), ServiceError> {
    if !db.exists() {
        return Ok(());
    }
    let conn = Connection::open(db).map_err(|_| {
        ServiceError::Archive(crate::archive::ArchiveError::Write("checkpoint_open"))
    })?;
    let busy: (i32, i32, i32) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|_| ServiceError::Archive(crate::archive::ArchiveError::Write("checkpoint")))?;
    if busy.0 != 0 {
        return Err(ServiceError::Archive(crate::archive::ArchiveError::Write(
            "checkpoint_busy",
        )));
    }
    conn.close().map_err(|_| {
        ServiceError::Archive(crate::archive::ArchiveError::Write("checkpoint_close"))
    })?;
    Ok(())
}

fn abort_install(
    assembly: &RestoreAssembly,
    ticket: &BundleTicket,
    published: &[(PathBuf, String)],
    error: ServiceError,
) -> InstallOutcome {
    for (path, sha) in published {
        if apply::file_sha256(path).as_deref() == Some(sha.as_str()) {
            let _ = std::fs::remove_file(path);
        }
    }
    provenance::clear(&assembly.workspace);
    let _ = switch::abort_prepared(&assembly.workspace, &assembly.op_id);
    assembly.cleanup_candidate_copy(&ticket.staged_snapshot);
    InstallOutcome::Aborted(error)
}

/// 持锁下完成完整恢复：复验已保存位置 → 切库准备与已验回退件 → 登记归属 → 发布载荷
/// → 安装并提交候选。调用方已封门排空、停止保存线程并在同一 `workspace.lock` 下关闭旧库。
#[allow(
    clippy::too_many_lines,
    reason = "恢复装配按准备、归属、发布、安装与提交的固定次序集中在一处便于审计"
)]
#[must_use]
pub fn install_locked(
    assembly: &RestoreAssembly,
    ticket: &BundleTicket,
    db_path: &Path,
    hooks: &RestoreHooks,
) -> InstallOutcome {
    let workspace = assembly.workspace.as_path();
    // 1) 复验预检绑定的已保存位置（封门排空、checkpoint／关连接之后）。
    let actual_state = library_state(db_path);
    if !ticket.current_state.matches(&actual_state) {
        assembly.cleanup_candidate_copy(&ticket.staged_snapshot);
        return InstallOutcome::Aborted(ServiceError::Backup(BackupError::Stale("impact_changed")));
    }
    // 2) 记录可信的旧库身份；首次恢复记录经核实的无旧库状态。
    let had_original = db_path.exists();
    let original_sha = if had_original {
        match crate::backup::file_sha256(db_path) {
            Ok(sha) => Some(sha),
            Err(error) => {
                assembly.cleanup_candidate_copy(&ticket.staged_snapshot);
                return InstallOutcome::Aborted(ServiceError::Backup(error));
            }
        }
    } else {
        None
    };
    let plan = switch::SwitchPlan {
        op_id: assembly.op_id.clone(),
        workspace_dir: workspace.to_path_buf(),
        staged_snapshot: assembly.candidate_path.clone(),
        candidate_sha: assembly.candidate_sha.clone(),
        had_original,
        original_sha: original_sha.clone(),
        checkpoint_verified: true,
    };
    // 3) 切库准备与已验回退件先落盘（prepare 不碰档库位）。
    if let Err(error) = switch::prepare(&plan) {
        let _ = switch::abort_prepared(workspace, &assembly.op_id);
        assembly.cleanup_candidate_copy(&ticket.staged_snapshot);
        return InstallOutcome::Aborted(ServiceError::Backup(error));
    }
    if let Err(error) = hooks.hit(RestoreBreakpoint::AfterPrepare, "restore.after_prepare") {
        return abort_install(assembly, ticket, &[], error);
    }
    // 4) 同一操作 ID 登记候选、回退件、实际卷与载荷计划之后才发布。
    let mut record = provenance::RestoreProvenance {
        schema: provenance::PROVENANCE_SCHEMA,
        op_id: assembly.op_id.clone(),
        candidate_sha: assembly.candidate_sha.clone(),
        committed: false,
        had_original: Some(had_original),
        original_sha: original_sha.clone(),
        files: assembly
            .plans
            .iter()
            .enumerate()
            .map(|(index, planned)| provenance::PublishedFile {
                path: planned.target.to_string_lossy().to_string(),
                sha256: planned.expected.clone(),
                attribution: if assembly.reused[index] {
                    provenance::FileAttribution::Reused
                } else {
                    provenance::FileAttribution::Planned
                },
                volume: provenance::anchor_for(&planned.target),
            })
            .collect(),
        volumes_online: true,
        cleanup_pending: false,
    };
    if let Err(error) = provenance::write(workspace, &record) {
        return abort_install(assembly, ticket, &[], ServiceError::from(error));
    }
    if let Err(error) = hooks.hit(
        RestoreBreakpoint::AfterProvenance,
        "restore.after_provenance",
    ) {
        return abort_install(assembly, ticket, &[], error);
    }
    // 5) 无覆盖发布载荷；逐项补记实际创建归属（未补记前崩溃的文件按计划项保留）。
    let mut published: Vec<(PathBuf, String)> = Vec::new();
    let mut record_dirty = false;
    for (index, planned) in assembly.plans.iter().enumerate() {
        if assembly.reused[index] {
            continue;
        }
        match apply::publish_file_no_overwrite(&planned.staged, &planned.target, &planned.expected)
        {
            Ok(true) => published.push((planned.target.clone(), planned.expected.clone())),
            Ok(false) => {
                if let Some(entry) = record.files.get_mut(index) {
                    entry.attribution = provenance::FileAttribution::Reused;
                    record_dirty = true;
                }
            }
            Err(code) => {
                return abort_install(assembly, ticket, &published, ServiceError::Fault(code));
            }
        }
    }
    for (path, _) in &published {
        let text = path.to_string_lossy();
        if let Some(entry) = record.files.iter_mut().find(|file| file.path == text) {
            entry.attribution = provenance::FileAttribution::CreatedByUs;
            record_dirty = true;
        }
    }
    if let Err(error) = hooks.hit(
        RestoreBreakpoint::AfterPublishBeforeAttribution,
        "restore.after_publish",
    ) {
        return abort_install(assembly, ticket, &published, error);
    }
    if record_dirty && let Err(error) = provenance::write(workspace, &record) {
        return abort_install(assembly, ticket, &published, ServiceError::from(error));
    }
    // 5.5) 换代：整库替换/回退后在候选库更新档库实例代号；随快照带来的旧代回执只作历史。
    if let Ok(conn) = rusqlite::Connection::open(&assembly.candidate_path) {
        let _ = crate::archive::selective_store::ensure_schema(&conn);
        let _ = crate::archive::selective_store::rotate_instance(&conn);
    }
    // 6) 安装并提交候选；安装之后的结果一律保留记录交由启动裁决处理。
    match switch::install(&plan, &switch::SwitchHooks::default()) {
        Ok(switch::SwitchOutcome::Committed) => {
            if let Err(error) = hooks.hit(RestoreBreakpoint::AfterInstall, "restore.after_install")
            {
                return InstallOutcome::Pending(error);
            }
            if let Err(error) = switch::finish(&plan) {
                return InstallOutcome::Pending(ServiceError::Backup(error));
            }
            if let Err(error) = provenance::mark_committed(workspace) {
                return InstallOutcome::Pending(ServiceError::from(error));
            }
            if let Err(error) = hooks.hit(RestoreBreakpoint::AfterCommit, "restore.after_commit") {
                return InstallOutcome::Pending(error);
            }
            let published_files = record
                .files
                .iter()
                .filter(|file| file.attribution == provenance::FileAttribution::CreatedByUs)
                .count();
            let reused_files = record
                .files
                .iter()
                .filter(|file| file.attribution == provenance::FileAttribution::Reused)
                .count();
            InstallOutcome::Committed {
                published_files,
                reused_files,
                migration_batches: assembly.migration_batches,
            }
        }
        Ok(switch::SwitchOutcome::PendingDecision) => InstallOutcome::Pending(
            ServiceError::Backup(BackupError::Undecidable("switch_pending")),
        ),
        Ok(switch::SwitchOutcome::RolledBack) => InstallOutcome::Pending(ServiceError::Backup(
            BackupError::Undecidable("switch_rolled_back"),
        )),
        Err(error) => InstallOutcome::Pending(ServiceError::Backup(error)),
    }
}

/// 启动或「重新检查」的恢复裁决结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootOutcome {
    /// 完成了一次恢复交接（提交落实或回退）。
    pub recovered: bool,
    /// 本次回退到了旧库。
    pub rolled_back: bool,
    /// 回退成功但仍有清理待办（记录保留，下次复查）。
    pub cleanup_pending: bool,
}

/// 启动裁决受阻的原因与涉及位置（供界面展示与「重新检查」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootBlock {
    pub stage: &'static str,
    pub code: &'static str,
    pub locations: Vec<String>,
}

fn boot_block(stage: &'static str, code: &'static str, locations: Vec<String>) -> BootBlock {
    BootBlock {
        stage,
        code,
        locations,
    }
}

fn library_locations(workspace_dir: &Path) -> Vec<String> {
    vec![
        workspace_dir.to_string_lossy().to_string(),
        workspace_dir
            .join(crate::archive::DB_FILE_NAME)
            .to_string_lossy()
            .to_string(),
        workspace_dir
            .join(".c29-restore")
            .to_string_lossy()
            .to_string(),
    ]
}

fn file_digest_lower(path: &Path) -> Option<String> {
    crate::backup::file_sha256(path)
        .ok()
        .map(|sha| sha.to_ascii_lowercase())
}

/// 启动或「重新检查」：在调用方持有的工作区独占锁内裁决恢复归属并落实提交或回退。
/// 提交路径保留已发布载荷并清除归属记录；回退路径只回收本次实际创建、卷锚点匹配且
/// 内容未改的文件；不可裁决时保留两份库与全部记录并返回受阻原因。
///
/// # Errors
///
/// 记录冲突、身份无法核对、必要卷不可用等不可裁决情况；此时不改动档库与记录。
pub fn adjudicate_boot(workspace_dir: &Path) -> Result<BootOutcome, BootBlock> {
    let db = workspace_dir.join(crate::archive::DB_FILE_NAME);
    let locations = || library_locations(workspace_dir);
    let phase = switch::resolve_on_boot(workspace_dir)
        .map_err(|error| boot_block("restore", error.stage(), locations()))?;
    let record = provenance::read(workspace_dir)
        .map_err(|_| boot_block("restore", "provenance_unreadable", locations()))?;
    match phase {
        switch::BootPhase::Undecidable => {
            Err(boot_block("restore", "switch_undecidable", locations()))
        }
        switch::BootPhase::None => adjudicate_without_switch(workspace_dir, record, &db),
        switch::BootPhase::Done | switch::BootPhase::CommitVisible => {
            adjudicate_committed(workspace_dir, phase, record.as_ref(), &db)
        }
        switch::BootPhase::Prepared | switch::BootPhase::RolledBack => {
            adjudicate_rollback(workspace_dir, phase, record.as_ref(), &db)
        }
    }
}

fn adjudicate_committed(
    workspace_dir: &Path,
    phase: switch::BootPhase,
    record: Option<&provenance::RestoreProvenance>,
    db: &Path,
) -> Result<BootOutcome, BootBlock> {
    let locations = || library_locations(workspace_dir);
    let plan = switch::plan_from_prepare(workspace_dir)
        .ok_or_else(|| boot_block("restore", "prepare_missing", locations()))?;
    if file_digest_lower(db).as_deref() != Some(plan.candidate_sha.as_str()) {
        return Err(boot_block("restore", "commit_identity", locations()));
    }
    if phase == switch::BootPhase::CommitVisible {
        switch::commit_visible_finish(workspace_dir)
            .map_err(|error| boot_block("restore", error.stage(), locations()))?;
    }
    if let Some(record) = record {
        if record.op_id != plan.op_id
            || !record
                .candidate_sha
                .eq_ignore_ascii_case(&plan.candidate_sha)
        {
            return Err(boot_block("restore", "record_conflict", locations()));
        }
        if let Some(had) = record.had_original
            && had != plan.had_original
        {
            return Err(boot_block("restore", "record_conflict", locations()));
        }
        // 已提交：保留已发布载荷，缺失的外部原片或素材按原有重连入口处理。
    }
    provenance::clear(workspace_dir);
    switch::archive_settled(workspace_dir, &plan.op_id)
        .map_err(|error| boot_block("restore", error.stage(), locations()))?;
    Ok(BootOutcome {
        recovered: true,
        rolled_back: false,
        cleanup_pending: false,
    })
}

fn adjudicate_rollback(
    workspace_dir: &Path,
    phase: switch::BootPhase,
    record: Option<&provenance::RestoreProvenance>,
    db: &Path,
) -> Result<BootOutcome, BootBlock> {
    let locations = || library_locations(workspace_dir);
    let plan = switch::plan_from_prepare(workspace_dir)
        .ok_or_else(|| boot_block("restore", "prepare_missing", locations()))?;
    if let Some(record) = record {
        if record.op_id != plan.op_id
            || !record
                .candidate_sha
                .eq_ignore_ascii_case(&plan.candidate_sha)
        {
            return Err(boot_block("restore", "record_conflict", locations()));
        }
        if let Some(had) = record.had_original
            && had != plan.had_original
        {
            return Err(boot_block("restore", "record_conflict", locations()));
        }
        // 旧记录缺旧库身份时只用同一操作的可信准备记录补证；已有则必须一致。
        if let (Some(record_sha), Some(plan_sha)) =
            (record.original_sha.as_deref(), plan.original_sha.as_deref())
            && !record_sha.eq_ignore_ascii_case(plan_sha)
        {
            return Err(boot_block("restore", "record_conflict", locations()));
        }
        // 必要卷不可用或卷身份不符：不清理、不回退、不接库，保留全部记录待重查。
        let mismatches = record.volume_mismatches();
        if !mismatches.is_empty() {
            let involved: Vec<String> = mismatches.iter().map(|file| file.path.clone()).collect();
            return Err(boot_block("restore", "volume_unavailable", involved));
        }
    }
    // 旧库仍可核实，或候选已安装且已验回退件可装回；否则不可裁决。
    let db_sha = file_digest_lower(db);
    let old_visible = match (&plan.original_sha, &db_sha) {
        (Some(original), Some(actual)) => actual.eq_ignore_ascii_case(original),
        (None, None) => true,
        _ => false,
    };
    let candidate_visible = db_sha
        .as_deref()
        .is_some_and(|actual| actual.eq_ignore_ascii_case(&plan.candidate_sha));
    if !old_visible && !candidate_visible {
        return Err(boot_block("restore", "identity_unverifiable", locations()));
    }
    if phase == switch::BootPhase::Prepared {
        switch::rollback(&plan, &switch::SwitchHooks::default())
            .map_err(|error| boot_block("restore", error.stage(), locations()))?;
    }
    // 回退后再次核对旧库身份（首次恢复则确认无库）。
    let after = file_digest_lower(db);
    let rolled_back = match (&plan.original_sha, &after) {
        (Some(original), Some(actual)) => actual.eq_ignore_ascii_case(original),
        (None, None) => true,
        _ => false,
    };
    if !rolled_back {
        return Err(boot_block("restore", "rollback_identity", locations()));
    }
    let cleanup_pending = if let Some(record) = record {
        reclaim_uncommitted(workspace_dir, record)
            .map_err(|_| boot_block("restore", "provenance_write", locations()))?
    } else {
        false
    };
    if cleanup_pending {
        // 回退已验证成功，可接回旧库；待办与证据保留供复查，切库记录暂不归档。
        return Ok(BootOutcome {
            recovered: true,
            rolled_back: true,
            cleanup_pending: true,
        });
    }
    provenance::clear(workspace_dir);
    switch::archive_settled(workspace_dir, &plan.op_id)
        .map_err(|error| boot_block("restore", error.stage(), locations()))?;
    Ok(BootOutcome {
        recovered: true,
        rolled_back: true,
        cleanup_pending: false,
    })
}

fn adjudicate_without_switch(
    workspace_dir: &Path,
    record: Option<provenance::RestoreProvenance>,
    db: &Path,
) -> Result<BootOutcome, BootBlock> {
    let locations = || library_locations(workspace_dir);
    let Some(record) = record else {
        return Ok(BootOutcome {
            recovered: false,
            rolled_back: false,
            cleanup_pending: false,
        });
    };
    let db_sha = file_digest_lower(db);
    if record.committed {
        if db_sha
            .as_deref()
            .is_none_or(|actual| !actual.eq_ignore_ascii_case(&record.candidate_sha))
        {
            return Err(boot_block("restore", "commit_identity", locations()));
        }
        provenance::clear(workspace_dir);
        return Ok(BootOutcome {
            recovered: true,
            rolled_back: false,
            cleanup_pending: false,
        });
    }
    // 没有活动切库记录且未提交：旧库仍在原位，可见库不得是候选。
    if db_sha
        .as_deref()
        .is_some_and(|actual| actual.eq_ignore_ascii_case(&record.candidate_sha))
    {
        return Err(boot_block("restore", "record_conflict", locations()));
    }
    if let (Some(true), Some(original)) = (record.had_original, record.original_sha.as_deref())
        && db_sha
            .as_deref()
            .is_none_or(|actual| !actual.eq_ignore_ascii_case(original))
    {
        return Err(boot_block("restore", "identity_unverifiable", locations()));
    }
    let mismatches = record.volume_mismatches();
    if !mismatches.is_empty() {
        let involved: Vec<String> = mismatches.iter().map(|file| file.path.clone()).collect();
        return Err(boot_block("restore", "volume_unavailable", involved));
    }
    let pending = reclaim_uncommitted(workspace_dir, &record)
        .map_err(|_| boot_block("restore", "provenance_write", locations()))?;
    if pending {
        return Ok(BootOutcome {
            recovered: true,
            rolled_back: true,
            cleanup_pending: true,
        });
    }
    provenance::clear(workspace_dir);
    Ok(BootOutcome {
        recovered: true,
        rolled_back: true,
        cleanup_pending: false,
    })
}

/// 回退清理：只回收本次实际创建、仍与登记摘要一致的文件；复用项、计划项与用户改动过的
/// 文件保持原样并视为已核对。清理暂时失败时写回剩余待办并返回 `true`。
fn reclaim_uncommitted(
    workspace_dir: &Path,
    record: &provenance::RestoreProvenance,
) -> Result<bool, BundleError> {
    let mut pending = Vec::new();
    for file in &record.files {
        if file.attribution != provenance::FileAttribution::CreatedByUs {
            continue;
        }
        let unchanged = apply::file_sha256(Path::new(&file.path))
            .is_some_and(|digest| digest.eq_ignore_ascii_case(&file.sha256));
        if !unchanged {
            continue;
        }
        if std::fs::remove_file(&file.path).is_err() {
            pending.push(file.clone());
        }
    }
    if pending.is_empty() {
        return Ok(false);
    }
    let mut updated = record.clone();
    updated.files = pending;
    updated.cleanup_pending = true;
    provenance::write(workspace_dir, &updated)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::backup::bundle::package::{BUNDLE_FORMAT_VERSION, PayloadEntry};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-restore-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn minimal_db(path: &Path) {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA user_version=15;
             CREATE TABLE photo_source (source_id INTEGER PRIMARY KEY, source_path BLOB, source_sha256 TEXT, current_variant_id TEXT DEFAULT '');
             CREATE TABLE photo_edit (photo_id INTEGER PRIMARY KEY, source_id INTEGER, source_path BLOB, source_sha256 TEXT, variant_id TEXT, variant_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, image_versions TEXT, document TEXT, updated_at INTEGER);
             CREATE TABLE preset (preset_id INTEGER, name TEXT, patch_format INTEGER, patch TEXT, created_at INTEGER);
             CREATE TABLE local_lut (asset_id TEXT, name TEXT, content_sha256 TEXT, interpretation TEXT, size_bytes INTEGER, location TEXT, created_at INTEGER);
             CREATE TABLE warp_object (object_id TEXT, schema INTEGER, interpretation INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, person_object_id TEXT, person_content_id TEXT, content_id TEXT, object_json TEXT, created_at INTEGER);
             CREATE TABLE person_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, provider_version TEXT, os_version TEXT, samples BLOB, created_at INTEGER);
             CREATE TABLE skin_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, person_object_id TEXT, person_content_id TEXT, samples BLOB, exclusion BLOB, created_at INTEGER);
             CREATE TABLE makeup_mask (object_id TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, lip_content_id TEXT, blush_content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, person_object_id TEXT, person_content_id TEXT, person_range_id TEXT, interpretation INTEGER, lip_samples BLOB, blush_samples BLOB, lip_exclusion BLOB, blush_exclusion BLOB, created_at INTEGER);
             CREATE TABLE auto_mask (object_id TEXT, kind TEXT, schema INTEGER, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, mapping_version INTEGER, result_version INTEGER, provider_version TEXT, os_version TEXT, samples BLOB, created_at INTEGER);
             CREATE TABLE range_object (object_id TEXT, kind TEXT, schema INTEGER, source_hex TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, width INTEGER, height INTEGER, content_id TEXT, geometry_interpretation INTEGER, object_version INTEGER, samples BLOB, created_at INTEGER);
             CREATE TABLE depth_object (object_id TEXT, version INTEGER, interpretation INTEGER, model_signature TEXT, source_hex TEXT, develop_key TEXT, source_w INTEGER, source_h INTEGER, rect TEXT, content_hex TEXT, cells INTEGER, raster BLOB, created_at INTEGER);
             CREATE TABLE project (project_id TEXT, display_name TEXT, root_path BLOB, last_member_id TEXT, binding_generation INTEGER, state_generation INTEGER, opened_at INTEGER);
             CREATE TABLE project_member (project_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, rel_path BLOB, starred INTEGER);
             CREATE TABLE edit_step (step_id TEXT, variant_id TEXT, ordinal INTEGER, revision INTEGER, document_schema INTEGER, image_versions TEXT, document TEXT, content_key TEXT, created_at INTEGER);
             CREATE TABLE history_position (variant_id TEXT, current_step_id TEXT, undo_stack TEXT, redo_stack TEXT, next_step INTEGER, revision INTEGER, revision_token TEXT, updated_at INTEGER);
             CREATE TABLE save_point (point_id TEXT, variant_id TEXT, name TEXT, step_id TEXT, created_at INTEGER);
             CREATE TABLE pair_group (pair_id TEXT, raw_path BLOB, raw_sha256 TEXT, jpeg_path BLOB, jpeg_sha256 TEXT, shared_flag INTEGER, edit_source TEXT, revision INTEGER, created_at INTEGER);
             CREATE TABLE pair_exclusion (raw_sha256 TEXT, jpeg_sha256 TEXT, created_at INTEGER);
             CREATE TABLE photo_mark (path_bytes BLOB, source_sha256 TEXT, flag INTEGER, revision INTEGER, updated_at INTEGER);
             CREATE TABLE mark_undo (scope TEXT, payload TEXT, created_at INTEGER);
             CREATE TABLE photo_set (set_id TEXT, display_name TEXT, revision INTEGER, per_page INTEGER, aspect_mode TEXT, target_ratio TEXT, last_member_id TEXT, created_at INTEGER, updated_at INTEGER);
             CREATE TABLE photo_set_member (set_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, variant_id TEXT, rel_path BLOB);
             CREATE TABLE sync_undo (batch_id TEXT, payload TEXT, created_at INTEGER);
             CREATE TABLE export_queue (batch_id TEXT, payload TEXT, state TEXT, created_at INTEGER, updated_at INTEGER);
             CREATE TABLE layout_asset (asset_id TEXT, kind TEXT, display_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, engine TEXT, document TEXT, content_key TEXT, view_state TEXT, created_at INTEGER, updated_at INTEGER);
             CREATE TABLE layout_step (step_id TEXT, asset_id TEXT, ordinal INTEGER, revision INTEGER, document_schema INTEGER, engine TEXT, document TEXT, content_key TEXT, created_at INTEGER);
             CREATE TABLE layout_position (asset_id TEXT, current_step_id TEXT, undo_stack TEXT, redo_stack TEXT, next_step INTEGER, revision INTEGER, updated_at INTEGER);
             CREATE TABLE layout_ticket (batch_id TEXT, payload TEXT, state TEXT, created_at INTEGER, updated_at INTEGER);
             CREATE TABLE layout_batch_draft (draft_id TEXT, template_id TEXT, template_revision INTEGER, revision INTEGER, payload TEXT, created_at INTEGER, updated_at INTEGER);
             CREATE TABLE layout_confirmed_document (content_id TEXT, variant_id TEXT, revision INTEGER, document_schema INTEGER, document TEXT, created_at INTEGER);
             CREATE TABLE generative_config (service TEXT, enabled INTEGER, model TEXT, updated_at INTEGER);
             CREATE TABLE generative_object (object_id TEXT, kind TEXT, width INTEGER, height INTEGER, chunk_size INTEGER, chunks_x INTEGER, chunks_y INTEGER, pixel_format TEXT, content_id TEXT, provider TEXT, model TEXT, request_id TEXT, provenance TEXT, created_at INTEGER);
             CREATE TABLE generative_chunk (object_id TEXT, chunk_x INTEGER, chunk_y INTEGER, codec TEXT, raw_len INTEGER, data BLOB);
             CREATE TABLE style_meta (kind TEXT, resource_id TEXT, favorite INTEGER, display_name TEXT, source_note TEXT, import_report TEXT, created_at INTEGER);",
        )
        .unwrap();
        drop(conn);
    }

    struct Fixture {
        bundle: PathBuf,
        staging: PathBuf,
        snapshot_digest: String,
    }

    fn fixture(tag: &str) -> Fixture {
        let dir = temp(tag);
        let bundle = dir.join("backup.bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        let db = bundle.join(SNAPSHOT_FILE);
        minimal_db(&db);
        let digest = super::super::super::file_sha256(&db).unwrap();
        let bytes = std::fs::metadata(&db).unwrap().len();
        let manifest = BundleManifest {
            format: BUNDLE_FORMAT_VERSION,
            created_at: 100,
            snapshot_digest: digest.clone(),
            snapshot_bytes: bytes,
            db_version: 15,
            payload: vec![],
            external: vec!["ext-identity".to_string()],
            missing: vec!["miss-identity".to_string()],
            has_preferences: false,
            preferences_bytes: 0,
            preferences_digest: String::new(),
        };
        std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
        Fixture {
            bundle,
            staging: temp(&format!("{tag}-stage")),
            snapshot_digest: digest,
        }
    }

    fn options(f: &Fixture, id: &str) -> PrecheckOptions {
        PrecheckOptions {
            staging_dir: f.staging.clone(),
            op_id: format!("op-{id}"),
            ticket_id: format!("t-{id}"),
            current_db: None,
        }
    }

    #[test]
    fn precheck_valid_bundle_issues_ticket() {
        let f = fixture("valid");
        let o = options(&f, "valid");
        let (candidate, ticket) = precheck(&f.bundle, &o).unwrap();
        assert_eq!(candidate.snapshot_digest, f.snapshot_digest);
        assert!(
            candidate
                .checks
                .iter()
                .any(|(_, c)| *c == PayloadCheck::ExternalReference)
        );
        assert!(
            candidate
                .checks
                .iter()
                .any(|(_, c)| *c == PayloadCheck::DeclaredMissing)
        );
        assert_eq!(ticket.snapshot_digest, f.snapshot_digest);
        assert!(ticket.staged_snapshot.exists());
        let json = candidate_to_json(&candidate).unwrap();
        assert!(json.contains("\"ticket\":\"t-valid\""));
        assert!(json.contains("\"kind\":\"external\""));
    }

    #[test]
    fn damaged_snapshot_is_rejected() {
        let f = fixture("damage");
        // 篡改快照一个字节，摘要不符。
        let db = f.bundle.join(SNAPSHOT_FILE);
        let mut bytes = std::fs::read(&db).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xFF;
        std::fs::write(&db, bytes).unwrap();
        let o = options(&f, "damage");
        assert_eq!(
            precheck(&f.bundle, &o).unwrap_err(),
            BundleError::Damaged("snapshot_digest")
        );
    }

    #[test]
    fn non_bundle_directory_is_incompatible() {
        let dir = temp("notbundle");
        let o = PrecheckOptions {
            staging_dir: dir.join("stage"),
            op_id: "op".into(),
            ticket_id: "t".into(),
            current_db: None,
        };
        // 普通目录没有清单，按清单不可读拒绝；非目录路径按 not_bundle_dir 拒绝。
        assert_eq!(
            precheck(&dir, &o).unwrap_err(),
            BundleError::Incompatible("manifest_unreadable")
        );
        let file = dir.join("plain.txt");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(
            precheck(&file, &o).unwrap_err(),
            BundleError::Incompatible("not_bundle_dir")
        );
    }

    #[test]
    fn declared_payload_mismatch_fails_whole_bundle() {
        let f = fixture("payload");
        // 在清单里声明一个载荷，但包内缺失该文件。
        let manifest_path = f.bundle.join(MANIFEST_FILE);
        let mut manifest =
            BundleManifest::from_json(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
        manifest.payload.push(PayloadEntry {
            path: "payload/lut-0000".into(),
            bytes: 4,
            sha256: f.snapshot_digest.clone(),
        });
        std::fs::write(&manifest_path, manifest.to_json().unwrap()).unwrap();
        let o = options(&f, "payload");
        assert_eq!(
            precheck(&f.bundle, &o).unwrap_err(),
            BundleError::Damaged("payload_unreadable")
        );
    }

    #[test]
    fn ticket_consume_rejects_mismatch_and_expiry() {
        let f = fixture("ticket");
        let o = options(&f, "ticket");
        let (_c, ticket) = precheck(&f.bundle, &o).unwrap();
        assert_eq!(
            consume(Some(&ticket), "t-ticket", &f.snapshot_digest)
                .unwrap()
                .id,
            ticket.id
        );
        assert!(consume(Some(&ticket), "wrong", &f.snapshot_digest).is_err());
        let expired = BundleTicket {
            issued_at_ms: now_ms() - TICKET_TTL.as_millis() - 1000,
            ..ticket.clone()
        };
        assert_eq!(
            consume(Some(&expired), "t-ticket", &f.snapshot_digest).unwrap_err(),
            BundleError::Stale("ticket_expired")
        );
    }

    fn fixture_with_snapshot(tag: &str, setup: impl FnOnce(&Connection)) -> Fixture {
        let dir = temp(tag);
        let bundle = dir.join("backup.bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        let db = bundle.join(SNAPSHOT_FILE);
        minimal_db(&db);
        {
            let conn = Connection::open(&db).unwrap();
            setup(&conn);
        }
        let digest = super::super::super::file_sha256(&db).unwrap();
        let bytes = std::fs::metadata(&db).unwrap().len();
        let manifest = BundleManifest {
            format: BUNDLE_FORMAT_VERSION,
            created_at: 100,
            snapshot_digest: digest.clone(),
            snapshot_bytes: bytes,
            db_version: 15,
            payload: vec![],
            external: vec!["ext-identity".to_string()],
            missing: vec!["miss-identity".to_string()],
            has_preferences: false,
            preferences_bytes: 0,
            preferences_digest: String::new(),
        };
        std::fs::write(bundle.join(MANIFEST_FILE), manifest.to_json().unwrap()).unwrap();
        Fixture {
            bundle,
            staging: temp(&format!("{tag}-stage")),
            snapshot_digest: digest,
        }
    }

    fn insert_edit(
        conn: &Connection,
        id: i64,
        sha: &str,
        variant_id: &str,
        variant_name: &str,
        revision: i64,
        token: &str,
    ) {
        let versions = serde_json::json!({
            "engine": lumicraft_core::GENERATIVE_ENGINE_VERSION,
            "source_interpretation": "1",
            "raw_mapping": null,
            "codec_policy": "2",
        })
        .to_string();
        let schema = i64::from(lumicraft_core::GENERATIVE_DOCUMENT_SCHEMA_VERSION);
        conn.execute(
            "INSERT INTO photo_edit (photo_id, source_id, source_path, source_sha256, variant_id, \
             variant_name, revision, revision_token, document_schema, image_versions, document, updated_at) \
             VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '', 0)",
            rusqlite::params![
                id,
                format!("/photos/{sha}.jpg").into_bytes(),
                sha,
                variant_id,
                variant_name,
                revision,
                token,
                schema,
                versions
            ],
        )
        .unwrap();
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "一个预检场景贯穿差异、依赖明细、JSON 与位置失效复验"
    )]
    fn precheck_reports_edit_diff_dependencies_and_incomparable() {
        let f = fixture_with_snapshot("impact", |conn| {
            // 来源计数含无编辑的来源。
            conn.execute(
                "INSERT INTO photo_source (source_id, source_path, source_sha256, current_variant_id) \
                 VALUES (1, X'2f61', 'sha-same', 'v-same'), (2, X'2f62', 'sha-source-only', '')",
                [],
            )
            .unwrap();
            insert_edit(conn, 1, "sha-same", "v-same", "同修订", 2, "token-same");
            insert_edit(
                conn,
                2,
                "sha-changed",
                "v-changed",
                "两边修订不同",
                3,
                "token-backup",
            );
            insert_edit(conn, 3, "sha-only-b", "v-only-b", "仅备份", 1, "token-b");
            insert_edit(conn, 4, "sha-legacy", "", "旧格式", 1, "");
            // 缺失依赖：本地 LUT 索引引用了清单中声明缺件的身份。
            conn.execute(
                "INSERT INTO local_lut (asset_id, name, content_sha256, interpretation, size_bytes, location, created_at) \
                 VALUES ('l1', '缺失LUT', 'miss-identity', 'srgb', 10, 'local-luts/l1/v1.lut', 0)",
                [],
            )
            .unwrap();
        });
        let current_db = f.staging.join("current.sqlite3");
        minimal_db(&current_db);
        {
            let conn = Connection::open(&current_db).unwrap();
            conn.execute(
                "INSERT INTO photo_source (source_id, source_path, source_sha256, current_variant_id) \
                 VALUES (1, X'2f61', 'sha-same', 'v-same')",
                [],
            )
            .unwrap();
            insert_edit(&conn, 1, "sha-same", "v-same", "同修订", 2, "token-same");
            // 同数字异修订：修订号同为 3，但 revision_token 不同。
            insert_edit(
                &conn,
                2,
                "sha-changed",
                "v-changed",
                "两边修订不同",
                3,
                "token-current",
            );
            insert_edit(&conn, 3, "sha-only-c", "v-only-c", "仅本机", 1, "token-c");
            insert_edit(&conn, 4, "sha-legacy-c", "", "旧格式", 1, "");
        }
        let mut o = options(&f, "impact");
        o.current_db = Some(current_db.clone());
        let (candidate, ticket) = precheck(&f.bundle, &o).unwrap();
        assert_eq!(
            candidate.source_count, 2,
            "来源数按来源记录统计，含无编辑来源"
        );
        assert_eq!(candidate.variant_count, 4);
        assert!(matches!(
            candidate.current_state,
            CurrentLibraryState::Present(_)
        ));
        assert_eq!(
            candidate.current_state.position(),
            ticket.current_state.position()
        );
        assert!(ticket.current_state.position().is_some());

        assert_eq!(candidate.impact.backup_only.len(), 1);
        assert_eq!(candidate.impact.backup_only[0].variant_id, "v-only-b");
        assert_eq!(candidate.impact.current_only.len(), 1);
        assert_eq!(candidate.impact.current_only[0].variant_id, "v-only-c");
        assert_eq!(candidate.impact.changed.len(), 1);
        let change = &candidate.impact.changed[0];
        assert_eq!(change.backup.revision, 3);
        assert_eq!(change.current.revision, 3, "同数字修订不算相同");
        assert_ne!(change.backup.revision_token, change.current.revision_token);
        assert_eq!(candidate.impact.same_count, 1);
        let legacy_backup = candidate
            .impact
            .incomparable
            .iter()
            .find(|range| range.side == "backup" && range.reason == "legacy_identity")
            .expect("备份旧格式行应列为无法比较");
        assert_eq!(legacy_backup.count, 1);
        let legacy_current = candidate
            .impact
            .incomparable
            .iter()
            .find(|range| range.side == "current" && range.reason == "legacy_identity")
            .expect("当前库旧格式行应列为无法比较");
        assert_eq!(legacy_current.count, 1);

        let missing = candidate
            .dependencies
            .iter()
            .find(|dep| dep.identity == "miss-identity")
            .expect("缺失依赖应出现在明细中");
        assert_eq!(missing.kind, "lut");
        assert_eq!(missing.status, "missing");
        assert_eq!(missing.name, "v1.lut");
        assert_eq!(missing.source_hint.as_deref(), Some("local-luts/l1/v1.lut"));
        assert!(
            missing
                .affected
                .iter()
                .any(|item| item.starts_with("local_lut:l1"))
        );

        let json = candidate_to_json(&candidate).unwrap();
        assert!(json.contains("\"currentOnly\":[{"), "{json}");
        assert!(json.contains("\"incomparable\":["));
        assert!(json.contains("\"dependencies\":[{"));
        assert!(json.contains("\"status\":\"missing\""));
        assert!(json.contains("\"sourceHint\":\"local-luts/l1/v1.lut\""));
        assert!(json.contains("\"currentState\":{\"kind\":\"present\""));

        // 已保存位置变化后状态不再匹配。
        let before = candidate.current_state.clone();
        {
            let conn = Connection::open(&current_db).unwrap();
            conn.execute("UPDATE photo_edit SET updated_at = 99, revision = 3, revision_token = 'token-c2' WHERE photo_id = 3", [])
                .unwrap();
        }
        let after = library_state(&current_db);
        assert!(matches!(after, CurrentLibraryState::Present(_)));
        assert!(!before.matches(&after), "位置变化后摘要失效");
        assert!(matches!(
            library_state(&f.staging.join("missing.sqlite3")),
            CurrentLibraryState::Absent
        ));
    }

    #[test]
    fn precheck_without_current_db_lists_backup_only_as_impact() {
        let f = fixture_with_snapshot("first", |conn| {
            insert_edit(conn, 1, "sha-a", "v-a", "版本A", 2, "token-a");
        });
        let o = options(&f, "first");
        let (candidate, ticket) = precheck(&f.bundle, &o).unwrap();
        assert_eq!(candidate.current_state, CurrentLibraryState::Absent);
        assert_eq!(ticket.current_state, CurrentLibraryState::Absent);
        assert_eq!(candidate.impact.backup_only.len(), 1);
        assert_eq!(candidate.impact.current_only.len(), 0);
        assert_eq!(candidate.impact.same_count, 0);
    }
}

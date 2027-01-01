//! V4-22/任务 5 · 选择性恢复逐项核验与重连。
//!
//! 在只读依赖解析之上逐项核验可用状态：随包载荷按内容身份与清单摘要重算、外部原片
//! 按正式重连规则核对字节、字体按 Core Text 探针核对可用性、SQLite 对象核对行存在。
//! 结果保留每个依赖的验证依据与失败原因，并按引用逐项给出阻塞项与仅重新启用才用到
//! 的警告项；重连选择只影响本次核验，不写目标档库或受管资源。

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::candidate::open_payload_file;
use super::deps::{
    DependencyAvailability, DependencyCandidate, DependencyIssue, DependencyKind, DependencySource,
    ResolvedComponent, ResolvedDependency, ResolvedPhotoInput, resolve_dependencies,
};
use crate::ServiceError;

/// 逐项核验请求：当前候选、所选条目与本次重连选择。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectiveVerifyReq {
    #[serde(default)]
    pub candidate_id: Option<String>,
    pub selected_item_ids: Vec<String>,
    #[serde(default)]
    pub reconnects: Vec<SelectiveReconnect>,
}

/// 本次计划的重连选择：指定某条依赖改用哪个候选文件或重新核对字体。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectiveReconnect {
    pub kind: DependencyKind,
    pub identity: String,
    #[serde(default)]
    pub path: Option<String>,
}

/// 一条阻塞或警告：指向受影响的依赖、部件与验证范围。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyBlocker {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency_kind: Option<DependencyKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub availability: Option<DependencyAvailability>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_scope: Option<String>,
    pub component: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub required: bool,
}

/// 一个所选项目的核验结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemVerificationStatus {
    pub item_id: String,
    pub item_kind: String,
    pub display_name: String,
    pub revision: u64,
    pub ready: bool,
    pub blockers: Vec<DependencyBlocker>,
    pub warnings: Vec<DependencyBlocker>,
}

/// 一次核验/重连后的完整结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectiveVerification {
    pub candidate_id: String,
    pub items: Vec<ItemVerificationStatus>,
    pub ready_item_ids: Vec<String>,
    pub blocked_item_ids: Vec<String>,
    pub photo_inputs: Vec<ResolvedPhotoInput>,
    pub dependencies: Vec<ResolvedDependency>,
    pub issues: Vec<DependencyIssue>,
    pub components: BTreeMap<String, Vec<ResolvedComponent>>,
}

struct Outcome {
    availability: DependencyAvailability,
    reason: Option<String>,
    basis: &'static str,
    verified_path: Option<String>,
}

impl Outcome {
    fn verified(basis: &'static str) -> Self {
        Self {
            availability: DependencyAvailability::Verified,
            reason: None,
            basis,
            verified_path: None,
        }
    }

    fn failed(
        availability: DependencyAvailability,
        reason: &'static str,
        basis: &'static str,
    ) -> Self {
        Self {
            availability,
            reason: Some(reason.to_string()),
            basis,
            verified_path: None,
        }
    }

    fn verified_at(mut self, path: String) -> Self {
        self.verified_path = Some(path);
        self
    }
}

/// 核验所选项目并应用本次重连选择；不写目标档库或受管资源。
///
/// # Errors
///
/// 候选快照或目标只读视图不可读、所选条目非法或不存在。
#[allow(clippy::too_many_lines)]
pub fn verify_selection(
    candidate: &DependencyCandidate,
    target_db: &Path,
    data_root: &Path,
    req: &SelectiveVerifyReq,
    coretext: Option<&Path>,
    max_source_bytes: u64,
) -> Result<SelectiveVerification, ServiceError> {
    let mut resolution =
        resolve_dependencies(candidate, target_db, data_root, &req.selected_item_ids)?;
    let conn = Connection::open_with_flags(
        &candidate.staged_snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| ServiceError::Fault("selective.verify_snapshot"))?;
    for dependency in &mut resolution.dependencies {
        let outcome = verify_dependency(
            &conn,
            dependency,
            candidate,
            &req.reconnects,
            coretext,
            max_source_bytes,
        );
        dependency.availability = outcome.availability;
        dependency.verification_basis = Some(outcome.basis.to_string());
        dependency.reason = outcome.reason;
        if outcome.verified_path.is_some() {
            dependency.verified_path = outcome.verified_path;
        }
    }
    let mut components = BTreeMap::new();
    let mut statuses: Vec<ItemVerificationStatus> = resolution
        .items
        .iter()
        .map(|item| {
            components.insert(item.item_id.clone(), item.components.clone());
            ItemVerificationStatus {
                item_id: item.item_id.clone(),
                item_kind: item.item_kind.clone(),
                display_name: item.display_name.clone(),
                revision: item.revision,
                ready: true,
                blockers: Vec::new(),
                warnings: Vec::new(),
            }
        })
        .collect();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    for (position, status) in statuses.iter().enumerate() {
        index.insert(status.item_id.clone(), position);
    }
    for dependency in &resolution.dependencies {
        if dependency.availability == DependencyAvailability::Verified {
            continue;
        }
        let code = dependency
            .reason
            .clone()
            .unwrap_or_else(|| default_failure_code(dependency));
        for reference in &dependency.referenced_by {
            let Some(&position) = index.get(&reference.item_id) else {
                continue;
            };
            let blocker = DependencyBlocker {
                code: code.clone(),
                dependency_kind: Some(dependency.kind),
                identity: Some(dependency.identity.clone()),
                display_name: dependency.display_name.clone(),
                availability: Some(dependency.availability),
                verification_scope: dependency.verification_basis.clone(),
                component: reference.component.clone(),
                role: Some(reference.role.clone()),
                required: reference.required,
            };
            if reference.required {
                statuses[position].blockers.push(blocker);
            } else {
                statuses[position].warnings.push(blocker);
            }
        }
    }
    for issue in &resolution.issues {
        if matches!(
            issue.code.as_str(),
            "selective.object_missing" | "selective.payload_missing"
        ) {
            continue;
        }
        let Some(&position) = index.get(&issue.item_id) else {
            continue;
        };
        statuses[position].blockers.push(DependencyBlocker {
            code: issue.code.clone(),
            dependency_kind: issue.dependency_kind,
            identity: issue.identity.clone(),
            display_name: None,
            availability: None,
            verification_scope: Some("structure".to_string()),
            component: issue.component.clone(),
            role: None,
            required: true,
        });
    }
    let mut ready_item_ids = Vec::new();
    let mut blocked_item_ids = Vec::new();
    for status in &mut statuses {
        status.blockers.sort_by(|left, right| {
            (&left.code, &left.component, &left.role).cmp(&(
                &right.code,
                &right.component,
                &right.role,
            ))
        });
        status.blockers.dedup();
        status.warnings.sort_by(|left, right| {
            (&left.code, &left.component, &left.role).cmp(&(
                &right.code,
                &right.component,
                &right.role,
            ))
        });
        status.warnings.dedup();
        status.ready = status.blockers.is_empty();
        if status.ready {
            ready_item_ids.push(status.item_id.clone());
        } else {
            blocked_item_ids.push(status.item_id.clone());
        }
    }
    Ok(SelectiveVerification {
        candidate_id: candidate.candidate_id.clone(),
        items: statuses,
        ready_item_ids,
        blocked_item_ids,
        photo_inputs: resolution.photo_inputs,
        dependencies: resolution.dependencies,
        issues: resolution.issues,
        components,
    })
}

fn default_failure_code(dependency: &ResolvedDependency) -> String {
    match dependency.availability {
        DependencyAvailability::Verified => String::new(),
        DependencyAvailability::PendingVerification => "dependency.unverified".to_string(),
        DependencyAvailability::NeedsReconnect => "dependency.needs_reconnect".to_string(),
        DependencyAvailability::Damaged => "dependency.damaged".to_string(),
        DependencyAvailability::Incompatible => "dependency.incompatible".to_string(),
    }
}

fn verify_dependency(
    conn: &Connection,
    dependency: &ResolvedDependency,
    candidate: &DependencyCandidate,
    reconnects: &[SelectiveReconnect],
    coretext: Option<&Path>,
    max_source_bytes: u64,
) -> Outcome {
    if let Some(table) = dependency.kind.archive_table() {
        let exists = conn
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE object_id = ?1)"),
                params![dependency.identity],
                |row| row.get::<_, i64>(0),
            )
            .is_ok_and(|value| value != 0);
        if exists {
            return Outcome::verified("sqlite_object");
        }
        let code = if dependency
            .referenced_by
            .iter()
            .any(|reference| reference.role == "foreground_mask")
        {
            "foreground_mask_missing"
        } else {
            "object_missing"
        };
        return Outcome::failed(DependencyAvailability::Damaged, code, "sqlite_object");
    }
    match dependency.kind {
        DependencyKind::Font => verify_font(&dependency.identity, coretext),
        DependencyKind::Model => Outcome::failed(
            DependencyAvailability::PendingVerification,
            "model_unverifiable",
            "model_identifier",
        ),
        DependencyKind::Original => match dependency.source {
            DependencySource::Bundle => verify_bundle_payload(dependency, candidate),
            DependencySource::External | DependencySource::BuiltinOrLocal => {
                verify_external_original(dependency, reconnects, max_source_bytes)
            }
        },
        DependencyKind::Lut
        | DependencyKind::CompositionAsset
        | DependencyKind::VersionSnapshot => match dependency.source {
            DependencySource::Bundle => verify_bundle_payload(dependency, candidate),
            DependencySource::External | DependencySource::BuiltinOrLocal => Outcome::failed(
                DependencyAvailability::PendingVerification,
                "asset_external_unverified",
                "external_asset",
            ),
        },
        _ => Outcome::failed(
            DependencyAvailability::PendingVerification,
            "dependency.unverified",
            "unknown",
        ),
    }
}

fn verify_font(family: &str, coretext: Option<&Path>) -> Outcome {
    if family.trim().is_empty() || family.eq_ignore_ascii_case("system") {
        return Outcome::verified("system_font");
    }
    let Some(binary) = coretext else {
        return Outcome::failed(
            DependencyAvailability::PendingVerification,
            "font_unverifiable",
            "font_probe_unavailable",
        );
    };
    let request = crate::layout_glyphs::GlyphAssembleRequest {
        lines: vec!["LumiCraft Aa 字".to_string()],
        font_family: family.to_string(),
        font_weight: 400,
        font_size: 32,
        letter_spacing_permille: 0,
        line_height_permille: 1000,
        wrap: false,
        max_width: 400,
    };
    match crate::layout_glyphs::CoreTextAssembler::new(binary.to_path_buf())
        .assemble_process(&request)
    {
        Ok(layout) => {
            if crate::layout_caption::requested_font_missing(family, &layout.fonts_used()) {
                Outcome::failed(
                    DependencyAvailability::NeedsReconnect,
                    "font_missing",
                    "font_family_probe",
                )
            } else {
                Outcome::verified("font_family_probe")
            }
        }
        Err(_) => Outcome::failed(
            DependencyAvailability::PendingVerification,
            "font_unverifiable",
            "font_probe_unavailable",
        ),
    }
}

fn find_reconnect<'a>(
    reconnects: &'a [SelectiveReconnect],
    kind: DependencyKind,
    identity: &str,
) -> Option<&'a SelectiveReconnect> {
    reconnects.iter().rev().find(|reconnect| {
        reconnect.kind == kind && reconnect.identity.eq_ignore_ascii_case(identity)
    })
}

fn verify_external_original(
    dependency: &ResolvedDependency,
    reconnects: &[SelectiveReconnect],
    max_source_bytes: u64,
) -> Outcome {
    let reconnect = find_reconnect(reconnects, DependencyKind::Original, &dependency.identity);
    let (path, used_reconnect) = if let Some(reconnect) = reconnect {
        let Some(path) = reconnect
            .path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
        else {
            return Outcome::failed(
                DependencyAvailability::NeedsReconnect,
                "original_offline",
                "file_sha256",
            );
        };
        (Path::new(path).to_path_buf(), true)
    } else {
        let Some(hint) = dependency
            .location_hint
            .as_deref()
            .filter(|path| !path.trim().is_empty())
        else {
            return Outcome::failed(
                DependencyAvailability::NeedsReconnect,
                "original_offline",
                "file_sha256",
            );
        };
        (Path::new(hint).to_path_buf(), false)
    };
    let Ok(meta) = std::fs::metadata(&path) else {
        return Outcome::failed(
            DependencyAvailability::NeedsReconnect,
            "original_offline",
            "file_sha256",
        );
    };
    if !meta.is_file() {
        return Outcome::failed(
            DependencyAvailability::NeedsReconnect,
            "original_offline",
            "file_sha256",
        );
    }
    if meta.len() == 0 || meta.len() > max_source_bytes {
        return Outcome::failed(
            DependencyAvailability::NeedsReconnect,
            "original_unreadable",
            "file_sha256",
        );
    }
    let Ok(mut file) = File::open(&path) else {
        return Outcome::failed(
            DependencyAvailability::NeedsReconnect,
            "original_offline",
            "file_sha256",
        );
    };
    let Ok((_, digest)) = hash_file(&mut file) else {
        return Outcome::failed(
            DependencyAvailability::NeedsReconnect,
            "original_unreadable",
            "file_sha256",
        );
    };
    if !digest.eq_ignore_ascii_case(&dependency.identity) {
        return Outcome::failed(
            DependencyAvailability::NeedsReconnect,
            "original_mismatch",
            "file_sha256",
        );
    }
    let verified_path = std::fs::canonicalize(&path)
        .unwrap_or_else(|_| path.clone())
        .to_string_lossy()
        .to_string();
    let basis = if used_reconnect {
        "reconnect_sha256"
    } else {
        "file_sha256"
    };
    Outcome::verified(basis).verified_at(verified_path)
}

fn hash_file(file: &mut File) -> Result<(u64, String), ()> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let read = file.read(&mut buffer).map_err(|_| ())?;
        if read == 0 {
            break;
        }
        total = total
            .checked_add(u64::try_from(read).map_err(|_| ())?)
            .ok_or(())?;
        hasher.update(&buffer[..read]);
    }
    Ok((total, hex_digest(hasher.finalize())))
}

fn hex_digest(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in bytes.as_ref() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn valid_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[allow(clippy::too_many_lines)]
fn verify_bundle_payload(
    dependency: &ResolvedDependency,
    candidate: &DependencyCandidate,
) -> Outcome {
    let Some(path) = dependency.payload_path.as_deref() else {
        return Outcome::failed(
            DependencyAvailability::Damaged,
            "payload_missing",
            "bundle_manifest",
        );
    };
    let Some(root) = candidate.bundle_root.as_deref() else {
        return Outcome::failed(
            DependencyAvailability::Damaged,
            "payload_missing",
            "bundle_payload",
        );
    };
    let entry = candidate
        .manifest
        .as_ref()
        .and_then(|manifest| manifest.payload.iter().find(|entry| entry.path == path));
    let declared_sha_valid = entry.is_some_and(|entry| valid_sha256(&entry.sha256));
    match dependency.kind {
        DependencyKind::Original | DependencyKind::Lut => {
            let Ok(mut file) = open_payload_file(root, path) else {
                return Outcome::failed(
                    DependencyAvailability::Damaged,
                    "payload_missing",
                    "bundle_payload",
                );
            };
            let Ok((length, digest)) = hash_file(&mut file) else {
                return Outcome::failed(
                    DependencyAvailability::Damaged,
                    "payload_unreadable",
                    "bundle_payload",
                );
            };
            if let Some(entry) = entry
                && entry.bytes != length
            {
                return Outcome::failed(
                    DependencyAvailability::Damaged,
                    "payload_changed",
                    "bundle_payload",
                );
            }
            if declared_sha_valid
                && let Some(entry) = entry
                && !entry.sha256.eq_ignore_ascii_case(&digest)
            {
                return Outcome::failed(
                    DependencyAvailability::Damaged,
                    "payload_changed",
                    "manifest_sha256",
                );
            }
            if !digest.eq_ignore_ascii_case(&dependency.identity) {
                return Outcome::failed(
                    DependencyAvailability::Damaged,
                    "payload_changed",
                    "content_identity",
                );
            }
            Outcome::verified(if declared_sha_valid {
                "manifest_sha256"
            } else {
                "computed_sha256"
            })
        }
        DependencyKind::CompositionAsset | DependencyKind::VersionSnapshot => {
            let Some(raw) = read_payload_bounded(root, path) else {
                return Outcome::failed(
                    DependencyAvailability::Damaged,
                    "payload_missing",
                    "bundle_payload",
                );
            };
            let actual_sha = hex_digest(Sha256::digest(&raw));
            if let Some(entry) = entry {
                if entry.bytes != u64::try_from(raw.len()).unwrap_or(u64::MAX) {
                    return Outcome::failed(
                        DependencyAvailability::Damaged,
                        "payload_changed",
                        "bundle_payload",
                    );
                }
                if declared_sha_valid && !entry.sha256.eq_ignore_ascii_case(&actual_sha) {
                    return Outcome::failed(
                        DependencyAvailability::Damaged,
                        "payload_changed",
                        "manifest_sha256",
                    );
                }
            }
            let identity_matches = if dependency.kind == DependencyKind::CompositionAsset {
                let legacy = crate::composition_asset::decode_content_id(&raw);
                let complete = crate::composition_asset::decode_managed_content_id(&raw);
                legacy
                    .iter()
                    .chain(complete.iter())
                    .any(|id| id.eq_ignore_ascii_case(&dependency.identity))
            } else {
                crate::version_snapshot::snapshot_bytes_match_identity(&raw, &dependency.identity)
            };
            if !identity_matches {
                return Outcome::failed(
                    DependencyAvailability::Damaged,
                    "payload_changed",
                    "content_identity",
                );
            }
            Outcome::verified(if declared_sha_valid {
                "manifest_sha256"
            } else {
                "computed_content_identity"
            })
        }
        _ => Outcome::failed(
            DependencyAvailability::PendingVerification,
            "dependency.unverified",
            "unknown",
        ),
    }
}

fn read_payload_bounded(root: &Path, path: &str) -> Option<Vec<u8>> {
    let mut file = open_payload_file(root, path).ok()?;
    let length = file.metadata().ok()?.len();
    if length > 128 * 1024 * 1024 {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

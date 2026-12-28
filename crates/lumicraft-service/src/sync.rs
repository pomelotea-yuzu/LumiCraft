//! C10 组图按项同步（D3/D4）。
//!
//! 三道门不可交换：**先接纳并占用目标，再只读准备与源复核，最后在事务内核对精确旧修订提交**。
//! 全程不激活目标、不分配活跃代次、不挂到当前 `SaveQueue`；批次只占用目标，其它照片照常编辑。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lumicraft_core::{EditDocument, RenderPlan, RenderTarget, SourceKind};
use lumicraft_io::{SourceRef, thumbnail_png_from_verified};

use crate::archive::{Lookup, SourceBinding, SyncWrite};
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;
use crate::patch::{self, AdjustmentPatch};
use crate::workspace::{MAX_GROUP_ITEMS, WorkspaceEntry};
use crate::{EditorService, OpenInfo, ReadOnlyInput, Session, VerifiedBytes};

/// 一次同步接纳的不可变请求。
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRequest {
    pub workspace_id: String,
    pub source_photo_id: String,
    pub activation_id: u64,
    pub edit_context: u64,
    pub base_revision: u64,
    pub target_ids: Vec<String>,
    pub keys: Vec<String>,
    /// 展示给用户的来源方案；缺省只兼容旧的内部夹具，正式面板必须给出。
    #[serde(default)]
    pub source_variant_id: Option<String>,
    /// UI03 R01：展示时捕获的完整来源确认。正式面板必给；`None` 只用于旧内部
    /// 兼容夹具，绝不在正式路径上把缺参当成"匹配任意来源"。
    #[serde(default)]
    pub source_confirmation: Option<SyncSourceConfirmation>,
    /// 展示过的逐项目标方案与原预期修订；准备阶段不得刷新这里的值。
    #[serde(default)]
    pub target_variants: Vec<SyncTargetChoice>,
    /// C13：显式 LUT 选择。未选不写分支，只有选中非零引用才验资源。
    #[serde(default)]
    pub lut: crate::patch::LutPatchSelection,
    /// C20：显式胶片选择。未选不写分支；选中时投影源已确认段（无段为复位）。
    #[serde(default)]
    pub film: crate::patch::FilmPatchSelection,
    /// V3-10：显式光色按项选择（曲线／分色／分级／黑白／质感组开关）。未选不写分支；
    /// 源组暂停时按 `capture_light` 的对称规则处理保留值。
    #[serde(default)]
    pub light_color_keys: Vec<String>,
    /// V3-10：段同步选项。RAW 手动显影与几何构图默认不勾选。
    #[serde(default)]
    pub segments: crate::sync_segments::SegmentSyncOptions,
    /// V3-14/4.1：只勾选参考版本里选中的自动蒙版 ID；不传轮廓/笔迹/人物编号。
    #[serde(default)]
    pub auto_mask_ids: Vec<u32>,
    /// V4-10：显式创意风格按项选择（全图可复用分项）。未选不写分支。
    #[serde(default)]
    pub creative_keys: Vec<String>,
    /// V4-10/7：选择同步的来源人物强度（`portrait.<entry_id>.<texture|tone|light>`）。
    #[serde(default)]
    pub portrait_keys: Vec<String>,
    /// V4-10/7：逐目标确认的人物条目去向或首次应用点选。
    #[serde(default)]
    pub portrait_targets: Vec<portrait_plan::PortraitTargetChoice>,
    /// V4-10/9：普通项目冲突时的整行策略（默认跳过、明确替换选定项或另建版本）。
    #[serde(default)]
    pub row_actions: Vec<SyncRowChoice>,
}

/// V4-10/9：普通项目冲突的逐行处理方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SyncRowConflictAction {
    #[default]
    Default,
    Replace,
    NewVersion,
}

/// V4-10/9：按目标文件和版本绑定的一行冲突策略。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRowChoice {
    pub photo_id: String,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub action: SyncRowConflictAction,
}

impl SyncRowChoice {
    fn matches(&self, target: &SyncTarget) -> bool {
        self.photo_id == target.photo_id && self.variant_id == target.variant_id
    }
}

/// V4-10/10：确认前已知标识的接纳状态机；同一标识重复确认、查询和取消共用。
const SYNC_ADMISSION_HISTORY: usize = 32;

#[derive(Debug, Default)]
pub(crate) struct SyncAdmissions {
    records: BTreeMap<u64, SyncAdmissionRecord>,
}

#[derive(Debug, Clone)]
struct SyncAdmissionRecord {
    phase: SyncAdmissionPhase,
}

#[derive(Debug, Clone)]
pub(crate) enum SyncAdmissionPhase {
    Preview,
    Accepting {
        cancel: bool,
        rows: Option<Vec<usize>>,
    },
    Accepted {
        job_id: u64,
    },
    Completed(SyncBatch),
    NotAccepted {
        reason: String,
    },
}

impl SyncAdmissions {
    fn supersede_previews(&mut self) {
        for record in self.records.values_mut() {
            if matches!(record.phase, SyncAdmissionPhase::Preview) {
                record.phase = SyncAdmissionPhase::NotAccepted {
                    reason: "sync.preview_superseded".to_string(),
                };
            }
        }
    }

    fn register_preview(&mut self, token: u64) {
        self.supersede_previews();
        self.records.insert(
            token,
            SyncAdmissionRecord {
                phase: SyncAdmissionPhase::Preview,
            },
        );
        while self.records.len() > SYNC_ADMISSION_HISTORY {
            let Some(oldest) = self.records.keys().next().copied() else {
                break;
            };
            self.records.remove(&oldest);
        }
    }
}

/// 按确认前已知标识返回的接纳回执；`started` 只对首次成功安装为 true。
#[derive(Debug, Clone)]
pub struct SyncConfirmReceipt {
    pub token: u64,
    /// preview / accepting / accepted / completed / notAccepted
    pub state: &'static str,
    pub job_id: Option<u64>,
    pub batch: Option<SyncBatch>,
    pub reason: Option<String>,
    pub started: bool,
    pub rows: Option<Vec<usize>>,
    pub cancel_requested: bool,
}

/// UI03 R01：展示时固定的来源确认，来源身份不含原片路径。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSourceConfirmation {
    /// 展示时的来源照片；必须与接纳时的 `group.current` 完全一致。
    pub source_photo_id: String,
    /// 原片内容摘要，不含路径；与会话权威绑定核对。
    pub binding_sha256: String,
    /// 合法首存前的空身份分支；与已确认身份二选一。
    #[serde(default)]
    pub no_record: bool,
    /// A read-only saved reference chosen from the workspace catalog.
    #[serde(default)]
    pub saved_reference: bool,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub revision_token: Option<String>,
    pub activation_id: u64,
    pub edit_context: u64,
}

/// UI03 T04：同步确认面板的只读预查请求。只收工作区内的目标 ID，不读整组像素。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPrecheckRequest {
    pub workspace_id: String,
    pub target_ids: Vec<String>,
}

/// 预查的一行：原绑定摘要（不含路径）+ 方案表头快照。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPrecheckRow {
    pub photo_id: String,
    pub name: String,
    /// 内容摘要，供正式请求固定绑定。
    pub binding_sha256: Option<String>,
    /// 文件位置的显示标识（相对父目录或最近目录名），用于区分重名文件；不含完整路径。
    pub location: String,
    /// 文件身份键（规范路径摘要），用于合并重复组图引用并保留不同路径的同内容文件。
    pub file_key: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    /// 同一只读快照下的方案目录；无档为空。
    pub variants: Vec<crate::VariantEntry>,
    /// 当前指针方案 ID（不回退别的方案）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_variant_id: Option<String>,
    /// Existing version reference in a named set, when one was specified.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_variant_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPrecheck {
    pub workspace_id: String,
    pub rows: Vec<SyncPrecheckRow>,
}

struct FrozenReference {
    binding: SourceBinding,
    extent: (u32, u32),
    document: EditDocument,
}

/// 确认清单中的一项。二选一：
/// - `Exact { variant_id, revision, revision_token }`：展示过的确切方案头；
/// - `NoRecord`：展示时确认同路径两表均无记录，不是缺参通配。
///
/// `expected_revision`/`variant_id` 是旧内部兼容调用的字段；正式面板必须给出
/// `expectation`，否则按兼容路径处理（键缺省的旧测试夹具不改协议）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTargetChoice {
    pub photo_id: String,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub expected_revision: Option<u64>,
    /// UI03 D2：显式目标期望。正式面板给出，旧内部调用可缺省。
    #[serde(default)]
    pub expectation: Option<SyncTargetExpectation>,
    /// UI03 D2：展示时核对的目标原片摘要（不含路径）。
    #[serde(default)]
    pub binding_sha256: Option<String>,
}

/// 展示时固定的目标期望。严格二选一，缺参不能充当通配。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum SyncTargetExpectation {
    /// 确切方案头：修订数字与不可复用标识都必须匹配。
    Exact {
        variant_id: String,
        revision: u64,
        revision_token: String,
    },
    /// 已确认的无档基线：准备与写事务都核对同路径两表无记录。
    NoRecord,
}

mod impact;
mod mask_plan;
mod portrait_plan;
mod target_pick;

pub use impact::SyncImpactItem;

use mask_plan::FrozenSyncRow;
pub(crate) use mask_plan::PendingSyncPreview;
pub use mask_plan::{PreviewRow, SyncFrameRow, SyncFrames, SyncMaskChoice, SyncPreview};
pub use portrait_plan::{PortraitAction, PortraitTargetChoice};

/// V4-10/13：撤回预查展示、确认时绑定的逐行凭据。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncUndoCredential {
    pub photo_id: String,
    #[serde(default)]
    pub row_id: Option<usize>,
    pub binding_sha256: String,
    pub variant_id: String,
    pub revision: u64,
    pub revision_token: String,
    pub action: crate::archive::SyncUndoActionKind,
}

impl SyncUndoCredential {
    fn from_entry(entry: &crate::archive::UndoEntry) -> Self {
        let (variant_id, revision, revision_token) = entry.action.written_head();
        Self {
            photo_id: entry.photo_id.clone(),
            row_id: entry.row_id,
            binding_sha256: entry.binding_sha256.clone(),
            variant_id: variant_id.to_string(),
            revision,
            revision_token: revision_token.to_string(),
            action: entry.action.kind(),
        }
    }

    fn matches_entry(&self, entry: &crate::archive::UndoEntry) -> bool {
        let expected = Self::from_entry(entry);
        self == &expected
    }
}

/// V4-10/13：撤回预查的一行：动作、可恢复状态与受阻原因。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncUndoRow {
    pub credential: SyncUndoCredential,
    pub photo_id: String,
    pub row_id: Option<usize>,
    pub variant_id: String,
    pub variant_name: Option<String>,
    pub revision: u64,
    pub action: crate::archive::SyncUndoActionKind,
    pub recoverable: bool,
    pub reason: Option<String>,
}

/// V4-10/13：某批撤回的只读预查与确认标识。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncUndoPreview {
    pub batch_id: String,
    pub token: u64,
    pub rows: Vec<SyncUndoRow>,
    pub recoverable_count: usize,
}

/// V4-10/13：逐行撤回执行结果；刷新失败与写入结果分开呈现。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncUndoRowResult {
    pub credential: SyncUndoCredential,
    pub restored: bool,
    pub reason: Option<String>,
    pub new_revision: Option<u64>,
    pub new_revision_token: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncUndoExecution {
    pub batch_id: String,
    pub token: u64,
    pub rows: Vec<SyncUndoRowResult>,
    pub remaining: usize,
    pub refreshed_variant_id: Option<String>,
    pub refresh_error: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingUndoPreview {
    pub(crate) token: u64,
    pub(crate) batch_id: String,
    pub(crate) entries: Vec<SyncUndoCredential>,
    pub(crate) recoverable: Vec<SyncUndoCredential>,
}

/// 接纳后冻结的目标：清单顺序去重、排除源。
#[derive(Debug, Clone, PartialEq)]
pub struct SyncTarget {
    row_id: usize,
    pub photo_id: String,
    pub path: PathBuf,
    pub variant_id: Option<String>,
    pub expected_revision: Option<u64>,
    /// UI03 D2：展示时固定的确切期望；`None` 只表示旧内部兼容调用。
    pub expectation: Option<SyncTargetExpectation>,
    /// UI03 D2：展示时核对的原片绑定摘要（不含路径），准备时复核。
    pub expected_sha256: Option<String>,
}

/// 接纳后冻结的作业。构造完成即不再读实时勾选或会话状态。
#[derive(Debug, Clone)]
pub struct SyncJob {
    pub id: u64,
    pub batch_id: String,
    pub workspace_id: String,
    pub source_photo_id: String,
    pub source: SourceBinding,
    pub activation_id: u64,
    pub edit_context: u64,
    pub base_revision: u64,
    pub source_variant_id: Option<String>,
    pub patch: AdjustmentPatch,
    /// V3-10：捕获补丁时的来源确认基线；`merge_effective` 用它判断源组暂停，
    /// 与试套／确认共用同一合并语义。
    pub source_confirmed: EditDocument,
    /// V3-10：段同步选项与源有效尺寸（RAW 显影／几何构图）。
    pub segments: crate::sync_segments::SegmentSyncOptions,
    /// V3-14/4.1：从参考冻结的蒙版同步意图（只含种类/规则版本/参数，不含轮廓）。
    mask_intents: BTreeMap<u32, lumicraft_core::sync_masks::MaskIntent>,
    mask_choices: Vec<SyncMaskChoice>,
    frozen_rows: Option<Arc<BTreeMap<usize, FrozenSyncRow>>>,
    pub source_extent: (u32, u32),
    pub targets: Vec<SyncTarget>,
    /// V4-10：本次请求选中的稳定项目键（按候选顺序），用于逐行影响清单。
    impact_keys: Vec<String>,
    /// V4-10/7：来源人物强度计划与逐目标确认去向。
    portrait_plans: Vec<portrait_plan::PortraitSourcePlan>,
    portrait_choices: Vec<portrait_plan::PortraitTargetChoice>,
    /// V4-10/9：普通项目冲突的逐行处理方式。
    row_actions: Vec<SyncRowChoice>,
    undo_predecessor: Option<String>,
}

/// 单项结果。四种成功／跳过状态互不冒充。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    Saved { revision: u64 },
    Unchanged,
    Skipped { reason: &'static str },
    Failed { reason: String },
    NotRun,
}

/// V4-10/11：事务实际落盘的版本身份（另建副本 / 替换 / 无档首存）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncSavedVariant {
    pub variant_id: String,
    pub variant_name: String,
    pub revision: u64,
    pub revision_token: String,
    /// replaced / newVersion / firstSave
    pub action: &'static str,
}

/// V4-10/11：逐项影响在结果行中的落点（已应用、保留或不适用原因）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncAppliedItem {
    pub key: String,
    /// add / replace / reset / keep / skip
    pub status: &'static str,
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncItem {
    pub row_id: usize,
    pub photo_id: String,
    pub variant_id: Option<String>,
    pub outcome: SyncOutcome,
    /// 成功行使用事务返回的实际落盘版本；失败/跳过/未执行行为 None。
    pub saved: Option<SyncSavedVariant>,
    pub applied: Vec<SyncAppliedItem>,
    pub next_step: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncBatch {
    pub id: u64,
    pub batch_id: String,
    pub items: Vec<SyncItem>,
    pub done: bool,
    pub stopped: bool,
}

#[derive(Debug)]
pub struct ActiveSync {
    pub job: SyncJob,
    pub batch: SyncBatch,
    pub stop: Arc<AtomicBool>,
    retry_targets: Option<Vec<SyncTarget>>,
}

/// 单目标只读准备的三种结果：可提交、等价值无需写、必须跳过。
#[derive(Debug)]
pub enum SyncPrepareOutcome {
    Ready(Box<PreparedSyncTarget>),
    Unchanged,
    Skipped {
        reason: &'static str,
    },
    /// V4-10/9：普通项目与目标已有编辑冲突，缺省整行跳过；附影响清单供界面选择替换或另建版本。
    Conflict {
        reason: &'static str,
        impact: Vec<SyncImpactItem>,
    },
}

/// 单目标只读准备结果：未碰会话、账本或保存队列。
#[derive(Debug, Clone)]
pub struct PreparedSyncTarget {
    pub target: SyncTarget,
    pub session: Arc<Session>,
    pub info: OpenInfo,
    pub binding: SourceBinding,
    pub document: EditDocument,
    pub expected: Option<u64>,
    /// UI03 R02：展示时固定的旧修订标识，写事务用它核对确切方案头。
    pub expected_token: Option<String>,
    pub variant_id: Option<String>,
    pub revision: u64,
    /// V3-10：写前基线文档与版本，供整批撤销恢复到前态。
    pub before_document: EditDocument,
    pub before_versions: lumicraft_core::ImageVersions,
    /// V4-10：由实际合并前后内容差异生成的逐项影响。
    impact: Vec<impact::SyncImpactItem>,
    /// V4-10/9：本行普通项目按「另建版本」处理。
    row_new_version: bool,
    job: SyncJob,
}

struct UndoEntryCheck {
    binding: Option<SourceBinding>,
    variant_name: Option<String>,
    reason: Option<String>,
}

struct ActiveUndoRefresh {
    binding: SourceBinding,
    variant_id: Option<String>,
    group: Option<crate::workspace::Workspace>,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ServiceError> {
    mutex.lock().map_err(|_| ServiceError::Fault("sync.lock"))
}

fn hex_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// 文件身份键取自规范路径摘要：同路径的重复组图引用明确合并，不同路径的同内容文件各自保留。
fn sync_file_key(path: &Path) -> String {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    hex_sha256(canonical.to_string_lossy().as_bytes())
}

/// 只给出足够区分重名的位置：相对成员给出相对父目录，其它给出最近两级目录名。
fn sync_location(entry: &WorkspaceEntry) -> String {
    if let Some(rel) = &entry.rel_path {
        return rel
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    let Some(parent) = entry.path.parent() else {
        return String::new();
    };
    let mut parts: Vec<String> = parent
        .iter()
        .rev()
        .take(2)
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    parts.reverse();
    parts.join("/")
}

impl EditorService {
    /// Project the exact saved named set into the sync dialog without changing the active workspace.
    ///
    /// # Errors
    /// The named set is missing or has changed since it was opened.
    pub fn sync_photo_set_workspace(
        &self,
        set_id: &str,
        revision: u64,
    ) -> Result<serde_json::Value, ServiceError> {
        Ok(self
            .sync_scope(&format!("set-sync:{set_id}:{revision}"))?
            .0
            .wire())
    }

    /// V4-10/2：同步确认窗的目标小图；按当前工作区或保存的组图范围解析文件并核对绑定。
    ///
    /// # Errors
    /// 范围或文件不存在、绑定不符、格式不可生成小图或预算不足时返回稳定错误码。
    pub fn sync_thumbnail(
        &self,
        workspace_id: &str,
        photo_id: &str,
    ) -> Result<(Vec<u8>, BudgetLease), ServiceError> {
        let (group, _) = self.sync_scope(workspace_id)?;
        let entry = group
            .find(photo_id)
            .ok_or(ServiceError::Fault("workspace.photo"))?;
        let path = entry.path.clone();
        let expected = entry.expected_binding.clone();
        let max_bytes = self.budget.config().max_source_bytes;
        if let Some(expected) = expected {
            let yes = || true;
            match crate::verify::verify_source(&path, None, Some(&expected), max_bytes, &yes) {
                crate::verify::Verification::Verified(_) => {}
                crate::verify::Verification::Retryable(error) => return Err(error),
                _ => return Err(ServiceError::Fault("source.identity_mismatch")),
            }
        }
        let input = ReadOnlyInput::open(&path, max_bytes).map_err(ServiceError::Io)?;
        let verified = VerifiedBytes::establish(input);
        let bytes = thumbnail_png_from_verified(&verified, &path)?;
        let lease = self.budget.try_acquire(
            BudgetKind::IpcCopy,
            u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        )?;
        Ok((bytes, lease))
    }

    fn sync_scope(
        &self,
        id: &str,
    ) -> Result<(crate::workspace::Workspace, BTreeMap<String, String>), ServiceError> {
        let Some(key) = id.strip_prefix("set-sync:") else {
            let group = self
                .workspace_snapshot()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if group.id != id {
                return Err(ServiceError::Stale("workspace"));
            }
            return Ok((group, BTreeMap::new()));
        };
        let (set_id, revision) = key
            .rsplit_once(':')
            .ok_or(ServiceError::Stale("sync.photo_set"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let set = archive
            .load_photo_set(set_id)?
            .filter(|set| revision.parse::<u64>().ok() == Some(set.revision))
            .ok_or(ServiceError::Stale("sync.photo_set"))?;
        let mut versions = BTreeMap::new();
        let entries = set
            .members
            .into_iter()
            .map(|member| {
                let path = member.path.canonicalize().unwrap_or(member.path);
                if !member.variant_id.is_empty() {
                    versions.insert(member.member_id.clone(), member.variant_id);
                }
                crate::workspace::WorkspaceEntry {
                    photo_id: member.member_id,
                    name: member.display_name,
                    expected_binding: member
                        .expected_sha256
                        .map(|sha| SourceBinding::new(path.clone(), sha)),
                    path,
                    failure: None,
                    verified_binding: None,
                    member_id: None,
                    rel_path: member.rel_path,
                }
            })
            .collect();
        Ok((
            crate::workspace::Workspace::temporary(id.into(), entries, None),
            versions,
        ))
    }

    pub(crate) fn supersede_sync_previews(&self) {
        if let Ok(mut admissions) = self.sync_admission.lock() {
            admissions.supersede_previews();
        }
    }

    pub(crate) fn register_sync_preview_admission(&self, token: u64) {
        if let Ok(mut admissions) = self.sync_admission.lock() {
            admissions.register_preview(token);
        }
    }

    fn sync_receipt_for_phase(&self, token: u64, phase: SyncAdmissionPhase) -> SyncConfirmReceipt {
        match phase {
            SyncAdmissionPhase::Preview => SyncConfirmReceipt {
                token,
                state: "preview",
                job_id: None,
                batch: None,
                reason: None,
                started: false,
                rows: None,
                cancel_requested: false,
            },
            SyncAdmissionPhase::Accepting { cancel, rows } => SyncConfirmReceipt {
                token,
                state: "accepting",
                job_id: None,
                batch: None,
                reason: None,
                started: false,
                rows,
                cancel_requested: cancel,
            },
            SyncAdmissionPhase::Accepted { job_id } => {
                let batch = self.sync_status(job_id);
                let done = batch.as_ref().is_some_and(|batch| batch.done);
                SyncConfirmReceipt {
                    token,
                    state: if done { "completed" } else { "accepted" },
                    job_id: Some(job_id),
                    batch,
                    reason: None,
                    started: false,
                    rows: None,
                    cancel_requested: false,
                }
            }
            SyncAdmissionPhase::Completed(batch) => SyncConfirmReceipt {
                token,
                state: "completed",
                job_id: Some(batch.id),
                batch: Some(batch),
                reason: None,
                started: false,
                rows: None,
                cancel_requested: false,
            },
            SyncAdmissionPhase::NotAccepted { reason } => SyncConfirmReceipt {
                token,
                state: "notAccepted",
                job_id: None,
                batch: None,
                reason: Some(reason),
                started: false,
                rows: None,
                cancel_requested: false,
            },
        }
    }

    /// V4-10/10：按确认前已知标识查询接纳状态，区分预览、接纳中、已接纳、已完成与未接纳。
    #[must_use]
    pub fn sync_confirm_state(&self, token: u64) -> Option<SyncConfirmReceipt> {
        let phase = self
            .sync_admission
            .lock()
            .ok()?
            .records
            .get(&token)
            .map(|record| record.phase.clone())?;
        Some(self.sync_receipt_for_phase(token, phase))
    }

    /// V4-10/10：取消确认前计划（释放候选），或接纳后请求停止尚未执行的行。
    pub fn sync_cancel_confirmation(&self, token: u64) -> Option<SyncConfirmReceipt> {
        enum CancelAction {
            ReleasePreview,
            Stop(u64),
            None,
        }
        let action = {
            let mut admissions = self.sync_admission.lock().ok()?;
            let record = admissions.records.get_mut(&token)?;
            match &mut record.phase {
                SyncAdmissionPhase::Preview => {
                    record.phase = SyncAdmissionPhase::NotAccepted {
                        reason: "sync.cancelled".to_string(),
                    };
                    CancelAction::ReleasePreview
                }
                SyncAdmissionPhase::Accepting { cancel, .. } => {
                    *cancel = true;
                    CancelAction::None
                }
                SyncAdmissionPhase::Accepted { job_id } => CancelAction::Stop(*job_id),
                SyncAdmissionPhase::Completed(_) | SyncAdmissionPhase::NotAccepted { .. } => {
                    CancelAction::None
                }
            }
        };
        match action {
            CancelAction::ReleasePreview => {
                if let Ok(mut slot) = self.sync_preview.lock()
                    && slot
                        .as_ref()
                        .is_some_and(|preview| preview.token() == token)
                {
                    let _ = slot.take();
                }
            }
            CancelAction::Stop(job_id) => {
                if let Ok(slot) = self.sync.lock()
                    && let Some(active) = slot.as_ref().filter(|active| active.job.id == job_id)
                {
                    active.stop.store(true, Ordering::SeqCst);
                }
            }
            CancelAction::None => {}
        }
        self.sync_confirm_state(token)
    }

    fn sync_accept_cancelled(&self, token: u64) -> bool {
        self.sync_admission
            .lock()
            .ok()
            .and_then(|admissions| {
                admissions.records.get(&token).map(|record| {
                    matches!(
                        &record.phase,
                        SyncAdmissionPhase::Accepting { cancel: true, .. }
                    )
                })
            })
            .unwrap_or(true)
    }

    pub(crate) fn mark_sync_accept_error(&self, token: u64, reason: &str) {
        if let Ok(mut admissions) = self.sync_admission.lock()
            && let Some(record) = admissions.records.get_mut(&token)
            && matches!(record.phase, SyncAdmissionPhase::Accepting { .. })
        {
            record.phase = SyncAdmissionPhase::NotAccepted {
                reason: reason.to_string(),
            };
        }
    }

    fn pause_sync_accept(&self) {
        let hook = self
            .sync_accept_hook
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|hook| Arc::clone(&hook.0)));
        if let Some(hook) = hook {
            hook();
        }
    }

    fn pause_sync_row(&self) {
        let hook = self
            .sync_row_hook
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|hook| Arc::clone(&hook.0)));
        if let Some(hook) = hook {
            hook();
        }
    }

    fn record_sync_completed(&self, id: u64, batch: &SyncBatch) {
        if let Ok(mut admissions) = self.sync_admission.lock() {
            for record in admissions.records.values_mut() {
                if matches!(record.phase, SyncAdmissionPhase::Accepted { job_id } if job_id == id) {
                    record.phase = SyncAdmissionPhase::Completed(batch.clone());
                }
            }
        }
    }

    /// 后台工作线程启动失败：批次按未执行结算并释放执行槽，保留可重试上下文。
    ///
    /// # Errors
    /// 批次不存在且不在最近结算中。
    pub fn sync_start_failed(&self, id: u64) -> Result<SyncBatch, ServiceError> {
        let active = {
            let mut slot = lock(&self.sync)?;
            if slot.as_ref().is_some_and(|active| active.job.id == id) {
                Some(slot.take().ok_or(ServiceError::Stale("sync_job"))?)
            } else {
                None
            }
        };
        if let Some(mut active) = active {
            for item in &mut active.batch.items {
                if matches!(item.outcome, SyncOutcome::NotRun) {
                    item.next_step = Some("retry");
                }
            }
            return Ok(self.settle_sync_active(active));
        }
        lock(&self.last_sync)?
            .clone()
            .filter(|batch| batch.id == id)
            .ok_or(ServiceError::Stale("sync_job"))
    }

    /// 是否还有未落定的同步批次；与激活门共用判定。
    #[must_use]
    pub fn sync_busy(&self) -> bool {
        self.sync.lock().is_ok_and(|slot| slot.is_some())
    }

    /// 目标是否被同步占用；占用只报可重试的忙，不标坏文件。
    #[must_use]
    pub fn sync_occupies(&self, photo_id: &str) -> bool {
        self.sync.lock().is_ok_and(|slot| {
            slot.as_ref().is_some_and(|active| {
                active
                    .job
                    .targets
                    .iter()
                    .any(|target| target.photo_id == photo_id)
            })
        })
    }

    /// 接纳一次按项同步：核对组、当前源、令牌与修订，冻结补丁和目标清单。
    ///
    /// 旧普通写必须真实排空后才允许接纳；空目标、空项、冻结态、无存档都不启动。
    ///
    /// # Errors
    ///
    /// 没有组／会话、令牌过期、目标不在组内、保存未落定、范围为空或已有批次在跑。
    pub fn sync_begin(&self, req: SyncRequest) -> Result<SyncJob, ServiceError> {
        // 与 open/open_group/activate 共用接纳门：批未落定时禁止换组。
        self.begin_switch()?;
        let result = self.sync_job(&req, true);
        let confirmation = req.source_confirmation;
        let result = result.and_then(|job| self.install_sync(job, confirmation.as_ref()));
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    /// UI03 T04：同步确认窗的只读预查。按组顺序取目标，逐项分块摘要原片后在同一
    /// 只读快照里取方案头与当前指针；不激活目标、不显影、不写库、不占批位。
    /// 已知不可用保留行与原因，正文与实际兼容性留给正式准备流程验证。
    ///
    /// # Errors
    ///
    /// 无工作区、预查目标为空、组不匹配、原片不可用或存档不可读。
    pub fn sync_precheck(&self, req: &SyncPrecheckRequest) -> Result<SyncPrecheck, ServiceError> {
        let (group, versions) = self.sync_scope(&req.workspace_id)?;
        if req.target_ids.is_empty() {
            return Err(ServiceError::Fault("sync.precheck_empty"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let max_bytes = self.budget.config().max_source_bytes;
        let mut rows = Vec::with_capacity(req.target_ids.len());
        for photo_id in &req.target_ids {
            let entry = group
                .find(photo_id)
                .ok_or(ServiceError::Fault("sync.target_shape"))?;
            let location = sync_location(entry);
            let file_key = sync_file_key(&entry.path);
            let always = || true;
            let Ok((canonical, sha)) =
                crate::export_manifest::digest_bounded(&entry.path, max_bytes, &always)
            else {
                rows.push(SyncPrecheckRow {
                    photo_id: photo_id.clone(),
                    name: entry.name.clone(),
                    binding_sha256: None,
                    location,
                    file_key,
                    status: "unavailable",
                    reason: Some("source.unavailable"),
                    variants: Vec::new(),
                    current_variant_id: None,
                    preferred_variant_id: None,
                });
                continue;
            };
            let binding = SourceBinding::new(canonical, sha.clone());
            if entry
                .expected_binding
                .as_ref()
                .is_some_and(|expected| expected.sha256 != sha)
            {
                rows.push(SyncPrecheckRow {
                    photo_id: photo_id.clone(),
                    name: entry.name.clone(),
                    binding_sha256: None,
                    location,
                    file_key,
                    status: "unavailable",
                    reason: Some("source.changed"),
                    variants: Vec::new(),
                    current_variant_id: None,
                    preferred_variant_id: None,
                });
                continue;
            }
            let snapshot = archive.variant_headers_snapshot(&binding)?;
            let (status, reason) = match snapshot.status {
                crate::HeaderStatus::Ready => ("ready", snapshot.reason),
                crate::HeaderStatus::NoRecord => ("noRecord", snapshot.reason),
                crate::HeaderStatus::Unavailable => (
                    "unavailable",
                    Some(snapshot.reason.unwrap_or("archive.unavailable")),
                ),
            };
            let current_variant_id = snapshot
                .variants
                .iter()
                .find(|v| v.current)
                .map(|v| v.variant_id.clone());
            rows.push(SyncPrecheckRow {
                photo_id: photo_id.clone(),
                name: entry.name.clone(),
                binding_sha256: Some(sha),
                location,
                file_key,
                status,
                reason,
                variants: snapshot.variants,
                current_variant_id,
                preferred_variant_id: versions.get(photo_id).cloned(),
            });
        }
        Ok(SyncPrecheck {
            workspace_id: group.id,
            rows,
        })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "同步接纳的归属与清单核对集中在同一临界区"
    )]
    fn sync_job(&self, req: &SyncRequest, drain: bool) -> Result<SyncJob, ServiceError> {
        if self.sync_busy() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        if req.target_ids.is_empty()
            || (req.keys.is_empty()
                && req.lut == crate::patch::LutPatchSelection::Unselected
                && req.film.keys.is_empty()
                && req.light_color_keys.is_empty()
                && !req.segments.raw_develop
                && !req.segments.geometry
                && req.auto_mask_ids.is_empty()
                && req.creative_keys.is_empty()
                && req.portrait_keys.is_empty())
        {
            return Err(ServiceError::Fault("sync.empty"));
        }
        let (group, _) = self.sync_scope(&req.workspace_id)?;
        let FrozenReference {
            binding: source_binding,
            extent: source_extent,
            document: source_confirmed,
        } = if let Some(source) = req
            .source_confirmation
            .as_ref()
            .filter(|source| source.saved_reference)
        {
            if source.source_photo_id != req.source_photo_id
                || source.activation_id != req.activation_id
                || source.revision != Some(req.base_revision)
                || source.variant_id != req.source_variant_id
            {
                return Err(ServiceError::Stale("sync.source"));
            }
            self.load_saved_sync_reference(&group, source, Some(req.activation_id))?
        } else {
            self.active_sync_source(req, &group)?
        };
        // C20：胶片/LUT 用独立选择键，不进 C05 标量白名单；无效标量键整单拒绝，
        // 不再把选择错误吞成「无标量项」。
        let scalar_keys: Vec<String> = req
            .keys
            .iter()
            .filter(|key| {
                key.as_str() != crate::patch::LUT_PATCH_KEY
                    && !lumicraft_core::FILM_SELECT_KEYS.contains(&key.as_str())
            })
            .cloned()
            .collect();
        let selected = if scalar_keys.is_empty() {
            Vec::new()
        } else {
            patch::select_keys(&scalar_keys)?
        };
        // C20：非法／重复的胶片选择整单拒绝，不吞坏项。
        patch::select_film_keys(&req.film.keys)?;
        // V4-10：创意风格选择键同样整单校验。
        patch::select_creative_keys(&req.creative_keys)?;
        // V3-14/4.1：从参考冻结选中的蒙版意图（只含种类/规则版本/参数，不传轮廓/笔迹）。
        let mask_intents: BTreeMap<_, _> = source_confirmed
            .manual_masks
            .iter()
            .flat_map(|segment| &segment.masks)
            .filter(|mask| mask.enabled && req.auto_mask_ids.contains(&mask.id))
            .map(|mask| {
                (
                    mask.id,
                    lumicraft_core::sync_masks::extract_mask_intent(mask),
                )
            })
            .collect();
        if mask_intents.len() != req.auto_mask_ids.len() {
            return Err(ServiceError::Stale("sync.mask_selection"));
        }
        let mut patch = patch::capture(&source_confirmed, &selected);
        let local_lut = patch::capture_lut(&source_confirmed, req.lut);
        let film = patch::capture_film(&source_confirmed, &req.film);
        let light = patch::capture_light(&source_confirmed, &req.light_color_keys)?;
        let creative = patch::capture_creative_style(&source_confirmed, &req.creative_keys);
        let portrait_plans = portrait_plan::source_plans(&source_confirmed, &req.portrait_keys)?;
        // V3-10：光色按项使用 v4 信封，可与标量／LUT／胶片共存（与预设流程同规则）。
        if let Some(light) = light {
            patch.format_version = crate::patch::PATCH_FORMAT_VERSION_V4;
            patch.light_color = Some(light);
            patch.local_lut = local_lut;
            patch.film = film;
        } else if film.is_some() {
            patch.format_version = crate::patch::PATCH_FORMAT_VERSION_V3;
            patch.local_lut = local_lut;
            patch.film = film;
        } else if local_lut.is_some() {
            patch.format_version = crate::patch::PATCH_FORMAT_VERSION_V2;
            patch.local_lut = local_lut;
        }
        // V4-10：创意风格可与标量/光色/LUT/胶片共存，使用 v6 信封。
        if let Some(creative) = creative {
            patch.format_version = crate::patch::PATCH_FORMAT_VERSION_V6;
            patch.creative_style = Some(creative);
        }
        // V4-13：全图 LUT 序列升到 v7 信封。
        crate::patch::set_capture_version(&mut patch);
        let segments = req.segments;
        // 选中非零引用时先验资源；失败不占用任何目标，也不部分应用。
        // V3-14/4.1：只选蒙版时 patch 为空（无 LUT/胶片/光色可调），
        // 空 patch 没有资源可验，跳过 validate 的 EmptySelection（蒙版意图另行冻结）。
        let patch_has_content = !patch.entries.is_empty()
            || patch.local_lut.is_some()
            || patch.film.is_some()
            || patch.light_color.is_some()
            || patch.creative_style.is_some();
        if patch_has_content {
            self.verify_patch_resources(&patch)?;
        }

        if !self.archive_attached() {
            return Err(ServiceError::Fault("archive.detached"));
        }
        // 普通保存必须真实排空：不能用 `attach` 清掉在途元数据当作完成。
        if drain {
            self.drain_ordinary_writes()?;
        }

        let targets = sync_target_rows(req, &group)?;
        if targets.is_empty() {
            return Err(ServiceError::Fault("sync.empty"));
        }
        let mut seen_row_actions = std::collections::BTreeSet::new();
        for choice in &req.row_actions {
            let target = targets
                .iter()
                .find(|target| choice.matches(target))
                .ok_or(ServiceError::Fault("sync.row_action"))?;
            if !seen_row_actions.insert(target.row_id) {
                return Err(ServiceError::Fault("sync.row_action"));
            }
        }
        let mut impact_keys: Vec<String> = selected.iter().map(|key| (*key).to_string()).collect();
        impact_keys.extend(req.light_color_keys.iter().cloned());
        impact_keys.extend(req.film.keys.iter().cloned());
        if req.lut != crate::patch::LutPatchSelection::Unselected {
            impact_keys.push(crate::patch::LUT_PATCH_KEY.to_string());
        }
        impact_keys.extend(req.creative_keys.iter().cloned());
        if req.segments.raw_develop {
            impact_keys.push("segment.raw_develop".to_string());
        }
        if req.segments.geometry {
            impact_keys.push("segment.geometry".to_string());
        }
        Ok(SyncJob {
            id: self.sync_seq.fetch_add(1, Ordering::SeqCst),
            batch_id: crate::archive::new_id("sync-"),
            workspace_id: req.workspace_id.clone(),
            source_photo_id: req.source_photo_id.clone(),
            source: source_binding,
            activation_id: req.activation_id,
            edit_context: req.edit_context,
            base_revision: req.base_revision,
            source_variant_id: req.source_variant_id.clone(),
            patch,
            source_confirmed,
            segments,
            mask_intents,
            mask_choices: Vec::new(),
            frozen_rows: None,
            source_extent,
            targets,
            impact_keys,
            portrait_plans,
            portrait_choices: req.portrait_targets.clone(),
            row_actions: req.row_actions.clone(),
            undo_predecessor: None,
        })
    }

    fn active_sync_source(
        &self,
        req: &SyncRequest,
        group: &crate::workspace::Workspace,
    ) -> Result<FrozenReference, ServiceError> {
        let state = lock(&self.state)?;
        if state.workspace.as_ref().map(|workspace| &workspace.id) != Some(&group.id) {
            return Err(ServiceError::Stale("workspace"));
        }
        if state.activation_id != req.activation_id {
            return Err(ServiceError::Stale("activation"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let source_binding = state
            .binding
            .clone()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // UI03 R01：正式面板携带完整来源确认时，逐字段核对实际当前图、绑定、激活、
        // 上下文、方案与确切确认；缺参（如来源计划）不回退成通配。无确认时沿用旧夹具路径。
        if let Some(confirmed) = req.source_confirmation.as_ref() {
            if group.current.as_deref() != Some(confirmed.source_photo_id.as_str())
                || req.source_photo_id != confirmed.source_photo_id
            {
                return Err(ServiceError::Stale("sync.source"));
            }
            if confirmed.binding_sha256 != source_binding.sha256
                || confirmed.activation_id != req.activation_id
                || confirmed.edit_context != req.edit_context
            {
                return Err(ServiceError::Stale("sync.source"));
            }
            let variant_ok = if confirmed.no_record {
                // 合法尚无已存身份：既可能是本会话未建档，也可能是首次保存后
                // 同激活已建立默认方案头（显式 no_record 且不携带方案身份/修订令牌）；
                // 来源仍绑定当前激活、原片、上下文与确切修订，不接受非空方案身份冒充。
                state
                    .variant
                    .as_ref()
                    .is_none_or(|v| v.variant_id.is_empty() && v.revision_token.is_empty())
                    || (confirmed.variant_id.as_deref().is_some_and(str::is_empty)
                        && confirmed
                            .revision_token
                            .as_deref()
                            .is_some_and(str::is_empty)
                        && confirmed.revision == Some(ledger.revision()))
            } else {
                let id_ok = confirmed
                    .variant_id
                    .as_deref()
                    .is_some_and(|id| !id.is_empty());
                let rev_ok = confirmed.revision == Some(ledger.revision());
                let token_ok = state.variant.as_ref().is_some_and(|v| {
                    confirmed.revision_token.as_deref() == Some(v.revision_token.as_str())
                });
                id_ok
                    && rev_ok
                    && token_ok
                    && state.variant.as_ref().is_some_and(|v| {
                        confirmed.variant_id.as_deref() == Some(v.variant_id.as_str())
                    })
            };
            if !variant_ok {
                return Err(ServiceError::Stale("sync.source"));
            }
        } else if !self.expected_variant_matches(
            state.variant.as_ref().map_or("", |v| v.variant_id.as_str()),
            &source_binding,
            req.source_variant_id.as_deref(),
        ) {
            return Err(ServiceError::Stale("variant"));
        }
        if ledger.is_frozen() || ledger.has_draft() || ledger.edit_context() != req.edit_context {
            return Err(ServiceError::Stale("edit_context"));
        }
        if ledger.revision() != req.base_revision {
            return Err(ServiceError::Stale("revision"));
        }
        let extent = state
            .session
            .as_ref()
            .ok_or(ServiceError::NoSession)?
            .source
            .effective_size;
        Ok(FrozenReference {
            binding: source_binding,
            extent,
            document: ledger.confirmed().clone(),
        })
    }

    /// Read the exact saved reference without activating a photo or changing its version pointer.
    ///
    /// # Errors
    /// The reference no longer belongs to this workspace, original, or revision.
    pub fn sync_saved_source(
        &self,
        workspace_id: &str,
        reference: &SyncSourceConfirmation,
    ) -> Result<(u64, EditDocument), ServiceError> {
        let activation = self.activation_id();
        let (group, _) = self.sync_scope(workspace_id)?;
        let source = self.load_saved_sync_reference(&group, reference, Some(activation))?;
        Ok((activation, source.document))
    }

    fn load_saved_sync_reference(
        &self,
        group: &crate::workspace::Workspace,
        reference: &SyncSourceConfirmation,
        activation: Option<u64>,
    ) -> Result<FrozenReference, ServiceError> {
        if reference.no_record || !reference.saved_reference {
            return Err(ServiceError::Fault("sync.source_unsaved"));
        }
        let entry = group
            .find(&reference.source_photo_id)
            .ok_or(ServiceError::Stale("sync.source"))?;
        let id = reference
            .variant_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or(ServiceError::Fault("sync.source_unsaved"))?;
        let prepared = self.prepare_source(&entry.path)?;
        if prepared.binding.sha256 != reference.binding_sha256
            || entry
                .expected_binding
                .as_ref()
                .is_some_and(|expected| expected.sha256 != prepared.binding.sha256)
        {
            return Err(ServiceError::Stale("sync.source"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let source = &prepared.session.source;
        let extent = source.effective_size;
        let Lookup::Matched(record) = archive.lookup_variant(
            &prepared.binding,
            Some(id),
            source.source_kind(),
            extent,
            true,
        )?
        else {
            return Err(ServiceError::Stale("sync.source"));
        };
        if record.variant_id != id
            || Some(record.revision) != reference.revision
            || Some(record.revision_token.as_str()) != reference.revision_token.as_deref()
        {
            return Err(ServiceError::Stale("sync.source"));
        }
        if activation.is_some_and(|id| id != self.activation_id())
            || self.sync_scope(&group.id)?.0 != *group
        {
            return Err(ServiceError::Stale("sync.source"));
        }
        Ok(FrozenReference {
            binding: prepared.binding,
            extent,
            document: record.document,
        })
    }

    fn install_sync(
        &self,
        mut job: SyncJob,
        confirm: Option<&SyncSourceConfirmation>,
    ) -> Result<SyncJob, ServiceError> {
        let mut slot = lock(&self.sync)?;
        if slot.is_some() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        if confirm.is_some() {
            self.check_sync_reference(&job, confirm)?;
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        job.undo_predecessor = archive.latest_sync_undo()?.map(|record| record.batch_id);
        *lock(&self.last_sync)? = None;
        *lock(&self.last_sync_job)? = None;
        *slot = Some(ActiveSync {
            batch: new_sync_batch(&job),
            job: job.clone(),
            stop: Arc::new(AtomicBool::new(false)),
            retry_targets: None,
        });
        Ok(job)
    }

    fn check_sync_reference(
        &self,
        job: &SyncJob,
        confirm: Option<&SyncSourceConfirmation>,
    ) -> Result<(), ServiceError> {
        if let Some(source) = confirm.filter(|source| source.saved_reference) {
            let (group, _) = self.sync_scope(&job.workspace_id)?;
            let reference =
                self.load_saved_sync_reference(&group, source, Some(job.activation_id))?;
            if reference.binding != job.source {
                return Err(ServiceError::Stale("sync.source"));
            }
            return Ok(());
        }
        let state = lock(&self.state)?;
        let current = state.workspace.as_ref().is_some_and(|group| {
            group.id == job.workspace_id
                && group.current.as_deref() == Some(job.source_photo_id.as_str())
        });
        let matches_variant = confirm.is_none_or(|confirm| {
            if confirm.no_record {
                state
                    .variant
                    .as_ref()
                    .is_none_or(|v| v.variant_id.is_empty() && v.revision_token.is_empty())
                    || (confirm.variant_id.as_deref().is_some_and(str::is_empty)
                        && confirm.revision_token.as_deref().is_some_and(str::is_empty)
                        && confirm.revision == Some(job.base_revision))
            } else {
                state.variant.as_ref().is_some_and(|v| {
                    Some(v.variant_id.as_str()) == confirm.variant_id.as_deref()
                        && Some(v.revision_token.as_str()) == confirm.revision_token.as_deref()
                })
            }
        });
        if current
            && matches_variant
            && state.activation_id == job.activation_id
            && state.binding.as_ref() == Some(&job.source)
            && state.ledger.as_ref().is_some_and(|ledger| {
                !ledger.is_frozen()
                    && !ledger.has_draft()
                    && ledger.revision() == job.base_revision
                    && ledger.edit_context() == job.edit_context
            })
        {
            Ok(())
        } else {
            Err(ServiceError::Stale("sync.source"))
        }
    }

    /// 在后台工作位串行跑完一批；同一时刻只有一批。
    ///
    /// # Errors
    ///
    /// 作业编号不存在。
    pub fn sync_start(self: &Arc<Self>, id: u64) -> Result<(), ServiceError> {
        let service = Arc::clone(self);
        std::thread::Builder::new()
            .name(format!("lumicraft-sync-{id}"))
            .spawn(move || {
                let _ = service.sync_drive(id);
            })
            .map_err(|_| ServiceError::Busy("sync.thread"))?;
        Ok(())
    }

    /// 同步跑完一批；测试可直接驱动，桌面走 [`Self::sync_start`]。
    ///
    /// # Errors
    ///
    /// 作业编号不存在。
    pub fn sync_drive(&self, id: u64) -> Result<SyncBatch, ServiceError> {
        let targets = {
            let slot = lock(&self.sync)?;
            let Some(active) = slot.as_ref() else {
                return Err(ServiceError::Stale("sync_job"));
            };
            if active.job.id != id {
                return Err(ServiceError::Stale("sync_job"));
            }
            active
                .retry_targets
                .as_ref()
                .unwrap_or(&active.job.targets)
                .clone()
        };
        for target in targets {
            let stop = {
                let slot = lock(&self.sync)?;
                slot.as_ref()
                    .and_then(|active| (active.job.id == id).then(|| Arc::clone(&active.stop)))
            };
            let Some(stop) = stop else {
                return Err(ServiceError::Stale("sync_job"));
            };
            if stop.load(Ordering::SeqCst) {
                self.sync_mark(
                    id,
                    target.row_id,
                    SyncOutcome::NotRun,
                    true,
                    None,
                    Vec::new(),
                )?;
                continue;
            }
            let frozen_outcome = {
                let slot = lock(&self.sync)?;
                slot.as_ref()
                    .and_then(|active| active.job.frozen_rows.as_ref())
                    .and_then(|rows| rows.get(&target.row_id))
                    .and_then(|row| match row {
                        FrozenSyncRow::Unavailable(outcome) => Some(outcome.clone()),
                        FrozenSyncRow::Candidate(_) => None,
                    })
            };
            let (outcome, saved, applied) = if let Some(outcome) = frozen_outcome {
                (outcome, None, Vec::new())
            } else {
                match self.sync_prepare_target(id, &target) {
                    Ok(SyncPrepareOutcome::Ready(prepared)) => {
                        let applied = sync_applied_items(&prepared.impact);
                        match self.sync_commit_target_inner(&prepared) {
                            Ok((outcome, saved)) => {
                                let applied = if matches!(outcome, SyncOutcome::Saved { .. }) {
                                    applied
                                } else {
                                    Vec::new()
                                };
                                (outcome, saved, applied)
                            }
                            Err(error) => (sync_failed(&error), None, Vec::new()),
                        }
                    }
                    Ok(SyncPrepareOutcome::Unchanged) => (SyncOutcome::Unchanged, None, Vec::new()),
                    Ok(
                        SyncPrepareOutcome::Skipped { reason }
                        | SyncPrepareOutcome::Conflict { reason, .. },
                    ) => (SyncOutcome::Skipped { reason }, None, Vec::new()),
                    Err(error) => (sync_failed(&error), None, Vec::new()),
                }
            };
            self.sync_mark(id, target.row_id, outcome, false, saved, applied)?;
            self.pause_sync_row();
        }
        self.sync_finish(id)
    }

    /// FIX09 T07：重试最近一批未完成的行。沿用冻结作业的同一次参考与选项，
    /// 只带回写失败、基线待复核与未执行行；已成功、无变化和主动跳过项不补写。
    /// 新作业沿用同一批身份前缀，撤销入口仍归同一批。
    ///
    /// # Errors
    /// 最近没有已结算的同步批次、无可重试行或作业接纳失败。
    pub fn sync_retry_unfinished(&self) -> Result<SyncBatch, ServiceError> {
        let id = lock(&self.last_sync)?
            .as_ref()
            .map(|batch| batch.id)
            .ok_or(ServiceError::Fault("retry.no_batch"))?;
        self.sync_retry_batch(id)
    }

    /// 在当前批次内重试仍有效的冻结行。
    ///
    /// # Errors
    /// 批次过期、已撤销或没有可重试行。
    pub fn sync_retry_batch(&self, id: u64) -> Result<SyncBatch, ServiceError> {
        self.begin_switch()?;
        let prepared = self.install_sync_retry(id);
        self.switching.store(false, Ordering::SeqCst);
        self.sync_drive(prepared?)
    }

    fn retry_baseline(
        &self,
        id: u64,
    ) -> Result<(SyncJob, SyncBatch, Vec<SyncTarget>), ServiceError> {
        if self.sync_busy() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        let batch = lock(&self.last_sync)?
            .clone()
            .filter(|batch| batch.id == id)
            .ok_or(ServiceError::Stale("retry.batch"))?;
        let job = lock(&self.last_sync_job)?
            .clone()
            .filter(|job| job.id == id)
            .ok_or(ServiceError::Stale("retry.batch"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        self.sync_scope(&job.workspace_id)
            .map_err(|_| ServiceError::Stale("retry.batch"))?;
        Self::check_sync_retry_receipt(&job, &batch, &archive)?;
        let targets: Vec<_> = job
            .targets
            .iter()
            .zip(&batch.items)
            .filter(|(_, item)| {
                matches!(
                    item.outcome,
                    SyncOutcome::Failed { .. }
                        | SyncOutcome::NotRun
                        | SyncOutcome::Skipped {
                            reason: "sync.target_stale"
                        }
                )
            })
            .map(|(target, _)| target.clone())
            .collect();
        if targets.is_empty() {
            return Err(ServiceError::Fault("retry.none"));
        }
        Ok((job, batch, targets))
    }

    fn install_sync_retry(&self, id: u64) -> Result<u64, ServiceError> {
        let (mut job, batch, targets) = self.retry_baseline(id)?;
        job.id = self.sync_seq.fetch_add(1, Ordering::SeqCst);
        self.install_reviewed_retry(job, batch, targets)
    }

    fn install_reviewed_retry(
        &self,
        job: SyncJob,
        mut batch: SyncBatch,
        targets: Vec<SyncTarget>,
    ) -> Result<u64, ServiceError> {
        let mut slot = lock(&self.sync)?;
        if slot.is_some() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        batch.id = job.id;
        batch.done = false;
        batch.stopped = false;
        let id = job.id;
        *slot = Some(ActiveSync {
            job,
            batch,
            stop: Arc::new(AtomicBool::new(false)),
            retry_targets: Some(targets),
        });
        Ok(id)
    }

    fn check_sync_retry_receipt(
        job: &SyncJob,
        batch: &SyncBatch,
        archive: &crate::archive::Archive,
    ) -> Result<(), ServiceError> {
        let saved_count = batch
            .items
            .iter()
            .filter(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
            .count();
        let latest = archive.latest_sync_undo()?;
        let accepted = if saved_count == 0 {
            latest.as_ref().map(|record| &record.batch_id) == job.undo_predecessor.as_ref()
        } else {
            latest.as_ref().is_some_and(|record| {
                record.batch_id == job.batch_id && record.entries.len() == saved_count
            })
        };
        if accepted {
            Ok(())
        } else {
            Err(ServiceError::Stale("retry.batch"))
        }
    }

    /// 请求停止剩余目标；已提交项不回滚。
    ///
    /// # Errors
    ///
    /// 作业编号不存在或批次已结算。
    pub fn sync_stop(&self, id: u64) -> Result<(), ServiceError> {
        let slot = lock(&self.sync)?;
        let Some(active) = slot.as_ref() else {
            return Err(ServiceError::Stale("sync_job"));
        };
        if active.job.id != id {
            return Err(ServiceError::Stale("sync_job"));
        }
        active.stop.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// 批次当前回执。`None` 表示作业已结算或编号不匹配。
    #[must_use]
    pub fn sync_status(&self, id: u64) -> Option<SyncBatch> {
        if let Some(batch) = lock(&self.sync).ok().and_then(|slot| {
            slot.as_ref()
                .filter(|a| a.job.id == id)
                .map(|a| a.batch.clone())
        }) {
            return Some(batch);
        }
        lock(&self.last_sync)
            .ok()
            .and_then(|slot| slot.as_ref().filter(|batch| batch.id == id).cloned())
    }

    /// 单目标只读准备：源读取／正式解码／只读查档／补丁合并，不碰会话与保存队列。
    ///
    /// `Skipped` 表示原片已替换或坏档：跳过，不套默认基线；`Unchanged` 是
    /// 归一化后等价值，不能报成跳过或已保存。
    ///
    /// # Errors
    ///
    /// 作业不存在、目标不在作业内、预算不足、补丁不可应用。
    #[allow(
        clippy::too_many_lines,
        reason = "准备阶段按二选一期望分支核对精确头，集中在一处便于审计"
    )]
    pub fn sync_prepare_target(
        &self,
        id: u64,
        target: &SyncTarget,
    ) -> Result<SyncPrepareOutcome, ServiceError> {
        let job = {
            let slot = lock(&self.sync)?;
            let active = slot
                .as_ref()
                .filter(|a| a.job.id == id)
                .ok_or(ServiceError::Stale("sync_job"))?;
            if !active.job.targets.contains(target) {
                return Err(ServiceError::Stale("sync_target"));
            }
            active.job.clone()
        };
        if let Some(FrozenSyncRow::Unavailable(outcome)) = job
            .frozen_rows
            .as_ref()
            .and_then(|rows| rows.get(&target.row_id))
        {
            return match outcome {
                SyncOutcome::Skipped { reason } => Ok(SyncPrepareOutcome::Skipped { reason }),
                SyncOutcome::Unchanged => Ok(SyncPrepareOutcome::Unchanged),
                SyncOutcome::Failed { .. } | SyncOutcome::Saved { .. } | SyncOutcome::NotRun => {
                    Ok(SyncPrepareOutcome::Skipped {
                        reason: "sync.preview_unavailable",
                    })
                }
            };
        }
        match self.prepare_sync_target(&job, target)? {
            SyncPrepareOutcome::Conflict { reason, .. } => {
                Ok(SyncPrepareOutcome::Skipped { reason })
            }
            outcome => Ok(outcome),
        }
    }

    #[allow(clippy::too_many_lines)]
    fn prepare_sync_target(
        &self,
        job: &SyncJob,
        target: &SyncTarget,
    ) -> Result<SyncPrepareOutcome, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let prepared = self.prepare_source(&target.path)?;
        let mut session = prepared.session;
        let binding = prepared.binding;
        if job.workspace_id.starts_with("set-sync:") && {
            let state = lock(&self.state)?;
            state.binding.as_ref() == Some(&binding)
                && state
                    .variant
                    .as_ref()
                    .filter(|entry| !entry.variant_id.is_empty())
                    .map(|entry| &entry.variant_id)
                    == target.variant_id.as_ref()
                && state
                    .workspace
                    .as_ref()
                    .is_some_and(|group| group.current.is_some())
        } {
            return Ok(SyncPrepareOutcome::Skipped {
                reason: "sync.target_active_version",
            });
        }
        // UI03 R02：展示时核对过原片摘要，准备时重验；摘要变了就不是同一目标。
        if target
            .expected_sha256
            .as_deref()
            .is_some_and(|sha| sha != binding.sha256)
        {
            return Ok(SyncPrepareOutcome::Skipped {
                reason: "sync.target_changed",
            });
        }
        let kind: SourceKind = session.source.source_kind();
        let extent = session.source.effective_size;
        // 展示过的预期就是写入时的预期：准备阶段不查当前头、不刷新这个值。
        let (document, expected, expected_token, versions) = match target.expectation.as_ref() {
            Some(SyncTargetExpectation::Exact {
                variant_id,
                revision,
                revision_token,
            }) => {
                let record = match archive.lookup_variant(
                    &binding,
                    Some(variant_id.as_str()),
                    kind,
                    extent,
                    true,
                )? {
                    Lookup::Matched(record)
                        if record.revision == *revision
                            && record.revision_token == *revision_token =>
                    {
                        record
                    }
                    _ => {
                        return Ok(SyncPrepareOutcome::Skipped {
                            reason: "sync.target_stale",
                        });
                    }
                };
                (
                    record.document,
                    Some(record.revision),
                    Some(revision_token.clone()),
                    Some(record.image_versions),
                )
            }
            Some(SyncTargetExpectation::NoRecord) => {
                // R03：确认无档必须是同路径两表都无记录；Lookup::Clean 正是该结论，
                // 后来的建档或歧义都按冲突跳过，绝不吞进"无档"。
                match archive.lookup_variant(&binding, None, kind, extent, true)? {
                    Lookup::Clean => (EditDocument::baseline(), None, None, None),
                    _ => {
                        return Ok(SyncPrepareOutcome::Skipped {
                            reason: "sync.target_stale",
                        });
                    }
                }
            }
            None => {
                let result = if let Some(expected) = target.expected_revision {
                    match archive.lookup_variant(
                        &binding,
                        target.variant_id.as_deref(),
                        kind,
                        extent,
                        true,
                    )? {
                        Lookup::Matched(record) if record.revision == expected => {
                            (record.document, Some(record.revision))
                        }
                        _ => {
                            return Ok(SyncPrepareOutcome::Skipped {
                                reason: "sync.target_stale",
                            });
                        }
                    }
                } else {
                    match archive.lookup_variant(
                        &binding,
                        target.variant_id.as_deref(),
                        kind,
                        extent,
                        true,
                    )? {
                        Lookup::Matched(record) => (record.document, Some(record.revision)),
                        Lookup::Clean => (EditDocument::baseline(), None),
                        Lookup::SourceChanged { .. } | Lookup::Incompatible(_) => {
                            return Ok(SyncPrepareOutcome::Skipped {
                                reason: "sync.source_changed",
                            });
                        }
                    }
                };
                (result.0, result.1, None, None)
            }
        };
        // V4-10/6/15：目标基线引用的 LUT 已失联时无法生成真实前后图，按待恢复/排除处理。
        if self.document_has_missing_lut(&document) {
            return Ok(SyncPrepareOutcome::Skipped {
                reason: "target.lut_missing",
            });
        }
        // C13 D3：先结构校验，再按每个目标核对显式选中的非零 LUT；失联只跳过本目标，
        // 不部分覆盖同一目标的其它字段，也不影响其它目标。
        // V3-14/4.1：只选蒙版时 patch 为空，无资源可验，跳过空 patch 校验。
        let job_patch_has_content = !job.patch.entries.is_empty()
            || job.patch.local_lut.is_some()
            || job.patch.film.is_some()
            || job.patch.light_color.is_some()
            || job.patch.creative_style.is_some();
        if job_patch_has_content && self.verify_patch_resources(&job.patch).is_err() {
            return Ok(SyncPrepareOutcome::Skipped {
                reason: "sync.lut_unavailable",
            });
        }
        // V3-10：与试套／确认共用唯一合并入口，光色按项按源／目标组开关语义合并，
        // 组开关使保留值生效、显式复位与停用组都与单张保存逐字节一致。
        // V3-14/4.1：只选蒙版时 patch 为空，无全局调整可合并，保留目标文档原样；
        // 蒙版变化由提交阶段的重新识别/套参数承担。
        let mut effect_rows = Vec::new();
        let mut merged = if job_patch_has_content {
            // V4-13：同步的冲突处理在下方按 row_action 决策；这里始终按已确认合成结果
            // 计算影响（含旧单条 LUT 对多条目标的整组替换），缺省仍按冲突跳过。
            let outcome = crate::style_preflight::merge_effective_lut(
                &document,
                &job.patch,
                &job.source_confirmed,
                kind,
                extent,
                true,
            )?;
            effect_rows = outcome.effects;
            outcome.document
        } else {
            document.clone()
        };
        // V3-10：段同步（RAW 手动显影／几何构图）按保守规则合并。不适用时保留目标原段，
        // 原因由 stable 码记录到诊断；不因此阻断其它已勾选的按项改动。
        let mut segment_skips = Vec::new();
        if job.segments.raw_develop || job.segments.geometry {
            let mut segment_outcome = crate::sync_segments::merge_segments(
                &merged,
                &job.source_confirmed,
                kind,
                job.source_extent,
                extent,
                job.segments,
            );
            // 不适用的段保留目标原值、不阻断其它已选改动；原因稳定码见 sync_segments。
            segment_skips.clone_from(&segment_outcome.skips);
            if segment_outcome.changed {
                let has_positioned_edits = merged.manual_masks.as_ref().is_some_and(|m| !m.is_empty())
                        || merged.sampled_repairs.is_some()
                        || !merged.local_regions.is_empty()
                        || !merged.repair_spots.is_empty()
                        || merged.warp.is_some()
                        || merged.refine.is_some()
                        // V3-21：自动景深/修正笔迹/局部范围/径向中心会随畸变错位；
                        // 仅全图方向拖影不受限（设计 §5.1）。
                        || merged.photo_blur.as_ref().is_some_and(
                            lumicraft_core::PhotoBlurSegment::has_positioned_edits,
                        )
                        // V3-22：图层树里的定位蒙版/修复/放置随畸变错位，保留目标原畸变。
                        || merged.layer_composition.as_ref().is_some_and(
                            lumicraft_core::LayerComposition::has_positioned_edits,
                        );
                if has_positioned_edits {
                    let before_lens = merged
                        .raw_develop
                        .as_ref()
                        .and_then(|raw| raw.lens.distortion_correction);
                    if let Some(raw) = &mut segment_outcome.document.raw_develop {
                        raw.lens.distortion_correction = before_lens;
                    }
                }
                merged = segment_outcome.document;
            }
        }
        // 用归一化后的内容身份判定是否真的变化，避免旧档等价值被误写成新修订。
        // V4-10/9：先按真实差异判断普通项目是否改动目标已有编辑/停用状态/作用范围；
        // 缺省整行跳过（含同行可新增项），明确替换或另建版本后才应用选中且适用的普通项。
        let before = document.clone().normalized(extent);
        let impact = impact::sync_impact(job, &document, &merged, &effect_rows, &segment_skips);
        let conflict = impact
            .iter()
            .any(|item| matches!(item.status, "replace" | "reset"));
        let row_action = job
            .row_actions
            .iter()
            .find(|choice| choice.matches(target))
            .map_or(SyncRowConflictAction::Default, |choice| choice.action);
        if conflict && row_action == SyncRowConflictAction::Default {
            return Ok(SyncPrepareOutcome::Conflict {
                reason: "sync.ordinary_conflict",
                impact,
            });
        }
        let row_new_version = row_action == SyncRowConflictAction::NewVersion;
        // V3-14/4.1：有蒙版同步意图时在提交阶段才识别/套参数，不能在此判 Unchanged
        // 而跳过整个目标（否则蒙版同步永远不执行）。
        if before.content_key() == merged.content_key()
            && job.mask_intents.is_empty()
            && job.portrait_plans.is_empty()
        {
            return Ok(SyncPrepareOutcome::Unchanged);
        }
        let revision = expected
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(ServiceError::Fault("sync.revision"))?;
        Arc::get_mut(&mut session)
            .ok_or(ServiceError::Fault("sync.session_shared"))?
            .set_input_profile(merged.input_profile);
        merged.validate(extent, kind)?;
        let before_versions = versions.unwrap_or_else(|| {
            lumicraft_io::snapshot_with_document(&session.source, &document, expected.unwrap_or(1))
                .versions
        });
        let variant_id = match target.expectation.as_ref() {
            Some(SyncTargetExpectation::Exact { variant_id, .. }) => Some(variant_id.clone()),
            _ => target.variant_id.clone(),
        };
        Ok(SyncPrepareOutcome::Ready(Box::new(PreparedSyncTarget {
            target: target.clone(),
            session,
            info: prepared.info,
            binding,
            document: merged,
            expected,
            expected_token,
            variant_id,
            revision,
            before_document: document,
            before_versions,
            impact,
            row_new_version,
            job: job.clone(),
        })))
    }

    /// 提交前复核原片，再按精确旧修订落档；不激活目标、不进当前保存队列。
    ///
    /// # Errors
    ///
    /// 原片被替换、事务冲突、存档不可写。
    pub fn sync_commit_target(
        &self,
        prepared: &PreparedSyncTarget,
    ) -> Result<SyncOutcome, ServiceError> {
        self.sync_commit_target_inner(prepared)
            .map(|(outcome, _)| outcome)
    }

    fn sync_commit_target_inner(
        &self,
        prepared: &PreparedSyncTarget,
    ) -> Result<(SyncOutcome, Option<SyncSavedVariant>), ServiceError> {
        let job = &prepared.job;
        let computed;
        let candidate = if let Some(rows) = &job.frozen_rows {
            match rows.get(&prepared.target.row_id) {
                Some(FrozenSyncRow::Candidate(candidate)) => candidate,
                Some(FrozenSyncRow::Unavailable(outcome)) => {
                    return Ok((outcome.clone(), None));
                }
                None => return Err(ServiceError::Stale("sync.preview")),
            }
        } else {
            computed = self.plan_sync_masks(prepared, &[])?;
            &computed
        };
        let document = &candidate.document;
        if let Some(outcome) = candidate.no_changes(prepared) {
            return Ok((outcome, None));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let identity = prepared.session.source.identity;
        let (_verified, _lease) = self.reopen_verified(&prepared.session.path, identity)?;
        let snapshot = lumicraft_io::snapshot_with_document(
            &prepared.session.source,
            document,
            prepared.revision,
        );
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        let _decoded = self.working_for(
            &prepared.session.source,
            &prepared.session.verified()?,
            &plan,
        )?;
        let exact = prepared
            .variant_id
            .as_deref()
            .zip(prepared.expected)
            .zip(prepared.expected_token.as_deref())
            .map(|((id, revision), token)| (id, revision, token));
        let saved = archive.commit_sync_row(&SyncWrite {
            batch_id: &job.batch_id,
            source_sha256: &job.source.sha256,
            workspace_id: &job.workspace_id,
            photo_id: &prepared.target.photo_id,
            row_id: prepared.target.row_id,
            binding: &prepared.binding,
            exact,
            no_record: matches!(
                prepared.target.expectation,
                Some(SyncTargetExpectation::NoRecord)
            ),
            new_version: candidate.new_version,
            legacy_variant: prepared.variant_id.as_deref(),
            legacy_revision: prepared.expected,
            revision: prepared.revision,
            document,
            versions: &snapshot.versions,
            before: &prepared.before_document,
            before_versions: &prepared.before_versions,
            objects: &candidate.objects,
        })?;
        Ok((
            SyncOutcome::Saved {
                revision: saved.revision,
            },
            Some(SyncSavedVariant {
                variant_id: saved.variant_id,
                variant_name: saved.variant_name,
                revision: saved.revision,
                revision_token: saved.revision_token,
                action: saved.action,
            }),
        ))
    }

    fn sync_mark(
        &self,
        id: u64,
        row_id: usize,
        outcome: SyncOutcome,
        stopped: bool,
        saved: Option<SyncSavedVariant>,
        applied: Vec<SyncAppliedItem>,
    ) -> Result<(), ServiceError> {
        let mut slot = lock(&self.sync)?;
        let Some(active) = slot.as_mut().filter(|a| a.job.id == id) else {
            return Err(ServiceError::Stale("sync_job"));
        };
        if let Some(item) = active.batch.items.get_mut(row_id) {
            item.outcome = outcome;
            item.saved = saved;
            item.applied = applied;
            item.next_step = sync_next_step(&item.outcome);
        }
        if stopped {
            active.batch.stopped = true;
        }
        Ok(())
    }

    fn sync_finish(&self, id: u64) -> Result<SyncBatch, ServiceError> {
        let active = {
            let mut slot = lock(&self.sync)?;
            if slot.as_ref().is_none_or(|a| a.job.id != id) {
                return Err(ServiceError::Stale("sync_job"));
            }
            slot.take().ok_or(ServiceError::Stale("sync_job"))?
        };
        Ok(self.settle_sync_active(active))
    }

    fn settle_sync_active(&self, mut active: ActiveSync) -> SyncBatch {
        active.batch.done = true;
        let id = active.job.id;
        if let Ok(mut last) = self.last_sync.lock() {
            *last = Some(active.batch.clone());
        }
        // FIX09 T07：保留冻结作业供「重试未完成」复用同一参考与选项。
        if let Ok(mut last_job) = self.last_sync_job.lock() {
            let mut job = active.job;
            if let Some(rows) = job.frozen_rows.take() {
                let mut rows = Arc::try_unwrap(rows).unwrap_or_default();
                rows.retain(|row_id, _| {
                    active.batch.items.get(*row_id).is_some_and(|item| {
                        matches!(
                            item.outcome,
                            SyncOutcome::Failed { .. }
                                | SyncOutcome::NotRun
                                | SyncOutcome::Skipped {
                                    reason: "sync.target_stale"
                                }
                        )
                    })
                });
                job.frozen_rows = Some(Arc::new(rows));
            }
            *last_job = Some(job);
        }
        self.record_sync_completed(id, &active.batch);
        active.batch
    }

    /// V3-10：撤销最近一批有成功写入的同步。逐项按写后 token／修订核对当前状态，
    /// 恢复前态文档或移除新建副本；有后续修改、被引用或原片变化的项目保留并给出原因。
    /// 已发布导出文件不在本入口管理范围。
    ///
    /// # Errors
    ///
    /// 无存档、无撤销凭据、无会话绑定，或凭据解码失败。
    pub fn sync_undo_batch(&self) -> Result<crate::archive::SyncUndoRecord, ServiceError> {
        let (record, blocked) = self.sync_undo_checked(None)?;
        if blocked.is_empty() {
            Ok(record)
        } else {
            Err(ServiceError::Fault("undo.partial"))
        }
    }

    fn assess_undo_entry(
        &self,
        archive: &crate::archive::Archive,
        entry: &crate::archive::UndoEntry,
    ) -> Result<UndoEntryCheck, ServiceError> {
        let assessment = archive.assess_sync_undo_entry(entry)?;
        if let Some(reason) = assessment.reason {
            return Ok(UndoEntryCheck {
                binding: assessment.binding,
                variant_name: assessment.variant_name,
                reason: Some(reason.to_string()),
            });
        }
        let Some(binding) = assessment.binding else {
            return Ok(UndoEntryCheck {
                binding: None,
                variant_name: assessment.variant_name,
                reason: Some("undo.locate".to_string()),
            });
        };
        if !binding.canonical_path.exists() {
            return Ok(UndoEntryCheck {
                binding: Some(binding),
                variant_name: assessment.variant_name,
                reason: Some("undo.source_missing".to_string()),
            });
        }
        match crate::export_manifest::digest_bounded(
            &binding.canonical_path,
            self.budget.config().max_source_bytes,
            &|| true,
        ) {
            Ok((path, digest)) if path == binding.canonical_path && digest == binding.sha256 => {}
            Ok(_) => {
                return Ok(UndoEntryCheck {
                    binding: Some(binding),
                    variant_name: assessment.variant_name,
                    reason: Some("undo.source_changed".to_string()),
                });
            }
            Err(_) => {
                return Ok(UndoEntryCheck {
                    binding: Some(binding),
                    variant_name: assessment.variant_name,
                    reason: Some("undo.archive".to_string()),
                });
            }
        }
        let (variant_id, _, _) = entry.action.written_head();
        let kind = entry.action.kind();
        let mut reason = None;
        {
            let state = lock(&self.state)?;
            if state.binding.as_ref() == Some(&binding) {
                let active_variant = state.variant.as_ref().map(|v| v.variant_id.as_str());
                let draft = state
                    .ledger
                    .as_ref()
                    .is_some_and(|ledger| ledger.has_draft() || ledger.is_frozen());
                match kind {
                    crate::archive::SyncUndoActionKind::Created => {
                        if active_variant == Some(variant_id) {
                            reason = Some("undo.active_version".to_string());
                        }
                    }
                    crate::archive::SyncUndoActionKind::Replaced
                    | crate::archive::SyncUndoActionKind::FirstSave => {
                        if active_variant == Some(variant_id) && draft {
                            reason = Some("undo.active_draft".to_string());
                        }
                    }
                }
            }
        }
        Ok(UndoEntryCheck {
            binding: Some(binding),
            variant_name: assessment.variant_name,
            reason,
        })
    }

    /// V4-10/13：撤回前只读预查：按文件和实际落盘版本列动作、可恢复状态与受阻原因。
    ///
    /// # Errors
    /// 没有可撤回凭据、批次不匹配、档库不可用或同步批次进行中。
    pub fn sync_undo_preview_checked(
        &self,
        batch_id: Option<&str>,
    ) -> Result<SyncUndoPreview, ServiceError> {
        if self.sync_busy() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .latest_sync_undo()?
            .filter(|record| !record.entries.is_empty())
            .ok_or(ServiceError::Fault("undo.none"))?;
        if batch_id.is_some_and(|id| id != record.batch_id) {
            return Err(ServiceError::Stale("undo.batch"));
        }
        let mut rows = Vec::with_capacity(record.entries.len());
        let mut entries = Vec::with_capacity(record.entries.len());
        let mut recoverable = Vec::new();
        for entry in &record.entries {
            let credential = SyncUndoCredential::from_entry(entry);
            let check = self.assess_undo_entry(&archive, entry)?;
            let is_recoverable = check.reason.is_none();
            if is_recoverable {
                recoverable.push(credential.clone());
            }
            entries.push(credential.clone());
            rows.push(SyncUndoRow {
                photo_id: entry.photo_id.clone(),
                row_id: entry.row_id,
                variant_id: credential.variant_id.clone(),
                variant_name: check.variant_name,
                revision: credential.revision,
                action: credential.action,
                recoverable: is_recoverable,
                reason: check.reason,
                credential,
            });
        }
        let token = self.sync_undo_seq.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&self.sync_undo_preview)? = Some(PendingUndoPreview {
            token,
            batch_id: record.batch_id.clone(),
            entries,
            recoverable,
        });
        let recoverable_count = rows.iter().filter(|row| row.recoverable).count();
        Ok(SyncUndoPreview {
            batch_id: record.batch_id,
            token,
            rows,
            recoverable_count,
        })
    }

    /// V4-10/13：只执行已展示为可恢复且明确选中的行；执行前重核版头、引用与活动状态。
    ///
    /// # Errors
    /// 预查过期、批次变化、凭据不在已展示可恢复集合内、档库不可用或已有同步运行。
    pub fn sync_undo_execute_checked(
        &self,
        batch_id: Option<&str>,
        preview_token: u64,
        credentials: &[SyncUndoCredential],
    ) -> Result<SyncUndoExecution, ServiceError> {
        self.begin_switch()?;
        let result = self.sync_undo_execute_inner(batch_id, preview_token, credentials);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    #[allow(clippy::too_many_lines)]
    fn sync_undo_execute_inner(
        &self,
        batch_id: Option<&str>,
        preview_token: u64,
        credentials: &[SyncUndoCredential],
    ) -> Result<SyncUndoExecution, ServiceError> {
        self.drain_ordinary_writes()?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .latest_sync_undo()?
            .filter(|record| !record.entries.is_empty())
            .ok_or(ServiceError::Fault("undo.none"))?;
        if batch_id.is_some_and(|id| id != record.batch_id) {
            return Err(ServiceError::Stale("undo.batch"));
        }
        let pending = {
            let mut slot = lock(&self.sync_undo_preview)?;
            let Some(pending) = slot.clone() else {
                return Err(ServiceError::Stale("undo.preview"));
            };
            if pending.token != preview_token || pending.batch_id != record.batch_id {
                return Err(ServiceError::Stale("undo.preview"));
            }
            if record.entries.len() != pending.entries.len()
                || record
                    .entries
                    .iter()
                    .zip(&pending.entries)
                    .any(|(entry, credential)| !credential.matches_entry(entry))
            {
                return Err(ServiceError::Stale("undo.preview"));
            }
            if credentials.is_empty() {
                return Err(ServiceError::Fault("undo.selection"));
            }
            let mut seen = BTreeSet::new();
            for credential in credentials {
                if !seen.insert((
                    credential.photo_id.as_str(),
                    credential.row_id,
                    credential.variant_id.as_str(),
                    credential.revision,
                )) {
                    return Err(ServiceError::Fault("undo.selection"));
                }
                if !pending.entries.iter().any(|item| item == credential) {
                    return Err(ServiceError::Stale("undo.credential"));
                }
                if !pending.recoverable.iter().any(|item| item == credential) {
                    return Err(ServiceError::Stale("undo.reconfirm"));
                }
            }
            *slot = None;
            pending
        };
        let _ = pending;
        let mut record = record;
        let mut results = Vec::with_capacity(credentials.len());
        let mut any_restored = false;
        let mut active_refresh = None;
        for credential in credentials {
            let Some(entry) = record
                .entries
                .iter()
                .find(|entry| credential.matches_entry(entry))
                .cloned()
            else {
                results.push(SyncUndoRowResult {
                    credential: credential.clone(),
                    restored: false,
                    reason: Some("undo.credential".to_string()),
                    new_revision: None,
                    new_revision_token: None,
                });
                continue;
            };
            let check = self.assess_undo_entry(&archive, &entry)?;
            if let Some(reason) = check.reason {
                results.push(SyncUndoRowResult {
                    credential: credential.clone(),
                    restored: false,
                    reason: Some(reason),
                    new_revision: None,
                    new_revision_token: None,
                });
                continue;
            }
            let binding = check.binding.ok_or(ServiceError::Stale("undo.binding"))?;
            let (written_variant, _, _) = entry.action.written_head();
            let refresh_candidate = {
                let state = lock(&self.state)?;
                if state.binding.as_ref() == Some(&binding)
                    && state
                        .variant
                        .as_ref()
                        .is_some_and(|variant| variant.variant_id == written_variant)
                {
                    Some((
                        state.workspace.clone(),
                        match entry.action.kind() {
                            crate::archive::SyncUndoActionKind::Replaced => {
                                Some(written_variant.to_string())
                            }
                            crate::archive::SyncUndoActionKind::Created
                            | crate::archive::SyncUndoActionKind::FirstSave => None,
                        },
                    ))
                } else {
                    None
                }
            };
            match archive.restore_sync_row(&record.batch_id, &binding, &entry) {
                Ok(saved) => {
                    any_restored = true;
                    record.entries.retain(|item| item != &entry);
                    let new_revision = saved.as_ref().map(|saved| saved.revision);
                    let new_revision_token =
                        saved.as_ref().map(|saved| saved.revision_token.clone());
                    if let Some((group, variant_id)) = refresh_candidate {
                        active_refresh = Some(ActiveUndoRefresh {
                            binding: binding.clone(),
                            variant_id,
                            group,
                        });
                    }
                    results.push(SyncUndoRowResult {
                        credential: credential.clone(),
                        restored: true,
                        reason: None,
                        new_revision,
                        new_revision_token,
                    });
                }
                Err(error) => {
                    let reason = match error {
                        crate::archive::ArchiveError::Rejected => "undo.changed".to_string(),
                        other => ServiceError::from(other).stable_code(),
                    };
                    results.push(SyncUndoRowResult {
                        credential: credential.clone(),
                        restored: false,
                        reason: Some(reason),
                        new_revision: None,
                        new_revision_token: None,
                    });
                }
            }
        }
        if any_restored
            && lock(&self.last_sync_job)?
                .as_ref()
                .is_some_and(|job| job.batch_id == record.batch_id)
        {
            *lock(&self.last_sync_job)? = None;
        }
        let mut refreshed_variant_id = None;
        let mut refresh_error = None;
        if let Some(refresh) = active_refresh {
            match self.prepare_variant_with_expected(
                &refresh.binding.canonical_path,
                false,
                refresh.variant_id.as_deref(),
                Some(&refresh.binding),
            ) {
                Ok(prepared) => match self.accept(prepared, refresh.group) {
                    Ok(_) => refreshed_variant_id = refresh.variant_id,
                    Err(error) => refresh_error = Some(error.stable_code()),
                },
                Err(error) => refresh_error = Some(error.stable_code()),
            }
        }
        let remaining = archive
            .latest_sync_undo()?
            .map_or(0, |record| record.entries.len());
        Ok(SyncUndoExecution {
            batch_id: record.batch_id,
            token: preview_token,
            rows: results,
            remaining,
            refreshed_variant_id,
            refresh_error,
        })
    }

    /// 撤销面板正在显示的批次，返回本次恢复的行和仍受阻的行。
    ///
    /// # Errors
    /// 批次已变、档库不可用或已有同步运行。
    pub fn sync_undo_checked(
        &self,
        batch_id: Option<&str>,
    ) -> Result<(crate::archive::SyncUndoRecord, Vec<String>), ServiceError> {
        self.begin_switch()?;
        let result = self.sync_undo_checked_inner(batch_id);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn sync_undo_checked_inner(
        &self,
        batch_id: Option<&str>,
    ) -> Result<(crate::archive::SyncUndoRecord, Vec<String>), ServiceError> {
        self.drain_ordinary_writes()?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut record = archive
            .latest_sync_undo()?
            .filter(|record| !record.entries.is_empty())
            .ok_or(ServiceError::Fault("undo.none"))?;
        if batch_id.is_some_and(|id| id != record.batch_id) {
            return Err(ServiceError::Stale("undo.batch"));
        }
        if lock(&self.last_sync_job)?
            .as_ref()
            .is_some_and(|job| job.batch_id == record.batch_id)
        {
            *lock(&self.last_sync_job)? = None;
        }
        let mut blocked = Vec::new();
        let mut active_restored = None;
        record.entries.retain(|entry| {
            let restored = (|| {
                let binding = archive
                    .sync_undo_binding(entry)?
                    .ok_or(ServiceError::Stale("undo.binding"))?;
                let (variant, _, _) = entry.action.written_head();
                let active_group = {
                    let state = lock(&self.state)?;
                    if state.binding.as_ref() == Some(&binding)
                        && state
                            .variant
                            .as_ref()
                            .is_some_and(|current| current.variant_id == variant)
                    {
                        if matches!(entry.action, crate::archive::UndoAction::Created { .. })
                            || state
                                .ledger
                                .as_ref()
                                .is_some_and(|ledger| ledger.has_draft() || ledger.is_frozen())
                        {
                            return Err(ServiceError::Busy("undo.active_edit"));
                        }
                        Some(state.workspace.clone())
                    } else {
                        None
                    }
                };
                let (path, digest) = crate::export_manifest::digest_bounded(
                    &binding.canonical_path,
                    self.budget.config().max_source_bytes,
                    &|| true,
                )?;
                if path != binding.canonical_path || digest != binding.sha256 {
                    return Err(ServiceError::Stale("undo.binding"));
                }
                archive.restore_sync_row(&record.batch_id, &binding, entry)?;
                if let Some(group) = active_group {
                    active_restored = Some((binding, group));
                }
                Ok::<_, ServiceError>(())
            })();
            if restored.is_err() {
                blocked.push(entry.photo_id.clone());
            }
            restored.is_ok()
        });
        if let Some((binding, group)) = active_restored {
            let prepared = self.prepare_variant_with_expected(
                &binding.canonical_path,
                false,
                None,
                Some(&binding),
            )?;
            self.accept(prepared, group)?;
        }
        Ok((record, blocked))
    }

    /// 最近一次仍有待撤销写入的批次，供重开后的任务面板定位。
    ///
    /// # Errors
    /// 档库不可用。
    pub fn sync_pending_undo(&self) -> Result<Option<String>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive
            .latest_sync_undo()?
            .filter(|record| !record.entries.is_empty())
            .map(|record| record.batch_id))
    }

    /// 关闭前先停批并等待落定；批工作位先收尾再关库。
    #[must_use]
    pub fn sync_quiesce(&self, timeout: Duration) -> bool {
        if let Ok(slot) = self.sync.lock()
            && let Some(active) = slot.as_ref()
        {
            active.stop.store(true, Ordering::SeqCst);
        }
        let deadline = std::time::Instant::now() + timeout;
        while self.sync_busy() {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }
}

/// 让 `PreparedSyncTarget` 的会话身份可被诊断读取（不含像素）。
fn sync_target_rows(
    req: &SyncRequest,
    group: &crate::workspace::Workspace,
) -> Result<Vec<SyncTarget>, ServiceError> {
    let make_target = |row_id,
                       entry: &crate::workspace::WorkspaceEntry,
                       choice: Option<&SyncTargetChoice>| {
        SyncTarget {
            row_id,
            photo_id: entry.photo_id.clone(),
            path: entry.path.clone(),
            variant_id: choice.and_then(|choice| match &choice.expectation {
                Some(SyncTargetExpectation::Exact { variant_id, .. }) => Some(variant_id.clone()),
                _ => choice.variant_id.clone(),
            }),
            expected_revision: choice.and_then(|choice| choice.expected_revision),
            expectation: choice.and_then(|choice| choice.expectation.clone()),
            expected_sha256: entry
                .expected_binding
                .as_ref()
                .map(|binding| binding.sha256.clone())
                .or_else(|| choice.and_then(|choice| choice.binding_sha256.clone())),
        }
    };
    let Some(source) = req.source_confirmation.as_ref() else {
        return Ok(group
            .entries
            .iter()
            .filter(|entry| {
                req.target_ids.contains(&entry.photo_id) && entry.photo_id != req.source_photo_id
            })
            .enumerate()
            .map(|(row_id, entry)| {
                make_target(
                    row_id,
                    entry,
                    req.target_variants
                        .iter()
                        .find(|choice| choice.photo_id == entry.photo_id),
                )
            })
            .collect());
    };
    if req.target_variants.len() > MAX_GROUP_ITEMS {
        return Err(ServiceError::Fault("workspace.limit"));
    }
    let ids: std::collections::BTreeSet<_> = req.target_ids.iter().map(String::as_str).collect();
    let mut covered = std::collections::BTreeSet::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut targets = Vec::new();
    for (row_id, choice) in req.target_variants.iter().enumerate() {
        let entry = group
            .find(&choice.photo_id)
            .ok_or(ServiceError::Fault("sync.target_shape"))?;
        let variant = match choice.expectation.as_ref() {
            Some(SyncTargetExpectation::Exact {
                variant_id,
                revision,
                revision_token,
            }) if !variant_id.is_empty() && *revision > 0 && !revision_token.is_empty() => {
                Some(variant_id.as_str())
            }
            Some(SyncTargetExpectation::Exact { .. }) => {
                return Err(ServiceError::Fault("sync.target_shape"));
            }
            _ => None,
        };
        if !ids.contains(entry.photo_id.as_str())
            || (entry.photo_id == req.source_photo_id
                && (variant.is_none() || source.variant_id.as_deref() == variant))
            || (source.binding_sha256 == choice.binding_sha256.as_deref().unwrap_or_default()
                && variant.is_some()
                && source.variant_id.as_deref() == variant)
            || !seen.insert((&entry.path, variant))
        {
            return Err(ServiceError::Fault("sync.target_shape"));
        }
        covered.insert(entry.photo_id.as_str());
        targets.push(make_target(row_id, entry, Some(choice)));
    }
    if ids != covered || ids.len() != req.target_ids.len() {
        return Err(ServiceError::Fault("sync.target_shape"));
    }
    Ok(targets)
}

fn new_sync_batch(job: &SyncJob) -> SyncBatch {
    SyncBatch {
        id: job.id,
        batch_id: job.batch_id.clone(),
        items: job
            .targets
            .iter()
            .map(|target| SyncItem {
                row_id: target.row_id,
                photo_id: target.photo_id.clone(),
                variant_id: target.variant_id.clone(),
                outcome: SyncOutcome::NotRun,
                saved: None,
                applied: Vec::new(),
                next_step: None,
            })
            .collect(),
        done: false,
        stopped: false,
    }
}

fn sync_applied_items(impact: &[impact::SyncImpactItem]) -> Vec<SyncAppliedItem> {
    impact
        .iter()
        .map(|item| SyncAppliedItem {
            key: item.key.clone(),
            status: item.status,
            reason: item.reason,
        })
        .collect()
}

fn sync_next_step(outcome: &SyncOutcome) -> Option<&'static str> {
    match outcome {
        SyncOutcome::Saved { .. } | SyncOutcome::Unchanged => None,
        SyncOutcome::NotRun | SyncOutcome::Failed { .. } => Some("retry"),
        SyncOutcome::Skipped { reason } => Some(match *reason {
            "sync.target_stale"
            | "sync.target_changed"
            | "sync.source_changed"
            | "sync.target_active_version" => "reopen",
            "sync.lut_unavailable" => "resolve_dependency",
            _ => "review",
        }),
    }
}

fn sync_failed(error: &ServiceError) -> SyncOutcome {
    SyncOutcome::Failed {
        reason: error.stable_code(),
    }
}

impl PreparedSyncTarget {
    #[must_use]
    pub fn source(&self) -> &SourceRef {
        &self.session.source
    }

    #[must_use]
    pub const fn info(&self) -> &OpenInfo {
        &self.info
    }
}

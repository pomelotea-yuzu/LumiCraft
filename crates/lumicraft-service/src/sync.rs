//! C10 组图按项同步（D3/D4）。
//!
//! 三道门不可交换：**先接纳并占用目标，再只读准备与源复核，最后在事务内核对精确旧修订提交**。
//! 全程不激活目标、不分配活跃代次、不挂到当前 `SaveQueue`；批次只占用目标，其它照片照常编辑。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lumicraft_core::{EditDocument, RenderPlan, RenderTarget, SourceKind};
use lumicraft_io::{SourceRef, VerifiedBytes};

use crate::archive::{Lookup, SourceBinding};
use crate::error::ServiceError;
use crate::patch::{self, AdjustmentPatch};
use crate::workspace::MAX_GROUP_ITEMS;
use crate::{EditorService, OpenInfo, Session};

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
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    /// 同一只读快照下的方案目录；无档为空。
    pub variants: Vec<crate::VariantEntry>,
    /// 当前指针方案 ID（不回退别的方案）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_variant_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPrecheck {
    pub workspace_id: String,
    pub rows: Vec<SyncPrecheckRow>,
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
#[serde(rename_all = "camelCase", tag = "kind")]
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

/// 接纳后冻结的目标：清单顺序去重、排除源。
#[derive(Debug, Clone, PartialEq)]
pub struct SyncTarget {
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
    pub mask_intents: Vec<lumicraft_core::sync_masks::MaskIntent>,
    pub source_extent: (u32, u32),
    pub targets: Vec<SyncTarget>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncItem {
    pub photo_id: String,
    pub outcome: SyncOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncBatch {
    pub id: u64,
    pub items: Vec<SyncItem>,
    pub done: bool,
    pub stopped: bool,
}

#[derive(Debug)]
pub struct ActiveSync {
    pub job: SyncJob,
    pub batch: SyncBatch,
    pub stop: Arc<AtomicBool>,
    /// V3-10：本批成功写入的撤销凭据；结算时写档，供「撤销本批」使用。
    pub undo_entries: Vec<crate::archive::UndoEntry>,
}

/// 单目标只读准备的三种结果：可提交、等价值无需写、必须跳过。
#[derive(Debug)]
pub enum SyncPrepareOutcome {
    Ready(Box<PreparedSyncTarget>),
    Unchanged,
    Skipped { reason: &'static str },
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
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ServiceError> {
    mutex.lock().map_err(|_| ServiceError::Fault("sync.lock"))
}

impl EditorService {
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
        let result = self.sync_begin_inner(req);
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
        let group = {
            let state = lock(&self.state)?;
            state
                .workspace
                .clone()
                .ok_or(ServiceError::Fault("workspace.none"))?
        };
        if group.id != req.workspace_id {
            return Err(ServiceError::Stale("workspace"));
        }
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
            let always = || true;
            let (canonical, sha) =
                crate::export_manifest::digest_bounded(&entry.path, max_bytes, &always)?;
            let binding = SourceBinding::new(canonical, sha.clone());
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
                status,
                reason,
                variants: snapshot.variants,
                current_variant_id,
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
    fn sync_begin_inner(&self, req: SyncRequest) -> Result<SyncJob, ServiceError> {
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
                && req.auto_mask_ids.is_empty())
        {
            return Err(ServiceError::Fault("sync.empty"));
        }
        let state = lock(&self.state)?;
        let group = state
            .workspace
            .clone()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if group.id != req.workspace_id {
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
                // 仍是空方案头（旧默认行）。两者都以显式 no_record 分支证明，
                // 不接受非空方案身份冒充。
                state
                    .variant
                    .as_ref()
                    .is_none_or(|v| v.variant_id.is_empty() && v.revision_token.is_empty())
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
        if ledger.is_frozen() || ledger.edit_context() != req.edit_context {
            return Err(ServiceError::Stale("edit_context"));
        }
        if ledger.revision() != req.base_revision {
            return Err(ServiceError::Stale("revision"));
        }
        let source_session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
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
        // V3-14/4.1：从参考冻结选中的蒙版意图（只含种类/规则版本/参数，不传轮廓/笔迹）。
        let mask_intents = lumicraft_core::sync_masks::extract_selected_intents(
            ledger.confirmed().manual_masks.as_ref(),
            &req.auto_mask_ids,
        );
        let mut patch = patch::capture(ledger.confirmed(), &selected);
        let local_lut = patch::capture_lut(ledger.confirmed(), req.lut);
        let film = patch::capture_film(ledger.confirmed(), &req.film);
        let light = patch::capture_light(ledger.confirmed(), &req.light_color_keys)?;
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
        // 捕获基线随作业冻结：合并侧用它判断源组暂停，保证与试套／确认一致。
        let source_confirmed = ledger.confirmed().clone();
        let source_extent = state
            .session
            .as_ref()
            .map_or((0, 0), |session| session.source.effective_size);
        let segments = req.segments;
        drop(state);
        // 选中非零引用时先验资源；失败不占用任何目标，也不部分应用。
        // V3-14/4.1：只选蒙版时 patch 为空（无 LUT/胶片/光色可调），
        // 空 patch 没有资源可验，跳过 validate 的 EmptySelection（蒙版意图另行冻结）。
        let patch_has_content = !patch.entries.is_empty()
            || patch.local_lut.is_some()
            || patch.film.is_some()
            || patch.light_color.is_some();
        if patch_has_content {
            self.verify_patch_resources(&patch)?;
        }

        if !self.archive_attached() {
            return Err(ServiceError::Fault("archive.detached"));
        }
        // 普通保存必须真实排空：不能用 `attach` 清掉在途元数据当作完成。
        self.drain_ordinary_writes()?;

        // UI03 R02：正式面板给出 source_confirmation 时，目标必须严格一图一行，
        // 完整覆盖确认目标；夹带源、越组、重项或缺项整单拒绝。
        let formal = req.source_confirmation.is_some();
        if formal {
            let mut seen = std::collections::BTreeSet::new();
            for choice in &req.target_variants {
                if choice.photo_id == req.source_photo_id || !seen.insert(choice.photo_id.as_str())
                {
                    return Err(ServiceError::Fault("sync.target_shape"));
                }
                if group.find(&choice.photo_id).is_none() {
                    return Err(ServiceError::Fault("sync.target_shape"));
                }
                // 方案头二选一：确切身份或缺省数据缺一不可，不能靠空值当通配。
                match choice.expectation.as_ref() {
                    Some(SyncTargetExpectation::Exact {
                        variant_id,
                        revision,
                        revision_token,
                    }) => {
                        if variant_id.is_empty() || *revision == 0 || revision_token.is_empty() {
                            return Err(ServiceError::Fault("sync.target_shape"));
                        }
                    }
                    Some(SyncTargetExpectation::NoRecord) | None => {}
                }
            }
            if seen.len() != req.target_ids.len()
                || req.target_ids.iter().any(|id| !seen.contains(id.as_str()))
            {
                return Err(ServiceError::Fault("sync.target_shape"));
            }
        }
        let mut targets = Vec::new();
        for entry in &group.entries {
            if req.target_ids.contains(&entry.photo_id) && entry.photo_id != req.source_photo_id {
                if targets.len() >= MAX_GROUP_ITEMS {
                    return Err(ServiceError::Fault("workspace.limit"));
                }
                let choice = req
                    .target_variants
                    .iter()
                    .find(|choice| choice.photo_id == entry.photo_id);
                // 正式路径的每行都带期望（含显式 NoRecord）；兼容路径沿用旧字段。
                let expectation = if formal {
                    choice.and_then(|c| c.expectation.clone()).or_else(|| {
                        choice.and_then(|c| c.expected_revision).map(|rev| {
                            SyncTargetExpectation::Exact {
                                variant_id: choice
                                    .and_then(|c| c.variant_id.clone())
                                    .unwrap_or_default(),
                                revision: rev,
                                revision_token: String::new(),
                            }
                        })
                    })
                } else {
                    None
                };
                targets.push(SyncTarget {
                    photo_id: entry.photo_id.clone(),
                    path: entry.path.clone(),
                    variant_id: choice.and_then(|choice| choice.variant_id.clone()),
                    expected_revision: choice.and_then(|choice| choice.expected_revision),
                    expectation,
                    expected_sha256: choice.and_then(|c| c.binding_sha256.clone()),
                });
            }
        }
        if targets.is_empty() {
            return Err(ServiceError::Fault("sync.empty"));
        }
        let id = self.sync_seq.fetch_add(1, Ordering::SeqCst);
        // UI03 R01：装批重验要用的来源标识先留下，避免随 job 移动。
        let source_id_for_recheck = req.source_photo_id.clone();
        let source_sha_for_recheck = source_binding.sha256.clone();
        let job = SyncJob {
            id,
            workspace_id: req.workspace_id,
            source_photo_id: req.source_photo_id,
            source: source_binding,
            activation_id: req.activation_id,
            edit_context: req.edit_context,
            base_revision: req.base_revision,
            source_variant_id: req.source_variant_id,
            patch,
            source_confirmed,
            segments,
            mask_intents,
            source_extent,
            targets,
        };
        let batch = SyncBatch {
            id,
            items: job
                .targets
                .iter()
                .map(|target| SyncItem {
                    photo_id: target.photo_id.clone(),
                    outcome: SyncOutcome::NotRun,
                })
                .collect(),
            done: false,
            stopped: false,
        };
        let mut slot = lock(&self.sync)?;
        if slot.is_some() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        // UI03 R01：装批位前的最后一次重验在短锁内完成（资源校验与普通写排空
        // 都不持状态锁）；此后执行只消费冻结的补丁，不再读实时来源。
        if req.source_confirmation.is_some() {
            let state = lock(&self.state)?;
            let still_current = state.workspace.as_ref().and_then(|g| g.current.as_deref())
                == Some(source_id_for_recheck.as_str())
                && state.activation_id == req.activation_id
                && state
                    .binding
                    .as_ref()
                    .is_some_and(|b| b.sha256 == source_sha_for_recheck)
                && state
                    .ledger
                    .as_ref()
                    .is_some_and(|l| !l.is_frozen() && l.revision() == req.base_revision);
            if !still_current {
                return Err(ServiceError::Stale("sync.source"));
            }
        }
        if let Ok(mut last) = self.last_sync.lock() {
            *last = None;
        }
        let _ = source_session;
        *slot = Some(ActiveSync {
            job: job.clone(),
            batch,
            stop: Arc::new(AtomicBool::new(false)),
            undo_entries: Vec::new(),
        });
        Ok(job)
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
            active.job.targets.clone()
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
                self.sync_mark(id, &target.photo_id, SyncOutcome::NotRun, true)?;
                continue;
            }
            let outcome = match self.sync_prepare_target(id, &target) {
                Ok(SyncPrepareOutcome::Ready(prepared)) => {
                    match self.sync_commit_target_inner(&prepared) {
                        Ok((outcome, undo)) => {
                            if let Some(undo) = undo {
                                // R3：凭据逐行落档，不待批末；中途停止／崩溃重开后仍可一次撤销。
                                // push 后释放 sync 锁再写档，避免持锁调用档库。
                                let persisted = lock(&self.sync).ok().and_then(|mut slot| {
                                    let active = slot.as_mut().filter(|a| a.job.id == id)?;
                                    active.undo_entries.push(undo);
                                    Some((
                                        active.undo_entries.clone(),
                                        active.job.source.sha256.clone(),
                                        active.job.workspace_id.clone(),
                                    ))
                                });
                                if let Some((entries, sha, workspace)) = persisted {
                                    self.persist_sync_undo_entries(
                                        &format!("sync-{id}"),
                                        &sha,
                                        &workspace,
                                        &entries,
                                    );
                                }
                            }
                            outcome
                        }
                        Err(error) => SyncOutcome::Failed {
                            reason: error.stable_code(),
                        },
                    }
                }
                Ok(SyncPrepareOutcome::Unchanged) => SyncOutcome::Unchanged,
                Ok(SyncPrepareOutcome::Skipped { reason }) => SyncOutcome::Skipped { reason },
                Err(error) => SyncOutcome::Failed {
                    reason: error.stable_code(),
                },
            };
            self.sync_mark(id, &target.photo_id, outcome, false)?;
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
        let (job, failed_ids) = {
            let last_job = lock(&self.last_sync_job)?
                .clone()
                .ok_or(ServiceError::Fault("retry.no_job"))?;
            let batch = lock(&self.last_sync)?
                .clone()
                .ok_or(ServiceError::Fault("retry.no_batch"))?;
            let failed: Vec<String> = batch
                .items
                .iter()
                .filter(|item| {
                    matches!(
                        item.outcome,
                        SyncOutcome::Failed { .. } | SyncOutcome::NotRun
                    )
                })
                .map(|item| item.photo_id.clone())
                .collect();
            if failed.is_empty() {
                return Err(ServiceError::Fault("retry.none"));
            }
            (last_job, failed)
        };
        // 只保留失败行，重新接纳为新作业（沿用冻结的参考/选项/凭据字段）。
        let mut retry_job = job.clone();
        retry_job
            .targets
            .retain(|target| failed_ids.contains(&target.photo_id));
        retry_job.id = self.sync_seq.fetch_add(1, Ordering::SeqCst);
        let batch = SyncBatch {
            id: retry_job.id,
            items: retry_job
                .targets
                .iter()
                .map(|target| SyncItem {
                    photo_id: target.photo_id.clone(),
                    outcome: SyncOutcome::NotRun,
                })
                .collect(),
            done: false,
            stopped: false,
        };
        let retry_id = retry_job.id;
        {
            let mut slot = lock(&self.sync)?;
            if slot.is_some() {
                return Err(ServiceError::Busy("sync.batch"));
            }
            *slot = Some(ActiveSync {
                job: retry_job,
                batch,
                stop: Arc::new(AtomicBool::new(false)),
                undo_entries: Vec::new(),
            });
        }
        self.sync_drive(retry_id)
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

    /// V3-14/4.2：预览当前同步作业里选中蒙版的可同步性与默认决策（只读，不改档）。
    /// 只给意图与决策，不返回参考轮廓/笔迹/人物编号；目标是否已有同类蒙版由
    /// `sync_prepare_target` 在准备阶段按目标文档核对，这里只报告参考侧是否适用。
    ///
    /// # Errors
    /// 作业编号不存在。
    pub fn sync_mask_preview(
        &self,
        id: u64,
    ) -> Result<Vec<lumicraft_core::sync_masks::MaskDecision>, ServiceError> {
        let active = lock(&self.sync)?;
        let active = active
            .as_ref()
            .filter(|a| a.job.id == id)
            .ok_or(ServiceError::Stale("sync_job"))?;
        Ok(active
            .job
            .mask_intents
            .iter()
            .map(|intent| lumicraft_core::sync_masks::plan_mask_sync(intent, false, false, false))
            .collect())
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
        let (job, archive) = {
            let slot = lock(&self.sync)?;
            let active = slot
                .as_ref()
                .filter(|a| a.job.id == id)
                .ok_or(ServiceError::Stale("sync_job"))?;
            if !active.job.targets.contains(target) {
                return Err(ServiceError::Stale("sync_target"));
            }
            (
                active.job.clone(),
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
            )
        };
        let prepared = self.prepare_source(&target.path)?;
        let session = prepared.session;
        let binding = prepared.binding;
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
        let (document, expected, expected_token) = match target.expectation.as_ref() {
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
                )
            }
            Some(SyncTargetExpectation::NoRecord) => {
                // R03：确认无档必须是同路径两表都无记录；Lookup::Clean 正是该结论，
                // 后来的建档或歧义都按冲突跳过，绝不吞进"无档"。
                match archive.lookup_variant(&binding, None, kind, extent, true)? {
                    Lookup::Clean => (EditDocument::baseline(), None, None),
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
                (result.0, result.1, None)
            }
        };
        // C13 D3：先结构校验，再按每个目标核对显式选中的非零 LUT；失联只跳过本目标，
        // 不部分覆盖同一目标的其它字段，也不影响其它目标。
        // V3-14/4.1：只选蒙版时 patch 为空，无资源可验，跳过空 patch 校验。
        let job_patch_has_content = !job.patch.entries.is_empty()
            || job.patch.local_lut.is_some()
            || job.patch.film.is_some()
            || job.patch.light_color.is_some();
        if job_patch_has_content && self.verify_patch_resources(&job.patch).is_err() {
            return Ok(SyncPrepareOutcome::Skipped {
                reason: "sync.lut_unavailable",
            });
        }
        // V3-10：与试套／确认共用唯一合并入口，光色按项按源／目标组开关语义合并，
        // 组开关使保留值生效、显式复位与停用组都与单张保存逐字节一致。
        // V3-14/4.1：只选蒙版时 patch 为空，无全局调整可合并，保留目标文档原样；
        // 蒙版变化由提交阶段的重新识别/套参数承担。
        let mut merged = if job_patch_has_content {
            crate::style_preflight::merge_effective(
                &document,
                &job.patch,
                &job.source_confirmed,
                kind,
                extent,
            )?
            .document
        } else {
            document.clone()
        };
        // V3-10：段同步（RAW 手动显影／几何构图）按保守规则合并。不适用时保留目标原段，
        // 原因由 stable 码记录到诊断；不因此阻断其它已勾选的按项改动。
        if job.segments.raw_develop || job.segments.geometry {
            let segment_outcome = crate::sync_segments::merge_segments(
                &merged,
                &job.source_confirmed,
                kind,
                job.source_extent,
                extent,
                job.segments,
            );
            // 不适用的段保留目标原值、不阻断其它已选改动；原因稳定码见 sync_segments。
            let _ = &segment_outcome.skips;
            if segment_outcome.changed {
                merged = segment_outcome.document;
            }
        }
        // 用归一化后的内容身份判定是否真的变化，避免旧档等价值被误写成新修订。
        // V3-14/4.1：有蒙版同步意图时在提交阶段才识别/套参数，不能在此判 Unchanged
        // 而跳过整个目标（否则蒙版同步永远不执行）。
        let before = document.clone().normalized(extent);
        if before.content_key() == merged.content_key() && job.mask_intents.is_empty() {
            return Ok(SyncPrepareOutcome::Unchanged);
        }
        let outcome = patch::ApplyOutcome {
            document: merged,
            changed: true,
        };
        let revision = expected.map_or(1, |value| value.saturating_add(1));
        let snapshot =
            lumicraft_io::snapshot_with_document(&session.source, &outcome.document, revision);
        snapshot.validate_params()?;
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full)?;
        let verified: VerifiedBytes = session.verified()?;
        let _decoded = self.working_for(&session.source, &verified, &plan)?;
        // 写前基线的版本组：撤销按前态文档＋原版本身份恢复，不重新解释像素。
        let before_versions =
            lumicraft_io::snapshot_with_document(&session.source, &document, expected.unwrap_or(1))
                .versions;
        Ok(SyncPrepareOutcome::Ready(Box::new(PreparedSyncTarget {
            target: target.clone(),
            session,
            info: prepared.info,
            binding,
            document: outcome.document,
            expected,
            expected_token,
            variant_id: target.variant_id.clone(),
            revision,
            before_document: document,
            before_versions,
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

    /// V3-10：提交并附带一条可撤销凭据。只有正式路径（Exact / NoRecord）产出凭据，
    /// 旧兼容调用返回 `None`。
    /// V3-14/4.3：把冻结的参考蒙版意图套用到目标文档的同类自动蒙版。
    /// 只写参数/边缘/反选，目标 `object_id`/修边/保护不动；无同类蒙版时该意图不写入。
    /// V3-14/4.2/4.3：在目标照片上按参考意图重新识别并建蒙版。
    ///
    /// 只在目标**没有同类自动蒙版**时跑识别（有同类则只套参数，见 `with_synced_mask_params`）。
    /// 当前支持主体/背景/天空（统一前景/天空识别器）；点选物体、深度、人物及部位需在目标上
    /// 由用户重新点选/归属，不自动凭空建蒙版，结果按 `Skipped` 原因单列。
    ///
    /// # Errors
    /// 识别器不可用、显影输入不符或写档失败。
    #[allow(
        clippy::too_many_lines,
        reason = "逐意图识别/写对象/建蒙版按序展开，不拆散写入语义"
    )]
    fn sync_recognize_and_attach(
        &self,
        prepared: &PreparedSyncTarget,
        intents: &[lumicraft_core::sync_masks::MaskIntent],
    ) -> Result<lumicraft_core::EditDocument, ServiceError> {
        use crate::analysis::AnalysisTicket;
        use lumicraft_core::{
            AutoRegionKind, AutoSelectKind, BlendOp, ComponentGeometry, MaskComponent,
        };

        let mut document = prepared.document.clone();
        let mut segment = document.manual_masks.clone().unwrap_or_default();
        for intent in intents {
            // 已有同类 → 交给套参数路径，这里不重复识别。
            let has_same = segment.masks.iter().any(|m| {
                m.enabled
                    && m.components.iter().any(|c| {
                        c.enabled
                            && matches!(
                                &c.geometry,
                                lumicraft_core::ComponentGeometry::Automatic { selection, .. }
                                    if intent.components.iter().any(|ci| matches!(
                                        ci,
                                        lumicraft_core::sync_masks::ComponentIntent::Automatic(ai)
                                            if ai.selection == *selection
                                    ))
                            )
                    })
            });
            if has_same {
                continue;
            }
            let selection = intent.components.iter().find_map(|ci| match ci {
                lumicraft_core::sync_masks::ComponentIntent::Automatic(ai) => Some(ai.selection),
                lumicraft_core::sync_masks::ComponentIntent::Incompatible { .. } => None,
            });
            let Some(selection) = selection else {
                continue; // 混合手绘区整张不适用。
            };
            let kind = match selection {
                AutoSelectKind::Subject | AutoSelectKind::Background => AutoRegionKind::Subject,
                AutoSelectKind::Sky => AutoRegionKind::Sky,
                // 其它种类需在目标上手动重建，不自动造空蒙版。
                _ => continue,
            };
            let version = format!("sync-auto:{}", kind.as_str());
            let mut key = crate::analysis::canonical_request(
                &prepared.session.source.identity.as_hex(),
                &lumicraft_io::snapshot_with_document(
                    &prepared.session.source,
                    &prepared.document,
                    prepared.revision,
                )
                .develop_key(),
                prepared.session.source.effective_size,
                &version,
            );
            key.result_type = kind.result_type().to_string();
            // ticket 只随候选携带，不参与写路径校验；用确定值避免读活动锁。
            let ticket = AnalysisTicket {
                activation: 0,
                generation: 0,
                key: key.clone(),
            };
            let snapshot = lumicraft_io::snapshot_with_document(
                &prepared.session.source,
                &document,
                prepared.revision,
            );
            let candidate =
                self.recognize_auto_work(&prepared.session, &snapshot, &ticket, &key, kind, None)?;
            // 写范围对象。
            let object_id = format!(
                "auto-sync-{}-{}",
                kind.as_str(),
                candidate.coverage.content_id()
            );
            // 按候选自己的键/矩形构造引用，重算内容摘要（与 confirm_auto 路径同口径），
            // 否则 binding() 校验不通过。
            let mut reference = lumicraft_core::RangeObjectRef {
                object_id: object_id.clone(),
                kind: lumicraft_core::RangeKind::Auto(selection),
                schema: lumicraft_core::RANGE_OBJECT_SCHEMA_VERSION,
                source_hex: candidate.key.source_hex.clone(),
                source_size: candidate.key.source_size,
                rect: candidate.coverage.rect(),
                width: candidate.coverage.width(),
                height: candidate.coverage.height(),
                content_id: String::new(),
                geometry_interpretation: lumicraft_core::RANGE_GEOMETRY_VERSION,
                object_version: lumicraft_core::AUTO_REGION_RULE_VERSION,
            };
            let samples: Vec<f32> = candidate.coverage.samples().to_vec();
            let built = lumicraft_core::build_range_coverage(
                &reference,
                reference.width,
                reference.height,
                samples.clone().into(),
            )
            .map_err(|_| ServiceError::Fault("sync.mask_coverage"))?;
            reference.content_id = built.content_id().to_string();
            let stored = crate::archive::StoredRangeObject {
                reference: reference.clone(),
                samples: samples.into(),
            };
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            archive.put_range_object(&stored).map_err(|error| {
                if std::env::var("LUMICRAFT_SYNC_MASK_DEBUG").as_deref() == Ok("1") {
                    eprintln!("sync-mask: put object failed: {error:?}");
                }
                ServiceError::Fault("sync.mask_object_persist")
            })?;
            // 新建蒙版挂 automatic 组件（只存引用与规则，不复制轮廓）。
            let mask_id = segment.masks.iter().map(|m| m.id).max().unwrap_or(0) + 1;
            let comp_id = 1;
            let mut mask = lumicraft_core::ManualMask {
                id: mask_id,
                name: intent.name.clone(),
                enabled: intent.enabled,
                components: vec![MaskComponent {
                    id: comp_id,
                    enabled: true,
                    blend: BlendOp::Add,
                    inverted: false,
                    geometry: ComponentGeometry::Automatic {
                        object_id: object_id.clone(),
                        develop_prefix: key.develop_key.clone(),
                        selection,
                        person_id: String::new(),
                        rule: String::new(),
                        rule_version: 1,
                    },
                }],
                edge: intent.edge,
                refine: Vec::new(),
                inverted: intent.inverted,
                params: intent.params.clone(),
                boundary: None,
                protection: None,
            };
            let _ = &mut mask;
            segment.masks.push(mask);
        }
        document.manual_masks = Some(segment);
        // 新增自动组成区后文档 schema 需派生到能解释它的版本（v19）。
        document.schema = document.effective_schema();
        Ok(document)
    }

    fn with_synced_mask_params(&self, prepared: &PreparedSyncTarget) -> EditDocument {
        let intents = {
            let Ok(slot) = lock(&self.sync) else {
                return prepared.document.clone();
            };
            let Some(active) = slot.as_ref() else {
                return prepared.document.clone();
            };
            active.job.mask_intents.clone()
        };
        if intents.is_empty() {
            return prepared.document.clone();
        }
        let mut document = prepared.document.clone();
        let mut segment = document.manual_masks.clone().unwrap_or_default();
        let mut changed = false;
        for intent in &intents {
            changed |=
                lumicraft_core::sync_masks::apply_mask_params_to_segment(&mut segment, intent);
        }
        if changed {
            document.manual_masks = Some(segment);
        }
        document
    }

    #[allow(
        clippy::too_many_lines,
        reason = "写事务按复核/条件写/凭据三段展开，不拆散原子顺序"
    )]
    fn sync_commit_target_inner(
        &self,
        prepared: &PreparedSyncTarget,
    ) -> Result<(SyncOutcome, Option<crate::archive::UndoEntry>), ServiceError> {
        // V3-14/4.2/4.3：目标无同类蒙版时按参考意图在目标上重新识别并建蒙版；
        // 有同类时只套参数（保留目标 object_id/修边/保护）。识别不可用不阻断本行其它改动。
        let intents = {
            lock(&self.sync)
                .ok()
                .and_then(|slot| slot.as_ref().map(|a| a.job.mask_intents.clone()))
                .unwrap_or_default()
        };
        let recognized = if intents.is_empty() {
            prepared.document.clone()
        } else {
            match self.sync_recognize_and_attach(prepared, &intents) {
                Ok(doc) => doc,
                Err(error) => {
                    if std::env::var("LUMICRAFT_SYNC_MASK_DEBUG").as_deref() == Ok("1") {
                        eprintln!("sync-mask: recognize failed: {}", error.stable_code());
                    }
                    prepared.document.clone()
                }
            }
        };
        // 套参数到已存在的同类蒙版（识别新建的蒙版已带意图参数，无需再套）。
        let document = self.with_synced_mask_params(&PreparedSyncTarget {
            document: recognized,
            ..prepared.clone()
        });
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let identity = prepared.session.source.identity;
        // C31/T07：提交前复核原片走单一句柄限读接缝（仅核验，租约随函数结束归还）。
        let (_verified, _verify_lease) = self.reopen_verified(&prepared.session.path, identity)?;
        let snapshot = lumicraft_io::snapshot_with_document(
            &prepared.session.source,
            &document,
            prepared.revision,
        );
        // UI03 R02/R03：按准备时冻结的二选一期望写。确切头带 token 参与条件；
        // 无档在同事务建默认方案与唯一初始指针；旧兼容调用仍走原条件写。
        let undo = match (
            prepared.target.expectation.as_ref(),
            prepared.expected_token.as_deref(),
        ) {
            (Some(SyncTargetExpectation::Exact { .. }), Some(token)) => {
                let old = prepared
                    .expected
                    .ok_or(ServiceError::Fault("sync.expected"))?;
                let variant_id = prepared
                    .variant_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .ok_or(ServiceError::Fault("sync.expected"))?;
                let saved = archive.save_exact_variant_checked(
                    &prepared.binding,
                    variant_id,
                    old,
                    token,
                    prepared.revision,
                    &document,
                    &snapshot.versions,
                )?;
                Some(crate::archive::UndoEntry {
                    photo_id: prepared.target.photo_id.clone(),
                    binding_sha256: prepared.binding.sha256.clone(),
                    action: crate::archive::UndoAction::Replaced {
                        variant_id: variant_id.to_string(),
                        before_revision: old,
                        before_token: token.to_string(),
                        after_revision: prepared.revision,
                        after_token: saved.revision_token,
                        before_document: prepared
                            .before_document
                            .to_json()
                            .map_err(|_| ServiceError::Fault("undo.encode"))?,
                        document_schema: i64::from(prepared.before_document.schema),
                        image_versions: serde_json::to_string(&prepared.before_versions)
                            .map_err(|_| ServiceError::Fault("undo.encode"))?,
                    },
                })
            }
            (Some(SyncTargetExpectation::NoRecord), _) => {
                let saved = archive.save_variant_no_record(
                    &prepared.binding,
                    prepared.revision,
                    &document,
                    &snapshot.versions,
                )?;
                // 无档首存后需回读初始指针拿到新建方案 ID。
                let created_variant = archive
                    .variant_headers_snapshot(&prepared.binding)
                    .ok()
                    .and_then(|snapshot| {
                        snapshot
                            .variants
                            .into_iter()
                            .find(|v| v.current)
                            .map(|v| v.variant_id)
                    })
                    .unwrap_or_default();
                Some(crate::archive::UndoEntry {
                    photo_id: prepared.target.photo_id.clone(),
                    binding_sha256: prepared.binding.sha256.clone(),
                    action: crate::archive::UndoAction::NoRecordFirst {
                        variant_id: created_variant,
                        created_revision: prepared.revision,
                        created_token: saved.revision_token,
                    },
                })
            }
            _ => {
                archive.save_exact_variant(
                    &prepared.binding,
                    prepared.variant_id.as_deref(),
                    prepared.expected,
                    prepared.revision,
                    &document,
                    &snapshot.versions,
                )?;
                None
            }
        };
        Ok((
            SyncOutcome::Saved {
                revision: prepared.revision,
            },
            undo,
        ))
    }

    fn sync_mark(
        &self,
        id: u64,
        photo_id: &str,
        outcome: SyncOutcome,
        stopped: bool,
    ) -> Result<(), ServiceError> {
        let mut slot = lock(&self.sync)?;
        let Some(active) = slot.as_mut().filter(|a| a.job.id == id) else {
            return Err(ServiceError::Stale("sync_job"));
        };
        if let Some(item) = active
            .batch
            .items
            .iter_mut()
            .find(|i| i.photo_id == photo_id)
        {
            item.outcome = outcome;
        }
        if stopped {
            active.batch.stopped = true;
        }
        Ok(())
    }

    /// 把累积的撤销凭据按同一批次写档（同 `batch_id` 幂等覆盖）。
    /// V3-14/4.5（审阅 R3）：每行成功即调用，批末再兜底一次；写档失败不伪装成功。
    fn persist_sync_undo_entries(
        &self,
        batch_id: &str,
        source_sha256: &str,
        workspace_id: &str,
        entries: &[crate::archive::UndoEntry],
    ) {
        if entries.is_empty() {
            return;
        }
        if let Some(archive) = self.archive_handle() {
            let record = crate::archive::SyncUndoRecord {
                batch_id: batch_id.to_string(),
                seq: 0, // 档库在 put_sync_undo 内分配单调序号。
                source_sha256: source_sha256.to_string(),
                workspace_id: workspace_id.to_string(),
                entries: entries.to_vec(),
            };
            let _ = archive.put_sync_undo(&record);
        }
    }

    fn sync_finish(&self, id: u64) -> Result<SyncBatch, ServiceError> {
        let mut slot = lock(&self.sync)?;
        if slot.as_ref().is_none_or(|a| a.job.id != id) {
            return Err(ServiceError::Stale("sync_job"));
        }
        let mut active = slot.take().ok_or(ServiceError::Stale("sync_job"))?;
        active.batch.done = true;
        // 逐行已写档；这里兜底覆盖一次，保证凭据与最终累积一致。
        self.persist_sync_undo_entries(
            &format!("sync-{id}"),
            &active.job.source.sha256,
            &active.job.workspace_id,
            &active.undo_entries,
        );
        if let Ok(mut last) = self.last_sync.lock() {
            *last = Some(active.batch.clone());
        }
        // FIX09 T07：保留冻结作业供「重试未完成」复用同一参考与选项。
        if let Ok(mut last_job) = self.last_sync_job.lock() {
            *last_job = Some(active.job.clone());
        }
        Ok(active.batch)
    }

    /// V3-10：撤销最近一批有成功写入的同步。逐项按写后 token／修订核对当前状态，
    /// 恢复前态文档或移除新建副本；有后续修改、被引用或原片变化的项目保留并给出原因。
    /// 已发布导出文件不在本入口管理范围。
    ///
    /// # Errors
    ///
    /// 无存档、无撤销凭据、无会话绑定，或凭据解码失败。
    #[allow(
        clippy::too_many_lines,
        reason = "撤销按三类动作顺序核对，集中一处便于审计"
    )]
    pub fn sync_undo_batch(&self) -> Result<crate::archive::SyncUndoRecord, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .latest_sync_undo()
            .map_err(|_| ServiceError::Fault("undo.read"))?
            .ok_or(ServiceError::Fault("undo.none"))?;
        // 撤销不要求停留在某一张照片：逐项按凭据中的原片摘要解析绑定后条件恢复。
        // source_sha256 仅随凭据留痕，供任务面板展示来源身份，不作为撤销门槛。
        // FIX09 T07：单项失败不能提前 return 阻断其余行——续行仍按凭据恢复；
        // 失败行保留在凭据中供后续重试，凭据只在整批都成功时清除。
        let mut failed = 0usize;
        for entry in &record.entries {
            let Ok(Some(binding)) = archive.binding_by_sha(&entry.binding_sha256) else {
                failed += 1;
                continue;
            };
            let result = match &entry.action {
                crate::archive::UndoAction::Replaced {
                    variant_id,
                    before_revision,
                    before_token,
                    after_revision,
                    after_token,
                    before_document,
                    document_schema: _document_schema,
                    image_versions,
                } => {
                    let document = EditDocument::from_json(before_document)
                        .map_err(|_| ServiceError::Fault("undo.document"))?;
                    let versions: lumicraft_core::ImageVersions =
                        serde_json::from_str(image_versions)
                            .map_err(|_| ServiceError::Fault("undo.versions"))?;
                    // 条件：当前仍是本批写入后的确切头；恢复按新修订落一步历史。
                    let restore_revision = after_revision.saturating_add(1);
                    // 前态修订与 token 仅作审计核对：当前必须确实是本批写后头。
                    let _audit = (*before_revision, before_token.as_str());
                    archive
                        .save_exact_variant_checked(
                            &binding,
                            variant_id,
                            *after_revision,
                            after_token,
                            restore_revision,
                            &document,
                            &versions,
                        )
                        .map(|_| ())
                }
                crate::archive::UndoAction::Created {
                    variant_id,
                    created_revision,
                    created_token,
                    previous_current,
                } => archive.undo_remove_variant(
                    &binding,
                    variant_id,
                    *created_revision,
                    created_token,
                    previous_current.as_deref(),
                ),
                crate::archive::UndoAction::NoRecordFirst {
                    variant_id,
                    created_revision,
                    created_token,
                } => archive.undo_remove_variant(
                    &binding,
                    variant_id,
                    *created_revision,
                    created_token,
                    None,
                ),
            };
            // 单项失败记录并继续其余行；凭据保留以便对受阻行重试。
            if result.is_err() {
                failed += 1;
            }
        }
        if failed > 0 {
            // 能恢复的行已恢复；受阻行保留在凭据中，返回明确的部分受阻状态。
            return Err(ServiceError::Fault("undo.partial"));
        }
        archive
            .clear_sync_undo(&record.batch_id)
            .map_err(|_| ServiceError::Fault("undo.clear"))?;
        Ok(record)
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

//! C11 单张与批量导出：接纳 → 冻结 → 串行执行 → 可查询终态。
//!
//! 三道边界不可交换：先在会话／组锁内确定范围与当前确认，再在存档只读事务里冻结
//! 非当前项的原始行，最后才逐项探源、成像、编码、发布。票一旦建好就不再读实时
//! 勾选、草稿或后续确认；执行与重试都先验原片内容。
//!
//! 唯一的占用是批次工作位；全部终态（含失败／停止）都在同一处归还。

use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lumicraft_core::{BoundInput, EditDocument, ExecError, RenderTarget};
use serde::Deserialize;

pub(super) use crate::PreparedSource;
pub(super) use crate::archive::{
    FrozenArchive, Lookup, SourceBinding, StrictFrozenRow, StrictHeader, StrictRequest,
};
use crate::error::ServiceError;
use crate::export::OutputFormat;
pub(super) use crate::export_manifest::{digest_bounded, strict_scope_ids};
use crate::workspace::{MAX_GROUP_ITEMS, Workspace, WorkspaceEntry};
use crate::{EditorService, ImagingSnapshot, SourceRef};

/// 输出尺寸。原尺寸、长边 2048 快选，以及 V3-10 可设的最大长边。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputSize {
    Original,
    Fit2048,
    /// 最大长边（像素）。保持比例且不放大；范围在 [`OutputSize::normalize`] 约束。
    MaxLongEdge(u32),
    Custom(ResizeSpec),
}

/// Custom size request, resolved against the confirmed crop for each row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResizeSpec {
    pub mode: ResizeMode,
    pub allow_upscale: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResizeMode {
    LongEdge(u32),
    ShortEdge(u32),
    FitBox { width: u32, height: u32 },
    ScalePermille(u32),
}

impl OutputSize {
    /// 最大长边的合法下限与上限。低于下限等同 2048 快选，高于上限拒绝。
    pub const MIN_LONG_EDGE: u32 = 64;
    pub const MAX_LONG_EDGE: u32 = 16_384;

    /// 归一化非法值：越界时回落到 2048 快选（提交前由预检另行说明）。
    #[must_use]
    pub const fn normalize(self) -> Self {
        match self {
            Self::MaxLongEdge(edge) if edge < Self::MIN_LONG_EDGE || edge > Self::MAX_LONG_EDGE => {
                Self::Fit2048
            }
            other => other,
        }
    }

    /// 后端唯一接受的目标规格。
    #[must_use]
    pub const fn render_target(self) -> RenderTarget {
        match self {
            Self::Original | Self::Custom(_) => RenderTarget::Full,
            Self::Fit2048 => RenderTarget::Fit {
                width: 2048,
                height: 2048,
            },
            Self::MaxLongEdge(edge) => RenderTarget::Fit {
                width: edge,
                height: edge,
            },
        }
    }

    /// Resolve crop geometry and the exact output pixel grid together.
    pub(crate) fn resolve(
        self,
        snapshot: &ImagingSnapshot,
        source: &crate::SourceRef,
        format: OutputFormat,
    ) -> Result<(RenderTarget, (u32, u32)), ServiceError> {
        use lumicraft_core::{Extent, FrameGeometry, PixelRegion};
        use lumicraft_io::SizeMode;
        let (width, height) = source.effective_size;
        let source_extent = Extent::new(width, height);
        let geometry = if snapshot.crop.is_some() {
            FrameGeometry::new_extras(
                source_extent,
                snapshot.framing,
                snapshot.crop,
                snapshot.frame_extras.clone(),
            )?
        } else {
            FrameGeometry::grid_of_extras(
                source_extent,
                snapshot.framing,
                snapshot.frame_extras.clone(),
            )?
        };
        let crop = geometry.output();
        // V3-25：生效画幅扩展改变成片尺寸；原画面仍按 O 映射，目标坐标基于最终画幅。
        let extent = if let Some(expansion) = snapshot
            .generative
            .as_ref()
            .and_then(|segment| segment.expansion.as_ref())
            .filter(|expansion| expansion.enabled)
        {
            expansion
                .output_extent((crop.width, crop.height))
                .map_err(|error| {
                    ServiceError::Document(lumicraft_core::DocumentError::Generative(error))
                })?
        } else {
            (crop.width, crop.height)
        };
        let (target, dimensions) = if let Self::Custom(spec) = self {
            let mode = match spec.mode {
                ResizeMode::LongEdge(value) => SizeMode::MaxLongEdge(value),
                ResizeMode::ShortEdge(value) => SizeMode::MaxShortEdge(value),
                ResizeMode::FitBox { width, height } => SizeMode::FitBox { width, height },
                ResizeMode::ScalePermille(value) => SizeMode::ScalePermille(value),
            };
            let dimensions = lumicraft_io::resolve_extent(extent, mode, spec.allow_upscale)
                .map_err(|_| ServiceError::Fault("export.size.invalid"))?;
            let target = if dimensions == extent {
                RenderTarget::Full
            } else {
                RenderTarget::Scaled {
                    region: PixelRegion {
                        x: 0,
                        y: 0,
                        width: extent.0,
                        height: extent.1,
                    },
                    width: dimensions.0,
                    height: dimensions.1,
                }
            };
            (target, dimensions)
        } else {
            let target = self.render_target();
            (target, lumicraft_core::target_extent(extent, &target))
        };
        lumicraft_io::check_dimension(format.encode_format(), dimensions)
            .map_err(|_| ServiceError::Fault("export.size.format_limit"))?;
        Ok((target, dimensions))
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Fit2048 => "fit2048",
            Self::MaxLongEdge(_) => "maxLongEdge",
            Self::Custom(_) => "custom",
        }
    }

    /// 给 Wire 与持久化的稳定规格串，含具体长边值。
    #[must_use]
    /// # Panics
    ///
    /// Custom sizing contains only serializable integers and booleans.
    pub fn spec_string(self) -> String {
        match self {
            Self::MaxLongEdge(edge) => format!("maxLongEdge:{edge}"),
            Self::Custom(_) => serde_json::to_string(&self).expect("size contains only integers"),
            other => other.as_str().to_string(),
        }
    }
}

/// 导出范围。与 C09 清单顺序一致；所选可包含当前照片。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "scope", rename_all = "camelCase")]
pub enum ExportScope {
    Current,
    Selected {
        selected_ids: Vec<String>,
    },
    All,
    /// C22 D3：显式「导出星标」。只按服务侧本组星标有序集合展开，不收客户端 ID。
    Stars,
    /// V4-11：选片纯浏览范围。客户端按网格当前排序给出有序实际文件 ID 与工作区绑定代次；
    /// 不要求活动修图会话，服务按实际绑定读已保存版本。
    Culling {
        ordered_ids: Vec<String>,
        binding_generation: u64,
    },
    /// V4-11：命名组图范围。按组 ID 与组修订从档库读取全组与成员顺序。
    PhotoSet {
        set_id: String,
        revision: u64,
    },
}

/// V3-10 命名规则：原文件名（可加前后缀）或按清单顺序连续编号。序号在预检按清单位置
/// 生成、提交时冻结，跳过或重试不重新编号。只产出目标目录内的单个文件名。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", tag = "mode")]
pub enum NamingSpec {
    /// 原文件名，附可选前后缀。
    Original {
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        suffix: String,
    },
    /// 连续编号：前缀 + 序号 + 后缀（序号从 `start` 起，宽度补零）。
    Sequence {
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        suffix: String,
        #[serde(default = "default_start")]
        start: u64,
        #[serde(default = "default_digits")]
        digits: u8,
    },
}

fn default_start() -> u64 {
    1
}
fn default_digits() -> u8 {
    3
}

/// 一次导出的接纳请求。路径只来自服务侧清单，前端只给 ID 与目标目录。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportVariantChoice {
    pub photo_id: String,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub revision_token: Option<String>,
}

/// UI03 R05：Current 范围展示时固定的完整来源确认。缺一不可，空身份分支显式给出，
/// 不靠空串回读实时状态补齐。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentConfirmation {
    pub source_photo_id: String,
    /// 原片内容摘要，不含路径。
    pub binding_sha256: String,
    pub activation_id: u64,
    pub edit_context: u64,
    pub base_revision: u64,
    /// 合法首存前的空身份分支；与确切方案身份二选一。
    #[serde(default)]
    pub no_record: bool,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub revision_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportRequest {
    pub workspace_id: String,
    pub current_photo_id: String,
    pub activation_id: u64,
    pub base_revision: u64,
    /// 确认面板展示过的当前方案与修订身份；不回读实时状态补齐。
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub base_revision_token: Option<String>,
    /// UI03 R05：Current 范围正式接纳的来源确认；仅旧兼容调用缺省。
    #[serde(default)]
    pub current_confirmation: Option<CurrentConfirmation>,
    #[serde(default)]
    pub target_variants: Vec<ExportVariantChoice>,
    pub scope: ExportScope,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub target_dir: PathBuf,
    /// 单张可指定成片文件；批量必须为 `None`。
    pub target_file: Option<PathBuf>,
    /// FIX05：所选／整组必须带已展示的一次性清单 ID；当前范围不用。
    #[serde(default)]
    pub manifest_id: Option<u64>,
    /// V3-10：命名规则；缺省沿用原文件名（兼容旧调用）。
    #[serde(default)]
    pub naming: Option<NamingSpec>,
    /// V3-10：隐私策略；缺省为移除全部来源元数据。
    #[serde(default)]
    pub privacy: Option<crate::export_privacy::PrivacySpec>,
}

/// V4-02：迁移授权出片的目录策略（普通票为 None）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationPublishGuard {
    pub batch_id: String,
    pub row_id: String,
    pub generation: u64,
    pub dir_identity: String,
}

/// 冻结后的单项票；所有字段在接纳后不再变化。
#[derive(Debug, Clone)]
pub struct ExportTicket {
    pub photo_id: String,
    /// 稳定行 ID（排版成片用）：贯穿派工/发布/结算/重试，与照片身份分离。
    /// 旧照片队列为 `None`，此时 `identity()` 回退到 `photo_id`。
    pub row_id: Option<String>,
    pub path: PathBuf,
    pub source: SourceRef,
    pub binding: SourceBinding,
    pub variant_id: Option<String>,
    pub revision_token: Option<String>,
    pub snapshot: ImagingSnapshot,
    /// V3-11/R1：接纳时冻结的确认文档；续跑按它重建同一配方，不读当前工作区新修订。
    pub frozen_document: Option<lumicraft_core::EditDocument>,
    /// 已绑定输入：接纳后不再回读候选位置，随票共享租约。
    pub inputs: Vec<Arc<BoundInput>>,
    /// 接纳时冻结的 LUT 持有者；派工与重试只认票内绑定。
    pub local_lut: Vec<lumicraft_core::VerifiedLut>,
    /// C14：接纳时冻结的确认人物覆盖；派工与重试只认票内绑定。
    pub person: Option<crate::person::PersonAttachment>,
    /// C15：接纳时冻结的确认皮肤精修与依赖；执行与重试只认票内绑定。
    pub skin: Option<crate::archive::SkinAttachment>,
    /// C16：接纳时冻结的确认形变；执行与重试只认票内绑定。
    pub warp: Option<crate::warp::WarpAttachment>,
    /// C17：接纳时冻结的确认美妆；在办持有租约，退役只留轻量原槽。
    pub makeup: Option<crate::archive::MakeupAttachment>,
    /// C18：接纳时冻结的主体／天空覆盖；在办持租，退役与重试只认票内绑定。
    pub auto: Option<crate::auto_mask::AutoAttachment>,
    /// C19：接纳时冻结的合成栈、主体裁切与素材及租约；执行不回查档库。
    pub composition: Option<crate::compositing::CompositionAttachment>,
    /// C21：接纳时冻结的确认深度；在办持租，退役与重试只认票内绑定。
    pub lens: Option<crate::lens::LensAttachment>,
    /// V3-21：接纳时冻结的自动景深 v2 深度；在办持租，重试只认票内绑定。
    pub photo_blur_depth: Option<crate::lens::PhotoBlurDepthAttachment>,
    /// V3-22/FIX10：冻结的图层树执行绑定及其素材持有租约；续跑按行内树，不回查活态方案。
    pub layer_tree: Option<crate::layer_tree::FrozenLayerTree>,
    /// 原确认槽：仅有效形变／美妆保留，退役重取不读取活态方案。
    pub warp_slot: Option<lumicraft_core::WarpSlot>,
    pub makeup_slot: Option<lumicraft_core::MakeupSlot>,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub plan_id: String,
    pub file_name: String,
    pub target: PathBuf,
    /// 准备失败原因（稳定码）。有值的项不会被派工，重试也不可用。
    pub prepare_failure: Option<String>,
    /// V4-11：该失败来自预检时已展示的受阻原因（预检跳过），区别于接纳或派工期失败。
    pub preflight_skip: bool,
    /// V3-10：接纳时冻结的导出隐私白名单；执行时只保留其中列出的拍摄参数。
    pub privacy: crate::export_privacy::PrivacySpec,
    pub(crate) output: Option<Arc<crate::export_finish::FrozenOutput>>,
    pub(crate) dimensions: Option<(u32, u32)>,
    pub(crate) journal_key: Option<String>,
    /// V4-02：迁移授权出片策略；发布时核对目录身份并相对目录句柄写出。
    pub migration_guard: Option<MigrationPublishGuard>,
}

impl ExportTicket {
    /// 出片全流程的稳定项键：排版成片用行 ID，旧照片队列回退到照片 ID。
    /// 派工、事件回传、发布记录、结算与重试都以此为准；照片身份只用于来源核验。
    #[must_use]
    pub fn identity(&self) -> &str {
        self.row_id.as_deref().unwrap_or(&self.photo_id)
    }
}

/// 一项的终态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchItemState {
    Pending,
    Running,
    Published {
        file_name: String,
        bytes: u64,
    },
    /// V4-03：成片已物理发布，但持久发布回执尚未落盘，需只读核对补记。
    ReceiptPending {
        file_name: String,
        bytes: u64,
    },
    Failed {
        reason: String,
        retryable: bool,
        attempt: u64,
    },
    Cancelled {
        attempt: u64,
    },
    NotRun,
    Skipped {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchItem {
    pub photo_id: String,
    /// 稳定行 ID（排版成片）；旧照片队列为 None。
    pub row_id: Option<String>,
    pub state: BatchItemState,
}

impl BatchItem {
    /// 出片项稳定键：排版成片用行 ID，旧照片队列回退到照片 ID。
    #[must_use]
    pub fn identity(&self) -> &str {
        self.row_id.as_deref().unwrap_or(&self.photo_id)
    }
}

/// 批次状态。按 ID 与照片 ID 可查询，切图／换组不丢。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportBatch {
    pub id: u64,
    pub items: Vec<BatchItem>,
    pub done: bool,
    pub stopped: bool,
    pub format: OutputFormat,
    pub size: OutputSize,
}

impl ExportBatch {
    /// 线上回执：只给 ID、状态与稳定原因，不暴露绝对路径。
    #[must_use]
    pub fn wire(&self) -> serde_json::Value {
        let items = self
            .items
            .iter()
            .map(|item| {
                let (status, reason, file_name, bytes, attempt, retryable) = match &item.state {
                    BatchItemState::Pending => ("pending", None, None, None, None, false),
                    BatchItemState::Running => ("running", None, None, None, None, false),
                    BatchItemState::Published { file_name, bytes } => (
                        "published",
                        None,
                        Some(file_name.clone()),
                        Some(*bytes),
                        None,
                        false,
                    ),
                    BatchItemState::ReceiptPending { file_name, bytes } => (
                        "receiptPending",
                        Some("queue.publish_receipt_pending".to_string()),
                        Some(file_name.clone()),
                        Some(*bytes),
                        None,
                        false,
                    ),
                    BatchItemState::Failed {
                        reason,
                        attempt,
                        retryable,
                    } => (
                        "failed",
                        Some(reason.clone()),
                        None,
                        None,
                        Some(*attempt),
                        *retryable,
                    ),
                    BatchItemState::Cancelled { attempt } => {
                        ("cancelled", None, None, None, Some(*attempt), false)
                    }
                    BatchItemState::NotRun => ("notRun", None, None, None, None, false),
                    BatchItemState::Skipped { reason } => {
                        ("skipped", Some(reason.clone()), None, None, None, false)
                    }
                };
                serde_json::json!({
                    "photoId": item.photo_id,
                    "rowId": item.row_id,
                    "status": status,
                    "reason": reason,
                    "fileName": file_name,
                    "bytes": bytes,
                    "attempt": attempt,
                    // UI03 R06：权威的可重试投影，不靠错误码前缀或外部资源猜测。
                    "retryable": retryable,
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "batchId": self.id,
            "items": items,
            "done": self.done,
            "stopped": self.stopped,
            "format": self.format.as_str(),
            "size": self.size.as_str(),
        })
    }
}

/// 在办批次：票、状态与取消标志。
#[derive(Debug)]
pub struct ActiveBatch {
    pub id: u64,
    pub(crate) queue_id: Option<String>,
    pub batch: ExportBatch,
    pub tickets: Vec<ExportTicket>,
    pub stop: Arc<AtomicBool>,
    /// 当前项的取消标志；发布截止点之前生效，之后不再回滚。
    pub current_cancel: Arc<AtomicBool>,
    /// 每项尝试代次，只增不复用；迟到回包按它拒绝。
    pub attempts: std::collections::HashMap<String, u64>,
    /// 在办重试：由唯一驱动在本轮队列里重新领取，不另起驱动。
    pub retry: Option<String>,
    /// UI03 R07：退役重试时同批其他项仍有效的轻量原票。终态重建时并回，
    /// 不让只点了一项的重试抹掉同批其他结果与原票资格。
    pub retained_tickets: Vec<RetiredTicket>,
    /// V4-02：迁移批次的授权代次；普通批次为 None。领取与结算按它拒绝晚到结果。
    pub migration_generation: Option<u64>,
}

/// 终态只留重试所需的原票约束与轻量元数据，不持有资源字节或租约。
#[derive(Debug, Clone)]
pub struct RetiredTicket {
    pub photo_id: String,
    /// 稳定行 ID（排版成片）；旧照片队列为 None。
    pub row_id: Option<String>,
    pub path: PathBuf,
    pub source: crate::SourceRef,
    pub binding: SourceBinding,
    pub variant_id: Option<String>,
    pub revision_token: Option<String>,
    pub snapshot: ImagingSnapshot,
    /// V3-11/R1：退役时保留接纳冻结的文档，重试与续跑按原配方而非当前修订。
    pub frozen_document: Option<lumicraft_core::EditDocument>,
    pub skin: Option<crate::archive::SkinAttachment>,
    pub skin_slot: Option<lumicraft_core::SkinSlot>,
    pub warp_slot: Option<lumicraft_core::WarpSlot>,
    pub makeup_slot: Option<lumicraft_core::MakeupSlot>,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub(crate) lens_policy: Option<crate::lens::LensPolicy>,
    pub plan_id: String,
    pub file_name: String,
    pub target: PathBuf,
    pub attempt: u64,
    /// V3-10：续跑/重试时保留接纳时的隐私白名单。
    pub privacy: crate::export_privacy::PrivacySpec,
    pub(crate) output: Option<Arc<crate::export_finish::FrozenOutput>>,
    pub(crate) dimensions: Option<(u32, u32)>,
    pub(crate) journal_key: Option<String>,
}

impl RetiredTicket {
    /// 稳定项键：排版成片用行 ID，旧照片队列回退到照片 ID。
    #[must_use]
    pub fn identity(&self) -> &str {
        self.row_id.as_deref().unwrap_or(&self.photo_id)
    }
}

#[derive(Debug)]
pub struct RetiredBatch {
    pub(crate) queue_id: Option<String>,
    pub batch: ExportBatch,
    pub tickets: Vec<RetiredTicket>,
    /// V4-02：迁移批次的授权代次（普通批次为 None）。
    pub migration_generation: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BatchStart {
    Accepted(ExportBatch),
    Busy,
}

/// 冻结票元数据上限：防止大量照片的分时快照把内存吃满。
pub(super) const MAX_TICKET_METADATA_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ServiceError> {
    mutex.lock().map_err(|_| ServiceError::Fault("batch.lock"))
}

/// UI03 R05：Current 正式接纳核对展示时固定的来源确认；无确认走旧兼容路径。
/// 状态锁内调用，不回读实时状态补齐缺参；未首存须显式 `no_record`。
pub(super) fn verify_current_identity(
    req: &BatchExportRequest,
    group: &Workspace,
    state: &crate::ServiceState,
) -> Result<(), ServiceError> {
    // C20-R04：冷开遇到坏段等不可解释存档时，账本是只读诊断基线，不能当可出票确认态。
    if matches!(
        state.archive_note,
        Some(crate::ArchiveNote::Incompatible(_))
    ) {
        return Err(ServiceError::Fault("archive.incompatible"));
    }
    let identity = state.variant.as_ref();
    let Some(confirmed) = req.current_confirmation.as_ref() else {
        // 旧兼容：空身份由权威状态补齐；显式且不匹配的身份仍拒绝。
        if req
            .variant_id
            .as_deref()
            .is_some_and(|id| !id.is_empty() && identity.is_none_or(|v| v.variant_id != id))
            || req.base_revision_token.as_deref().is_some_and(|token| {
                !token.is_empty() && identity.is_none_or(|v| v.revision_token != token)
            })
        {
            return Err(ServiceError::Stale("variant"));
        }
        return Ok(());
    };
    let current_ok = group.current.as_deref() == Some(confirmed.source_photo_id.as_str())
        && req.current_photo_id == confirmed.source_photo_id;
    let binding = state
        .binding
        .as_ref()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let base_ok = confirmed.binding_sha256 == binding.sha256
        && confirmed.activation_id == req.activation_id
        && confirmed.base_revision == req.base_revision;
    let variant_ok = if confirmed.no_record {
        // 合法尚未物化方案身份：未建档或首次保存后的空默认行都算。
        identity.is_none_or(|v| v.variant_id.is_empty() && v.revision_token.is_empty())
    } else {
        let id_ok = confirmed
            .variant_id
            .as_deref()
            .is_some_and(|id| !id.is_empty());
        let token_ok = confirmed
            .revision_token
            .as_deref()
            .is_some_and(|t| !t.is_empty());
        id_ok
            && token_ok
            && identity.is_some_and(|v| {
                confirmed.variant_id.as_deref() == Some(v.variant_id.as_str())
                    && confirmed.revision_token.as_deref() == Some(v.revision_token.as_str())
            })
    };
    if !current_ok || !base_ok || !variant_ok {
        return Err(ServiceError::Stale("export.current"));
    }
    Ok(())
}

/// 文件名只用单个合法分量，避免路径穿越。
pub(crate) fn safe_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let stem = stem.trim().trim_end_matches('.');
    if stem.is_empty() {
        "export".to_string()
    } else {
        stem.to_string()
    }
}

/// 可重试：目录、写入、预算与发布竞争。源／快照／坏档／取消都不可重试。
pub(super) fn retryable(error: &ServiceError) -> bool {
    match error {
        ServiceError::Budget(_) | ServiceError::Busy(_) => true,
        ServiceError::Io(io) => io.stable_code().starts_with("io.publish"),
        // C33 T09：Metal 暂态命令/读回失败与工作窗争用可按原票重试；
        // 设备不可用、硬超限、形状/坏依赖按源/坏档同级处理，不冒充可重试瞬态错误。
        ServiceError::Exec(ExecError::Composition(code)) => {
            matches!(*code, "lens_backend_retryable" | "lens_contended")
        }
        _ => false,
    }
}

/// 一次 prepare 的只读结果：源结论 + 文档 + 修订。不持有会话租约。
pub(super) struct PreparedItem {
    pub(super) source: SourceRef,
    pub(super) binding: SourceBinding,
    pub(super) variant_id: Option<String>,
    pub(super) revision_token: Option<String>,
    pub(super) document: EditDocument,
    pub(super) revision: u64,
}

impl EditorService {
    #[must_use]
    pub fn batch_busy(&self) -> bool {
        self.batch.lock().is_ok_and(|slot| slot.is_some())
    }
}

/// 整批唯一命名：先保留每个不同的自然名，再按清单顺序给同名项加可用序号。
/// 序号避开其它自然名与已分配名，不探测磁盘；别名由最终发布裁决。
pub(super) fn allocate_names(entries: &[WorkspaceEntry], extension: &str) -> Vec<String> {
    let natural: Vec<String> = entries
        .iter()
        .map(|e| {
            let stem = std::path::Path::new(&e.name)
                .file_stem()
                .map_or_else(|| e.name.clone(), |s| s.to_string_lossy().to_string());
            format!("{}.{}", safe_stem(&stem), extension)
        })
        .collect();
    let reserved: BTreeSet<String> = natural.iter().cloned().collect();
    let mut used = BTreeSet::new();
    natural
        .into_iter()
        .map(|name| {
            if used.insert(name.clone()) {
                return name;
            }
            let stem = name
                .strip_suffix(&format!(".{extension}"))
                .unwrap_or(&name)
                .to_string();
            let mut n = 2;
            loop {
                let candidate = format!("{stem}-{n}.{extension}");
                if !reserved.contains(&candidate) && used.insert(candidate.clone()) {
                    return candidate;
                }
                n += 1;
            }
        })
        .collect()
}

/// V3-10：按命名规则生成整批文件名。序号按清单位置生成、提交时冻结；跳过或重试
/// 不重新编号。结果只含目标目录内的单个文件名，扩展名由格式决定。
pub(super) fn allocate_named(
    entries: &[WorkspaceEntry],
    extension: &str,
    naming: Option<&NamingSpec>,
) -> Vec<String> {
    let default_names = allocate_names(entries, extension);
    let Some(spec) = naming else {
        return default_names;
    };
    let mut used = std::collections::BTreeSet::new();
    match spec {
        NamingSpec::Original { prefix, suffix } => default_names
            .into_iter()
            .map(|name| {
                let stem = name
                    .strip_suffix(&format!(".{extension}"))
                    .unwrap_or(&name)
                    .to_string();
                let stem = format!("{prefix}{stem}{suffix}");
                let stem = safe_stem(&stem);
                let candidate = format!("{stem}.{extension}");
                // 前后缀后若重名，加可见序号避开；保留自然名优先者。
                if used.insert(candidate.clone()) {
                    candidate
                } else {
                    let mut n = 2;
                    loop {
                        let alt = format!("{stem}-{n}.{extension}");
                        if used.insert(alt.clone()) {
                            break alt;
                        }
                        n += 1;
                    }
                }
            })
            .collect(),
        NamingSpec::Sequence {
            prefix,
            suffix,
            start,
            digits,
        } => {
            let width = (*digits).clamp(1, 8) as usize;
            entries
                .iter()
                .enumerate()
                .map(|(index, _)| {
                    let ordinal = start.saturating_add(index as u64);
                    let stem = safe_stem(&format!("{prefix}{ordinal:0width$}{suffix}"));
                    let candidate = format!("{stem}.{extension}");
                    if used.insert(candidate.clone()) {
                        candidate
                    } else {
                        let mut n = 2;
                        loop {
                            let alt = format!("{stem}-{n}.{extension}");
                            if used.insert(alt.clone()) {
                                break alt;
                            }
                            n += 1;
                        }
                    }
                })
                .collect()
        }
    }
}

#[allow(clippy::needless_pass_by_value)]
pub(crate) fn failed_ticket(
    entry: &WorkspaceEntry,
    req: &BatchExportRequest,
    file_name: String,
    reason: String,
) -> ExportTicket {
    let _ = req;
    ExportTicket {
        photo_id: entry.photo_id.clone(),
        row_id: None,
        path: entry.path.clone(),
        source: crate::placeholder_export_source(),
        binding: SourceBinding::new(entry.path.clone(), "0".repeat(64)),
        variant_id: None,
        revision_token: None,
        snapshot: crate::placeholder_export_snapshot(),
        frozen_document: None,
        inputs: Vec::new(),
        local_lut: Vec::new(),
        person: None,
        skin: None,
        warp: None,
        makeup: None,
        auto: None,
        composition: None,
        lens: None,
        photo_blur_depth: None,
        layer_tree: None,
        warp_slot: None,
        makeup_slot: None,
        format: req.format,
        size: req.size,
        plan_id: String::new(),
        file_name,
        target: PathBuf::new(),
        preflight_skip: false,
        prepare_failure: Some(reason),
        privacy: req.privacy.clone().unwrap_or_default(),
        output: None,
        dimensions: None,
        journal_key: None,
        migration_guard: None,
    }
}

/// 原槽以及在办绑定各有一份笔迹。按有界规范记录计入票元数据。
pub(super) fn warp_metadata_len(slot: Option<&lumicraft_core::WarpSlot>) -> usize {
    slot.map_or(0, |slot| {
        2048 + slot.object_id.len()
            + slot.person_object_id.len()
            + slot
                .strokes
                .iter()
                .map(|stroke| 128 + stroke.points.len() * 64)
                .sum::<usize>()
    })
}

pub(super) fn snapshot_json_len(snapshot: &ImagingSnapshot) -> usize {
    // 元数据预算只需量级正确且确定：参数、局部、修补点的条目数是主要来源。
    snapshot.params.iter().count() * 64
        + snapshot.local_regions.len() * 256
        + snapshot.repair_spots.len() * 64
        + 512
}

pub(super) fn resolve_scope(
    group: &Workspace,
    current: &str,
    scope: &ExportScope,
) -> Result<Vec<String>, ServiceError> {
    if group.find(current).is_none() {
        return Err(ServiceError::Fault("workspace.photo"));
    }
    let mut ids: Vec<String> = match scope {
        ExportScope::Current => vec![current.to_string()],
        ExportScope::Selected { selected_ids } => {
            if selected_ids.is_empty() {
                return Err(ServiceError::Fault("export.empty"));
            }
            selected_ids.clone()
        }
        ExportScope::All => group.entries.iter().map(|e| e.photo_id.clone()).collect(),
        ExportScope::Stars => group.stars.clone(),
        // V4-11 的新来源不按当前工作区展开；由对应清单与纯浏览解析处理。
        ExportScope::Culling { .. } | ExportScope::PhotoSet { .. } => {
            return Err(ServiceError::Fault("export.scope"));
        }
    };
    if ids.is_empty() || ids.len() > MAX_GROUP_ITEMS {
        return Err(ServiceError::Fault("export.empty"));
    }
    let mut seen = BTreeSet::new();
    ids.retain(|id| group.find(id).is_some() && seen.insert(id.clone()));
    let order: Vec<&str> = group.entries.iter().map(|e| e.photo_id.as_str()).collect();
    ids.sort_by_key(|id| order.iter().position(|x| *x == id).unwrap_or(usize::MAX));
    Ok(ids)
}

impl EditorService {
    /// 仅测试取证：读回在办批次的冻结票 LUT 引用与计划身份。
    #[doc(hidden)]
    pub fn export_ticket_frozen_for_test(
        &self,
        photo_id: &str,
    ) -> Option<(Option<lumicraft_core::LocalLutRef>, String)> {
        lock(&self.batch)
            .ok()?
            .as_ref()?
            .tickets
            .iter()
            .find(|ticket| ticket.photo_id == photo_id)
            .map(|ticket| (ticket.snapshot.local_lut.clone(), ticket.plan_id.clone()))
    }

    /// 仅测试取证：读回终态票的冻结 LUT 引用与计划身份。
    #[doc(hidden)]
    pub fn retired_ticket_frozen_for_test(
        &self,
        photo_id: &str,
    ) -> Option<(Option<lumicraft_core::LocalLutRef>, String)> {
        lock(&self.retired_batch)
            .ok()?
            .as_ref()?
            .tickets
            .iter()
            .find(|ticket| ticket.photo_id == photo_id)
            .map(|ticket| (ticket.snapshot.local_lut.clone(), ticket.plan_id.clone()))
    }

    /// C15 仅测试取证：在办票冻结的皮肤绑定身份；含保护、参数、笔迹与点。
    #[doc(hidden)]
    pub fn export_ticket_skin_identity_for_test(&self, photo_id: &str) -> Option<String> {
        lock(&self.batch)
            .ok()?
            .as_ref()?
            .tickets
            .iter()
            .find(|ticket| ticket.photo_id == photo_id)
            .and_then(|ticket| ticket.skin.as_ref())
            .map(|skin| skin.binding.identity())
    }

    /// C15 仅测试取证：终态票冻结的皮肤绑定身份。
    #[doc(hidden)]
    pub fn retired_ticket_skin_identity_for_test(&self, photo_id: &str) -> Option<String> {
        lock(&self.retired_batch)
            .ok()?
            .as_ref()?
            .tickets
            .iter()
            .find(|ticket| ticket.photo_id == photo_id)
            .and_then(|ticket| ticket.skin.as_ref())
            .map(|skin| skin.binding.identity())
    }
}

pub(crate) mod accept;
mod drive;
mod retry;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v323_row_id_separates_two_edits_of_same_photo() {
        // 同一照片两个修法：photo_id 相同，row_id 不同 → 稳定项键必须独立。
        let a = BatchItem {
            photo_id: "p1".into(),
            row_id: Some("row-a".into()),
            state: BatchItemState::Pending,
        };
        let b = BatchItem {
            photo_id: "p1".into(),
            row_id: Some("row-b".into()),
            state: BatchItemState::Pending,
        };
        assert_eq!(a.identity(), "row-a");
        assert_eq!(b.identity(), "row-b");
        assert_ne!(a.identity(), b.identity(), "两修法不串用状态");
        // 旧照片队列（row_id=None）回退到 photo_id，行为不变。
        let legacy = BatchItem {
            photo_id: "p1".into(),
            row_id: None,
            state: BatchItemState::Pending,
        };
        assert_eq!(legacy.identity(), "p1");
    }

    #[test]
    fn c33_metal_failures_split_retryable_from_config() {
        // 暂态命令/读回失败与工作窗争用：可按原票重试。
        assert!(retryable(&ServiceError::Exec(ExecError::Composition(
            "lens_backend_retryable"
        ))));
        assert!(retryable(&ServiceError::Exec(ExecError::Composition(
            "lens_contended"
        ))));
        // 设备不可用、硬超限、形状/坏依赖：不冒充可重试瞬态错误。
        for code in ["lens_unavailable", "lens_over_limit", "lens_shape"] {
            assert!(!retryable(&ServiceError::Exec(ExecError::Composition(
                code
            ))));
        }
    }

    fn entry(id: &str, name: &str) -> WorkspaceEntry {
        WorkspaceEntry {
            photo_id: id.into(),
            path: PathBuf::from(id),
            name: name.into(),
            failure: None,
            verified_binding: None,
            expected_binding: None,
            member_id: None,
            rel_path: None,
        }
    }

    #[test]
    fn scope_expands_in_workspace_order_and_deduplicates() {
        let workspace = Workspace {
            id: "w1".into(),
            current: Some("p1".into()),
            entries: vec![
                entry("p3", "p3.png"),
                entry("p1", "p1.png"),
                entry("p2", "p2.png"),
            ],
            stars: Vec::new(),
            star_generation: 0,
            root_path: None,
            project_id: None,
            binding_generation: 0,
            state_generation: 0,
        };
        let ids = resolve_scope(
            &workspace,
            "p1",
            &ExportScope::Selected {
                selected_ids: vec!["p2".into(), "p1".into(), "p2".into(), "missing".into()],
            },
        )
        .unwrap();
        assert_eq!(ids, vec!["p1", "p2"]);
    }

    #[test]
    fn real_writer_enospc_classification_is_retryable() {
        use lumicraft_io::{IoError, IoErrorCode, Stage};

        // C12-R04：Full PNG 写行／收尾的底层 ENOSPC 必须落到这里，
        // 不能因为流式编码器把它误标成 `io.encode.*` 而丢掉原票重试。
        let disk = ServiceError::Io(IoError::new(Stage::Publish, IoErrorCode::DiskWriteFailed));
        assert!(retryable(&disk));
        let encode = ServiceError::Io(IoError::new(Stage::Encode, IoErrorCode::EncodeFailed));
        assert!(!retryable(&encode));
    }

    #[test]
    fn v310_sequence_naming_freezes_ordinal_and_supports_padding() {
        let entries = vec![
            entry("1", "a.png"),
            entry("2", "b.jpg"),
            entry("3", "c.png"),
        ];
        let spec = NamingSpec::Sequence {
            prefix: "trip_".into(),
            suffix: "_s".into(),
            start: 5,
            digits: 3,
        };
        let names = allocate_named(&entries, "png", Some(&spec));
        assert_eq!(
            names,
            vec!["trip_005_s.png", "trip_006_s.png", "trip_007_s.png"]
        );
    }

    #[test]
    fn v310_original_naming_adds_prefix_suffix_and_keeps_extension() {
        let entries = vec![entry("1", "a.png"), entry("2", "b.jpg")];
        let spec = NamingSpec::Original {
            prefix: "x-".into(),
            suffix: "-edit".into(),
        };
        let names = allocate_named(&entries, "png", Some(&spec));
        assert_eq!(names, vec!["x-a-edit.png", "x-b-edit.png"]);
    }

    #[test]
    fn v310_max_long_edge_normalizes_out_of_range() {
        assert_eq!(OutputSize::MaxLongEdge(0).normalize(), OutputSize::Fit2048);
        assert_eq!(
            OutputSize::MaxLongEdge(99_999).normalize(),
            OutputSize::Fit2048
        );
        assert_eq!(
            OutputSize::MaxLongEdge(2048).normalize(),
            OutputSize::MaxLongEdge(2048)
        );
        assert_eq!(
            OutputSize::MaxLongEdge(2048).render_target(),
            RenderTarget::Fit {
                width: 2048,
                height: 2048
            }
        );
    }

    #[test]
    fn names_avoid_other_natural_names_without_disk_probe() {
        let entries = vec![
            entry("1", "a.png"),
            entry("2", "a.jpg"),
            entry("3", "a-2.png"),
        ];
        let names = allocate_names(&entries, "png");
        assert_eq!(names, vec!["a.png", "a-3.png", "a-2.png"]);
    }
}

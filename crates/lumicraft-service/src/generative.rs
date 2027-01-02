//! V3-25 · 可选生成式处理的纯逻辑：服务选项、逐操作可用性、凭据接口与受限结果下载校验。
//!
//! 凭据接口由桌面层接入系统钥匙串，服务层不落地密钥；启动和打开照片不会调用
//! 凭据读取或联系服务。所有外部结果只允许 HTTPS 与已核验主机，且不复用提交密钥。

use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::ServiceError;

/// 首版唯一外部服务标识与展示名。
pub const GENERATIVE_SERVICE: &str = "openai";
pub const GENERATIVE_PROVIDER: &str = "OpenAI GPT Image API";
/// 默认模型与已核对支持的模型列表（2026-12-22 公开文档）。
pub const GENERATIVE_MODEL_DEFAULT: &str = "gpt-image-2.5-sunburst";
pub const GENERATIVE_MODELS: [&str; 2] = ["gpt-image-2.5-sunburst", "gpt-image-2.5-flare"];
/// 首版发送质量档；费用估算以此档与公开费率给出输出区间。
pub const GENERATIVE_QUALITY: &str = "medium";
/// 服务端点支持的标准输出尺寸。
pub const GENERATIVE_REQUEST_SIZES: [(u32, u32); 3] = [(1024, 1024), (1536, 1024), (1024, 1536)];
/// 描述文本上限（字符）；留足服务端提示词长度余量。
pub const MAX_DESCRIPTION_CHARS: usize = 4000;
/// 局部补片允许的融合边缘像素范围与默认值。
pub const DEFAULT_BLEND_RADIUS: u32 = 8;
pub const MAX_BLEND_RADIUS: u32 = 64;
/// 扩图允许的内侧接缝带上限（原画幅像素）。
pub const MAX_INNER_SEAM: u32 = 512;
/// 扩图最终画幅像素上限，分配前拒绝过大尺寸。
pub const MAX_FINAL_PIXELS: u64 = 64_000_000;
/// 服务单次请求的蒙版与图像大小上限。
pub const MAX_REQUEST_MASK_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_REQUEST_IMAGE_BYTES: usize = 32 * 1024 * 1024;
/// 请求只发往该主机；密钥只用于该主机的接口认证。
pub const GENERATIVE_API_HOST: &str = "api.openai.com";
pub const GENERATIVE_API_BASE: &str = "https://api.openai.com/v1";
/// 结果下载允许的主机；服务返回的其他主机一律拒绝。
pub const GENERATIVE_RESULT_HOSTS: [&str; 1] = [GENERATIVE_API_HOST];
/// 密钥输入框接受的字节范围。
pub const MIN_API_KEY_BYTES: usize = 20;
pub const MAX_API_KEY_BYTES: usize = 512;
/// 结果链接与响应体上限。
pub const MAX_RESULT_URL_LEN: usize = 2048;
pub const MAX_RESULT_BYTES: u64 = 64 * 1024 * 1024;

/// 首版支持的四项操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerativeOperation {
    Erase,
    Replace,
    Background,
    Outpaint,
}

impl GenerativeOperation {
    pub const ALL: [Self; 4] = [Self::Erase, Self::Replace, Self::Background, Self::Outpaint];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Erase => "erase",
            Self::Replace => "replace",
            Self::Background => "background",
            Self::Outpaint => "outpaint",
        }
    }

    /// 按稳定标识还原操作类型；未知标识返回 `None`。
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "erase" => Some(Self::Erase),
            "replace" => Some(Self::Replace),
            "background" => Some(Self::Background),
            "outpaint" => Some(Self::Outpaint),
            _ => None,
        }
    }

    #[must_use]
    pub const fn purpose(self) -> &'static str {
        match self {
            Self::Erase => "生成式消除：移除圈定干扰物并补全周围画面",
            Self::Replace => "局部替换：按描述替换圈定区域",
            Self::Background => "生成背景：按描述生成作品底图",
            Self::Outpaint => "生成式扩图：向外扩展画幅并补全新增区域",
        }
    }
}

/// 扩图四侧增量（原画幅像素，非负）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExpansionPixels {
    #[serde(default)]
    pub left: u32,
    #[serde(default)]
    pub top: u32,
    #[serde(default)]
    pub right: u32,
    #[serde(default)]
    pub bottom: u32,
}

impl ExpansionPixels {
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.left == 0 && self.top == 0 && self.right == 0 && self.bottom == 0
    }
}

/// 形状坐标所在的当前呈现帧：服务据此把呈现帧坐标反投到扩展前 O 画幅。
/// 缩放由呈现帧尺寸与最终画幅尺寸之比得出，旋转绕帧中心，扩展新增区视为越界。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerativeShapeFrame {
    /// 呈现帧像素尺寸（画布上实际显示的帧）。
    pub width: u32,
    pub height: u32,
    /// 呈现帧相对最终画幅的顺时针旋转角（度，绕中心；默认 0）。
    #[serde(default)]
    pub rotation_degrees: f64,
    /// 呈现帧是否已包含当前生效扩图的新增区域。
    #[serde(default)]
    pub includes_expansion: bool,
}

/// 发起生成草稿的输入：操作、描述、可选蒙版与边界。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerativeDraftInput {
    pub operation: GenerativeOperation,
    #[serde(default)]
    pub description: String,
    /// 目标遮罩 PNG（base64）：不透明的白色为目标，黑／透明为保留；尺寸等于当前 O 画幅。
    #[serde(default)]
    pub mask_png_base64: Option<String>,
    /// 保护遮罩 PNG（base64）：白色（不透明）处禁止修改；尺寸等于当前 O 画幅。
    #[serde(default)]
    pub protect_png_base64: Option<String>,
    /// 目标形状（套索／画笔／已确认选区组件），坐标按 `shape_frame` 解释，缺省为 O 坐标。
    #[serde(default)]
    pub target_shape: Option<lumicraft_core::RepairShape>,
    /// 保护形状（画笔／套索），坐标按 `shape_frame` 解释。
    #[serde(default)]
    pub protect_shape: Option<lumicraft_core::RepairShape>,
    /// 已确认手动蒙版作为目标选区（按当前文档求值后反投到 O 画幅）。
    #[serde(default)]
    pub target_mask_id: Option<u32>,
    /// 形状坐标所在的当前呈现帧；省略时形状坐标即扩展前 O 坐标。
    #[serde(default)]
    pub shape_frame: Option<GenerativeShapeFrame>,
    /// 允许融合边缘外扩像素（0..=64）。
    #[serde(default)]
    pub blend_radius: Option<u32>,
    /// 扩图四侧增量（仅 outpaint 使用）。
    #[serde(default)]
    pub expand: Option<ExpansionPixels>,
    /// 扩图允许的内侧接缝带（原画幅像素，默认 0 完全保留原画面）。
    #[serde(default)]
    pub inner_seam: Option<u32>,
    /// 背景生成关联的主体层节点 ID；只留作本机装配依据，不发送。
    #[serde(default)]
    pub subject_node_id: Option<u64>,
    /// 复制既有已确认蒙版对象的引用；只留作本机装配依据，不发送。
    #[serde(default)]
    pub mask_object_id: Option<String>,
}

/// 发送范围在原画幅 O 上的整数矩形。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// 费用估算：按公开 token 费率给出输出估算区间，并说明可能计费的失败。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendCostEstimate {
    pub currency: &'static str,
    pub low_usd: f64,
    pub high_usd: f64,
    pub summary: String,
    pub note: &'static str,
}

/// 发送确认页展示的不可变包摘要。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendPackageSummary {
    pub request_kind: &'static str,
    pub scope_kind: &'static str,
    pub purpose: &'static str,
    pub scope_note: String,
    pub prompt: String,
    pub provider: &'static str,
    pub model: &'static str,
    pub quality: &'static str,
    pub size: String,
    pub image_width: u32,
    pub image_height: u32,
    pub mask_width: u32,
    pub mask_height: u32,
    pub has_image: bool,
    pub has_mask: bool,
    pub original_width: u32,
    pub original_height: u32,
    pub final_width: u32,
    pub final_height: u32,
    pub original_offset_x: i32,
    pub original_offset_y: i32,
    pub sent_rect_on_original: Option<SendRect>,
    /// 外发上下文说明：实际送入服务的图像范围（可能包含受保护或非目标像素）。
    pub context_note: String,
    /// 可编辑范围说明：扣除保护后的目标区域或新增画幅区域。
    pub editable_note: String,
    /// 可编辑目标在原画幅上的矩形（补片为扣除保护后的有效范围；其它操作无）。
    pub editable_rect_on_original: Option<SendRect>,
    pub sent_pixel_fraction: f64,
    pub image_digest: String,
    pub mask_digest: String,
    pub package_digest: String,
    pub cost: SendCostEstimate,
    pub billing_subject: &'static str,
    pub data_use: &'static str,
    pub retention: &'static str,
    pub provenance: &'static str,
}

/// 草稿视图：冻结发送包摘要、确认令牌与可用预览标记。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeDraftView {
    pub draft_id: u64,
    pub operation: GenerativeOperation,
    pub description: String,
    pub prompt: String,
    pub baseline_revision: u64,
    pub activation: u64,
    pub confirmation_token: Option<u64>,
    pub confirmed: bool,
    pub send: SendPackageSummary,
    pub status: DraftStatusView,
}

/// 一次性确认的消费回执。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools, reason = "确认回执按字段投影请求形态")]
pub struct GenerativeConfirmReceipt {
    pub draft_id: u64,
    pub package_digest: String,
    pub operation: GenerativeOperation,
    pub request_kind: &'static str,
    pub has_image: bool,
    pub has_mask: bool,
    pub prompt: String,
    pub provider: &'static str,
    pub model: &'static str,
    pub size: String,
    pub image_width: u32,
    pub image_height: u32,
    pub cost: SendCostEstimate,
    pub confirmed: bool,
    pub submitted: bool,
    pub request_id: String,
}

/// 草稿所处的提交／取回阶段；迟到回执只按当前阶段与请求身份落定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmissionPhase {
    Prepared,
    Submitting {
        attempt: u64,
    },
    Unknown {
        attempt: u64,
        code: String,
        request_id: String,
        can_query: bool,
    },
    Waiting {
        request_id: String,
        can_query: bool,
    },
    Failed {
        code: String,
        request_id: String,
    },
    Cancelled {
        request_id: String,
        remote_cancelled: bool,
    },
    Candidate {
        request_id: String,
    },
}

impl SubmissionPhase {
    #[must_use]
    pub const fn id(&self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Submitting { .. } => "submitting",
            Self::Unknown { .. } => "unknown",
            Self::Waiting { .. } => "waiting",
            Self::Failed { .. } => "failed",
            Self::Cancelled { .. } => "cancelled",
            Self::Candidate { .. } => "candidate",
        }
    }

    /// V4-24：映射为最小尝试记录的状态、可查询性与已知原因码。
    /// `prepared` 只存在于本机准备阶段，不落尝试记录。
    #[must_use]
    pub(crate) fn record_fields(&self) -> (&'static str, bool, &str) {
        match self {
            Self::Prepared | Self::Submitting { .. } => ("submitted", false, ""),
            Self::Unknown {
                code,
                request_id,
                can_query,
                ..
            } => (
                "unknown",
                *can_query && !request_id.is_empty(),
                code.as_str(),
            ),
            Self::Waiting {
                request_id,
                can_query,
            } => ("waiting", *can_query && !request_id.is_empty(), ""),
            Self::Failed { code, .. } => ("failed", false, code.as_str()),
            Self::Cancelled { .. } => ("cancelled", false, ""),
            Self::Candidate { .. } => ("candidate", false, ""),
        }
    }

    /// 该阶段是否仍有可继续的请求（取消／采用／放弃前阻止新确认覆盖任务槽）。
    #[must_use]
    pub(crate) fn is_resumable(&self) -> bool {
        matches!(
            self,
            Self::Submitting { .. }
                | Self::Unknown { .. }
                | Self::Waiting { .. }
                | Self::Candidate { .. }
        )
    }
}

/// 草稿状态投影：阶段、可用动作、已知请求身份与说明。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools, reason = "状态投影逐项列出可执行动作")]
pub struct DraftStatusView {
    pub phase: &'static str,
    pub can_confirm: bool,
    pub can_cancel: bool,
    pub can_query: bool,
    pub can_retry: bool,
    pub request_id: String,
    pub note: String,
    pub error_code: Option<String>,
    pub candidate_ready: bool,
    /// 当前候选/修边代次；采用时须带上实际呈现的代次。
    pub candidate_revision: u64,
}

/// 候选修边输入：补片调整融合半径/边缘羽化，扩图调整内侧接缝带。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerativeTrimInput {
    #[serde(default)]
    pub blend_radius: Option<u32>,
    #[serde(default)]
    pub edge_feather: Option<u32>,
    #[serde(default)]
    pub inner_seam: Option<u32>,
}

/// 发往服务的一次生成请求（只在传输层使用；自定义 Debug 不打印密钥、描述或像素）。
#[derive(Clone)]
pub struct GenerativeRequest {
    pub operation: GenerativeOperation,
    pub prompt: String,
    pub model: String,
    pub quality: String,
    pub size: String,
    pub image_png: Option<Vec<u8>>,
    pub mask_png: Option<Vec<u8>>,
    pub api_key: String,
}

impl fmt::Debug for GenerativeRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GenerativeRequest")
            .field("operation", &self.operation)
            .field("model", &self.model)
            .field("quality", &self.quality)
            .field("size", &self.size)
            .field("has_image", &self.image_png.is_some())
            .field("has_mask", &self.mask_png.is_some())
            .finish_non_exhaustive()
    }
}

/// 服务返回的图像字节与可查询的请求身份（若服务提供）。
#[derive(Clone)]
pub struct GenerativeReply {
    pub image_bytes: Vec<u8>,
    pub request_id: String,
}

impl fmt::Debug for GenerativeReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GenerativeReply")
            .field("image_bytes_len", &self.image_bytes.len())
            .field("request_id", &self.request_id)
            .finish()
    }
}

/// 一次提交的已知结果分类：明确未受理、可能已受理计费、已改由查询取回，或本地取消。
#[derive(Debug, Clone)]
pub enum GenerativeSubmitOutcome {
    Ready(GenerativeReply),
    Rejected { code: String },
    Unknown { code: String, request_id: String },
    Cancelled { remote_cancelled: bool },
}

/// 查询已有请求的结果分类。
#[derive(Debug, Clone)]
pub enum GenerativeQueryOutcome {
    Pending,
    Ready(GenerativeReply),
    Failed { code: String },
    Unsupported,
}

/// 已接纳的后台任务：与活动草稿分开结算；切图、切版或新草稿不丢失来源与候选。
#[derive(Debug)]
pub struct AcceptedTask {
    pub task_id: u64,
    pub archive_epoch: u64,
    pub activation: u64,
    pub variant_id: String,
    pub baseline_revision: u64,
    /// 原片内容摘要（来源身份）；重开后从尝试记录恢复。
    pub source_hex: String,
    pub operation: GenerativeOperation,
    pub prompt: String,
    pub package_digest: String,
    pub attempt: u64,
    pub request_id: String,
    pub submission: SubmissionPhase,
    pub candidate_bytes: Option<Vec<u8>>,
    /// 在途请求的本机取消标记；取消等待或停用服务时置位。
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// 应用中断后从最小尝试记录重建：无候选字节，来源按档库重新核对。
    pub interrupted: bool,
    /// 重开后按方案身份在档库解析出的来源照片路径；运行内任务为空。
    pub source_path: String,
    /// 已同步到尝试记录的状态；一致时不再重复写库。
    pub recorded_status: Option<String>,
}

impl AcceptedTask {
    /// 尝试记录尚未同步到当前阶段时返回要写入的状态。
    pub(crate) fn pending_record(&self) -> Option<(&'static str, bool, &str)> {
        let (status, can_query, reason) = self.submission.record_fields();
        if self.recorded_status.as_deref() == Some(status) {
            return None;
        }
        Some((status, can_query, reason))
    }
}

/// 已接纳任务的只读投影：标明来源、等待阶段与是否仍对应当前画面。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(
    clippy::struct_excessive_bools,
    reason = "任务投影的查询/取消/候选/来源匹配各自独立，来自任务阶段与当前上下文"
)]
pub struct GenerativeTaskView {
    pub task_id: u64,
    /// 运行内仍绑定的草稿号；重开重建的任务无活动草稿时为空。
    pub draft_id: Option<u64>,
    pub operation: GenerativeOperation,
    pub phase: &'static str,
    pub request_id: String,
    pub error_code: Option<String>,
    pub can_query: bool,
    pub can_cancel: bool,
    pub candidate_ready: bool,
    pub activation: u64,
    pub variant_id: String,
    pub baseline_revision: u64,
    /// 任务来源是否仍是当前档库、照片与版本。
    pub source_matches: bool,
    pub prompt: String,
    /// 应用中断后从尝试记录重建；无候选字节，重新生成需重新确认。
    pub interrupted: bool,
    /// 重开后按方案身份在档库解析出的来源照片路径（查不到为空）。
    pub source_path: String,
}

/// 后台提交完成、等待在读取时按当前状态落定的回执。
#[derive(Debug)]
pub(crate) struct PendingOutcome {
    pub task_id: u64,
    pub draft_id: u64,
    pub attempt: u64,
    pub outcome: GenerativeSubmitOutcome,
}

/// V4-24/3.1：候选正常效果帧的呈现身份；采用时按它核对画布确已呈现该代次。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerativePresentFrame {
    pub plan_id: String,
    pub seq: u64,
    pub revision: u64,
    pub edit_generation: u64,
    pub activation: u64,
    pub generation: u64,
}

/// V4-24/3.1：生成候选的画布呈现槽（只供预览，不写编辑）。
/// 文档由确认文档加候选的临时生成段构成，经既有预览管线按采用／出片同一
/// 放置融合口径渲染；候选对象先以未引用形式写入档库供绑定解析读取。
#[derive(Debug)]
pub struct GenerativePresentSlot {
    pub activation: u64,
    pub variant_id: String,
    pub base_revision: u64,
    pub draft_id: u64,
    /// 装配时的候选代次；草稿修边或换候选后须重新呈现才能采用。
    pub candidate_revision: u64,
    pub operation: GenerativeOperation,
    /// 呈现代次：预览请求按它注入候选文档，旧帧按代次拒绝。
    pub generation: u64,
    /// 最近一次正常候选帧身份（对照/覆盖帧不记录）；采用须携带此凭据。
    pub last_preview: Option<GenerativePresentFrame>,
    pub document: lumicraft_core::EditDocument,
}

/// 候选在呈现画幅上的实际覆盖与保护依据（与采用／出片同一放置口径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativePresentCoverage {
    pub frame_width: u32,
    pub frame_height: u32,
    /// 原画面在最终画幅中的位置；扩图时是新画幅内的原比例原画面。
    pub original_rect: SendRect,
    /// 实际外发上下文在呈现画幅上的范围（可能包含受保护像素）。
    pub sent_rect: Option<SendRect>,
    /// 扣除保护后的可编辑范围（补片）；其它操作以原画面/层关系表达。
    pub editable_rect: Option<SendRect>,
}

/// 呈现回执：前端后续预览与采用必须携带此代次与候选代次。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativePresentAck {
    pub generation: u64,
    pub draft_id: u64,
    pub candidate_revision: u64,
    pub operation: GenerativeOperation,
    pub baseline_revision: u64,
    pub coverage: GenerativePresentCoverage,
}

/// 带呈现凭据的采用声明：候选最新代次 + 画布实际呈现帧身份缺一不可。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerativeAdoptPresent {
    pub draft_id: u64,
    pub candidate_revision: u64,
    pub present_generation: u64,
    pub frame_plan_id: String,
    pub frame_seq: u64,
    pub frame_revision: u64,
    pub frame_edit_generation: u64,
    pub frame_activation: u64,
}

/// 采用提交成功但回执丢失时的有界回放记录（只留已提交身份与回执，不存像素/密钥）。
#[derive(Debug, Clone)]
pub struct GenerativeAdoptSettlement {
    pub claim: GenerativeAdoptPresent,
    pub activation: u64,
    pub receipt: serde_json::Value,
}

pub const GENERATIVE_ADOPT_LOG_CAP: usize = 16;

/// 空间依据变更（裁剪、取景、附加构图、层序）的预检输入；不提交即列出将停用的生成项。
///
/// 双层 `Option` 用来区分「未提供，不改动」与显式 `null`（清空该字段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerativeSpatialChange {
    #[serde(default)]
    pub crop: Option<Option<lumicraft_core::CropRect>>,
    #[serde(default)]
    pub framing: Option<lumicraft_core::Framing>,
    #[serde(default)]
    pub frame_extras: Option<Option<lumicraft_core::FrameExtras>>,
    #[serde(default)]
    pub layer_composition: Option<Option<lumicraft_core::LayerComposition>>,
}

/// 一次确认内提交空间依据变更并随同停用受影响已采用项；一步历史，可整体撤销。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerativeSpatialCommit {
    #[serde(default)]
    pub crop: Option<Option<lumicraft_core::CropRect>>,
    #[serde(default)]
    pub framing: Option<lumicraft_core::Framing>,
    #[serde(default)]
    pub frame_extras: Option<Option<lumicraft_core::FrameExtras>>,
    #[serde(default)]
    pub layer_composition: Option<Option<lumicraft_core::LayerComposition>>,
    /// 必须与预检冲突一一对应；每一项 action 均为 `disable`。
    #[serde(default)]
    pub disable: Vec<GenerativeAdoptedUpdate>,
}

impl From<&GenerativeSpatialCommit> for GenerativeSpatialChange {
    fn from(commit: &GenerativeSpatialCommit) -> Self {
        Self {
            crop: commit.crop,
            framing: commit.framing,
            frame_extras: commit.frame_extras.clone(),
            layer_composition: commit.layer_composition.clone(),
        }
    }
}

/// 已采用生成项的本机操作：停用、启用或移除（只解引用，不删除受保护对象）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerativeAdoptedUpdate {
    /// `patch` / `expansion` / `background`。
    pub kind: String,
    /// 补片 ID；扩图固定 `expansion`；背景为主体层 ID 字符串。
    pub id: String,
    /// `disable` / `enable` / `remove`。
    pub action: String,
}

/// 已采用项本机操作回执；文档与修订一次落地，可一步撤销。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeAdoptedUpdateView {
    pub kind: String,
    pub id: String,
    pub action: String,
    pub revision: u64,
    pub render_generation: u64,
    pub document: lumicraft_core::EditDocument,
}

/// 单操作可用性与原因；不可用时给出稳定原因码。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationAvailability {
    pub operation: GenerativeOperation,
    pub available: bool,
    pub reason: Option<&'static str>,
}

/// 费用口径：按公开 token 费率展示，估算只作上限参考。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativePricing {
    pub currency: &'static str,
    pub image_input_usd_per_million: f64,
    pub image_input_cached_usd_per_million: f64,
    pub image_output_usd_per_million: f64,
    pub text_input_usd_per_million: f64,
    pub text_input_cached_usd_per_million: f64,
    pub note: &'static str,
}

/// 偏好的投影：不含密钥本身，只含配置状态与逐操作可用性。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(
    clippy::struct_excessive_bools,
    reason = "启用、已配置、离线与密钥失效分别来自配置、钥匙串和实际请求观察，不能合并"
)]
pub struct GenerativePreferenceView {
    pub service: &'static str,
    pub provider: &'static str,
    pub enabled: bool,
    pub configured: bool,
    pub model: &'static str,
    /// 密钥侧的稳定原因（缺凭据、钥匙串不可用）；密钥已配置时为 `None`。
    pub credential_reason: Option<&'static str>,
    /// 依据本机最近一次实际请求结果记录的离线提示；不代表实时探测，也不触发联网。
    pub offline: bool,
    /// 密钥已配置但最近一次实际请求被服务判为未授权；更换或移除密钥、或再次成功后清除。
    pub credential_invalid: bool,
    pub operations: Vec<OperationAvailability>,
    pub pricing: GenerativePricing,
    pub billing_subject: &'static str,
    pub data_use: &'static str,
    pub retention: &'static str,
    pub provenance: &'static str,
    pub updated_at: i64,
}

/// 凭据存储接口。实现负责安全保存与读取，不把密钥写日志或错误文本。
pub trait CredentialStore: fmt::Debug + Send + Sync {
    /// 读取已保存密钥；未配置返回 `Ok(None)`。
    ///
    /// # Errors
    ///
    /// 钥匙串不可用或读取失败时返回稳定原因码。
    fn load(&self) -> Result<Option<String>, &'static str>;

    /// 保存或更新密钥。
    ///
    /// # Errors
    ///
    /// 写入失败时返回稳定原因码。
    fn save(&self, secret: &str) -> Result<(), &'static str>;

    /// 移除已保存密钥；本来不存在按成功处理。
    ///
    /// # Errors
    ///
    /// 删除失败时返回稳定原因码。
    fn remove(&self) -> Result<(), &'static str>;
}

/// 结果传输接口：提交生成请求、按需查询同一请求、下载受限结果链接。
pub trait GenerativeTransport: fmt::Debug + Send + Sync {
    /// 提交一次生成请求；实现需分类明确未受理、可能受理、已就绪或本地取消。
    fn submit(
        &self,
        request: &GenerativeRequest,
        cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome;

    /// 查询同一请求的结果；服务不支持时返回 [`GenerativeQueryOutcome::Unsupported`]。
    fn query(&self, request_id: &str, cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        let _ = (request_id, cancel);
        GenerativeQueryOutcome::Unsupported
    }

    /// 从已核验的 HTTPS 结果链接取回图像字节。
    ///
    /// # Errors
    ///
    /// 链接未核验、网络失败、重定向、响应超限或类型不符。
    fn download(&self, url: &str) -> Result<Vec<u8>, ServiceError>;
}

/// 内存凭据存储，供服务测试与无桌面环境验证使用；记录调用次数以验证启动静默。
#[derive(Debug, Default)]
pub struct MemoryCredentialStore {
    secret: Mutex<Option<String>>,
    calls: AtomicU64,
}

impl MemoryCredentialStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 当前保存的密钥（测试观测用）。
    #[must_use]
    pub fn secret(&self) -> Option<String> {
        self.secret.lock().ok().and_then(|guard| guard.clone())
    }

    /// 凭据接口累计调用次数。
    #[must_use]
    pub fn calls(&self) -> u64 {
        self.calls.load(Ordering::SeqCst)
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn load(&self) -> Result<Option<String>, &'static str> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .secret
            .lock()
            .map_err(|_| "credential_unavailable")?
            .clone())
    }

    fn save(&self, secret: &str) -> Result<(), &'static str> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.secret.lock().map_err(|_| "credential_unavailable")? = Some(secret.to_string());
        Ok(())
    }

    fn remove(&self) -> Result<(), &'static str> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.secret.lock().map_err(|_| "credential_unavailable")? = None;
        Ok(())
    }
}

/// 固定失败的凭据存储，用于核对钥匙串不可用时的原因投影。
#[derive(Debug, Default)]
pub struct FailingCredentialStore;

impl CredentialStore for FailingCredentialStore {
    fn load(&self) -> Result<Option<String>, &'static str> {
        Err("credential_unavailable")
    }

    fn save(&self, _secret: &str) -> Result<(), &'static str> {
        Err("credential_unavailable")
    }

    fn remove(&self) -> Result<(), &'static str> {
        Err("credential_unavailable")
    }
}

/// 生成式处理运行时：凭据、传输、草稿与待确认代次。启动和开图不触碰内部接口。
#[derive(Default)]
pub struct GenerativeRuntime {
    pub(crate) credential: Option<std::sync::Arc<dyn CredentialStore>>,
    pub(crate) transport: Option<std::sync::Arc<dyn GenerativeTransport>>,
    /// 停用、改凭据或移除凭据时递增；旧确认与旧草稿据此失效。
    pub(crate) confirm_epoch: u64,
    pub(crate) draft: Option<crate::generative_package::DraftRuntime>,
    pub(crate) next_draft_id: u64,
    pub(crate) next_token: u64,
    /// 后台提交完成但尚未按当前状态落定的回执；下次读取时校验身份后应用或丢弃。
    pub(crate) pending_outcomes: Vec<PendingOutcome>,
    /// 草稿准备代次：新准备递增；旧准备晚到时不得覆盖新草稿。
    pub(crate) prepare_seq: u64,
    /// 已接纳的后台任务（与活动草稿分开结算）。
    pub(crate) task: Option<AcceptedTask>,
    pub(crate) next_task_id: u64,
    /// 后台线程累计回执条数（测试与诊断用来等待落定前同步）。
    pub(crate) last_completed_attempt: u64,
    /// 实际请求观察到网络不可达时的本机提示；只在观察到服务可达后清除。
    pub(crate) network_offline: bool,
    /// 实际请求被服务以未授权拒绝后的密钥失效提示；改凭据、移除凭据或成功后清除。
    pub(crate) credential_invalid: bool,
}

impl fmt::Debug for GenerativeRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GenerativeRuntime")
            .field("has_credential_store", &self.credential.is_some())
            .field("has_transport", &self.transport.is_some())
            .field("confirm_epoch", &self.confirm_epoch)
            .field("draft", &self.draft)
            .field("next_draft_id", &self.next_draft_id)
            .field("next_token", &self.next_token)
            .field("pending_outcomes", &self.pending_outcomes.len())
            .field("prepare_seq", &self.prepare_seq)
            .field("task", &self.task.as_ref().map(|task| task.task_id))
            .field("next_task_id", &self.next_task_id)
            .field("last_completed_attempt", &self.last_completed_attempt)
            .field("network_offline", &self.network_offline)
            .field("credential_invalid", &self.credential_invalid)
            .finish()
    }
}

impl GenerativeRuntime {
    pub(crate) fn bump_epoch(&mut self) {
        self.confirm_epoch = self.confirm_epoch.wrapping_add(1);
        // 停用、改凭据或移除凭据时，未提交的草稿与确认一并失效。
        self.draft = None;
        // V4-24：同时停止已接纳请求的本机等待；任务保留必要状态提示，
        // 迟到的远端结果只按「远端已确认取消」升级，不再改写其他状态。
        if let Some(task) = self.task.as_mut()
            && matches!(task.submission, SubmissionPhase::Submitting { .. })
        {
            if let Some(cancel) = task.cancel.as_ref() {
                cancel.store(true, Ordering::SeqCst);
            }
            task.cancel = None;
            task.submission = SubmissionPhase::Cancelled {
                request_id: task.request_id.clone(),
                remote_cancelled: false,
            };
        }
    }

    /// 记录一次实际提交结果对「离线」与「密钥失效」提示的影响；不改任何请求状态。
    pub(crate) fn observe_submit_outcome(&mut self, outcome: &GenerativeSubmitOutcome) {
        match outcome {
            GenerativeSubmitOutcome::Ready(_) => {
                self.network_offline = false;
                self.credential_invalid = false;
            }
            GenerativeSubmitOutcome::Rejected { code } => match code.as_str() {
                "provider_unreachable" => self.network_offline = true,
                "provider_unauthorized" => {
                    self.network_offline = false;
                    self.credential_invalid = true;
                }
                // 本地未发起：不更新连通性与凭据状态。
                "provider_spawn" => {}
                _ => self.network_offline = false,
            },
            GenerativeSubmitOutcome::Unknown { code, .. } => {
                if matches!(
                    code.as_str(),
                    "provider_unavailable"
                        | "provider_http"
                        | "provider_bad_response"
                        | "provider_bad_image"
                        | "provider_response_too_large"
                ) {
                    self.network_offline = false;
                }
            }
            GenerativeSubmitOutcome::Cancelled { .. } => {}
        }
    }

    /// 记录一次同请求查询结果对可用性提示的影响。
    pub(crate) fn observe_query_outcome(&mut self, outcome: &GenerativeQueryOutcome) {
        match outcome {
            GenerativeQueryOutcome::Pending => self.network_offline = false,
            GenerativeQueryOutcome::Ready(_) => {
                self.network_offline = false;
                self.credential_invalid = false;
            }
            GenerativeQueryOutcome::Failed { code } => match code.as_str() {
                "provider_unreachable" => self.network_offline = true,
                "provider_unauthorized" => {
                    self.network_offline = false;
                    self.credential_invalid = true;
                }
                _ => {}
            },
            GenerativeQueryOutcome::Unsupported => {}
        }
    }

    pub(crate) fn next_draft(&mut self) -> u64 {
        self.next_draft_id = self.next_draft_id.wrapping_add(1).max(1);
        self.next_draft_id
    }

    pub(crate) fn next_confirm_token(&mut self) -> u64 {
        self.next_token = self.next_token.wrapping_add(1).max(1);
        self.next_token
    }
}

/// 校验并规范化用户录入的 API 密钥：去首尾空白，只接受可打印 ASCII。
///
/// # Errors
///
/// 空、长度越界或含空白／控制字符时返回稳定原因码。
pub fn validate_api_key(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("key_empty");
    }
    if trimmed.len() < MIN_API_KEY_BYTES || trimmed.len() > MAX_API_KEY_BYTES {
        return Err("key_length");
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err("key_characters");
    }
    Ok(trimmed.to_string())
}

/// 校验结果下载链接：仅 HTTPS、无用户信息与端口、主机在核验列表内。
///
/// # Errors
///
/// 链接格式、协议或主机不符合时返回稳定原因码。
pub fn validate_result_url(url: &str) -> Result<(), &'static str> {
    if url.is_empty() || url.len() > MAX_RESULT_URL_LEN {
        return Err("result_url_invalid");
    }
    if url.bytes().any(|b| !(0x21..=0x7E).contains(&b)) {
        return Err("result_url_invalid");
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return Err("result_url_https");
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(':')
        || authority.contains('[')
        || authority.contains(']')
    {
        return Err("result_url_host_unverified");
    }
    let host = authority.to_ascii_lowercase();
    if !GENERATIVE_RESULT_HOSTS.contains(&host.as_str()) {
        return Err("result_url_host_unverified");
    }
    if rest[authority_end..].contains('#') {
        return Err("result_url_invalid");
    }
    Ok(())
}

/// 校验受限下载的响应状态、类型与长度：拒绝重定向、非 200、非图像与超限。
///
/// # Errors
///
/// 不满足受限下载条件时返回稳定原因码。
pub fn validate_download_reply(
    status: u16,
    content_type: &str,
    len: u64,
) -> Result<(), &'static str> {
    if (300..400).contains(&status) {
        return Err("download_redirect");
    }
    if status != 200 {
        return Err("download_http");
    }
    let main = content_type
        .trim()
        .to_ascii_lowercase()
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if !matches!(main.as_str(), "image/png" | "image/jpeg" | "image/webp") {
        return Err("download_type");
    }
    if len == 0 {
        return Err("download_empty");
    }
    if len > MAX_RESULT_BYTES {
        return Err("download_too_large");
    }
    Ok(())
}

/// 从响应状态行拆出状态码与内容类型。
#[must_use]
pub fn parse_download_status(stdout: &str) -> Option<(u16, String)> {
    let line = stdout.lines().rev().find(|line| !line.trim().is_empty())?;
    let mut parts = line.trim().splitn(2, ' ');
    let status = parts.next()?.parse().ok()?;
    let content_type = parts.next().unwrap_or("").trim().to_string();
    Some((status, content_type))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn api_key_validation_trims_and_rejects_bad_input() {
        let key = format!("sk-proj-{}", "a".repeat(30));
        assert_eq!(validate_api_key(&format!("  {key}\n")).unwrap(), key);
        assert_eq!(validate_api_key("   ").unwrap_err(), "key_empty");
        assert_eq!(validate_api_key("short").unwrap_err(), "key_length");
        assert_eq!(
            validate_api_key(&format!("sk-proj {}abcdefghijklmnopqrstuvwxyz", "")).unwrap_err(),
            "key_characters"
        );
        assert_eq!(
            validate_api_key(&format!("sk-proj-{}", "a".repeat(MAX_API_KEY_BYTES))).unwrap_err(),
            "key_length"
        );
    }

    #[test]
    fn result_url_only_allows_verified_https_host() {
        assert!(validate_result_url("https://api.openai.com/v1/images/x.png?sig=1").is_ok());
        assert_eq!(
            validate_result_url("http://api.openai.com/v1/x.png").unwrap_err(),
            "result_url_https"
        );
        assert_eq!(
            validate_result_url("https://evil.example/x.png").unwrap_err(),
            "result_url_host_unverified"
        );
        assert_eq!(
            validate_result_url("https://user@api.openai.com/x.png").unwrap_err(),
            "result_url_host_unverified"
        );
        assert_eq!(
            validate_result_url("https://api.openai.com:8443/x.png").unwrap_err(),
            "result_url_host_unverified"
        );
        assert_eq!(
            validate_result_url("https://api.openai.com/x.png#frag").unwrap_err(),
            "result_url_invalid"
        );
        assert_eq!(
            validate_result_url("https://api.openai.com/x y.png").unwrap_err(),
            "result_url_invalid"
        );
    }

    #[test]
    fn download_reply_rejects_redirect_type_and_size() {
        assert!(validate_download_reply(200, "image/png", 1024).is_ok());
        assert!(validate_download_reply(200, "image/jpeg; charset=binary", 1).is_ok());
        assert_eq!(
            validate_download_reply(302, "image/png", 10).unwrap_err(),
            "download_redirect"
        );
        assert_eq!(
            validate_download_reply(401, "image/png", 10).unwrap_err(),
            "download_http"
        );
        assert_eq!(
            validate_download_reply(200, "text/html", 10).unwrap_err(),
            "download_type"
        );
        assert_eq!(
            validate_download_reply(200, "image/png", 0).unwrap_err(),
            "download_empty"
        );
        assert_eq!(
            validate_download_reply(200, "image/png", MAX_RESULT_BYTES + 1).unwrap_err(),
            "download_too_large"
        );
    }

    #[test]
    fn status_line_parser_takes_last_line() {
        assert_eq!(
            parse_download_status("noise\n200 image/png\n"),
            Some((200, "image/png".to_string()))
        );
        assert_eq!(parse_download_status("").map(|x| x.0), None);
        assert_eq!(
            parse_download_status("500 text/plain"),
            Some((500, "text/plain".to_string()))
        );
    }
}

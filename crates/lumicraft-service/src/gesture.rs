//! 手势、草稿与不可变修订（任务 1.2）。
//!
//! 账本只管**编辑事实**：谁是当前确认修订、草稿改了哪些字段、撤销栈里有什么。它不知道
//! SQLite，也不知道 Tauri——存档在 [`crate::save`]，渲染在 [`crate`] 的服务入口。
//! 这条分工让"连续拖动只产生一次撤销项"这类判据可以在纯内存里被钉住（W02）。
//!
//! 四条不可让的语义：
//! 1. **一次手势一个修订**：草稿可反复预览，确认只在内容真的变了时递增修订；
//! 2. **令牌即作用域**：会话代次、手势编号、冻结状态三者任一不符，命令一律按过期拒绝，
//!    未取消的迟到确认不可能写进另一张图；
//! 3. **撤销不发明历史**：撤销／重做恢复完整文档内容，但发出的是**新的**单调修订，
//!    历史本身只在内存里且有界；
//! 4. **默认值不等于编辑**：把参数写回规格默认值、或给出覆盖全图的裁剪，归一后与基线同
//!    内容，因此不产生修订也不触发保存。

use lumicraft_core::{
    BandAdjust, ColorMix, CropRect, CurveChannel, DocumentError, EditDocument, Framing, HueBand,
    InputProfile, LOCAL_PARAM_KEYS, LocalRegion, MAX_LOCAL_REGIONS, MAX_REPAIR_SPOTS, ParamScope,
    ParamValue, RegionId, RepairSpot, RepairSpotId, SourceKind, ToneCurve, spec_for_str,
};

/// 会话基线的版本组：无档打开或新建账本时用。
///
/// V3-03/3.2：源解释策略与编码策略版本的真相在 io 层，service 在此组装唯一基线；
/// 从存档恢复时由调用方注入该步自己的版本组，不用它覆盖历史。
#[must_use]
pub(crate) fn baseline_versions() -> lumicraft_core::ImageVersions {
    lumicraft_core::ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: lumicraft_io::SOURCE_INTERPRETATION_VERSION.to_string(),
        raw_mapping: None,
        codec_policy: lumicraft_io::CODEC_POLICY_VERSION.to_string(),
    }
}

/// 撤销历史上限：超过就丢最旧的一条（设计 §1）。
pub const MAX_UNDO_HISTORY: usize = 100;

/// 活跃手势：令牌、从确认状态复制来的草稿、草稿代次。
///
/// 不另存"基线内容身份"：同一时刻只有一个活跃手势，确认时与当前确认内容比较即可，
/// 多存一份反而可能出现两份互相矛盾的判定依据。
/// 一次手势的凭据。`session` 绑会话代次，`gesture` 绑本会话内的手势编号。
///
/// 两个号都会前进，所以"旧会话的手势"与"同会话上一次已取消的手势"都无法通过核对。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct GestureToken {
    pub session: u64,
    pub gesture: u64,
}

/// 草稿补丁：全局参数、裁剪、渐变、构图角、曲线与颜色混合。
///
/// 补丁是**会话概念**，不是存档格式：一次拖动只提交最终有效候选，多个补丁在同一批里
/// 一起校验、一起落地（角度和为它收回的裁框必须同批）。
#[derive(Debug, Clone, PartialEq)]
pub enum EditPatch {
    /// 全局参数：`scope` 必须是 [`ParamScope::Global`]，局部值只能随渐变走。
    Global { key: String, value: ParamValue },
    /// 成片裁框（构图网格 G 上的整数半开框）；`None` 表示回到零细转时的整幅网格。
    Crop(Option<CropRect>),
    /// 新建或整区替换一个局部选区；按 `id` 定位，不按数组位置。
    LocalRegion(LocalRegion),
    /// 只写一个选区的单个局部参数；零值归一为缺席。
    LocalParam {
        id: RegionId,
        key: String,
        value: ParamValue,
    },
    /// 停用／启用一个选区；几何与参数不动。
    LocalEnabled { id: RegionId, enabled: bool },
    /// 删除一个选区。
    LocalRemove { id: RegionId },
    /// 新建或整点替换一个修补点（C08）；按 `id` 定位，不按数组位置。
    RepairSpot(RepairSpot),
    /// 删除一个修补点（C08）。
    RepairRemove { id: RepairSpotId },
    /// 构图角：四分之一转与细转。裁框仍走 [`EditPatch::Crop`]，两者可同批。
    Framing(Framing),
    /// V3-07：构图扩展段整体替换；`None` 表示移除（回到旧构图路径）。
    /// 段内版本/字段/范围在补丁落地时校验，几何（分母/裁框）由整批 `EditDocument::validate` 复核。
    FrameExtras(Option<lumicraft_core::FrameExtras>),
    /// 单条点曲线；`None` 重置该通道（单位线归一后与 `None` 同义）。
    Curve {
        channel: CurveChannel,
        curve: Option<ToneCurve>,
    },
    /// 单个色域的三轴值；三轴归零即重置该色域。
    ColorBand { band: HueBand, adjust: BandAdjust },
    /// 整组颜色混合一次替换；[`ColorMix::default()`] 即"重置整组"。
    ColorMix(ColorMix),
    /// C13：一个方案的本地 LUT 槽整体替换；`None` 表示移除。
    LocalLut(Option<lumicraft_core::LocalLutRef>),
    /// V4-13：有序 LUT 栈整体替换；`None` 表示移除。与旧单槽互斥，
    /// 写入本段时清掉旧槽；段内 ID/强度/解释/范围由文档校验把关。
    LutStack(Option<lumicraft_core::LutStackSegment>),
    /// C15：一个方案的确认精修槽整体替换；`None` 表示停用并移除。
    Skin(Option<lumicraft_core::SkinSlot>),
    /// C16：一个方案的确认形变槽整体替换；`None` 表示停用并移除。
    /// 槽的引用、控制值与笔迹合法性由 `EditDocument::validate` 统一把关。
    Warp(Option<lumicraft_core::WarpSlot>),
    /// C17：一个方案的确认美妆槽整体替换；`None` 表示停用并移除。
    Makeup(Option<lumicraft_core::MakeupSlot>),
    /// C19：一个方案的合成栈整体替换；`None` 表示移除。合法性由
    /// `EditDocument::validate` 统一把关（层 ID、槽约束、值域与素材引用）。
    Composition(Option<lumicraft_core::CompositionStack>),
    /// V3-22：一个方案的图层合成树整体替换；`None` 表示移除。合法性由
    /// `EditDocument::validate` 统一把关（节点 ID/关系/变换/引用），与旧栈互斥。
    LayerComposition(Option<lumicraft_core::LayerComposition>),
    /// V3-25：一个方案的生成段整体替换；`None` 表示移除。合法性由
    /// `EditDocument::validate` 统一把关（版本、ID、几何、扩图上限）。
    Generative(Option<lumicraft_core::GenerativeSegment>),
    /// C20：按分量合并胶片段；未选分量保留目标原值。
    /// 选中分量的段版本与强度在归一前严格校验。
    Film(lumicraft_core::FilmPatchParts),
    /// C21：一个方案的镜头虚化槽整体替换；`None` 表示移除段。
    /// 焦点、强度、开关与解释引用由 `EditDocument::validate` 统一把关，
    /// 坏段（未知版本/越界）即使全关也拒绝。
    LensBlur(Option<lumicraft_core::LensBlurSlot>),
    /// V3-03/3.2：输入配置整体替换；`None` 为恢复自动。正交于参数与成像槽，
    /// 仅在确实改变内容身份时产生修订（同值提交由账本归一丢弃）。
    InputProfile(Option<InputProfile>),
    /// V3-04：RAW 显影段整体替换；`None` 表示移除（回到基础显影）。
    /// 段内逐片初值由服务层从解码器回读后构造，前端只提交覆盖意图；坏段在落地前严格校验。
    RawDevelop(Option<lumicraft_core::RawDevelopSegment>),
    /// V3-08：全局光色段整体替换；`None` 表示移除（回到原有曲线／八色域行为）。
    /// 段内版本与值域在落地前严格校验；中性段由 setter 归一为缺段。
    LightColor(Option<lumicraft_core::LightColorSegment>),
    /// V3-11：命名蒙版段整体替换；`None` 表示移除。命名、启停、删除、复制与组件编辑
    /// 都由前端构造整段提交。段内版本/几何/参数在落地前严格校验，中性段归一为缺段。
    ManualMasks(Option<lumicraft_core::ManualMaskSegment>),
    /// V3-12：取样修复段整体替换；`None` 表示移除。新建、换源、移动、启停、删除与兼容转换
    /// 都由前端按稳定 ID 构造整段提交。段内版本/几何/参数在落地前严格校验，空段归一为缺段。
    /// 一次手势的末值就是本补丁携带的整段；迟到回执按手势令牌与基线修订拒绝。
    SampledRepairs(Option<lumicraft_core::SampledRepairSegment>),
    /// V3-15：按人精修段整体替换；`None` 表示移除。新建、换人、开关、单项复位与微调
    /// 都由前端按稳定条目 ID 构造整段提交。段内版本/稳定 ID/人物引用/参数在落地前严格
    /// 校验，空段归一为缺段。一次手势的末值就是本补丁携带的整段，走同一撤销/重做账本。
    Portrait(Option<lumicraft_core::PortraitSegment>),
    /// 当前手势的最新一笔目标；索引固定为起笔前笔迹数，更新草稿不累加。
    Liquify {
        index: usize,
        stroke: lumicraft_core::LiquifyStroke,
    },
    /// V3-17：形变段整体替换；`None` 表示移除。自由液化笔刷、冻结恢复、选人标定、
    /// 脸形与身形各工具都由前端按稳定 ID 构造整段提交。段内版本、笔迹/部位引用与
    /// 位移场在落地前严格校验，空段归一为缺段。一次手势的末值就是本补丁携带的整段，
    /// 走同一撤销/重做账本。
    Refine(Option<lumicraft_core::RefineSegment>),
    /// V3-19：HDR 高光意图。前端只提交 EV 与开关，冻结的输入解释由服务层从已确认
    /// 段继承；仅在 HDR 版本上生效，非 HDR 源拒绝。合并后严格校验，走同一撤销账本。
    Hdr(lumicraft_core::HdrPatchParts),
    /// V3-20：创意风格段整体替换；`None` 表示移除。调色换序、各分项覆盖、参考匹配采用、
    /// 光效与胶片扩展都由前端按稳定效果键构造整段提交。段内版本/顺序/参数在落地前严格
    /// 校验，空段归一为缺段。一次手势的末值就是本补丁携带的整段，走同一撤销/重做账本。
    /// 整段较大，用 `Box` 避免撑大补丁枚举。
    CreativeStyle(Option<Box<lumicraft_core::CreativeStyleSegment>>),
    /// V3-21：景深与动态模糊段整体替换；`None` 表示移除。点焦、区间、笔迹修正、
    /// 动态模式与保护都由前端按稳定段结构构造整段提交。段内版本/坐标/笔迹在落地前
    /// 严格校验，空段归一为缺段。一次手势的末值就是本补丁携带的整段，走同一撤销账本。
    /// 整段较大，用 `Box` 避免撑大补丁枚举。
    PhotoBlur(Option<Box<lumicraft_core::PhotoBlurSegment>>),
}

/// 一个不可变修订记录。存进历史后不再修改（历史里的旧值必须能原样回读）。
#[derive(Debug, Clone, PartialEq)]
pub struct RevisionRecord {
    pub revision: u64,
    pub document: EditDocument,
    /// 内容身份，用于"同值不产生新修订"的判定与存档对照。
    pub content_key: String,
    /// 版本内稳定的历史步骤 ID。撤销／重做复用旧步的文档与 ID，但每次落盘仍换写入凭据。
    pub step_id: String,
    /// 这一步自己的版本组（含源解释策略）。
    ///
    /// V3-03/3.2 审阅 R1：每步必须携带自己归档时的解释策略与成像版本，不能被当前
    /// 版本组覆盖——否则给旧编辑指定 P3 再恢复自动后，旧步骤会配上新解释。
    pub versions: lumicraft_core::ImageVersions,
}

impl RevisionRecord {
    #[must_use]
    pub fn new(document: EditDocument) -> Self {
        let content_key = document.content_key();
        Self {
            revision: 0,
            document,
            content_key,
            step_id: String::new(),
            versions: baseline_versions(),
        }
    }
}

/// 一份可落盘的历史：当前步、撤销栈、重做栈。步骤 ID 与写入凭据分开。
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryExport {
    pub current_step_id: String,
    pub undo: Vec<RevisionRecord>,
    pub redo: Vec<RevisionRecord>,
    pub next_step: u64,
}

/// 从存档恢复历史时的一步输入。
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredStep {
    pub step_id: String,
    pub revision: u64,
    pub document: EditDocument,
    /// 该步归档时的版本组，按步保留不被当前版本覆盖（V3-03/3.2、审阅 R1）。
    pub versions: lumicraft_core::ImageVersions,
}

/// 确认结果。
#[derive(Debug, Clone, PartialEq)]
pub enum CommitOutcome {
    /// 产生了新修订。
    Committed {
        revision: u64,
        document: EditDocument,
        /// 该修订是否比会话里已有的确认内容更新（供保存队列判定）。
        changed: bool,
    },
    /// 空提交／同值提交：修订不变，不写历史也不写库。
    Unchanged {
        revision: u64,
        document: EditDocument,
    },
}

impl CommitOutcome {
    /// 本次确认后的修订号。
    #[must_use]
    pub const fn revision(&self) -> u64 {
        match self {
            Self::Committed { revision, .. } | Self::Unchanged { revision, .. } => *revision,
        }
    }

    /// 是否真的产生了内容变化。
    #[must_use]
    pub const fn changed(&self) -> bool {
        matches!(self, Self::Committed { changed: true, .. })
    }
}

/// 一次显式意图的可判别结算结果（V4-05）。
///
/// 服务按原激活、会话、手势令牌与意图保留近期记录，供回执丢失后的按身份核对与
/// 安全重试；`unsettled` 表示账本已推进但确认快照尚未发布，可按原结算补齐发布，
/// 不会把重试再记成一步历史。`unknown` 表示无法归属，前端提示未明并允许回原片核对。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentSettlement {
    /// `confirmed` | `unchanged` | `cancelled` | `rejected` | `unsettled` | `unknown`
    pub status: &'static str,
    pub activation: u64,
    pub session: u64,
    pub gesture: u64,
    pub intent: u64,
    pub revision: Option<u64>,
    pub reason: Option<String>,
    /// 确认快照已发布并登记保存（仅 `confirmed` 为 true）。
    pub published: bool,
    /// FIX10：本次确认签发的保存票（未排队时为 None）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_ticket: Option<crate::SaveTicket>,
}

impl IntentSettlement {
    #[must_use]
    pub fn unknown(activation: u64, token: GestureToken, intent: u64, reason: &str) -> Self {
        Self {
            status: "unknown",
            activation,
            session: token.session,
            gesture: token.gesture,
            intent,
            revision: None,
            reason: Some(reason.to_string()),
            published: false,
            save_ticket: None,
        }
    }

    /// 归属核对：原激活、意图，以及有令牌时的手势与会话。未带令牌的取消墓碑（gesture=0）
    /// 只按激活与意图匹配。
    #[must_use]
    pub const fn matches(&self, activation: u64, token: GestureToken, intent: u64) -> bool {
        self.activation == activation
            && self.intent == intent
            && (self.gesture == 0
                || (self.session == token.session && self.gesture == token.gesture))
    }
}

/// 账本层的拒绝原因。
#[derive(Debug, Clone, PartialEq)]
pub enum LedgerError {
    /// 令牌属于旧会话（切图后不得影响另一张图）。
    StaleSession,
    /// 令牌属于已取消／已确认的手势。
    StaleGesture,
    /// 没有活跃手势。
    NoGesture,
    /// 活跃手势已由显式意图持有：旧入口不得接管。
    GestureOwned,
    /// 离页冻结中：不得开始新手势或确认。
    Frozen,
    /// 历史里没有可撤销／可重做的条目。
    HistoryEmpty,
    /// 文档内容不合法。
    Document(DocumentError),
    /// key 不在该作用域的允许集合里。
    ScopeMismatch { key: String, scope: &'static str },
}

impl LedgerError {
    /// 稳定码：不含参数值，只带 key（与 C03 同一口径）。
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::StaleSession => "service.stale.session",
            Self::StaleGesture => "service.stale.gesture",
            Self::NoGesture => "service.gesture.none",
            Self::GestureOwned => "service.gesture.owned",
            Self::Frozen => "service.stale.frozen",
            Self::HistoryEmpty => "service.history.empty",
            Self::Document(_) => "service.document.invalid",
            Self::ScopeMismatch { .. } => "service.param.scope_mismatch",
        }
    }
}

impl core::fmt::Display for LedgerError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ScopeMismatch { key, scope } => {
                write!(f, "{} ({scope}:{key})", self.stable_code())
            }
            other => f.write_str(other.stable_code()),
        }
    }
}

impl std::error::Error for LedgerError {}

#[derive(Debug)]
struct ActiveGesture {
    token: GestureToken,
    /// 显式意图编号；旧隐式手势为 `None`，显式手势的补丁序号从 1 起严格递增。
    intent: Option<u64>,
    /// 手势开始时绑定的编辑上下文；上下文一变，在途手势与迟到确认一律作废。
    context: u64,
    draft: EditDocument,
    /// 草稿代次：每次 `apply` 递增，供渲染侧区分同一手势内的连续预览。
    generation: u64,
    last_seq: u64,
    /// V4-05：本手势已接纳的补丁快照（序号，草稿内容摘要），用于核对候选帧的冻结快照。
    accepted: Vec<(u64, String)>,
}

/// 已登记、尚未落下第一批合法变化的显式意图。
#[derive(Debug, Clone, Copy)]
struct PendingGesture {
    intent: u64,
    token: GestureToken,
    context: u64,
    last_seq: u64,
}

/// 编辑账本。
#[derive(Debug)]
pub struct EditLedger {
    session_generation: u64,
    source_kind: SourceKind,
    extent: (u32, u32),
    revision: u64,
    /// 打开时的起点修订：无档为 0，有档为存档修订。用于区分"用户改过"与"只是打开"。
    opened_revision: u64,
    confirmed: RevisionRecord,
    gesture: Option<ActiveGesture>,
    pending: Option<PendingGesture>,
    /// 已结算（确认或取消）的最大意图号：迟到 begin 一律拒绝。
    settled_high: u64,
    next_gesture: u64,
    /// 渲染代次：任何会改变画面的状态变化（草稿、确认、撤销、重做、取消）都推进它。
    /// 预览票据用它作栅栏，因此**草稿帧与确认帧也不会互相覆盖**。
    render_generation: u64,
    undo: Vec<RevisionRecord>,
    redo: Vec<RevisionRecord>,
    /// 当前步骤的版本组（含源解释策略）。新确认的步骤继承它；从存档恢复的历史步
    /// 保留各自的版本组。V3-03/3.2。
    versions: lumicraft_core::ImageVersions,
    /// 版本内下一个历史步骤序号。步骤 ID 用 `s{n}`；与写入凭据分开。
    next_step: u64,
    /// 禁编辑成因位图：见 [`FreezeReason`]。非零即不可编辑。
    frozen_by: u8,
    /// 编辑上下文：切图、切工具／选区、取景或构图变化时推进。
    /// 它**不是**渲染代次：手势自身推进的 `render_generation` 不参与失效判定。
    edit_context: u64,
    /// 当前会话原片身份（源摘要）；用于确认时核对生成项的空间放置依据。
    placement_source_hex: String,
}

/// 禁编辑的成因（设计 §2「观察与编辑门禁」）。
///
/// 比较和离页是**两种独立的原因**：解除其中一个不得顺带解除另一个——否则在「前」
/// 对比里被保存失败拦下、点「留下」，画面还在看原片而编辑却已解冻。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreezeReason {
    /// 离页（换图／关闭）：取消草稿并钉在最新确认修订上。
    Leave,
    /// 「前」对比：只观察，不允许任何编辑入口。
    Compare,
}

impl FreezeReason {
    const fn bit(self) -> u8 {
        match self {
            Self::Leave => 0b01,
            Self::Compare => 0b10,
        }
    }
}

impl EditLedger {
    /// 建立账本。
    ///
    /// `revision`：无档打开传 `0`（会话基线，不写库）；有档打开传存档里的修订，
    /// 之后从该值继续递增，**不**为"确认默认值"再补一次提交（设计 §1）。
    #[must_use]
    pub fn new(
        document: EditDocument,
        revision: u64,
        source_kind: SourceKind,
        extent: (u32, u32),
        session_generation: u64,
    ) -> Self {
        let document = document.normalized(extent);
        let versions = baseline_versions();
        let confirmed = RevisionRecord {
            revision,
            content_key: document.content_key(),
            document,
            step_id: "s0".to_string(),
            versions: versions.clone(),
        };
        Self {
            session_generation,
            source_kind,
            extent,
            revision,
            opened_revision: revision,
            confirmed,
            gesture: None,
            pending: None,
            settled_high: 0,
            next_gesture: 0,
            render_generation: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            versions,
            next_step: 1,
            frozen_by: 0,
            edit_context: 0,
            placement_source_hex: String::new(),
        }
    }

    /// 记录当前原片身份，供空间变更确认时核对生成项放置依据。
    pub fn set_placement_source(&mut self, source_hex: String) {
        self.placement_source_hex = source_hex;
    }

    /// V3-02：用存档恢复的历史重建账本。当前步、两栈及下一步序号都来自可靠存档，
    /// 缺任一步骤时调用方不得构造（由存档层返回 `None` 退化为普通打开）。
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "恢复参数是一组来自同一存档事务的字段，拆成结构体只会把它们再包一层"
    )]
    pub fn restore(
        document: EditDocument,
        revision: u64,
        source_kind: SourceKind,
        extent: (u32, u32),
        session_generation: u64,
        current_step_id: String,
        current_versions: lumicraft_core::ImageVersions,
        undo: Vec<RestoredStep>,
        redo: Vec<RestoredStep>,
        next_step: u64,
    ) -> Self {
        let mut ledger = Self::new(document, revision, source_kind, extent, session_generation);
        ledger.confirmed.step_id = current_step_id;
        ledger.confirmed.versions = current_versions.clone();
        ledger.versions = current_versions;
        ledger.undo = undo
            .into_iter()
            .map(|step| {
                let content_key = step.document.content_key();
                RevisionRecord {
                    revision: step.revision,
                    document: step.document,
                    content_key,
                    step_id: step.step_id,
                    versions: step.versions,
                }
            })
            .collect();
        ledger.redo = redo
            .into_iter()
            .map(|step| {
                let content_key = step.document.content_key();
                RevisionRecord {
                    revision: step.revision,
                    document: step.document,
                    content_key,
                    step_id: step.step_id,
                    versions: step.versions,
                }
            })
            .collect();
        ledger.next_step = next_step.max(1);
        ledger
    }

    /// V3-02：导出当前历史供保存队列在写事务内一起落盘。
    #[must_use]
    pub fn history_export(&self) -> HistoryExport {
        HistoryExport {
            current_step_id: self.confirmed.step_id.clone(),
            undo: self.undo.clone(),
            redo: self.redo.clone(),
            next_step: self.next_step,
        }
    }

    /// 当前步 + 两栈引用的全部步骤，去重后供落盘。
    ///
    /// V3-03/3.2 审阅 R1：当前步用账本的版本组，历史步各自用它归档时的版本组——
    /// 不再把当前版本组复制给每一步，否则改解释策略会重写旧步骤。
    #[must_use]
    pub fn history_all_steps(&self) -> Vec<super::archive::HistoryStepRecord> {
        let mut out = Vec::with_capacity(self.undo.len() + self.redo.len() + 1);
        out.push(super::archive::HistoryStepRecord {
            step_id: self.confirmed.step_id.clone(),
            revision: self.revision,
            document: self.confirmed.document.clone(),
            versions: self.confirmed.versions.clone(),
            content_key: self.confirmed.content_key.clone(),
        });
        for record in self.undo.iter().chain(self.redo.iter()) {
            out.push(super::archive::HistoryStepRecord {
                step_id: record.step_id.clone(),
                revision: record.revision,
                document: record.document.clone(),
                versions: record.versions.clone(),
                content_key: record.content_key.clone(),
            });
        }
        out
    }

    fn next_step_id(&mut self) -> String {
        let id = format!("s{}", self.next_step);
        self.next_step += 1;
        id
    }

    #[must_use]
    pub const fn session_generation(&self) -> u64 {
        self.session_generation
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn confirmed(&self) -> &EditDocument {
        &self.confirmed.document
    }

    #[must_use]
    pub fn confirmed_record(&self) -> &RevisionRecord {
        &self.confirmed
    }

    /// 当前版本组（含源解释策略），供视图与导出核对（V3-03/3.2）。
    #[must_use]
    pub fn versions(&self) -> &lumicraft_core::ImageVersions {
        &self.versions
    }

    /// 设置当前版本组（含源解释策略）。指定／恢复输入配置时由服务层调用，
    /// 之后新确认的步骤继承新版本，而历史里的旧步骤保留各自版本（V3-03/3.2）。
    pub fn set_versions(&mut self, versions: lumicraft_core::ImageVersions) {
        self.versions = versions;
    }

    /// 渲染代次：预览票据的编辑栅栏用它，而不是修订号
    /// （草稿改了但没提交时修订不变，画面却必须换）。
    #[must_use]
    pub const fn render_generation(&self) -> u64 {
        self.render_generation
    }

    /// 只推进渲染代次，不改草稿、修订或历史（C10 试用候选切换用）。
    /// 预览栅栏、构图回执与帧票都认这一代次，所以旧试用帧不会覆盖新候选。
    pub fn bump_render_generation(&mut self) -> u64 {
        self.render_generation += 1;
        self.render_generation
    }

    #[must_use]
    pub const fn is_frozen(&self) -> bool {
        self.frozen_by != 0
    }

    /// 是否因某个具体原因被冻结：解除另一原因不影响它。
    #[must_use]
    pub const fn is_frozen_by(&self, reason: FreezeReason) -> bool {
        self.frozen_by & reason.bit() != 0
    }

    /// 手势登记也占有编辑权，即使第一批补丁还未抵达。
    #[must_use]
    pub(crate) const fn gesture_owned(&self) -> bool {
        self.pending.is_some() || self.gesture.is_some()
    }

    /// 当前是否有草稿（供 UI 显示与"导出只读确认状态"判定）。
    #[must_use]
    pub fn has_draft(&self) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|g| g.draft != self.confirmed.document)
    }

    #[must_use]
    pub fn draft(&self) -> Option<&EditDocument> {
        self.gesture.as_ref().map(|g| &g.draft)
    }

    #[must_use]
    pub fn draft_generation(&self) -> Option<u64> {
        self.gesture.as_ref().map(|g| g.generation)
    }

    /// 活跃手势的候选文档（渲染用）；无手势时就是确认修订。
    #[must_use]
    pub fn candidate(&self) -> &EditDocument {
        self.draft().unwrap_or(&self.confirmed.document)
    }

    /// 会话内是否发生过用户编辑（决定离页要不要等待保存）。
    #[must_use]
    pub fn has_user_edit(&self) -> bool {
        self.revision > self.opened_revision || !self.confirmed.document.is_unmodified(self.extent)
    }

    /// 打开时的起点修订：无档为 0，有档为存档修订。
    /// 打开时的起点修订。不靠 `revision == 0` 猜：有档打开时修订从存档值继续。
    #[must_use]
    pub const fn baseline_revision(&self) -> u64 {
        self.opened_revision
    }

    #[must_use]
    pub const fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    #[must_use]
    pub const fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// 隐式手势：旧入口（逐字段写参数）没有令牌概念，这里为它维持一个"当前手势"，
    /// 保证两条路径共用同一份修订与历史语义，而不是各写一套。
    ///
    /// # Errors
    ///
    /// 见 [`LedgerError`]。
    pub fn apply_implicit(&mut self, patches: &[EditPatch]) -> Result<EditDocument, LedgerError> {
        if self.gesture.as_ref().is_some_and(|g| g.intent.is_some()) || self.pending.is_some() {
            return Err(LedgerError::GestureOwned);
        }
        if self.gesture.is_none() {
            self.begin_gesture()?;
        }
        let token = self.gesture.as_ref().ok_or(LedgerError::NoGesture)?.token;
        self.apply(token, patches)
    }

    /// V3-09：把已经在确认基线上合并好的确切候选文档作为一次隐式手势提交。
    ///
    /// 与 [`Self::apply_implicit`] 的差别：不接收补丁、不重放任何字段，直接消费预览阶段
    /// 已产出的候选文档。审阅意见 1——确认必须与预览用同一份有效合并结果，避免预检
    /// 跳过的停用值在重放时写进目标。调用方须在锁内核对修订／上下文未变。
    ///
    /// # Errors
    ///
    /// 见 [`LedgerError`]；文档不合法或仍有在途显式意图时拒绝。
    pub fn commit_exact_document(
        &mut self,
        document: EditDocument,
    ) -> Result<CommitOutcome, LedgerError> {
        if self.frozen_by != 0 {
            return Err(LedgerError::Frozen);
        }
        if self.gesture.as_ref().is_some_and(|g| g.intent.is_some()) || self.pending.is_some() {
            return Err(LedgerError::GestureOwned);
        }
        let mut normalized = document.normalized(self.extent);
        normalized
            .validate(self.extent, self.source_kind)
            .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
        if self.disable_placement_conflicts(&mut normalized) {
            normalized.schema = normalized.effective_schema();
            normalized
                .validate(self.extent, self.source_kind)
                .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
        }
        if self.gesture.is_none() {
            self.begin_gesture()?;
        }
        let token = self.gesture.as_ref().ok_or(LedgerError::NoGesture)?.token;
        if let Some(active) = self.gesture.as_mut()
            && active.draft != normalized
        {
            active.draft = normalized;
            active.generation += 1;
            self.render_generation += 1;
        }
        self.commit(token)
    }

    /// 确认当前（含隐式）手势。无草稿时返回未变更。
    ///
    /// # Errors
    ///
    /// 见 [`LedgerError`]。
    pub fn commit_current(&mut self) -> Result<CommitOutcome, LedgerError> {
        if self.gesture.as_ref().is_some_and(|g| g.intent.is_some()) || self.pending.is_some() {
            return Err(LedgerError::GestureOwned);
        }
        match self.gesture.as_ref().map(|g| g.token) {
            Some(token) => self.commit(token),
            None => Ok(CommitOutcome::Unchanged {
                revision: self.revision,
                document: self.confirmed.document.clone(),
            }),
        }
    }

    /// 开始一次手势。同一次拖动内的多次预览共用这个令牌与基线。
    ///
    /// # Errors
    ///
    /// 冻结中返回 [`LedgerError::Frozen`]。
    pub fn begin_gesture(&mut self) -> Result<GestureToken, LedgerError> {
        if self.frozen_by != 0 {
            return Err(LedgerError::Frozen);
        }
        if self.pending.is_some() || self.gesture.as_ref().is_some_and(|g| g.intent.is_some()) {
            return Err(LedgerError::GestureOwned);
        }
        self.next_gesture += 1;
        let token = GestureToken {
            session: self.session_generation,
            gesture: self.next_gesture,
        };
        self.gesture = Some(ActiveGesture {
            token,
            intent: None,
            context: self.edit_context,
            draft: self.confirmed.document.clone(),
            generation: 0,
            last_seq: 0,
            accepted: Vec::new(),
        });
        Ok(token)
    }

    /// 登记一个显式意图（前端在发出任何异步请求前分配的单调编号）。
    /// 注册阶段**不动草稿**：第一批合法且有效的变化到来时才建。
    ///
    /// # Errors
    ///
    /// 冻结、意图已结算、或已有其它手势／意图持有编辑权。
    pub fn begin_intent(&mut self, intent: u64) -> Result<GestureToken, LedgerError> {
        if self.frozen_by != 0 {
            return Err(LedgerError::Frozen);
        }
        if intent <= self.settled_high {
            return Err(LedgerError::StaleGesture);
        }
        if self.gesture.is_some() || self.pending.is_some() {
            return Err(LedgerError::GestureOwned);
        }
        self.next_gesture += 1;
        let token = GestureToken {
            session: self.session_generation,
            gesture: self.next_gesture,
        };
        self.pending = Some(PendingGesture {
            intent,
            token,
            context: self.edit_context,
            last_seq: 0,
        });
        Ok(token)
    }

    /// 显式意图的批量补丁：整批先校验再落地，序号必须严格递增。
    ///
    /// 第一批非法会作废该意图且不留草稿；手势中途的非法批保持上一候选，
    /// 不推进补丁序号。
    ///
    /// # Errors
    ///
    /// 会话／令牌／意图／序号不符、冻结或文档非法。
    pub fn apply_intent(
        &mut self,
        token: GestureToken,
        intent: u64,
        seq: u64,
        patches: &[EditPatch],
    ) -> Result<EditDocument, LedgerError> {
        if self.frozen_by != 0 {
            return Err(LedgerError::Frozen);
        }
        if token.session != self.session_generation {
            return Err(LedgerError::StaleSession);
        }
        if let Some(active) = self.gesture.as_ref() {
            if active.intent != Some(intent)
                || active.token != token
                || active.context != self.edit_context
            {
                return Err(LedgerError::StaleGesture);
            }
            if seq != active.last_seq + 1 {
                return Err(LedgerError::StaleGesture);
            }
            let normalized = self.apply_batch(active.draft.clone(), patches)?;
            let content_key = normalized.content_key();
            let same = active.draft.content_key().eq(&content_key);
            let active = self.gesture.as_mut().ok_or(LedgerError::NoGesture)?;
            active.last_seq = seq;
            // V4-05：已接纳的补丁快照留作手势候选的冻结身份核对。
            active.accepted.push((seq, content_key));
            if !same {
                active.draft = normalized.clone();
                active.generation += 1;
                self.render_generation += 1;
            }
            return Ok(normalized);
        }
        let Some(pending) = self.pending.as_ref() else {
            return Err(LedgerError::NoGesture);
        };
        if pending.intent != intent
            || pending.token != token
            || pending.context != self.edit_context
        {
            return Err(LedgerError::StaleGesture);
        }
        if seq != pending.last_seq + 1 {
            return Err(LedgerError::StaleGesture);
        }
        let normalized = match self.apply_batch(self.confirmed.document.clone(), patches) {
            Ok(doc) => doc,
            Err(error) => {
                // 首批非法：意图作废，不留草稿，也不接受迟到的确认
                self.pending = None;
                self.settled_high = self.settled_high.max(intent);
                return Err(error);
            }
        };
        if normalized.content_key() == self.confirmed.content_key
            && normalized == self.confirmed.document
        {
            if let Some(pending) = self.pending.as_mut() {
                pending.last_seq = seq;
            }
            return Ok(normalized);
        }
        let content_key = normalized.content_key();
        self.pending = None;
        self.gesture = Some(ActiveGesture {
            token,
            intent: Some(intent),
            context: self.edit_context,
            draft: normalized.clone(),
            generation: 1,
            last_seq: seq,
            accepted: vec![(seq, content_key)],
        });
        self.render_generation += 1;
        Ok(normalized)
    }

    /// 确认显式意图：只有内容真的变了才产生一个修订；重复结束返回受控回执。
    ///
    /// # Errors
    ///
    /// 冻结、会话不符、或意图从未登记（号大于已结算高点）。
    pub fn commit_intent(
        &mut self,
        token: GestureToken,
        intent: u64,
    ) -> Result<CommitOutcome, LedgerError> {
        if self.frozen_by != 0 {
            return Err(LedgerError::Frozen);
        }
        if token.session != self.session_generation {
            return Err(LedgerError::StaleSession);
        }
        if let Some(active) = self.gesture.as_ref() {
            if active.intent == Some(intent)
                && active.token == token
                && active.context == self.edit_context
            {
                let active = self.gesture.take().ok_or(LedgerError::NoGesture)?;
                self.settled_high = self.settled_high.max(intent);
                return Ok(self.commit_active(active));
            }
            return Err(LedgerError::StaleGesture);
        }
        if let Some(pending) = self.pending
            && pending.intent == intent
            && pending.token == token
        {
            if pending.context != self.edit_context {
                // 上下文已失效（切图／切工具／切选区等）：登记已结算并给受控回执，
                // 迟到的确认不得复活草稿，也不能让下一手势的登记被堵住。
                self.pending = None;
                self.settled_high = self.settled_high.max(intent);
                return Ok(CommitOutcome::Unchanged {
                    revision: self.revision,
                    document: self.confirmed.document.clone(),
                });
            }
            self.pending = None;
            self.settled_high = self.settled_high.max(intent);
            return Ok(CommitOutcome::Unchanged {
                revision: self.revision,
                document: self.confirmed.document.clone(),
            });
        }
        if intent <= self.settled_high {
            // 重复结束／已被取消：受控回执，不复活草稿
            return Ok(CommitOutcome::Unchanged {
                revision: self.revision,
                document: self.confirmed.document.clone(),
            });
        }
        Err(LedgerError::StaleGesture)
    }

    /// V4-05：活跃显式手势的冻结快照（意图、最后已接纳补丁序号、草稿内容摘要）。
    /// 供预览候选在入场时冻结身份；确认/取消后自然失效。
    #[must_use]
    pub fn active_gesture_snapshot(&self) -> Option<(u64, u64, String)> {
        let active = self.gesture.as_ref()?;
        let intent = active.intent?;
        Some((intent, active.last_seq, active.draft.content_key()))
    }

    /// V4-05：活跃显式手势是否仍持有该已接纳补丁状态（意图、序号与内容均一致）。
    /// 确认、取消、切换后活跃手势被清掉，旧候选一律不再成立。
    #[must_use]
    pub fn gesture_accepts(&self, intent: u64, patch_seq: u64, content_key: &str) -> bool {
        self.gesture.as_ref().is_some_and(|active| {
            active.intent == Some(intent)
                && active
                    .accepted
                    .iter()
                    .any(|(seq, key)| *seq == patch_seq && key == content_key)
        })
    }

    /// 当前持有该意图的手势令牌（活跃手势或登记中的意图）；已结算或墓碑时返回 None。
    #[must_use]
    pub fn intent_token_of(&self, intent: u64) -> Option<GestureToken> {
        if let Some(active) = self.gesture.as_ref()
            && active.intent == Some(intent)
        {
            return Some(active.token);
        }
        self.pending
            .as_ref()
            .filter(|pending| pending.intent == intent)
            .map(|pending| pending.token)
    }

    /// 取消显式意图；允许先于 begin 抵达（登记为已结算，迟到 begin 被拒）。
    ///
    /// # Errors
    ///
    /// 不报错：取消总是收敛到当前确认文档。
    pub fn cancel_intent(&mut self, intent: u64) -> EditDocument {
        if let Some(active) = self.gesture.as_ref()
            && active.intent == Some(intent)
        {
            self.gesture = None;
            self.settled_high = self.settled_high.max(intent);
            self.render_generation += 1;
            return self.confirmed.document.clone();
        }
        if self.pending.is_some_and(|pending| pending.intent == intent) {
            self.pending = None;
            self.settled_high = self.settled_high.max(intent);
            return self.confirmed.document.clone();
        }
        if intent > self.settled_high {
            // 取消先于 begin：登记墓碑，迟到的 begin 不得复活
            self.settled_high = intent;
        }
        self.confirmed.document.clone()
    }

    /// 批量应用补丁到草稿：**整批校验通过才一次落地**，中途失败不留半个字段。
    ///
    /// # Errors
    ///
    /// 令牌过期、作用域不符、文档非法。
    pub fn apply(
        &mut self,
        token: GestureToken,
        patches: &[EditPatch],
    ) -> Result<EditDocument, LedgerError> {
        self.check_token(token)?;
        if self.gesture.as_ref().is_some_and(|g| g.intent.is_some()) {
            return Err(LedgerError::GestureOwned);
        }
        let normalized = self.apply_batch(
            self.gesture
                .as_ref()
                .ok_or(LedgerError::NoGesture)?
                .draft
                .clone(),
            patches,
        )?;
        // 整批校验通过才落地：中途失败时草稿保持原样，不会留下半个字段。
        // 与当前草稿同值（含 ±0、重复同值、空批）不推进草稿代次或渲染代次。
        let same_as_draft = self.gesture.as_ref().is_some_and(|a| {
            a.draft.content_key() == normalized.content_key() && a.draft == normalized
        });
        if !same_as_draft {
            if let Some(active) = self.gesture.as_mut() {
                active.draft = normalized.clone();
                active.generation += 1;
            }
            self.render_generation += 1;
        }
        Ok(normalized)
    }

    /// 确认一次手势：内容变了才产生新修订。
    ///
    /// # Errors
    ///
    /// 令牌过期或冻结。
    pub fn commit(&mut self, token: GestureToken) -> Result<CommitOutcome, LedgerError> {
        if self.frozen_by != 0 {
            return Err(LedgerError::Frozen);
        }
        self.check_token(token)?;
        if self.gesture.as_ref().is_some_and(|g| g.intent.is_some()) {
            return Err(LedgerError::GestureOwned);
        }
        let active = self.gesture.take().ok_or(LedgerError::NoGesture)?;
        Ok(self.commit_active(active))
    }

    fn commit_active(&mut self, mut active: ActiveGesture) -> CommitOutcome {
        // V3-25：空间关系变更确认时，在同一修订步内停用失配的生成补片/扩展。
        if self.disable_placement_conflicts(&mut active.draft) {
            active.draft.schema = active.draft.effective_schema();
        }
        let draft = active.draft.normalized(self.extent);
        let key = draft.content_key();
        if key == self.confirmed.content_key && draft == self.confirmed.document {
            // 同值提交：修订号不动、历史不增、存档不写。
            return CommitOutcome::Unchanged {
                revision: self.revision,
                document: self.confirmed.document.clone(),
            };
        }
        self.push_undo(RevisionRecord {
            revision: self.confirmed.revision,
            content_key: self.confirmed.content_key.clone(),
            document: self.confirmed.document.clone(),
            step_id: self.confirmed.step_id.clone(),
            versions: self.confirmed.versions.clone(),
        });
        self.redo.clear();
        self.revision += 1;
        self.render_generation += 1;
        let step_id = self.next_step_id();
        // V3-04/2.2：版本组随文档一起切换——带 RAW 段的文档派生 engine 0.15.0，
        // 与 schema v14 配对；否则历史步骤记着旧 engine，重开读档会被拒。
        // for_document 从当前版本组派生，只改 engine，保留输入配置等其它字段。
        let versions = self.versions.for_document(&draft);
        self.confirmed = RevisionRecord {
            revision: self.revision,
            content_key: key,
            document: draft.clone(),
            step_id,
            versions: versions.clone(),
        };
        self.versions = versions;
        CommitOutcome::Committed {
            revision: self.revision,
            document: draft,
            changed: true,
        }
    }

    /// 在确认文档里停用空间依据失配的生成项；返回是否有变化。
    fn disable_placement_conflicts(&self, document: &mut EditDocument) -> bool {
        if self.placement_source_hex.is_empty() {
            return false;
        }
        let Some(segment) = document.generative.as_mut() else {
            return false;
        };
        let source = lumicraft_core::Extent::new(self.extent.0, self.extent.1);
        let geometry = if document.crop.is_some() {
            lumicraft_core::FrameGeometry::new_extras(
                source,
                document.framing,
                document.crop,
                document.frame_extras.clone(),
            )
        } else {
            lumicraft_core::FrameGeometry::grid_of_extras(
                source,
                document.framing,
                document.frame_extras.clone(),
            )
        };
        let Ok(geometry) = geometry else {
            return false;
        };
        let output = geometry.output();
        let mapping_key = lumicraft_core::placement_mapping_key(
            document.framing,
            document.crop,
            document.frame_extras.as_ref(),
        );
        let layer_key = lumicraft_core::placement_layer_key(document.layer_composition.as_ref());
        let matches = |basis: &lumicraft_core::PlacementBasis| {
            basis.matches(
                &self.placement_source_hex,
                output.width,
                output.height,
                &mapping_key,
                &layer_key,
            )
        };
        let mut changed = false;
        for patch in &mut segment.patches {
            if patch.enabled && !matches(&patch.basis) {
                patch.enabled = false;
                changed = true;
            }
        }
        if let Some(expansion) = segment.expansion.as_mut()
            && expansion.enabled
            && !matches(&expansion.basis)
        {
            expansion.enabled = false;
            changed = true;
        }
        changed
    }

    /// C14：把已经由档库事务落定的确切文档作为新确认头发布。
    /// 只由人物确认的提交仲裁调用；调用方必须先完成条件写，失败不得走这里。
    ///
    /// # Errors
    ///
    /// 冻结中或当前修订与预期不一致时不改账本。
    pub fn publish_exact(
        &mut self,
        document: EditDocument,
        revision: u64,
        expected_revision: u64,
    ) -> Result<(), LedgerError> {
        if self.frozen_by != 0
            || self.revision != expected_revision
            || revision != expected_revision + 1
        {
            return Err(LedgerError::Frozen);
        }
        let key = document.content_key();
        if key == self.confirmed.content_key {
            return Err(LedgerError::NoGesture);
        }
        self.push_undo(self.confirmed.clone());
        self.redo.clear();
        self.revision = revision;
        self.render_generation += 1;
        let step_id = self.next_step_id();
        self.confirmed = RevisionRecord {
            revision,
            content_key: key,
            document,
            step_id,
            versions: self.versions.clone(),
        };
        Ok(())
    }

    /// C29/R10：只持久化追溯定位（如私有图层 locator）的强制新修订。
    /// locator 不进成像身份，普通 `commit_current` 会判同值而不写档；这里保留原
    /// `content_key`（成像身份不变）、不推进渲染代次，但递增修订并落历史，使条件写
    /// 能把新定位持久化。只用于"同身份换定位"，不携带任何成像参数变化。
    ///
    /// # Errors
    ///
    /// 冻结中或仍有在途手势时拒绝。
    pub fn publish_relocation(
        &mut self,
        document: EditDocument,
        expected_revision: u64,
    ) -> Result<u64, LedgerError> {
        if self.frozen_by != 0
            || self.pending.is_some()
            || self.gesture.as_ref().is_some_and(|g| g.intent.is_some())
            || self.revision != expected_revision
        {
            return Err(LedgerError::Frozen);
        }
        let key = self.confirmed.content_key.clone();
        self.push_undo(self.confirmed.clone());
        self.redo.clear();
        let revision = self.revision + 1;
        self.revision = revision;
        let step_id = self.next_step_id();
        self.confirmed = RevisionRecord {
            revision,
            content_key: key,
            document,
            step_id,
            versions: self.versions.clone(),
        };
        Ok(revision)
    }

    /// 取消草稿：令牌立刻失效，之后的迟到确认必须被拒（Esc／pointercancel）。
    ///
    /// # Errors
    ///
    /// 令牌过期。
    pub fn cancel(&mut self, token: GestureToken) -> Result<EditDocument, LedgerError> {
        self.check_token(token)?;
        if self.gesture.as_ref().is_some_and(|g| g.intent.is_some()) {
            return Err(LedgerError::GestureOwned);
        }
        self.gesture = None;
        // 取消也要推进渲染代次：草稿期间发出的帧无权留在画布上
        self.render_generation += 1;
        Ok(self.confirmed.document.clone())
    }

    /// 撤销：恢复上一份完整文档，并作为**新修订**发布。
    ///
    /// # Errors
    ///
    /// 冻结中（「前」对比或离页）返回 [`LedgerError::Frozen`] 且**不动历史**；
    /// 否则历史为空时报 [`LedgerError::HistoryEmpty`]。
    pub fn undo(&mut self) -> Result<RevisionRecord, LedgerError> {
        if self.frozen_by != 0 {
            return Err(LedgerError::Frozen);
        }
        let Some(target) = self.undo.pop() else {
            return Err(LedgerError::HistoryEmpty);
        };
        self.redo.push(RevisionRecord {
            revision: self.confirmed.revision,
            content_key: self.confirmed.content_key.clone(),
            document: self.confirmed.document.clone(),
            step_id: self.confirmed.step_id.clone(),
            versions: self.confirmed.versions.clone(),
        });
        Ok(self.publish_restored(&target))
    }

    /// 重做。
    ///
    /// # Errors
    ///
    /// 冻结中返回 [`LedgerError::Frozen`] 且**不动历史**；否则无内容可重做。
    pub fn redo(&mut self) -> Result<RevisionRecord, LedgerError> {
        if self.frozen_by != 0 {
            return Err(LedgerError::Frozen);
        }
        let Some(target) = self.redo.pop() else {
            return Err(LedgerError::HistoryEmpty);
        };
        self.undo.push(RevisionRecord {
            revision: self.confirmed.revision,
            content_key: self.confirmed.content_key.clone(),
            document: self.confirmed.document.clone(),
            step_id: self.confirmed.step_id.clone(),
            versions: self.confirmed.versions.clone(),
        });
        Ok(self.publish_restored(&target))
    }

    /// V3-02：回到指定历史步骤（含命名保存点）。目标作为一次新的调整：内容变了才
    /// 入撤销栈，撤销一次回到恢复前；与当前内容相同则不添步。目标必须属于本版本，
    /// 由调用方在存档层核对后传入。
    ///
    /// # Errors
    ///
    /// 冻结中或仍有在途手势时拒绝。
    pub fn goto_step(
        &mut self,
        document: EditDocument,
        step_id: &str,
    ) -> Result<RevisionRecord, LedgerError> {
        if self.frozen_by != 0
            || self.pending.is_some()
            || self.gesture.as_ref().is_some_and(|g| g.intent.is_some())
        {
            return Err(LedgerError::Frozen);
        }
        let target = document.normalized(self.extent);
        if target.content_key() == self.confirmed.content_key && target == self.confirmed.document {
            // 内容未变：不添步，但把位置对齐到目标步骤，方便后续保存点定位。
            self.confirmed.step_id = step_id.to_string();
            return Ok(self.confirmed.clone());
        }
        self.push_undo(self.confirmed.clone());
        self.redo.clear();
        self.revision += 1;
        self.render_generation += 1;
        self.confirmed = RevisionRecord {
            revision: self.revision,
            content_key: target.content_key(),
            document: target,
            step_id: step_id.to_string(),
            versions: self.versions.clone(),
        };
        Ok(self.confirmed.clone())
    }

    fn publish_restored(&mut self, target: &RevisionRecord) -> RevisionRecord {
        // 撤销／重做不改写历史里的旧修订号：当前修订继续单调递增，
        // 否则存档的"严格更新才写"与在途任务的归属都会失去参照。
        // 步骤 ID 复用目标步的：撤销到 B 就是回到 B 这一步，不是新步。
        self.revision += 1;
        let restored = RevisionRecord {
            revision: self.revision,
            content_key: target.content_key.clone(),
            document: target.document.clone(),
            step_id: target.step_id.clone(),
            versions: target.versions.clone(),
        };
        self.confirmed = restored.clone();
        // 回到旧步后，当前版本组也回到那一步的，避免后续编辑继承新解释
        self.versions = target.versions.clone();
        self.render_generation += 1;
        // 恢复动作之后不允许再接着确认一个旧草稿
        self.gesture = None;
        restored
    }

    /// 冻结一个成因：取消活跃草稿并拒绝新提交，把会话钉在最新确认修订上。
    pub fn freeze(&mut self, reason: FreezeReason) -> EditDocument {
        self.gesture = None;
        self.frozen_by |= reason.bit();
        self.render_generation += 1;
        self.confirmed.document.clone()
    }

    /// 解除一个成因。另一成因仍在时会话依旧不可编辑（设计 §2）。
    pub fn unfreeze(&mut self, reason: FreezeReason) {
        self.frozen_by &= !reason.bit();
    }

    /// 换图／退出之后账本就作废：调用方用新会话的代次重建。
    #[must_use]
    pub const fn next_session_generation(&self) -> u64 {
        self.session_generation + 1
    }

    fn push_undo(&mut self, record: RevisionRecord) {
        self.undo.push(record);
        if self.undo.len() > MAX_UNDO_HISTORY {
            self.undo.remove(0);
        }
    }

    fn check_token(&self, token: GestureToken) -> Result<(), LedgerError> {
        if token.session != self.session_generation {
            return Err(LedgerError::StaleSession);
        }
        match &self.gesture {
            Some(active) if active.token == token && active.context == self.edit_context => Ok(()),
            Some(_) => Err(LedgerError::StaleGesture),
            None => Err(LedgerError::NoGesture),
        }
    }

    /// 当前编辑上下文。前端只用于展示；失效判定在服务侧同锁完成。
    #[must_use]
    pub const fn edit_context(&self) -> u64 {
        self.edit_context
    }

    /// 推进编辑上下文：取消未确认草稿与登记中的意图，返回新上下文号。
    ///
    /// 切图、切工具／选区、取景或构图变化、Esc、捕获丢失与切「前」都走这里。
    /// 已在失效前确认的修订不回滚；失效之后到达的 apply／commit 一律拒绝。
    pub fn invalidate_context(&mut self) -> u64 {
        self.edit_context += 1;
        // 被作废的意图登记为已结算：迟到的确认得到受控回执，迟到的 begin 一律拒绝
        if let Some(pending) = self.pending.take() {
            self.settled_high = self.settled_high.max(pending.intent);
        }
        if let Some(active) = self.gesture.take()
            && let Some(intent) = active.intent
        {
            self.settled_high = self.settled_high.max(intent);
        }
        self.render_generation += 1;
        self.edit_context
    }
}

/// 补丁应用：返回**新草稿**，原值不变（校验失败时不会留下半个字段）。
///
/// 定义在服务层而不是给 core 的类型加方法：`EditPatch` 是会话概念，文档 schema
/// 本身不认识"补丁"，两者分开才不会让存档格式跟着交互手势一起漂。
///
/// # Errors
///
/// 见 [`LedgerError`]。
impl EditLedger {
    /// 整批先校验再归一化；中途失败不留半个字段。
    fn apply_batch(
        &self,
        base: EditDocument,
        patches: &[EditPatch],
    ) -> Result<EditDocument, LedgerError> {
        let mut candidate = base;
        for patch in patches {
            candidate = apply_patch(&candidate, patch, self.source_kind, self.extent)?;
        }
        let mut normalized = candidate.normalized(self.extent);
        // 人物/LUT 槽随补丁增删时，schema 必须跟实际内容走；否则编辑确认后
        // 再做普通局部调整会被旧版本标签挡住，无法修边或停用。
        normalized.schema = normalized.effective_schema();
        normalized.validate(self.extent, self.source_kind)?;
        Ok(normalized)
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "补丁分支各自独立，拆成多个函数反而要来回传同一份文档"
)]
fn apply_patch(
    doc: &EditDocument,
    patch: &EditPatch,
    source: SourceKind,
    extent: (u32, u32),
) -> Result<EditDocument, LedgerError> {
    let mut next = doc.clone();
    match patch {
        EditPatch::Global { key, value } => {
            if !ParamScope::Global.accepts(key) {
                return Err(LedgerError::ScopeMismatch {
                    key: key.clone(),
                    scope: ParamScope::Global.as_str(),
                });
            }
            let spec = spec_for_str(key).ok_or(DocumentError::UnknownGlobalKey(key.clone()))?;
            next.global
                .insert(&spec.key, value.clone(), source)
                .map_err(|e| LedgerError::Document(e.into()))?;
        }
        EditPatch::Crop(crop) => {
            // 只查形状：裁框属于构图网格 G，非零细转时 G 的尺寸由几何层给出，
            // 整批结束后的 `EditDocument::validate` 会按同一份构图复核边界。
            if let Some(crop) = crop {
                crop.validate_shape().map_err(LedgerError::Document)?;
            }
            next.crop = *crop;
        }
        EditPatch::LocalRegion(region) => {
            region
                .validate(extent, source)
                .map_err(LedgerError::Document)?;
            if let Some(index) = next.local_regions.iter().position(|r| r.id == region.id) {
                next.local_regions[index] = region.clone();
            } else {
                if next.local_regions.len() >= MAX_LOCAL_REGIONS {
                    return Err(LedgerError::Document(DocumentError::LocalRegionCount));
                }
                next.local_regions.push(region.clone());
            }
        }
        EditPatch::LocalParam { id, key, value } => {
            if !LOCAL_PARAM_KEYS.contains(&key.as_str()) {
                return Err(LedgerError::Document(DocumentError::LocalParamKey(
                    key.clone(),
                )));
            }
            let spec = spec_for_str(key)
                .ok_or_else(|| LedgerError::Document(DocumentError::LocalParamKey(key.clone())))?;
            spec.validate(value, source)
                .map_err(|_| LedgerError::Document(DocumentError::LocalParam))?;
            let region = next
                .local_regions
                .iter_mut()
                .find(|region| region.id == *id)
                .ok_or(LedgerError::Document(DocumentError::LocalRegionMissing))?;
            region
                .params
                .insert(&spec.key, value.clone(), source)
                .map_err(|e| LedgerError::Document(e.into()))?;
        }
        EditPatch::LocalEnabled { id, enabled } => {
            let region = next
                .local_regions
                .iter_mut()
                .find(|region| region.id == *id)
                .ok_or(LedgerError::Document(DocumentError::LocalRegionMissing))?;
            region.enabled = *enabled;
        }
        EditPatch::LocalRemove { id } => {
            let before = next.local_regions.len();
            next.local_regions.retain(|region| region.id != *id);
            if next.local_regions.len() == before {
                return Err(LedgerError::Document(DocumentError::LocalRegionMissing));
            }
        }
        EditPatch::RepairSpot(spot) => {
            // 几何先校验：越界、非有限、半径非法都不落半个字段。
            spot.validate(extent).map_err(LedgerError::Document)?;
            if let Some(index) = next.repair_spots.iter().position(|s| s.id == spot.id) {
                // 替换不改变顺序：修补点的次序就是它的编辑历史。
                next.repair_spots[index] = *spot;
            } else {
                if next.repair_spots.len() >= MAX_REPAIR_SPOTS {
                    return Err(LedgerError::Document(DocumentError::RepairSpotCount));
                }
                next.repair_spots.push(*spot);
            }
        }
        EditPatch::RepairRemove { id } => {
            let before = next.repair_spots.len();
            next.repair_spots.retain(|spot| spot.id != *id);
            if next.repair_spots.len() == before {
                return Err(LedgerError::Document(DocumentError::RepairSpotMissing));
            }
        }
        EditPatch::Framing(framing) => {
            // 补丁是请求不是存档：等价四分之一转（例如 4 次）先归一成 0…3 再校验。
            let framing = framing.normalized();
            framing.validate().map_err(LedgerError::Document)?;
            next.framing = framing;
        }
        EditPatch::FrameExtras(extras) => {
            // 段字段先严格校验（版本/范围）；分母与裁框由整批 validate 复核。
            // 中性段归一为缺段，避免制造无意义的修订。
            let normalized = extras
                .as_ref()
                .filter(|extras| !extras.is_neutral())
                .cloned();
            if let Some(extras) = &normalized {
                extras
                    .validate()
                    .map_err(|_| LedgerError::Document(DocumentError::FrameExtras))?;
            }
            next.frame_extras = normalized;
            next.schema = next.effective_schema();
        }
        EditPatch::Curve { channel, curve } => {
            if let Some(curve) = curve {
                curve.validate().map_err(LedgerError::Document)?;
            }
            next.curves.set(*channel, curve.clone());
            // V4-08/3.5：平滑曲线派生 schema v28；清除后按其余段回退。
            next.schema = next.effective_schema();
        }
        EditPatch::ColorBand { band, adjust } => {
            adjust.validate().map_err(LedgerError::Document)?;
            next.color_mix.set(*band, *adjust);
        }
        EditPatch::ColorMix(mix) => {
            mix.validate().map_err(LedgerError::Document)?;
            next.color_mix = *mix;
        }
        EditPatch::LocalLut(slot) => {
            if let Some(slot) = slot {
                slot.validate()
                    .map_err(|error| LedgerError::Document(DocumentError::LocalLut(error)))?;
            }
            next = next.with_local_lut(slot.clone());
        }
        EditPatch::LutStack(stack) => {
            if let Some(stack) = stack {
                stack
                    .validate()
                    .map_err(|error| LedgerError::Document(DocumentError::LocalLut(error)))?;
            }
            next = next.with_lut_stack(stack.clone());
        }
        EditPatch::Skin(slot) => {
            if let Some(slot) = slot {
                slot.params
                    .validate()
                    .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
                if slot.object_id.is_empty()
                    || slot.person_object_id.is_empty()
                    || slot.spots.len() > lumicraft_core::SKIN_MAX_SPOTS
                {
                    return Err(LedgerError::Document(DocumentError::Malformed));
                }
                for spot in &slot.spots {
                    spot.validate(extent)
                        .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
                }
            }
            next = next.with_skin(slot.clone());
        }
        EditPatch::Warp(slot) => {
            next = next.with_warp(slot.clone());
        }
        EditPatch::Makeup(slot) => {
            if let Some(slot) = slot {
                slot.params
                    .validate()
                    .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
                if slot.object_id.is_empty()
                    || slot.person_range_id.is_empty()
                    || slot.interpretation == 0
                {
                    return Err(LedgerError::Document(DocumentError::Malformed));
                }
            }
            next = next.with_makeup(slot.clone());
        }
        EditPatch::Composition(stack) => {
            next = next.with_composition(stack.clone());
        }
        EditPatch::LayerComposition(tree) => {
            next = next.with_layer_composition(tree.clone());
        }
        EditPatch::Generative(segment) => {
            next = next.with_generative(segment.clone());
        }
        EditPatch::Film(parts) => {
            // 构造完整段后先严格校验再归一；坏项即使全关也不落地。
            let base = doc
                .film_style
                .unwrap_or_else(lumicraft_core::FilmStyle::initial);
            let style = parts.merge(base);
            style
                .validate()
                .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
            next = next.with_film_style(Some(style));
        }
        EditPatch::Hdr(parts) => {
            // V3-19：HDR 段承载冻结的输入解释，只能从已确认段继承，绝不由前端回填。
            // 非 HDR 源没有段可继承，明确拒绝；合并后越过 EV 范围也不落地。
            let base = doc.hdr.as_ref().ok_or(DocumentError::Hdr(
                lumicraft_core::HdrError::DependencyMissing,
            ))?;
            let segment = parts.clone().merge(base);
            segment
                .validate()
                .map_err(DocumentError::Hdr)
                .map_err(LedgerError::Document)?;
            next = next.with_hdr(Some(segment));
        }
        EditPatch::CreativeStyle(segment) => {
            // V3-20：先严格校验再归一；坏段（未知版本/非法顺序/越界）即使全关也不落地。
            if let Some(segment) = segment.as_ref() {
                segment
                    .validate()
                    .map_err(|e| LedgerError::Document(DocumentError::CreativeStyle(e)))?;
            }
            next = next.with_creative_style(segment.as_deref().cloned());
        }
        EditPatch::LensBlur(slot) => {
            // 严格校验在归一之前；坏段即使全关也不落地。
            if let Some(slot) = slot.as_ref() {
                slot.validate()
                    .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
            }
            next = next.with_lens_blur(slot.clone());
        }
        EditPatch::PhotoBlur(segment) => {
            // V3-21：先严格校验再归一；坏段（未知版本/越界坐标/非法笔迹）不落地。
            if let Some(segment) = segment.as_ref() {
                segment
                    .validate()
                    .map_err(|e| LedgerError::Document(DocumentError::PhotoBlur(e)))?;
                // 自动景深与生效旧镜头虚化互斥：采用新景深时移除旧槽。
                // V4-15：修正解释下，明确采用有效的新版自动或手工景深（手工带实际内容且
                // 本次改动涉及景深项）才替换旧槽；仅确认拖影/空手工范围时保留旧虚化待采用。
                let lens_effective = next
                    .lens_blur
                    .as_ref()
                    .is_some_and(lumicraft_core::LensBlurSlot::is_effective);
                let adopt_auto = segment.needs_depth();
                let adopt_manual = segment.is_corrected()
                    && segment.adopts_new_depth()
                    && next
                        .photo_blur
                        .as_ref()
                        .and_then(|prev| prev.depth.as_ref())
                        .map(lumicraft_core::DepthOfFieldItem::canonical)
                        != segment
                            .depth
                            .as_ref()
                            .map(lumicraft_core::DepthOfFieldItem::canonical);
                if lens_effective && (adopt_auto || adopt_manual) {
                    next = next.with_lens_blur(None);
                }
            }
            next = next.with_photo_blur(segment.as_deref().cloned());
        }
        EditPatch::InputProfile(profile) => {
            next = next.with_input_profile(*profile);
        }
        EditPatch::RawDevelop(segment) => {
            // 严格校验在归一之前；坏段（未知版本/空解码器/越界强度）即使改动很小也不落地。
            if let Some(segment) = segment.as_ref() {
                segment
                    .validate()
                    .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
            }
            next = next.with_raw_develop(segment.clone());
        }
        EditPatch::LightColor(segment) => {
            // 严格校验在归一之前；坏段（未知版本/越界色相/非法明度曲线）不落地。
            if let Some(segment) = segment.as_ref() {
                segment
                    .validate()
                    .map_err(|_| LedgerError::Document(DocumentError::Malformed))?;
            }
            next = next.with_light_color(segment.clone());
        }
        EditPatch::ManualMasks(segment) => {
            // V3-11：严格校验在归一之前；坏段（未知版本/重复 ID/几何越界/参数越界）不落地。
            if let Some(segment) = segment.as_ref() {
                segment
                    .validate(extent, source)
                    .map_err(|_| LedgerError::Document(DocumentError::ManualMask))?;
            }
            next = next.with_manual_masks(segment.clone());
        }
        EditPatch::SampledRepairs(segment) => {
            // V3-12：严格校验在归一之前；坏段（未知版本/重复 ID/形状不匹配/越界）不落地。
            // 兼容项在 setter 里按原顺序收进段首，旧数组随即清空。
            if let Some(segment) = segment.as_ref() {
                segment.validate().map_err(LedgerError::Document)?;
            }
            next = next.with_sampled_repairs(segment.clone());
        }
        EditPatch::Portrait(segment) => {
            // V3-15：严格校验在归一之前；坏段（未知版本/重复 ID/空人物/越界参数）不落地。
            if let Some(segment) = segment.as_ref() {
                segment
                    .validate()
                    .map_err(|_| LedgerError::Document(DocumentError::Portrait))?;
            }
            next = next.with_portrait(segment.clone());
        }
        EditPatch::Liquify { index, stroke } => {
            let mut slot = doc
                .warp
                .clone()
                .unwrap_or_else(|| lumicraft_core::WarpSlot::manual(Vec::new()));
            if *index > slot.strokes.len() || slot.strokes.len().saturating_sub(*index) > 1 {
                return Err(LedgerError::StaleGesture);
            }
            slot.strokes.truncate(*index);
            if let Some(stroke) = crate::warp::prepare_manual_stroke(stroke, &slot, extent)? {
                slot.strokes.push(stroke);
            }
            if doc.warp.is_some() || !slot.strokes.is_empty() {
                next = next.with_warp(Some(slot));
            }
        }
        EditPatch::Refine(segment) => {
            // V3-17：严格校验在归一之前；坏段不落地，位移场可逆性由段自身校验。
            if let Some(segment) = segment.as_ref() {
                segment
                    .validate()
                    .map_err(|_| LedgerError::Document(DocumentError::Refine))?;
                segment
                    .compile()
                    .map_err(|_| LedgerError::Document(DocumentError::Refine))?;
            }
            next = next.with_refine(segment.clone());
        }
    }
    Ok(next)
}

impl From<DocumentError> for LedgerError {
    fn from(value: DocumentError) -> Self {
        Self::Document(value)
    }
}

#[cfg(test)]
mod tests;

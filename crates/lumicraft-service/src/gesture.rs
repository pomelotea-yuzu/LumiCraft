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
    LOCAL_PARAM_KEYS, LocalRegion, MAX_LOCAL_REGIONS, MAX_REPAIR_SPOTS, ParamScope, ParamValue,
    RegionId, RepairSpot, RepairSpotId, SourceKind, ToneCurve, spec_for_str,
};

/// 撤销历史上限：超过就丢最旧的一条（设计 §1）。
pub const MAX_UNDO_HISTORY: usize = 100;

/// 活跃手势：令牌、从确认状态复制来的草稿、草稿代次。
///
/// 不另存"基线内容身份"：同一时刻只有一个活跃手势，确认时与当前确认内容比较即可，
/// 多存一份反而可能出现两份互相矛盾的判定依据。
/// 一次手势的凭据。`session` 绑会话代次，`gesture` 绑本会话内的手势编号。
///
/// 两个号都会前进，所以"旧会话的手势"与"同会话上一次已取消的手势"都无法通过核对。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    /// 单条点曲线；`None` 重置该通道（单位线归一后与 `None` 同义）。
    Curve {
        channel: CurveChannel,
        curve: Option<ToneCurve>,
    },
    /// 单个色域的三轴值；三轴归零即重置该色域。
    ColorBand { band: HueBand, adjust: BandAdjust },
    /// 整组颜色混合一次替换；[`ColorMix::default()`] 即"重置整组"。
    ColorMix(ColorMix),
}

/// 一个不可变修订记录。存进历史后不再修改（历史里的旧值必须能原样回读）。
#[derive(Debug, Clone, PartialEq)]
pub struct RevisionRecord {
    pub revision: u64,
    pub document: EditDocument,
    /// 内容身份，用于"同值不产生新修订"的判定与存档对照。
    pub content_key: String,
}

impl RevisionRecord {
    #[must_use]
    pub fn new(document: EditDocument) -> Self {
        let content_key = document.content_key();
        Self {
            revision: 0,
            document,
            content_key,
        }
    }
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
    /// 禁编辑成因位图：见 [`FreezeReason`]。非零即不可编辑。
    frozen_by: u8,
    /// 编辑上下文：切图、切工具／选区、取景或构图变化时推进。
    /// 它**不是**渲染代次：手势自身推进的 `render_generation` 不参与失效判定。
    edit_context: u64,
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
        let confirmed = RevisionRecord {
            revision,
            content_key: document.content_key(),
            document,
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
            frozen_by: 0,
            edit_context: 0,
        }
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

    /// 当前是否有草稿（供 UI 显示与"导出只读确认状态"判定）。
    #[must_use]
    pub fn has_draft(&self) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|g| g.draft.content_key() != self.confirmed.content_key)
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
            let same = active.draft.content_key().eq(&normalized.content_key());
            let active = self.gesture.as_mut().ok_or(LedgerError::NoGesture)?;
            active.last_seq = seq;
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
        if normalized.content_key() == self.confirmed.content_key {
            if let Some(pending) = self.pending.as_mut() {
                pending.last_seq = seq;
            }
            return Ok(normalized);
        }
        self.pending = None;
        self.gesture = Some(ActiveGesture {
            token,
            intent: Some(intent),
            context: self.edit_context,
            draft: normalized.clone(),
            generation: 1,
            last_seq: seq,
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
        let same_as_draft = self
            .gesture
            .as_ref()
            .is_some_and(|a| a.draft.content_key() == normalized.content_key());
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

    fn commit_active(&mut self, active: ActiveGesture) -> CommitOutcome {
        let draft = active.draft.normalized(self.extent);
        let key = draft.content_key();
        if key == self.confirmed.content_key {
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
        });
        self.redo.clear();
        self.revision += 1;
        self.render_generation += 1;
        self.confirmed = RevisionRecord {
            revision: self.revision,
            content_key: key,
            document: draft.clone(),
        };
        CommitOutcome::Committed {
            revision: self.revision,
            document: draft,
            changed: true,
        }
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
        });
        Ok(self.publish_restored(&target))
    }

    fn publish_restored(&mut self, target: &RevisionRecord) -> RevisionRecord {
        // 撤销／重做不改写历史里的旧修订号：当前修订继续单调递增，
        // 否则存档的"严格更新才写"与在途任务的归属都会失去参照。
        self.revision += 1;
        let restored = RevisionRecord {
            revision: self.revision,
            content_key: target.content_key.clone(),
            document: target.document.clone(),
        };
        self.confirmed = restored.clone();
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
        let normalized = candidate.normalized(self.extent);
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
        EditPatch::Curve { channel, curve } => {
            if let Some(curve) = curve {
                curve.validate().map_err(LedgerError::Document)?;
            }
            next.curves.set(*channel, curve.clone());
        }
        EditPatch::ColorBand { band, adjust } => {
            adjust.validate().map_err(LedgerError::Document)?;
            next.color_mix.set(*band, *adjust);
        }
        EditPatch::ColorMix(mix) => {
            mix.validate().map_err(LedgerError::Document)?;
            next.color_mix = *mix;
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
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::{
        CommitOutcome, EditLedger, EditPatch, FreezeReason, GestureToken, LedgerError,
        MAX_UNDO_HISTORY,
    };
    use lumicraft_core::{
        BandAdjust, BrushStroke, ColorMix, CropRect, CurveChannel, DocumentError, Domain,
        EditDocument, Framing, GradientEnd, HueBand, LocalRegion, MAX_STROKE_POINTS, ParamKey,
        ParamSet, ParamValue, RegionGeometry, RepairSpot, SourceKind,
    };

    const EXTENT: (u32, u32) = (200, 100);

    fn ledger() -> EditLedger {
        EditLedger::new(EditDocument::baseline(), 0, SourceKind::Raw, EXTENT, 1)
    }

    fn ev(v: f32) -> EditPatch {
        EditPatch::Global {
            key: "exposure.ev".into(),
            value: ParamValue::F32(v),
        }
    }

    fn crop(x: u32, y: u32, w: u32, h: u32) -> EditPatch {
        EditPatch::Crop(Some(CropRect {
            x,
            y,
            width: w,
            height: h,
        }))
    }

    fn local(ev_local: f32) -> LocalRegion {
        LocalRegion::linear(
            1,
            GradientEnd { x: 0.0, y: 0.0 },
            GradientEnd { x: 100.0, y: 0.0 },
            ev_local,
        )
    }

    fn grad(ev_local: f32) -> EditPatch {
        EditPatch::LocalRegion(local(ev_local))
    }

    fn local_ev(doc: &EditDocument) -> f32 {
        doc.local_regions
            .first()
            .map_or(0.0, |region| region.param("exposure.ev"))
    }

    fn linear_region(id: u32, ev: f32) -> LocalRegion {
        LocalRegion::linear(
            id,
            GradientEnd { x: 0.0, y: 0.0 },
            GradientEnd { x: 100.0, y: 0.0 },
            ev,
        )
    }

    fn region_count(doc: &EditDocument) -> usize {
        doc.local_regions.len()
    }

    fn drag(ledger: &mut EditLedger, values: &[f32]) -> CommitOutcome {
        let token = ledger.begin_gesture().unwrap();
        for value in values {
            ledger.apply(token, &[ev(*value)]).unwrap();
        }
        ledger.commit(token).unwrap()
    }

    /// 一个合法的修补点（源坐标、像素中心口径）。
    fn spot(id: u32, x: f32, y: f32, radius: u32) -> RepairSpot {
        RepairSpot {
            id,
            center: GradientEnd { x, y },
            radius,
        }
    }

    fn draft_of(ledger: &EditLedger) -> EditDocument {
        ledger
            .draft()
            .cloned()
            .unwrap_or_else(EditDocument::baseline)
    }

    /// C08 T01/T08：修补点按 ID 新增、替换（不改顺序）与删除；整批原子失败。
    #[test]
    fn repair_spots_are_added_replaced_and_removed_by_id() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[EditPatch::RepairSpot(spot(1, 10.5, 20.5, 12))])
            .unwrap();
        l.apply(token, &[EditPatch::RepairSpot(spot(2, 40.5, 30.5, 8))])
            .unwrap();
        let draft = draft_of(&l);
        assert_eq!(draft.repair_spots.len(), 2);
        assert_eq!(draft.repair_spots[0].id, 1);
        assert_eq!(draft.repair_spots[1].id, 2);
        assert_eq!(draft.repair_spots[1].radius, 8);

        // 替换按 ID 定位，顺序不变
        l.apply(token, &[EditPatch::RepairSpot(spot(1, 11.5, 21.5, 20))])
            .unwrap();
        let draft = draft_of(&l);
        assert_eq!(draft.repair_spots.len(), 2);
        assert_eq!(draft.repair_spots[0].id, 1);
        assert_eq!(draft.repair_spots[0].radius, 20);
        assert_eq!(draft.repair_spots[0].center.x, 11.5);
        assert_eq!(draft.repair_spots[1].id, 2, "替换不得改顺序");

        // 删除后整表为空
        l.apply(token, &[EditPatch::RepairRemove { id: 1 }])
            .unwrap();
        l.apply(token, &[EditPatch::RepairRemove { id: 2 }])
            .unwrap();
        assert_eq!(draft_of(&l).repair_spots.len(), 0);
    }

    /// C08 T01：越界、非法半径与超限补丁整批失败，不留下部分写入。
    #[test]
    fn invalid_repair_spots_leave_no_partial_write() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[EditPatch::RepairSpot(spot(1, 10.5, 20.5, 12))])
            .unwrap();

        // 中心落在源图外
        assert_eq!(
            l.apply(token, &[EditPatch::RepairSpot(spot(2, 0.0, 20.5, 12))]),
            Err(LedgerError::Document(DocumentError::RepairOutOfBounds))
        );
        // 半径超范围
        assert_eq!(
            l.apply(token, &[EditPatch::RepairSpot(spot(2, 10.5, 20.5, 2))]),
            Err(LedgerError::Document(DocumentError::RepairRadius))
        );
        // 同批里一个非法点：整批不落
        assert!(
            l.apply(
                token,
                &[
                    EditPatch::RepairSpot(spot(3, 30.5, 30.5, 12)),
                    EditPatch::RepairSpot(spot(4, 999.0, 30.5, 12)),
                ],
            )
            .is_err()
        );
        let draft = draft_of(&l);
        assert_eq!(draft.repair_spots.len(), 1, "非法批次不得留下部分写入");
        assert_eq!(draft.repair_spots[0].id, 1);
    }

    /// C08 T01：删除不存在的点被拒，不动已有修补。
    #[test]
    fn removing_an_unknown_spot_is_refused() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[EditPatch::RepairSpot(spot(1, 10.5, 20.5, 12))])
            .unwrap();
        assert_eq!(
            l.apply(token, &[EditPatch::RepairRemove { id: 7 }]),
            Err(LedgerError::Document(DocumentError::RepairSpotMissing))
        );
        assert_eq!(draft_of(&l).repair_spots.len(), 1);
    }

    #[test]
    fn one_gesture_many_previews_yields_exactly_one_revision() {
        // W02 的第一条：连续拖动只产生一次撤销项
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        for value in [0.1, 0.4, 0.9, 1.2] {
            let preview = l.apply(token, &[ev(value)]).unwrap();
            assert_eq!(ev_of(&preview), value, "预览必须实时反映草稿");
            assert_eq!(l.revision(), 0, "预览不得递增修订");
            assert_eq!(l.undo_depth(), 0, "预览不得进历史");
        }
        let out = l.commit(token).unwrap();
        assert!(matches!(out, CommitOutcome::Committed { revision: 1, .. }));
        assert_eq!(l.undo_depth(), 1);
        assert_eq!(l.redo_depth(), 0);
        assert_eq!(l.revision(), 1);
    }

    #[test]
    fn same_value_and_empty_commit_produce_no_revision() {
        let mut l = ledger();
        // 空提交：没有草稿
        let token = l.begin_gesture().unwrap();
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Unchanged { revision: 0, .. }
        ));
        assert_eq!(l.revision(), 0);
        assert_eq!(l.undo_depth(), 0, "同值提交不得污染撤销栈");

        // 重复同值
        drag(&mut l, &[1.0]);
        let before = l.revision();
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[ev(1.0)]).unwrap();
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Unchanged { revision, .. } if revision == before
        ));
        assert_eq!(l.revision(), before);
        assert_eq!(l.undo_depth(), 1);

        // 把 +1.0 拖回 0.0 相对"当前确认内容"仍是新变化（存档里可能还留着 +1.0），
        // 但它归一后与基线同内容：不产生编辑负担
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[ev(0.0)]).unwrap();
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision, .. } if revision == before + 1
        ));
        assert!(
            l.confirmed().is_unmodified(EXTENT),
            "回到默认值的内容就是基线"
        );
        // 同值再提交一次才是不产生修订
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[ev(0.0)]).unwrap();
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Unchanged { .. }
        ));
    }

    #[test]
    fn full_frame_crop_and_untouched_defaults_stay_unmodified() {
        let mut l = ledger();
        drag(&mut l, &[0.0]);
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[crop(0, 0, EXTENT.0, EXTENT.1)]).unwrap();
        // 覆盖全图的裁剪被归一成 None：与基线同内容
        assert_eq!(draft_of(&l).crop, None);
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Unchanged { .. }
        ));
        assert!(!l.has_user_edit(), "显式全图裁剪不算用户编辑");
        // 真裁一刀就是编辑
        drag(&mut l, &[0.5]);
        assert!(l.has_user_edit());
    }

    #[test]
    fn cancel_restores_confirmed_state_and_blocks_late_commit() {
        let mut l = ledger();
        drag(&mut l, &[1.0]);
        let before = l.confirmed().clone();
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[ev(4.0)]).unwrap();
        let restored = l.cancel(token).unwrap();
        assert_eq!(restored, before, "取消必须回到已确认显示");
        assert_eq!(l.revision(), 1, "取消不产生修订");
        assert!(!l.has_draft());
        // 迟到确认：令牌已失效
        assert_eq!(l.commit(token), Err(LedgerError::NoGesture));
        assert_eq!(l.apply(token, &[ev(4.0)]), Err(LedgerError::NoGesture));
        assert_eq!(l.revision(), 1, "取消后的迟到确认不得提交");
        // 手势期间产生的草稿不会留在下一次手势里
        let next = l.begin_gesture().unwrap();
        assert_eq!(draft_of(&l), before);
        assert_ne!(next, token);
    }

    #[test]
    fn stale_tokens_from_other_session_or_older_gesture_are_refused() {
        let mut l = ledger();
        let old_session = GestureToken {
            session: 99,
            gesture: 1,
        };
        let token = l.begin_gesture().unwrap();
        assert_eq!(
            l.apply(old_session, &[ev(2.0)]),
            Err(LedgerError::StaleSession)
        );
        assert_eq!(l.commit(old_session), Err(LedgerError::StaleSession));
        assert_eq!(l.cancel(old_session), Err(LedgerError::StaleSession));
        // 同会话内被更新的令牌取代（未完成的手势不会溜进下一张图）
        let second = l.begin_gesture().unwrap();
        // 同会话里被更新的令牌取代：旧令牌的补丁必须报"过期手势"
        assert_eq!(l.apply(token, &[ev(2.0)]), Err(LedgerError::StaleGesture));
        assert_eq!(l.commit(token), Err(LedgerError::StaleGesture));
        assert_eq!(l.cancel(token), Err(LedgerError::StaleGesture));
        // 新令牌仍然可用
        l.apply(second, &[ev(2.0)]).unwrap();
        assert!(matches!(
            l.commit(second).unwrap(),
            CommitOutcome::Committed { revision: 1, .. }
        ));
    }

    #[test]
    fn local_patches_are_located_by_id_and_whitelist_their_params() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        // 新建：按 ID 插入；局部白名单外的 key 整批拒绝
        l.apply(token, &[EditPatch::LocalRegion(linear_region(3, 1.0))])
            .unwrap();
        assert_eq!(region_count(l.candidate()), 1);
        l.apply(
            token,
            &[EditPatch::LocalParam {
                id: 3,
                key: "tone.highlights".into(),
                value: ParamValue::F32(-0.5),
            }],
        )
        .unwrap();
        let region = l
            .candidate()
            .local_regions
            .iter()
            .find(|region| region.id == 3)
            .expect("选区仍在");
        assert_eq!(region.param("tone.highlights"), -0.5);
        assert!(matches!(
            l.apply(
                token,
                &[EditPatch::LocalParam {
                    id: 3,
                    key: "color.saturation".into(),
                    value: ParamValue::F32(1.0),
                }]
            ),
            Err(LedgerError::Document(DocumentError::LocalParamKey(_)))
        ));
        // 编辑一个区不写别区；停用与删除都按 ID 定位
        l.apply(token, &[EditPatch::LocalRegion(linear_region(4, 0.25))])
            .unwrap();
        l.apply(
            token,
            &[EditPatch::LocalParam {
                id: 3,
                key: "exposure.ev".into(),
                value: ParamValue::F32(2.0),
            }],
        )
        .unwrap();
        let candidate = l.candidate();
        assert_eq!(region_count(candidate), 2);
        assert_eq!(
            candidate
                .local_regions
                .iter()
                .find(|region| region.id == 4)
                .unwrap()
                .param("exposure.ev"),
            0.25,
            "编辑 3 号不得串到 4 号"
        );
        l.apply(
            token,
            &[EditPatch::LocalEnabled {
                id: 4,
                enabled: false,
            }],
        )
        .unwrap();
        assert!(
            !l.candidate()
                .local_regions
                .iter()
                .find(|region| region.id == 4)
                .unwrap()
                .enabled
        );
        l.apply(token, &[EditPatch::LocalRemove { id: 3 }]).unwrap();
        assert_eq!(region_count(l.candidate()), 1);
        assert!(matches!(
            l.apply(token, &[EditPatch::LocalRemove { id: 3 }]),
            Err(LedgerError::Document(DocumentError::LocalRegionMissing))
        ));
        l.commit(token).unwrap();
    }

    #[test]
    fn ninth_local_region_is_refused_as_a_whole() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        let patches: Vec<EditPatch> = (1..=9)
            .map(|index| EditPatch::LocalRegion(linear_region(index, 0.5)))
            .collect();
        assert!(matches!(
            l.apply(token, &patches),
            Err(LedgerError::Document(DocumentError::LocalRegionCount))
        ));
        // 整批拒绝：一个选区都不落地
        assert_eq!(region_count(l.candidate()), 0);
    }

    #[test]
    fn context_invalidation_rejects_late_apply_and_gives_controlled_commit() {
        let mut l = ledger();
        let intent = 7u64;
        let token = l.begin_intent(intent).unwrap();
        l.invalidate_context();
        // 失效后草稿与登记意图都已取消：补丁与确认都被拒
        assert!(l.apply_intent(token, intent, 1, &[grad(1.0)]).is_err());
        // 迟到确认：受控回执，不建修订、不复活草稿，也不再堵住新意图
        let outcome = l.commit_intent(token, intent).unwrap();
        assert!(matches!(outcome, CommitOutcome::Unchanged { .. }));
        let fresh = l.begin_intent(intent + 1).unwrap();
        l.apply_intent(fresh, intent + 1, 1, &[grad(2.0)]).unwrap();
        l.commit_intent(fresh, intent + 1).unwrap();
        assert!(matches!(
            l.confirmed().local_regions.first(),
            Some(region) if region.param("exposure.ev") == 2.0
        ));
    }

    #[test]
    fn brush_limits_are_enforced_by_the_ledger_not_truncated() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        // 超点数：整批拒绝，一个点都不落地
        let over = LocalRegion {
            id: 1,
            enabled: true,
            geometry: RegionGeometry::Brush {
                strokes: vec![BrushStroke {
                    erase: false,
                    radius: 4.0,
                    feather: 0.0,
                    paths: vec![vec![GradientEnd { x: 0.0, y: 0.0 }; MAX_STROKE_POINTS + 1]],
                }],
            },
            params: ParamSet::new(),
        };
        assert!(matches!(
            l.apply(token, &[EditPatch::LocalRegion(over)]),
            Err(LedgerError::Document(DocumentError::LocalBrushLimits))
        ));
        assert_eq!(region_count(l.candidate()), 0, "超限整次拒绝");
        // 合法边界：恰好 512 点可接纳
        let edge = LocalRegion {
            id: 2,
            enabled: true,
            geometry: RegionGeometry::Brush {
                strokes: vec![BrushStroke {
                    erase: false,
                    radius: 4.0,
                    feather: 0.0,
                    paths: vec![vec![GradientEnd { x: 0.0, y: 0.0 }; MAX_STROKE_POINTS]],
                }],
            },
            params: ParamSet::new(),
        };
        l.apply(token, &[EditPatch::LocalRegion(edge)]).unwrap();
        assert_eq!(region_count(l.candidate()), 1, "合法边界可接纳");
    }

    #[test]
    fn toggling_and_overwriting_the_same_values_produce_no_revision() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[EditPatch::LocalRegion(linear_region(1, 1.0))])
            .unwrap();
        l.commit(token).unwrap();
        let revision = l.revision();
        // 停用产生一个修订；再启用（回到同内容）不产生新修订
        let token = l.begin_gesture().unwrap();
        l.apply(
            token,
            &[EditPatch::LocalEnabled {
                id: 1,
                enabled: false,
            }],
        )
        .unwrap();
        l.commit(token).unwrap();
        assert_eq!(l.revision(), revision + 1);
        let token = l.begin_gesture().unwrap();
        l.apply(
            token,
            &[EditPatch::LocalEnabled {
                id: 1,
                enabled: true,
            }],
        )
        .unwrap();
        l.commit(token).unwrap();
        assert_eq!(l.revision(), revision + 2);
        // 同值重复提交：修订与渲染代次都不动
        let token = l.begin_gesture().unwrap();
        l.apply(
            token,
            &[EditPatch::LocalEnabled {
                id: 1,
                enabled: true,
            }],
        )
        .unwrap();
        let outcome = l.commit(token).unwrap();
        assert!(matches!(outcome, CommitOutcome::Unchanged { .. }));
        assert_eq!(l.revision(), revision + 2, "同值提交不产生修订");
        // 删除再撤销：整区恢复，含参数
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[EditPatch::LocalRemove { id: 1 }]).unwrap();
        l.commit(token).unwrap();
        assert_eq!(region_count(l.confirmed()), 0);
        l.undo().unwrap();
        let back = l.confirmed();
        assert_eq!(region_count(back), 1);
        assert_eq!(back.local_regions[0].param("exposure.ev"), 1.0);
    }

    #[test]
    fn undo_and_redo_issue_new_revisions_and_restore_full_document() {
        let mut l = ledger();
        drag(&mut l, &[1.0]); // rev1: 全局 +1
        let after_grad = {
            let token = l.begin_gesture().unwrap();
            l.apply(token, &[grad(2.0)]).unwrap();
            l.apply(token, &[crop(10, 10, 50, 40)]).unwrap();
            l.commit(token).unwrap()
        };
        let CommitOutcome::Committed { document, .. } = after_grad else {
            panic!("第二次手势必须产生新修订")
        };
        let committed_key = document.content_key();
        // 撤销一次＝回到第二次手势之前：裁剪与渐变一起消失，全局仍是 +1
        let back = l.undo().unwrap();
        assert_eq!(back.revision, 3, "撤销产生新修订");
        assert!(back.revision > 2, "修订必须单调递增");
        assert_eq!(ev_of(&back.document), 1.0);
        assert!(back.document.crop.is_none());
        assert_eq!(back.document.local_regions.len(), 0, "撤销后选区整条消失");
        assert_eq!(l.confirmed(), &back.document);
        // 撤销两次才回到第一次手势之前的完整基线
        let to_base = l.undo().unwrap();
        assert_eq!(to_base.revision, 4);
        assert_eq!(ev_of(&to_base.document), 0.0);
        assert!(to_base.document.is_baseline());
        // 撤销栈与重做栈各就各位
        assert_eq!(l.undo_depth(), 0);
        assert_eq!(l.redo_depth(), 2);
        l.redo().unwrap();
        let again = l.redo().unwrap();
        assert_eq!(again.revision, 6);
        assert_eq!(ev_of(&again.document), 1.0);
        assert!(again.document.crop.is_some());
        assert_ne!(again.document.local_regions, Vec::new());
        // 重做回到的是"撤销前那份内容"，内容身份必须逐字节相同
        assert_eq!(again.document.content_key(), committed_key);
        assert_eq!(l.undo_depth(), 2);
    }

    #[test]
    fn undo_restores_each_field_independently_without_cross_scope_leak() {
        // 全局与局部互不串用：撤销渐变不能顺手改掉全局曝光
        let mut l = ledger();
        drag(&mut l, &[1.5]);
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[grad(-2.0)]).unwrap();
        l.commit(token).unwrap();
        let with_local = l.confirmed().clone();
        assert_eq!(ev_of(&with_local), 1.5);
        assert_eq!(local_ev(&with_local), -2.0);
        l.undo().unwrap();
        let only_global = l.confirmed();
        assert_eq!(ev_of(only_global), 1.5, "撤销局部不影响全局");
        assert_eq!(only_global.local_regions.len(), 0);
        // 先 redo 把局部带回来，再改全局：改全局不得动局部
        l.redo().unwrap();
        assert_eq!(local_ev(l.confirmed()), -2.0);
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[ev(-1.0)]).unwrap();
        l.commit(token).unwrap();
        let both = l.confirmed();
        assert_eq!(ev_of(both), -1.0);
        assert_eq!(local_ev(both), -2.0);
        // 撤销回到"只改全局之前"：局部仍在，全局回到 +1.5
        l.undo().unwrap();
        assert_eq!(ev_of(l.confirmed()), 1.5);
        assert_eq!(local_ev(l.confirmed()), -2.0);
    }

    #[test]
    fn commit_after_undo_forks_and_clears_redo() {
        let mut l = ledger();
        drag(&mut l, &[1.0]);
        drag(&mut l, &[2.0]);
        drag(&mut l, &[3.0]);
        assert_eq!(l.revision(), 3);
        l.undo().unwrap();
        assert_eq!(ev_of(l.confirmed()), 2.0);
        assert_eq!(l.redo_depth(), 1);
        // 分叉：撤销后新提交清空 redo
        drag(&mut l, &[-4.0]);
        assert_eq!(l.redo_depth(), 0, "分叉提交必须清空重做栈");
        assert_eq!(l.revision(), 5, "3 → 撤销 4 → 新提交 5");
        assert_eq!(l.redo(), Err(LedgerError::HistoryEmpty));
        assert_eq!(ev_of(l.confirmed()), -4.0);
        // 撤销仍可用
        assert_eq!(ev_of(&l.undo().unwrap().document), 2.0);
    }

    #[test]
    #[allow(clippy::cast_precision_loss, reason = "循环下标远小于 2^24")]
    fn history_is_bounded_and_oldest_entries_fall_off() {
        let mut l = ledger();
        for i in 0..(MAX_UNDO_HISTORY + 25) {
            let value = 0.001 * (i as f32 + 1.0);
            if value > 5.0 {
                break;
            }
            drag(&mut l, &[value]);
        }
        assert_eq!(l.undo_depth(), MAX_UNDO_HISTORY, "历史上限必须生效");
        // 每次提交都是不同的曝光值，内容身份因此各不相同
        let latest = l.confirmed().content_key();
        let mut back = 0;
        while l.undo().is_ok() {
            back += 1;
        }
        assert_eq!(back, MAX_UNDO_HISTORY);
        assert_eq!(l.undo(), Err(LedgerError::HistoryEmpty));
        assert_eq!(l.redo_depth(), MAX_UNDO_HISTORY);
        // 栈底是"还够得着的最旧内容"：更早的提交已被挤出历史
        let oldest = l.confirmed().content_key();
        assert_ne!(oldest, latest, "历史上限之外的内容回不来");
        let before_redo = l.revision();
        for _ in 0..MAX_UNDO_HISTORY {
            l.redo().unwrap();
        }
        assert_eq!(
            l.revision(),
            before_redo + MAX_UNDO_HISTORY as u64,
            "重做逐次推进修订"
        );
        assert_eq!(
            l.confirmed().content_key(),
            latest,
            "重做必须一路回到最新内容"
        );
        assert_eq!(l.redo(), Err(LedgerError::HistoryEmpty));
    }

    #[test]
    fn freeze_cancels_draft_and_refuses_new_work_until_unfrozen() {
        let mut l = ledger();
        drag(&mut l, &[1.0]);
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[ev(3.0)]).unwrap();
        let pinned = l.freeze(FreezeReason::Leave);
        assert_eq!(ev_of(&pinned), 1.0, "离页只认最新确认修订");
        assert!(!l.has_draft());
        // 冻结优先于令牌核对：离页窗口里任何提交命令都被拒
        assert_eq!(l.commit(token), Err(LedgerError::Frozen));
        // 冻结时草稿已被取消，因此这里报的是"没有手势"而不是"令牌过期"
        assert_eq!(l.apply(token, &[ev(2.0)]), Err(LedgerError::NoGesture));
        assert_eq!(l.begin_gesture(), Err(LedgerError::Frozen));
        let rev = l.revision();
        l.unfreeze(FreezeReason::Leave);
        drag(&mut l, &[2.5]);
        assert_eq!(l.revision(), rev + 1, "取消离页后恢复编辑");
    }

    /// B04：「前」对比期间撤销／重做也是编辑入口，必须被 Rust 拒绝且不动历史。
    #[test]
    fn compare_freeze_refuses_undo_and_redo_without_touching_history() {
        let mut l = ledger();
        drag(&mut l, &[1.0]);
        drag(&mut l, &[2.0]);
        let depth = l.undo_depth();
        l.undo().unwrap();
        assert_eq!(l.undo_depth(), depth - 1, "「后」的撤销照常走历史");
        let after_undo = l.revision();
        l.freeze(FreezeReason::Compare);
        assert_eq!(l.undo(), Err(LedgerError::Frozen));
        assert_eq!(l.redo(), Err(LedgerError::Frozen));
        assert_eq!(l.revision(), after_undo, "被拒的撤销不得偷偷推进修订");
        assert_eq!(l.undo_depth(), depth - 1, "被拒的撤销不得消耗历史");
        assert_eq!(l.redo_depth(), 1, "被拒的重做不得改写重做栈");
        l.unfreeze(FreezeReason::Compare);
        assert_eq!(
            l.redo().unwrap().revision,
            after_undo + 1,
            "退出对比后历史原样可用"
        );
        assert_eq!(l.revision(), after_undo + 1, "重做同样作为新修订发布");
    }

    /// 设计 §2：比较和离页是不同的禁编辑原因，解除任一原因不解除另一原因。
    #[test]
    fn leaving_page_cancel_does_not_thaw_the_compare_freeze() {
        let mut l = ledger();
        drag(&mut l, &[1.0]);
        l.freeze(FreezeReason::Compare);
        // 在「前」里尝试换图／关闭 ⇒ 第二个成因叠加
        let pinned = l.freeze(FreezeReason::Leave);
        assert_eq!(ev_of(&pinned), 1.0);
        assert!(l.is_frozen_by(FreezeReason::Compare));
        // 点「留下」只解除离页成因
        l.unfreeze(FreezeReason::Leave);
        assert!(!l.is_frozen_by(FreezeReason::Leave));
        assert!(l.is_frozen(), "画面还在「前」，编辑必须仍然被禁");
        assert_eq!(l.begin_gesture(), Err(LedgerError::Frozen));
        assert_eq!(l.undo(), Err(LedgerError::Frozen));
        // 退出对比才真正恢复
        l.unfreeze(FreezeReason::Compare);
        assert!(!l.is_frozen());
        drag(&mut l, &[2.0]);
        assert_eq!(l.revision(), 2);
    }

    #[test]
    fn invalid_patches_leave_document_untouched() {
        let mut l = ledger();
        drag(&mut l, &[1.0]);
        let token = l.begin_gesture().unwrap();
        // 越界裁剪
        assert!(matches!(
            l.apply(token, &[crop(190, 0, 50, 50)]),
            Err(LedgerError::Document(_))
        ));
        // 退化渐变（端点距离 < 1 源像素）
        assert!(matches!(
            l.apply(
                token,
                &[EditPatch::LocalRegion(LocalRegion::linear(
                    2,
                    GradientEnd { x: 0.0, y: 0.0 },
                    GradientEnd { x: 0.5, y: 0.0 },
                    1.0,
                ))]
            ),
            Err(LedgerError::Document(_))
        ));
        // 非有限端点
        assert!(matches!(
            l.apply(
                token,
                &[EditPatch::LocalRegion(LocalRegion::linear(
                    2,
                    GradientEnd {
                        x: f32::NAN,
                        y: 0.0,
                    },
                    GradientEnd { x: 10.0, y: 0.0 },
                    1.0,
                ))]
            ),
            Err(LedgerError::Document(_))
        ));
        // 越界曝光
        assert!(matches!(
            l.apply(token, &[ev(5.5)]),
            Err(LedgerError::Document(_))
        ));
        // 局部 key 不能走全局通道
        assert_eq!(
            l.apply(
                token,
                &[EditPatch::Global {
                    key: "local.exposure.ev".into(),
                    value: ParamValue::F32(0.5),
                }]
            ),
            Err(LedgerError::ScopeMismatch {
                key: "local.exposure.ev".into(),
                scope: "global"
            })
        );
        // 一批补丁里有一个非法 → 整批不落地
        l.apply(token, &[crop(0, 0, 10, 10)]).unwrap();
        assert!(l.apply(token, &[crop(0, 0, 5, 5), ev(99.0)]).is_err());
        assert_eq!(
            draft_of(&l).crop,
            Some(CropRect {
                x: 0,
                y: 0,
                width: 10,
                height: 10
            })
        );
        assert_eq!(ev_of(&draft_of(&l)), 1.0);
        // 会话代次不同 ⇒ 一切作废
        let mut other = EditLedger::new(EditDocument::baseline(), 0, SourceKind::Raw, EXTENT, 2);
        assert_eq!(
            other.apply(token, &[ev(2.0)]).err(),
            Some(LedgerError::StaleSession),
            "会话代次不同的令牌一律作废：未完成的手势不会溜进另一张图"
        );
        other.begin_gesture().unwrap();
        assert_eq!(other.undo(), Err(LedgerError::HistoryEmpty));
        assert_eq!(other.redo(), Err(LedgerError::HistoryEmpty));
        // 稳定码不带用户数值
        for case in [
            LedgerError::Frozen,
            LedgerError::HistoryEmpty,
            LedgerError::StaleSession,
            LedgerError::ScopeMismatch {
                key: "exposure.ev".into(),
                scope: "global",
            },
        ] {
            assert!(case.stable_code().starts_with("service."));
            assert!(case.to_string().starts_with("service."));
        }
    }

    #[test]
    fn loaded_revision_continues_without_fake_commit() {
        // 有档打开：从存档修订继续递增，不补一次"确认默认值"的提交
        let mut doc = EditDocument::baseline();
        doc.global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(2.0),
                SourceKind::Raw,
            )
            .unwrap();
        let mut l = EditLedger::new(doc.clone(), 7, SourceKind::Raw, EXTENT, 3);
        assert_eq!(l.revision(), 7);
        assert_eq!(l.undo_depth(), 0, "重开不带历史");
        assert_eq!(l.redo_depth(), 0);
        assert_eq!(l.confirmed(), &doc);
        assert!(l.has_user_edit(), "存档内容本身就是编辑");
        drag(&mut l, &[2.5]);
        assert_eq!(l.revision(), 8, "从持久化修订继续递增");
        assert_eq!(l.undo_depth(), 1);
        assert_eq!(l.baseline_revision(), 7);
    }

    /// 测试辅助：读全局曝光，避免每处都拼一遍 key。
    fn ev_of(doc: &EditDocument) -> f32 {
        doc.global.f32(&ParamKey::new(Domain::Exposure, "ev"))
    }

    fn patch(key: &str, value: f32) -> EditPatch {
        EditPatch::Global {
            key: key.into(),
            value: ParamValue::F32(value),
        }
    }

    fn global_of(doc: &EditDocument, key: &str) -> f32 {
        let (domain, name) = key.split_once('.').unwrap();
        let domain = match domain {
            "exposure" => Domain::Exposure,
            "color" => Domain::Color,
            "tone" => Domain::Tone,
            _ => Domain::Detail,
        };
        doc.global.f32(&ParamKey::new(domain, name))
    }

    #[test]
    fn failed_batch_is_atomic_and_first_batch_leaves_no_draft() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        assert!(!l.has_draft(), "begin 只注册令牌，不动草稿");
        let generation = l.render_generation();
        let err = l
            .apply(
                token,
                &[patch("exposure.ev", 0.5), patch("tone.brightness", 2.0)],
            )
            .unwrap_err();
        assert!(matches!(err, LedgerError::Document(_)));
        assert_eq!(ev_of(&draft_of(&l)), 0.0, "第一项合法也不得留下");
        assert_eq!(l.render_generation(), generation, "失败批不推进代次");
        assert!(!l.has_draft());
        assert_eq!(l.revision(), 0);
        assert_eq!(l.undo_depth(), 0);
        // 下一批合法可以继续
        l.apply(token, &[patch("exposure.ev", 0.5)]).unwrap();
        assert!(l.has_draft());
        assert_eq!(ev_of(&draft_of(&l)), 0.5);
    }

    #[test]
    fn middle_invalid_batch_keeps_previous_candidate_and_non_targets() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        l.apply(
            token,
            &[patch("exposure.ev", 1.0), crop(10, 10, 50, 40), grad(1.5)],
        )
        .unwrap();
        l.commit(token).unwrap();
        let confirmed = l.confirmed().clone();

        let token = l.begin_gesture().unwrap();
        l.apply(token, &[patch("tone.brightness", 0.3)]).unwrap();
        let generation = l.render_generation();
        let err = l
            .apply(
                token,
                &[patch("tone.contrast", 0.2), patch("tone.brightness", 2.0)],
            )
            .unwrap_err();
        assert!(matches!(err, LedgerError::Document(_)));
        let draft = draft_of(&l);
        assert_eq!(global_of(&draft, "tone.brightness"), 0.3);
        assert_eq!(global_of(&draft, "tone.contrast"), 0.0);
        assert_eq!(ev_of(&draft), 1.0);
        assert_eq!(draft.crop, confirmed.crop);
        assert_eq!(draft.local_regions, confirmed.local_regions);
        assert_eq!(l.render_generation(), generation);
        assert_eq!(l.revision(), 1);
        assert_eq!(l.undo_depth(), 1);
        // 后续合法批从上一候选继续
        l.apply(token, &[patch("tone.contrast", 0.2)]).unwrap();
        let draft = draft_of(&l);
        assert_eq!(global_of(&draft, "tone.brightness"), 0.3);
        assert_eq!(global_of(&draft, "tone.contrast"), 0.2);
    }

    #[test]
    fn zero_empty_and_repeat_batches_do_not_advance_generation() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        let generation = l.render_generation();
        for value in [0.0f32, -0.0, 0.0] {
            l.apply(token, &[patch("tone.brightness", value)]).unwrap();
        }
        l.apply(token, &[]).unwrap();
        assert_eq!(l.render_generation(), generation, "±0/空批不推进代次");
        assert!(!l.has_draft());
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Unchanged { revision: 0, .. }
        ));

        let token = l.begin_gesture().unwrap();
        l.apply(token, &[patch("tone.brightness", 0.4)]).unwrap();
        let generation = l.render_generation();
        l.apply(token, &[patch("tone.brightness", 0.4)]).unwrap();
        assert_eq!(l.render_generation(), generation, "重复同值不推进");
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision: 1, .. }
        ));
        assert_eq!(l.undo_depth(), 1);
    }

    #[test]
    fn zeroing_one_key_removes_only_that_key_and_order_keeps_identity() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        let committed = l
            .apply(
                token,
                &[
                    patch("tone.brightness", 0.3),
                    patch("tone.contrast", 0.4),
                    patch("exposure.ev", 0.5),
                ],
            )
            .unwrap();
        let original_key = committed.content_key();
        l.commit(token).unwrap();

        let token = l.begin_gesture().unwrap();
        let draft = l.apply(token, &[patch("tone.brightness", 0.0)]).unwrap();
        assert_eq!(global_of(&draft, "tone.brightness"), 0.0);
        assert_eq!(draft.global.iter().count(), 2, "归零只删目标项");
        assert_eq!(global_of(&draft, "tone.contrast"), 0.4);
        assert_eq!(ev_of(&draft), 0.5);
        assert_ne!(draft.content_key(), original_key);
        l.cancel(token).unwrap();

        // 同组值不同写入顺序 ⇒ 同一内容身份
        let mut a = ledger();
        let token = a.begin_gesture().unwrap();
        let first = a
            .apply(
                token,
                &[patch("tone.brightness", 0.3), patch("tone.contrast", 0.4)],
            )
            .unwrap();
        let mut b = ledger();
        let token = b.begin_gesture().unwrap();
        let second = b
            .apply(
                token,
                &[patch("tone.contrast", 0.4), patch("tone.brightness", 0.3)],
            )
            .unwrap();
        assert_eq!(first.content_key(), second.content_key());
    }

    #[test]
    fn intent_gesture_commits_latest_complete_target_as_one_revision() {
        let mut l = ledger();
        let token = l.begin_intent(1).unwrap();
        assert!(l.draft().is_none(), "begin 阶段不得建草稿");
        // A：+1 EV、+0.20 色温
        l.apply_intent(
            token,
            1,
            1,
            &[patch("exposure.ev", 1.0), patch("color.temperature", 0.2)],
        )
        .unwrap();
        // C：最新完整目标 +0.30 色温、EV 回 0
        let candidate = l
            .apply_intent(token, 1, 2, &[patch("color.temperature", 0.3), ev(0.0)])
            .unwrap();
        assert_eq!(global_of(&candidate, "color.temperature"), 0.3);
        assert_eq!(ev_of(&candidate), 0.0);
        assert_eq!(
            l.confirmed().content_key(),
            EditDocument::baseline().content_key()
        );
        assert_eq!(l.revision(), 0, "确认前修订不动");
        let outcome = l.commit_intent(token, 1).unwrap();
        assert!(matches!(
            outcome,
            CommitOutcome::Committed { revision: 1, .. }
        ));
        assert_eq!(l.undo_depth(), 1, "恰一修订");
        assert_eq!(global_of(l.confirmed(), "color.temperature"), 0.3);
        // 重复结束：受控回执，不复活草稿
        assert!(matches!(
            l.commit_intent(token, 1).unwrap(),
            CommitOutcome::Unchanged { revision: 1, .. }
        ));
    }

    #[test]
    fn final_target_returning_to_start_commits_zero_revisions() {
        let mut l = ledger();
        let token = l.begin_intent(1).unwrap();
        l.apply_intent(
            token,
            1,
            1,
            &[patch("exposure.ev", 1.0), patch("color.temperature", 0.2)],
        )
        .unwrap();
        l.apply_intent(
            token,
            1,
            2,
            &[patch("exposure.ev", 0.0), patch("color.temperature", 0.0)],
        )
        .unwrap();
        assert!(matches!(
            l.commit_intent(token, 1).unwrap(),
            CommitOutcome::Unchanged { revision: 0, .. }
        ));
        assert_eq!(l.revision(), 0);
        assert_eq!(l.undo_depth(), 0);
        assert!(!l.has_draft());
    }

    #[test]
    fn first_batch_invalid_leaves_no_draft_and_settles_the_intent() {
        let mut l = ledger();
        let token = l.begin_intent(1).unwrap();
        assert!(matches!(
            l.apply_intent(token, 1, 1, &[patch("exposure.ev", 99.0)]),
            Err(LedgerError::Document(_))
        ));
        assert!(l.draft().is_none(), "首批非法不得留草稿");
        assert_eq!(l.revision(), 0);
        // 迟到的确认不复活旧候选
        assert!(matches!(
            l.commit_intent(token, 1).unwrap(),
            CommitOutcome::Unchanged { revision: 0, .. }
        ));
        // 该意图已结算：迟到 begin 与复用都被拒
        assert_eq!(l.begin_intent(1), Err(LedgerError::StaleGesture));
        assert!(l.begin_intent(2).is_ok());
    }

    #[test]
    fn invalid_middle_batch_keeps_candidate_and_does_not_advance_seq() {
        let mut l = ledger();
        let token = l.begin_intent(1).unwrap();
        l.apply_intent(token, 1, 1, &[patch("exposure.ev", 1.0)])
            .unwrap();
        let before = l.draft().cloned().unwrap();
        assert!(matches!(
            l.apply_intent(token, 1, 2, &[patch("exposure.ev", 99.0)]),
            Err(LedgerError::Document(_))
        ));
        assert_eq!(l.draft(), Some(&before), "中间批失败保留上一候选");
        // 同一个序号可以重发合法批
        l.apply_intent(token, 1, 2, &[patch("exposure.ev", 2.0)])
            .unwrap();
        assert_eq!(ev_of(l.draft().unwrap()), 2.0);
        // 乱序序号被拒
        assert_eq!(
            l.apply_intent(token, 1, 2, &[patch("exposure.ev", 1.0)]),
            Err(LedgerError::StaleGesture)
        );
    }

    #[test]
    fn invalid_final_batch_cancels_without_committing_the_old_candidate() {
        let mut l = ledger();
        let token = l.begin_intent(1).unwrap();
        l.apply_intent(token, 1, 1, &[patch("exposure.ev", 1.0)])
            .unwrap();
        assert!(matches!(
            l.apply_intent(token, 1, 2, &[patch("color.temperature", 9.0)]),
            Err(LedgerError::Document(_))
        ));
        let restored = l.cancel_intent(1);
        assert_eq!(
            restored.content_key(),
            EditDocument::baseline().content_key()
        );
        assert_eq!(l.revision(), 0, "失败不得确认旧候选");
        assert!(!l.has_draft());
    }

    #[test]
    fn cancel_before_begin_blocks_the_late_intent_and_duplicate_cancel_is_calm() {
        let mut l = ledger();
        l.cancel_intent(7);
        assert_eq!(l.begin_intent(7), Err(LedgerError::StaleGesture));
        assert!(l.begin_intent(8).is_ok());
        // 重复取消不报错、不改状态
        let restored = l.cancel_intent(8);
        assert_eq!(
            restored.content_key(),
            EditDocument::baseline().content_key()
        );
        assert_eq!(
            l.cancel_intent(8).content_key(),
            EditDocument::baseline().content_key()
        );
    }

    #[test]
    fn slow_begin_commits_without_a_draft_and_old_entries_cannot_take_the_token() {
        let mut l = ledger();
        let token = l.begin_intent(1).unwrap();
        // 慢 begin：第一批还没来就结束，受控回执且不产生修订
        assert!(matches!(
            l.commit_intent(token, 1).unwrap(),
            CommitOutcome::Unchanged { revision: 0, .. }
        ));
        // 旧入口不能接管显式意图
        let _token = l.begin_intent(2).unwrap();
        assert_eq!(
            l.apply_implicit(&[patch("exposure.ev", 1.0)]),
            Err(LedgerError::GestureOwned)
        );
        assert_eq!(l.commit_current(), Err(LedgerError::GestureOwned));
        assert_eq!(l.begin_gesture(), Err(LedgerError::GestureOwned));
        let bogus = GestureToken {
            session: l.session_generation(),
            gesture: 99,
        };
        assert_eq!(
            l.apply(bogus, &[patch("exposure.ev", 1.0)]),
            Err(LedgerError::NoGesture)
        );
        // 显式意图取消后，旧入口恢复可用
        l.cancel_intent(2);
        let legacy = l.begin_gesture().unwrap();
        l.apply(legacy, &[patch("exposure.ev", 0.5)]).unwrap();
        assert!(matches!(
            l.commit(legacy).unwrap(),
            CommitOutcome::Committed { revision: 1, .. }
        ));
    }

    fn framing(quarter_turns: u8, angle_tenths: i16) -> EditPatch {
        EditPatch::Framing(Framing {
            quarter_turns,
            angle_tenths,
        })
    }

    fn curve_patch(points: &[(u16, u16)]) -> EditPatch {
        EditPatch::Curve {
            channel: CurveChannel::Rgb,
            curve: Some(lumicraft_core::ToneCurve {
                points: points
                    .iter()
                    .map(|&(x, y)| lumicraft_core::CurvePoint { x, y })
                    .collect(),
            }),
        }
    }

    fn band(band: HueBand, hue: i16, saturation: i16, lightness: i16) -> EditPatch {
        EditPatch::ColorBand {
            band,
            adjust: BandAdjust {
                hue_shift: hue,
                saturation,
                lightness,
            },
        }
    }

    #[test]
    fn framing_and_crop_land_in_the_same_batch_and_atomically() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        // 细转 + 收回的裁框同批：整批合法才落地
        let draft = l
            .apply(token, &[framing(0, 15), crop(5, 5, 40, 30), framing(0, 20)])
            .unwrap();
        assert_eq!(draft.framing.angle_tenths, 20);
        assert_eq!(draft.crop.map(|c| c.width), Some(40));

        // 同批里只给角度不给裁框：整批拒绝，草稿保持上一候选
        let rejected = l.apply(token, &[EditPatch::Crop(None), framing(0, 20)]);
        assert_eq!(
            rejected,
            Err(LedgerError::Document(DocumentError::CropRequiredForAngle))
        );
        assert_eq!(
            draft_of(&l).crop.map(|c| c.width),
            Some(40),
            "失败批不留半个字段"
        );
        assert_eq!(draft_of(&l).framing.angle_tenths, 20);

        // 90° 转与整幅（交换宽高后的）裁框也按同批校验
        let turned = l
            .apply(token, &[framing(1, 0), EditPatch::Crop(None)])
            .unwrap();
        assert_eq!(turned.crop, None, "零细转允许省略裁框");
        assert_eq!(turned.framing.quarter_turns, 1);
        // 按转前的源尺寸写一个过宽的框：越出 G，必须拒
        assert!(matches!(
            l.apply(token, &[crop(0, 0, EXTENT.0, EXTENT.1)]),
            Err(LedgerError::Document(DocumentError::CropOutOfBounds { .. }))
        ));
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision: 1, .. }
        ));
        assert_eq!(l.confirmed().framing.quarter_turns, 1);
    }

    #[test]
    fn curves_and_color_bands_only_touch_their_own_slice() {
        let mut l = ledger();
        drag(&mut l, &[1.0]);
        let token = l.begin_gesture().unwrap();
        let doc = l
            .apply(
                token,
                &[
                    curve_patch(&[(0, 0), (2048, 2600), (4096, 4096)]),
                    band(HueBand::Blue, -10, 15, -5),
                ],
            )
            .unwrap();
        assert!(doc.curves.get(CurveChannel::Rgb).is_some());
        assert_eq!(doc.color_mix.get(HueBand::Blue).hue_shift, -10);
        assert_eq!(doc.color_mix.get(HueBand::Red), BandAdjust::NEUTRAL);
        // 全局参数与构图不被这两类补丁改写
        assert_eq!(doc.framing, Framing::NEUTRAL);
        assert!(doc.crop.is_none());
        assert_eq!(
            doc.global
                .iter()
                .find(|(k, _)| *k == "exposure.ev")
                .and_then(|(_, v)| v.as_f32()),
            Some(1.0)
        );
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision: 2, .. }
        ));

        // 单色域重置：只回零这一个色域
        let token = l.begin_gesture().unwrap();
        let reset_one = l.apply(token, &[band(HueBand::Blue, 0, 0, 0)]).unwrap();
        assert!(reset_one.color_mix.get(HueBand::Blue).is_neutral());
        assert!(
            reset_one.curves.get(CurveChannel::Rgb).is_some(),
            "重置色域不动曲线"
        );
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision: 3, .. }
        ));

        // 整组重置：曲线与全局仍然保留
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[band(HueBand::Orange, 5, 10, 0)]).unwrap();
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision: 4, .. }
        ));
        let token = l.begin_gesture().unwrap();
        let reset_all = l
            .apply(token, &[EditPatch::ColorMix(ColorMix::default())])
            .unwrap();
        assert!(reset_all.color_mix.is_neutral());
        assert!(reset_all.curves.get(CurveChannel::Rgb).is_some());
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision: 5, .. }
        ));

        // 曲线重置成单位线 = 归一成"没有曲线"：撤销回上一确认仍可用
        let token = l.begin_gesture().unwrap();
        let unit = l
            .apply(
                token,
                &[curve_patch(&[
                    (0, 0),
                    (lumicraft_core::CURVE_TICKS, lumicraft_core::CURVE_TICKS),
                ])],
            )
            .unwrap();
        assert!(unit.curves.is_neutral(), "显式单位线归一成不设置");
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision: 6, .. }
        ));
        l.undo().unwrap();
        assert!(l.confirmed().curves.get(CurveChannel::Rgb).is_some());
    }

    #[test]
    fn invalid_new_patches_are_refused_without_leaving_a_draft() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        // 越界角度、越界色域、非法曲线：各自单独拒，且整批不留痕。
        // 四分之一转不在此列：补丁按等价转数归一到 0…3，没有"越界"可报。
        assert!(matches!(
            l.apply(token, &[framing(0, 451)]),
            Err(LedgerError::Document(DocumentError::FineAngleOutOfRange))
        ));
        assert!(matches!(
            l.apply(token, &[band(HueBand::Cyan, 0, 0, 101)]),
            Err(LedgerError::Document(DocumentError::ColorMixRange))
        ));
        assert!(matches!(
            l.apply(token, &[curve_patch(&[(0, 0)])]),
            Err(LedgerError::Document(DocumentError::CurveLength))
        ));
        assert!(!l.has_draft());
        // 合法批里夹一个非法：整批不落地
        assert!(
            l.apply(
                token,
                &[
                    curve_patch(&[(0, 0), (2048, 2600), (4096, 4096)]),
                    band(HueBand::Cyan, 31, 0, 0),
                ],
            )
            .is_err()
        );
        assert!(!l.has_draft(), "同批拒绝不得留下前半批");
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Unchanged { revision: 0, .. }
        ));
    }

    #[test]
    fn crop_outside_the_source_quad_is_refused_as_a_whole() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        // 30° 细转 + 伸进 G 左上角的框：角落没有像素，批内顺序再合法也不行
        assert_eq!(
            l.apply(token, &[framing(0, 300), crop(0, 0, 20, 20)]),
            Err(LedgerError::Document(DocumentError::CropOutsideSource))
        );
        assert!(!l.has_draft(), "被拒的批不得留下草稿");
        // 同一角度、居中的内接框同批通过
        let ok = l
            .apply(token, &[framing(0, 300), crop(90, 40, 20, 20)])
            .unwrap();
        assert_eq!(ok.crop.map(|c| c.width), Some(20));
        assert_eq!(ok.framing.angle_tenths, 300);
    }

    #[test]
    fn equivalent_composition_forms_do_not_create_revisions() {
        let mut l = ledger();
        let token = l.begin_gesture().unwrap();
        // 4 次四分之一转与 0 次同义：归一后草稿等于确认内容
        let same = l
            .apply(token, &[framing(4, 0), EditPatch::Crop(None)])
            .unwrap();
        assert_eq!(same.framing, Framing::NEUTRAL);
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Unchanged { revision: 0, .. }
        ));
        // 90° + 整幅裁框：裁框被归一掉，但旋转本身是编辑
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[framing(1, 0), crop(0, 0, EXTENT.1, EXTENT.0)])
            .unwrap();
        assert_eq!(draft_of(&l).crop, None, "整幅裁框归一成不裁");
        assert!(matches!(
            l.commit(token).unwrap(),
            CommitOutcome::Committed { revision: 1, .. }
        ));
        assert_eq!(l.confirmed().framing.quarter_turns, 1);
    }
}

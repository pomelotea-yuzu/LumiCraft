//! 预览状态机：每窗口一在途、一可替换待处理（任务 5.2、V15）。
//!
//! 帧接纳看五个维度：源身份、视图代次、视口签名、编辑代次、序号。任何一个不合就丢弃；
//! 旧帧与旧错误只能被丢在门口，不能覆盖当前画面。停手时最后那个请求要么得到自己的帧，
//! 要么得到一条明确失败——不允许停在"旧成功还在画布上"的状态。

use std::sync::Arc;

use lumicraft_core::RenderTarget;
use lumicraft_io::Srgb8;

use crate::budget::BudgetLease;
use crate::error::ServiceError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewportSignature {
    /// 物理像素尺寸（DPR 已折算进宽高，原始 DPR 另记以便诊断）。
    pub width: u32,
    pub height: u32,
    /// DPR ×1000，整数化避免浮点比较。
    pub dpr_milli: u32,
    pub pan_x: i32,
    pub pan_y: i32,
}

/// 观察配方：**同一份编辑，三种看法**。
///
/// 它们都不写文档、不影响导出，只改变这一次送显的成像输入（设计 §3）：
/// - [`Observation::After`]：当前候选（有草稿时是草稿），正常编辑视图；
/// - [`Observation::Before`]：默认全局、无局部，**保留裁剪与取样**——前后对比因此
///   是同构图比较，切过去不会让画面跳位；
/// - [`Observation::CropTool`]：显示当前全局与局部效果但**不应用裁剪**，裁剪边界
///   只作为覆盖层，用户才能在原图范围内把框拖回去。
/// - [`Observation::EdgeTool`]：FIX08/R03 修边工具帧——保留全局/局部/调色与裁剪几何，
///   但**不叠合成层变换**，画面回到未变换的 O 网格；修边笔迹据此落在正确 S 坐标。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Observation {
    #[default]
    After,
    Before,
    CropTool,
    EdgeTool,
    RefineLiquifyBefore,
    RefineShapingBefore,
    /// V3-15 补齐 · 人像单项/整人前后对照：临时旁路对应组，不改档库、不进历史。
    PortraitTextureBefore,
    PortraitToneBefore,
    PortraitLightBefore,
    PortraitAllBefore,
    /// V3-16 · 五官/头发/妆容三组前后对照：临时旁路对应组，不改档库、不进历史。
    FeatureFacialBefore,
    FeatureHairBefore,
    FeatureCosmeticBefore,
    FeatureAllBefore,
    /// V3-16/R3 · 只旁路指定稳定条目 ID 的对应组，其余人物同名效果保留。
    FeatureFacialBeforeId(String),
    FeatureHairBeforeId(String),
    FeatureCosmeticBeforeId(String),
    FeatureAllBeforeId(String),
    /// V4-15 · 景深/动态模糊的按住看调整前：只旁路所选子效果，不写编辑、不进历史。
    BlurDepthBefore,
    BlurMotionBefore,
    /// V4-17/13 · 单项字段对照：只旁路指定人物条目的一个参数 key。
    PortraitFieldBefore {
        entry_id: String,
        key: String,
    },
    /// V4-17/13 · 当前人物对照：旁路该人精修、关联祛瑕与逐人形变，
    /// 保留另一人、全局调整与独立液化。
    PortraitPersonBefore {
        entry_id: String,
    },
    /// V4-17/13 · 单处修复对照：按修复项 ID 旁路普通修复或本人祛瑕。
    RepairBefore {
        repair_id: u32,
    },
    /// V4-17/13 · 部位对照：旁路指定形变条目里的单个部位，保留其他部位与人物。
    ShapingPartBefore {
        entry_id: String,
        part_id: String,
    },
}

impl Observation {
    /// 五官/头发/妆容三组对照的逐人物形式：用稳定条目 ID 构造，避免旁路其他人。
    #[must_use]
    pub fn feature_before(group: &str, entry_id: &str) -> Self {
        match group {
            "facial" => Self::FeatureFacialBeforeId(entry_id.to_string()),
            "hair" => Self::FeatureHairBeforeId(entry_id.to_string()),
            "cosmetic" => Self::FeatureCosmeticBeforeId(entry_id.to_string()),
            _ => Self::FeatureAllBeforeId(entry_id.to_string()),
        }
    }
}

impl Observation {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::After => "after",
            Self::Before => "before",
            Self::CropTool => "crop-view",
            Self::EdgeTool => "edge-tool",
            Self::RefineLiquifyBefore => "refine:liquify",
            Self::RefineShapingBefore => "refine:shaping",
            Self::PortraitTextureBefore => "portrait:texture",
            Self::PortraitToneBefore => "portrait:tone",
            Self::PortraitLightBefore => "portrait:light",
            Self::PortraitAllBefore => "portrait:all",
            Self::FeatureFacialBefore | Self::FeatureFacialBeforeId(_) => "features:facial",
            Self::FeatureHairBefore | Self::FeatureHairBeforeId(_) => "features:hair",
            Self::FeatureCosmeticBefore | Self::FeatureCosmeticBeforeId(_) => "features:cosmetic",
            Self::FeatureAllBefore | Self::FeatureAllBeforeId(_) => "features:all",
            Self::BlurDepthBefore => "blur:dof",
            Self::BlurMotionBefore => "blur:motion",
            Self::PortraitFieldBefore { .. } => "portrait:field",
            Self::PortraitPersonBefore { .. } => "portrait:person",
            Self::RepairBefore { .. } => "repair:item",
            Self::ShapingPartBefore { .. } => "refine:part",
        }
    }

    /// 对照观察固定使用当前确认修订，不采纳未确认草稿或试色候选。
    #[must_use]
    pub fn uses_confirmed_revision(&self) -> bool {
        !matches!(self, Self::After | Self::CropTool | Self::EdgeTool)
    }

    /// 观察身份：进入预览票据身份与帧接纳，选择、条目或目标变化即作废旧帧。
    #[must_use]
    pub fn identity_key(&self) -> String {
        match self {
            Self::PortraitFieldBefore { entry_id, key } => {
                format!("portrait:field@{entry_id}:{key}")
            }
            Self::PortraitPersonBefore { entry_id } => format!("portrait:person@{entry_id}"),
            Self::RepairBefore { repair_id } => format!("repair:item@{repair_id}"),
            Self::ShapingPartBefore { entry_id, part_id } => {
                format!("refine:part@{entry_id}:{part_id}")
            }
            Self::FeatureFacialBeforeId(id) => format!("features:facial@{id}"),
            Self::FeatureHairBeforeId(id) => format!("features:hair@{id}"),
            Self::FeatureCosmeticBeforeId(id) => format!("features:cosmetic@{id}"),
            Self::FeatureAllBeforeId(id) => format!("features:all@{id}"),
            _ => self.as_str().to_string(),
        }
    }
}

/// V4-05：全局曝光等活跃手势候选的冻结身份：意图、已接纳补丁序号与草稿内容摘要。
/// 同一活跃手势、同一取景内，即使输入已接纳后续补丁，早先冻结的候选仍可完成并显示；
/// 确认、取消或切换后活跃手势结束/改变，服务在完成与中止点按账本严格作废。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GestureScope {
    pub intent: u64,
    pub patch_seq: u64,
    pub content_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewIdentity {
    pub source_id: String,
    pub view_generation: u64,
    pub viewport: ViewportSignature,
    pub edit_generation: u64,
    /// V4-05：仅全局曝光等活跃手势候选携带；其他工具保持按编辑代次严格校验。
    pub gesture: Option<GestureScope>,
    /// V4-17/13：观察身份；对照目标或观察配方变化时旧帧由门禁丢弃。
    pub observation: String,
}

/// 一张预览票据。**入场即冻结**成像输入：执行时只用 `snapshot`，
/// 不从服务当下的可变状态里再取一次（设计 §3）。
///
/// 因此它只能比 `PartialEq`：快照带 f32 参数，不存在 `Eq` 的语义。
#[derive(Debug, Clone)]
pub struct PreviewTask {
    pub token: u64,
    pub seq: u64,
    pub identity: PreviewIdentity,
    pub plan_id: String,
    pub target: RenderTarget,
    /// 请求时被固定的成像输入（已确认修订或候选草稿）。
    pub snapshot: lumicraft_core::ImagingSnapshot,
    /// 与快照引用一一对应的已绑定输入；执行侧只消费这里的值。
    pub inputs: Vec<Arc<lumicraft_core::BoundInput>>,
    /// C13：随票持有的已核验 LUT（表、摘要与租约的共享持有者）；执行侧不查本机索引。
    pub local_lut: Vec<lumicraft_core::VerifiedLut>,
    /// BR03：分析代次与随票持有的结果租约；正式预览恒为 `None`。
    pub analysis: Option<(u64, Arc<BudgetLease>)>,
    /// C14：随票持有的确认人物覆盖与驻留租约；执行侧只认这里的附件。
    pub person: Option<crate::person::PersonAttachment>,
    /// C15：随票持有的确认皮肤精修；执行侧只认这里的附件。
    pub skin: Option<crate::archive::SkinAttachment>,
    /// C17：随票持有的确认美妆；执行侧只认这里的附件。
    pub makeup: Option<crate::archive::MakeupAttachment>,
    /// C16：随票持有的确认形变；执行侧只认这里的附件。
    pub warp: Option<crate::warp::WarpAttachment>,
    /// C18：随票持有的主体／天空覆盖；执行侧只认这里的附件。
    pub auto: Option<crate::auto_mask::AutoAttachment>,
    /// V3-11：随票持有的固定范围对象绑定；执行侧据此注入蒙版求值器。
    pub ranges: Vec<lumicraft_core::RangeBinding>,
    /// V3-15：随票持有的逐人精修绑定；单项/整人对照在请求时冻结对应旁路，执行侧只认这里。
    pub portrait: Option<lumicraft_core::PortraitBinding>,
    /// C21：随票持有的确认深度附件；执行侧只认这里的附件。
    pub lens: Option<crate::lens::LensAttachment>,
    /// V4-15/4：候选预览随票持有的临时景深附件（不写档库）；执行侧优先于按方案解析。
    pub photo_blur_depth: Option<crate::lens::PhotoBlurDepthAttachment>,
    /// BR03：请求时冻结的规范蒙版；执行侧据此重建同一份带绑定计划。
    pub analysis_binding: Option<lumicraft_core::AnalysisBinding>,
    /// V3-03/3.4：发起时冻结的送显目标与显示环境代次。不进成像身份/缓存键，
    /// 只决定出帧末端的 SDR 变换并写进帧元数据，供前端按代次接纳。
    pub display_target: crate::frame::DisplayTarget,
    pub display_generation: u64,
    /// 原生直出显示色域（0=sRGB,1=Display P3）；None 时交付 RGBA8 字节。
    pub native_color_space: Option<i32>,
    /// V4-12/10：按需工作图曝光/色域诊断选项（默认关闭，不进成像身份）。
    pub diagnostics: crate::diagnostics::DiagnosticSelection,
}

impl PreviewTask {
    /// 本机取证：仅从票内已解析附件重建计划身份，不执行或重新取帧。
    #[doc(hidden)]
    #[must_use]
    pub fn imaging_identity_for_evidence(&self) -> Option<String> {
        let plan = lumicraft_core::RenderPlan::compile_with_ranges(
            &self.snapshot,
            self.target,
            &self.inputs,
            self.person.as_ref().map(|attachment| &attachment.binding),
            Some(self.local_lut.as_slice()),
            self.skin.as_ref().map(|attachment| &attachment.binding),
            self.warp.as_ref().map(|attachment| &attachment.binding),
            self.makeup.as_ref().map(|attachment| &attachment.binding),
            self.auto
                .as_ref()
                .map_or(&[][..], |attachment| attachment.bindings.as_slice()),
            None,
            None,
            &self.ranges,
        )
        .ok()?;
        (plan.plan_id == self.plan_id).then_some(plan.imaging_id)
    }
}

impl PartialEq for PreviewTask {
    fn eq(&self, other: &Self) -> bool {
        self.token == other.token
            && self.seq == other.seq
            && self.identity == other.identity
            && self.plan_id == other.plan_id
            && self.target == other.target
            && self.snapshot == other.snapshot
            && self.inputs == other.inputs
            && self.photo_blur_depth == other.photo_blur_depth
            && self.analysis.as_ref().map(|(g, _)| *g) == other.analysis.as_ref().map(|(g, _)| *g)
            && self.diagnostics == other.diagnostics
    }
}

#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub token: u64,
    pub seq: u64,
    pub identity: PreviewIdentity,
    pub plan_id: String,
    pub pixels: Srgb8,
    /// 像素缓冲的实际占用：随帧的**最后一个持有者**归还。
    pub lease: Option<Arc<BudgetLease>>,
    pub(crate) lens_receipt: Option<crate::lens::LensReceipt>,
    /// V3-03/3.4：本帧的送显目标与显示环境代次（从冻结的票透传）。
    pub display_target: crate::frame::DisplayTarget,
    pub display_generation: u64,
    /// V3-08：本帧工作图的直方图统计（有界采样）。辅助数据，缺失时前端显示待更新。
    pub histogram: Option<lumicraft_core::HistogramStats>,
    /// V4-12/10：按需工作图曝光/色域诊断（警示位图与统计）；关闭时为 `None`。
    pub diagnostics: Option<crate::diagnostics::DiagnosticMask>,
    pub edr_pixels: Option<crate::edr_view::EdrPixels>,
    /// 原生直出显示纹理（GPU，RGBA8Unorm）；存在时 `pixels.rgba` 为空。
    pub native: Option<crate::preview_metal::NativeTexture>,
    /// HDR 快路的原生 EDR 显示纹理（RGBA16Float，已按 headroom 映射并预乘 alpha）。
    pub edr_native: Option<crate::preview_metal::NativeTexture>,
}

impl PartialEq for PreviewFrame {
    fn eq(&self, other: &Self) -> bool {
        self.token == other.token
            && self.seq == other.seq
            && self.identity == other.identity
            && self.plan_id == other.plan_id
            && self.pixels == other.pixels
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    StaleSource,
    StaleView,
    StaleViewport,
    StaleEdit,
    StaleSequence,
    UnknownToken,
    Superseded,
    MismatchedFrame,
    /// BR03：分析代次已在执行期间变化，旧绑定的帧不得进入画布。
    StaleAnalysis,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PreviewDecision {
    /// 现在可以开跑。
    Start(PreviewTask),
    /// 已有在途任务，存入待处理槽（旧的待处理被替换，不无限增长）。
    Queue(PreviewTask),
}

// 事件只在一次完成回调里短暂存活，Box 化收益抵不上调用点解引用噪声；
// C06 起票据随快照变大（曲线与颜色混合），变体尺寸差属预期。
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum PreviewEvent {
    FrameAccepted(PreviewFrame),
    Discarded {
        token: u64,
        reason: RejectReason,
    },
    Failed {
        seq: u64,
        code: String,
    },
    /// 在途结束后自动提升待处理槽；调用方接着跑这张票。
    Next(PreviewTask),
}

#[derive(Debug, Default, Clone)]
pub struct PreviewCompletion {
    pub events: Vec<PreviewEvent>,
}

#[derive(Debug, Default)]
pub struct PreviewGate {
    in_flight: Option<PreviewTask>,
    pending: Option<PreviewTask>,
    context: Option<PreviewIdentity>,
    /// 慢绑定开始前登记的请求；入队前必须原子复核它仍是最新。
    prepared: Option<(u64, PreviewIdentity)>,
    latest_seq: u64,
    accepted_seq: u64,
    next_token: u64,
    last_error: Option<(u64, String)>,
}

impl PreviewGate {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 打开新源时清掉旧帧栅栏与待处理槽。在途任务不在这里取消：它完成后会因身份不合被丢弃。
    pub fn reset(&mut self) {
        self.context = None;
        self.latest_seq = 0;
        self.accepted_seq = 0;
        self.pending = None;
        self.last_error = None;
    }

    /// 同步当前视图／编辑代次。所有后续请求都必须与这个上下文一致。
    pub fn observe(&mut self, context: PreviewIdentity) {
        self.context = Some(context);
    }

    /// 采纳一次已发布的视口（服务是唯一权威）：旧在途帧随代次失配过期。
    pub fn publish_view(&mut self, generation: u64, viewport: ViewportSignature) {
        if let Some(context) = self.context.as_mut() {
            context.view_generation = generation;
            context.viewport = viewport;
        }
    }

    /// 换视图（分屏、布局切换等）时推进代次，使在途帧立刻过期。
    pub fn bump_view_generation(&mut self) {
        if let Some(context) = self.context.as_mut() {
            context.view_generation += 1;
        }
    }

    /// 只刷新上下文里的**视图／编辑**两个维度。
    ///
    /// 提交、取消草稿、撤销、重做之后必须调用它：在途帧的 `edit_generation` 是入场时的
    /// 渲染代次，状态一变它就再也不等于当前值，于是被 `StaleEdit` 丢在门口。
    /// 不动 `source_id`／`viewport` 是因为那两个维度仍由下一次请求自己声明。
    pub fn refresh_generations(&mut self, view_generation: u64, edit_generation: u64) {
        if let Some(context) = self.context.as_mut() {
            context.view_generation = view_generation;
            context.edit_generation = edit_generation;
        }
    }

    /// 登记最新请求序号。序号只许前进，避免乱序返回时把旧请求当最新。
    pub fn observe_seq(&mut self, seq: u64) {
        self.latest_seq = self.latest_seq.max(seq);
    }

    /// 慢准备之前登记请求；不推进最新序号，给并发的更新请求留出窗口。
    ///
    /// # Errors
    ///
    /// 当前上下文已变或序号不再前进。
    pub fn begin_prepare(
        &mut self,
        identity: &PreviewIdentity,
        seq: u64,
    ) -> Result<(), ServiceError> {
        if seq <= self.latest_seq {
            return Err(ServiceError::Stale("seq"));
        }
        // 登记即推进上下文：后来的请求取代旧准备，旧结果不能再倒写这份上下文。
        self.observe(identity.clone());
        self.prepared = Some((seq, identity.clone()));
        Ok(())
    }

    /// 入队边界复核：登记、上下文与序号三者仍一致才允许这张票入场。
    #[must_use]
    pub fn finish_prepare(&mut self, identity: &PreviewIdentity, seq: u64) -> bool {
        let matches = self.prepared.as_ref().is_some_and(|prepared| {
            prepared.0 == seq && &prepared.1 == identity && seq > self.latest_seq
        }) && self.context.as_ref() == Some(identity);
        self.prepared = None;
        matches
    }

    #[must_use]
    pub const fn in_flight(&self) -> Option<&PreviewTask> {
        self.in_flight.as_ref()
    }

    #[must_use]
    pub const fn pending(&self) -> Option<&PreviewTask> {
        self.pending.as_ref()
    }

    #[must_use]
    pub const fn last_error(&self) -> Option<&(u64, String)> {
        self.last_error.as_ref()
    }

    /// 这张票是否已被新上下文取代：当前上下文与入场身份不符时，它的帧注定被丢弃。
    ///
    /// 预览据此在源块之间停手，不白算一整帧（设计 D3 的中止检查）。
    #[must_use]
    pub fn is_superseded(&self, task: &PreviewTask) -> bool {
        match self.context.as_ref() {
            None => true,
            Some(current) => {
                if current == &task.identity {
                    return false;
                }
                // V4-05：同一活跃手势、同一取景内，后续补丁不让先前已接纳的候选过期；
                // 手势是否仍有效由服务按账本在停止点与完成点核对。
                if let (Some(scope), Some(current_scope)) =
                    (&task.identity.gesture, &current.gesture)
                {
                    return !(scope.intent == current_scope.intent
                        && current.source_id == task.identity.source_id
                        && current.view_generation == task.identity.view_generation
                        && current.viewport == task.identity.viewport);
                }
                true
            }
        }
    }

    /// 接受一个请求。结果与当前上下文不符时报错，不进入队列。
    ///
    /// # Errors
    ///
    /// 源／视图／视口／编辑代次或序号落后于当前上下文。
    #[allow(clippy::too_many_arguments, reason = "BR03 在既有票契约上追加两项绑定")]
    pub fn request(
        &mut self,
        identity: PreviewIdentity,
        seq: u64,
        plan_id: String,
        target: RenderTarget,
        snapshot: lumicraft_core::ImagingSnapshot,
        inputs: Vec<Arc<lumicraft_core::BoundInput>>,
        analysis: Option<(u64, Arc<BudgetLease>)>,
        analysis_binding: Option<lumicraft_core::AnalysisBinding>,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_with_lut(
            identity,
            seq,
            plan_id,
            target,
            snapshot,
            inputs,
            Vec::new(),
            None,
            None,
            None,
            None,
            analysis,
            analysis_binding,
        )
    }

    /// 同 [`Self::request`]，另把已核验 LUT 与人物绑定冻结进票；执行侧只认票内持有者。
    ///
    /// # Errors
    ///
    /// 源／视图／视口／编辑代次或序号落后于当前上下文。
    #[allow(clippy::too_many_arguments, reason = "票在接纳边界冻结全部绑定")]
    pub fn request_with_lut(
        &mut self,
        identity: PreviewIdentity,
        seq: u64,
        plan_id: String,
        target: RenderTarget,
        snapshot: lumicraft_core::ImagingSnapshot,
        inputs: Vec<Arc<lumicraft_core::BoundInput>>,
        local_lut: Vec<lumicraft_core::VerifiedLut>,
        person: Option<crate::person::PersonAttachment>,
        skin: Option<crate::archive::SkinAttachment>,
        makeup: Option<crate::archive::MakeupAttachment>,
        warp: Option<crate::warp::WarpAttachment>,
        analysis: Option<(u64, Arc<BudgetLease>)>,
        analysis_binding: Option<lumicraft_core::AnalysisBinding>,
    ) -> Result<PreviewDecision, ServiceError> {
        match self.context.as_ref() {
            None => return Err(ServiceError::Stale("source")),
            Some(current) if current != &identity => {
                // V4-05：手势候选允许同一激活/来源/取景下编辑代次前进（已接纳补丁序号不同），
                // 账本核对在准备前后与完成点进行；其余请求仍按身份严格比对。
                let compatible_gesture = identity.gesture.is_some()
                    && current.source_id == identity.source_id
                    && current.view_generation == identity.view_generation
                    && current.viewport == identity.viewport;
                if !compatible_gesture {
                    let reason = if current.source_id != identity.source_id {
                        "source"
                    } else if current.view_generation != identity.view_generation {
                        "view"
                    } else if current.viewport != identity.viewport {
                        "viewport"
                    } else {
                        "edit"
                    };
                    return Err(ServiceError::Stale(reason));
                }
            }
            Some(_) => {}
        }
        if seq <= self.latest_seq {
            return Err(ServiceError::Stale("seq"));
        }
        self.observe_seq(seq);
        self.next_token += 1;
        let task = PreviewTask {
            token: self.next_token,
            seq,
            identity,
            plan_id,
            target,
            snapshot,
            inputs,
            local_lut,
            skin,
            makeup,
            warp,
            analysis,
            analysis_binding,
            person,
            auto: None,
            ranges: Vec::new(),
            portrait: None,
            lens: None,
            photo_blur_depth: None,
            display_target: crate::frame::DisplayTarget::Srgb,
            display_generation: 0,
            native_color_space: None,
            diagnostics: crate::diagnostics::DiagnosticSelection::default(),
        };
        if self.in_flight.is_none() {
            self.in_flight = Some(task.clone());
            Ok(PreviewDecision::Start(task))
        } else {
            self.pending = Some(task.clone());
            Ok(PreviewDecision::Queue(task))
        }
    }

    /// V3-11：给刚入队的预览票挂上固定范围对象绑定。只按序号匹配。
    pub fn bind_range(&mut self, seq: u64, ranges: &[lumicraft_core::RangeBinding]) {
        let attach = |task: &mut PreviewTask| {
            if task.seq == seq {
                task.ranges = ranges.to_vec();
            }
        };
        if let Some(task) = self.in_flight.as_mut() {
            attach(task);
        }
        if let Some(task) = self.pending.as_mut() {
            attach(task);
        }
    }

    /// V3-15：给刚入队的预览票挂上逐人精修绑定。只按序号匹配，不改其他冻结字段。
    pub fn bind_portrait(&mut self, seq: u64, portrait: Option<&lumicraft_core::PortraitBinding>) {
        let attach = |task: &mut PreviewTask| {
            if task.seq == seq {
                task.portrait = portrait.cloned();
            }
        };
        if let Some(task) = self.in_flight.as_mut() {
            attach(task);
        }
        if let Some(task) = self.pending.as_mut() {
            attach(task);
        }
    }

    /// C18：给刚入队的预览票挂上确认自动蒙版。只按序号匹配，不改其他冻结字段。
    pub fn bind_auto(&mut self, seq: u64, auto: Option<&crate::auto_mask::AutoAttachment>) {
        let attach = |task: &mut PreviewTask| {
            if task.seq == seq {
                task.auto = auto.cloned();
            }
        };
        if let Some(task) = self.in_flight.as_mut() {
            attach(task);
        }
        if let Some(task) = self.pending.as_mut() {
            attach(task);
        }
    }

    /// C21：给刚入队的预览票挂上确认深度附件。只按序号匹配，不改其他冻结字段。
    pub fn bind_lens(&mut self, seq: u64, lens: Option<&crate::lens::LensAttachment>) {
        let attach = |task: &mut PreviewTask| {
            if task.seq == seq {
                task.lens = lens.cloned();
            }
        };
        if let Some(task) = self.in_flight.as_mut() {
            attach(task);
        }
        if let Some(task) = self.pending.as_mut() {
            attach(task);
        }
    }

    /// V4-15/4：给刚入队的预览票挂上候选临时景深附件。只按序号匹配，不改其他冻结字段。
    pub fn bind_photo_blur_depth(
        &mut self,
        seq: u64,
        depth: Option<&crate::lens::PhotoBlurDepthAttachment>,
    ) {
        for task in [self.in_flight.as_mut(), self.pending.as_mut()]
            .into_iter()
            .flatten()
        {
            if task.seq == seq {
                task.photo_blur_depth.clone_from(&depth.cloned());
            }
        }
    }

    /// 取回指定票在挂完自动区/深度附件后的最终副本。
    ///
    /// `request_with_lut` 返回的是建票时的克隆；附件若只挂进 gate 内部副本，
    /// 执行端拿到的票会缺绑定并重编出不同计划（C21 冷开预览报 stale.plan）。
    #[must_use]
    pub fn bound_task(&self, seq: u64) -> Option<PreviewTask> {
        self.in_flight
            .as_ref()
            .filter(|task| task.seq == seq)
            .or_else(|| self.pending.as_ref().filter(|task| task.seq == seq))
            .cloned()
    }

    /// C16：给刚入队的预览票挂上确认形变附件。只按序号匹配，不改其他冻结字段。
    pub fn bind_warp(&mut self, seq: u64, warp: Option<&crate::warp::WarpAttachment>) {
        for task in [self.in_flight.as_mut(), self.pending.as_mut()]
            .into_iter()
            .flatten()
        {
            if task.seq == seq {
                task.warp.clone_from(&warp.cloned());
            }
        }
    }

    /// 给刚入队的预览票挂上确认人物附件。只按序号匹配，不改票据的其他冻结字段。
    pub fn bind_person(&mut self, seq: u64, person: Option<&crate::person::PersonAttachment>) {
        for task in [self.in_flight.as_mut(), self.pending.as_mut()]
            .into_iter()
            .flatten()
        {
            if task.seq == seq {
                task.person.clone_from(&person.cloned());
            }
        }
    }

    /// 交付一次执行结果。无论成功失败，只有当前在途票有权改变画布。
    #[must_use]
    pub fn complete(
        &mut self,
        token: u64,
        outcome: Result<PreviewFrame, ServiceError>,
        current_analysis_generation: u64,
    ) -> PreviewCompletion {
        let Some(running) = self.in_flight.take() else {
            return PreviewCompletion {
                events: vec![PreviewEvent::Discarded {
                    token,
                    reason: RejectReason::UnknownToken,
                }],
            };
        };
        if running.token != token {
            // 不是当前在途票：放回原位，旧结果不得顶掉它。
            self.in_flight = Some(running);
            return PreviewCompletion {
                events: vec![PreviewEvent::Discarded {
                    token,
                    reason: RejectReason::Superseded,
                }],
            };
        }
        let mut events = Vec::new();
        let stale_reason = if running
            .analysis
            .as_ref()
            .is_some_and(|(generation, _)| *generation != current_analysis_generation)
        {
            Some(RejectReason::StaleAnalysis)
        } else {
            self.stale_reason(&running)
        };
        match (stale_reason, outcome) {
            (Some(reason), _) => events.push(PreviewEvent::Discarded { token, reason }),
            (None, Err(error)) => {
                let code = error.stable_code();
                self.last_error = Some((running.seq, code.clone()));
                if running.seq >= self.latest_seq {
                    events.push(PreviewEvent::Failed {
                        seq: running.seq,
                        code,
                    });
                } else {
                    events.push(PreviewEvent::Discarded {
                        token,
                        reason: RejectReason::StaleSequence,
                    });
                }
            }
            (None, Ok(frame)) => {
                let matches = frame.token == token
                    && frame.seq == running.seq
                    && frame.identity == running.identity
                    && frame.plan_id == running.plan_id;
                let in_order = frame.seq > self.accepted_seq && frame.seq <= self.latest_seq;
                if matches && in_order {
                    self.accepted_seq = frame.seq;
                    self.last_error = None;
                    events.push(PreviewEvent::FrameAccepted(frame));
                } else {
                    events.push(PreviewEvent::Discarded {
                        token,
                        reason: if in_order {
                            RejectReason::MismatchedFrame
                        } else {
                            RejectReason::StaleSequence
                        },
                    });
                }
            }
        }
        if let Some(next) = self.pending.take() {
            self.in_flight = Some(next.clone());
            events.push(PreviewEvent::Next(next));
        }
        PreviewCompletion { events }
    }

    fn stale_reason(&self, task: &PreviewTask) -> Option<RejectReason> {
        let Some(current) = self.context.as_ref() else {
            return Some(RejectReason::StaleSource);
        };
        if current.source_id != task.identity.source_id {
            Some(RejectReason::StaleSource)
        } else if current.view_generation != task.identity.view_generation {
            Some(RejectReason::StaleView)
        } else if current.viewport != task.identity.viewport {
            Some(RejectReason::StaleViewport)
        } else if let (Some(scope), Some(current_scope)) =
            (&task.identity.gesture, &current.gesture)
        {
            // 同一活跃手势的候选在门禁层放行；账本核对在服务完成点进行。
            if scope.intent == current_scope.intent {
                None
            } else {
                Some(RejectReason::StaleEdit)
            }
        } else if current.edit_generation != task.identity.edit_generation {
            Some(RejectReason::StaleEdit)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::manual_let_else)]

    use super::*;

    /// 票据现在自带冻结的成像输入，测试里给一份最小快照。
    fn snap() -> lumicraft_core::ImagingSnapshot {
        lumicraft_core::ImagingSnapshot {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            source: lumicraft_core::SourceIdentity::new("0".repeat(64)),
            source_kind: lumicraft_core::SourceKind::Ordinary,
            params: lumicraft_core::ParamSet::new(),
            crop: None,
            local_regions: Vec::new(),
            framing: lumicraft_core::Framing::NEUTRAL,
            curves: lumicraft_core::Curves::default(),
            color_mix: lumicraft_core::ColorMix::default(),
            external_refs: Vec::new(),
            local_lut: None,
            lut_stack: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            raw_develop: None,
            versions: lumicraft_core::ImageVersions {
                engine: "0.1.0".into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "1".into(),
            },
            revision: 0,
            repair_spots: Vec::new(),
        }
    }

    fn viewport(w: u32) -> ViewportSignature {
        ViewportSignature {
            width: w,
            height: 100,
            dpr_milli: 2000,
            pan_x: 0,
            pan_y: 0,
        }
    }

    fn context(view: u64, width: u32, edit: u64) -> PreviewIdentity {
        PreviewIdentity {
            source_id: "sha256:abc#png".to_string(),
            view_generation: view,
            viewport: viewport(width),
            edit_generation: edit,
            gesture: None,
            observation: Observation::After.identity_key(),
        }
    }

    fn frame(task: &PreviewTask) -> PreviewFrame {
        PreviewFrame {
            token: task.token,
            seq: task.seq,
            identity: task.identity.clone(),
            plan_id: task.plan_id.clone(),
            pixels: Srgb8 {
                width: 2,
                height: 2,
                rgba: vec![0; 16],
                opaque: true,
            },
            lease: None,
            lens_receipt: None,
            display_target: task.display_target,
            display_generation: task.display_generation,
            histogram: None,
            diagnostics: None,
            edr_pixels: None,
            native: None,
            edr_native: None,
        }
    }

    #[test]
    fn one_in_flight_one_replacable_pending() {
        let mut gate = PreviewGate::new();
        gate.reset();
        gate.observe(context(1, 100, 1));
        let a = match gate.request(
            context(1, 100, 1),
            1,
            "pa".into(),
            RenderTarget::Full,
            snap(),
            Vec::new(),
            None,
            None,
        ) {
            Ok(PreviewDecision::Start(t)) => t,
            _ => panic!("首个请求必须开跑"),
        };
        let b = match gate.request(
            context(1, 100, 1),
            2,
            "pb".into(),
            RenderTarget::Full,
            snap(),
            Vec::new(),
            None,
            None,
        ) {
            Ok(PreviewDecision::Queue(t)) => t,
            _ => panic!("第二个请求进待处理槽"),
        };
        let c = match gate.request(
            context(1, 100, 1),
            3,
            "pc".into(),
            RenderTarget::Full,
            snap(),
            Vec::new(),
            None,
            None,
        ) {
            Ok(PreviewDecision::Queue(t)) => t,
            _ => panic!("第三个请求替换待处理槽"),
        };
        assert_eq!(gate.pending().map(|t| t.seq), Some(3));
        assert_ne!(b.token, c.token);
        let done = gate.complete(a.token, Ok(frame(&a)), 0);
        assert_eq!(
            done.events,
            vec![
                PreviewEvent::FrameAccepted(frame(&a)),
                PreviewEvent::Next(c.clone()),
            ]
        );
        assert_eq!(gate.in_flight().map(|t| t.seq), Some(3));
    }

    #[test]
    fn stale_frames_and_errors_never_overwrite_the_canvas() {
        let mut gate = PreviewGate::new();
        gate.reset();
        gate.observe(context(1, 100, 1));
        let old = match gate.request(
            context(1, 100, 1),
            1,
            "p".into(),
            RenderTarget::Full,
            snap(),
            Vec::new(),
            None,
            None,
        ) {
            Ok(PreviewDecision::Start(t)) => t,
            _ => panic!(),
        };
        // 视口变了：同一个 token 的旧帧必须被丢掉，而且不能提升待处理槽
        gate.observe(context(1, 200, 1));
        let done = gate.complete(old.token, Ok(frame(&old)), 0);
        assert_eq!(
            done.events,
            vec![PreviewEvent::Discarded {
                token: old.token,
                reason: RejectReason::StaleViewport
            }]
        );
        assert!(gate.in_flight().is_none());
        assert!(gate.last_error().is_none());

        let last = match gate.request(
            context(1, 200, 1),
            2,
            "p2".into(),
            RenderTarget::Full,
            snap(),
            Vec::new(),
            None,
            None,
        ) {
            Ok(PreviewDecision::Start(t)) => t,
            _ => panic!(),
        };
        let done = gate.complete(last.token, Err(ServiceError::Budget("preview_frame")), 0);
        assert_eq!(
            done.events,
            vec![PreviewEvent::Failed {
                seq: 2,
                code: "service.budget.preview_frame".to_string()
            }]
        );
        assert_eq!(gate.last_error().map(|(seq, _)| *seq), Some(2));
        // 恢复：下一次请求仍可开跑
        assert!(matches!(
            gate.request(
                context(1, 200, 1),
                3,
                "p3".into(),
                RenderTarget::Full,
                snap(),
                Vec::new(),
                None,
                None
            ),
            Ok(PreviewDecision::Start(_))
        ));
    }

    #[test]
    fn old_token_cannot_displace_the_running_task() {
        let mut gate = PreviewGate::new();
        gate.reset();
        gate.observe(context(1, 100, 1));
        let t = match gate.request(
            context(1, 100, 1),
            1,
            "p".into(),
            RenderTarget::Full,
            snap(),
            Vec::new(),
            None,
            None,
        ) {
            Ok(PreviewDecision::Start(t)) => t,
            _ => panic!(),
        };
        let done = gate.complete(t.token.wrapping_sub(1), Ok(frame(&t)), 0);
        assert_eq!(
            done.events,
            vec![PreviewEvent::Discarded {
                token: t.token.wrapping_sub(1),
                reason: RejectReason::Superseded
            }]
        );
        assert_eq!(gate.in_flight().map(|x| x.token), Some(t.token));
    }

    #[test]
    fn newer_intermediate_frame_is_accepted_within_latest_request() {
        let mut gate = PreviewGate::new();
        gate.reset();
        gate.observe(context(1, 100, 1));
        let t = match gate.request(
            context(1, 100, 1),
            1,
            "p".into(),
            RenderTarget::Full,
            snap(),
            Vec::new(),
            None,
            None,
        ) {
            Ok(PreviewDecision::Start(t)) => t,
            _ => panic!(),
        };
        gate.observe_seq(3); // 期间又来了 seq=2、3
        let done = gate.complete(t.token, Ok(frame(&t)), 0);
        assert!(matches!(
            done.events.as_slice(),
            [PreviewEvent::FrameAccepted(_)]
        ));
    }
}

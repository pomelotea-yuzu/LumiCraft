//! 成像快照与渲染计划（任务 4.1）。
//!
//! 设计稿 §4 的分工在这里被钉成类型：**快照只描述"这张图被修成什么样"，目标只描述
//! "这一次要交付多大一片"**。视口尺寸、区域、DPR 一律留在目标侧，不进编辑状态——否则
//! 同一个编辑会因为窗口拖拽产生新快照，缓存与存档都会被拖成无意义的分叉。
//!
//! 两层身份：
//! - [`ImagingSnapshot::imaging_id`]：源内容 + 参数 + 源类型 + 四个版本标记。
//!   同一快照请求 100% 裁片与全尺寸成片时，这个值**必须相同**（V11 的断言对象）。
//! - [`RenderPlan::plan_id`]：再叠上执行目标。目标不同 ⇒ 值不同。
//!
//! 摘要用带长度前缀的 FNV-1a，是**可对照身份**而不是防篡改指纹：它只需要做到
//! "输入变了就一定能看出来、输入没变就一定相同"，不承诺抗碰撞。

use std::sync::Arc;

use crate::analysis::{
    AnalysisBinding, AnalysisError, AnalysisRequestKey, PersonMaskBinding, extend_canonical,
    extend_person_canonical,
};
use crate::composite::{CompositeBinding, CompositeError, extend_composite_canonical};
use crate::document::{ColorMix, CropRect, CurveChannel, Curves, Framing, HueBand};
use crate::external::{
    BoundInput, ExternalError, ExternalRef, InputSlot, SUPPORTED_INTERPRETATIONS, SampleTable,
};
use crate::geometry::{Extent, FrameGeometry};
use crate::grid::PixelRegion;
use crate::local::LocalRegion;
use crate::lut::{LocalLutBinding, LocalLutRef, LutError, VerifiedLut};
use crate::makeup::extend_makeup_canonical;
use crate::param::{ParamSet, ParamValue, SourceKind};
use crate::skin::extend_skin_canonical;
use crate::warp::extend_warp_canonical;

/// 已核对源内容的摘要身份。由 `lumicraft-io` 在字节进、SHA-256 算完之后交进来，
/// core 自己从不打开文件——这条边界让"按计划重开路径"在类型上不可能出现。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceIdentity(String);

impl SourceIdentity {
    #[must_use]
    pub fn new(hex: impl Into<String>) -> Self {
        Self(hex.into())
    }

    #[must_use]
    pub fn as_hex(&self) -> &str {
        &self.0
    }

    /// 日志／IPC 用的短标识，不含路径也不含完整摘要。
    #[must_use]
    pub fn short_label(&self) -> String {
        self.0.chars().take(12).collect()
    }
}

/// 版本标记（选型 §7）：四项互相独立，任一变化都要能在身份上区分出来。
///
/// 存档里带这份标记（C04 任务 1.3）：成像语义变了就必须能在读档时区分出来，
/// 不能拿旧文档配新语义渲染。
///
/// 这是 I/O 与核心共用的唯一定义：`lumicraft-io::VersionTags` 是本类型的别名，
/// 免得两处各写一份字段然后悄悄漂移。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImageVersions {
    /// 成像语义／参数映射变化（含 `exposure.ev` 基准变更）。
    pub engine: String,
    /// 方向、色彩声明分流、RAW 判定的解释策略变化。
    pub source_interpretation: String,
    /// RAW 参数映射表版本；非 RAW 源为 `None`。
    pub raw_mapping: Option<String>,
    /// 编码器固定设置与输出标记变化。
    pub codec_policy: String,
}

impl ImageVersions {
    /// 本构建接受的完整版本组：engine 0.1.0（C04）、0.2.0（C05）、0.3.0（C06）、
    /// 0.4.0（C07）或 0.5.0（C08），解释与编码策略固定，RAW 映射只允许空或 "1"。
    ///
    /// 只回答"这组版本标记本身能不能读"，schema 与 engine 的配对由
    /// [`Self::accepts_document_schema`] 判。
    #[must_use]
    pub fn is_supported_group(&self) -> bool {
        matches!(
            self.engine.as_str(),
            crate::LEGACY_ENGINE_VERSION
                | crate::C05_ENGINE_VERSION
                | crate::C06_ENGINE_VERSION
                | crate::PREVIOUS_ENGINE_VERSION
                | crate::ENGINE_VERSION
                | crate::LUT_ENGINE_VERSION
                | crate::PERSON_ENGINE_VERSION
                | crate::SKIN_ENGINE_VERSION
                | crate::WARP_ENGINE_VERSION
        ) && self.source_interpretation == "1"
            && self.codec_policy == "2"
            && matches!(self.raw_mapping.as_deref(), None | Some("1"))
    }

    /// 文档 schema 与成像版本的合法组合（设计 §D3）。
    ///
    /// - schema 1（C04／C05）：engine 0.1.0 或 0.2.0；
    /// - schema 2（C06）：engine 0.3.0；
    /// - schema 3（C07）：engine 0.4.0；
    /// - schema 4（C08）：engine 0.5.0；
    /// - schema 5–8（C13/C14/C15/C16）：LUT、人物、皮肤和形变分别匹配各自的版本。
    ///
    /// schema 9（C17）只标记美妆槽；混搭一律拒绝，不做"照着新语义猜"。
    /// 混搭（旧文档配新引擎、或新文档配旧引擎）一律拒绝，不做"照着新语义猜"。
    #[must_use]
    pub fn accepts_document_schema(&self, schema: u32) -> bool {
        match schema {
            crate::document::LEGACY_DOCUMENT_SCHEMA_VERSION => matches!(
                self.engine.as_str(),
                crate::LEGACY_ENGINE_VERSION | crate::C05_ENGINE_VERSION
            ),
            crate::document::C06_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::C06_ENGINE_VERSION
            }
            crate::document::PREVIOUS_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::PREVIOUS_ENGINE_VERSION
            }
            crate::DOCUMENT_SCHEMA_VERSION => self.engine == crate::ENGINE_VERSION,
            crate::document::LUT_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::LUT_ENGINE_VERSION
            }
            crate::document::PERSON_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::PERSON_ENGINE_VERSION
            }
            crate::document::SKIN_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::SKIN_ENGINE_VERSION
            }
            crate::document::WARP_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::WARP_ENGINE_VERSION
            }
            crate::document::MAKEUP_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::MAKEUP_ENGINE_VERSION
            }
            _ => false,
        }
    }

    /// 按**实际待写文档**派生存档版本组：只有 engine 标签随槽变化，其余沿用基础组。
    ///
    /// 存档标签与成像身份分开：成像与显影仍按基础语义计算，LUT 步骤另行追加身份。
    #[must_use]
    pub fn for_document(&self, document: &crate::EditDocument) -> Self {
        let mut versions = self.clone();
        versions.engine =
            if document.makeup.is_some() {
                crate::MAKEUP_ENGINE_VERSION.to_string()
            } else if document.warp.is_some() {
                crate::WARP_ENGINE_VERSION.to_string()
            } else if document.skin.is_some() {
                crate::SKIN_ENGINE_VERSION.to_string()
            } else if document.local_regions.iter().any(|region| {
                matches!(region.geometry, crate::local::RegionGeometry::Person { .. })
            }) {
                crate::PERSON_ENGINE_VERSION.to_string()
            } else if document.local_lut.is_some() {
                crate::LUT_ENGINE_VERSION.to_string()
            } else {
                crate::ENGINE_VERSION.to_string()
            };
        versions
    }

    /// C04 旧标签：文档只允许三个旧 key，普通图白平衡只能为零或缺席。
    #[must_use]
    pub fn is_legacy_engine(&self) -> bool {
        self.engine == crate::LEGACY_ENGINE_VERSION
    }
}

/// 一次成像的输入契约。**不含**任何目标几何。
///
/// C04 把构图与局部调整也变成成像事实：`crop`／`gradient` 进 `imaging_id`（改一刀就是
/// 另一张成片），但**不进** [`ImagingSnapshot::develop_key`]（显影工作图的缓存键）——
/// 裁剪不该重跑 RAW 显影，局部渐变也不该污染缓存像素。
#[derive(Debug, Clone, PartialEq)]
pub struct ImagingSnapshot {
    pub source: SourceIdentity,
    pub source_kind: SourceKind,
    /// 已提交的有效调整值。顺序无关（内部按 key 有序）。
    pub params: ParamSet,
    /// 成片裁框：构图网格 **G** 上的整数半开区间（C06 起是 G，不再是源网格）。
    ///
    /// `None` 只在零细转时表示整个 G（C05 的语义原样保留）；非零细转缺框是非法文档，
    /// 只有构图工具的查看视图会临时用 `None` 表示"看完整 G"。
    pub crop: Option<CropRect>,
    /// 局部选区表；空表示无局部调整。几何始终在源网格 S。
    pub local_regions: Vec<LocalRegion>,
    /// 修补点表；空表示无修补。几何始终在源网格 S（C08）。
    pub repair_spots: Vec<crate::repair::RepairSpot>,
    /// 构图角：四分之一转与细转（C06）。
    pub framing: Framing,
    /// 四条点曲线；全中性表示不调（C06）。
    pub curves: Curves,
    /// 八色域颜色混合；全中性表示不调（C06）。
    pub color_mix: ColorMix,
    /// 本编辑引用的外部输入。生产快照恒为空；由服务在捕获点从已验证引用附加。
    /// 进成像／计划身份，不进显影缓存键。
    pub external_refs: Vec<ExternalRef>,
    /// C13：文档里的本地 LUT 槽（引用 + 解释 + 强度）。
    ///
    /// 不进 [`ImagingSnapshot::canonical`] 与 [`ImagingSnapshot::canonical_develop`]：
    /// 只有已核验附件编成步骤后，才由配方在下游身份里追加算子版本、解释、规范内容与强度。
    pub local_lut: Option<LocalLutRef>,
    pub versions: ImageVersions,
    /// 提交代次：只用于把在途任务与其输入对上（V14、5.3），
    /// **不进** [`ImagingSnapshot::imaging_id`]——同一组值换个代次不该改观感。
    pub revision: u64,
    /// 仅测试可构造的合成色彩步骤：用于证明扩展阶段真的经过共享编译与目标分派。
    /// 不进任何身份、不进存档，也不向产品暴露入口。
    #[cfg(test)]
    pub(crate) synthetic_probe: Option<f32>,
}

/// 交付目标。尺寸都是**物理像素**，DPR 在调用方折算完就丢掉，不留进计划。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderTarget {
    /// 全尺寸成片（导出走这条）。
    Full,
    /// 适窗预览：缩到给定的物理像素框内。
    Fit { width: u32, height: u32 },
    /// 100% 物理像素裁片：半开区间，与工作图网格一致。
    Region(PixelRegion),
}

/// 目标自身不合法（与图像边界无关的那部分）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetError {
    /// 宽或高为 0。
    Empty,
    /// 起点或右下角越出 `u32` 可表达范围（区域按图像边界另判）。
    Overflow,
}

impl RenderTarget {
    /// 输出缓冲的像素尺寸；`Full` 需要实际工作图才能定，故返回 `None`。
    #[must_use]
    pub const fn size(self) -> Option<(u32, u32)> {
        match self {
            Self::Full => None,
            Self::Fit { width, height } => Some((width, height)),
            Self::Region(r) => Some((r.width, r.height)),
        }
    }

    /// 目标侧的内在校验。是否越出图像边界要等拿到工作图再判（任务 4.2、V12）。
    ///
    /// # Errors
    ///
    /// 宽高为 0 或坐标相加溢出。
    pub fn validate(&self) -> Result<(), TargetError> {
        match self {
            Self::Full => Ok(()),
            Self::Fit { width, height } => {
                if *width == 0 || *height == 0 {
                    return Err(TargetError::Empty);
                }
                u64::from(*width)
                    .checked_mul(u64::from(*height))
                    .ok_or(TargetError::Overflow)?;
                Ok(())
            }
            Self::Region(r) => {
                if r.width == 0 || r.height == 0 {
                    return Err(TargetError::Empty);
                }
                r.x.checked_add(r.width).ok_or(TargetError::Overflow)?;
                r.y.checked_add(r.height).ok_or(TargetError::Overflow)?;
                Ok(())
            }
        }
    }
}

/// 成像侧的一个步骤。目标侧的取片／缩放由 4.2 追加，只进 `plan_id` 不进这里。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanStep {
    /// 普通图：已核对字节 → 规范化工作图（色彩分流 + 方向至多一次）。
    NormalizeInput,
    /// RAW：已核对字节 → 显影工作图。曝光与两轴偏移都在显影里生效，
    /// 因此 RAW **不会**再出现 [`PlanStep::WorkingLinearGain`]（3.5 的规则）。
    DevelopRaw {
        ev: f32,
        temperature_offset: f32,
        tint_offset: f32,
    },
    /// 普通图工作图上的一次线性增益。
    WorkingLinearGain { ev: f32 },
    /// 普通图白平衡：在**一次 EV 之后**的校色，不进入 RAW 显影参数。
    OrdinaryWhiteBalance {
        temperature_offset: f32,
        tint_offset: f32,
    },
    /// 五个光调：共用入口 Y 求和后一次乘到 RGB。
    LightAdjustments(LightAdjustments),
    /// 中灰反差：在光调之后按本步骤入口 `Y` 与 `.18` 的距离乘一次增益。
    ContrastAdjustment(ContrastAdjustment),
    /// 自然饱和度：保留 `Y`，低饱和区域增益更大。
    VibranceAdjustment(VibranceAdjustment),
    /// 统一饱和度：保留 `Y` 的等比色度增益。
    SaturationAdjustment(SaturationAdjustment),
    /// 修补点：按源坐标足迹取样并柔和融合（C08）。在既有全图点算子之后、降噪之前。
    RepairSpots,
    /// 降噪：固定小窗的保边平滑（C08）。在修补之后、去雾之前。
    Denoise { amount: f32 },
    /// 去雾：源块邻域，按局部暗通道均值压回雾幕。
    Dehaze { amount: f32 },
    /// 清晰度：中频带 `B_2(Y)−B_12(Y)`。
    Clarity { amount: f32 },
    /// 纹理：细尺度 `Y−B_2(Y)`。
    Texture { amount: f32 },
    /// 锐化：小半径亮度残差（C08）。在质感之后、曲线之前。
    Sharpen { amount: f32 },
    /// C15：限域点祛瑕 → 保纹理柔肤 → 肤色。固定在 C08 源阶段后、曲线／LUT 前。
    SkinRefinement,
    /// C17：源网格上的唇色→腮红限域上色，固定在 C15 肤质之后、曲线／LUT 之前。
    Makeup,
    /// C16：离散 W 网格上的逆形变取样（先手动、后自动），在源网格算子之后、
    /// 构图取样之前。无生效形变时不出现。
    GeometricWarp,
    /// **显影后**的局部调整：按源坐标权重在线性工作 RGB 上乘 `2^(Σ w×指数)`，alpha 不变。
    ///
    /// 它不算第二次全局曝光（`touches_exposure` 仍为 false）：全局 EV 的"只调一次"审计
    /// 与局部增益是两件事，混在一起会让 RAW 分流规则失去意义。
    LocalAdjustments,
    /// 四条点曲线（C06）。在质感之后、颜色混合与局部增益之前。
    Curves,
    /// 类型化复合步骤（C30）：曲线后、混色前消费立方表／辅助图／覆盖度。
    /// 只在显式复合绑定编译时出现；无绑定时旧路径完全不变。
    Composite,
    /// 单段 3D LUT 步骤（C13）：曲线后、混色前，编码 → 查表 → 解码 → 线性混合。
    /// 只在文档槽为非零强度且交来已核验附件时出现。
    LocalLut,
    /// 八色域颜色混合（C06）。与曲线同一处，曲线在前。
    ColorMix,
    /// 外部样点表：曲线之后、颜色混合之前，只消费票内已绑定的规范内容。
    ExternalSample { slot: InputSlot },
    /// 构图取样：四分之一转与细转（C06）。出现在局部之前的所有步骤之后、裁剪之前。
    Framing,
    /// 裁剪成片网格。出现在局部调整之后、取样／输出之前（顺序语义见设计 §3）。
    Crop,
    /// 测试专用：曲线之后、颜色混合之前的非中性色彩步骤。生产构建没有这个变体。
    #[cfg(test)]
    SyntheticProbe { gain: f32 },
}

impl PlanStep {
    /// 阶段名，用于 6.3 的阶段追踪与 V08 的"只调一次"审计。
    #[must_use]
    pub const fn stage(self) -> &'static str {
        match self {
            Self::NormalizeInput => "io.normalize",
            Self::DevelopRaw { .. } => "raw.develop",
            Self::WorkingLinearGain { .. } => "working.linear_gain",
            Self::OrdinaryWhiteBalance { .. } => "working.white_balance",
            Self::LightAdjustments(_) => "working.light",
            Self::ContrastAdjustment(_) => "working.contrast",
            Self::VibranceAdjustment(_) => "working.vibrance",
            Self::SaturationAdjustment(_) => "working.saturation",
            Self::RepairSpots => "working.repair",
            Self::Denoise { .. } => "working.denoise",
            Self::Dehaze { .. } => "working.dehaze",
            Self::Clarity { .. } => "working.clarity",
            Self::Texture { .. } => "working.texture",
            Self::Sharpen { .. } => "working.sharpen",
            Self::SkinRefinement => "working.skin_refinement",
            Self::Makeup => "working.makeup",
            Self::GeometricWarp => "working.geometric_warp",
            Self::LocalAdjustments => "working.local_adjustments",
            Self::Curves => "working.curves",
            Self::Composite => "working.composite",
            Self::LocalLut => "working.local_lut",
            Self::ColorMix => "working.color_mix",
            Self::ExternalSample { .. } => "working.external_sample",
            Self::Framing => "compose.framing",
            Self::Crop => "compose.crop",
            #[cfg(test)]
            Self::SyntheticProbe { .. } => "test.synthetic_probe",
        }
    }
}

/// 算子的输入足迹类别（C30 D4）。未知足迹不得当作逐点处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FootprintKind {
    /// 逐像素，无邻域依赖。
    PerPixel,
    /// 有限邻域：按源块足迹取样。
    FiniteNeighborhood,
    /// 坐标回投：按目标像素中心反查源点。
    Reprojection,
    /// 全局依赖，不能安全裁小。
    Global,
    /// 外部绑定结果，仅消费票内已核对内容。
    External,
    /// 源解释／显影阶段，在 I/O 侧完成。
    Source,
}

/// 一个注册算子的类型化契约：编译器与执行点都按它取值，不另建诊断表。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepContract {
    /// 阶段名（与既有诊断一致）。
    pub stage: &'static str,
    /// 算子语义版本，随实现变化递增。
    pub version: u32,
    /// 输入／输出域（工作线性 sRGB 非预乘 f32 RGBA）。
    pub domain: &'static str,
    /// 源分支：普通图、RAW 或两者皆可。
    pub source_branch: &'static str,
    /// 依赖角色；无依赖为 `none`。
    pub dependency: &'static str,
    /// 输入足迹类别。
    pub footprint: FootprintKind,
    /// 是否使用执行侧临时量／scratch。
    pub uses_temp: bool,
    /// 取消边界：源块之间可中止则 `block`，否则 `atomic`。
    pub cancel_boundary: &'static str,
}

impl PlanStep {
    /// 本步骤的注册契约。阶段名沿用 `stage()`，保证诊断与执行同源。
    #[must_use]
    pub const fn contract(self) -> StepContract {
        let domain = "working.linear.rgba.f32";
        let (dependency, footprint, uses_temp, cancel) = match self {
            Self::NormalizeInput => ("none", FootprintKind::Source, false, "atomic"),
            Self::DevelopRaw { .. } => ("none", FootprintKind::Source, true, "atomic"),
            Self::WorkingLinearGain { .. }
            | Self::OrdinaryWhiteBalance { .. }
            | Self::LightAdjustments(_)
            | Self::ContrastAdjustment(_)
            | Self::VibranceAdjustment(_)
            | Self::SaturationAdjustment(_) => ("none", FootprintKind::PerPixel, false, "block"),
            Self::RepairSpots => ("none", FootprintKind::FiniteNeighborhood, true, "block"),
            Self::Denoise { .. }
            | Self::Dehaze { .. }
            | Self::Clarity { .. }
            | Self::Texture { .. }
            | Self::Sharpen { .. } => ("none", FootprintKind::FiniteNeighborhood, true, "block"),
            Self::SkinRefinement => (
                "skin.coverage+person",
                FootprintKind::FiniteNeighborhood,
                true,
                "block",
            ),
            Self::Makeup => ("makeup.coverage", FootprintKind::PerPixel, false, "block"),
            Self::GeometricWarp => (
                "warp.object",
                FootprintKind::FiniteNeighborhood,
                true,
                "block",
            ),
            Self::LocalAdjustments => ("none", FootprintKind::PerPixel, false, "block"),
            Self::Curves => ("none", FootprintKind::PerPixel, false, "block"),
            Self::Composite => (
                "composite.lut+aux+coverage",
                FootprintKind::PerPixel,
                false,
                "block",
            ),
            Self::LocalLut => ("local_lut.cube", FootprintKind::PerPixel, false, "block"),
            Self::ColorMix => ("none", FootprintKind::PerPixel, false, "block"),
            Self::ExternalSample { .. } => (
                "external.sample_table",
                FootprintKind::External,
                false,
                "block",
            ),
            Self::Framing => ("none", FootprintKind::Reprojection, true, "block"),
            Self::Crop => ("none", FootprintKind::PerPixel, false, "atomic"),
            #[cfg(test)]
            Self::SyntheticProbe { .. } => ("none", FootprintKind::PerPixel, false, "block"),
        };
        let source_branch = match self {
            Self::NormalizeInput
            | Self::WorkingLinearGain { .. }
            | Self::OrdinaryWhiteBalance { .. } => "ordinary",
            Self::DevelopRaw { .. } => "raw",
            _ => "both",
        };
        StepContract {
            stage: self.stage(),
            version: 1,
            domain,
            source_branch,
            dependency,
            footprint,
            uses_temp,
            cancel_boundary: cancel,
        }
    }
}

/// 注册算子语义版本；任一算子实现语义变化都要递增。
pub const OP_CONTRACT_VERSION: u32 = 1;

/// 编译失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    Target(TargetError),
    /// 外部输入引用或绑定不合法。
    External(ExternalError),
    /// RAW 专用参数被提交给普通图源。
    ParameterNotApplicable(String),
    /// 快照里出现校验表之外的 key。
    UnknownParameter(String),
    /// 版本组与源类型不自洽（普通图持 `raw_mapping`、或 RAW 缺映射版本）。
    InvalidVersionCombination,
    /// BR03：分析结果与其声明的输入／规格不匹配。
    Analysis(AnalysisError),
    /// C30：复合资源／分析绑定的形状、内容或请求键不匹配。
    Composite(CompositeError),
    /// C13：本地 LUT 引用与附件不一致、缺附件或步骤数值非法。
    Lut(LutError),
    /// C16：形变对象非法、不可逆，或绑定与实际源／显影／人物对象不符。
    Warp(crate::WarpError),
}

impl core::fmt::Display for PlanError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Target(TargetError::Empty) => write!(f, "geometry.invalid_region"),
            Self::Target(TargetError::Overflow) => write!(f, "geometry.dimension_overflow"),
            Self::External(error) => write!(f, "external.{error}"),
            // key 是稳定标识，可以进日志；用户数值不进
            Self::ParameterNotApplicable(k) => write!(f, "param.unsupported_for_source ({k})"),
            Self::UnknownParameter(k) => write!(f, "param.unknown_key ({k})"),
            Self::InvalidVersionCombination => write!(f, "plan.invalid_version_combination"),
            Self::Analysis(error) => write!(f, "analysis.{error}"),
            Self::Composite(error) => write!(f, "composite.{error}"),
            Self::Lut(error) => write!(f, "{error}"),
            Self::Warp(error) => write!(f, "warp.{error}"),
        }
    }
}

impl std::error::Error for PlanError {}

fn kind_str(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Ordinary => "ordinary",
        SourceKind::Raw => "raw",
    }
}

/// 显影阶段真正消费的上游带值输入；缓存键与 I/O 必须共用这一份。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DevelopInputs {
    pub exposure_ev: f32,
    /// RAW 显影轴；普通图恒为 0（普通图颜色偏移不在显影阶段消费）。
    pub temperature: f32,
    pub tint: f32,
}

/// 真正进入显影工作图的上游参数。颜色偏移与其余项在显影之后执行。
fn develop_param_keys(kind: SourceKind) -> &'static [&'static str] {
    match kind {
        SourceKind::Ordinary => &["exposure.ev"],
        SourceKind::Raw => &["exposure.ev", "color.temperature", "color.tint"],
    }
}

impl ImagingSnapshot {
    /// 从快照一次性取出上游带值输入，避免 I/O 与缓存各从参数表推导一遍。
    #[must_use]
    pub fn develop_inputs(&self) -> DevelopInputs {
        let fetch = |key: &str| {
            self.params
                .iter()
                .find(|(k, _)| *k == key)
                .and_then(|(_, v)| v.as_f32())
                .unwrap_or(0.0)
        };
        match self.source_kind {
            SourceKind::Ordinary => DevelopInputs {
                exposure_ev: fetch("exposure.ev"),
                temperature: 0.0,
                tint: 0.0,
            },
            SourceKind::Raw => DevelopInputs {
                exposure_ev: fetch("exposure.ev"),
                temperature: fetch("color.temperature"),
                tint: fetch("color.tint"),
            },
        }
    }

    /// 成像身份用的引擎语义。
    ///
    /// C13 的存档标签（0.6.0）只标记"文档带本地 LUT 槽"，不代表新的成像语义：
    /// 带槽文档仍按基础语义计算上游身份，LUT 步骤由配方在下游另行追加。
    #[must_use]
    fn imaging_engine(&self) -> &str {
        if matches!(
            self.versions.engine.as_str(),
            crate::LUT_ENGINE_VERSION
                | crate::PERSON_ENGINE_VERSION
                | crate::SKIN_ENGINE_VERSION
                | crate::WARP_ENGINE_VERSION
                | crate::MAKEUP_ENGINE_VERSION
        ) {
            crate::ENGINE_VERSION
        } else {
            &self.versions.engine
        }
    }

    /// 成像身份：同一快照不管要交付多大一片，这个值都一样（V11）。
    ///
    /// 参数自洽性由 [`RenderPlan::compile`] 与 [`Self::validate_params`] 负责，
    /// 身份函数本身只保证"同样的输入得到同样的串"。
    #[must_use]
    pub fn imaging_id(&self) -> String {
        digest(&self.canonical())
    }

    /// 块键用的**不含局部笔画**的配方身份（C31、T04）。
    ///
    /// 与 [`Self::imaging_id`] 的区别：排除 `local` 选区逐笔内容，只保留源、显影、
    /// 调色、LUT、曲线、混色、构图等上游依赖。块键再叠加"与该块足迹相交的笔画签名"
    /// 后才是完整身份，因此改一笔只失效相交块，不击穿所有块（C31-01）。
    /// 注意：这是**成像语义**身份，不替代方案／修订身份，也不代替冻结票校验。
    #[must_use]
    pub fn canonical_without_local(&self) -> Vec<String> {
        let mut snapshot = self.clone();
        snapshot.local_regions.clear();
        snapshot.canonical()
    }

    /// 身份的规范文本。抽出来是为了让测试能直接断言"顺序无关"，而不是只看摘要相等。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "source".to_string(),
            self.source.as_hex().to_string(),
            "kind".to_string(),
            kind_str(self.source_kind).to_string(),
            "engine".to_string(),
            self.imaging_engine().to_string(),
            "interpretation".to_string(),
            self.versions.source_interpretation.clone(),
        ];
        if self.source_kind == SourceKind::Raw {
            parts.push("raw_mapping".to_string());
            parts.push(self.versions.raw_mapping.clone().unwrap_or_default());
        }
        parts.push("codec".to_string());
        parts.push(self.versions.codec_policy.clone());
        // 全部非默认参数；缺席与显式 ±0 在计划入口就等价，不依赖账本先归一化
        for (key, value) in self.params.iter() {
            if crate::document::is_default_value(key, value) {
                continue;
            }
            parts.push("param".to_string());
            parts.push(key.to_string());
            parts.push(canonical_value(value));
        }
        parts.push("crop".to_string());
        parts.push(canonical_crop(self.crop));
        // 只有启用且有效的选区进成像身份；ID 与停用状态是编辑事实，不改变观感。
        parts.push("local".to_string());
        parts.push(crate::local::canonical_regions(
            &self.local_regions,
            false,
            true,
        ));
        // C08：修补点按存储顺序进身份（点不同就是不同的编辑事实）。
        parts.push("repair".to_string());
        parts.push(crate::repair::canonical_spots(&self.repair_spots, true));
        // C06：构图角、曲线与颜色混合都改观感，必须进身份；中性表示不写进串
        if !self.framing.is_neutral() {
            parts.push("framing".to_string());
            parts.push(canonical_framing(self.framing));
        }
        parts.push("curves".to_string());
        parts.push(canonical_curves(&self.curves));
        parts.push("color_mix".to_string());
        parts.push(canonical_color_mix(&self.color_mix));
        for reference in &self.external_refs {
            parts.extend(reference.canonical());
        }
        parts
    }

    /// 显影缓存键：只含**实际影响缓存像素**的上游项。
    ///
    /// 普通图只有一次 EV 属于上游；RAW 是三轴显影参数。普通图颜色偏移与其余
    /// 十一项都在显影之后执行，改它们不得重跑显影；编码策略与目标同样不在键里。
    #[must_use]
    pub fn develop_key(&self) -> String {
        digest(&self.canonical_develop())
    }

    /// 只去掉人物区引用，保留其它下游槽。打开／切换方案时用它预热上游解码，
    /// 坏人物对象不能挡住进入原方案，但 LUT／外部依赖仍在准备边界核验。
    #[must_use]
    pub fn without_person_regions(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.local_regions.retain(|region| {
            !matches!(region.geometry, crate::local::RegionGeometry::Person { .. })
        });
        snapshot
    }

    /// 分析专用上游快照：去掉人物区、LUT 与外部引用，只留实际显影前缀。
    /// `develop_key` 不受这些下游项影响，因此这里只用于编译上游工作图与请求键，
    /// 绝不交给正式预览或出片执行。
    #[must_use]
    pub fn upstream_only(&self) -> Self {
        let mut snapshot = self.without_person_regions();
        snapshot.local_lut = None;
        snapshot.external_refs.clear();
        snapshot
    }

    /// [`Self::develop_key`] 的规范文本，供诊断与测试直接比对。
    #[must_use]
    pub fn canonical_develop(&self) -> Vec<String> {
        let mut parts = vec![
            "source".to_string(),
            self.source.as_hex().to_string(),
            "kind".to_string(),
            kind_str(self.source_kind).to_string(),
            "engine".to_string(),
            self.imaging_engine().to_string(),
            "interpretation".to_string(),
            self.versions.source_interpretation.clone(),
        ];
        if self.source_kind == SourceKind::Raw {
            parts.push("raw_mapping".to_string());
            parts.push(self.versions.raw_mapping.clone().unwrap_or_default());
        }
        for key in develop_param_keys(self.source_kind) {
            if let Some((_, value)) = self.params.iter().find(|(k, _)| k == key) {
                if crate::document::is_default_value(key, value) {
                    continue;
                }
                parts.push("param".to_string());
                parts.push((*key).to_string());
                parts.push(canonical_value(value));
            }
        }
        parts
    }

    /// 编译出成像侧步骤序列。RAW 的曝光只出现在 `DevelopRaw` 里。
    #[must_use]
    pub fn steps(&self) -> Vec<PlanStep> {
        let ev = self.param_ev();
        let upstream = self.develop_inputs();
        let mut steps = Vec::with_capacity(2);
        match self.source_kind {
            SourceKind::Ordinary => {
                steps.push(PlanStep::NormalizeInput);
                if ev != 0.0 {
                    steps.push(PlanStep::WorkingLinearGain { ev });
                }
                let temperature = self.param_color("temperature");
                let tint = self.param_color("tint");
                if temperature != 0.0 || tint != 0.0 {
                    steps.push(PlanStep::OrdinaryWhiteBalance {
                        temperature_offset: temperature,
                        tint_offset: tint,
                    });
                }
            }
            SourceKind::Raw => steps.push(PlanStep::DevelopRaw {
                ev: upstream.exposure_ev,
                temperature_offset: upstream.temperature,
                tint_offset: upstream.tint,
            }),
        }
        let light = self.light_adjustments();
        if let Some(light) = light {
            steps.push(PlanStep::LightAdjustments(light));
        }
        let contrast = self.contrast_adjustment();
        if let Some(contrast) = contrast {
            steps.push(PlanStep::ContrastAdjustment(contrast));
        }
        let vibrance = self.vibrance_adjustment();
        if let Some(vibrance) = vibrance {
            steps.push(PlanStep::VibranceAdjustment(vibrance));
        }
        let saturation = self.saturation_adjustment();
        if let Some(saturation) = saturation {
            steps.push(PlanStep::SaturationAdjustment(saturation));
        }
        if !self.repair_spots.is_empty() {
            steps.push(PlanStep::RepairSpots);
        }
        if let Some(detail) = self.neighborhood_ops() {
            if detail.denoise != 0.0 {
                steps.push(PlanStep::Denoise {
                    amount: detail.denoise,
                });
            }
            if detail.dehaze != 0.0 {
                steps.push(PlanStep::Dehaze {
                    amount: detail.dehaze,
                });
            }
            if detail.clarity != 0.0 {
                steps.push(PlanStep::Clarity {
                    amount: detail.clarity,
                });
            }
            if detail.texture != 0.0 {
                steps.push(PlanStep::Texture {
                    amount: detail.texture,
                });
            }
            if detail.sharpen != 0.0 {
                steps.push(PlanStep::Sharpen {
                    amount: detail.sharpen,
                });
            }
        }
        if !self.curves.is_neutral() {
            steps.push(PlanStep::Curves);
        }
        #[cfg(test)]
        if let Some(gain) = self.synthetic_probe {
            steps.push(PlanStep::SyntheticProbe { gain });
        }
        for reference in &self.external_refs {
            steps.push(PlanStep::ExternalSample {
                slot: reference.slot,
            });
        }
        if !self.color_mix.is_neutral() {
            steps.push(PlanStep::ColorMix);
        }
        if self.local_regions.iter().any(LocalRegion::is_effective) {
            steps.push(PlanStep::LocalAdjustments);
        }
        if !self.framing.is_neutral() {
            steps.push(PlanStep::Framing);
        }
        if self.crop.is_some() {
            steps.push(PlanStep::Crop);
        }
        steps
    }

    /// 成片网格尺寸（相对源图）；无裁剪时即源尺寸，需要源尺寸才能算绝对像素，故返回偏移。
    #[must_use]
    pub const fn crop_rect(&self) -> Option<CropRect> {
        self.crop
    }

    /// 构图几何：由源尺寸与快照里的构图角／裁框派生（设计 §D1）。
    ///
    /// 裁框存在时按完整构图校验；缺裁框且零细转时表示整个 G；缺裁框又有细转时按
    /// "查看完整 G"处理——存档不允许这种组合，只有构图工具的查看视图会造出来。
    ///
    /// # Errors
    ///
    /// 构图角越界，或裁框越出 G／有效源四边形。
    pub fn geometry(&self, source: Extent) -> Result<FrameGeometry, crate::DocumentError> {
        if self.crop.is_some() {
            FrameGeometry::new(source, self.framing, self.crop)
        } else {
            FrameGeometry::grid_of(source, self.framing)
        }
    }

    fn param_ev(&self) -> f32 {
        self.params
            .f32(&crate::ParamKey::new(crate::Domain::Exposure, "ev"))
    }

    fn param_color(&self, name: &str) -> f32 {
        self.params
            .f32(&crate::ParamKey::new(crate::Domain::Color, name))
    }

    fn param_tone(&self, name: &str) -> f32 {
        self.params
            .f32(&crate::ParamKey::new(crate::Domain::Tone, name))
    }

    fn param_detail(&self, name: &str) -> f32 {
        self.params
            .f32(&crate::ParamKey::new(crate::Domain::Detail, name))
    }

    /// 五项光调；全零时返回 `None`。
    #[must_use]
    pub fn light_adjustments(&self) -> Option<LightAdjustments> {
        let light = LightAdjustments {
            brightness: self.param_tone("brightness"),
            highlights: self.param_tone("highlights"),
            shadows: self.param_tone("shadows"),
            whites: self.param_tone("whites"),
            blacks: self.param_tone("blacks"),
        };
        (!light.is_identity()).then_some(light)
    }

    /// 中灰反差；零时返回 `None`。
    #[must_use]
    pub fn contrast_adjustment(&self) -> Option<ContrastAdjustment> {
        let contrast = ContrastAdjustment {
            contrast: self.param_tone("contrast"),
        };
        (!contrast.is_identity()).then_some(contrast)
    }

    /// 自然饱和度；零时返回 `None`。
    #[must_use]
    pub fn vibrance_adjustment(&self) -> Option<VibranceAdjustment> {
        let vibrance = VibranceAdjustment {
            vibrance: self.param_color("vibrance"),
        };
        (!vibrance.is_identity()).then_some(vibrance)
    }

    /// 统一饱和度；零时返回 `None`。
    #[must_use]
    pub fn saturation_adjustment(&self) -> Option<SaturationAdjustment> {
        let saturation = SaturationAdjustment {
            saturation: self.param_color("saturation"),
        };
        (!saturation.is_identity()).then_some(saturation)
    }

    /// 邻域步骤的带值配置：三项质感 + 两条画质轴。全默认时为 `None`。
    #[must_use]
    pub fn neighborhood_ops(&self) -> Option<crate::neighborhood::NeighborhoodOps> {
        let ops = crate::neighborhood::NeighborhoodOps {
            dehaze: self.param_detail("dehaze"),
            clarity: self.param_detail("clarity"),
            texture: self.param_detail("texture"),
            denoise: self.param_detail("denoise"),
            sharpen: self.param_detail("sharpen"),
        };
        (!ops.is_identity()).then_some(ops)
    }
}

/// 五个共用入口 `Y` 的光调。五项在同一遍里求和，因此编辑顺序不影响结果。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LightAdjustments {
    pub brightness: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
}

impl LightAdjustments {
    #[must_use]
    pub fn is_identity(self) -> bool {
        self.brightness == 0.0
            && self.highlights == 0.0
            && self.shadows == 0.0
            && self.whites == 0.0
            && self.blacks == 0.0
    }

    /// 设计 §3 的权重之和乘满幅增益档位；`y` 是本步骤**入口**的线性亮度。
    #[must_use]
    pub fn exponent_at(self, y: f32) -> f32 {
        let brightness = smoothstep(0.015, 0.10, y) * (1.0 - smoothstep(0.40, 0.90, y));
        let highlights = smoothstep(0.45, 0.80, y);
        let shadows = 1.0 - smoothstep(0.08, 0.35, y);
        let whites = smoothstep(0.78, 0.97, y);
        let blacks = 1.0 - smoothstep(0.015, 0.09, y);
        0.40 * self.brightness * brightness
            + 0.50 * self.highlights * highlights
            + 0.55 * self.shadows * shadows
            + 0.42 * self.whites * whites
            + 0.45 * self.blacks * blacks
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 中灰反差（设计 §3）：`RGB × 2^(0.30p·clamp(log2(max(Y,1e−6)/.18),−2,+2)/2)`。
///
/// 正值使 `.18` 灰点下更暗、上更亮；灰点本身不动。步骤入口 `Y` 取自光调之后。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ContrastAdjustment {
    pub contrast: f32,
}

impl ContrastAdjustment {
    #[must_use]
    pub fn is_identity(self) -> bool {
        self.contrast == 0.0
    }

    /// 设计 §3 的指数；`y` 是本步骤**入口**的线性亮度。
    #[must_use]
    pub fn exponent_at(self, y: f32) -> f32 {
        let anchor = (y.max(1e-6) / 0.18).log2().clamp(-2.0, 2.0);
        0.30 * self.contrast * anchor / 2.0
    }
}

/// 自然饱和度（设计 §3）：`Y+(RGB−Y)·(1+.60p·(1−s(.18,.70,S)))`，`S` 取本步骤入口。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VibranceAdjustment {
    pub vibrance: f32,
}

impl VibranceAdjustment {
    #[must_use]
    pub fn is_identity(self) -> bool {
        self.vibrance == 0.0
    }

    /// 设计 §3 的色度增益；`S=(max−min)/max(max,1e−6)`，高饱和（`S≥.70`）不动。
    #[must_use]
    pub fn gain_at(self, rgb: [f32; 3]) -> f32 {
        let max = rgb[0].max(rgb[1]).max(rgb[2]);
        let min = rgb[0].min(rgb[1]).min(rgb[2]);
        let saturation = (max - min) / max.max(1e-6);
        1.0 + 0.60 * self.vibrance * (1.0 - smoothstep(0.18, 0.70, saturation))
    }
}

/// 统一饱和度（设计 §3）：`Y+(RGB−Y)·(1+.60p)`，`Y` 取本步骤入口。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SaturationAdjustment {
    pub saturation: f32,
}

impl SaturationAdjustment {
    #[must_use]
    pub fn is_identity(self) -> bool {
        self.saturation == 0.0
    }

    #[must_use]
    pub fn gain(self) -> f32 {
        1.0 + 0.60 * self.saturation
    }
}

/// 普通图白平衡的三通道增益（设计 §3）：`R×2^(0.24t+0.10m)`、`G×2^(−0.18m)`、
/// `B×2^(−0.24t+0.10m)`。只在 EV 之后、线性工作 RGB 上生效，alpha 不变。
#[must_use]
pub fn ordinary_white_balance_gains(temperature: f32, tint: f32) -> [f32; 3] {
    [
        2.0f32.powf(0.24 * temperature + 0.10 * tint),
        2.0f32.powf(-0.18 * tint),
        2.0f32.powf(-0.24 * temperature + 0.10 * tint),
    ]
}

/// 目标无关的成像配方（C30 D1）。
///
/// 一次解释经核验的快照与绑定，得到不可变的有序带值步骤、源解释、语义版本、构图、
/// 已校验的资源／分析依赖和成像身份。它不含任何目标几何：同一配方可以被编译成
/// 适窗、100% 裁片、Full 成片等多个执行计划，而 `imaging_id` 始终相同。
///
/// 这里的每个字段都只从快照解释一次。执行侧（点算子、源块、色彩、局部、构图）以及
/// 步骤诊断、成片几何、PNG 色型判断和 scratch 记账都读这一份，不回头重读快照。
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRecipe {
    pub(crate) steps: Vec<PlanStep>,
    pub(crate) develop: DevelopInputs,
    pub(crate) develop_key: String,
    /// 成像身份的规范输入，目标无关。执行计划据此派生 `plan_id`，无需重读快照。
    canonical: Vec<String>,
    /// 与 `canonical` 同源但剔除局部笔画区，保留分析／人物／复合／LUT 绑定。
    /// C31 块键的全局部分：改一笔只失效相交块，改绑定或 LUT 强度则全局失效。
    canonical_no_local: Vec<String>,
    /// 由 `canonical` 得到的成像身份；跨目标恒定。
    imaging_id: String,
    white_balance: Option<[f32; 3]>,
    light: Option<LightAdjustments>,
    contrast: Option<ContrastAdjustment>,
    vibrance: Option<VibranceAdjustment>,
    saturation: Option<SaturationAdjustment>,
    neighborhood: Option<crate::neighborhood::NeighborhoodOps>,
    curves: Option<crate::CurveOps>,
    mix: Option<crate::ColorMixOps>,
    /// 已核对的外部样点表：目标无关，执行侧只从这里取，不按引用再解析。
    external: Vec<(InputSlot, Arc<SampleTable>, u32)>,
    framing: Framing,
    crop: Option<CropRect>,
    local_regions: Vec<LocalRegion>,
    repair_spots: Vec<crate::repair::RepairSpot>,
    /// BR03：仅在显式窄编译入口装配；正式入口恒为 `None`。
    analysis: Option<AnalysisBinding>,
    /// C14：已解析并核对的确认人物覆盖，仅随确切方案附件装配。
    person: Option<PersonMaskBinding>,
    /// C30：显式复合绑定，仅在窄编译入口装配；无绑定时旧路径不变。
    composite: Option<CompositeBinding>,
    /// C13：已核验的单 LUT 步骤；零强度与无槽都不装配。
    local_lut: Option<LocalLutBinding>,
    /// C15：已核对的确认皮肤覆盖与精修参数；未启用或全中性时不装配。
    skin: Option<crate::SkinBinding>,
    /// C16：已核对的形变对象与期望引用；未启用或全中性时不装配。
    warp: Option<crate::WarpBinding>,
    /// C17：已核对的美妆覆盖与两项强度；全中性时不装配、不追加身份。
    makeup: Option<crate::MakeupBinding>,
    #[cfg(test)]
    probe: Option<f32>,
}

impl ImageRecipe {
    /// 一次解释快照：既有 getter 的口径逐项收拢到这里，数值核不变。
    ///
    /// # Errors
    ///
    /// 有引用却无绑定、引用与绑定不一致、槽位重复或解释不受支持。
    #[allow(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "一次按既有顺序逐项解释并校验全部绑定，拆开反而会丢掉错误优先级与配对"
    )]
    fn of(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        analysis: Option<&AnalysisBinding>,
        person: Option<&PersonMaskBinding>,
        composite: Option<(&CompositeBinding, &AnalysisRequestKey)>,
        local_lut: Option<&VerifiedLut>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
    ) -> Result<Self, PlanError> {
        let references = &snapshot.external_refs;
        if references.len() > 1 {
            return Err(PlanError::External(ExternalError::SlotLimit));
        }
        if inputs.len() != references.len() {
            return Err(PlanError::External(ExternalError::MissingBinding));
        }
        let mut external = Vec::with_capacity(references.len());
        for reference in references {
            if !SUPPORTED_INTERPRETATIONS.contains(&reference.interpretation) {
                return Err(PlanError::External(
                    ExternalError::UnsupportedInterpretation,
                ));
            }
            let bound = inputs
                .iter()
                .find(|input| input.reference.slot == reference.slot)
                .ok_or(PlanError::External(ExternalError::MissingBinding))?;
            if &bound.reference != reference {
                return Err(PlanError::External(ExternalError::ReferenceMismatch));
            }
            if bound.content_id != reference.content_id
                || bound.table.content_id() != reference.content_id
            {
                return Err(PlanError::External(ExternalError::ContentMismatch));
            }
            external.push((
                reference.slot,
                Arc::clone(&bound.table),
                reference.interpretation,
            ));
        }
        // C14：方案里有启用的人物区时必须有按确切前缀解析出的附件；附件不能自证。
        let person_binding = match person {
            Some(binding) => {
                if binding.reference().source_hex != snapshot.source.as_hex()
                    || binding.reference().develop_key != snapshot.develop_key()
                {
                    return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
                }
                Some(binding.clone())
            }
            None => None,
        };
        // C14 几何即使局部效果参数全零也仍可被 C15 消费；只按启用与几何有效性判定。
        let person_regions = snapshot
            .local_regions
            .iter()
            .filter(|region| region.enabled && region.geometry.is_effective())
            .filter_map(|region| match &region.geometry {
                crate::local::RegionGeometry::Person { object_id, .. } => Some(object_id.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        if person_regions.is_empty() && person_binding.is_some() {
            return Err(PlanError::Analysis(AnalysisError::PersonMaskMismatch));
        }
        for object_id in &person_regions {
            let matches = person_binding
                .as_ref()
                .is_some_and(|binding| binding.reference().object_id == *object_id);
            if !matches {
                return Err(PlanError::Analysis(AnalysisError::MissingPersonObject));
            }
        }
        // C15：槽中期望的人物对象必须与方案一致；皮肤附件不能自证绑定。
        // 总关或全中性且无点时，不查皮肤对象、不追加身份。
        let skin_binding = skin
            .filter(|binding| !binding.params().is_neutral() || !binding.spots().is_empty())
            .map(|binding| {
                let reference = binding.mask().reference();
                if reference.source_hex != snapshot.source.as_hex()
                    || reference.develop_key != snapshot.develop_key()
                    || !person_regions.contains(&reference.person_object_id.as_str())
                {
                    return Err(PlanError::Analysis(AnalysisError::SkinMaskMismatch));
                }
                Ok(binding.clone())
            })
            .transpose()?;
        // C16：形变槽存在时必须交来已核对对象，且绑定源、显影与上游人物对象一致。
        // 对象本体再编译一次确认一一对应；全中性对象不装配、不追加身份。
        let warp_binding = warp
            .filter(|binding| binding.object().is_effective())
            .map(|binding| {
                let develop_key = snapshot.develop_key();
                binding
                    .validate(snapshot.source.as_hex(), &develop_key, &person_regions)
                    .map_err(PlanError::Warp)?;
                binding.object().compile().map_err(PlanError::Warp)?;
                Ok(binding.clone())
            })
            .transpose()?;
        // C17：全中性槽不查覆盖对象、不追加身份；活跃槽必须与确切人物范围和显影
        // 前缀吻合，解释版本也必须与槽一致。覆盖内容自洽由 MakeupMask::new 完成。
        let makeup_binding = makeup
            .filter(|binding| !binding.params().is_neutral())
            .map(|binding| {
                binding
                    .params()
                    .validate()
                    .map_err(|_| PlanError::Analysis(AnalysisError::WeightOutOfRange))?;
                let reference = binding.mask().reference();
                if reference.source_hex != snapshot.source.as_hex()
                    || reference.develop_key != snapshot.develop_key()
                    || !person_regions.contains(&reference.person_object_id.as_str())
                {
                    return Err(PlanError::Analysis(AnalysisError::MakeupMaskMismatch));
                }
                if reference.person_range_id.is_empty() || reference.interpretation == 0 {
                    return Err(PlanError::Analysis(AnalysisError::MakeupMaskMismatch));
                }
                Ok(binding.clone())
            })
            .transpose()?;
        // 复合绑定在曲线后、混色前插入唯一一个类型化步骤；校验请求键与内容自洽。
        let composite_binding = match composite {
            Some((binding, expected)) => {
                let develop_key = snapshot.develop_key();
                binding
                    .validate(expected, snapshot.source.as_hex(), &develop_key)
                    .map_err(PlanError::Composite)?;
                Some(binding.clone())
            }
            None => None,
        };
        let mut steps = snapshot.steps();
        if skin_binding.is_some() {
            // 即使曲线中性也要有确定的锚点：C08 源阶段之后、曲线／LUT 之前。
            let at = steps
                .iter()
                .rposition(|step| {
                    matches!(
                        step,
                        PlanStep::RepairSpots
                            | PlanStep::Denoise { .. }
                            | PlanStep::Dehaze { .. }
                            | PlanStep::Clarity { .. }
                            | PlanStep::Texture { .. }
                            | PlanStep::Sharpen { .. }
                    )
                })
                .map_or(0, |index| index + 1);
            steps.insert(at, PlanStep::SkinRefinement);
        }
        if makeup_binding.is_some() {
            // 与皮肤相同锚点：C08 源阶段之后、曲线／LUT 之前；唇色→腮红在算子内部定序。
            let at = steps
                .iter()
                .rposition(|step| {
                    matches!(
                        step,
                        PlanStep::RepairSpots
                            | PlanStep::Denoise { .. }
                            | PlanStep::Dehaze { .. }
                            | PlanStep::Clarity { .. }
                            | PlanStep::Texture { .. }
                            | PlanStep::Sharpen { .. }
                            | PlanStep::SkinRefinement
                    )
                })
                .map_or(0, |index| index + 1);
            steps.insert(at, PlanStep::Makeup);
        }
        if composite_binding.is_some() {
            Self::insert_composite_step(&mut steps);
        }
        // 单 LUT 与复合同位：都落在曲线后、混色前；两者并存时复合在前。
        let local_lut_binding = Self::local_lut_step(snapshot, local_lut, &mut steps)?;
        // C16：形变在源网格算子（含局部增益）之后、构图取样之前。它在 W 像素中心
        // 反查 q=A(M(w)) 一次取源值，所以必须排在所有 S 域逐像素算子之后。
        if warp_binding.is_some() {
            let at = steps
                .iter()
                .position(|step| matches!(step, PlanStep::Framing))
                .unwrap_or(steps.len());
            steps.insert(at, PlanStep::GeometricWarp);
        }
        // 白平衡增益与步骤里的带值偏移同源：从编译出的步骤取，不再执行期回读快照。
        let white_balance = steps.iter().find_map(|step| match step {
            PlanStep::OrdinaryWhiteBalance {
                temperature_offset,
                tint_offset,
            } => Some(ordinary_white_balance_gains(
                *temperature_offset,
                *tint_offset,
            )),
            _ => None,
        });
        // 成像身份的规范输入在这里一次性固定；分析与复合绑定同时纳入内容与映射。
        let mut canonical = snapshot.canonical();
        if let Some(binding) = analysis {
            extend_canonical(&mut canonical, binding);
        }
        if let Some(binding) = person_binding.as_ref() {
            extend_person_canonical(&mut canonical, binding);
        }
        if let Some(binding) = skin_binding.as_ref() {
            extend_skin_canonical(&mut canonical, binding);
        }
        if let Some(binding) = makeup_binding.as_ref() {
            extend_makeup_canonical(&mut canonical, binding);
        }
        if let Some(binding) = warp_binding.as_ref() {
            extend_warp_canonical(&mut canonical, binding);
        }
        if let Some(binding) = composite_binding.as_ref() {
            extend_composite_canonical(&mut canonical, binding);
        }
        if let Some(binding) = local_lut_binding.as_ref() {
            canonical.extend(binding.canonical());
        }
        // 块键全局部分：同一批绑定，但基础规范串去掉局部笔画区。
        let mut canonical_no_local = snapshot.canonical_without_local();
        if let Some(binding) = analysis {
            extend_canonical(&mut canonical_no_local, binding);
        }
        if let Some(binding) = person_binding.as_ref() {
            extend_person_canonical(&mut canonical_no_local, binding);
        }
        if let Some(binding) = skin_binding.as_ref() {
            extend_skin_canonical(&mut canonical_no_local, binding);
        }
        // 形变全量值留在成像/票身份；准确块键由 W→M(W)→S 的局部有序贡献构成。
        if let Some(binding) = composite_binding.as_ref() {
            extend_composite_canonical(&mut canonical_no_local, binding);
        }
        if let Some(binding) = local_lut_binding.as_ref() {
            canonical_no_local.extend(binding.canonical());
        }
        let imaging_id = digest(&canonical);
        Ok(Self {
            steps,
            develop: snapshot.develop_inputs(),
            develop_key: snapshot.develop_key(),
            canonical,
            canonical_no_local,
            imaging_id,
            white_balance,
            light: snapshot.light_adjustments(),
            contrast: snapshot.contrast_adjustment(),
            vibrance: snapshot.vibrance_adjustment(),
            saturation: snapshot.saturation_adjustment(),
            neighborhood: snapshot.neighborhood_ops(),
            curves: crate::CurveOps::from_curves(&snapshot.curves),
            mix: crate::ColorMixOps::from_mix(&snapshot.color_mix),
            external,
            framing: snapshot.framing,
            crop: snapshot.crop,
            local_regions: snapshot.local_regions.clone(),
            repair_spots: snapshot.repair_spots.clone(),
            analysis: analysis.cloned(),
            person: person_binding,
            composite: composite_binding,
            local_lut: local_lut_binding,
            skin: skin_binding,
            warp: warp_binding,
            makeup: makeup_binding,
            #[cfg(test)]
            probe: snapshot.synthetic_probe,
        })
    }

    /// 在曲线之后、颜色混合之前插入复合步骤；曲线中性时仍要有确定位置。
    fn insert_composite_step(steps: &mut Vec<PlanStep>) {
        let at = match steps.iter().position(|s| matches!(s, PlanStep::Curves)) {
            Some(curves_at) => curves_at + 1,
            None => steps
                .iter()
                .position(|s| matches!(s, PlanStep::ColorMix))
                .unwrap_or(steps.len()),
        };
        steps.insert(at, PlanStep::Composite);
    }

    /// 核对文档槽与附件，并在曲线（与复合）之后、颜色混合之前插入单 LUT 步骤。
    ///
    /// 零强度与无槽都不编步骤、不追加身份；引用非零强度却缺附件时明确失败。
    fn local_lut_step(
        snapshot: &ImagingSnapshot,
        lut: Option<&VerifiedLut>,
        steps: &mut Vec<PlanStep>,
    ) -> Result<Option<LocalLutBinding>, PlanError> {
        let Some(reference) = snapshot.local_lut.as_ref().filter(|r| r.is_effective()) else {
            return Ok(None);
        };
        let lut = lut.ok_or(PlanError::Lut(LutError::MissingBinding))?;
        lut.matches(reference).map_err(PlanError::Lut)?;
        let binding = LocalLutBinding::new(lut.clone(), reference.strength_percent)
            .map_err(PlanError::Lut)?;
        let after = steps.iter().rposition(|step| {
            matches!(step, PlanStep::Curves | PlanStep::Composite) || {
                #[cfg(test)]
                {
                    matches!(step, PlanStep::SyntheticProbe { .. })
                }
                #[cfg(not(test))]
                {
                    false
                }
            }
        });
        let at = match after {
            Some(index) => index + 1,
            None => steps
                .iter()
                .position(|step| {
                    matches!(
                        step,
                        PlanStep::ExternalSample { .. }
                            | PlanStep::ColorMix
                            | PlanStep::LocalAdjustments
                            | PlanStep::Framing
                            | PlanStep::Crop
                    )
                })
                .unwrap_or(steps.len()),
        };
        steps.insert(at, PlanStep::LocalLut);
        Ok(Some(binding))
    }

    pub(crate) const fn white_balance(&self) -> Option<[f32; 3]> {
        self.white_balance
    }
    pub(crate) const fn light(&self) -> Option<LightAdjustments> {
        self.light
    }

    pub(crate) const fn contrast(&self) -> Option<ContrastAdjustment> {
        self.contrast
    }

    pub(crate) const fn vibrance(&self) -> Option<VibranceAdjustment> {
        self.vibrance
    }

    pub(crate) const fn saturation(&self) -> Option<SaturationAdjustment> {
        self.saturation
    }

    pub(crate) const fn neighborhood(&self) -> Option<crate::neighborhood::NeighborhoodOps> {
        self.neighborhood
    }

    pub(crate) const fn framing(&self) -> Framing {
        self.framing
    }

    pub(crate) const fn crop(&self) -> Option<CropRect> {
        self.crop
    }

    pub(crate) fn local_regions(&self) -> &[LocalRegion] {
        &self.local_regions
    }

    pub(crate) fn repair_spots(&self) -> &[crate::repair::RepairSpot] {
        &self.repair_spots
    }

    pub(crate) const fn curves_ref(&self) -> Option<&crate::CurveOps> {
        self.curves.as_ref()
    }

    pub(crate) const fn mix_ref(&self) -> Option<&crate::ColorMixOps> {
        self.mix.as_ref()
    }

    pub(crate) fn external(&self) -> &[(InputSlot, Arc<SampleTable>, u32)] {
        &self.external
    }

    /// BR03 测试消费者：正式入口未装配时恒为 `None`。
    pub(crate) const fn analysis(&self) -> Option<&AnalysisBinding> {
        self.analysis.as_ref()
    }

    /// C14：已解析的确认人物覆盖；正式入口按方案附件装配。
    pub(crate) const fn person(&self) -> Option<&PersonMaskBinding> {
        self.person.as_ref()
    }

    /// C30：显式复合绑定；无绑定时恒为 `None`。
    pub(crate) const fn composite(&self) -> Option<&CompositeBinding> {
        self.composite.as_ref()
    }

    /// C13：已核验的单 LUT 步骤；零强度与无槽时恒为 `None`。
    pub(crate) const fn local_lut(&self) -> Option<&LocalLutBinding> {
        self.local_lut.as_ref()
    }

    /// C15：已核对的确认皮肤输入；未启用或全中性时恒为 `None`。
    pub(crate) const fn skin(&self) -> Option<&crate::SkinBinding> {
        self.skin.as_ref()
    }

    /// C16：已核对的形变对象；未启用或全中性时恒为 `None`。
    pub(crate) const fn warp(&self) -> Option<&crate::WarpBinding> {
        self.warp.as_ref()
    }

    /// C17：已核对的美妆输入；全中性时恒为 `None`。
    pub(crate) const fn makeup(&self) -> Option<&crate::MakeupBinding> {
        self.makeup.as_ref()
    }

    /// 准确绑定的生效形变会使输出 taps 不再由原裁框的透明度决定。
    #[must_use]
    pub const fn has_effective_warp(&self) -> bool {
        self.warp.is_some()
    }

    #[cfg(test)]
    pub(crate) const fn probe(&self) -> Option<f32> {
        self.probe
    }

    /// 成像身份：跨目标恒定，等于编译它的快照（含已绑定依赖）的身份。
    #[must_use]
    pub fn imaging_id(&self) -> &str {
        &self.imaging_id
    }

    /// 块键用的全局规范身份：含全部绑定但不含局部笔画区（C31）。
    #[must_use]
    pub fn canonical_no_local(&self) -> &[String] {
        &self.canonical_no_local
    }

    /// 有序的带值步骤表，目标无关。
    #[must_use]
    pub fn steps(&self) -> &[PlanStep] {
        &self.steps
    }

    /// 显式编译一份目标无关配方：校验快照参数与外部／分析绑定。
    ///
    /// 正式入口先编配方，再用同一配方编各目标的执行计划；不再由各入口重复解释快照。
    ///
    /// # Errors
    ///
    /// 参数与源不自洽、外部引用缺绑定／不一致，或分析结果与期望键不符。
    pub fn compile(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(snapshot, inputs, None, None, None, None, None, None, None)
    }

    /// 带已核验单 LUT 附件的配方编译：文档引用与附件的规范内容、解释必须吻合。
    ///
    /// 零强度与无槽都不需要附件，也不会编出步骤；引用非零强度却没有附件时明确失败。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_local_lut(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        lut: Option<&VerifiedLut>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(snapshot, inputs, None, None, None, lut, None, None, None)
    }

    /// 带已确认分析绑定的配方编译。期望键由服务侧从确切修订独立推导，附件不能自证。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile`]，外加分析请求键或内容不匹配。
    pub fn compile_with_analysis(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        if expected.source_hex != snapshot.source.as_hex()
            || expected.develop_key != snapshot.develop_key()
            || binding.coverage.request() != expected
        {
            return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
        }
        Self::of(
            snapshot,
            inputs,
            Some(binding),
            None,
            None,
            None,
            None,
            None,
            None,
        )
    }

    /// 带显式复合绑定的配方编译：覆盖度请求键由服务侧独立推导，附件不能自证。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile`]，外加复合资源／分析绑定的形状、内容与请求键不符。
    pub fn compile_with_composite(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        binding: &CompositeBinding,
        expected: &AnalysisRequestKey,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot,
            inputs,
            None,
            None,
            Some((binding, expected)),
            None,
            None,
            None,
            None,
        )
    }

    /// 带复合绑定与单 LUT 附件的窄编译入口：两者都在曲线后共享配方接缝。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_composite`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_composite_and_local_lut(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        binding: &CompositeBinding,
        expected: &AnalysisRequestKey,
        lut: Option<&VerifiedLut>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot,
            inputs,
            None,
            None,
            Some((binding, expected)),
            lut,
            None,
            None,
            None,
        )
    }

    /// 同时带分析绑定与单 LUT 附件的窄编译入口。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_analysis`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_analysis_and_local_lut(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
        lut: Option<&VerifiedLut>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        if expected.source_hex != snapshot.source.as_hex()
            || expected.develop_key != snapshot.develop_key()
            || binding.coverage.request() != expected
        {
            return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
        }
        Self::of(
            snapshot,
            inputs,
            Some(binding),
            None,
            None,
            lut,
            None,
            None,
            None,
        )
    }

    /// 同时带分析与复合绑定的窄编译入口（复合夹具可叠加确认蒙版）。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_analysis`]，外加复合绑定校验。
    pub fn compile_with_analysis_and_composite(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        analysis_expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
        composite: &CompositeBinding,
        composite_expected: &AnalysisRequestKey,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        if analysis_expected.source_hex != snapshot.source.as_hex()
            || analysis_expected.develop_key != snapshot.develop_key()
            || binding.coverage.request() != analysis_expected
        {
            return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
        }
        Self::of(
            snapshot,
            inputs,
            Some(binding),
            None,
            Some((composite, composite_expected)),
            None,
            None,
            None,
            None,
        )
    }

    /// C14 正式配方入口：按确切方案解析的人物覆盖与单 LUT 一起进入同一配方。
    /// 人物附件绑定实际显影前缀；LUT 仍在曲线后、混色前的既有顺序。
    ///
    /// # Errors
    ///
    /// 有启用人物区却没有附件、附件与实际源／显影不符，或 LUT 引用无附件。
    pub fn compile_with_person_and_local_lut(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&VerifiedLut>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(snapshot, inputs, None, person, None, lut, None, None, None)
    }

    /// C15 正式配方入口：人物覆盖、单 LUT 与确认皮肤精修共用一份目标无关配方。
    /// 皮肤对象缺失、人物依赖不符或点与方案不一致都在此明确失败。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_person_and_local_lut`]，外加皮肤引用或参数不合法。
    pub fn compile_with_skin(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&VerifiedLut>,
        skin: Option<&crate::SkinBinding>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(snapshot, inputs, None, person, None, lut, skin, None, None)
    }

    /// C16 正式配方入口：人物覆盖、LUT、皮肤与形变共用一份目标无关配方。
    /// 形变对象缺失、不可逆或与源／显影／上游人物对象不符都在此明确失败。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_skin`]，外加形变引用或对象不合法。
    pub fn compile_with_warp(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&VerifiedLut>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
    ) -> Result<Self, PlanError> {
        Self::compile_with_makeup(snapshot, inputs, person, lut, skin, warp, None)
    }

    /// C17 正式配方入口：人物、LUT、皮肤、形变与美妆共用一份目标无关配方。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_warp`]，外加美妆引用、解释或参数不合法。
    pub fn compile_with_makeup(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&VerifiedLut>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot, inputs, None, person, None, lut, skin, warp, makeup,
        )
    }
}

/// 核心内部沿用旧名：执行侧与邻域计算按目标无关配方取值。
pub(crate) type ImagingConfig = ImageRecipe;

/// 冻结的目标描述（C30 D2）：接纳时固定原始目标、核验过的源尺寸与策略；
/// 执行时按同一描述落实几何／取样／行带／临时量，不按最终尺寸重命名身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetDescription {
    /// 原始目标标签与参数（不放大的两个 Fit、Fit 与 Full 各自独立）。
    pub target: RenderTarget,
    /// 接纳时核验过的有效源尺寸。
    pub verified_source: Extent,
    /// 执行策略：默认 CPU 路径；精度与后端不属于成像配方。
    pub strategy: ExecutionStrategy,
}

/// 目标执行策略。C30 只固定默认路径；条件后端与缓冲复用由 C31/C23 决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionStrategy {
    /// 默认 CPU：共享成像配方，按目标落实采样、足迹与行带。
    CpuDefault,
}

/// 目标尺寸与冻结值不符，或工作图还没落实。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveError {
    /// 计划目标与冻结的目标描述不一致。
    TargetMismatch,
    /// 解码后的工作图尺寸与冻结的核验尺寸不一致。
    SourceExtentMismatch { expected: Extent, actual: Extent },
}

impl core::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::TargetMismatch => write!(f, "plan.target_mismatch"),
            Self::SourceExtentMismatch { expected, actual } => write!(
                f,
                "plan.source_extent_mismatch (expected {}x{}, got {}x{})",
                expected.width, expected.height, actual.width, actual.height
            ),
        }
    }
}

impl std::error::Error for ResolveError {}

/// 一份可执行的计划：目标无关配方 + 冻结的目标描述。
///
/// 只描述"这一次算哪一片、怎样交付"：原始目标标签／参数、核验后的源尺寸与落实后的
/// 采样／足迹／行带／临时量。成像解释不在这里重做，只从 `recipe` 读取。
#[derive(Debug, Clone, PartialEq)]
pub struct RenderPlan {
    /// 与目标无关的一次解释结果；执行与诊断的唯一来源。
    recipe: ImageRecipe,
    /// 冻结的目标描述（原始标签／参数）。
    pub target: RenderTarget,
    /// 目标相关身份：规范成像输入 + 原始目标。
    pub plan_id: String,
    // 以下三项是配方派生值的只读镜像，保留公开字段以兼容既有调用与诊断。
    // 它们与 `recipe` 同源，任何写入都只发生在 `from_recipe`。
    /// 跨目标恒定的成像身份（= `recipe.imaging_id()`）。
    pub imaging_id: String,
    /// 成像侧步骤镜像（同序、可对照）。
    pub steps: Vec<PlanStep>,
    /// 编译输入快照镜像。
    pub snapshot: ImagingSnapshot,
}

impl RenderPlan {
    /// 编译计划：先编目标无关配方，再由同一配方编出这张目标的执行计划。
    ///
    /// 走一遍 [`crate::ExposurePlan`]：曝光该落在哪一层由 3.5 那**唯一**的分流点决定，
    /// 本模块不再自己判源类型，免得出现两套规则。
    ///
    /// # Errors
    ///
    /// 目标几何不合法，或参数与源类型不匹配。
    pub fn compile(snapshot: &ImagingSnapshot, target: RenderTarget) -> Result<Self, PlanError> {
        Self::compile_with_inputs(snapshot, target, &[])
    }

    /// 带已核对绑定的编译入口。带引用而没绑定、或绑定与引用不一致时明确失败。
    ///
    /// # Errors
    ///
    /// 目标几何、参数或外部引用不合法。
    pub fn compile_with_inputs(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile(snapshot, inputs)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 带已核验单 LUT 附件的计划编译：正式预览、比较与出片共用这一条入口。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_local_lut`] 与目标几何错误。
    pub fn compile_with_local_lut(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        lut: Option<&VerifiedLut>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_local_lut(snapshot, inputs, lut)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C14 正式目标计划入口：从同一份带人物与 LUT 的配方编出本目标的执行计划。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_person_and_local_lut`] 与目标几何错误。
    pub fn compile_with_person_and_local_lut(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&VerifiedLut>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_person_and_local_lut(snapshot, inputs, person, lut)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C15 正式目标计划入口：确认皮肤精修与人物、LUT 共用同一配方和目标几何。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_skin`] 与目标几何错误。
    pub fn compile_with_skin(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&VerifiedLut>,
        skin: Option<&crate::SkinBinding>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_skin(snapshot, inputs, person, lut, skin)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C16 正式目标计划入口：确认形变与人物、LUT、皮肤共用同一配方和目标几何。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_warp`] 与目标几何错误。
    pub fn compile_with_warp(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&VerifiedLut>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_warp(snapshot, inputs, person, lut, skin, warp)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C17 正式目标计划入口：把已核对美妆与其余绑定编入同一目标配方。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_makeup`] 与目标几何错误。
    #[allow(
        clippy::too_many_arguments,
        reason = "正式编译入口必须一次冻结全部绑定"
    )]
    pub fn compile_with_makeup(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&VerifiedLut>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
    ) -> Result<Self, PlanError> {
        let recipe =
            ImageRecipe::compile_with_makeup(snapshot, inputs, person, lut, skin, warp, makeup)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 带已核对分析结果的窄编译入口。core 只认规范蒙版，不认识供应者、服务代次或
    /// 激活号；期望键由调用方按实际消费快照导出，交来的结果必须与它逐字段相等。
    ///
    /// 内容与映射同时进入 `imaging_id` 与 `plan_id`，显影键不变；无绑定的正式入口
    /// 沿用旧身份。
    ///
    /// # Errors
    /// 目标几何、参数、外部绑定或分析结果与期望键不符。
    pub fn compile_with_analysis(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_analysis(snapshot, inputs, expected, binding)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 带复合绑定与单 LUT 的计划编译：复合见证的正式入口。
    ///
    /// # Errors
    ///
    /// 同 [`RenderPlan::compile_with_composite`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_composite_and_local_lut(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        binding: &CompositeBinding,
        expected: &AnalysisRequestKey,
        lut: Option<&VerifiedLut>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_composite_and_local_lut(
            snapshot, inputs, binding, expected, lut,
        )?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 同时带分析与单 LUT 的计划编译：正式消费的统一入口之一。
    ///
    /// # Errors
    ///
    /// 同 [`RenderPlan::compile_with_analysis`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_analysis_and_local_lut(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
        lut: Option<&VerifiedLut>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_analysis_and_local_lut(
            snapshot, inputs, expected, binding, lut,
        )?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 带显式复合绑定的计划编译：正式入口先编配方再编目标。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_composite`] 与目标几何错误。
    pub fn compile_with_composite(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        binding: &CompositeBinding,
        expected: &AnalysisRequestKey,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_composite(snapshot, inputs, binding, expected)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 由一份已编好的配方编译某个目标的执行计划。
    ///
    /// 这是两层之间的唯一桥：配方只解释一次，各目标从同一份配方派生，`imaging_id`
    /// 不变，只有 `plan_id` 随原始目标标签／参数变化。名义身份在接纳时冻结，源尺寸
    /// 在解码后由 `resolve` 核对落实，不在这里按最终尺寸合并。
    ///
    /// # Errors
    ///
    /// 目标几何不合法，或参数与源不自洽。
    fn from_recipe(
        recipe: ImageRecipe,
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
    ) -> Result<Self, PlanError> {
        target.validate().map_err(PlanError::Target)?;
        // 与 3.5 共用规则：非零 EV 必须恰好有一个步骤负责它
        let ev = snapshot.param_ev();
        if ev != 0.0 && !recipe.steps.iter().any(|s| s.touches_exposure()) {
            return Err(PlanError::ParameterNotApplicable("exposure.ev".to_string()));
        }
        let mut parts = recipe.canonical.clone();
        parts.push("target".to_string());
        parts.push(canonical_target(&target));
        let plan_id = digest(&parts);
        Ok(Self {
            imaging_id: recipe.imaging_id().to_string(),
            steps: recipe.steps().to_vec(),
            snapshot: snapshot.clone(),
            recipe,
            target,
            plan_id,
        })
    }

    /// 从一份配方直接编目标计划：正式入口先编一次配方、再对多个目标调用它。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_inputs`]。
    pub fn for_target(
        recipe: ImageRecipe,
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
    ) -> Result<Self, PlanError> {
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 本计划的成像配方；执行侧的资源、依赖与带值配置只从这里读取。
    #[must_use]
    pub const fn recipe(&self) -> &ImageRecipe {
        &self.recipe
    }

    /// 用冻结的目标描述核对解码后的实际工作图尺寸，并落实执行几何。
    ///
    /// 接纳时冻结核验源尺寸与原始目标；这里核对计划目标与描述目标一致、实际工作图
    /// 尺寸与冻结值一致，尺寸不符明确拒绝，绝不给旧票重绑到另一张网格上。落实后的
    /// 成片尺寸仍来自同一份配方与目标。
    ///
    /// # Errors
    ///
    /// 计划目标与描述目标不一致，或工作图尺寸与冻结的核验源尺寸不一致。
    pub fn resolve(
        &self,
        description: &TargetDescription,
        actual: Extent,
    ) -> Result<Extent, ResolveError> {
        if self.target != description.target {
            return Err(ResolveError::TargetMismatch);
        }
        if actual != description.verified_source {
            return Err(ResolveError::SourceExtentMismatch {
                expected: description.verified_source,
                actual,
            });
        }
        // 落实成片网格尺寸（构图换宽高时随之变化）；几何错误由调用方按文档错误上报。
        Ok(self.output_extent(actual).unwrap_or(actual))
    }

    /// 目标无关的编译配置；执行侧只允许从这里取值。
    #[must_use]
    pub(crate) const fn config(&self) -> &ImageRecipe {
        &self.recipe
    }

    /// 仅测试：经正常编译入口注入合成色彩步骤，验证扩展接缝。
    #[cfg(test)]
    pub(crate) fn compile_with_probe(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        gain: f32,
    ) -> Result<Self, PlanError> {
        let mut snapshot = snapshot.clone();
        snapshot.synthetic_probe = Some(gain);
        Self::compile(&snapshot, target)
    }

    /// 计划携带的曲线算子。全中性时为 `None`，执行侧走旁路。
    #[must_use]
    pub const fn curves_ops(&self) -> Option<&crate::CurveOps> {
        self.recipe.curves.as_ref()
    }

    /// 计划携带的颜色混合算子。全中性时为 `None`。
    #[must_use]
    pub const fn mix_ops(&self) -> Option<&crate::ColorMixOps> {
        self.recipe.mix.as_ref()
    }

    /// 按源尺寸派生构图几何（预览、导出、PNG 颜色类型判断都走这一份）。
    ///
    /// # Errors
    ///
    /// 构图角越界，或裁框越出 G／有效源四边形。
    pub fn geometry(&self, source: Extent) -> Result<FrameGeometry, crate::DocumentError> {
        if self.recipe.crop.is_some() {
            FrameGeometry::new(source, self.recipe.framing, self.recipe.crop)
        } else {
            FrameGeometry::grid_of(source, self.recipe.framing)
        }
    }

    /// 成片网格 O 的尺寸。构图角把宽高换掉时，这个值与源尺寸不同。
    ///
    /// # Errors
    ///
    /// 同 [`Self::geometry`]。
    pub fn output_extent(&self, source: Extent) -> Result<Extent, crate::DocumentError> {
        Ok(self.geometry(source)?.output())
    }

    /// 阶段名序列，供诊断与"只调一次"审计使用；直接取注册契约的阶段名。
    #[must_use]
    pub fn stages(&self) -> Vec<&'static str> {
        self.steps.iter().map(|s| s.contract().stage).collect()
    }

    /// 本计划实际采用的算子契约序列；编译与执行共用同一份声明。
    #[must_use]
    pub fn contracts(&self) -> Vec<StepContract> {
        self.steps.iter().map(|s| s.contract()).collect()
    }

    /// 本计划是否声明了需要源块临时量的算子。
    #[must_use]
    pub fn declares_temp(&self) -> bool {
        self.steps.iter().any(|s| s.contract().uses_temp)
    }

    /// 显影阶段的上游带值输入：缓存、I/O 与步骤都从这里取值。
    #[must_use]
    pub const fn develop_inputs(&self) -> DevelopInputs {
        self.recipe.develop
    }

    /// 与 [`Self::develop_inputs`] 同源的显影缓存键。
    #[must_use]
    pub fn develop_key(&self) -> String {
        self.recipe.develop_key.clone()
    }

    /// 计划里的五光调；全零时为 `None`。
    #[must_use]
    pub const fn light_adjustments(&self) -> Option<LightAdjustments> {
        self.recipe.light
    }

    /// 计划里的中灰反差；零时为 `None`。
    #[must_use]
    pub const fn contrast_adjustment(&self) -> Option<ContrastAdjustment> {
        self.recipe.contrast
    }

    /// 计划里的自然饱和度；零时为 `None`。
    #[must_use]
    pub const fn vibrance_adjustment(&self) -> Option<VibranceAdjustment> {
        self.recipe.vibrance
    }

    /// 计划里的统一饱和度；零时为 `None`。
    #[must_use]
    pub const fn saturation_adjustment(&self) -> Option<SaturationAdjustment> {
        self.recipe.saturation
    }

    /// 编译后的构图角、裁框、局部选区和修补点；执行侧只认这一份。
    #[must_use]
    pub const fn framing(&self) -> Framing {
        self.recipe.framing
    }

    #[must_use]
    pub const fn crop(&self) -> Option<CropRect> {
        self.recipe.crop
    }

    #[must_use]
    pub fn local_regions(&self) -> &[LocalRegion] {
        &self.recipe.local_regions
    }

    #[must_use]
    pub fn repair_spots(&self) -> &[crate::repair::RepairSpot] {
        &self.recipe.repair_spots
    }

    /// 活跃邻域阶段的半径表（去雾 → 清晰度 → 纹理）；全默认时为空，不建邻域 scratch。
    #[must_use]
    pub fn neighborhood_radii(&self) -> Vec<u32> {
        self.neighborhood_ops()
            .map_or_else(Vec::new, crate::neighborhood::NeighborhoodOps::radii)
    }

    /// 三项质感的带值配置；全默认时为 `None`。
    #[must_use]
    pub const fn neighborhood_ops(&self) -> Option<crate::neighborhood::NeighborhoodOps> {
        self.recipe.neighborhood
    }

    /// 是否有活跃的 C08 算子：修补点、降噪或锐化。
    ///
    /// 为假时源阶段走原有路径，不额外预留执行缓冲；为真时调用方要在分配前申请
    /// `Work` 租约（设计 D3）。
    #[must_use]
    pub fn c08_active(&self) -> bool {
        if !self.recipe.repair_spots.is_empty() {
            return true;
        }
        self.recipe
            .neighborhood
            .is_some_and(|ops| ops.denoise != 0.0 || ops.sharpen != 0.0)
    }

    /// 本计划消费的已绑定样点表及解释版本；无外部步骤时为 `None`。
    #[must_use]
    pub fn external_sample(&self) -> Option<(&SampleTable, u32)> {
        self.recipe
            .external()
            .first()
            .map(|(_, table, interpretation)| (table.as_ref(), *interpretation))
    }

    /// 计划里的普通图白平衡增益；RAW 或零偏移时为 `None`。
    #[must_use]
    pub const fn ordinary_white_balance_gains(&self) -> Option<[f32; 3]> {
        self.recipe.white_balance
    }
}

impl StepContract {
    /// 契约的规范串：供 C31 完整依赖判等使用。
    ///
    /// 含阶段名、版本、域、源分支、依赖角色、足迹类别、临时量与取消边界；
    /// 短摘要只作索引，判等以完整依赖为准（D1、C31-R06）。
    #[must_use]
    pub fn canonical(&self) -> String {
        format!(
            "{}|v{}|{}|{}|{}|{:?}|{}|{}",
            self.stage,
            self.version,
            self.domain,
            self.source_branch,
            self.dependency,
            self.footprint,
            self.uses_temp,
            self.cancel_boundary
        )
    }
}

impl PlanStep {
    /// 本步骤是否会施加**全局**用户曝光（局部渐变不算，见类型注释）。
    #[must_use]
    pub const fn touches_exposure(self) -> bool {
        matches!(
            self,
            Self::WorkingLinearGain { .. } | Self::DevelopRaw { .. }
        )
    }

    /// 本步骤是否是局部调整增益。
    #[must_use]
    pub const fn is_local_adjustment(self) -> bool {
        matches!(self, Self::LocalAdjustments)
    }

    /// 本步骤是否改变成片网格（裁剪）。
    #[must_use]
    pub const fn is_crop(self) -> bool {
        matches!(self, Self::Crop)
    }
}

impl ImagingSnapshot {
    /// 参数与源类型是否自洽：表外 key 直接拒绝，RAW 专用参数落到普通图上也拒绝。
    ///
    /// # Errors
    ///
    /// 见 [`PlanError`]。
    pub fn validate_params(&self) -> Result<(), PlanError> {
        // 版本组与源类型必须自洽：普通图不带 RAW 映射版本，RAW 必须带
        match (self.source_kind, self.versions.raw_mapping.is_some()) {
            (SourceKind::Ordinary, true) | (SourceKind::Raw, false) => {
                return Err(PlanError::InvalidVersionCombination);
            }
            _ => {}
        }
        for (key, value) in self.params.iter() {
            let spec = crate::spec_for_str(key)
                .ok_or_else(|| PlanError::UnknownParameter(key.to_string()))?;
            spec.validate(value, self.source_kind)
                .map_err(|e| match e {
                    crate::ParamError::UnsupportedForSource { .. } => {
                        PlanError::ParameterNotApplicable(key.to_string())
                    }
                    _ => PlanError::UnknownParameter(key.to_string()),
                })?;
        }
        Ok(())
    }
}

/// `ParamValue` 的规范文本：覆盖全部变体，避免以后新增参数时身份把它漏掉。
///
/// 文档身份（[`crate::document::EditDocument::canonical_parts`]）与快照身份共用这一份，
/// 否则同一个值会在两套身份里被写成不同文本，缓存与存档就对不上了。
pub(crate) fn canonical_value(value: &ParamValue) -> String {
    match value {
        ParamValue::F32(v) => format!("f32:{}", canonical_f32(*v)),
        ParamValue::I32(v) => format!("i32:{v}"),
        ParamValue::Bool(v) => format!("bool:{}", u8::from(*v)),
        ParamValue::Enum(v) => format!("enum:{v}"),
        ParamValue::Color(c) => format!(
            "color:{},{},{}",
            canonical_f32(c[0]),
            canonical_f32(c[1]),
            canonical_f32(c[2])
        ),
        ParamValue::Text(t) => format!("text:{}:{}", t.len(), t),
    }
}

/// 浮点取位模式做身份：与十进制打印格式无关，也不会把 `-0.0` 当成另一种请求。
pub(crate) fn canonical_f32(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

/// 裁剪的规范文本。`None` 与"覆盖全图"在文档层已归一，这里不再关心源尺寸。
pub(crate) fn canonical_crop(crop: Option<CropRect>) -> String {
    match crop {
        Some(c) => format!("{},{},{},{}", c.x, c.y, c.width, c.height),
        None => "none".to_string(),
    }
}

/// 构图角的规范文本。四分之一转先取模：4 次与 0 次是同一构图，
/// 身份不该取决于归一化有没有先跑过。
pub(crate) fn canonical_framing(framing: Framing) -> String {
    format!("{}:{}", framing.quarter_turns % 4, framing.angle_tenths)
}

/// 曲线的规范文本：固定通道顺序，单位线与"不设置"同写 `none`。
pub(crate) fn canonical_curves(curves: &Curves) -> String {
    CurveChannel::ALL
        .iter()
        .map(|channel| {
            let body = match curves.get(*channel) {
                Some(curve) if !curve.is_identity() => curve
                    .points
                    .iter()
                    .map(|point| format!("{}:{}", point.x, point.y))
                    .collect::<Vec<_>>()
                    .join(","),
                _ => "none".to_string(),
            };
            format!("{}={body}", channel.as_str())
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// 颜色混合的规范文本：固定色域顺序，中性色域不参与身份。
pub(crate) fn canonical_color_mix(mix: &ColorMix) -> String {
    HueBand::ALL
        .iter()
        .filter_map(|band| {
            let adjust = mix.get(*band);
            (!adjust.is_neutral()).then(|| {
                format!(
                    "{}={},{},{}",
                    band.as_str(),
                    adjust.hue_shift,
                    adjust.saturation,
                    adjust.lightness
                )
            })
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn canonical_target(target: &RenderTarget) -> String {
    match target {
        RenderTarget::Full => "full".to_string(),
        RenderTarget::Fit { width, height } => format!("fit:{width}x{height}"),
        RenderTarget::Region(r) => format!("region:{},{},{},{}", r.x, r.y, r.width, r.height),
    }
}

/// 带长度前缀的 FNV-1a/64。输入是"字段名+值"的交替序列。
#[must_use]
pub fn digest(parts: &[String]) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for part in parts {
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(PRIME);
        }
        // 分隔符：避免 "ab"+"c" 与 "a"+"bc" 撞在一起
        hash ^= 0xFF;
        hash = hash.wrapping_mul(PRIME);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests;

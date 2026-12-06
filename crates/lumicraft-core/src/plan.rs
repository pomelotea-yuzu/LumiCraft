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

use crate::analysis::{AnalysisBinding, AnalysisError, AnalysisRequestKey, extend_canonical};
use crate::document::{ColorMix, CropRect, CurveChannel, Curves, Framing, HueBand};
use crate::external::{
    BoundInput, ExternalError, ExternalRef, InputSlot, SUPPORTED_INTERPRETATIONS, SampleTable,
};
use crate::geometry::{Extent, FrameGeometry};
use crate::grid::PixelRegion;
use crate::local::LocalRegion;
use crate::param::{ParamSet, ParamValue, SourceKind};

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
        ) && self.source_interpretation == "1"
            && self.codec_policy == "2"
            && matches!(self.raw_mapping.as_deref(), None | Some("1"))
    }

    /// 文档 schema 与成像版本的合法组合（设计 §D3）。
    ///
    /// - schema 1（C04／C05）：engine 0.1.0 或 0.2.0；
    /// - schema 2（C06）：engine 0.3.0；
    /// - schema 3（C07）：engine 0.4.0；
    /// - schema 4（C08）：engine 0.5.0。
    ///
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
            _ => false,
        }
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
    /// **显影后**的局部调整：按源坐标权重在线性工作 RGB 上乘 `2^(Σ w×指数)`，alpha 不变。
    ///
    /// 它不算第二次全局曝光（`touches_exposure` 仍为 false）：全局 EV 的"只调一次"审计
    /// 与局部增益是两件事，混在一起会让 RAW 分流规则失去意义。
    LocalAdjustments,
    /// 四条点曲线（C06）。在质感之后、颜色混合与局部增益之前。
    Curves,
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
            Self::LocalAdjustments => "working.local_adjustments",
            Self::Curves => "working.curves",
            Self::ColorMix => "working.color_mix",
            Self::ExternalSample { .. } => "working.external_sample",
            Self::Framing => "compose.framing",
            Self::Crop => "compose.crop",
            #[cfg(test)]
            Self::SyntheticProbe { .. } => "test.synthetic_probe",
        }
    }
}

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

    /// 成像身份：同一快照不管要交付多大一片，这个值都一样（V11）。
    ///
    /// 参数自洽性由 [`RenderPlan::compile`] 与 [`Self::validate_params`] 负责，
    /// 身份函数本身只保证"同样的输入得到同样的串"。
    #[must_use]
    pub fn imaging_id(&self) -> String {
        digest(&self.canonical())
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
            self.versions.engine.clone(),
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

    /// [`Self::develop_key`] 的规范文本，供诊断与测试直接比对。
    #[must_use]
    pub fn canonical_develop(&self) -> Vec<String> {
        let mut parts = vec![
            "source".to_string(),
            self.source.as_hex().to_string(),
            "kind".to_string(),
            kind_str(self.source_kind).to_string(),
            "engine".to_string(),
            self.versions.engine.clone(),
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

/// 编译期成像配置：阶段顺序、激活与带值输入的唯一来源。
///
/// 这里的每个字段都只从快照解释一次。执行侧（点算子、源块、色彩、局部、构图）以及
/// 步骤诊断、成片几何、PNG 色型判断和 scratch 记账都读这一份，不回头重读快照。
/// 目标只决定取样、区域、块／带和临时量，不重建阶段表。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ImagingConfig {
    pub(crate) steps: Vec<PlanStep>,
    pub(crate) develop: DevelopInputs,
    pub(crate) develop_key: String,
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
    #[cfg(test)]
    probe: Option<f32>,
}

impl ImagingConfig {
    /// 一次解释快照：既有 getter 的口径逐项收拢到这里，数值核不变。
    ///
    /// # Errors
    ///
    /// 有引用却无绑定、引用与绑定不一致、槽位重复或解释不受支持。
    fn of(snapshot: &ImagingSnapshot, inputs: &[Arc<BoundInput>]) -> Result<Self, PlanError> {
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
        let steps = snapshot.steps();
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
        Ok(Self {
            steps,
            develop: snapshot.develop_inputs(),
            develop_key: snapshot.develop_key(),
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
            analysis: None,
            #[cfg(test)]
            probe: snapshot.synthetic_probe,
        })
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

    #[cfg(test)]
    pub(crate) const fn probe(&self) -> Option<f32> {
        self.probe
    }
}

/// 一份可执行的计划：成像侧身份 + 目标。
#[derive(Debug, Clone, PartialEq)]
pub struct RenderPlan {
    pub snapshot: ImagingSnapshot,
    pub target: RenderTarget,
    /// 成像侧步骤（同序、可对照）。
    pub steps: Vec<PlanStep>,
    /// 跨目标恒定。
    pub imaging_id: String,
    /// 目标相关。
    pub plan_id: String,
    /// 目标无关的一次解释结果；执行与诊断的唯一来源。
    config: ImagingConfig,
}

impl RenderPlan {
    /// 编译计划。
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
        target.validate().map_err(PlanError::Target)?;
        snapshot.validate_params()?;
        let config = ImagingConfig::of(snapshot, inputs)?;
        // 与 3.5 共用规则：非零 EV 必须恰好有一个步骤负责它
        let ev = snapshot.param_ev();
        if ev != 0.0 && !config.steps.iter().any(|s| s.touches_exposure()) {
            return Err(PlanError::ParameterNotApplicable("exposure.ev".to_string()));
        }
        let imaging_id = snapshot.imaging_id();
        let mut parts = snapshot.canonical();
        parts.push("target".to_string());
        parts.push(canonical_target(&target));
        let plan_id = digest(&parts);
        Ok(Self {
            snapshot: snapshot.clone(),
            target,
            steps: config.steps.clone(),
            imaging_id,
            plan_id,
            config,
        })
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
        target.validate().map_err(PlanError::Target)?;
        snapshot.validate_params()?;
        let config = ImagingConfig::of(snapshot, inputs)?;
        if expected.source_hex != snapshot.source.as_hex()
            || expected.develop_key != config.develop_key
            || binding.coverage.request() != expected
        {
            return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
        }
        let ev = snapshot.param_ev();
        if ev != 0.0 && !config.steps.iter().any(|s| s.touches_exposure()) {
            return Err(PlanError::ParameterNotApplicable("exposure.ev".to_string()));
        }
        let mut parts = snapshot.canonical();
        extend_canonical(&mut parts, binding);
        let imaging_id = digest(&parts);
        parts.push("target".to_string());
        parts.push(canonical_target(&target));
        let plan_id = digest(&parts);
        let mut config = config;
        config.analysis = Some(binding.clone());
        Ok(Self {
            snapshot: snapshot.clone(),
            target,
            steps: config.steps.clone(),
            imaging_id,
            plan_id,
            config,
        })
    }

    /// 目标无关的编译配置；执行侧只允许从这里取值。
    #[must_use]
    pub(crate) const fn config(&self) -> &ImagingConfig {
        &self.config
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
        self.config.curves.as_ref()
    }

    /// 计划携带的颜色混合算子。全中性时为 `None`。
    #[must_use]
    pub const fn mix_ops(&self) -> Option<&crate::ColorMixOps> {
        self.config.mix.as_ref()
    }

    /// 按源尺寸派生构图几何（预览、导出、PNG 颜色类型判断都走这一份）。
    ///
    /// # Errors
    ///
    /// 构图角越界，或裁框越出 G／有效源四边形。
    pub fn geometry(&self, source: Extent) -> Result<FrameGeometry, crate::DocumentError> {
        if self.config.crop.is_some() {
            FrameGeometry::new(source, self.config.framing, self.config.crop)
        } else {
            FrameGeometry::grid_of(source, self.config.framing)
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

    /// 阶段名序列，供诊断与"只调一次"审计使用。
    #[must_use]
    pub fn stages(&self) -> Vec<&'static str> {
        self.steps.iter().map(|s| s.stage()).collect()
    }

    /// 显影阶段的上游带值输入：缓存、I/O 与步骤都从这里取值。
    #[must_use]
    pub const fn develop_inputs(&self) -> DevelopInputs {
        self.config.develop
    }

    /// 与 [`Self::develop_inputs`] 同源的显影缓存键。
    #[must_use]
    pub fn develop_key(&self) -> String {
        self.config.develop_key.clone()
    }

    /// 计划里的五光调；全零时为 `None`。
    #[must_use]
    pub const fn light_adjustments(&self) -> Option<LightAdjustments> {
        self.config.light
    }

    /// 计划里的中灰反差；零时为 `None`。
    #[must_use]
    pub const fn contrast_adjustment(&self) -> Option<ContrastAdjustment> {
        self.config.contrast
    }

    /// 计划里的自然饱和度；零时为 `None`。
    #[must_use]
    pub const fn vibrance_adjustment(&self) -> Option<VibranceAdjustment> {
        self.config.vibrance
    }

    /// 计划里的统一饱和度；零时为 `None`。
    #[must_use]
    pub const fn saturation_adjustment(&self) -> Option<SaturationAdjustment> {
        self.config.saturation
    }

    /// 编译后的构图角、裁框、局部选区和修补点；执行侧只认这一份。
    #[must_use]
    pub const fn framing(&self) -> Framing {
        self.config.framing
    }

    #[must_use]
    pub const fn crop(&self) -> Option<CropRect> {
        self.config.crop
    }

    #[must_use]
    pub fn local_regions(&self) -> &[LocalRegion] {
        &self.config.local_regions
    }

    #[must_use]
    pub fn repair_spots(&self) -> &[crate::repair::RepairSpot] {
        &self.config.repair_spots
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
        self.config.neighborhood
    }

    /// 是否有活跃的 C08 算子：修补点、降噪或锐化。
    ///
    /// 为假时源阶段走原有路径，不额外预留执行缓冲；为真时调用方要在分配前申请
    /// `Work` 租约（设计 D3）。
    #[must_use]
    pub fn c08_active(&self) -> bool {
        if !self.config.repair_spots.is_empty() {
            return true;
        }
        self.config
            .neighborhood
            .is_some_and(|ops| ops.denoise != 0.0 || ops.sharpen != 0.0)
    }

    /// 本计划消费的已绑定样点表及解释版本；无外部步骤时为 `None`。
    #[must_use]
    pub fn external_sample(&self) -> Option<(&SampleTable, u32)> {
        self.config
            .external()
            .first()
            .map(|(_, table, interpretation)| (table.as_ref(), *interpretation))
    }

    /// 计划里的普通图白平衡增益；RAW 或零偏移时为 `None`。
    #[must_use]
    pub const fn ordinary_white_balance_gains(&self) -> Option<[f32; 3]> {
        self.config.white_balance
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
mod tests {
    use super::{
        DevelopInputs, ImageVersions, ImagingSnapshot, PlanError, PlanStep, RenderPlan,
        RenderTarget, SourceIdentity, TargetError, digest,
    };
    use crate::document::{ColorMix, CropRect, CurveChannel, Curves, Framing, HueBand};
    use crate::grid::PixelRegion;
    use crate::param::{C03_KEYS, Domain, ParamKey, ParamSet, ParamValue, SourceKind, c03_specs};

    fn versions() -> ImageVersions {
        ImageVersions {
            engine: "0.1.0".into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "1".into(),
        }
    }

    fn params(pairs: &[(&str, f32)], kind: SourceKind) -> ParamSet {
        let mut set = ParamSet::new();
        for (key, value) in pairs {
            let (domain, name) = key.split_once('.').unwrap();
            let domain = match domain {
                "exposure" => Domain::Exposure,
                "color" => Domain::Color,
                "tone" => Domain::Tone,
                "detail" => Domain::Detail,
                "skin" => Domain::Skin,
                other => panic!("测试里没有 {other} 域"),
            };
            let key = ParamKey::new(domain, name);
            // 表外 key 走手工拼装分支（下面专门有一条测试覆盖它）
            if c03_specs().iter().any(|s| s.key == key) {
                set.insert(&key, ParamValue::F32(*value), kind).unwrap();
            } else {
                set.insert_unchecked(&key, ParamValue::F32(*value));
            }
        }
        set
    }

    fn snapshot(kind: SourceKind, pairs: &[(&str, f32)]) -> ImagingSnapshot {
        let mut v = versions();
        v.raw_mapping = match kind {
            SourceKind::Raw => Some("1".into()),
            SourceKind::Ordinary => None,
        };
        ImagingSnapshot {
            source: SourceIdentity::new("a".repeat(64)),
            source_kind: kind,
            params: params(pairs, kind),
            crop: None,
            local_regions: Vec::new(),
            repair_spots: Vec::new(),
            framing: Framing::NEUTRAL,
            curves: Curves::default(),
            color_mix: ColorMix::default(),
            external_refs: Vec::new(),
            versions: v,
            revision: 7,
            synthetic_probe: None,
        }
    }

    /// C08：修补点与两条画质轴进入成像身份，但**不触发重新显影**（设计 D3）。
    #[test]
    fn c08_effects_change_the_imaging_id_but_not_the_develop_key() {
        let base = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
        let key = base.develop_key();

        let mut with_spot = base.clone();
        with_spot.repair_spots = vec![crate::repair::RepairSpot {
            id: 1,
            center: crate::document::GradientEnd { x: 10.5, y: 20.5 },
            radius: 12,
        }];
        assert_eq!(with_spot.develop_key(), key, "修补点不得触发重新显影");
        assert_ne!(
            with_spot.imaging_id(),
            base.imaging_id(),
            "修补点必须进入成像身份"
        );

        let mut with_quality = base.clone();
        with_quality
            .params
            .insert(
                &ParamKey::new(Domain::Detail, "sharpen"),
                ParamValue::F32(0.5),
                SourceKind::Raw,
            )
            .expect("锐化轴可写");
        assert_eq!(with_quality.develop_key(), key, "画质轴不得触发重新显影");
        assert_ne!(
            with_quality.imaging_id(),
            base.imaging_id(),
            "画质轴必须进入成像身份"
        );
    }

    #[test]
    fn identity_survives_across_targets_but_plans_differ() {
        // V11 的核心断言：100% 裁片与全尺寸成片必须来自同一成像身份，而不是"复用了同一个参数对象"
        let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let targets = [
            RenderTarget::Full,
            RenderTarget::Fit {
                width: 1200,
                height: 800,
            },
            RenderTarget::Region(PixelRegion {
                x: 40,
                y: 60,
                width: 800,
                height: 600,
            }),
        ];
        let plans: Vec<RenderPlan> = targets
            .iter()
            .map(|t| RenderPlan::compile(&s, *t).unwrap())
            .collect();
        let base = &plans[0];
        assert_eq!(base.imaging_id, s.imaging_id());
        for other in &plans[1..] {
            assert_eq!(
                other.imaging_id, base.imaging_id,
                "换了目标，成像身份不该变"
            );
            assert_eq!(other.steps, base.steps, "成像侧步骤序列必须同序一致");
            assert_ne!(other.plan_id, base.plan_id, "目标不同则计划身份必须可区分");
        }
        // 同目标重编译：两层身份都稳定
        let again = RenderPlan::compile(&s, targets[1]).unwrap();
        assert_eq!(again.plan_id, plans[1].plan_id);
        assert_eq!(again.imaging_id, plans[1].imaging_id);
    }

    #[test]
    fn parameter_insertion_order_does_not_change_the_identity() {
        let a = snapshot(
            SourceKind::Raw,
            &[
                ("exposure.ev", 0.5),
                ("color.temperature", -0.25),
                ("color.tint", 0.75),
            ],
        );
        let b = snapshot(
            SourceKind::Raw,
            &[
                ("color.tint", 0.75),
                ("exposure.ev", 0.5),
                ("color.temperature", -0.25),
            ],
        );
        assert_eq!(a.canonical(), b.canonical());
        assert_eq!(a.imaging_id(), b.imaging_id());
    }

    #[test]
    fn every_version_tag_and_source_change_is_distinguishable() {
        let base = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let base_id = base.imaging_id();
        let mut change = base.clone();
        change.versions.engine = "0.2.0".into();
        assert_ne!(
            change.imaging_id(),
            base_id,
            "engine_version 变化必须可区分"
        );
        let mut change = base.clone();
        change.versions.source_interpretation = "2".into();
        assert_ne!(change.imaging_id(), base_id, "源解释策略变化必须可区分");
        let mut change = base.clone();
        change.versions.codec_policy = "2".into();
        assert_ne!(change.imaging_id(), base_id, "编码政策变化必须可区分");
        let mut change = base.clone();
        change.source = SourceIdentity::new("b".repeat(64));
        assert_ne!(change.imaging_id(), base_id, "换了原片必须可区分");
        let mut change = base.clone();
        change.params = params(&[("exposure.ev", 1.000_000_1)], SourceKind::Ordinary);
        assert_ne!(change.imaging_id(), base_id, "参数末位变化也要能分辨");
        // 代次与负零不算新的成像：同一组值不该因为换个修订号就改观感
        let mut same = base.clone();
        same.revision = 9_999;
        assert_eq!(same.imaging_id(), base_id);
        let minus_zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", -0.0)]);
        let plus_zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.0)]);
        assert_eq!(
            minus_zero.imaging_id(),
            plus_zero.imaging_id(),
            "-0.0 与 0.0 是同一个请求"
        );
    }

    #[test]
    fn same_values_on_different_source_kinds_are_not_the_same_imaging() {
        // 同一组值在 NEF 与 JPG 上不等价（13 §4）：身份必须分开，缓存才不能串
        let ordinary = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let raw = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
        assert_ne!(ordinary.imaging_id(), raw.imaging_id());
        assert_eq!(
            ordinary.steps(),
            vec![
                PlanStep::NormalizeInput,
                PlanStep::WorkingLinearGain { ev: 1.0 }
            ]
        );
        assert_eq!(
            raw.steps(),
            vec![PlanStep::DevelopRaw {
                ev: 1.0,
                temperature_offset: 0.0,
                tint_offset: 0.0,
            }],
            "RAW 不得再产生工作图增益步骤"
        );
        assert_eq!(raw.imaging_id(), raw.imaging_id());
        let zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.0)]);
        assert_eq!(
            zero.steps(),
            vec![PlanStep::NormalizeInput],
            "零 EV 不该有增益步骤"
        );
    }

    #[test]
    fn compiled_plan_owns_its_snapshot() {
        // V14 的类型层保证：导出拿到的是快照副本，之后再改草稿也动不了在途任务
        let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let plan = RenderPlan::compile(&s, RenderTarget::Full).unwrap();
        let frozen = plan.plan_id.clone();
        let mut moved = s.clone();
        moved.params = params(&[("exposure.ev", 4.0)], SourceKind::Ordinary);
        assert_eq!(plan.plan_id, frozen, "原快照变了不得改写已编译的计划");
        assert_ne!(
            RenderPlan::compile(&moved, RenderTarget::Full)
                .unwrap()
                .plan_id,
            frozen
        );
    }

    #[test]
    fn targets_are_validated_before_any_work() {
        let s = snapshot(SourceKind::Ordinary, &[]);
        let e = RenderPlan::compile(
            &s,
            RenderTarget::Fit {
                width: 0,
                height: 600,
            },
        )
        .unwrap_err();
        assert_eq!(e, PlanError::Target(TargetError::Empty));
        let e = RenderPlan::compile(
            &s,
            RenderTarget::Region(PixelRegion {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 2,
            }),
        )
        .unwrap_err();
        assert_eq!(e, PlanError::Target(TargetError::Overflow));
        // Full 永远合法；Region 的边界包含与否属于 4.2（需要真实图像尺寸）
        assert!(RenderPlan::compile(&s, RenderTarget::Full).is_ok());
        assert_eq!(
            RenderTarget::Region(PixelRegion {
                x: 1,
                y: 2,
                width: 3,
                height: 4
            })
            .size(),
            Some((3, 4))
        );
        assert_eq!(RenderTarget::Full.size(), None);
    }

    #[test]
    fn unknown_parameters_are_refused_and_c05_color_offsets_are_admitted() {
        // C05：普通图的色温/色调是合法编辑；旧版本标签上的同值由迁移层按版本拒绝，
        // 普通图把非零轴直接送 RAW 显影接口仍由 io 层拒绝（C03-V08），三者互不代签。
        let s = snapshot(
            SourceKind::Ordinary,
            &[("exposure.ev", 1.0), ("color.temperature", 0.5)],
        );
        assert!(RenderPlan::compile(&s, RenderTarget::Full).is_ok());
        // 校验表之外的 key：今天进不来，但迁移期旧快照可能带着已下线或尚未上线的 key
        let mut stale = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
        stale.params = params(&[("skin.smooth", 0.5)], SourceKind::Raw);
        let e = RenderPlan::compile(&stale, RenderTarget::Full).unwrap_err();
        assert_eq!(e, PlanError::UnknownParameter("skin.smooth".to_string()));
        assert_eq!(e.to_string(), "param.unknown_key (skin.smooth)");
    }

    #[test]
    fn identity_covers_every_frozen_key() {
        // 三个稳定 key 都要参与身份，漏一个就等于那个参数改了也不刷新缓存
        let mut all = Vec::new();
        for key in C03_KEYS {
            all.push((key, 0.25f32));
        }
        let base = snapshot(SourceKind::Raw, &all);
        for i in 0..all.len() {
            let mut moved = all.clone();
            moved[i].1 = -0.25;
            assert_ne!(
                base.imaging_id(),
                snapshot(SourceKind::Raw, &moved).imaging_id(),
                "{} 的变化没有反映到身份里",
                C03_KEYS[i]
            );
        }
    }

    // ---- C04 任务 2.1：裁剪与渐变进入成像身份 ----

    fn crop() -> crate::CropRect {
        crate::CropRect {
            x: 4,
            y: 6,
            width: 80,
            height: 60,
        }
    }

    fn region(ev: f32) -> crate::LocalRegion {
        crate::LocalRegion::linear(
            1,
            crate::GradientEnd { x: 0.0, y: 0.0 },
            crate::GradientEnd { x: 100.0, y: 50.0 },
            ev,
        )
    }

    #[test]
    fn crop_and_gradient_change_the_imaging_identity() {
        // W06：单改裁剪或有效渐变都必须换成像身份，否则缓存会把旧成片端出来
        let base = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let base_id = base.imaging_id();
        let mut cropped = base.clone();
        cropped.crop = Some(crop());
        assert_ne!(cropped.imaging_id(), base_id, "改裁剪必须换成像身份");
        let mut local = base.clone();
        local.local_regions = vec![region(1.0)];
        assert_ne!(local.imaging_id(), base_id, "加局部渐变必须换成像身份");
        // 只改局部 EV 也算新成像
        let mut a = base.clone();
        a.local_regions = vec![region(1.0)];
        let mut b = base.clone();
        b.local_regions = vec![region(-1.0)];
        assert_ne!(a.imaging_id(), b.imaging_id());
        // 端点末位变化同样可分辨
        let mut c = base.clone();
        c.local_regions = vec![region(1.0)];
        let mut d = base.clone();
        d.local_regions = vec![crate::LocalRegion::linear(
            1,
            crate::GradientEnd { x: 0.0, y: 0.0 },
            crate::GradientEnd {
                x: 100.0,
                y: 50.000_004,
            },
            1.0,
        )];
        assert_ne!(c.imaging_id(), d.imaging_id());
        // 身份跨目标仍恒定
        let p1 = RenderPlan::compile(&cropped, RenderTarget::Full).unwrap();
        let p2 = RenderPlan::compile(
            &cropped,
            RenderTarget::Region(PixelRegion {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            }),
        )
        .unwrap();
        assert_eq!(p1.imaging_id, p2.imaging_id);
        assert_ne!(p1.plan_id, p2.plan_id);
    }

    #[test]
    fn develop_key_ignores_crop_and_gradient_but_not_global_params() {
        // 显影缓存键：改裁剪／改局部都不该重跑显影，改全局 EV 必须重跑
        let base = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
        let key = base.develop_key();
        let mut cropped = base.clone();
        cropped.crop = Some(crop());
        assert_eq!(cropped.develop_key(), key, "裁剪不得触发重新显影");
        assert_ne!(cropped.imaging_id(), base.imaging_id());
        let mut local = base.clone();
        local.local_regions = vec![region(2.0)];
        assert_eq!(local.develop_key(), key, "局部效果不得进显影缓存键");
        let mut moved = base.clone();
        moved.params = params(&[("exposure.ev", 1.5)], SourceKind::Raw);
        assert_ne!(moved.develop_key(), key, "全局曝光变了必须重显影");
        let mut versioned = base.clone();
        versioned.versions.engine = "0.2.0".into();
        assert_ne!(versioned.develop_key(), key, "成像语义版本变化必须作废缓存");
        // 编码策略只在成像/计划身份里，不得进工作图键
        let mut codec = base.clone();
        codec.versions.codec_policy = "2".into();
        assert_eq!(codec.develop_key(), key, "编码策略不进工作图键");
        assert_ne!(codec.imaging_id(), base.imaging_id());
        // 两个键的规范文本只差尾部两项，便于诊断时看清"缓存为什么命中"
        assert_eq!(
            cropped.canonical().len() - cropped.canonical_develop().len(),
            base.canonical().len() - base.canonical_develop().len()
        );
    }

    #[test]
    fn three_identity_layers_follow_the_field_table() {
        let ordinary = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.5)]);
        let dev = ordinary.develop_key();
        let img = ordinary.imaging_id();
        let plan = RenderPlan::compile(&ordinary, RenderTarget::Full)
            .unwrap()
            .plan_id;

        // 普通图上游：EV 变 ⇒ 三层都变
        let ev = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.6)]);
        assert_ne!(ev.develop_key(), dev);
        assert_ne!(ev.imaging_id(), img);
        assert_ne!(
            RenderPlan::compile(&ev, RenderTarget::Full)
                .unwrap()
                .plan_id,
            plan
        );
        // 普通图颜色偏移与十一项下游：显影键不变，成像与计划变
        for (key, value) in [
            ("color.temperature", 0.3),
            ("color.tint", -0.2),
            ("tone.brightness", 0.3),
            ("tone.contrast", 0.2),
            ("color.vibrance", 0.4),
            ("detail.texture", 0.25),
            ("detail.dehaze", -0.3),
        ] {
            let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.5), (key, value)]);
            assert_eq!(s.develop_key(), dev, "{key} 不该重跑显影");
            assert_ne!(s.imaging_id(), img, "{key} 必须换成像身份");
            assert_ne!(
                RenderPlan::compile(&s, RenderTarget::Full).unwrap().plan_id,
                plan,
                "{key} 必须换计划身份"
            );
        }
        // 裁剪与局部只换成像/计划
        let mut composed = ordinary.clone();
        composed.crop = Some(crop());
        composed.local_regions = vec![region(1.0)];
        assert_eq!(composed.develop_key(), dev);
        assert_ne!(composed.imaging_id(), img);
        // RAW 三轴都进显影键
        let raw = snapshot(SourceKind::Raw, &[("exposure.ev", 0.5)]);
        for (key, value) in [
            ("exposure.ev", 0.8),
            ("color.temperature", 0.3),
            ("color.tint", -0.2),
        ] {
            let s = snapshot(SourceKind::Raw, &[("exposure.ev", 0.5), (key, value)]);
            assert_ne!(s.develop_key(), raw.develop_key(), "RAW {key} 必须重显影");
            assert_ne!(s.imaging_id(), raw.imaging_id());
        }
        // raw_mapping 只属于 RAW；变化三层都换
        let mut mapped = raw.clone();
        mapped.versions.raw_mapping = Some("2".into());
        assert_ne!(mapped.develop_key(), raw.develop_key());
        assert_ne!(mapped.imaging_id(), raw.imaging_id());
        // 普通图持 raw_mapping、RAW 缺映射都是非法组合
        let mut bad = ordinary.clone();
        bad.versions.raw_mapping = Some("1".into());
        assert!(matches!(
            RenderPlan::compile(&bad, RenderTarget::Full),
            Err(PlanError::InvalidVersionCombination)
        ));
        let mut unmapped = raw.clone();
        unmapped.versions.raw_mapping = None;
        assert!(matches!(
            RenderPlan::compile(&unmapped, RenderTarget::Full),
            Err(PlanError::InvalidVersionCombination)
        ));
        // 目标只换计划身份
        let fit = RenderPlan::compile(
            &ordinary,
            RenderTarget::Fit {
                width: 8,
                height: 6,
            },
        )
        .unwrap();
        assert_eq!(fit.imaging_id, img);
        assert_ne!(fit.plan_id, plan);
        // 修订号不进任何一层；显式 ±0 与缺席在计划入口等价
        let mut revision = ordinary.clone();
        revision.revision = 9_999;
        assert_eq!(revision.develop_key(), dev);
        assert_eq!(revision.imaging_id(), img);
        let zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", -0.0)]);
        let absent = snapshot(SourceKind::Ordinary, &[]);
        assert_eq!(zero.develop_key(), absent.develop_key());
        assert_eq!(zero.imaging_id(), absent.imaging_id());
        // 参数写入顺序不影响身份（Snapshot 直接构造，不经账本）
        let a = snapshot(
            SourceKind::Ordinary,
            &[
                ("exposure.ev", 0.5),
                ("tone.brightness", 0.3),
                ("tone.contrast", 0.2),
            ],
        );
        let b = snapshot(
            SourceKind::Ordinary,
            &[
                ("tone.contrast", 0.2),
                ("exposure.ev", 0.5),
                ("tone.brightness", 0.3),
            ],
        );
        assert_eq!(a.canonical(), b.canonical());
        assert_eq!(a.develop_key(), b.develop_key());
    }

    #[test]
    fn develop_inputs_share_the_upstream_field_table() {
        let ordinary = snapshot(
            SourceKind::Ordinary,
            &[
                ("exposure.ev", 0.5),
                ("color.temperature", 0.3),
                ("tone.brightness", 0.2),
            ],
        );
        assert_eq!(
            ordinary.develop_inputs(),
            DevelopInputs {
                exposure_ev: 0.5,
                temperature: 0.0,
                tint: 0.0,
            },
            "普通图颜色偏移与下游项不进入显影输入"
        );
        let raw = snapshot(
            SourceKind::Raw,
            &[
                ("exposure.ev", 0.5),
                ("color.temperature", 0.3),
                ("color.tint", -0.2),
            ],
        );
        assert_eq!(
            raw.develop_inputs(),
            DevelopInputs {
                exposure_ev: 0.5,
                temperature: 0.3,
                tint: -0.2,
            }
        );
        let zero = snapshot(
            SourceKind::Raw,
            &[("exposure.ev", -0.0), ("color.temperature", 0.0)],
        );
        assert_eq!(
            zero.develop_inputs(),
            DevelopInputs {
                exposure_ev: 0.0,
                temperature: 0.0,
                tint: 0.0,
            }
        );
    }

    #[test]
    fn ordinary_white_balance_follows_ev_and_raw_keeps_axes_in_develop() {
        let ordinary = snapshot(
            SourceKind::Ordinary,
            &[
                ("exposure.ev", 0.5),
                ("color.temperature", 0.25),
                ("color.tint", -0.1),
            ],
        );
        assert_eq!(
            ordinary.steps(),
            vec![
                PlanStep::NormalizeInput,
                PlanStep::WorkingLinearGain { ev: 0.5 },
                PlanStep::OrdinaryWhiteBalance {
                    temperature_offset: 0.25,
                    tint_offset: -0.1,
                },
            ],
            "普通图校色必须排在一次 EV 之后"
        );
        let plan = RenderPlan::compile(&ordinary, RenderTarget::Full).unwrap();
        assert_eq!(
            plan.ordinary_white_balance_gains(),
            Some(crate::ordinary_white_balance_gains(0.25, -0.1))
        );
        let zero = snapshot(
            SourceKind::Ordinary,
            &[("exposure.ev", 0.5), ("color.temperature", 0.0)],
        );
        assert_eq!(
            zero.steps(),
            vec![
                PlanStep::NormalizeInput,
                PlanStep::WorkingLinearGain { ev: 0.5 }
            ],
            "零偏移不插校色步骤"
        );
        assert!(
            RenderPlan::compile(&zero, RenderTarget::Full)
                .unwrap()
                .ordinary_white_balance_gains()
                .is_none()
        );
        let raw = snapshot(
            SourceKind::Raw,
            &[
                ("exposure.ev", 0.5),
                ("color.temperature", 0.25),
                ("color.tint", -0.1),
            ],
        );
        assert_eq!(
            raw.steps(),
            vec![PlanStep::DevelopRaw {
                ev: 0.5,
                temperature_offset: 0.25,
                tint_offset: -0.1,
            }],
            "RAW 三轴仍在同一次显影里"
        );
        assert!(
            RenderPlan::compile(&raw, RenderTarget::Full)
                .unwrap()
                .ordinary_white_balance_gains()
                .is_none()
        );
    }

    #[test]
    fn curves_and_mix_sit_between_detail_and_local_gradient() {
        // C06 顺序：曲线 → 颜色混合 → 源坐标局部 → 构图取样 → 裁剪（设计 §D2）
        let mut s = snapshot(SourceKind::Ordinary, &[]);
        let mut curves = Curves::default();
        curves.set(
            CurveChannel::Rgb,
            Some(crate::ToneCurve {
                points: vec![
                    crate::CurvePoint { x: 0, y: 0 },
                    crate::CurvePoint { x: 2048, y: 2400 },
                    crate::CurvePoint {
                        x: crate::CURVE_TICKS,
                        y: crate::CURVE_TICKS,
                    },
                ],
            }),
        );
        s.curves = curves;
        s.color_mix.set(
            HueBand::Blue,
            crate::BandAdjust {
                hue_shift: 10,
                saturation: 20,
                lightness: -5,
            },
        );
        s.local_regions = vec![region(1.0)];
        s.framing = Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        };
        s.crop = Some(CropRect::full(2, 2));
        let plan = RenderPlan::compile(&s, RenderTarget::Full).unwrap();
        assert_eq!(
            plan.stages(),
            vec![
                "io.normalize",
                "working.curves",
                "working.color_mix",
                "working.local_adjustments",
                "compose.framing",
                "compose.crop"
            ]
        );
        // 三组新输入都进身份：改任一组都必须换 imaging_id
        let base = s.imaging_id();
        let mut turned = s.clone();
        turned.framing = Framing {
            quarter_turns: 2,
            angle_tenths: 0,
        };
        assert_ne!(turned.imaging_id(), base, "构图角必须进身份");
        let mut mixed = s.clone();
        mixed.color_mix.set(
            HueBand::Red,
            crate::BandAdjust {
                hue_shift: 0,
                saturation: 5,
                lightness: 0,
            },
        );
        assert_ne!(mixed.imaging_id(), base, "颜色混合必须进身份");
        let mut without_curves = s.clone();
        without_curves.curves = Curves::default();
        assert_ne!(without_curves.imaging_id(), base, "曲线必须进身份");
        // 只改下游（曲线 / 裁框 / 目标）不改显影缓存键
        assert_eq!(without_curves.develop_key(), s.develop_key());
    }

    #[test]
    fn steps_follow_develop_local_crop_order() {
        // 顺序语义（设计 §3）：显影 → 局部 → 裁剪；不得出现第二次全局曝光步骤
        let mut s = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
        s.local_regions = vec![region(2.0)];
        s.crop = Some(crop());
        assert_eq!(
            s.steps(),
            vec![
                PlanStep::DevelopRaw {
                    ev: 1.0,
                    temperature_offset: 0.0,
                    tint_offset: 0.0,
                },
                PlanStep::LocalAdjustments,
                PlanStep::Crop,
            ]
        );
        let plan = RenderPlan::compile(&s, RenderTarget::Full).unwrap();
        assert_eq!(
            plan.stages(),
            vec!["raw.develop", "working.local_adjustments", "compose.crop"]
        );
        assert_eq!(
            plan.steps.iter().filter(|st| st.touches_exposure()).count(),
            1,
            "全局曝光仍恰好由一步负责（局部增益不计入）"
        );
        // 普通图：规范化 → 全局增益 → 局部 → 裁剪
        let mut o = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.5)]);
        o.local_regions = vec![region(-1.0)];
        o.crop = Some(crop());
        assert_eq!(
            o.steps(),
            vec![
                PlanStep::NormalizeInput,
                PlanStep::WorkingLinearGain { ev: 0.5 },
                PlanStep::LocalAdjustments,
                PlanStep::Crop,
            ]
        );
        // EV 为 0 的渐变不产生步骤（像素确实没变），但身份仍随端点变化
        let mut zero = snapshot(SourceKind::Ordinary, &[]);
        zero.local_regions = vec![region(0.0)];
        assert_eq!(zero.steps(), vec![PlanStep::NormalizeInput]);
        assert_eq!(zero.imaging_id().len(), 16, "身份是定宽摘要");
    }

    #[test]
    fn empty_document_keeps_c03_identity_shape() {
        // C03 的兼容基线：无裁剪无渐变时规范文本只在尾部多出两个 "none"，
        // 步骤序列与阶段名与 C03 完全一致
        let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 2.0)]);
        assert_eq!(
            s.steps(),
            vec![
                PlanStep::NormalizeInput,
                PlanStep::WorkingLinearGain { ev: 2.0 }
            ]
        );
        let canonical = s.canonical();
        // C08 起尾部固定是 crop／local／repair／curves／color_mix 五组（构图角中性时不出现）
        assert_eq!(
            canonical[canonical.len() - 10..],
            [
                "crop",
                "none",
                "local",
                "",
                "repair",
                "",
                "curves",
                "rgb=none;red=none;green=none;blue=none",
                "color_mix",
                ""
            ]
        );
    }

    #[test]
    fn digest_is_not_confusable_by_field_boundaries() {
        // "ab"+"c" 不能与 "a"+"bc" 撞同一个身份
        assert_ne!(
            digest(&["ab".to_string(), "c".to_string()]),
            digest(&["a".to_string(), "bc".to_string()])
        );
        assert_eq!(
            digest(&["ab".to_string(), "c".to_string()]),
            digest(&["ab".to_string(), "c".to_string()])
        );
        assert_eq!(digest(&[]).len(), 16);
    }

    #[test]
    fn golden_identity_pins_the_canonical_format() {
        // 身份格式变了就等于所有缓存与存档对照失效：这条断言把它钉住
        let s = snapshot(
            SourceKind::Raw,
            &[("exposure.ev", 1.0), ("color.tint", -0.5)],
        );
        assert_eq!(s.imaging_id(), golden::RAW_ID);
        assert_eq!(
            RenderPlan::compile(&s, RenderTarget::Full).unwrap().plan_id,
            golden::RAW_FULL
        );
        assert_eq!(
            RenderPlan::compile(
                &s,
                RenderTarget::Fit {
                    width: 800,
                    height: 600
                }
            )
            .unwrap()
            .plan_id,
            golden::RAW_FIT
        );
    }

    #[test]
    fn neighborhood_radii_only_include_active_detail_params() {
        let plan = |pairs: &[(&str, f32)]| {
            RenderPlan::compile(&snapshot(SourceKind::Ordinary, pairs), RenderTarget::Full).unwrap()
        };
        assert!(
            plan(&[]).neighborhood_radii().is_empty(),
            "全默认时不得建邻域 scratch"
        );
        assert_eq!(
            plan(&[("detail.dehaze", 0.2)]).neighborhood_radii(),
            vec![32]
        );
        assert_eq!(
            plan(&[("detail.clarity", -0.3)]).neighborhood_radii(),
            vec![12]
        );
        assert_eq!(
            plan(&[("detail.texture", 0.4)]).neighborhood_radii(),
            vec![2]
        );
        assert_eq!(
            plan(&[
                ("detail.texture", 0.4),
                ("detail.dehaze", 0.2),
                ("detail.clarity", 0.1),
            ])
            .neighborhood_radii(),
            vec![32, 12, 2],
            "半径表按去雾 → 清晰度 → 纹理的固定次序"
        );
        // 显式 ±0 与缺席等价
        assert_eq!(
            plan(&[("detail.texture", 0.0)]).neighborhood_radii(),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn neighborhood_steps_follow_designed_order_and_skip_zero() {
        let neutral = snapshot(SourceKind::Ordinary, &[]);
        assert_eq!(
            neutral.steps(),
            vec![PlanStep::NormalizeInput],
            "全默认不插质感步骤"
        );
        let all = snapshot(
            SourceKind::Ordinary,
            &[
                ("detail.texture", 0.4),
                ("detail.dehaze", 0.2),
                ("detail.clarity", -0.3),
            ],
        );
        assert_eq!(
            all.steps(),
            vec![
                PlanStep::NormalizeInput,
                PlanStep::Dehaze { amount: 0.2 },
                PlanStep::Clarity { amount: -0.3 },
                PlanStep::Texture { amount: 0.4 },
            ],
            "质感步骤按去雾 → 清晰度 → 纹理"
        );
        let plan = RenderPlan::compile(&all, RenderTarget::Full).unwrap();
        assert_eq!(
            plan.stages(),
            vec![
                "io.normalize",
                "working.dehaze",
                "working.clarity",
                "working.texture"
            ]
        );
    }

    mod golden {
        // 由本机实测填入：改动规范文本或字段顺序都会让这三条同时红。
        // C04 起规范文本尾部多出 crop／local 两项（无裁剪无选区时写作 "none"／空串）；
        // C06 再加 curves／color_mix（中性写作固定串）与非中性的 framing；
        // C07 把 gradient 换成 local_regions：身份串因此再次换值；
        // C08 再加 repair_spots 段：身份串又一次换值。
        // 存档依赖的是 image_versions 与文档本身而非这个摘要，缓存是进程内的，
        // 所以这次换值不改变任何持久化语义——但它必须是有意识的改动，于是三条金值一起更新。
        pub const RAW_ID: &str = "b355657a64ebfea7";
        pub const RAW_FULL: &str = "ae72217b5495cb4f";
        pub const RAW_FIT: &str = "57ac92c0940ad99b";
    }

    #[test]
    fn local_regions_enter_imaging_identity_but_not_develop_key() {
        // C07：有效局部进 imaging_id；ID、禁用与中性区只是编辑事实，不改观感也不进键
        let base = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let imaging = base.imaging_id();
        let develop = base.develop_key();
        let mut effective = base.clone();
        effective.local_regions = vec![region(1.0)];
        assert_ne!(effective.imaging_id(), imaging, "有效局部必须换成像身份");
        assert_eq!(effective.develop_key(), develop, "局部不得重跑显影");
        // 只换 ID（同几何同参数）：观感相同，身份不变
        let mut renamed = effective.clone();
        renamed.local_regions[0].id = 9;
        assert_eq!(renamed.imaging_id(), effective.imaging_id());
        // 禁用与零值：不参与成像，也不进身份
        let mut disabled = effective.clone();
        disabled.local_regions[0].enabled = false;
        assert_eq!(disabled.imaging_id(), imaging);
        let mut neutral = base.clone();
        neutral.local_regions = vec![region(0.0)];
        assert_eq!(neutral.imaging_id(), imaging);
        // 参数变了就是另一张成片
        let mut brighter = base.clone();
        brighter.local_regions = vec![region(1.5)];
        assert_ne!(brighter.imaging_id(), effective.imaging_id());
    }

    #[test]
    fn document_schema_and_engine_must_be_a_known_pair() {
        let group = |engine: &str| ImageVersions {
            engine: engine.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        };
        for engine in [crate::LEGACY_ENGINE_VERSION, crate::C05_ENGINE_VERSION] {
            let versions = group(engine);
            assert!(versions.is_supported_group(), "{engine} 仍可读");
            assert!(
                versions.accepts_document_schema(crate::document::LEGACY_DOCUMENT_SCHEMA_VERSION)
            );
            assert!(
                !versions
                    .accepts_document_schema(crate::document::PREVIOUS_DOCUMENT_SCHEMA_VERSION)
            );
            assert!(!versions.accepts_document_schema(crate::DOCUMENT_SCHEMA_VERSION));
        }
        let previous = group(crate::PREVIOUS_ENGINE_VERSION);
        assert!(previous.is_supported_group());
        assert!(
            previous.accepts_document_schema(crate::document::PREVIOUS_DOCUMENT_SCHEMA_VERSION)
        );
        assert!(!previous.accepts_document_schema(crate::DOCUMENT_SCHEMA_VERSION));
        let current = group(crate::ENGINE_VERSION);
        assert!(current.is_supported_group());
        assert!(current.accepts_document_schema(crate::DOCUMENT_SCHEMA_VERSION));
        assert!(!current.accepts_document_schema(crate::document::LEGACY_DOCUMENT_SCHEMA_VERSION));
        assert!(
            !current.accepts_document_schema(crate::document::PREVIOUS_DOCUMENT_SCHEMA_VERSION)
        );
        assert!(!current.accepts_document_schema(5), "未来 schema 不认识");
        assert!(!group("0.9.0").is_supported_group(), "未来引擎不认识");
        // 编码策略变化仍整组拒绝
        let wrong_codec = ImageVersions {
            codec_policy: "1".into(),
            ..current
        };
        assert!(!wrong_codec.is_supported_group());
    }
}

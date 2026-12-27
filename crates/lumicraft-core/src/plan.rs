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
use crate::lut::{
    LocalLutBinding, LocalLutGroupBinding, LocalLutRef, LocalLutStackStep, LutError, VerifiedLut,
};
use crate::makeup::extend_makeup_canonical;
use crate::param::{ParamSet, ParamValue, SourceKind};
use crate::portrait::extend_portrait_canonical;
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

/// 源解释策略版本是否为本构建可读（V3-03/3.2）。
///
/// - `"1"`：自动识别策略（V3-02 及之前的存档）；
/// - `"1:srgb"` / `"1:p3"`：新策略下对无声明 JPEG 手动指定的输入解释。
///
/// 后缀只允许这两种已知值，未知串一律拒绝，不"尽力解释"。
#[must_use]
pub fn is_supported_interpretation(v: &str) -> bool {
    matches!(v, "1" | "1:srgb" | "1:p3")
        || matches!(
            v,
            "1:hdr-pq"
                | "1:hdr-iso_gain_map"
                | "1:hdr-apple_gain_map"
                | "1:hdr-pq:1:none"
                | "1:hdr-iso_gain_map:1:verified"
                | "1:hdr-apple_gain_map:1:verified"
        )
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
                | crate::MAKEUP_ENGINE_VERSION
                | crate::AUTO_MASK_ENGINE_VERSION
                | crate::COMPOSITION_ENGINE_VERSION
                | crate::FILM_ENGINE_VERSION
                | crate::LENS_ENGINE_VERSION
                | crate::RAW_DEVELOP_ENGINE_VERSION
                | crate::FRAME_EXTRAS_ENGINE_VERSION
                | crate::LIGHT_COLOR_ENGINE_VERSION
                | crate::MANUAL_MASK_ENGINE_VERSION
                | crate::SAMPLED_REPAIR_ENGINE_VERSION
                | crate::AUTO_SELECT_ENGINE_VERSION
                | crate::PORTRAIT_ENGINE_VERSION
                | crate::FEATURES_ENGINE_VERSION
                | crate::REFINE_ENGINE_VERSION
                | crate::PREVIOUS_REFINE_ENGINE_VERSION
                | crate::HDR_ENGINE_VERSION
                | crate::CREATIVE_STYLE_ENGINE_VERSION
                | crate::CREATIVE_STYLE_V2_ENGINE_VERSION
                | crate::PHOTO_BLUR_ENGINE_VERSION
                | crate::PHOTO_BLUR_V2_ENGINE_VERSION
                | crate::LAYER_COMPOSITION_ENGINE_VERSION
                | crate::GENERATIVE_ENGINE_VERSION
                | crate::SMOOTH_CURVE_ENGINE_VERSION
                | crate::LUT_STACK_ENGINE_VERSION
                | crate::LOCAL_REPAIR_ENGINE_VERSION
        ) && is_supported_interpretation(&self.source_interpretation)
            && (!self.source_interpretation.contains(":hdr-")
                || self.engine == crate::HDR_ENGINE_VERSION
                || self.engine == crate::CREATIVE_STYLE_ENGINE_VERSION
                || self.engine == crate::CREATIVE_STYLE_V2_ENGINE_VERSION
                || self.engine == crate::PHOTO_BLUR_ENGINE_VERSION
                || self.engine == crate::PHOTO_BLUR_V2_ENGINE_VERSION
                || self.engine == crate::LAYER_COMPOSITION_ENGINE_VERSION
                || self.engine == crate::GENERATIVE_ENGINE_VERSION
                || self.engine == crate::SMOOTH_CURVE_ENGINE_VERSION
                || self.engine == crate::LUT_STACK_ENGINE_VERSION
                || self.engine == crate::LOCAL_REPAIR_ENGINE_VERSION)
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
            crate::document::AUTO_MASK_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::AUTO_MASK_ENGINE_VERSION
            }
            crate::COMPOSITION_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::COMPOSITION_ENGINE_VERSION
            }
            crate::FILM_DOCUMENT_SCHEMA_VERSION => self.engine == crate::FILM_ENGINE_VERSION,
            crate::LENS_DOCUMENT_SCHEMA_VERSION => self.engine == crate::LENS_ENGINE_VERSION,
            crate::RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::RAW_DEVELOP_ENGINE_VERSION
            }
            crate::FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::FRAME_EXTRAS_ENGINE_VERSION
            }
            crate::LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::LIGHT_COLOR_ENGINE_VERSION
            }
            crate::MANUAL_MASK_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::MANUAL_MASK_ENGINE_VERSION
            }
            crate::SAMPLED_REPAIR_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::SAMPLED_REPAIR_ENGINE_VERSION
            }
            crate::AUTO_SELECT_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::AUTO_SELECT_ENGINE_VERSION
            }
            crate::PORTRAIT_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::PORTRAIT_ENGINE_VERSION
            }
            crate::FEATURES_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::FEATURES_ENGINE_VERSION
            }
            crate::REFINE_DOCUMENT_SCHEMA_VERSION => matches!(
                self.engine.as_str(),
                crate::REFINE_ENGINE_VERSION | crate::PREVIOUS_REFINE_ENGINE_VERSION
            ),
            crate::HDR_DOCUMENT_SCHEMA_VERSION => self.engine == crate::HDR_ENGINE_VERSION,
            crate::CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::CREATIVE_STYLE_ENGINE_VERSION
            }
            crate::CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::CREATIVE_STYLE_V2_ENGINE_VERSION
            }
            crate::PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::PHOTO_BLUR_ENGINE_VERSION
            }
            crate::PHOTO_BLUR_V2_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::PHOTO_BLUR_V2_ENGINE_VERSION
            }
            crate::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::LAYER_COMPOSITION_ENGINE_VERSION
            }
            crate::GENERATIVE_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::GENERATIVE_ENGINE_VERSION
            }
            crate::SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::SMOOTH_CURVE_ENGINE_VERSION
            }
            crate::LUT_STACK_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::LUT_STACK_ENGINE_VERSION
            }
            crate::LOCAL_REPAIR_DOCUMENT_SCHEMA_VERSION => {
                self.engine == crate::LOCAL_REPAIR_ENGINE_VERSION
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
            if document.has_local_repair_v2() {
                crate::LOCAL_REPAIR_ENGINE_VERSION.to_string()
            } else if document
                .photo_blur
                .as_ref()
                .is_some_and(|seg| seg.version >= crate::PHOTO_BLUR_V2_SEGMENT_VERSION)
            {
                crate::PHOTO_BLUR_V2_ENGINE_VERSION.to_string()
            } else if document
                .creative_style
                .as_ref()
                .is_some_and(|seg| seg.version >= crate::CREATIVE_STYLE_V2_SEGMENT_VERSION)
            {
                crate::CREATIVE_STYLE_V2_ENGINE_VERSION.to_string()
            } else if document.lut_stack.is_some() {
                crate::LUT_STACK_ENGINE_VERSION.to_string()
            } else if document.curves.has_smooth() {
                crate::SMOOTH_CURVE_ENGINE_VERSION.to_string()
            } else if document
                .generative
                .as_ref()
                .is_some_and(crate::GenerativeSegment::is_effective)
            {
                crate::GENERATIVE_ENGINE_VERSION.to_string()
            } else if document
                .layer_composition
                .as_ref()
                .is_some_and(crate::LayerComposition::is_effective)
            {
                crate::LAYER_COMPOSITION_ENGINE_VERSION.to_string()
            } else if document.photo_blur.is_some() {
                crate::PHOTO_BLUR_ENGINE_VERSION.to_string()
            } else if document.creative_style.is_some() {
                crate::CREATIVE_STYLE_ENGINE_VERSION.to_string()
            } else if document.hdr.is_some() {
                crate::HDR_ENGINE_VERSION.to_string()
            } else if let Some(segment) = &document.refine {
                if segment.version == 1 {
                    crate::PREVIOUS_REFINE_ENGINE_VERSION
                } else {
                    crate::REFINE_ENGINE_VERSION
                }
                .to_string()
            } else if document
                .portrait
                .as_ref()
                .is_some_and(|seg| seg.entries.iter().any(|entry| entry.features.is_some()))
            {
                crate::FEATURES_ENGINE_VERSION.to_string()
            } else if document.portrait.is_some() {
                crate::PORTRAIT_ENGINE_VERSION.to_string()
            } else if document
                .manual_masks
                .as_ref()
                .is_some_and(crate::manual_mask::ManualMaskSegment::has_auto_select)
            {
                crate::AUTO_SELECT_ENGINE_VERSION.to_string()
            } else if document.sampled_repairs.is_some() {
                crate::SAMPLED_REPAIR_ENGINE_VERSION.to_string()
            } else if document.manual_masks.is_some() {
                crate::MANUAL_MASK_ENGINE_VERSION.to_string()
            } else if document.light_color.is_some() {
                crate::LIGHT_COLOR_ENGINE_VERSION.to_string()
            } else if document.frame_extras.is_some() {
                crate::FRAME_EXTRAS_ENGINE_VERSION.to_string()
            } else if document.raw_develop.is_some() {
                crate::RAW_DEVELOP_ENGINE_VERSION.to_string()
            } else if document.lens_blur.is_some() {
                crate::LENS_ENGINE_VERSION.to_string()
            } else if document.film_style.is_some() {
                crate::FILM_ENGINE_VERSION.to_string()
            } else if document
                .composition
                .as_ref()
                .is_some_and(|stack| !stack.is_empty())
            {
                crate::COMPOSITION_ENGINE_VERSION.to_string()
            } else if document.has_auto_region() {
                crate::AUTO_MASK_ENGINE_VERSION.to_string()
            } else if document.makeup.is_some() {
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
    /// V4-13：文档里的有序 LUT 栈段（与旧单槽互斥）。与 `local_lut` 一样不进快照身份，
    /// 只有已核验附件编成组绑定后才追加成像身份。
    pub lut_stack: Option<crate::lut::LutStackSegment>,
    /// C19：当前方案已确认的合成栈；空／停用时旁路，不进显影键。
    /// 内容与素材绑定在窄编译入口追加身份，本体由服务按引用绑定。
    pub composition: Option<crate::CompositionStack>,
    /// C20：当前方案的胶片段。只有有效分量进成像身份；整段不进显影键。
    /// 算子版本与解释由 `FilmStyle::imaging_canonical` 追加，执行侧从此处派生。
    pub film_style: Option<crate::FilmStyle>,
    /// C21：当前方案的镜头虚化段（确认深度引用、焦点、强度）。只存设置，
    /// 不进显影键；深度对象本体与算子身份由窄编译入口在下游追加。
    pub lens_blur: Option<crate::LensBlurSlot>,
    /// V3-04：RAW 显影段（本版初值 + 手动覆盖）。只有 RAW 源可带。
    /// 逐片初值与有效显影项进成像身份与显影键；改变了显影像素，故两者都消费。
    pub raw_develop: Option<crate::raw_develop::RawDevelopSegment>,
    /// V3-07：构图扩展段。进成像身份与构图身份，不进显影键（不改变显影像素）。
    /// 中性段归一为缺段，缺段按旧 `framing`＋`crop` 行为。
    pub frame_extras: Option<crate::frame_extras::FrameExtras>,
    /// V3-08：全局光色段。进成像身份，不进显影键；停用组保留值不进成像身份。
    /// 中性段归一为缺段；缺段按原有曲线／八色域／全局参数行为。
    pub light_color: Option<crate::light_color::LightColorSegment>,
    /// V3-11：命名组合蒙版段。进成像身份与块键，不进显影键；中性段归一为缺段。
    /// 固定范围覆盖对象本体由服务按引用绑定，算子身份在下游追加。
    pub manual_masks: Option<crate::manual_mask::ManualMaskSegment>,
    /// V3-12：取样修复段。进成像身份与块键，不进显影键；空段归一为缺段。
    /// 固定范围覆盖对象本体由服务按引用绑定；所有项从修复前画面取样、按序合成。
    pub sampled_repairs: Option<crate::sampled_repair::SampledRepairSegment>,
    /// V3-15：按人精修段。范围对象本体由服务按引用绑定；预览与出片共用同一绑定。
    pub portrait: Option<crate::PortraitSegment>,
    /// V3-17：液化、脸形与身形段。只有生效组进成像身份，位移场在构图前求值。
    pub refine: Option<crate::RefineSegment>,
    /// V3-19：HDR 段（冻结输入解释 + 高光）。生效高光进成像身份，不进显影键；
    /// 输入分支与规则进 `versions.source_interpretation`，从而影响底图缓存键。
    pub hdr: Option<crate::HdrSegment>,
    /// V3-20：创意风格段（可换序调色、固定序光效与匹配映射）。生效分项进成像身份与块键，
    /// 不进显影键；参考路径/像素/缓存/试用态不进快照。对象由服务按引用绑定。
    pub creative_style: Option<crate::CreativeStyleSegment>,
    /// V3-21：景深与动态模糊段。生效子项进成像身份与块键，不进显影键；
    /// 深度对象/范围/保护本体由服务按引用绑定，算子身份在下游追加。
    pub photo_blur: Option<crate::PhotoBlurSegment>,
    /// V3-22：图层合成树。生效树进成像身份与块键，不进显影键；
    /// 素材与覆盖对象本体由服务按引用绑定，算子身份在下游追加。
    pub layer_composition: Option<crate::LayerComposition>,
    /// V3-25：生成式处理段（补片与画幅扩展）。生效项进成像身份；像素对象由服务注入。
    pub generative: Option<crate::GenerativeSegment>,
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
    /// V3-03/2.1 中间倍率：把成片 O 网格上的 `region` 取样到 `width×height` 物理像素。
    ///
    /// `region` 尺寸与输出尺寸可不同——小于输出时放大（>100%），大于输出时缩小
    /// （适窗与 100% 之间）。复用与 `Fit` 相同的 `scale_window` 取样算子，
    /// 只多一个"取样哪块成片矩形"的参数；`Fit` 是整幅、`Region` 是 1:1，二者不变。
    Scaled {
        region: PixelRegion,
        width: u32,
        height: u32,
    },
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
            Self::Fit { width, height } | Self::Scaled { width, height, .. } => {
                Some((width, height))
            }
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
            Self::Scaled {
                region,
                width,
                height,
            } => {
                if region.width == 0 || region.height == 0 || *width == 0 || *height == 0 {
                    return Err(TargetError::Empty);
                }
                region
                    .x
                    .checked_add(region.width)
                    .ok_or(TargetError::Overflow)?;
                region
                    .y
                    .checked_add(region.height)
                    .ok_or(TargetError::Overflow)?;
                u64::from(*width)
                    .checked_mul(u64::from(*height))
                    .ok_or(TargetError::Overflow)?;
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
    /// V3-19：HDR 高光。在曝光与白平衡之后、基础光色之前，只调整工作白以上的亮度。
    /// 只对带有效 HDR 段的版本出现；零 EV 不生成此步。
    HdrHighlight { ev: f32 },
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
    /// 取样修复（V3-12）：四种工具按列表顺序从修复前画面取样合成。与 [`Self::RepairSpots`]
    /// 共用源阶段执行，位于同一位置（全图点算子之后、降噪之前）。
    SampledRepairs,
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
    /// V3-15：逐人肤质→肤色→光影按稳定顺序合成，固定在 C17 美妆之后、曲线／LUT 之前。
    PortraitRefinement,
    /// V3-16：逐人五官→头发→妆容按稳定顺序合成，固定在 V3-15 精修之后、曲线／LUT 之前。
    FeatureRefinement,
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
    /// V3-08：明度曲线。在 RGB 曲线之前，取工作图线性亮度 Y 查表后三通道同加亮度差。
    LumaCurve,
    /// V3-08：自定义分色范围。八色域之后、分级之前。
    Split,
    /// V3-08：四区分级。分色之后、黑白之前（黑白开启时此步不生成）。
    Grading,
    /// V3-08：黑白混色。分级之后，三通道取同一灰度。
    Monochrome,
    /// 外部样点表：曲线之后、颜色混合之前，只消费票内已绑定的规范内容。
    ExternalSample { slot: InputSlot },
    /// 构图取样：四分之一转与细转（C06）。出现在局部之前的所有步骤之后、裁剪之前。
    Framing,
    /// 裁剪成片网格。出现在局部调整之后、取样／输出之前（顺序语义见设计 §3）。
    Crop,
    /// C21：完整照片格 P 上的镜头虚化（焦点/强度/深度遮挡）。在形变与构图之后、
    /// C19 照片层放置与合成之前、C20 整幅胶片之前。只在带深度绑定的窄编译入口出现。
    LensBlur,
    /// V3-21：完整照片格 P 上的景深散景（前后景独立强度、圆形/六边形、遮挡取样）。
    /// 在形变构图之后、照片层放置之前；自动来源依赖确认深度对象，手工来源无需深度。
    DepthOfField,
    /// V3-21：完整照片格 P 上的方向/径向动态模糊（长度、衰减、范围与保护）。
    /// 紧随景深之后、照片层放置之前；不依赖深度。
    MotionBlur,
    /// C19：O 网格上的有序层合成（预乘 source-over）。只在带合成绑定的窄编译入口出现。
    CompositionLayers,
    /// C20：完整 O 格上的胶片质感（影调曲线）。质感 → 辉光 → 颗粒，固定次序。
    FilmTexture,
    /// C20：完整 O 格上的有限高光辉光（有限可分离高斯，跨块 halo）。
    FilmGlow,
    /// C20：完整 O 格上的确定性颗粒（原片指纹 + O 坐标）。
    FilmGrain,
    /// V3-20：源图调色（渐变/双色调/选择性/分区/胶片色调/参考匹配），按稳定顺序在
    /// 单 LUT 之后、混色之前执行。每步为有界代理差值回写，逐像素。
    CreativeColor,
    /// V3-20：构图后光效（褪色/暗角/光斑/漏光/局部光照/柔焦/辉光/颗粒扩展），
    /// 在 C20 胶片之后、取样输出之前。点效果逐像素，柔焦/辉光为有限邻域。
    CreativeEffects,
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
            Self::HdrHighlight { .. } => "working.hdr_highlight",
            Self::LightAdjustments(_) => "working.light",
            Self::ContrastAdjustment(_) => "working.contrast",
            Self::VibranceAdjustment(_) => "working.vibrance",
            Self::SaturationAdjustment(_) => "working.saturation",
            Self::RepairSpots => "working.repair",
            Self::SampledRepairs => "working.sampled_repair",
            Self::Denoise { .. } => "working.denoise",
            Self::Dehaze { .. } => "working.dehaze",
            Self::Clarity { .. } => "working.clarity",
            Self::Texture { .. } => "working.texture",
            Self::Sharpen { .. } => "working.sharpen",
            Self::SkinRefinement => "working.skin_refinement",
            Self::Makeup => "working.makeup",
            Self::PortraitRefinement => "working.portrait_refinement",
            Self::FeatureRefinement => "working.feature_refinement",
            Self::GeometricWarp => "working.geometric_warp",
            Self::LocalAdjustments => "working.local_adjustments",
            Self::Curves => "working.curves",
            Self::Composite => "working.composite",
            Self::LocalLut => "working.local_lut",
            Self::ColorMix => "working.color_mix",
            Self::LumaCurve => "working.luma_curve",
            Self::Split => "working.split",
            Self::Grading => "working.grading",
            Self::Monochrome => "working.monochrome",
            Self::ExternalSample { .. } => "working.external_sample",
            Self::Framing => "compose.framing",
            Self::Crop => "compose.crop",
            Self::LensBlur => "working.lens_blur",
            Self::DepthOfField => "working.depth_of_field",
            Self::MotionBlur => "working.motion_blur",
            Self::CompositionLayers => "compose.layers",
            Self::FilmTexture => "film.texture",
            Self::FilmGlow => "film.glow",
            Self::FilmGrain => "film.grain",
            Self::CreativeColor => "creative.color",
            Self::CreativeEffects => "creative.effects",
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
    #[allow(clippy::too_many_lines, reason = "逐步骤固定契约表，拆开反丢对应关系")]
    pub const fn contract(self) -> StepContract {
        let domain = "working.linear.rgba.f32";
        let (dependency, footprint, uses_temp, cancel) = match self {
            Self::NormalizeInput => ("none", FootprintKind::Source, false, "atomic"),
            Self::DevelopRaw { .. } => ("none", FootprintKind::Source, true, "atomic"),
            Self::WorkingLinearGain { .. }
            | Self::OrdinaryWhiteBalance { .. }
            | Self::HdrHighlight { .. }
            | Self::LightAdjustments(_)
            | Self::ContrastAdjustment(_)
            | Self::VibranceAdjustment(_)
            | Self::SaturationAdjustment(_) => ("none", FootprintKind::PerPixel, false, "block"),
            Self::RepairSpots | Self::SampledRepairs => {
                ("none", FootprintKind::FiniteNeighborhood, true, "block")
            }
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
            Self::PortraitRefinement => (
                "portrait.skin+protection",
                FootprintKind::FiniteNeighborhood,
                true,
                "block",
            ),
            Self::FeatureRefinement => (
                "features.range+protection",
                FootprintKind::FiniteNeighborhood,
                true,
                "block",
            ),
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
            Self::LumaCurve | Self::Split | Self::Grading | Self::Monochrome => {
                ("none", FootprintKind::PerPixel, false, "block")
            }
            Self::ExternalSample { .. } => (
                "external.sample_table",
                FootprintKind::External,
                false,
                "block",
            ),
            Self::Framing => ("none", FootprintKind::Reprojection, true, "block"),
            Self::Crop => ("none", FootprintKind::PerPixel, false, "atomic"),
            // C21：散景是 P 格有限邻域（半经 Rmax≤48），依赖确认深度对象。
            Self::LensBlur => (
                "depth.object",
                FootprintKind::FiniteNeighborhood,
                true,
                "block",
            ),
            // V3-21：景深为 P 格有限邻域（自动来源依赖深度对象），动态模糊为
            // 有限邻域拖影（无深度依赖），两者都不安全裁小。
            Self::DepthOfField => (
                "depth.object",
                FootprintKind::FiniteNeighborhood,
                true,
                "block",
            ),
            Self::MotionBlur => ("none", FootprintKind::FiniteNeighborhood, true, "block"),
            Self::CompositionLayers => {
                ("composition.layers", FootprintKind::External, true, "block")
            }
            // C20：质感与颗粒逐像素；辉光从完整 O 格高光取有限邻域（halo=R）。
            Self::FilmTexture => ("none", FootprintKind::PerPixel, false, "block"),
            Self::FilmGlow => ("none", FootprintKind::FiniteNeighborhood, true, "block"),
            Self::FilmGrain => ("none", FootprintKind::PerPixel, false, "block"),
            Self::CreativeColor => ("none", FootprintKind::PerPixel, false, "block"),
            // V3-20：柔焦/辉光为有限邻域，需从后往前扩展邻域（设计 §5）。
            Self::CreativeEffects => ("none", FootprintKind::FiniteNeighborhood, true, "block"),
            #[cfg(test)]
            Self::SyntheticProbe { .. } => ("none", FootprintKind::PerPixel, false, "block"),
        };
        let source_branch = match self {
            Self::NormalizeInput
            | Self::WorkingLinearGain { .. }
            | Self::OrdinaryWhiteBalance { .. } => "ordinary",
            Self::DevelopRaw { .. } => "raw",
            // V3-19：HdrHighlight 及其余步骤两者皆可。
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
    /// C19：合成栈／素材／主体裁切绑定非法或与快照不一致。
    Composition(crate::CompositionError),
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
            Self::Composition(error) => write!(f, "composition.{error}"),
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
    /// Fixed coverage used by enabled masks and sampled repairs, in first-use order.
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "此处按算子顺序汇总整份快照的固定范围依赖"
    )]
    pub fn range_object_ids(&self) -> Vec<&str> {
        use crate::manual_mask::{ComponentGeometry, MaskComponent};
        use crate::sampled_repair::{RepairEntry, RepairShape};
        fn add<'a>(ids: &mut Vec<&'a str>, id: &'a str) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        fn components<'a>(ids: &mut Vec<&'a str>, list: &'a [MaskComponent]) {
            for item in list
                .iter()
                .filter(|item| item.enabled && item.geometry.is_effective())
            {
                match &item.geometry {
                    ComponentGeometry::ColorRange { object_id, .. }
                    | ComponentGeometry::LuminanceRange { object_id, .. }
                    | ComponentGeometry::Automatic { object_id, .. } => add(ids, object_id),
                    _ => {}
                }
            }
        }
        fn shape<'a>(ids: &mut Vec<&'a str>, shape: &'a RepairShape) {
            if let RepairShape::Area {
                components: parts, ..
            } = shape
            {
                components(ids, parts);
            }
        }
        let mut ids = Vec::new();
        if let Some(segment) = &self.manual_masks {
            for mask in segment.masks.iter().filter(|mask| mask.enabled) {
                components(&mut ids, &mask.components);
                for cover in [&mask.boundary, &mask.protection].into_iter().flatten() {
                    add(&mut ids, &cover.object_id);
                }
            }
        }
        if let Some(segment) = &self.sampled_repairs {
            for entry in &segment.items {
                if let RepairEntry::Sampled(repair) = entry
                    && entry.is_effective()
                {
                    for id in &repair.range_refs {
                        add(&mut ids, id);
                    }
                    shape(&mut ids, &repair.target);
                    if let Some(protection) = &repair.protection {
                        shape(&mut ids, &protection.shape);
                    }
                    for cover in [
                        &repair.boundary,
                        &repair.protection_cover,
                        &repair.donor_cover,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        add(&mut ids, &cover.object_id);
                    }
                }
            }
        }
        // V3-15：逐人精修的皮肤/保护范围对象须随快照解析（生效条目才需要）。
        if let Some(segment) = &self.portrait {
            for entry in segment
                .entries
                .iter()
                .filter(|entry| entry.skin_is_effective())
            {
                for id in [&entry.skin_object_id, &entry.protection_object_id]
                    .into_iter()
                    .flatten()
                {
                    add(&mut ids, id);
                }
            }
            // V3-16：五官/头发/妆容各部位的范围/保护对象随快照解析。
            for entry in &segment.entries {
                if let Some(features) = &entry.features {
                    if !features.is_effective() {
                        continue;
                    }
                    for id in features.range_object_ids() {
                        add(&mut ids, id);
                    }
                }
            }
        }
        if let Some(segment) = &self.refine {
            for id in segment.range_object_ids() {
                add(&mut ids, id);
            }
        }
        // V3-20：创意风格生效分项的作用范围与皮肤保护对象须随快照解析；
        // 停用项不进依赖，不挡出片（设计 §6 / 审阅 R4）。
        if let Some(segment) = &self.creative_style {
            for id in segment.range_object_ids() {
                add(&mut ids, id);
            }
        }
        // V3-21：景深与动态模糊生效子项的作用范围与保护副本对象须随快照解析；
        // 停用/零值不进依赖，深度对象由独立附件路径核验（设计 §5/§6）。
        if let Some(segment) = &self.photo_blur {
            for id in segment.range_object_ids() {
                add(&mut ids, id);
            }
        }
        // V3-15：启用的肤色保护范围对象须随快照解析。
        if let Some(protection) = self
            .light_color
            .as_ref()
            .and_then(|segment| segment.skin_protection.as_ref())
            && protection.enabled
            && !protection.range_object_id.is_empty()
        {
            add(&mut ids, &protection.range_object_id);
        }
        ids
    }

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
                | crate::AUTO_MASK_ENGINE_VERSION
                | crate::COMPOSITION_ENGINE_VERSION
                | crate::FILM_ENGINE_VERSION
                | crate::LENS_ENGINE_VERSION
                | crate::RAW_DEVELOP_ENGINE_VERSION
                | crate::FRAME_EXTRAS_ENGINE_VERSION
                | crate::LIGHT_COLOR_ENGINE_VERSION
                | crate::MANUAL_MASK_ENGINE_VERSION
                | crate::SAMPLED_REPAIR_ENGINE_VERSION
                | crate::AUTO_SELECT_ENGINE_VERSION
                | crate::PORTRAIT_ENGINE_VERSION
                | crate::FEATURES_ENGINE_VERSION
                | crate::REFINE_ENGINE_VERSION
                | crate::PREVIOUS_REFINE_ENGINE_VERSION
                | crate::HDR_ENGINE_VERSION
                | crate::CREATIVE_STYLE_ENGINE_VERSION
                | crate::CREATIVE_STYLE_V2_ENGINE_VERSION
                | crate::PHOTO_BLUR_ENGINE_VERSION
                | crate::PHOTO_BLUR_V2_ENGINE_VERSION
                | crate::LAYER_COMPOSITION_ENGINE_VERSION
                | crate::GENERATIVE_ENGINE_VERSION
                | crate::SMOOTH_CURVE_ENGINE_VERSION
                | crate::LUT_STACK_ENGINE_VERSION
                | crate::LOCAL_REPAIR_ENGINE_VERSION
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
        snapshot.manual_masks = None;
        snapshot.canonical()
    }

    /// 身份的规范文本。抽出来是为了让测试能直接断言"顺序无关"，而不是只看摘要相等。
    #[must_use]
    #[allow(clippy::too_many_lines, reason = "身份按固定顺序逐段编码")]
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
        // 全部非默认参数；缺席与显式 ±0 在计划入口就等价，不依赖账本先归一化。
        // V3-08：停用组内的参数值被旁路，不进成像身份（审阅 R5），但保留在内容身份里。
        for (key, value) in self.params.iter() {
            if crate::document::is_default_value(key, value) {
                continue;
            }
            if self.param_is_bypassed(key) {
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
        // V3-07：构图扩展段进完整成像身份（改观感），但不进显影键；
        // 中性段贡献空串，缺段与显式中性落到同一身份（审阅 R4）。
        if let Some(extras) = self.frame_extras.as_ref() {
            parts.extend(extras.canonical());
        }
        // V3-08：光色段只把实际生效的部分计入成像身份；停用组保留值不击穿缓存。
        if let Some(segment) = self.light_color.as_ref() {
            parts.extend(segment.imaging_canonical());
        }
        // V3-11：手动蒙版段只把实际生效的部分计入成像身份（审阅 R3）；
        // 改名、停用组件与中性参数不击穿缓存，但有效蒙版的几何/边缘/笔迹/范围对象计入。
        if let Some(segment) = self.manual_masks.as_ref() {
            parts.extend(segment.imaging_canonical());
        }
        // V3-12：取样修复段只把生效项计入成像身份；停用／零强度项不击穿缓存。
        if let Some(segment) = self.sampled_repairs.as_ref() {
            parts.push("sampled_repairs".to_string());
            parts.push(segment.imaging_canonical());
        }
        // V3-17：形变段只把生效的两组计入成像身份；停用组与中性笔不击穿缓存。
        if let Some(segment) = self.refine.as_ref()
            && segment.is_effective()
        {
            parts.extend(segment.imaging_canonical());
        }
        // V3-19：HDR 段把冻结输入解释与生效高光计入成像身份；输入解释已经在
        // `versions.source_interpretation` 里影响底图缓存键，这里补高光与开关。
        if let Some(segment) = self.hdr.as_ref() {
            parts.extend(segment.imaging_canonical_parts());
        }
        // V3-20：创意风格段只把生效分项与完整有效顺序计入成像身份；关闭/零值不击穿。
        if let Some(segment) = self.creative_style.as_ref()
            && segment.is_effective()
        {
            parts.extend(segment.imaging_canonical());
        }
        // V3-21：景深与动态模糊段只把生效子项计入成像身份；停用/零值不击穿缓存。
        if let Some(segment) = self.photo_blur.as_ref()
            && segment.is_effective()
        {
            parts.extend(segment.imaging_canonical());
        }
        // V3-25：生成段只把生效补片与扩图计入成像身份；停用项保留数据不击穿缓存。
        if let Some(segment) = self.generative.as_ref()
            && segment.is_effective()
        {
            parts.extend(segment.imaging_canonical());
        }
        let curves_enabled = self
            .light_color
            .as_ref()
            .is_none_or(|segment| segment.groups.curves);
        parts.push("curves".to_string());
        parts.push(if curves_enabled {
            canonical_curves(&self.curves)
        } else {
            "disabled".to_string()
        });
        parts.push("color_mix".to_string());
        parts.push(canonical_color_mix(&self.color_mix));
        for reference in &self.external_refs {
            parts.extend(reference.canonical());
        }
        // C19：合成栈内容进成像身份（停用或空栈不追加）；素材内容由窄编译入口另附。
        if let Some(stack) = self.composition.as_ref() {
            parts.extend(stack.canonical());
        }
        // V3-22：图层合成树内容进成像身份（停用或空树不追加）；素材身份由窄编译入口另附。
        if let Some(tree) = self.layer_composition.as_ref() {
            parts.extend(tree.canonical());
        }
        // C20：只有有效分量进成像身份；关闭或零值即使入档也不改变观感与身份。
        if let Some(style) = self.film_style.as_ref()
            && style.has_effective()
        {
            parts.extend(style.imaging_canonical());
        }
        // C21：生效的镜头虚化槽进成像身份（对象引用/焦点/强度/解释）；
        // 合法停用或零强度不改变观感与身份。深度对象内容由窄编译入口另附身份。
        if let Some(slot) = self.lens_blur.as_ref()
            && slot.is_effective()
        {
            parts.extend(slot.canonical());
        }
        // V3-04：RAW 显影段的逐片初值与有效显影项进成像身份。
        if let Some(seg) = self.raw_develop.as_ref() {
            parts.extend(seg.canonical());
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
            !matches!(
                region.geometry,
                crate::local::RegionGeometry::Person { .. }
                    | crate::local::RegionGeometry::Auto { .. }
            )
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
        snapshot.lut_stack = None;
        snapshot.external_refs.clear();
        snapshot.composition = None;
        snapshot.layer_composition = None;
        snapshot.film_style = None;
        snapshot.lens_blur = None;
        snapshot.light_color = None;
        snapshot.refine = None;
        snapshot.creative_style = None;
        // V3-21：景深与动态模糊是下游步骤，重估/显影分析时剔除。
        snapshot.photo_blur = None;
        // V3-25：生成式是下游步骤，显影/分析剔除。
        snapshot.generative = None;
        snapshot
    }

    /// 曝光前底图缓存键（V3-01）：普通图把 `exposure.ev` 从显影规范里剔除后取摘要，
    /// 得到只依赖源内容身份、方向、色彩解释、解码策略与引擎版本的键——改 EV 不击穿，
    /// 换源不串图。普通图工作图 = 0 EV 底图 + 一次线性增益，故底图可跨 EV 共享。
    ///
    /// RAW 的曝光参与显影，没有"曝光后增益"这层，底图键退化成 [`Self::develop_key`]
    /// 原样返回（调用方只对普通图启用底图复用，这里保持语义完整以防误用）。
    #[must_use]
    pub fn base_develop_key(&self) -> String {
        if self.source_kind == SourceKind::Raw {
            return self.develop_key();
        }
        // 普通图的 develop 参数只有 exposure.ev（`develop_param_keys`），剔除后底图
        // 不依赖任何参数，只由源内容身份、方向（已含在 source 解释里）、色彩解释、
        // 解码策略与引擎版本决定。与 canonical_develop 共用同一套取值，保证同源。
        let parts = vec![
            "source".to_string(),
            self.source.as_hex().to_string(),
            "kind".to_string(),
            kind_str(self.source_kind).to_string(),
            "engine".to_string(),
            self.imaging_engine().to_string(),
            "interpretation".to_string(),
            self.versions.source_interpretation.clone(),
            "codec".to_string(),
            self.versions.codec_policy.clone(),
        ];
        digest(&parts)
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
            // V3-04：显影旋钮改变工作图像素，逐片初值与有效值都进显影键。
            // 只改下游项（曲线/LUT/显示目标/倍率）时这一段不变，完整显影图仍可复用。
            if let Some(seg) = self.raw_develop.as_ref() {
                parts.extend(seg.develop_canonical());
            }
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
    #[allow(clippy::too_many_lines, reason = "步骤按设计 §2 固定顺序逐项生成")]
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
        // V3-19：HDR 高光固定在曝光与白平衡之后、基础光色之前；零 EV 不生成此步。
        if let Some(segment) = self.hdr.as_ref()
            && let Some(ops) = crate::HdrHighlightOps::from_ev(segment.effective_highlight_ev())
        {
            steps.push(PlanStep::HdrHighlight {
                ev: ops.ev_for_plan(),
            });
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
        if self.sampled_repairs.as_ref().is_some_and(|seg| {
            seg.items
                .iter()
                .any(crate::sampled_repair::RepairEntry::is_effective)
        }) {
            steps.push(PlanStep::SampledRepairs);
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
        // V3-08：明度曲线在 RGB 曲线之前；受光色段的曲线组开关控制。
        let light = self.light_color.as_ref();
        let curves_enabled = light.is_none_or(|seg| seg.groups.curves);
        if curves_enabled
            && light.is_some_and(|seg| {
                seg.luma_curve
                    .as_ref()
                    .is_some_and(|curve| !curve.is_identity())
            })
        {
            steps.push(PlanStep::LumaCurve);
        }
        if curves_enabled && !self.curves.is_neutral() {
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
        let split_enabled = light.is_none_or(|seg| seg.groups.split);
        if split_enabled && !self.color_mix.is_neutral() {
            steps.push(PlanStep::ColorMix);
        }
        // V3-08：自定义分色 → 分级 → 黑白。黑白开启时暂停分级（保留值不生成步骤）。
        let mono_on = light.is_some_and(|seg| seg.monochrome.as_ref().is_some_and(|m| m.enabled));
        if split_enabled
            && light.is_some_and(|seg| seg.split.as_ref().is_some_and(|split| !split.is_neutral()))
        {
            steps.push(PlanStep::Split);
        }
        let grading_enabled = light.is_none_or(|seg| seg.groups.grading);
        if grading_enabled
            && !mono_on
            && light.is_some_and(|seg| {
                seg.grading
                    .as_ref()
                    .is_some_and(|grade| !grade.is_neutral())
            })
        {
            steps.push(PlanStep::Grading);
        }
        if mono_on {
            steps.push(PlanStep::Monochrome);
        }
        if self.local_regions.iter().any(LocalRegion::is_effective) {
            steps.push(PlanStep::LocalAdjustments);
        }
        if !self.framing.is_neutral() || self.frame_extras.is_some() {
            steps.push(PlanStep::Framing);
        }
        if self.crop.is_some() {
            steps.push(PlanStep::Crop);
        }
        // V3-21：景深 → 动态模糊，紧随构图/裁剪之后（与 recipe 完整编译同序）。
        // 只按生效子项生成；自动景深与旧镜头虚化由文档校验互斥，不在此重复。
        if let Some(segment) = self.photo_blur.as_ref() {
            if segment
                .depth
                .as_ref()
                .is_some_and(crate::DepthOfFieldItem::is_effective)
            {
                steps.push(PlanStep::DepthOfField);
            }
            if segment
                .motion
                .as_ref()
                .is_some_and(crate::MotionBlurItem::is_effective)
            {
                steps.push(PlanStep::MotionBlur);
            }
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
            FrameGeometry::new_extras(source, self.framing, self.crop, self.frame_extras.clone())
        } else {
            FrameGeometry::grid_of_extras(source, self.framing, self.frame_extras.clone())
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

    /// V3-08：某个参数是否因所属组停用而被旁路。曝光／白平衡不属于任何组，恒生效。
    fn param_is_bypassed(&self, key: &str) -> bool {
        use crate::light_color::LightColorGroupKind as G;
        let Some(segment) = self.light_color.as_ref() else {
            return false;
        };
        let group = match key {
            "tone.brightness" | "tone.highlights" | "tone.shadows" | "tone.whites"
            | "tone.blacks" | "tone.contrast" => G::BaseTone,
            "color.vibrance" | "color.saturation" => G::VibranceSaturation,
            "detail.texture" | "detail.clarity" | "detail.dehaze" | "detail.sharpen"
            | "detail.denoise" => G::Texture,
            _ => return false,
        };
        !segment.groups.enabled(group)
    }

    /// V3-08：某个全局组是否生效。缺光色段时全部生效。
    fn group_enabled(&self, group: crate::light_color::LightColorGroupKind) -> bool {
        self.light_color
            .as_ref()
            .is_none_or(|seg| seg.groups.enabled(group))
    }

    /// 五项光调；全零或基础明暗组停用时返回 `None`。
    #[must_use]
    pub fn light_adjustments(&self) -> Option<LightAdjustments> {
        if !self.group_enabled(crate::light_color::LightColorGroupKind::BaseTone) {
            return None;
        }
        let light = LightAdjustments {
            brightness: self.param_tone("brightness"),
            highlights: self.param_tone("highlights"),
            shadows: self.param_tone("shadows"),
            whites: self.param_tone("whites"),
            blacks: self.param_tone("blacks"),
        };
        (!light.is_identity()).then_some(light)
    }

    /// 中灰反差；零或基础明暗组停用时返回 `None`。
    #[must_use]
    pub fn contrast_adjustment(&self) -> Option<ContrastAdjustment> {
        if !self.group_enabled(crate::light_color::LightColorGroupKind::BaseTone) {
            return None;
        }
        let contrast = ContrastAdjustment {
            contrast: self.param_tone("contrast"),
        };
        (!contrast.is_identity()).then_some(contrast)
    }

    /// 自然饱和度；零或浓淡组停用时返回 `None`。
    #[must_use]
    pub fn vibrance_adjustment(&self) -> Option<VibranceAdjustment> {
        if !self.group_enabled(crate::light_color::LightColorGroupKind::VibranceSaturation) {
            return None;
        }
        let vibrance = VibranceAdjustment {
            vibrance: self.param_color("vibrance"),
        };
        (!vibrance.is_identity()).then_some(vibrance)
    }

    /// 统一饱和度；零或浓淡组停用时返回 `None`。
    #[must_use]
    pub fn saturation_adjustment(&self) -> Option<SaturationAdjustment> {
        if !self.group_enabled(crate::light_color::LightColorGroupKind::VibranceSaturation) {
            return None;
        }
        let saturation = SaturationAdjustment {
            saturation: self.param_color("saturation"),
        };
        (!saturation.is_identity()).then_some(saturation)
    }

    /// 邻域步骤的带值配置：三项质感 + 两条画质轴。全默认或质感组停用时为 `None`。
    #[must_use]
    pub fn neighborhood_ops(&self) -> Option<crate::neighborhood::NeighborhoodOps> {
        if !self.group_enabled(crate::light_color::LightColorGroupKind::Texture) {
            return None;
        }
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

/// 同一配方全局逐像素链的线性表示：曝光增益 → 白平衡 → 光调 → 对比度 → 自然饱和度 → 饱和度。
///
/// 参数与 CPU `SampleStage` 同源（同一份配方解释结果）；GPU 后端只是按顺序执行
/// 这份链的另一条执行计划，不重新解释快照、不改算子语义。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointwiseChain {
    /// 普通图曝光线性增益 `2^EV`；RAW 为 `1.0`（曝光已在缩放显影里生效一次）。
    pub exposure_gain: f32,
    /// 普通图白平衡三通道增益。
    pub white_balance: Option<[f32; 3]>,
    /// 五光调；`None` 表示中性。
    pub light: Option<LightAdjustments>,
    /// 中灰反差；`None` 表示中性。
    pub contrast: Option<ContrastAdjustment>,
    /// 自然饱和度；`None` 表示中性。
    pub vibrance: Option<VibranceAdjustment>,
    /// 统一饱和度；`None` 表示中性。
    pub saturation: Option<SaturationAdjustment>,
}

impl PointwiseChain {
    /// 是否不改变任何像素。
    #[must_use]
    #[allow(clippy::float_cmp, reason = "1.0 是曝光零增益哨兵值")]
    pub fn is_identity(&self) -> bool {
        self.exposure_gain == 1.0
            && self.white_balance.is_none()
            && self.light.is_none()
            && self.contrast.is_none()
            && self.vibrance.is_none()
            && self.saturation.is_none()
    }
}

/// 局部选区在颜色链上的几何：只含可按源坐标解析求值的线性与径向渐变。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColorChainLocalShape {
    /// 线性渐变：起点权重 0、终点权重 1。
    Linear {
        start_x: f32,
        start_y: f32,
        end_x: f32,
        end_y: f32,
    },
    /// 径向渐变：轴对齐椭圆与羽化。
    Radial {
        center_x: f32,
        center_y: f32,
        radius_x: f32,
        radius_y: f32,
        feather: f32,
    },
}

/// 一个局部选区的运行时参数（曝光、高光、阴影），按源坐标权重求值。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorChainLocal {
    pub shape: ColorChainLocalShape,
    pub ev: f32,
    pub highlights: f32,
    pub shadows: f32,
}

/// 单段 3D LUT 的运行时数据（整图作用域；编码→三线性查表→解码→线性混合）。
#[derive(Debug, Clone, PartialEq)]
pub struct ColorChainLut {
    pub size: u32,
    /// 规范立方表，`size^3 × 3` 个 f32（z、y、x 为轴，与 `LutCube::samples` 同序）。
    pub samples: Vec<f32>,
    /// 解释索引：0 sRGB 曲线、1 sRGB 线性、2 Display P3 曲线。
    pub interpretation: u8,
    pub strength_percent: u8,
}

/// GPU 源阶段前缀：调用方已在源网格 S 上完成到该阶段，剩余阶段与目标取样由 CPU 尾段继续。
///
/// 尾段计划由 [`RenderPlan::tail_plan`] 生成：清除已应用源阶段，保留未应用的局部/蒙版、
/// 形变与构图、镜头/景深/动态模糊、合成/图层、胶片/光效及目标取样。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourcePrefix {
    /// 仅基础光色（曝光/白平衡/HDR 高光/五光调/反差/浓淡）；修补、邻域、肤质/美妆/人像/五官、
    /// 复合与外部样点表及其后全部阶段留给尾段。
    BaseOnly,
    /// 基础光色 → 邻域 → 明度/RGB 曲线；蒙版作用域 LUT 及其后的颜色/局部留给尾段。
    ColorBeforeLocalLut,
    /// 基础光色 → 邻域 → 颜色（至分色/分级）；黑白、局部调整与蒙版留给尾段。
    ColorThroughMono,
    /// 基础光色 → 邻域 → 全部颜色（含黑白）→ 线性/径向局部；尾段只做几何/镜头/合成/胶片/效果。
    ColorThroughLocals,
}

/// V3-20 创意调色的单项算子（源图，按 `ColorOps` 的稳定顺序求值）。
///
/// 参数与权重都取自配方解释后的 `ColorOps`（权重已含强度与保护衰减）；GPU 后端只按此表
/// 逐项施加，不重新解释快照。`weight` 为该项最终强度（0…1）。
#[derive(Debug, Clone, PartialEq)]
pub enum ColorChainColorOp {
    /// 渐变映射：按明度（千分）在相邻色标间插值；色标位置 0…1000、颜色为 sRGB 码值。
    Gradient {
        weight: f32,
        stops: Vec<(u16, [u8; 3])>,
    },
    /// 双色调：暗/亮两色按明度平衡点与过渡宽度混合。
    Duotone {
        weight: f32,
        shadow: [u8; 3],
        highlight: [u8; 3],
        balance: u16,
        transition: u16,
    },
    /// 选择性留色：中心色相、半宽与羽化（千分刻度）。
    Selective {
        weight: f32,
        hue_center: u16,
        width: u16,
        feather: u16,
    },
    /// 分区染色 / 胶片色调：阴影/高光色相与饱和度（百分数）。
    SplitTone {
        weight: f32,
        shadow_hue: u16,
        shadow_sat: u8,
        highlight_hue: u16,
        highlight_sat: u8,
        film_tone: bool,
    },
    /// 明暗匹配：三对输入/输出刻度（0…1000）。
    MatchLuminance {
        weight: f32,
        points: [(u16, u16); 3],
    },
    /// 色调匹配：阴影/中间/高光区色相中心与权重。
    MatchHue {
        weight: f32,
        shadow: (u16, u16),
        mid: (u16, u16),
        high: (u16, u16),
        protect_neutral: bool,
    },
    /// 饱和度匹配：有界增益（0…2000，1000 不变）。
    MatchSaturation {
        weight: f32,
        gain: u16,
        protect_neutral: bool,
    },
}

/// 构图后光效的点分量（O 格，固定顺序：胶片质感→辉光→颗粒→褪色→暗角→光斑→漏光→
/// 局部光照→颗粒）。柔焦/辉光扩展不被 core 的 CPU 点路径执行，这里同样不含。
#[derive(Debug, Clone, PartialEq)]
pub struct ColorChainFinish {
    /// 胶片质感强度（0…1）。
    pub film_texture: Option<f32>,
    /// 胶片辉光强度（0…1）；邻域半径随完整 O 格短边派生。
    pub film_glow: Option<f32>,
    /// 胶片颗粒 `(强度, 原片派生种子)`。
    pub film_grain: Option<(f32, u64)>,
    pub fade: Option<f32>,
    /// 创意暗角 `(强度, 内半径, 外半径)`。
    pub vignette: Option<(f32, f32, f32)>,
    /// 光斑 `(强度, 线性色, 形状)`。
    pub spot: Option<(f32, [f32; 3], crate::LightShape)>,
    /// 漏光 `(强度, 线性色, 形状)`。
    pub leak: Option<(f32, [f32; 3], crate::LightShape)>,
    /// 局部光照 `(强度, EV, 形状)`。
    pub local_light: Option<(f32, f32, crate::LightShape)>,
    /// 构图后颗粒 `(强度, 粗细步长, 种子)`。
    pub grain: Option<(f32, u8, u64)>,
}

impl ColorChainFinish {
    /// 是否需要胶片辉光邻域通道。
    #[must_use]
    pub const fn needs_glow(&self) -> bool {
        self.film_glow.is_some()
    }

    /// 同时含胶片质感（在颜色段末尾逐像素）之外，是否还有需要后置通道的颗粒/光效。
    #[must_use]
    pub const fn has_point_pass(&self) -> bool {
        self.film_grain.is_some()
            || self.fade.is_some()
            || self.vignette.is_some()
            || self.spot.is_some()
            || self.leak.is_some()
            || self.local_light.is_some()
            || self.grain.is_some()
    }

    /// 是否不改变任何像素。
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.film_texture.is_none() && !self.needs_glow() && !self.has_point_pass()
    }
}

/// 可完整映射到 GPU 颜色链的计划算子集合：基础光色（含 HDR 高光）+ 明度／RGB 曲线 +
/// 混色 + 分色／分级／黑白 + 线性／径向局部调整 + 创意调色 + 胶片与构图后点光效。
///
/// 参数与 CPU `SampleStage` 同源（同一份配方解释结果、同一顺序）；GPU 后端只按此顺序求值，
/// 不重新解释快照。含修复、人像、形变、构图、蒙版局部/LUT、图层、镜头/景深等步骤时返回 `None`。
#[derive(Debug, Clone, PartialEq)]
pub struct ColorChain {
    /// 普通图曝光线性增益 `2^EV`；RAW 为 `1.0`。
    pub exposure_gain: f32,
    pub white_balance: Option<[f32; 3]>,
    /// V3-19：HDR 高光 EV（白平衡之后、基础光色之前；零/缺失为 `None`）。
    pub hdr_highlight_ev: Option<f32>,
    pub light: Option<LightAdjustments>,
    pub contrast: Option<ContrastAdjustment>,
    pub vibrance: Option<VibranceAdjustment>,
    pub saturation: Option<SaturationAdjustment>,
    /// 明度曲线查表（`CURVE_TICKS + 1` 个 f32）。
    pub luma_curve: Option<Vec<f32>>,
    /// 四条 RGB 曲线查表：顺序 RGB、红、绿、蓝。
    pub curves: [Option<Vec<f32>>; 4],
    /// 八色域原始调整（`HueBand::ALL` 顺序）：`(hue_shift 度, saturation, lightness)` 原始整数。
    pub mix: Option<[[f32; 3]; 8]>,
    /// 分色：`(center, width, softness, hue_shift, saturation, lightness)`（后两项已归一）。
    pub split: Option<[f32; 6]>,
    /// 分级：四区（总体、阴影、中间调、高光）的 `(hue_shift, saturation, lightness)`（后两项已归一）、
    /// 平衡与混合。
    pub grading: Option<([[f32; 3]; 4], f32, f32)>,
    /// 黑白：八个色域的灰度权重（已除以 100）。
    pub mono: Option<[f32; 8]>,
    /// 生效的局部选区（只含线性／径向；按稳定文档顺序）。
    pub locals: Vec<ColorChainLocal>,
    /// 邻域阶段（降噪/去雾/清晰度/纹理/锐化）；缺失或全中性为 `None`，执行顺序固定。
    pub neighborhood: Option<crate::neighborhood::NeighborhoodOps>,
    /// 有序 3D LUT 组（整图作用域，按确认顺序；GPU 链支持 1–4 条）。
    pub local_luts: Vec<ColorChainLut>,
    /// V3-20 创意调色（源图，单 LUT 之后、混色之前；按稳定顺序）。
    pub color_ops: Vec<ColorChainColorOp>,
    /// C20/V3-20 胶片与构图后点光效（O 格，颜色/局部之后）；无有效分量时为 `None`。
    pub finish: Option<ColorChainFinish>,
}

impl ColorChain {
    /// 是否不改变任何像素。
    #[must_use]
    #[allow(clippy::float_cmp, reason = "1.0 是曝光零增益哨兵值")]
    pub fn is_identity(&self) -> bool {
        self.exposure_gain == 1.0
            && self.white_balance.is_none()
            && self.hdr_highlight_ev.is_none()
            && self.light.is_none()
            && self.contrast.is_none()
            && self.vibrance.is_none()
            && self.saturation.is_none()
            && !self.has_extended_steps()
    }

    /// 是否含基础光色之外的步骤（HDR 高光、曲线、混色、分色／分级／黑白、局部、邻域、
    /// LUT、创意调色或胶片/光效）。
    #[must_use]
    pub fn has_extended_steps(&self) -> bool {
        self.hdr_highlight_ev.is_some()
            || self.luma_curve.is_some()
            || self.curves.iter().any(Option::is_some)
            || self.mix.is_some()
            || self.split.is_some()
            || self.grading.is_some()
            || self.mono.is_some()
            || !self.locals.is_empty()
            || self.neighborhood.is_some()
            || !self.local_luts.is_empty()
            || !self.color_ops.is_empty()
            || self.finish.is_some()
    }

    /// 源坐标邻域需要的单边 halo：降噪/去雾/清晰度/纹理/锐化半径之和，加胶片辉光半径。
    #[must_use]
    pub fn spatial_halo(&self, full_w: u32, full_h: u32) -> u32 {
        let nb = self
            .neighborhood
            .map_or(0, crate::neighborhood::NeighborhoodOps::total_halo);
        let glow = self
            .finish
            .as_ref()
            .filter(|finish| finish.needs_glow())
            .map_or(0, |_| crate::glow_radius(full_w, full_h));
        nb.saturating_add(glow)
    }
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
    /// V3-19：HDR 高光算子；无生效段或零 EV 时为 `None`。
    hdr_highlight: Option<crate::HdrHighlightOps>,
    light: Option<LightAdjustments>,
    contrast: Option<ContrastAdjustment>,
    vibrance: Option<VibranceAdjustment>,
    saturation: Option<SaturationAdjustment>,
    neighborhood: Option<crate::neighborhood::NeighborhoodOps>,
    curves: Option<crate::CurveOps>,
    mix: Option<crate::ColorMixOps>,
    /// V3-11：命名蒙版段。执行侧据此编译 CompiledMasks；缺段时旧链不变。
    manual_masks: Option<crate::manual_mask::ManualMaskSegment>,
    /// V3-08：从光色段派生的运行时算子；全中性或组停用时为 `None`。
    luma_curve: Option<crate::LumaCurveOps>,
    split: Option<crate::SplitOps>,
    grading: Option<crate::GradingOps>,
    mono: Option<crate::MonoOps>,
    /// 已核对的外部样点表：目标无关，执行侧只从这里取，不按引用再解析。
    external: Vec<(InputSlot, Arc<SampleTable>, u32)>,
    framing: Framing,
    crop: Option<CropRect>,
    /// V3-07：构图扩展段，执行侧成片几何从这里取，不回头重读快照。
    frame_extras: Option<crate::frame_extras::FrameExtras>,
    local_regions: Vec<LocalRegion>,
    repair_spots: Vec<crate::repair::RepairSpot>,
    /// V3-12：取样修复段。执行侧据此编译求值器；空段时旧链不变。
    sampled_repairs: Option<crate::sampled_repair::SampledRepairSegment>,
    /// BR03：仅在显式窄编译入口装配；正式入口恒为 `None`。
    analysis: Option<AnalysisBinding>,
    /// C14：已解析并核对的确认人物覆盖，仅随确切方案附件装配。
    person: Option<PersonMaskBinding>,
    /// C30：显式复合绑定，仅在窄编译入口装配；无绑定时旧路径不变。
    composite: Option<CompositeBinding>,
    /// C13：已核验的单 LUT 步骤；零强度与无槽都不装配。
    local_lut: Option<LocalLutGroupBinding>,
    /// C15：已核对的确认皮肤覆盖与精修参数；未启用或全中性时不装配。
    skin: Option<crate::SkinBinding>,
    /// C16：已核对的形变对象与期望引用；未启用或全中性时不装配。
    warp: Option<crate::WarpBinding>,
    /// C17：已核对的美妆覆盖与两项强度；全中性时不装配、不追加身份。
    makeup: Option<crate::MakeupBinding>,
    /// V3-15：已核对的逐人精修绑定；无生效条目时不装配、不追加身份。
    portrait: Option<crate::PortraitBinding>,
    /// V3-16：从快照 features 段与已核对范围自派生的五官/头发/妆容绑定。
    features: Option<crate::FeatureBinding>,
    /// V3-17：从快照 refine 段派生的位移场；只有生效段装配，构图前求值。
    refine: Option<crate::RefineSegment>,
    /// C18：已核对的主体／天空覆盖；停用或中性区不在其中。
    auto_masks: Vec<crate::AutoMaskBinding>,
    /// V3-11：已核对的固定颜色／亮度范围对象，供手动蒙版求值器注入；
    /// 仅被实际引用（局部光色或 LUT 范围）的对象才在此装配。
    range_bindings: Vec<crate::manual_mask::RangeBinding>,
    /// V3-15：肤色保护覆盖（从 `range_bindings` 按光色段引用解析）；缺对象为 `None`。
    skin_protection: Option<crate::CoverageMap>,
    /// C19：已核对的合成绑定；停用或空栈时为 `None`，旧路径不变。
    composition: Option<crate::CompositionBinding>,
    /// V3-22：从快照图层树派生的执行绑定；树本体进身份，逐像素场由服务注入。
    layer_tree: Option<crate::LayerTreeBinding>,
    /// V3-25：从快照生成段派生的执行绑定；段本体进身份，补片像素由服务核对后注入。
    pub(crate) generative: Option<crate::GenerativeBinding>,
    /// C20：从快照胶片段派生的可执行算子（含颗粒种子）；无有效分量时 `None`。
    pub(crate) film: Option<crate::FilmOps>,
    /// V3-20：从快照创意风格段派生的源图调色算子；无有效分项时 `None`。
    pub(crate) color_ops: Option<crate::ColorOps>,
    /// V3-20：从创意风格段+胶片扩展派生的构图后光效算子；全关时 `None`。
    pub(crate) effect_ops: Option<crate::EffectOps>,
    /// C21：随确切方案装配的镜头虚化算子（深度栅格 + 焦点/强度）；生效时才装配。
    pub(crate) lens: Option<crate::LensOps>,
    /// V3-21：从确认段派生的景深与动态模糊算子参数；无生效子项时 `None`。
    pub(crate) photo_blur: Option<crate::PhotoBlurOps>,
    /// V3-21：自动景深的确认深度栅格（复用 `LensOps` 载体）；手工/仅动态为 `None`。
    pub(crate) photo_blur_depth: Option<crate::LensOps>,
    #[cfg(test)]
    probe: Option<f32>,
}

/// 冻结的目标描述（C30 D2）：接纳时固定原始目标、核验过的源尺寸与策略；
/// 执行时按同一描述落实几何／取样／行带／临时量，不按最终尺寸重命名身份。
/// 核心内部沿用旧名：执行侧与邻域计算按目标无关配方取值。
pub(crate) type ImagingConfig = ImageRecipe;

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
    /// V4-15/13：交互预览的景深/拖影等比工作格上限框（宽,高）。仅改变目标执行计划，
    /// 不进身份；`None` 或工作格等于完整成片时走完整成片网格。
    pub(crate) photo_blur_work_box: Option<(u32, u32)>,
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
                Some(curve) if !curve.is_identity() => {
                    let points = curve
                        .points
                        .iter()
                        .map(|point| format!("{}:{}", point.x, point.y))
                        .collect::<Vec<_>>()
                        .join(",");
                    // 旧折线保持原规范串；平滑模式显式进身份。
                    if curve.is_smooth() {
                        format!("smooth:{points}")
                    } else {
                        points
                    }
                }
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
        RenderTarget::Scaled {
            region,
            width,
            height,
        } => format!(
            "scaled:{},{},{},{}:{}x{}",
            region.x, region.y, region.width, region.height, width, height
        ),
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

mod recipe;
mod target;

#[cfg(test)]
mod tests;

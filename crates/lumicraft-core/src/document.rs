//! 编辑文档（C04 起冻结；C07 起 Schema v3）。
//!
//! 一句话分工：**文档只描述"这张照片被修成什么样"**。视口尺寸、缩放、平移、前后对比
//! 状态、当前工具、撤销历史、派生像素与渲染计划都不进来——它们会因为拖窗口而变，一旦入档
//! 就等于把观察条件写成了成像事实（设计 §1）。
//!
//! 可编辑切片，对应几种坐标无关的内容：
//! - 全局：C05 冻结的十四项稳定 key（[`crate::C05_KEYS`]；C03 的三项仍是其历史子集）；
//! - 构图：构图角（[`Framing`]）＋一个轴对齐裁剪矩形，**整数半开区间**，锚在构图网格 G；
//! - 局部：一组可独立选择、修改、停用与删除的选区（[`crate::LocalRegion`]），几何在**源网格 S**；
//! - 深入调色：四条点曲线（[`Curves`]）与八色域颜色混合（[`ColorMix`]），与全局参数互不覆盖。
//!
//! "全局／局部"是**目标维度**，不是两套同义 key：局部曝光、高光、阴影直接复用同名全局参数
//! 的 f32／EV／值域／默认值定义，但它们的算子语义是显影后的局部增益，永不写回 RAW 显影参数。
//!
//! 坐标只有一次转换（设计 §D1）：选区与质感邻域始终在 S；四分之一转之后的基准网格、
//! 细转之后的 G、裁框与成片网格 O 都由构图角派生。裁框存 G 上的整数框，**不再**存 S 上的
//! 绝对位置——否则转 90° 就要重写一遍用户已经确认的裁剪。

use core::fmt;

use serde::{Deserialize, Serialize};

use crate::frame_extras::FrameExtras;
use crate::local::{LOCAL_ADJUSTMENT_KEYS, LocalRegion, validate_regions};
use crate::lut::LocalLutRef;
use crate::param::{C03_KEYS, C05_KEYS, ParamSet, ParamValue, SourceKind, spec_for_str};
use crate::plan::digest;
use crate::repair::{RepairSpot, validate_spots};

/// 文档 schema 版本。与 `user_version`、成像版本互相独立校验（设计 §D3）。
///
/// v1（C04/C05）只有全局、裁剪与渐变；v2（C06）增加构图角、曲线与颜色混合；
/// v3（C07）把单条渐变换成多选区 `local_regions`；
/// v4（C08）增加修补点 `repair_spots`，并开放两条全图画质轴。
pub const DOCUMENT_SCHEMA_VERSION: u32 = 4;

/// C13 的文档 schema：可选的本地 LUT 槽。有槽（含零强度）才用 v5；无槽仍写 v4。
pub const LUT_DOCUMENT_SCHEMA_VERSION: u32 = 5;

/// C14 的文档 schema：方案含人物区（含停用）才用 v6；无人物的旧方案仍写 v4／v5。
/// 有版本的确认覆盖本体单独存档，不内联进文档。
pub const PERSON_DOCUMENT_SCHEMA_VERSION: u32 = 6;
/// C15：文档含已确认人像精修槽的存档 schema；仍可与人物区、LUT 共存。
pub const SKIN_DOCUMENT_SCHEMA_VERSION: u32 = 7;
/// C16：文档含已确认形变槽的存档 schema；仍可与精修、人物区、LUT 共存。
pub const WARP_DOCUMENT_SCHEMA_VERSION: u32 = 8;
/// C17：文档含美妆槽（即使两项全零）时写 v9，无槽沿用旧版本。
pub const MAKEUP_DOCUMENT_SCHEMA_VERSION: u32 = 9;
/// C18：文档含主体或天空自动区（含停用）时写 v10，无此类区沿用旧版本。
pub const AUTO_MASK_DOCUMENT_SCHEMA_VERSION: u32 = 10;
/// V3-20：文档含合法创意风格段时写 v24（当前最高，高于 HDR 的 v23）。
pub const CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION: u32 =
    crate::creative_style::CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION;
/// V3-21：景深与动态模糊段（schema v25）。
pub const PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION: u32 =
    crate::photo_blur::PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION;
/// V3-22：图层与背景合成树（当前最高 schema v26）。
pub const LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION: u32 =
    crate::layer_composition::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION;
/// V3-25：可选生成式处理段（补片与画幅扩展，schema v27，当前最高）。
pub const GENERATIVE_DOCUMENT_SCHEMA_VERSION: u32 =
    crate::generative::GENERATIVE_DOCUMENT_SCHEMA_VERSION;
/// V4-08/3.5：含非中性平滑曲线时写 schema v28，可携带其他成像段。
pub const SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION: u32 = 28;
/// V4-08/3.5：schema v28 配套存档引擎标签。
pub const SMOOTH_CURVE_ENGINE_VERSION: &str = "0.32.0";
/// V4-13：含有序 LUT 栈段时写 schema v29（当前最高），可携带其他成像段。
pub const LUT_STACK_DOCUMENT_SCHEMA_VERSION: u32 = 29;
/// V4-13：schema v29 配套存档引擎标签。
pub const LUT_STACK_ENGINE_VERSION: &str = "0.33.0";
/// V4-14/7：含 v2 创意风格段时写 schema v30（当前最高），优先于有序 LUT／平滑曲线判定。
pub const CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION: u32 =
    crate::creative_style::CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION;
/// V4-14/7：schema v30 配套存档引擎标签。
pub const CREATIVE_STYLE_V2_ENGINE_VERSION: &str =
    crate::creative_style::CREATIVE_STYLE_V2_ENGINE_VERSION;
/// V4-15：含修正解释（段版本 2）的景深与动态模糊段时写 schema v31（当前最高）。
pub const PHOTO_BLUR_V2_DOCUMENT_SCHEMA_VERSION: u32 =
    crate::photo_blur::PHOTO_BLUR_V2_DOCUMENT_SCHEMA_VERSION;
/// V4-15：schema v31 配套存档引擎标签。
pub const PHOTO_BLUR_V2_ENGINE_VERSION: &str = crate::photo_blur::PHOTO_BLUR_V2_ENGINE_VERSION;
/// V4-16：局部选择与修复新解释（固定范围规则回填、固定来源与单层保护）写出的存档 schema。
pub const LOCAL_REPAIR_DOCUMENT_SCHEMA_VERSION: u32 = 32;
/// V4-16 存档引擎标签。
pub const LOCAL_REPAIR_ENGINE_VERSION: &str = "0.36.0";

/// C07 的文档 schema：多选区局部调整，无修补点。读档时按当时的规则校验。
pub const PREVIOUS_DOCUMENT_SCHEMA_VERSION: u32 = 3;

/// C06 的文档 schema：构图角、曲线、颜色混合与**唯一一条**线性渐变。读档时按当时的规则校验。
pub const C06_DOCUMENT_SCHEMA_VERSION: u32 = 2;

/// C04／C05 的文档 schema：只有全局、裁剪与渐变，读档时按当时的规则校验。
pub const LEGACY_DOCUMENT_SCHEMA_VERSION: u32 = 1;

/// 四分之一转次数上限：0…3，第四次回到原构图。
pub const MAX_QUARTER_TURNS: u8 = 3;

/// 细转角度上限，单位 0.1°（即 ±45.0°）。
pub const FINE_ANGLE_LIMIT_TENTHS: i16 = 450;

/// 曲线刻度上限：输入轴与输出轴都是 0…4096 的整数刻度。
pub const CURVE_TICKS: u16 = 4096;

/// 单条曲线的点数范围。
pub const CURVE_MIN_POINTS: usize = 2;
/// 单条曲线的点数范围。
pub const CURVE_MAX_POINTS: usize = 16;

/// 色相偏移上限（±30°，步长 1°）。
pub const HUE_SHIFT_LIMIT: i16 = 30;

/// 饱和度／明度上限（±100，步长 1）。
pub const BAND_AXIS_LIMIT: i16 = 100;

/// 全局作用域开放的 key，顺序即对外呈现顺序：C05 十四项 + C08 两条画质轴。
///
/// 画质两轴走的是**全图**参数的草稿／提交／复位／撤销路径，因此与基础十四项同属
/// 全局作用域；但它们不进入 `C05_KEYS`（十四项本身已冻结），也不进入局部白名单。
pub const GLOBAL_PARAM_KEYS: [&str; 16] = [
    "exposure.ev",
    "color.temperature",
    "color.tint",
    "tone.brightness",
    "tone.highlights",
    "tone.shadows",
    "tone.whites",
    "tone.blacks",
    "tone.contrast",
    "color.vibrance",
    "color.saturation",
    "detail.texture",
    "detail.clarity",
    "detail.dehaze",
    "detail.sharpen",
    "detail.denoise",
];

/// 局部作用域开放的 key：C07 起为曝光、高光、阴影（复用全局同名规格）。
pub const LOCAL_PARAM_KEYS: [&str; 3] = LOCAL_ADJUSTMENT_KEYS;

/// 参数作用域。同一 key 在两个作用域里含义不同，因此**必须**随请求显式携带。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamScope {
    /// 全图生效：普通图走工作图线性增益，RAW 走显影参数。
    Global,
    /// 只在渐变权重覆盖的区域生效：显影后的线性 RGB 增益。
    Local,
}

impl ParamScope {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Local => "local",
        }
    }

    /// 本作用域允许提交的 key。
    #[must_use]
    pub const fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Global => &GLOBAL_PARAM_KEYS,
            Self::Local => &LOCAL_PARAM_KEYS,
        }
    }

    /// 该 key 是否可在本作用域提交。
    #[must_use]
    pub fn accepts(self, key: &str) -> bool {
        self.keys().contains(&key)
    }
}

/// 非法文档内容。`Display` 只带稳定码：用户数值与 key 之外的原文不进日志。
#[derive(Debug, Clone, PartialEq)]
pub enum DocumentError {
    /// 裁剪宽或高为 0（半开区间至少 1×1）。
    CropEmpty,
    /// 裁剪右下角越出 `u32` 可表达范围。
    CropOverflow,
    /// 裁剪矩形越出方向校正后的源边界。
    CropOutOfBounds {
        right: u64,
        bottom: u64,
        width: u32,
        height: u32,
    },
    /// 裁框越出有效源四边形：有细转时 G 的角落没有像素，框不能伸进去。
    CropOutsideSource,
    /// 渐变端点非有限。
    GradientNotFinite,
    /// 渐变端点越出源边界（含负值）。
    GradientOutOfBounds,
    /// 两端点距离小于 1 个源像素：权重分母退化，无法定义 0→1 的过渡。
    GradientTooClose,
    /// 局部曝光不满足 `exposure.ev` 的规格（非有限或越界）。
    LocalExposure(Option<String>),
    /// 选区数量超过单图上限。
    LocalRegionCount,
    /// 选区 ID 为零或在同一文档里重复。
    LocalRegionId,
    /// 补丁指向的选区不存在。
    LocalRegionMissing,
    /// 选区几何退化（半径／羽化越界、端点太近、空笔画等）。
    LocalGeometry,
    /// 选区几何含非有限坐标。
    LocalNotFinite,
    /// 选区中心或线性端点越出源边界。
    LocalOutOfBounds,
    /// 笔画数或点数超过上限。
    LocalBrushLimits,
    /// 局部参数不在白名单内。
    LocalParamKey(String),
    /// 局部参数不满足规格。
    LocalParam,
    /// 修补点数量超过单图上限。
    RepairSpotCount,
    /// 修补点 ID 为零或在同一文档里重复。
    RepairSpotId,
    /// 补丁指向的修补点不存在。
    RepairSpotMissing,
    /// 修补半径不在 3…64 之间。
    RepairRadius,
    /// 修补点几何含非有限坐标。
    RepairNotFinite,
    /// 修补点中心越出源边界。
    RepairOutOfBounds,
    /// V3-12：取样修复段版本未知。
    SampledRepairVersion,
    /// V3-12：取样修复项数超过单图上限。
    SampledRepairCount,
    /// V3-12：取样修复参数、坐标或范围越界。
    SampledRepairRange,
    /// V3-12：修复工具类型与形状不匹配。
    SampledRepairShape,
    /// 四分之一转次数越出 0…3。
    QuarterTurnsOutOfRange,
    /// 细转角度越出 ±45.0°。
    FineAngleOutOfRange,
    /// 非零细转缺少内接裁框：细转后的构图网格没有可直接交付的成片范围。
    CropRequiredForAngle,
    /// 曲线点数不在 2…16。
    CurveLength,
    /// 曲线端点 `x` 未固定在 0 与 4096。
    CurveEndpoint,
    /// 曲线内部点 `x` 未严格递增。
    CurveOrder,
    /// 曲线刻度越出 0…4096。
    CurveTicks,
    /// 颜色混合的色相／饱和度／明度越界。
    ColorMixRange,
    /// 全局参数表之外的 key。
    UnknownGlobalKey(String),
    /// 全局参数与源类型不自洽（例如普通图带 RAW 专用非默认值）。
    GlobalNotApplicable(String),
    /// 存档里的 schema 不是本版本能解释的值。
    UnsupportedSchema(u32),
    /// 本地 LUT 槽与文档 schema 不配对，或槽本身不合法。
    LocalLut(crate::lut::LutError),
    /// C16：形变槽不合法（空引用、控制值越界、笔迹超容量或不可逆）。
    Warp(crate::WarpError),
    /// C20：胶片段不合法（未知段版本或强度越界）。
    Film(crate::FilmError),
    /// C21：镜头虚化段不合法（未知段版本、坐标/焦深/强度越界）。
    Lens(crate::LensError),
    /// V3-04：RAW 显影段不合法（未知段版本、空解码器、非有限中性基准、强度越界）。
    RawDevelop(crate::raw_develop::RawDevelopError),
    /// V3-04：普通图带了 RAW 显影段。
    RawDevelopNotApplicable,
    /// V3-07：构图扩展段不合法（未知版本、越界、透视奇异或面积退化）。
    FrameExtras,
    /// V3-08：光色段不合法（未知版本、分级／分色／黑白权重越界、明度曲线非法）。
    LightColor,
    /// V3-11：手动蒙版段不合法（未知版本、重复 ID、几何越界、参数越界）。
    ManualMask,
    /// V3-15：按人精修段不合法（未知版本、重复稳定 ID、空人物引用、参数或笔迹越界）。
    Portrait,
    /// V3-17：形变段不合法（未知版本、重复笔迹 ID、悬空恢复引用、部位或几何越界）。
    Refine,
    /// V3-19：HDR 段不合法（未知段版本／输入规则、高光 EV 越界、分支非法）。
    Hdr(crate::HdrError),
    /// V3-20：创意风格段不合法（未知版本、顺序非置换、强度/刻度/色相越界）。
    CreativeStyle(crate::CreativeStyleError),
    /// V3-21：景深与动态模糊段不合法（未知版本、坐标/强度/笔迹越界、新旧景深冲突）。
    PhotoBlur(crate::PhotoBlurError),
    /// V3-22：图层合成树不合法（未知版本、重复 ID、关系/变换/参数越界、与旧栈冲突）。
    LayerComposition(crate::LayerCompositionError),
    /// V3-22：图层合成树与旧平铺合成栈同时非空有效。
    CompositionConflict,
    /// V3-25：可选生成式处理段不合法（版本、字段、几何、扩图越界）。
    Generative(crate::GenerativeError),
    /// V4-13：旧单 LUT 槽与有序 LUT 栈同时存在（二者互斥）。
    LutStackConflict,
    /// 参数校验失败：沿用 C03 的细分分类，不在这儿再抄一份规则。
    Parameter(crate::ParamError),
    /// JSON 结构本身不合法（缺字段、类型错、未知字段）。
    Malformed,
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CropEmpty => write!(f, "geometry.crop_empty"),
            Self::CropOverflow => write!(f, "geometry.crop_overflow"),
            Self::CropOutOfBounds { .. } => write!(f, "geometry.crop_out_of_bounds"),
            Self::CropOutsideSource => write!(f, "geometry.crop_outside_source"),
            Self::GradientNotFinite => write!(f, "geometry.gradient_not_finite"),
            Self::GradientOutOfBounds => write!(f, "geometry.gradient_out_of_bounds"),
            Self::GradientTooClose => write!(f, "geometry.gradient_too_close"),
            Self::LocalExposure(_) => write!(f, "param.invalid_local_exposure"),
            Self::LocalRegionCount => write!(f, "local.region_count"),
            Self::LocalRegionId => write!(f, "local.region_id"),
            Self::LocalRegionMissing => write!(f, "local.region_missing"),
            Self::LocalGeometry => write!(f, "local.geometry"),
            Self::LocalNotFinite => write!(f, "local.not_finite"),
            Self::LocalOutOfBounds => write!(f, "local.out_of_bounds"),
            Self::LocalBrushLimits => write!(f, "local.brush_limits"),
            Self::LocalParamKey(k) => write!(f, "local.param_key ({k})"),
            Self::LocalParam => write!(f, "local.param_invalid"),
            Self::RepairSpotCount => write!(f, "repair.spot_count"),
            Self::RepairSpotId => write!(f, "repair.spot_id"),
            Self::RepairSpotMissing => write!(f, "repair.spot_missing"),
            Self::RepairRadius => write!(f, "repair.radius"),
            Self::RepairNotFinite => write!(f, "repair.not_finite"),
            Self::RepairOutOfBounds => write!(f, "repair.out_of_bounds"),
            Self::SampledRepairVersion => write!(f, "sampled_repair.version"),
            Self::SampledRepairCount => write!(f, "sampled_repair.count"),
            Self::SampledRepairRange => write!(f, "sampled_repair.range"),
            Self::SampledRepairShape => write!(f, "sampled_repair.shape"),
            Self::QuarterTurnsOutOfRange => write!(f, "geometry.quarter_turns"),
            Self::FineAngleOutOfRange => write!(f, "geometry.fine_angle"),
            Self::CropRequiredForAngle => write!(f, "geometry.crop_required"),
            Self::CurveLength => write!(f, "curve.length"),
            Self::CurveEndpoint => write!(f, "curve.endpoint"),
            Self::CurveOrder => write!(f, "curve.order"),
            Self::CurveTicks => write!(f, "curve.ticks"),
            Self::ColorMixRange => write!(f, "color_mix.range"),
            Self::UnknownGlobalKey(k) => write!(f, "param.unknown_key ({k})"),
            Self::GlobalNotApplicable(k) => write!(f, "param.unsupported_for_source ({k})"),
            Self::UnsupportedSchema(v) => write!(f, "document.unsupported_schema ({v})"),
            Self::LocalLut(error) => write!(f, "{error}"),
            Self::Warp(error) => write!(f, "warp.{error}"),
            Self::Film(error) => write!(f, "{error}"),
            Self::Lens(error) => write!(f, "{error}"),
            Self::RawDevelop(error) => write!(f, "{error}"),
            Self::RawDevelopNotApplicable => f.write_str("raw_develop.not_applicable"),
            Self::FrameExtras => f.write_str("frame_extras.invalid"),
            Self::LightColor => f.write_str("light_color.invalid"),
            Self::ManualMask => f.write_str("manual_mask.invalid"),
            Self::Portrait => f.write_str("portrait.invalid"),
            Self::Refine => f.write_str("refine.invalid"),
            Self::Hdr(error) => write!(f, "{error}"),
            Self::CreativeStyle(error) => write!(f, "{error}"),
            Self::PhotoBlur(error) => write!(f, "{error}"),
            Self::LayerComposition(error) => write!(f, "{error}"),
            Self::CompositionConflict => f.write_str("layer_composition.composition_conflict"),
            Self::Generative(error) => write!(f, "{error}"),
            Self::LutStackConflict => f.write_str("lut.stack_conflict"),
            Self::Parameter(e) => write!(f, "{e}"),
            Self::Malformed => write!(f, "document.malformed"),
        }
    }
}

impl std::error::Error for DocumentError {}

/// 轴对齐裁剪：源网格上的整数半开区间 `[x, x+width) × [y, y+height)`。
///
/// 存整数而不是浮点，是为了让"重开后取同一像素"这件事不依赖缩放与 DPR 的浮点链；
/// 半开区间与 [`crate::PixelRegion`] 同口径，避免目标侧与成像侧各用一套包含关系。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl CropRect {
    /// 覆盖整个源图（存档里仍写作 `None`，见 [`EditDocument::normalized`]）。
    #[must_use]
    pub const fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    /// 右下角（不含）。
    #[must_use]
    pub fn right(&self) -> u64 {
        u64::from(self.x) + u64::from(self.width)
    }

    #[must_use]
    pub fn bottom(&self) -> u64 {
        u64::from(self.y) + u64::from(self.height)
    }

    /// 是否等价于"无裁剪"。
    #[must_use]
    pub const fn covers_all(&self, extent: (u32, u32)) -> bool {
        self.x == 0 && self.y == 0 && self.width == extent.0 && self.height == extent.1
    }

    /// 校验矩形自身（不判边界）。`extent` 是方向校正后的未裁剪尺寸。
    ///
    /// 细转之后的构图网格尺寸要由几何层给出，因此边界判定拆成两步：
    /// 这里只查"至少 1×1、右下角不溢出"，[`Self::validate`] 再叠上网格边界。
    ///
    /// # Errors
    ///
    /// 空矩形、加法溢出。
    pub fn validate_shape(&self) -> Result<(), DocumentError> {
        if self.width == 0 || self.height == 0 {
            return Err(DocumentError::CropEmpty);
        }
        self.x
            .checked_add(self.width)
            .ok_or(DocumentError::CropOverflow)?;
        self.y
            .checked_add(self.height)
            .ok_or(DocumentError::CropOverflow)?;
        Ok(())
    }

    /// 校验矩形自身与网格边界。`extent` 是该裁框所属网格的尺寸。
    ///
    /// # Errors
    ///
    /// 空矩形、加法溢出、越出网格边界。
    pub fn validate(&self, extent: (u32, u32)) -> Result<(), DocumentError> {
        self.validate_shape()?;
        let right = self
            .x
            .checked_add(self.width)
            .ok_or(DocumentError::CropOverflow)?;
        let bottom = self
            .y
            .checked_add(self.height)
            .ok_or(DocumentError::CropOverflow)?;
        if u64::from(right) > u64::from(extent.0) || u64::from(bottom) > u64::from(extent.1) {
            return Err(DocumentError::CropOutOfBounds {
                right: u64::from(right),
                bottom: u64::from(bottom),
                width: extent.0,
                height: extent.1,
            });
        }
        Ok(())
    }
}

/// 构图角：先顺时针四分之一转，再在当前网格中心细转（设计 §D1）。
///
/// 两个值都是整数——四分之一转是离散次数，细转以 0.1° 为步长存放。整份构图因此不依赖
/// 浮点打印：重开与身份比对不会因末位舍入产生"看不出改了哪里"的新修订。
///
/// 裁框不在本类型里，见 [`EditDocument::crop`]：它属于四分之一转＋细转之后的构图网格 G，
/// 而本类型是"怎么转到 G"。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Framing {
    /// 顺时针四分之一转次数，0…3。
    pub quarter_turns: u8,
    /// 细转，单位 0.1°；正值为屏幕顺时针，范围 ±450（±45.0°）。
    pub angle_tenths: i16,
}

impl Framing {
    /// 零旋转、零细转。G 与 S 逐像素对齐。
    pub const NEUTRAL: Self = Self {
        quarter_turns: 0,
        angle_tenths: 0,
    };

    /// 是否等价于"没有构图角"：四分之一转取模 4 后为零且无细转。
    #[must_use]
    pub const fn is_neutral(&self) -> bool {
        self.quarter_turns.is_multiple_of(4) && self.angle_tenths == 0
    }

    /// 等价四分之一转归一：4 次与 0 次是同一构图，存档只留一个表示。
    #[must_use]
    pub const fn normalized(&self) -> Self {
        Self {
            quarter_turns: self.quarter_turns % 4,
            angle_tenths: self.angle_tenths,
        }
    }

    /// 细转的度数表示，仅供展示与几何层使用；存档与身份都用整数刻度。
    #[must_use]
    pub fn angle_degrees(&self) -> f32 {
        f32::from(self.angle_tenths) / 10.0
    }

    /// 构图角自身的合法性。
    ///
    /// # Errors
    ///
    /// 四分之一转越出 0…3，或细转越出 ±45.0°。
    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.quarter_turns > MAX_QUARTER_TURNS {
            return Err(DocumentError::QuarterTurnsOutOfRange);
        }
        if !(-FINE_ANGLE_LIMIT_TENTHS..=FINE_ANGLE_LIMIT_TENTHS).contains(&self.angle_tenths) {
            return Err(DocumentError::FineAngleOutOfRange);
        }
        Ok(())
    }

    /// 零细转时的构图网格 G 尺寸：四分之一转只交换宽高，不插值、不留空角。
    ///
    /// 细转后的 G 要"向上取整包住旋转后的边界矩形"（设计 §D1），尺寸与源四边形都由几何层
    /// 计算；本函数对非零细转返回 `None`，让调用方知道此刻不能拿它判边界。
    #[must_use]
    pub const fn grid_extent(&self, source: (u32, u32)) -> Option<(u32, u32)> {
        if self.angle_tenths != 0 {
            return None;
        }
        if self.quarter_turns.is_multiple_of(2) {
            Some(source)
        } else {
            Some((source.1, source.0))
        }
    }
}

/// 曲线通道。总曲线先逐分量应用，再应用所属通道曲线（设计 §D2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurveChannel {
    Rgb,
    Red,
    Green,
    Blue,
}

impl CurveChannel {
    /// 固定顺序：身份编码与界面呈现共用。
    pub const ALL: [Self; 4] = [Self::Rgb, Self::Red, Self::Green, Self::Blue];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rgb => "rgb",
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
        }
    }
}

/// 曲线控制点：`0…4096` 的整数刻度对（输入码值、输出码值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurvePoint {
    pub x: u16,
    pub y: u16,
}

/// V4-08/3.5：曲线插值模式。旧折线缺省 `Linear` 且不写出字段，保持旧序列化与旧身份；
/// 未知模式在反序列化阶段按不支持数据处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CurveInterpolation {
    #[default]
    Linear,
    Smooth,
}

impl CurveInterpolation {
    #[must_use]
    pub const fn is_linear(&self) -> bool {
        matches!(self, Self::Linear)
    }

    #[must_use]
    pub const fn is_smooth(&self) -> bool {
        matches!(self, Self::Smooth)
    }
}

/// 一条点曲线：2–16 点，首尾 `x` 固定在 0 与 4096，内部 `x` 严格递增。
///
/// 存控制点而不是查表：查表既是派生数据，又会把采样精度伪装成用户决定。
/// V4-08：`interpolation` 缺省为旧折线；平滑曲线显式写 `smooth`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToneCurve {
    #[serde(default, skip_serializing_if = "CurveInterpolation::is_linear")]
    pub interpolation: CurveInterpolation,
    pub points: Vec<CurvePoint>,
}

impl ToneCurve {
    /// V4-08：是否保形平滑插值（旧折线为 false）。
    #[must_use]
    pub const fn is_smooth(&self) -> bool {
        self.interpolation.is_smooth()
    }

    /// 以指定插值模式构造（保留控制点）。
    #[must_use]
    pub fn with_interpolation(mut self, interpolation: CurveInterpolation) -> Self {
        self.interpolation = interpolation;
        self
    }

    /// 两点单位线——等价于"这条曲线没动"。归一化时会被删掉。
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.points.len() == CURVE_MIN_POINTS
            && self.points[0] == CurvePoint { x: 0, y: 0 }
            && self.points[1].x == CURVE_TICKS
            && self.points[1].y == CURVE_TICKS
    }

    /// 结构校验：点数、刻度、端点固定与内部单调。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`] 的曲线分支。
    pub fn validate(&self) -> Result<(), DocumentError> {
        let count = self.points.len();
        if !(CURVE_MIN_POINTS..=CURVE_MAX_POINTS).contains(&count) {
            return Err(DocumentError::CurveLength);
        }
        if self
            .points
            .iter()
            .any(|p| p.x > CURVE_TICKS || p.y > CURVE_TICKS)
        {
            return Err(DocumentError::CurveTicks);
        }
        if self.points[0].x != 0 || self.points[count - 1].x != CURVE_TICKS {
            return Err(DocumentError::CurveEndpoint);
        }
        if self.points.windows(2).any(|pair| pair[0].x >= pair[1].x) {
            return Err(DocumentError::CurveOrder);
        }
        Ok(())
    }
}

/// 四条独立的 1D 曲线：RGB 总曲线加 R/G/B 各一条。
///
/// `None` 表示该通道不动，也吸收"显式单位线"——两种写法归一到同一身份。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curves {
    pub rgb: Option<ToneCurve>,
    pub red: Option<ToneCurve>,
    pub green: Option<ToneCurve>,
    pub blue: Option<ToneCurve>,
}

impl Curves {
    /// 按固定通道顺序取曲线，供身份编码与界面回读。
    pub fn iter(&self) -> impl Iterator<Item = (CurveChannel, Option<&ToneCurve>)> {
        CurveChannel::ALL
            .into_iter()
            .map(move |channel| (channel, self.get(channel)))
    }

    #[must_use]
    pub fn get(&self, channel: CurveChannel) -> Option<&ToneCurve> {
        match channel {
            CurveChannel::Rgb => self.rgb.as_ref(),
            CurveChannel::Red => self.red.as_ref(),
            CurveChannel::Green => self.green.as_ref(),
            CurveChannel::Blue => self.blue.as_ref(),
        }
    }

    pub fn set(&mut self, channel: CurveChannel, curve: Option<ToneCurve>) {
        match channel {
            CurveChannel::Rgb => self.rgb = curve,
            CurveChannel::Red => self.red = curve,
            CurveChannel::Green => self.green = curve,
            CurveChannel::Blue => self.blue = curve,
        }
    }

    /// 单位线归一成"不存在"：显式单位线与未设置必须是同一个身份。
    #[must_use]
    pub fn normalized(mut self) -> Self {
        for channel in CurveChannel::ALL {
            if self.get(channel).is_some_and(ToneCurve::is_identity) {
                self.set(channel, None);
            }
        }
        self
    }

    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.iter().all(|(_, curve)| curve.is_none())
    }

    /// V4-08/3.5：是否含非中性平滑曲线（组停用也保留元数据与版本）。
    #[must_use]
    pub fn has_smooth(&self) -> bool {
        self.iter()
            .any(|(_, curve)| curve.is_some_and(|curve| curve.is_smooth() && !curve.is_identity()))
    }

    /// 四条曲线逐条校验。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`] 的曲线分支。
    pub fn validate(&self) -> Result<(), DocumentError> {
        for (_, curve) in self.iter() {
            if let Some(curve) = curve {
                curve.validate()?;
            }
        }
        Ok(())
    }
}

/// 八个固定色域。色相中心在环上等距分布（设计 §D2），命名与界面一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HueBand {
    Red,
    Orange,
    Yellow,
    Green,
    Cyan,
    Blue,
    Purple,
    Magenta,
}

impl HueBand {
    /// 环上的固定顺序，也是身份编码顺序。
    pub const ALL: [Self; 8] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Cyan,
        Self::Blue,
        Self::Purple,
        Self::Magenta,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Cyan => "cyan",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Magenta => "magenta",
        }
    }

    /// 色相中心（度）。环上只混合夹住输入色相的两个相邻中心。
    #[must_use]
    pub const fn center_degrees(self) -> u16 {
        match self {
            Self::Red => 0,
            Self::Orange => 30,
            Self::Yellow => 60,
            Self::Green => 120,
            Self::Cyan => 180,
            Self::Blue => 240,
            Self::Purple => 280,
            Self::Magenta => 320,
        }
    }
}

/// 一个色域上的三轴调整：色相偏移（±30°）、饱和度与明度（各 ±100）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BandAdjust {
    pub hue_shift: i16,
    pub saturation: i16,
    pub lightness: i16,
}

impl BandAdjust {
    /// 三轴全零：该色域不参与。
    pub const NEUTRAL: Self = Self {
        hue_shift: 0,
        saturation: 0,
        lightness: 0,
    };

    #[must_use]
    pub const fn is_neutral(&self) -> bool {
        self.hue_shift == 0 && self.saturation == 0 && self.lightness == 0
    }

    /// 三轴范围校验。
    ///
    /// # Errors
    ///
    /// 任一轴越出上限。
    pub fn validate(&self) -> Result<(), DocumentError> {
        if !(-HUE_SHIFT_LIMIT..=HUE_SHIFT_LIMIT).contains(&self.hue_shift)
            || !(-BAND_AXIS_LIMIT..=BAND_AXIS_LIMIT).contains(&self.saturation)
            || !(-BAND_AXIS_LIMIT..=BAND_AXIS_LIMIT).contains(&self.lightness)
        {
            return Err(DocumentError::ColorMixRange);
        }
        Ok(())
    }
}

/// 八色域颜色混合。固定八项、固定顺序：色域不是用户可增删的集合。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorMix {
    pub red: BandAdjust,
    pub orange: BandAdjust,
    pub yellow: BandAdjust,
    pub green: BandAdjust,
    pub cyan: BandAdjust,
    pub blue: BandAdjust,
    pub purple: BandAdjust,
    pub magenta: BandAdjust,
}

impl ColorMix {
    /// 按环上顺序取八色域，供身份编码与界面回读。
    pub fn iter(&self) -> impl Iterator<Item = (HueBand, BandAdjust)> {
        HueBand::ALL
            .into_iter()
            .map(move |band| (band, self.get(band)))
    }

    #[must_use]
    pub const fn get(&self, band: HueBand) -> BandAdjust {
        match band {
            HueBand::Red => self.red,
            HueBand::Orange => self.orange,
            HueBand::Yellow => self.yellow,
            HueBand::Green => self.green,
            HueBand::Cyan => self.cyan,
            HueBand::Blue => self.blue,
            HueBand::Purple => self.purple,
            HueBand::Magenta => self.magenta,
        }
    }

    pub fn set(&mut self, band: HueBand, adjust: BandAdjust) {
        match band {
            HueBand::Red => self.red = adjust,
            HueBand::Orange => self.orange = adjust,
            HueBand::Yellow => self.yellow = adjust,
            HueBand::Green => self.green = adjust,
            HueBand::Cyan => self.cyan = adjust,
            HueBand::Blue => self.blue = adjust,
            HueBand::Purple => self.purple = adjust,
            HueBand::Magenta => self.magenta = adjust,
        }
    }

    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.iter().all(|(_, adjust)| adjust.is_neutral())
    }

    /// 八个色域逐个校验。
    ///
    /// # Errors
    ///
    /// 任一轴越界。
    pub fn validate(&self) -> Result<(), DocumentError> {
        for (_, adjust) in self.iter() {
            adjust.validate()?;
        }
        Ok(())
    }
}

/// 渐变端点：**源像素边界坐标**（连续值，允许落在图边界 0 或 width/height 上）。
///
/// 不存 CSS 坐标也不存裁剪后坐标：视口会变、裁剪会变，源网格不会。存别的口径就等于把
/// 一次窗口拖拽写进用户的构图决定（设计 §3）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GradientEnd {
    pub x: f32,
    pub y: f32,
}

/// 唯一一条线性渐变：起点权重 0、终点权重 1，中间线性过渡并截断。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LinearGradient {
    pub start: GradientEnd,
    pub end: GradientEnd,
    /// 局部曝光，单位 EV，规格与默认值复用 `exposure.ev`。
    pub exposure_ev: f32,
}

impl LinearGradient {
    /// 端点合法性与局部曝光校验。
    ///
    /// 边界比较用 f32：源尺寸来自已核对的图像宽高，`u32 → f32` 在 2^24 像素内精确，
    /// 而 [`Limits`](lumicraft_io) 早已把单边上限压在 32 768，落在无损区间。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`] 的渐变与局部曝光分支。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "源尺寸远小于 2^24，u32→f32 精确"
    )]
    pub fn validate(&self, extent: (u32, u32)) -> Result<(), DocumentError> {
        let ends = [self.start, self.end];
        if ends.iter().any(|e| !e.x.is_finite() || !e.y.is_finite()) {
            return Err(DocumentError::GradientNotFinite);
        }
        let w = extent.0 as f32;
        let h = extent.1 as f32;
        if ends
            .iter()
            .any(|e| e.x < 0.0 || e.y < 0.0 || e.x > w || e.y > h)
        {
            return Err(DocumentError::GradientOutOfBounds);
        }
        let dx = self.end.x - self.start.x;
        let dy = self.end.y - self.start.y;
        // 距离阈值用平方比较：不为一次校验引入 sqrt，也避免 hypot 的额外舍入。
        let dist2 = dx * dx + dy * dy;
        // 端点已判有限、边界已夹在源尺寸内，因此 dist2 不会再出现 NaN／溢出，
        // 这里只需要"太近就拒"这一条。
        if dist2 < 1.0 {
            return Err(DocumentError::GradientTooClose);
        }
        let ev = ParamValue::F32(self.exposure_ev);
        let spec = spec_for_str(LOCAL_PARAM_KEYS[0]).ok_or(DocumentError::Malformed)?;
        // 局部曝光与全局共用规格；源类型对 exposure.ev 不设限，这里按 AllSources 校验。
        spec.validate(&ev, SourceKind::Ordinary)
            .map_err(|_| DocumentError::LocalExposure(None))?;
        Ok(())
    }

    /// 像素中心 `(px+0.5, py+0.5)` 上的渐变权重，截断到 `[0, 1]`。
    ///
    /// 分母是端点距离平方；[`Self::validate`] 已保证它 ≥ 1，因此这里不再判退化。
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "像素索引远小于 2^24，u32→f32 精确"
    )]
    pub fn weight_at_pixel(&self, px: u32, py: u32) -> f32 {
        let x = px as f32 + 0.5;
        let y = py as f32 + 0.5;
        self.weight_at(GradientEnd { x, y })
    }

    /// 任意源坐标处的权重（取样中心约定见 [`Self::weight_at_pixel`]）。
    #[must_use]
    pub fn weight_at(&self, point: GradientEnd) -> f32 {
        let dx = self.end.x - self.start.x;
        let dy = self.end.y - self.start.y;
        let denom = dx * dx + dy * dy;
        if denom == 0.0 {
            // 校验过的渐变不会走到这里；真到了就把整幅判给终点而不是留下 NaN。
            return 1.0;
        }
        let t = ((point.x - self.start.x) * dx + (point.y - self.start.y) * dy) / denom;
        t.clamp(0.0, 1.0)
    }

    /// 该像素中心的线性增益 `2^(w × EV)`。不提前钳位：溢出仍由 C03 的输出变换处理。
    #[must_use]
    pub fn gain_at_pixel(&self, px: u32, py: u32) -> f32 {
        (2.0f32).powf(self.weight_at_pixel(px, py) * self.exposure_ev)
    }

    /// 任意源坐标处的增益。
    #[must_use]
    pub fn gain_at(&self, point: GradientEnd) -> f32 {
        (2.0f32).powf(self.weight_at(point) * self.exposure_ev)
    }
}

/// 输入配置：对缺少可靠色域声明的 JPEG，手动指定源码值按哪个色彩空间解释。
///
/// V3-03/3.2：只改变"源码值 → 线性工作图"的解释，不改原文件、不改文件声明。
/// 它**正交于**成像槽（LUT／人物／形变等），因此不参与 [`EditDocument::effective_schema`]
/// 的按槽派生——清除后 schema 自然回落到由剩余效果决定。解释策略的具体代际由
/// [`crate::ImageVersions::source_interpretation`] 表达；缺省 `None` 表示自动（沿用文件
/// 声明或假定 sRGB），与显式指定 sRGB／P3 在内容身份上分开。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputProfile {
    /// 按 sRGB 解释源码值。
    Srgb,
    /// 按 Display P3 解释源码值。
    DisplayP3,
}

/// 一份编辑文档。字段即 Schema v4 的对外形态，`schema` 让 JSON 自描述。
///
/// 字段都是"这张照片被修成什么样"，没有视口、工具状态或派生数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditDocument {
    /// 文档 schema 版本：无槽写 [`DOCUMENT_SCHEMA_VERSION`]，有槽写 [`LUT_DOCUMENT_SCHEMA_VERSION`]。
    pub schema: u32,
    /// 全局参数。未出现的 key 取规格默认值，因此**空集合就是"没动过"**。
    pub global: ParamSet,
    /// 成片裁框：构图网格 G 上的整数半开区间；`None` 在零细转时表示整个 G。
    pub crop: Option<CropRect>,
    /// 局部选区表：有序、ID 唯一、几何在源网格 S。空表示无局部调整。
    pub local_regions: Vec<LocalRegion>,
    /// 修补点表：按创建顺序排列、ID 唯一、几何在源网格 S。空表示无修补。
    pub repair_spots: Vec<RepairSpot>,
    /// 构图角：四分之一转与细转。
    pub framing: Framing,
    /// 四条点曲线；全 `None` 表示不调曲线。
    pub curves: Curves,
    /// 八色域颜色混合；全零表示不调颜色混合。
    pub color_mix: ColorMix,
    /// C13：本地 LUT 槽。只有引用、解释与强度；`None` 表示没有选过本地 LUT。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_lut: Option<LocalLutRef>,
    /// V4-13：有序 LUT 栈。与旧单槽互斥；首次确认栈编辑时由旧单槽迁移并改用本段。
    /// 条目含稳定 ID、内容、解释、启停、强度与蒙版范围；数组顺序即执行顺序。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lut_stack: Option<crate::lut::LutStackSegment>,
    /// C15：当前方案的确认人像精修槽。只有引用、S 笔迹、点、参数与总开关；
    /// 皮肤对象本体在档库，不内联在文档里。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<crate::SkinSlot>,
    /// C16：当前方案的确认形变槽。只有引用、解释、上游人物对象、五个控制值与
    /// 有界手动笔迹；规范形变对象本体在档库，不内联在文档里。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp: Option<crate::WarpSlot>,
    /// C17：当前方案的确认美妆槽。只有引用、部位可用性、解释与两项强度；
    /// 覆盖对象本体在档库，不内联在文档里。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub makeup: Option<crate::MakeupSlot>,
    /// C19：当前方案的合成栈。可停用但保留层；素材本体在档库，定位与摘要只追溯。
    /// `None` 或空栈表示未启用合成，原链完全不变。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<crate::CompositionStack>,
    /// C20：当前方案的胶片段。三项可分别开关与调强度；只存设置，不烘焙像素。
    /// `None` 或整段初值时归一为缺段；带新持久标签（schema 12／engine 0.13.0），
    /// 关闭或零值的分量不改变成像身份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_style: Option<crate::FilmStyle>,
    /// C21：当前方案的镜头虚化槽。一个方案一个确认深度；焦点存 S 定点坐标，
    /// 深度对象本体在档库，不内联在文档里。合法全关保留设置但不消费深度。
    /// 带新持久标签（schema 13／engine 0.14.0），优先于共存的 C20 或更早槽；
    /// 未知段版本先拒绝，不伪装成空方案。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_blur: Option<crate::LensBlurSlot>,
    /// V3-03/3.2：手动指定的输入配置；`None` 为自动（缺省）。正交于成像槽，
    /// 进入内容身份但不改变 schema 派生。仅对需要假定的 JPEG 有意义。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_profile: Option<InputProfile>,
    /// V3-04：RAW 显影段（本版初值 + 手动覆盖）。仅 RAW 源可带，普通图带段在校验时拒绝。
    /// 带合法段时写 schema v14；段内容进入内容与成像身份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_develop: Option<crate::raw_develop::RawDevelopSegment>,
    /// V3-07：构图扩展段（翻转、透视、长宽、缩放、位移与空白策略）。
    /// 中性段归一为缺段；缺段按旧 `framing`＋`crop` 行为。带合法段时写 schema v15。
    /// 段内容进入内容与成像身份，不进显影键。与 RAW 显影段共存时各按自身版本解释。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_extras: Option<crate::frame_extras::FrameExtras>,
    /// V3-08：全局光色段（明度曲线、自定义分色、四区分级、黑白混色与组开关）。
    /// 中性段归一为缺段；缺段按原有曲线、八色域与全局参数行为。带合法段时写 schema v16。
    /// 段内容进内容与成像身份，不进显影键；停用组保留的值不进成像身份（审阅 R5）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_color: Option<crate::light_color::LightColorSegment>,
    /// V3-11：命名组合蒙版段。中性段归一为缺段；缺段按旧 `local_regions` 行为，
    /// 旧档逐字节不变。带合法段时写 schema v17。段内容进内容与成像身份，不进显影键。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_masks: Option<crate::manual_mask::ManualMaskSegment>,
    /// V3-12：取样修复段。兼容项按原顺序收容旧 `repair_spots`；空段归一为缺段。
    /// 带合法段时写 schema v18。段内容进内容与成像身份，不进显影键。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampled_repairs: Option<crate::sampled_repair::SampledRepairSegment>,
    /// V3-15：按人精修段。空段归一为缺段；带合法段时写 schema v20。
    /// 段内容进内容与成像身份，不进显影键；旧精修槽 `skin` 原位保留、互不影响。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait: Option<crate::portrait::PortraitSegment>,
    /// V3-17：液化、脸形与身形段。空段归一为缺段；带合法段时写 schema v22。
    /// 两组形变与旧形变槽 `warp` 完全独立，段内容进内容与成像身份，不进显影键。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refine: Option<crate::refine::RefineSegment>,
    /// V3-19：单张 HDR 段（冻结输入解释 + HDR 高光）。带合法段时写 schema v23。
    /// 段内容进内容与成像身份，不进显影键；查看模式／屏幕／亮度不属于编辑身份。
    /// 旧文档缺段沿用原解释，跨照片预设、粘贴与同步排除本段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr: Option<crate::hdr::HdrSegment>,
    /// V3-20：创意风格段（可换序调色、固定序光效与参考匹配映射）。带合法段写 schema v24。
    /// 段内容进内容与成像身份，不进显影键；参考路径/像素/分析缓存/试用态不写入作品。
    /// 原 `local_lut` 与 `film_style` 仍是各自槽的唯一来源，本段只存顺序、参数与扩展值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creative_style: Option<crate::creative_style::CreativeStyleSegment>,
    /// V3-21：景深与动态模糊段。两项可单独启停，各自带作用范围与清晰保护。
    /// 带合法段时写 schema v25（当前最高）。段内容进内容与成像身份，不进显影键。
    /// 景深与旧 `lens_blur` 槽互斥：新版景深采用时移除旧槽，禁止重复求值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo_blur: Option<crate::PhotoBlurSegment>,
    /// V3-22：图层与背景合成树。带合法且非空树时写 schema v26（当前最高）。
    /// 段内容进内容与成像身份，不进显影键；与旧 `composition` 平铺栈互斥，不能同时非空有效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_composition: Option<crate::LayerComposition>,
    /// V3-25：可选生成式处理段（按采用顺序的补片与至多一项画幅扩展）。
    /// 带有效段时写 schema v27（当前最高）。只存对象引用、放置依据与开关；
    /// 像素与覆盖本体在档库不可变对象中，不内联在文档里。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generative: Option<crate::GenerativeSegment>,
}

impl Default for EditDocument {
    fn default() -> Self {
        Self {
            schema: DOCUMENT_SCHEMA_VERSION,
            global: ParamSet::new(),
            crop: None,
            local_regions: Vec::new(),
            repair_spots: Vec::new(),
            framing: Framing::NEUTRAL,
            curves: Curves::default(),
            color_mix: ColorMix::default(),
            local_lut: None,
            lut_stack: None,
            skin: None,
            warp: None,
            makeup: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            input_profile: None,
            raw_develop: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
        }
    }
}

impl EditDocument {
    /// 默认基线：全局默认值、无裁剪、无选区、零构图、中性曲线与颜色混合。
    /// 无档打开时用它，但**不写库**（设计 §1）。
    #[must_use]
    pub fn baseline() -> Self {
        Self::default()
    }

    /// V3-19：HDR 源首次打开的初始版本。把实际输入解释绑定到段上，
    /// 先于任何确认编辑或可出片状态；初始解释随文档写出，首次未调整即出片也取该分支。
    #[must_use]
    pub fn baseline_for_hdr(branch: crate::HdrBranch, sdr_base: crate::SdrBase) -> Self {
        Self::default().with_hdr(Some(crate::HdrSegment::initial(branch, sdr_base)))
    }

    #[must_use]
    pub fn is_baseline(&self) -> bool {
        self.crop.is_none()
            && self.local_regions.is_empty()
            && self.repair_spots.is_empty()
            && self.global.is_empty()
            && self.framing.is_neutral()
            && self.curves.is_neutral()
            && self.color_mix.is_neutral()
            && self.local_lut.is_none()
            && self.lut_stack.is_none()
            && self.skin.is_none()
            && self.warp.is_none()
            && self.makeup.is_none()
            && self
                .composition
                .as_ref()
                .is_none_or(crate::CompositionStack::is_empty)
            && self.film_style.is_none()
            && self.lens_blur.is_none()
            && self.input_profile.is_none()
            && self.raw_develop.is_none()
            && self.light_color.is_none()
            && self.manual_masks.is_none()
            && self.sampled_repairs.is_none()
            && self.portrait.is_none()
            && self.hdr.is_none()
            && self.creative_style.is_none()
            && self.photo_blur.is_none()
            && self.generative.is_none()
    }

    /// 选中或清除本地 LUT 槽，并同步文档 schema 标签。
    ///
    /// 有槽（含零强度）写 v5，无槽写 v4：存档版本组与成像身份都从这一份实际文档派生。
    #[must_use]
    pub fn with_local_lut(mut self, slot: Option<LocalLutRef>) -> Self {
        self.local_lut = slot;
        self.schema = self.effective_schema();
        self
    }

    /// V4-13：整体替换有序 LUT 栈；空栈归一为缺段。新栈与旧单槽互斥，写入本段时清掉旧槽。
    #[must_use]
    pub fn with_lut_stack(mut self, segment: Option<crate::lut::LutStackSegment>) -> Self {
        self.lut_stack = segment.filter(|stack| !stack.entries.is_empty());
        if self.lut_stack.is_some() {
            self.local_lut = None;
        }
        self.schema = self.effective_schema();
        self
    }

    /// 选中或清除人像精修槽，并同步文档 schema 标签。
    #[must_use]
    pub fn with_skin(mut self, slot: Option<crate::SkinSlot>) -> Self {
        self.skin = slot;
        self.schema = self.effective_schema();
        self
    }

    /// 选中或清除形变槽，并同步文档 schema 标签。
    #[must_use]
    pub fn with_warp(mut self, slot: Option<crate::WarpSlot>) -> Self {
        self.warp = slot;
        self.schema = self.effective_schema();
        self
    }

    /// 选中或清除美妆槽，并同步文档 schema 标签。
    #[must_use]
    pub fn with_makeup(mut self, slot: Option<crate::MakeupSlot>) -> Self {
        self.makeup = slot;
        self.schema = self.effective_schema();
        self
    }

    /// 选中或清除合成栈，并同步文档 schema 标签。
    #[must_use]
    pub fn with_composition(mut self, stack: Option<crate::CompositionStack>) -> Self {
        self.composition = stack;
        self.schema = self.effective_schema();
        self
    }

    /// 选中或清除图层合成树，并同步文档 schema 标签。
    /// 带非空有效树写 v26；空树或 `None` 归一为缺段。
    #[must_use]
    pub fn with_layer_composition(mut self, tree: Option<crate::LayerComposition>) -> Self {
        self.layer_composition = tree.filter(crate::LayerComposition::is_effective);
        self.schema = self.effective_schema();
        self
    }

    /// V3-25：整体替换生成段；`None` 或空段归一为缺段，schema 随之回落。
    /// 停用的补片或扩图保留数据与引用，不在此丢弃。
    #[must_use]
    pub fn with_generative(mut self, segment: Option<crate::GenerativeSegment>) -> Self {
        self.generative = segment.filter(|segment| !segment.is_empty());
        self.schema = self.effective_schema();
        self
    }

    /// 选中或清除胶片段，并同步文档 schema 标签。
    ///
    /// 段按初值归一为缺段；带有效或全关自定义值时写 schema 12，优先于共存槽。
    #[must_use]
    pub fn with_film_style(mut self, style: Option<crate::FilmStyle>) -> Self {
        self.film_style = style.and_then(crate::FilmStyle::normalized);
        self.schema = self.effective_schema();
        self
    }

    /// 选中或清除镜头虚化槽，并同步文档 schema 标签。
    ///
    /// 段按初值归一为缺段；带有效值（含合法全关）时写 schema 13，优先于共存槽。
    #[must_use]
    pub fn with_lens_blur(mut self, slot: Option<crate::LensBlurSlot>) -> Self {
        self.lens_blur = slot.and_then(crate::LensBlurSlot::normalized);
        self.schema = self.effective_schema();
        self
    }

    /// V3-03/3.2：选中或清除输入配置；`None` 为恢复自动。
    ///
    /// 正交于成像槽，刷新 schema 后仍由剩余效果决定（通常不变）。
    #[must_use]
    pub fn with_input_profile(mut self, profile: Option<InputProfile>) -> Self {
        self.input_profile = profile;
        self.schema = self.effective_schema();
        self
    }

    /// V3-04：整体替换 RAW 显影段；`None` 表示移除（回到基础显影）。
    ///
    /// 带段时写 schema v14；段内版本、解码器、中性基准与强度由段自身校验保证，
    /// 但本 setter 只做整段替换，调用方须在写入前用 [`raw_develop::RawDevelopSegment::validate`]
    /// 校验。同步刷新 schema 标签。
    #[must_use]
    pub fn with_raw_develop(
        mut self,
        segment: Option<crate::raw_develop::RawDevelopSegment>,
    ) -> Self {
        self.raw_develop = segment;
        self.schema = self.effective_schema();
        self
    }

    /// V3-08：整体替换光色段；`None` 表示移除（回到原有光色行为）。
    ///
    /// 段按等价写法归一：中性段落回 `None`，schema 随之回落。段内校验由调用方在写入前
    /// 用 [`crate::light_color::LightColorSegment::validate`] 完成。同步刷新 schema 标签。
    #[must_use]
    pub fn with_light_color(
        mut self,
        segment: Option<crate::light_color::LightColorSegment>,
    ) -> Self {
        self.light_color = segment.map(crate::light_color::LightColorSegment::normalized);
        self.light_color = self.light_color.filter(|segment| !segment.is_neutral());
        self.schema = self.effective_schema();
        self
    }

    /// V3-11：设置命名蒙版段并同步 schema。空段归一为缺段，回落版本。
    #[must_use]
    pub fn with_manual_masks(
        mut self,
        segment: Option<crate::manual_mask::ManualMaskSegment>,
    ) -> Self {
        self.manual_masks = segment.filter(|seg| !seg.is_empty());
        self.schema = self.effective_schema();
        self
    }

    /// V3-12：设置取样修复段并同步 schema。空段归一为缺段，回落版本。
    ///
    /// 首次写入非空段时，把现有旧圆点按原顺序收进段首作为兼容项并清空旧数组，
    /// 使两份列表不会同时含数据（设计 §2）。兼容项保留原圆点数据，仍用原算法。
    #[must_use]
    pub fn with_sampled_repairs(
        mut self,
        segment: Option<crate::sampled_repair::SampledRepairSegment>,
    ) -> Self {
        let mut segment = segment.filter(|seg| !seg.is_empty());
        if let (Some(seg), false) = (segment.as_mut(), self.repair_spots.is_empty()) {
            // V4-16：已由调用方原位转换／带入的旧圆点 ID 不重复追加。
            let existing: std::collections::BTreeSet<u32> = seg
                .items
                .iter()
                .map(crate::sampled_repair::RepairEntry::id)
                .collect();
            let legacy: Vec<crate::sampled_repair::RepairEntry> = self
                .repair_spots
                .iter()
                .copied()
                .filter(|spot| !existing.contains(&spot.id))
                .map(crate::sampled_repair::RepairEntry::Legacy)
                .collect();
            let mut items = legacy;
            items.extend(std::mem::take(&mut seg.items));
            seg.items = items;
            self.repair_spots.clear();
        }
        self.sampled_repairs = segment;
        self.schema = self.effective_schema();
        self
    }

    /// V3-15：整体替换按人精修段；`None` 表示移除（回到旧精修槽行为）。
    /// 空段归一为缺段，schema 随之回落。段内校验由调用方在写入前完成。
    #[must_use]
    pub fn with_portrait(mut self, segment: Option<crate::portrait::PortraitSegment>) -> Self {
        self.portrait = segment.filter(|seg| !seg.is_empty());
        self.schema = self.effective_schema();
        self
    }

    /// V3-17：整体替换形变段；`None` 表示移除。空段归一为缺段，schema 随之回落。
    /// 段内校验由调用方在写入前完成。
    #[must_use]
    pub fn with_refine(mut self, segment: Option<crate::refine::RefineSegment>) -> Self {
        self.refine = segment.filter(|seg| !seg.is_empty());
        self.schema = self.effective_schema();
        self
    }

    /// V3-19：整体替换 HDR 段；`None` 表示移除。段内校验由调用方在写入前完成。
    #[must_use]
    pub fn with_hdr(mut self, segment: Option<crate::hdr::HdrSegment>) -> Self {
        self.hdr = segment;
        self.schema = self.effective_schema();
        self
    }

    /// V3-20：整体替换创意风格段；`None` 或初值归一为缺段，schema 随之回落。
    /// 段内校验由调用方在写入前完成。
    #[must_use]
    pub fn with_creative_style(mut self, segment: Option<crate::CreativeStyleSegment>) -> Self {
        self.creative_style = segment.and_then(crate::CreativeStyleSegment::normalized);
        self.schema = self.effective_schema();
        self
    }

    /// V3-21：整体替换景深与动态模糊段；`None` 或空段归一为缺段，schema 随之回落。
    /// 段内校验由调用方在写入前完成。
    #[must_use]
    pub fn with_photo_blur(mut self, segment: Option<crate::PhotoBlurSegment>) -> Self {
        self.photo_blur = segment.filter(|seg| !seg.is_empty());
        self.schema = self.effective_schema();
        self
    }

    /// 这份文档实际应写的 schema：含 HDR 段 v23（当前最高），含形变段 v22，含按人精修段 v20，
    /// 含自动选区 v19，含取样修复段 v18，含手动蒙版段 v17，含全局光色段 v16，
    /// 含构图扩展段 v15，含镜头虚化段 v13，含胶片段 v12，含合成栈 v11，含主体／天空自动区 v10，
    /// 含美妆槽 v9，含形变槽 v8，含精修槽 v7，含人物区 v6，有 LUT 槽 v5，其余 v4。
    #[must_use]
    pub fn effective_schema(&self) -> u32 {
        // V4-16：局部选择与修复新解释（范围规则回填／固定来源／单层保护）优先判定。
        if self.has_local_repair_v2() {
            LOCAL_REPAIR_DOCUMENT_SCHEMA_VERSION
        // V4-15：修正解释的景深与动态模糊段（段版本 2）优先于其他判定。
        } else if self
            .photo_blur
            .as_ref()
            .is_some_and(|seg| seg.version >= crate::PHOTO_BLUR_V2_SEGMENT_VERSION)
        {
            PHOTO_BLUR_V2_DOCUMENT_SCHEMA_VERSION
        // V4-14/7：v2 创意段优先于有序 LUT／平滑曲线判定，避免共存时降回旧语义。
        } else if self
            .creative_style
            .as_ref()
            .is_some_and(|seg| seg.version >= crate::CREATIVE_STYLE_V2_SEGMENT_VERSION)
        {
            CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION
        // V4-13：含有序 LUT 栈段派生到 v29，可携带其他成像段。
        } else if self.lut_stack.is_some() {
            LUT_STACK_DOCUMENT_SCHEMA_VERSION
        // V4-08/3.5：含非中性平滑曲线派生到 v28，可携带其他成像段。
        } else if self.curves.has_smooth() {
            SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION
        // V3-25：含有效生成段派生到 v27。
        } else if self
            .generative
            .as_ref()
            .is_some_and(crate::GenerativeSegment::is_effective)
        {
            GENERATIVE_DOCUMENT_SCHEMA_VERSION
        // V3-22：含非空图层合成树派生到 v26。
        } else if self
            .layer_composition
            .as_ref()
            .is_some_and(crate::LayerComposition::is_effective)
        {
            crate::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION
        // V3-21：含景深与动态模糊段派生到 v25。
        } else if self.photo_blur.is_some() {
            PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION
        // V3-20：含创意风格段派生到 v24。
        } else if self.creative_style.is_some() {
            CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION
        // V3-19：含 HDR 段派生到 v23。
        } else if self.hdr.is_some() {
            crate::HDR_DOCUMENT_SCHEMA_VERSION
        // V3-17：含形变段派生到 v22。
        } else if self.refine.is_some() {
            crate::REFINE_DOCUMENT_SCHEMA_VERSION
        // V3-16：按人段内任一条目带五官/头发/妆容段派生到 v21。
        } else if self
            .portrait
            .as_ref()
            .is_some_and(|segment| segment.entries.iter().any(|entry| entry.features.is_some()))
        {
            crate::FEATURES_DOCUMENT_SCHEMA_VERSION
        // V3-15：含按人精修段派生到 v20。
        } else if self.portrait.is_some() {
            crate::PORTRAIT_DOCUMENT_SCHEMA_VERSION
        // V3-14：含自动选区的手动蒙版段派生到 v19，高于取样修复 v18。
        } else if self
            .manual_masks
            .as_ref()
            .is_some_and(crate::manual_mask::ManualMaskSegment::has_auto_select)
        {
            crate::AUTO_SELECT_DOCUMENT_SCHEMA_VERSION
        } else if self.sampled_repairs.is_some() {
            crate::SAMPLED_REPAIR_DOCUMENT_SCHEMA_VERSION
        } else if self.manual_masks.is_some() {
            crate::MANUAL_MASK_DOCUMENT_SCHEMA_VERSION
        } else if self.light_color.is_some() {
            crate::LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION
        } else if self.frame_extras.is_some() {
            crate::FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION
        } else if self.raw_develop.is_some() {
            crate::RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION
        } else if self.lens_blur.is_some() {
            crate::LENS_DOCUMENT_SCHEMA_VERSION
        } else if self.film_style.is_some() {
            crate::FILM_DOCUMENT_SCHEMA_VERSION
        } else if self
            .composition
            .as_ref()
            .is_some_and(|stack| !stack.is_empty())
        {
            crate::COMPOSITION_DOCUMENT_SCHEMA_VERSION
        } else if self.has_auto_region() {
            crate::AUTO_MASK_DOCUMENT_SCHEMA_VERSION
        } else if self.makeup.is_some() {
            crate::MAKEUP_DOCUMENT_SCHEMA_VERSION
        } else if self.warp.is_some() {
            crate::WARP_DOCUMENT_SCHEMA_VERSION
        } else if self.skin.is_some() {
            crate::SKIN_DOCUMENT_SCHEMA_VERSION
        } else if self.has_person_region() {
            PERSON_DOCUMENT_SCHEMA_VERSION
        } else if self.local_lut.is_some() {
            LUT_DOCUMENT_SCHEMA_VERSION
        } else {
            DOCUMENT_SCHEMA_VERSION
        }
    }

    /// V4-16：文档是否含新局部选择／修复解释（范围规则回填或 v2 修复项）。
    #[must_use]
    pub fn has_local_repair_v2(&self) -> bool {
        let range_recipe = self.manual_masks.as_ref().is_some_and(|seg| {
            seg.masks.iter().any(|mask| {
                mask.components.iter().any(|component| {
                    matches!(
                        &component.geometry,
                        crate::manual_mask::ComponentGeometry::ColorRange {
                            recipe: Some(_),
                            ..
                        } | crate::manual_mask::ComponentGeometry::LuminanceRange {
                            recipe: Some(_),
                            ..
                        }
                    )
                })
            })
        });
        let fixed_repair = self.sampled_repairs.as_ref().is_some_and(|seg| {
            seg.items.iter().any(|entry| {
                matches!(
                    entry,
                    crate::sampled_repair::RepairEntry::Sampled(repair)
                        if repair.algorithm_version >= crate::sampled_repair::SAMPLED_REPAIR_OPERATOR_VERSION
                )
            })
        });
        range_recipe || fixed_repair
    }

    /// 是否含人物区（含停用状态）；对象本体不内联在文档里。
    #[must_use]
    pub fn has_person_region(&self) -> bool {
        self.local_regions
            .iter()
            .any(|region| matches!(region.geometry, crate::local::RegionGeometry::Person { .. }))
    }

    /// 是否含主体或天空自动区（含停用状态）。
    #[must_use]
    pub fn has_auto_region(&self) -> bool {
        self.local_regions
            .iter()
            .any(|region| matches!(region.geometry, crate::local::RegionGeometry::Auto { .. }))
    }

    /// 校验整份文档。`extent` 为方向校正后的未裁剪源尺寸，`source` 为实际源类型。
    ///
    /// 全局参数逐条走 C03 校验表：表外 key 与源不适用都拒绝，不做静默忽略。
    ///
    /// 几何交给 [`crate::geometry::FrameGeometry`]：零细转时按四分之一转后的整数网格判边界，
    /// 有细转时按有效源四边形判四角（含边界）。非零细转缺裁框由同一处拒绝。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`]。
    #[allow(
        clippy::too_many_lines,
        reason = "按固定顺序逐段校验，拆开反而丢掉错误优先级"
    )]
    pub fn validate(&self, extent: (u32, u32), source: SourceKind) -> Result<(), DocumentError> {
        if self.schema != self.effective_schema() {
            return Err(DocumentError::UnsupportedSchema(self.schema));
        }
        // V3-04：RAW 显影段先严格校验（版本/字段/强度），普通图带段一律拒绝。
        if let Some(seg) = self.raw_develop.as_ref() {
            seg.validate().map_err(DocumentError::RawDevelop)?;
            if source != SourceKind::Raw {
                return Err(DocumentError::RawDevelopNotApplicable);
            }
        }
        // V3-19：HDR 段先严格校验（版本/解释规则/EV）；失联是运行状态，不影响设置合法性。
        if let Some(seg) = self.hdr.as_ref() {
            seg.validate().map_err(DocumentError::Hdr)?;
        }
        // V3-20：创意风格段严格校验（版本/顺序/参数/几何）；均与 HDR 段兼容。
        if let Some(seg) = self.creative_style.as_ref() {
            seg.validate().map_err(DocumentError::CreativeStyle)?;
        }
        // V3-21：景深与动态模糊段严格校验；自动景深与旧镜头虚化槽互斥，禁止重复求值。
        if let Some(seg) = self.photo_blur.as_ref() {
            seg.validate().map_err(DocumentError::PhotoBlur)?;
            if seg.needs_depth()
                && self
                    .lens_blur
                    .as_ref()
                    .is_some_and(crate::LensBlurSlot::is_effective)
            {
                return Err(DocumentError::PhotoBlur(
                    crate::PhotoBlurError::DepthOfFieldConflict,
                ));
            }
        }
        // V3-22：图层合成树严格校验；与旧平铺栈互斥，不能同时非空有效。
        if let Some(tree) = self.layer_composition.as_ref() {
            tree.validate().map_err(DocumentError::LayerComposition)?;
            if tree.is_effective()
                && self
                    .composition
                    .as_ref()
                    .is_some_and(|stack| !stack.is_empty())
            {
                return Err(DocumentError::CompositionConflict);
            }
        }
        // V3-25：生成段严格校验（版本、ID、字段、几何与扩图上限）；对象内容由服务核对。
        if let Some(segment) = self.generative.as_ref() {
            segment.validate().map_err(DocumentError::Generative)?;
        }
        // C21：镜头虚化段先严格校验（版本/字段），再谈旁路；未知版本即使全关也拒绝。
        if let Some(slot) = self.lens_blur.as_ref() {
            slot.validate().map_err(DocumentError::Lens)?;
        }
        // C20：胶片段先严格校验（版本/字段），再谈归一；未知版本即使全关也拒绝。
        if let Some(style) = self.film_style.as_ref() {
            style.validate().map_err(DocumentError::Film)?;
        }
        if let Some(slot) = self.local_lut.as_ref() {
            slot.validate().map_err(DocumentError::LocalLut)?;
        }
        if let Some(stack) = self.lut_stack.as_ref() {
            stack.validate().map_err(DocumentError::LocalLut)?;
            if self.local_lut.is_some() {
                return Err(DocumentError::LutStackConflict);
            }
            // 旧单槽与新栈互斥；空栈不允许作为合法文档保存。
            if stack.is_empty() {
                return Err(DocumentError::Malformed);
            }
        }
        if let Some(slot) = self.skin.as_ref() {
            slot.params
                .validate()
                .map_err(|_| DocumentError::Malformed)?;
            if slot.object_id.is_empty()
                || slot.person_object_id.is_empty()
                || slot.spots.len() > crate::SKIN_MAX_SPOTS
            {
                return Err(DocumentError::Malformed);
            }
            for spot in &slot.spots {
                spot.validate(extent)
                    .map_err(|_| DocumentError::Malformed)?;
            }
        }
        if let Some(slot) = self.makeup.as_ref() {
            slot.params
                .validate()
                .map_err(|_| DocumentError::Malformed)?;
            if slot.object_id.is_empty()
                || slot.provider_version.is_empty()
                || slot.person_range_id.is_empty()
                || slot.interpretation == 0
                || !(slot.lip_available || slot.blush_available)
            {
                return Err(DocumentError::Malformed);
            }
        }
        if let Some(slot) = self.warp.as_ref() {
            let detached = slot.object_id.is_empty();
            if detached != slot.person_object_id.is_empty()
                || (detached && (slot.enabled || slot.controls.iter().any(|value| *value != 0.0)))
            {
                return Err(DocumentError::Malformed);
            }
            if slot
                .controls
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 100.0)
            {
                return Err(DocumentError::Warp(crate::WarpError::InvalidValue));
            }
            // 笔迹的形状、容量与位移上界交给内核唯一的 compile 判定；
            // 槽里没有锚点，用中性对象只装笔迹检查这一半约束。
            let mut shell = crate::WarpObject::neutral();
            shell.interpretation = slot.interpretation;
            shell.strokes.clone_from(&slot.strokes);
            let (width, height) = (f64::from(extent.0), f64::from(extent.1));
            if slot
                .strokes
                .iter()
                .flat_map(|stroke| &stroke.points)
                .any(|point| !(0.0..width).contains(&point.x) || !(0.0..height).contains(&point.y))
            {
                return Err(DocumentError::Warp(crate::WarpError::InvalidValue));
            }
            shell.compile().map_err(DocumentError::Warp)?;
        }
        if let Some(stack) = self.composition.as_ref() {
            stack.validate().map_err(|_| DocumentError::Malformed)?;
        }
        validate_global_params(&self.global, source, &GLOBAL_PARAM_KEYS)?;
        self.framing.validate()?;
        // V3-07：构图扩展段先严格校验（版本/字段/范围），再进入几何判定。
        if let Some(extras) = self.frame_extras.as_ref() {
            extras.validate().map_err(|_| DocumentError::FrameExtras)?;
        }
        // V3-08：光色段先严格校验（版本/字段/范围），再进入成像。
        if let Some(segment) = self.light_color.as_ref() {
            segment.validate().map_err(|_| DocumentError::LightColor)?;
        }
        // V3-11：手动蒙版段先严格校验（版本/字段/范围/引用），再进入成像。
        if let Some(segment) = self.manual_masks.as_ref() {
            segment
                .validate(extent, source)
                .map_err(|_| DocumentError::ManualMask)?;
        }
        // 构图几何一次判完：非零细转缺框、裁框越出 G、或越出有效源四边形；
        // 带扩展段时四边形是叠加变换后的有效画面，空白策略也在这里判（审阅 R1/S1）。
        // 零细转且无扩展段时 G 就是四分之一转后的整数网格，边界比较保持整数。
        crate::geometry::FrameGeometry::new_extras(
            extent.into(),
            self.framing,
            self.crop,
            self.frame_extras.clone(),
        )?;
        validate_regions(&self.local_regions, extent, source)?;
        validate_spots(&self.repair_spots, extent)?;
        // V3-12：新段与旧圆点数组不得同时含数据（设计 §2）。
        if self.sampled_repairs_both_lists() {
            return Err(DocumentError::SampledRepairCount);
        }
        if let Some(segment) = &self.sampled_repairs {
            segment.validate()?;
        }
        // V3-15：按人精修段严格校验（版本/条目数/稳定 ID/人物引用/参数/笔迹）。
        if let Some(segment) = &self.portrait {
            segment.validate().map_err(|_| DocumentError::Portrait)?;
            // 旧精修槽与新条目在"同一人物"上不能共生效：归属无法分开时先撤下旧槽（设计 §5）。
            // 不同人物允许共存；覆盖互斥的细粒度判定在服务层按对象核对。
            if let Some(old) = self.skin.as_ref()
                && !old.person_object_id.is_empty()
                && segment
                    .entries
                    .iter()
                    .any(|entry| entry.person_object_id == old.person_object_id)
            {
                return Err(DocumentError::Portrait);
            }
        }
        // V3-17：形变段严格校验（版本/两组开关/笔迹引用/逐人部位/来源解释）。
        if let Some(segment) = &self.refine {
            segment.validate().map_err(|_| DocumentError::Refine)?;
        }
        self.curves.validate()?;
        self.color_mix.validate()?;
        Ok(())
    }

    /// 把等价写法归一成唯一表示：
    ///
    /// - 4 次四分之一转 → 0 次；
    /// - 覆盖整个构图网格的裁框 → `None`（零细转时才有确定的网格尺寸）；
    /// - 单位曲线 → 不设置；
    /// - 写回规格默认值的全局参数 → 缺席。
    ///
    /// 不做这件事的话，同一份成像会因写法不同产生两个身份，缓存与存档都会出现无意义的分叉。
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "按固定顺序逐段归一，拆开反而丢掉段间次序"
    )]
    pub fn normalized(mut self, extent: (u32, u32)) -> Self {
        self.framing = self.framing.normalized();
        // V4-13：空栈归一为缺段并回落 schema；停用与零强度条目保留。
        if self
            .lut_stack
            .as_ref()
            .is_some_and(crate::lut::LutStackSegment::is_empty)
        {
            self.lut_stack = None;
            self.schema = self.effective_schema();
        }
        // V3-07：中性扩展段归一为缺段，schema 随之回落；非中性段保留并按自身版本解释。
        if self
            .frame_extras
            .as_ref()
            .is_some_and(FrameExtras::is_neutral)
        {
            self.frame_extras = None;
            self.schema = self.effective_schema();
        }
        // V3-08：中性光色段归一为缺段，schema 随之回落。
        if self.light_color.is_some() {
            self.light_color = self
                .light_color
                .take()
                .map(crate::light_color::LightColorSegment::normalized)
                .filter(|segment| !segment.is_neutral());
            self.schema = self.effective_schema();
        }
        if let Some(grid) = self.framing.grid_extent(extent)
            && self.crop.is_some_and(|c| c.covers_all(grid))
            && self.frame_extras.is_none()
        {
            self.crop = None;
        }
        self.curves = self.curves.normalized();
        // V3-04：RAW 段即便没有手动覆盖也要保留（它锁定逐片初值），只移除等值覆盖。
        // 归一后 schema 不变（段仍在），但内容身份不会因写法不同产生假修订。
        if let Some(seg) = self.raw_develop.take() {
            self.raw_develop = Some(seg.normalized());
        }
        // C21：镜头虚化整段初值归一为缺段；schema 标签随之回落。
        if self.lens_blur.is_some() {
            self.lens_blur = self.lens_blur.and_then(crate::LensBlurSlot::normalized);
            self.schema = self.effective_schema();
        }
        // C20：整段初值归一为缺段；schema 标签随之回落。
        if self.film_style.is_some() {
            self.film_style = self.film_style.and_then(crate::FilmStyle::normalized);
            self.schema = self.effective_schema();
        }
        for region in &mut self.local_regions {
            let keys: Vec<String> = region
                .params
                .iter()
                .filter(|(key, value)| is_default_value(key, value))
                .map(|(key, _)| key.to_string())
                .collect();
            region.params.remove_many(&keys);
        }
        // V3-11：蒙版段移除默认参数，空段归一为缺段并回落 schema。
        if self.manual_masks.is_some() {
            if let Some(segment) = self.manual_masks.as_mut() {
                for mask in &mut segment.masks {
                    let keys: Vec<String> = mask
                        .params
                        .iter()
                        .filter(|(key, value)| is_default_value(key, value))
                        .map(|(key, _)| key.to_string())
                        .collect();
                    mask.params.remove_many(&keys);
                }
            }
            if self
                .manual_masks
                .as_ref()
                .is_some_and(crate::manual_mask::ManualMaskSegment::is_empty)
            {
                self.manual_masks = None;
            }
            self.schema = self.effective_schema();
        }
        // V3-12：空段归一为缺段并回落 schema。
        if self
            .sampled_repairs
            .as_ref()
            .is_some_and(crate::sampled_repair::SampledRepairSegment::is_empty)
        {
            self.sampled_repairs = None;
            self.schema = self.effective_schema();
        }
        // V3-15：空按人段归一为缺段并回落 schema。
        if self
            .portrait
            .as_ref()
            .is_some_and(crate::portrait::PortraitSegment::is_empty)
        {
            self.portrait = None;
            self.schema = self.effective_schema();
        }
        // V3-17：空形变段归一为缺段并回落 schema。
        if self
            .refine
            .as_ref()
            .is_some_and(crate::refine::RefineSegment::is_empty)
        {
            self.refine = None;
            self.schema = self.effective_schema();
        }
        // V3-21：空景深与动态模糊段归一为缺段并回落 schema。
        if self
            .photo_blur
            .as_ref()
            .is_some_and(crate::PhotoBlurSegment::is_empty)
        {
            self.photo_blur = None;
            self.schema = self.effective_schema();
        }
        // V3-22：空或停用的图层合成树归一为缺段并回落 schema。
        if self
            .layer_composition
            .as_ref()
            .is_some_and(|tree| !tree.is_effective())
        {
            self.layer_composition = None;
            self.schema = self.effective_schema();
        }
        // V3-25：空生成段归一为缺段并回落 schema；停用项保留数据与引用。
        if self
            .generative
            .as_ref()
            .is_some_and(crate::GenerativeSegment::is_empty)
        {
            self.generative = None;
            self.schema = self.effective_schema();
        }
        if self
            .global
            .iter()
            .any(|(key, value)| is_default_value(key, value))
        {
            let keys: Vec<String> = self
                .global
                .iter()
                .filter(|(key, value)| is_default_value(key, value))
                .map(|(key, _)| key.to_string())
                .collect();
            self.global.remove_many(&keys);
        }
        self
    }

    /// 是否等价于"用户什么都没改"。无档打开的基线用它决定是否跳过保存（设计 §1）。
    #[must_use]
    pub fn is_unmodified(&self, extent: (u32, u32)) -> bool {
        let normalized = self.clone().normalized(extent);
        normalized.global_defaults_are_untouched()
            && normalized.crop.is_none()
            && normalized.local_regions.is_empty()
            && normalized.repair_spots.is_empty()
            && normalized.framing.is_neutral()
            && normalized.curves.is_neutral()
            && normalized.color_mix.is_neutral()
            && normalized.local_lut.is_none()
            && normalized.lut_stack.is_none()
            && normalized.skin.is_none()
            && normalized.makeup.is_none()
            && normalized.film_style.is_none()
            // V3-04：RAW 段在首次有效编辑时创建（见 design §旧编辑和新步骤怎样共存）；
            // 段存在即表示已锁定起点，算已修改。
            && normalized.raw_develop.is_none()
            // V3-07：非中性构图段是一次实际构图修改。
            && normalized.frame_extras.is_none()
            // V3-08：非中性光色段是一次实际光色修改。
            && normalized.light_color.is_none()
            // V3-11：非空的命名蒙版段是一次实际局部编辑。
            && normalized.manual_masks.is_none()
            // V3-12：非空的取样修复段是一次实际编辑。
            && normalized.sampled_repairs.is_none()
            // V3-15：非空的按人精修段是一次实际编辑。
            && normalized.portrait.is_none()
            // V3-21：非空的景深与动态模糊段是一次实际编辑。
            && normalized.photo_blur.is_none()
            // V3-22：非空的图层合成树是一次实际编辑。
            && normalized.layer_composition.is_none()
            // V3-25：非空的生成段是一次实际编辑。
            && normalized.generative.is_none()
    }

    /// 新段与旧圆点数组是否同时含数据：两份列表不得同时非空（设计 §2）。
    #[must_use]
    pub fn sampled_repairs_both_lists(&self) -> bool {
        !self.repair_spots.is_empty()
            && self
                .sampled_repairs
                .as_ref()
                .is_some_and(|seg| !seg.is_empty())
    }

    fn global_defaults_are_untouched(&self) -> bool {
        self.global
            .iter()
            .all(|(key, value)| is_default_value(key, value))
    }

    /// 身份用规范文本：字段顺序稳定、参数顺序无关、负零与正零合并。
    ///
    /// 新字段一律走同一份编码；缺省、显式中性与等价四分之一转必须落到同一串，
    /// 否则"重开看不出改了哪里"会变成一次假修订。
    #[must_use]
    pub fn canonical_parts(&self) -> Vec<String> {
        let mut parts = vec![
            "schema".to_string(),
            self.schema.to_string(),
            "crop".to_string(),
            crate::plan::canonical_crop(self.crop),
            "local_regions".to_string(),
            crate::local::canonical_regions(&self.local_regions, true, false),
            "repair_spots".to_string(),
            crate::repair::canonical_spots(&self.repair_spots, true),
            "framing".to_string(),
            crate::plan::canonical_framing(self.framing),
            "curves".to_string(),
            crate::plan::canonical_curves(&self.curves),
            "color_mix".to_string(),
            crate::plan::canonical_color_mix(&self.color_mix),
        ];
        // V3-03/3.2：手动指定的输入配置进入内容身份；缺省自动不贡献任何字节，
        // 因此旧档（无此字段）与显式"恢复自动"得到相同身份，不会制造假修订。
        if let Some(profile) = self.input_profile {
            parts.push("input_profile".to_string());
            parts.push(match profile {
                InputProfile::Srgb => "srgb".to_string(),
                InputProfile::DisplayP3 => "display_p3".to_string(),
            });
        }
        for (key, value) in self.global.iter() {
            parts.push("param".to_string());
            parts.push(key.to_string());
            parts.push(crate::plan::canonical_value(value));
        }
        if let Some(slot) = self.local_lut.as_ref() {
            parts.extend(slot.canonical());
        }
        if let Some(stack) = self.lut_stack.as_ref() {
            parts.extend(stack.canonical());
        }
        if let Some(slot) = self.skin.as_ref() {
            parts.extend(slot.canonical());
        }
        if let Some(slot) = self.warp.as_ref() {
            parts.extend(slot.canonical());
        }
        if let Some(slot) = self.makeup.as_ref() {
            parts.extend(slot.canonical());
        }
        if let Some(stack) = self.composition.as_ref() {
            parts.extend(stack.canonical());
        }
        if let Some(tree) = self.layer_composition.as_ref() {
            parts.extend(tree.canonical());
        }
        if let Some(style) = self.film_style.as_ref() {
            parts.extend(style.canonical());
        }
        if let Some(slot) = self.lens_blur.as_ref() {
            parts.extend(slot.canonical());
        }
        if let Some(seg) = self.raw_develop.as_ref() {
            parts.extend(seg.canonical());
        }
        // V3-07：非中性构图段进入内容身份；中性段归一后为缺段，贡献空串。
        if let Some(extras) = self.frame_extras.as_ref() {
            parts.extend(extras.canonical());
        }
        // V3-08：光色段内容身份包含停用组保留的值与开关（审阅 R5）。
        if let Some(segment) = self.light_color.as_ref() {
            parts.extend(segment.canonical());
        }
        // V3-11：手动蒙版段内容身份含名称、停用组件与全部参数。
        if let Some(segment) = self.manual_masks.as_ref() {
            parts.extend(segment.canonical());
        }
        // V3-12：取样修复段内容身份含顺序、ID、锚点、覆盖、强度与引用。
        if let Some(segment) = self.sampled_repairs.as_ref() {
            parts.push("sampled_repairs".to_string());
            parts.push(segment.canonical());
        }
        // V3-15：按人精修段内容身份含停用条目与保留值。
        if let Some(segment) = self.portrait.as_ref() {
            parts.push("portrait".to_string());
            parts.push(segment.canonical());
        }
        // V3-17：形变段内容身份含停用组、笔序与来源解释。
        if let Some(segment) = self.refine.as_ref() {
            parts.push("refine".to_string());
            parts.push(segment.canonical());
        }
        // V3-19：HDR 段内容身份含冻结解释、高光保留值、开关与失联诊断。
        if let Some(segment) = self.hdr.as_ref() {
            parts.extend(segment.canonical());
        }
        // V3-20：创意风格段内容身份含完整顺序、关闭/零值、匹配解释与保护引用。
        if let Some(segment) = self.creative_style.as_ref() {
            parts.extend(segment.canonical());
        }
        // V3-21：景深与动态模糊段内容身份含停用保留值、焦点、修正、范围与保护。
        if let Some(segment) = self.photo_blur.as_ref() {
            parts.extend(segment.canonical());
        }
        // V3-25：生成段内容身份含停用保留项、开关、采用顺序与放置依据。
        if let Some(segment) = self.generative.as_ref() {
            parts.extend(segment.canonical());
        }
        parts
    }

    /// 内容身份：连续两次提交相同内容 ⇒ 同一个值 ⇒ 不产生新修订。
    #[must_use]
    pub fn content_key(&self) -> String {
        digest(&self.canonical_parts())
    }

    /// 序列化为存档里的 typed JSON。
    ///
    /// # Errors
    ///
    /// 理论上只在序列化器失败时返回 [`DocumentError::Malformed`]。
    pub fn to_json(&self) -> Result<String, DocumentError> {
        serde_json::to_string(self).map_err(|_| DocumentError::Malformed)
    }

    /// 严格解析：未知字段、缺字段、类型错都算坏记录，不做"尽力而为"的补默认值。
    ///
    /// v4 与 v5 都接受，但 schema 必须与槽配对：无槽 v4、有槽 v5。
    ///
    /// # Errors
    ///
    /// [`DocumentError::Malformed`] 或 [`DocumentError::UnsupportedSchema`]。
    pub fn from_json(text: &str) -> Result<Self, DocumentError> {
        let doc: Self = serde_json::from_str(text).map_err(|_| DocumentError::Malformed)?;
        if doc.schema != doc.effective_schema() {
            return Err(DocumentError::UnsupportedSchema(doc.schema));
        }
        Ok(doc)
    }
}

/// C04／C05 的文档形态（schema 1）：只有全局、裁剪与渐变。
///
/// 读旧档时**先按当时的白名单与几何规则校验这一份原文**，通过后才 `into_current`
/// 等价映入零构图与中性颜色（设计 §D3）。先归一化再校验会把非法字段悄悄抹掉，
/// 因此这里刻意保留原始四字段，不提供 `normalized`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyDocument {
    /// 必须是 [`LEGACY_DOCUMENT_SCHEMA_VERSION`]。
    pub schema: u32,
    pub global: ParamSet,
    /// 轴对齐裁剪，锚在方向校正后的源网格 S（当时没有构图角）。
    pub crop: Option<CropRect>,
    pub gradient: Option<LinearGradient>,
}

impl LegacyDocument {
    /// 严格解析：未知字段、缺字段、类型错都算坏记录。
    ///
    /// # Errors
    ///
    /// [`DocumentError::Malformed`] 或 [`DocumentError::UnsupportedSchema`]。
    pub fn from_json(text: &str) -> Result<Self, DocumentError> {
        let document: Self = serde_json::from_str(text).map_err(|_| DocumentError::Malformed)?;
        if document.schema != LEGACY_DOCUMENT_SCHEMA_VERSION {
            return Err(DocumentError::UnsupportedSchema(document.schema));
        }
        Ok(document)
    }

    /// 序列化为旧版 typed JSON（读档测试与服务端取证共用）。
    ///
    /// # Errors
    ///
    /// 序列化器失败时返回 [`DocumentError::Malformed`]。
    pub fn to_json(&self) -> Result<String, DocumentError> {
        serde_json::to_string(self).map_err(|_| DocumentError::Malformed)
    }

    /// 按 v1 的规则校验：全局参数白名单、裁框与渐变都在源网格 S 上。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`]。
    pub fn validate(&self, extent: (u32, u32), source: SourceKind) -> Result<(), DocumentError> {
        // C04 的白名单只有三个 key：画质两轴与后加的局部项都不得偷带。
        validate_global_params(&self.global, source, &C03_KEYS)?;
        if let Some(crop) = &self.crop {
            crop.validate(extent)?;
        }
        if let Some(gradient) = &self.gradient {
            gradient.validate(extent)?;
        }
        Ok(())
    }

    /// 等价映入当前文档：零构图角、中性曲线与颜色混合，裁框**原样保留**，
    /// 旧渐变按稳定 ID 映为一个启用的线性选区（零 EV 也保留几何）。
    ///
    /// 零构图时 G 与 S 逐像素对齐，旧框因此不需要重算。
    #[must_use]
    pub fn into_current(self) -> EditDocument {
        EditDocument {
            creative_style: None,
            frame_extras: None,
            light_color: None,
            schema: DOCUMENT_SCHEMA_VERSION,
            global: self.global,
            crop: self.crop,
            local_regions: migrate_gradient(self.gradient),
            ..EditDocument::baseline()
        }
    }
}

/// C06 的文档形态（schema 2）：构图角、曲线、颜色混合与**唯一一条**线性渐变。
///
/// 读档时先按当时的规则校验原文，通过后才 `into_current`；与 v1 同一套"先校验后迁移"，
/// 不把新字段的默认值补进去再校验。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct C06Document {
    /// 必须是 [`C06_DOCUMENT_SCHEMA_VERSION`]。
    pub schema: u32,
    pub global: ParamSet,
    pub crop: Option<CropRect>,
    pub gradient: Option<LinearGradient>,
    pub framing: Framing,
    pub curves: Curves,
    pub color_mix: ColorMix,
}

impl C06Document {
    /// 严格解析：未知字段、缺字段、类型错都算坏记录。
    ///
    /// # Errors
    ///
    /// [`DocumentError::Malformed`] 或 [`DocumentError::UnsupportedSchema`]。
    pub fn from_json(text: &str) -> Result<Self, DocumentError> {
        let document: Self = serde_json::from_str(text).map_err(|_| DocumentError::Malformed)?;
        if document.schema != C06_DOCUMENT_SCHEMA_VERSION {
            return Err(DocumentError::UnsupportedSchema(document.schema));
        }
        Ok(document)
    }

    /// 序列化为 C06 版 typed JSON（读档测试与服务端取证共用）。
    ///
    /// # Errors
    ///
    /// 序列化器失败时返回 [`DocumentError::Malformed`]。
    pub fn to_json(&self) -> Result<String, DocumentError> {
        serde_json::to_string(self).map_err(|_| DocumentError::Malformed)
    }

    /// 按 C06 的规则校验：全局白名单、构图几何、渐变与曲线／颜色混合。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`]。
    pub fn validate(&self, extent: (u32, u32), source: SourceKind) -> Result<(), DocumentError> {
        // C06 的白名单是基础十四项：画质两轴是 C08 才有的，不得偷带。
        validate_global_params(&self.global, source, &C05_KEYS)?;
        self.framing.validate()?;
        crate::geometry::FrameGeometry::new(extent.into(), self.framing, self.crop)?;
        if let Some(gradient) = &self.gradient {
            gradient.validate(extent)?;
        }
        self.curves.validate()?;
        self.color_mix.validate()?;
        Ok(())
    }

    /// 等价映入当前文档：渐变迁为一个启用线性选区，其余字段原样保留。
    #[must_use]
    pub fn into_current(self) -> EditDocument {
        EditDocument {
            schema: DOCUMENT_SCHEMA_VERSION,
            global: self.global,
            crop: self.crop,
            local_regions: migrate_gradient(self.gradient),
            repair_spots: Vec::new(),
            framing: self.framing,
            curves: self.curves,
            color_mix: self.color_mix,
            local_lut: None,
            lut_stack: None,
            skin: None,
            warp: None,
            makeup: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            input_profile: None,
            raw_develop: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
        }
    }
}

/// C07 的文档形态（schema 3）：多选区局部调整，无修补点、无画质轴。
///
/// 读档时先按当时的规则校验原文，通过后才 `into_current`；迁读只补**空点列与中性画质**，
/// 不重新生成既有局部 ID，也不把旧参数量化。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviousDocument {
    /// 必须是 [`PREVIOUS_DOCUMENT_SCHEMA_VERSION`]。
    pub schema: u32,
    pub global: ParamSet,
    pub crop: Option<CropRect>,
    pub local_regions: Vec<LocalRegion>,
    pub framing: Framing,
    pub curves: Curves,
    pub color_mix: ColorMix,
}

impl PreviousDocument {
    /// 严格解析：未知字段、缺字段、类型错都算坏记录。
    ///
    /// # Errors
    ///
    /// [`DocumentError::Malformed`] 或 [`DocumentError::UnsupportedSchema`]。
    pub fn from_json(text: &str) -> Result<Self, DocumentError> {
        let document: Self = serde_json::from_str(text).map_err(|_| DocumentError::Malformed)?;
        if document.schema != PREVIOUS_DOCUMENT_SCHEMA_VERSION {
            return Err(DocumentError::UnsupportedSchema(document.schema));
        }
        Ok(document)
    }

    /// 序列化为 C07 版 typed JSON（读档测试与服务端取证共用）。
    ///
    /// # Errors
    ///
    /// 序列化器失败时返回 [`DocumentError::Malformed`]。
    pub fn to_json(&self) -> Result<String, DocumentError> {
        serde_json::to_string(self).map_err(|_| DocumentError::Malformed)
    }

    /// 按 C07 的规则校验：全局白名单、构图几何、选区与曲线／颜色混合。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`]。
    pub fn validate(&self, extent: (u32, u32), source: SourceKind) -> Result<(), DocumentError> {
        // C07 的白名单仍是基础十四项：画质两轴与修补点都是 C08 才有的。
        validate_global_params(&self.global, source, &C05_KEYS)?;
        self.framing.validate()?;
        crate::geometry::FrameGeometry::new(extent.into(), self.framing, self.crop)?;
        validate_regions(&self.local_regions, extent, source)?;
        self.curves.validate()?;
        self.color_mix.validate()?;
        Ok(())
    }

    /// 等价映入当前文档：既有字段原样保留，补**空点列**与**中性画质**。
    #[must_use]
    pub fn into_current(self) -> EditDocument {
        EditDocument {
            schema: DOCUMENT_SCHEMA_VERSION,
            global: self.global,
            crop: self.crop,
            local_regions: self.local_regions,
            repair_spots: Vec::new(),
            framing: self.framing,
            curves: self.curves,
            color_mix: self.color_mix,
            local_lut: None,
            lut_stack: None,
            skin: None,
            warp: None,
            makeup: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            input_profile: None,
            raw_develop: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
        }
    }
}

/// 旧单渐变 → 多选区：稳定 ID 为 1，启用，端点和 EV 原值保留（零 EV 也保留几何）。
///
/// 迁移只发生一次；新档不再写 `gradient`，因此不存在"旧字段混入新档"的歧义。
#[must_use]
pub fn migrate_gradient(gradient: Option<LinearGradient>) -> Vec<LocalRegion> {
    gradient
        .map(|gradient| LocalRegion::linear(1, gradient.start, gradient.end, gradient.exposure_ev))
        .into_iter()
        .collect()
}

impl From<crate::ParamError> for DocumentError {
    fn from(value: crate::ParamError) -> Self {
        match value {
            crate::ParamError::UnknownKey(k) => Self::UnknownGlobalKey(k),
            crate::ParamError::UnsupportedForSource { key, .. } => Self::GlobalNotApplicable(key),
            other => Self::Parameter(other),
        }
    }
}

/// 全局参数逐条走 C03 校验表：表外 key 与源不适用都拒绝，不做静默忽略。
///
/// `allowed` 是**该版本的白名单**：旧档必须先在当时的允许集合下过一遍，才轮得到迁移。
/// 画质两轴是 C08 才有的，v1／v2／v3 带上它们一律拒绝。
fn validate_global_params(
    global: &ParamSet,
    source: SourceKind,
    allowed: &[&str],
) -> Result<(), DocumentError> {
    for (key, value) in global.iter() {
        if !allowed.contains(&key) {
            return Err(DocumentError::UnknownGlobalKey(key.to_string()));
        }
        let spec =
            spec_for_str(key).ok_or_else(|| DocumentError::UnknownGlobalKey(key.to_string()))?;
        spec.validate(value, source).map_err(|e| match e {
            crate::ParamError::UnsupportedForSource { .. } => {
                DocumentError::GlobalNotApplicable(key.to_string())
            }
            // 类型错、非有限、越界保留 C03 的细分错误，不再冒充「未知 key」
            other => DocumentError::Parameter(other),
        })?;
    }
    Ok(())
}

/// 该键值是否就是规格默认值（命中即等于"用户没动过"）。
#[allow(
    clippy::float_cmp,
    reason = "默认值命中判定要求逐位相等，与 ParamSpec::validate 同一口径"
)]
pub(crate) fn is_default_value(key: &str, value: &ParamValue) -> bool {
    let Some(spec) = spec_for_str(key) else {
        return false;
    };
    match value {
        ParamValue::F32(v) => *v == spec.default || (*v == 0.0 && spec.default == 0.0),
        _ => false,
    }
}

/// 局部曝光的规格引用，供服务与 UI 共用同一份值域定义。
#[must_use]
pub fn local_exposure_spec() -> Option<&'static crate::ParamSpec> {
    spec_for_str(LOCAL_PARAM_KEYS[0])
}

#[cfg(test)]
mod tests;

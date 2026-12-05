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

use crate::local::{LOCAL_ADJUSTMENT_KEYS, LocalRegion, validate_regions};
use crate::param::{C03_KEYS, C05_KEYS, ParamSet, ParamValue, SourceKind, spec_for_str};
use crate::plan::digest;
use crate::repair::{RepairSpot, validate_spots};

/// 文档 schema 版本。与 `user_version`、成像版本互相独立校验（设计 §D3）。
///
/// v1（C04/C05）只有全局、裁剪与渐变；v2（C06）增加构图角、曲线与颜色混合；
/// v3（C07）把单条渐变换成多选区 `local_regions`；
/// v4（C08）增加修补点 `repair_spots`，并开放两条全图画质轴。
pub const DOCUMENT_SCHEMA_VERSION: u32 = 4;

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

/// 一条点曲线：2–16 点，首尾 `x` 固定在 0 与 4096，内部 `x` 严格递增。
///
/// 存控制点而不是查表：查表既是派生数据，又会把采样精度伪装成用户决定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToneCurve {
    pub points: Vec<CurvePoint>,
}

impl ToneCurve {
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

/// 一份编辑文档。字段即 Schema v4 的对外形态，`schema` 让 JSON 自描述。
///
/// 八个字段都是"这张照片被修成什么样"，没有视口、工具状态或派生数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditDocument {
    /// 文档 schema 版本，写入时必须是 [`DOCUMENT_SCHEMA_VERSION`]。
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

    #[must_use]
    pub fn is_baseline(&self) -> bool {
        self.crop.is_none()
            && self.local_regions.is_empty()
            && self.repair_spots.is_empty()
            && self.global.is_empty()
            && self.framing.is_neutral()
            && self.curves.is_neutral()
            && self.color_mix.is_neutral()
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
    pub fn validate(&self, extent: (u32, u32), source: SourceKind) -> Result<(), DocumentError> {
        if self.schema != DOCUMENT_SCHEMA_VERSION {
            return Err(DocumentError::UnsupportedSchema(self.schema));
        }
        validate_global_params(&self.global, source, &GLOBAL_PARAM_KEYS)?;
        self.framing.validate()?;
        // 构图几何一次判完：非零细转缺框、裁框越出 G、或越出有效源四边形。
        // 零细转时 G 就是四分之一转后的整数网格，边界比较保持整数。
        crate::geometry::FrameGeometry::new(extent.into(), self.framing, self.crop)?;
        validate_regions(&self.local_regions, extent, source)?;
        validate_spots(&self.repair_spots, extent)?;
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
    pub fn normalized(mut self, extent: (u32, u32)) -> Self {
        self.framing = self.framing.normalized();
        if let Some(grid) = self.framing.grid_extent(extent)
            && self.crop.is_some_and(|c| c.covers_all(grid))
        {
            self.crop = None;
        }
        self.curves = self.curves.normalized();
        for region in &mut self.local_regions {
            let keys: Vec<String> = region
                .params
                .iter()
                .filter(|(key, value)| is_default_value(key, value))
                .map(|(key, _)| key.to_string())
                .collect();
            region.params.remove_many(&keys);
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
        for (key, value) in self.global.iter() {
            parts.push("param".to_string());
            parts.push(key.to_string());
            parts.push(crate::plan::canonical_value(value));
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
    /// # Errors
    ///
    /// [`DocumentError::Malformed`] 或 [`DocumentError::UnsupportedSchema`]。
    pub fn from_json(text: &str) -> Result<Self, DocumentError> {
        let doc: Self = serde_json::from_str(text).map_err(|_| DocumentError::Malformed)?;
        if doc.schema != DOCUMENT_SCHEMA_VERSION {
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
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::{
        BandAdjust, C06_DOCUMENT_SCHEMA_VERSION, C06Document, CURVE_TICKS, ColorMix, CropRect,
        CurveChannel, CurvePoint, Curves, DOCUMENT_SCHEMA_VERSION, DocumentError, EditDocument,
        Framing, GLOBAL_PARAM_KEYS, GradientEnd, HueBand, LEGACY_DOCUMENT_SCHEMA_VERSION,
        LOCAL_PARAM_KEYS, LegacyDocument, LinearGradient, MAX_QUARTER_TURNS,
        PREVIOUS_DOCUMENT_SCHEMA_VERSION, ParamScope, PreviousDocument, ToneCurve,
        local_exposure_spec, migrate_gradient,
    };
    use crate::local::{LocalRegion, RegionGeometry};
    use crate::param::{Domain, ParamKey, ParamValue, SourceKind};

    const EXTENT: (u32, u32) = (100, 50);

    fn curve(points: &[(u16, u16)]) -> ToneCurve {
        ToneCurve {
            points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
        }
    }

    fn gradient(start: (f32, f32), end: (f32, f32), ev: f32) -> LinearGradient {
        LinearGradient {
            start: GradientEnd {
                x: start.0,
                y: start.1,
            },
            end: GradientEnd { x: end.0, y: end.1 },
            exposure_ev: ev,
        }
    }

    fn doc_with_global(key: &str, value: f32) -> EditDocument {
        let mut doc = EditDocument::baseline();
        let (domain, name) = key.split_once('.').unwrap();
        let domain = match domain {
            "exposure" => Domain::Exposure,
            "color" => Domain::Color,
            "tone" => Domain::Tone,
            "detail" => Domain::Detail,
            other => panic!("测试里没有 {other} 域"),
        };
        doc.global
            .insert(
                &ParamKey::new(domain, name),
                ParamValue::F32(value),
                SourceKind::Ordinary,
            )
            .unwrap();
        doc
    }

    #[test]
    fn scopes_are_a_dimension_not_a_second_key_table() {
        // 全局与局部共用同一个稳定 key：作用域是维度，不得出现 local.exposure.ev 这种同义名
        assert_eq!(
            GLOBAL_PARAM_KEYS,
            [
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
            ]
        );
        assert_eq!(
            LOCAL_PARAM_KEYS,
            ["exposure.ev", "tone.highlights", "tone.shadows"]
        );
        assert!(ParamScope::Global.accepts("exposure.ev"));
        assert!(ParamScope::Local.accepts("exposure.ev"));
        assert!(!ParamScope::Local.accepts("color.temperature"));
        assert!(!ParamScope::Global.accepts("gradient.mask"));
        assert_eq!(ParamScope::Global.as_str(), "global");
        assert_eq!(ParamScope::Local.as_str(), "local");
        // 局部曝光的 f32／EV／值域／默认值就是全局曝光那份定义
        let spec = local_exposure_spec().unwrap();
        assert_eq!(spec.key.as_str(), "exposure.ev");
        assert_eq!(spec.unit, crate::ParamUnit::ExposureValue);
        assert_eq!((spec.min, spec.max, spec.default), (-5.0, 5.0, 0.0));
    }

    #[test]
    fn crop_is_a_half_open_integer_rect_inside_the_source_grid() {
        assert_eq!(CropRect::full(8, 4).right(), 8);
        assert_eq!(CropRect::full(8, 4).bottom(), 4);
        assert!(CropRect::full(8, 4).covers_all((8, 4)));
        assert!(!CropRect::full(8, 4).covers_all((8, 5)));
        // 半开区间：右下角恰好压在边界上是合法的（右/下不含）
        let edge = CropRect {
            x: 99,
            y: 49,
            width: 1,
            height: 1,
        };
        assert_eq!(edge.validate(EXTENT), Ok(()));
        assert_eq!(
            CropRect {
                x: 99,
                y: 49,
                width: 2,
                height: 1
            }
            .validate(EXTENT),
            Err(DocumentError::CropOutOfBounds {
                right: 101,
                bottom: 50,
                width: 100,
                height: 50
            })
        );
        for crop in [
            CropRect {
                x: 0,
                y: 0,
                width: 0,
                height: 5,
            },
            CropRect {
                x: 0,
                y: 0,
                width: 5,
                height: 0,
            },
        ] {
            assert_eq!(crop.validate(EXTENT), Err(DocumentError::CropEmpty));
        }
        assert_eq!(
            CropRect {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 2
            }
            .validate(EXTENT),
            Err(DocumentError::CropOverflow)
        );
    }

    #[test]
    fn gradient_geometry_rules_reject_degenerate_and_out_of_bounds() {
        assert_eq!(
            gradient((0.0, 0.0), (100.0, 50.0), 1.0).validate(EXTENT),
            Ok(())
        );
        // 允许端点落在图边界上（0 与 width/height）
        assert_eq!(
            gradient((0.0, 25.0), (100.0, 25.0), 0.0).validate(EXTENT),
            Ok(())
        );
        assert_eq!(
            gradient((0.0, 0.0), (0.9, 0.0), 1.0).validate(EXTENT),
            Err(DocumentError::GradientTooClose)
        );
        assert_eq!(
            gradient((0.0, 0.0), (1.0, 0.0), 1.0).validate(EXTENT),
            Ok(()),
            "恰好 1 个源像素是合法下限"
        );
        assert_eq!(
            gradient((-1.0, 0.0), (10.0, 0.0), 1.0).validate(EXTENT),
            Err(DocumentError::GradientOutOfBounds)
        );
        assert_eq!(
            gradient((0.0, 0.0), (101.0, 0.0), 1.0).validate(EXTENT),
            Err(DocumentError::GradientOutOfBounds)
        );
        assert_eq!(
            gradient((f32::NAN, 0.0), (10.0, 0.0), 1.0).validate(EXTENT),
            Err(DocumentError::GradientNotFinite)
        );
        // 局部曝光走同一份规格
        assert_eq!(
            gradient((0.0, 0.0), (10.0, 0.0), 5.000_1).validate(EXTENT),
            Err(DocumentError::LocalExposure(None))
        );
        assert_eq!(
            gradient((0.0, 0.0), (10.0, 0.0), f32::INFINITY).validate(EXTENT),
            Err(DocumentError::LocalExposure(None))
        );
    }

    #[test]
    fn weight_is_projection_from_zero_to_one_clamped_at_the_ends() {
        // 水平渐变：起点权重 0、终点权重 1、中点严格线性、外侧截断
        let g = gradient((10.0, 0.0), (30.0, 0.0), 1.0);
        assert_eq!(g.weight_at(GradientEnd { x: 10.0, y: 0.0 }), 0.0);
        assert_eq!(g.weight_at(GradientEnd { x: 20.0, y: 0.0 }), 0.5);
        assert_eq!(g.weight_at(GradientEnd { x: 30.0, y: 0.0 }), 1.0);
        assert_eq!(
            g.weight_at(GradientEnd { x: 5.0, y: 0.0 }),
            0.0,
            "起点之前截断为 0"
        );
        assert_eq!(
            g.weight_at(GradientEnd { x: 100.0, y: 49.0 }),
            1.0,
            "终点之外截断为 1"
        );
        // 水平渐变与 y 无关：同一 x 的任意行权重相同
        assert_eq!(
            g.weight_at(GradientEnd { x: 20.0, y: 49.0 }),
            g.weight_at(GradientEnd { x: 20.0, y: 0.0 })
        );
        // 取样落在像素中心 (x+0.5, y+0.5)：分母 400，逐值可手算
        assert_eq!(g.weight_at_pixel(9, 0), 0.0, "9.5 在起点之前");
        assert_eq!(g.weight_at_pixel(10, 0), 0.025);
        assert_eq!(g.weight_at_pixel(29, 0), 0.975);
        assert_eq!(g.weight_at_pixel(30, 0), 1.0, "30.5 越过终点");
        // 对角渐变按投影计算：(0,0)→(100,50)，|d|²=12500
        let d = gradient((0.0, 0.0), (100.0, 50.0), 2.0);
        assert_eq!(d.weight_at(GradientEnd { x: 50.0, y: 25.0 }), 0.5);
        assert_eq!(
            d.weight_at(GradientEnd { x: 0.0, y: 25.0 }),
            0.1,
            "垂直分量按投影计入"
        );
        // 增益 = 2^(w×EV)：端点处恰为 1 与 2^EV，中间不提前钳位
        let g2 = gradient((0.0, 0.0), (20.0, 0.0), 1.0);
        assert_eq!(
            g2.gain_at(GradientEnd { x: 0.0, y: 0.0 }),
            1.0,
            "权重 0 处不得改变像素"
        );
        assert_eq!(
            g2.gain_at(GradientEnd { x: 10.0, y: 0.0 }),
            (2.0f32).powf(0.5)
        );
        assert_eq!(g2.gain_at(GradientEnd { x: 20.0, y: 0.0 }), 2.0);
        // 负 EV 一侧：权重 1 处恰为 2^EV
        let dark = gradient((0.0, 0.0), (20.0, 0.0), -1.0);
        assert_eq!(dark.gain_at(GradientEnd { x: 20.0, y: 0.0 }), 0.5);
        assert_eq!(dark.gain_at_pixel(0, 0), (2.0f32).powf(-0.025));
    }

    #[test]
    fn baseline_is_unmodified_and_full_crop_normalizes_away() {
        let base = EditDocument::baseline();
        assert!(base.is_unmodified(EXTENT));
        assert!(base.is_baseline());
        assert_eq!(base.schema, DOCUMENT_SCHEMA_VERSION);
        // Some(full) 归一成 None：同一成像只能有一个身份
        let whole = EditDocument {
            crop: Some(CropRect::full(100, 50)),
            global: doc_with_global("exposure.ev", 0.0).global,
            ..EditDocument::baseline()
        };
        assert!(whole.is_unmodified(EXTENT), "显式全图裁剪仍是未修改");
        let norm = whole.normalized(EXTENT);
        assert_eq!(norm.crop, None);
        assert!(norm.global.is_empty(), "写回默认值等于没动过");
        assert_eq!(norm, base, "归一化后必须与基线逐字段相同");
        // 真正的编辑不会被抹掉
        let edited = doc_with_global("exposure.ev", 0.5);
        assert!(!edited.is_unmodified(EXTENT));
        assert_eq!(edited.clone().normalized(EXTENT).global.iter().count(), 1);
    }

    #[test]
    fn content_key_ignores_order_and_sign_of_zero_but_not_any_real_change() {
        let a = doc_with_global("exposure.ev", 0.5);
        let mut b = EditDocument::baseline();
        b.global
            .insert(
                &ParamKey::new(Domain::Color, "tint"),
                ParamValue::F32(0.25),
                SourceKind::Raw,
            )
            .unwrap();
        b.global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(0.5),
                SourceKind::Raw,
            )
            .unwrap();
        let mut a_raw = a.clone();
        a_raw
            .global
            .insert(
                &ParamKey::new(Domain::Color, "tint"),
                ParamValue::F32(0.25),
                SourceKind::Raw,
            )
            .unwrap();
        assert_eq!(
            a_raw.content_key(),
            b.content_key(),
            "写入顺序不该产生新内容"
        );
        assert_ne!(a.content_key(), a_raw.content_key());
        // -0.0 与 0.0 是同一个请求，与 plan 的身份口径保持一致
        let mut minus = EditDocument::baseline();
        minus
            .global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(-0.0),
                SourceKind::Ordinary,
            )
            .unwrap();
        assert_eq!(
            minus.normalized(EXTENT).content_key(),
            EditDocument::baseline().content_key()
        );
        // 端点末位变化必须可分辨，否则重开后会"看不出改了哪里"
        let g1 = EditDocument {
            local_regions: vec![LocalRegion::linear(
                1,
                GradientEnd { x: 0.0, y: 0.0 },
                GradientEnd { x: 50.0, y: 25.0 },
                1.0,
            )],
            ..EditDocument::baseline()
        };
        let g2 = EditDocument {
            local_regions: vec![LocalRegion::linear(
                1,
                GradientEnd { x: 0.0, y: 0.0 },
                GradientEnd {
                    x: 50.0,
                    y: 25.000_004,
                },
                1.0,
            )],
            ..EditDocument::baseline()
        };
        assert_ne!(g1.content_key(), g2.content_key());
        let c1 = EditDocument {
            crop: Some(CropRect {
                x: 1,
                y: 2,
                width: 3,
                height: 4,
            }),
            ..EditDocument::baseline()
        };
        let c2 = EditDocument {
            crop: Some(CropRect {
                x: 1,
                y: 2,
                width: 3,
                height: 5,
            }),
            ..EditDocument::baseline()
        };
        assert_ne!(c1.content_key(), c2.content_key(), "裁剪变化必须进身份");
    }

    #[test]
    fn json_roundtrips_typed_and_rejects_unknown_shapes() {
        let mut color_mix = ColorMix::default();
        color_mix.set(
            HueBand::Blue,
            BandAdjust {
                hue_shift: -12,
                saturation: 20,
                lightness: -5,
            },
        );
        let doc = EditDocument {
            global: doc_with_global("exposure.ev", 1.5).global,
            crop: Some(CropRect {
                x: 4,
                y: 5,
                width: 6,
                height: 7,
            }),
            local_regions: vec![LocalRegion::linear(
                1,
                GradientEnd { x: 1.0, y: 2.0 },
                GradientEnd { x: 30.0, y: 40.0 },
                -0.75,
            )],
            framing: Framing {
                quarter_turns: 1,
                angle_tenths: -25,
            },
            curves: Curves {
                rgb: Some(curve(&[(0, 0), (2048, 2200), (CURVE_TICKS, CURVE_TICKS)])),
                ..Curves::default()
            },
            color_mix,
            schema: DOCUMENT_SCHEMA_VERSION,

            repair_spots: Vec::new(),
        };
        let text = doc.to_json().unwrap();
        // typed JSON：值带类型标签，schema 号自描述，字段名稳定
        assert!(text.contains("\"f32\":1.5"), "{text}");
        assert!(text.contains("\"schema\":4"), "{text}");
        assert!(text.contains("\"quarter_turns\":1"), "{text}");
        assert!(text.contains("\"hue_shift\":-12"), "{text}");
        let back = EditDocument::from_json(&text).unwrap();
        assert_eq!(back.content_key(), doc.content_key());
        assert_eq!(back.local_regions, doc.local_regions);
        assert_eq!(back.crop, doc.crop);
        assert_eq!(back.framing, doc.framing);
        assert_eq!(back.curves, doc.curves);
        assert_eq!(back.color_mix, doc.color_mix);

        let unknown_field = text.replace("\"schema\":4", "\"schema\":4,\"tool\":\"crop\"");
        assert_eq!(
            EditDocument::from_json(&unknown_field),
            Err(DocumentError::Malformed),
            "未知字段必须当坏记录，不能被忽略"
        );
        let missing = "{\"schema\":4}";
        assert_eq!(
            EditDocument::from_json(missing),
            Err(DocumentError::Malformed),
            "新字段缺失也是坏记录，不补默认值"
        );
        let renamed = text.replace("\"curves\"", "\"curves_v1\"");
        assert_eq!(
            EditDocument::from_json(&renamed),
            Err(DocumentError::Malformed)
        );
        let legacy = text.replace("\"schema\":4", "\"schema\":1");
        assert_eq!(
            EditDocument::from_json(&legacy),
            Err(DocumentError::UnsupportedSchema(1)),
            "v1 由存档层按旧版白名单迁移，core 只认 v4"
        );
        let previous = text.replace("\"schema\":4", "\"schema\":3");
        assert_eq!(
            EditDocument::from_json(&previous),
            Err(DocumentError::UnsupportedSchema(3)),
            "v3 同样由存档层迁移"
        );
        let future = text.replace("\"schema\":4", "\"schema\":5");
        assert_eq!(
            EditDocument::from_json(&future),
            Err(DocumentError::UnsupportedSchema(5))
        );
        assert_eq!(
            EditDocument::from_json("not json"),
            Err(DocumentError::Malformed)
        );
        assert_eq!(EditDocument::from_json(""), Err(DocumentError::Malformed));
    }

    #[test]
    fn default_document_is_neutral_in_every_slice() {
        let base = EditDocument::baseline();
        assert_eq!(base.schema, DOCUMENT_SCHEMA_VERSION);
        assert_eq!(base.framing, Framing::NEUTRAL);
        assert!(base.curves.is_neutral());
        assert!(base.color_mix.is_neutral());
        assert!(base.is_baseline());
        assert!(base.is_unmodified(EXTENT));
        // 默认值不因序列化/反序列化而变成"编辑过"
        let back = EditDocument::from_json(&base.to_json().unwrap()).unwrap();
        assert_eq!(back, base);
        assert_eq!(back.content_key(), base.content_key());
    }

    #[test]
    fn framing_bounds_quarter_turns_and_fine_angle() {
        assert_eq!(Framing::NEUTRAL.validate(), Ok(()));
        assert_eq!(
            Framing {
                quarter_turns: MAX_QUARTER_TURNS,
                angle_tenths: 0
            }
            .validate(),
            Ok(())
        );
        assert_eq!(
            Framing {
                quarter_turns: MAX_QUARTER_TURNS + 1,
                angle_tenths: 0
            }
            .validate(),
            Err(DocumentError::QuarterTurnsOutOfRange)
        );
        for angle in [-450, -1, 0, 1, 450] {
            assert_eq!(
                Framing {
                    quarter_turns: 0,
                    angle_tenths: angle
                }
                .validate(),
                Ok(()),
                "{angle} 在 ±45.0° 内"
            );
        }
        for angle in [-451, 451] {
            assert_eq!(
                Framing {
                    quarter_turns: 0,
                    angle_tenths: angle
                }
                .validate(),
                Err(DocumentError::FineAngleOutOfRange)
            );
        }
        assert_eq!(
            Framing {
                quarter_turns: 0,
                angle_tenths: 15
            }
            .angle_degrees(),
            1.5
        );
        // 等价四分之一转：4 次与 0 次、5 次与 1 次是同一构图
        assert_eq!(
            Framing {
                quarter_turns: 4,
                angle_tenths: 0
            }
            .normalized(),
            Framing::NEUTRAL
        );
        assert_eq!(
            Framing {
                quarter_turns: 5,
                angle_tenths: -30
            }
            .normalized(),
            Framing {
                quarter_turns: 1,
                angle_tenths: -30
            }
        );
        assert!(Framing::NEUTRAL.is_neutral());
        assert!(
            !Framing {
                quarter_turns: 0,
                angle_tenths: 1
            }
            .is_neutral()
        );
        // 只有零细转能给出确定的 G 尺寸；奇数转交换宽高
        assert_eq!(Framing::NEUTRAL.grid_extent(EXTENT), Some(EXTENT));
        assert_eq!(
            Framing {
                quarter_turns: 1,
                angle_tenths: 0
            }
            .grid_extent(EXTENT),
            Some((EXTENT.1, EXTENT.0))
        );
        assert_eq!(
            Framing {
                quarter_turns: 0,
                angle_tenths: 3
            }
            .grid_extent(EXTENT),
            None
        );
    }

    #[test]
    fn crop_is_checked_against_the_quarter_turned_grid_and_needs_a_frame_when_angled() {
        // 转 90° 后 G 是 50×100：按源尺寸 100×50 判会误拒
        let turned = EditDocument {
            framing: Framing {
                quarter_turns: 1,
                angle_tenths: 0,
            },
            crop: Some(CropRect {
                x: 0,
                y: 0,
                width: 50,
                height: 100,
            }),
            ..EditDocument::baseline()
        };
        assert_eq!(turned.validate(EXTENT, SourceKind::Ordinary), Ok(()));
        let too_wide = EditDocument {
            crop: Some(CropRect {
                x: 0,
                y: 0,
                width: 60,
                height: 100,
            }),
            ..turned.clone()
        };
        assert_eq!(
            too_wide.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::CropOutOfBounds {
                right: 60,
                bottom: 100,
                width: 50,
                height: 100,
            })
        );
        // 非零细转不持有裁框：没有可交付的成片范围
        let angled = EditDocument {
            framing: Framing {
                quarter_turns: 0,
                angle_tenths: 5,
            },
            ..EditDocument::baseline()
        };
        assert_eq!(
            angled.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::CropRequiredForAngle)
        );
        // 细转后 G 的角落没有像素：裁框必须落在有效源四边形内
        let outside_quad = EditDocument {
            crop: Some(CropRect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            }),
            ..angled.clone()
        };
        assert_eq!(
            outside_quad.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::CropOutsideSource)
        );
        let angled_with_crop = EditDocument {
            crop: Some(CropRect {
                x: 45,
                y: 20,
                width: 10,
                height: 10,
            }),
            ..angled
        };
        assert_eq!(
            angled_with_crop.validate(EXTENT, SourceKind::Ordinary),
            Ok(())
        );
        let angled_empty = EditDocument {
            crop: Some(CropRect {
                x: 0,
                y: 0,
                width: 0,
                height: 10,
            }),
            ..angled_with_crop
        };
        assert_eq!(
            angled_empty.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::CropEmpty)
        );
    }

    #[test]
    fn normalization_collapses_equivalent_compositions() {
        let base = EditDocument::baseline();
        // 4 次四分之一转 = 不转
        let four = EditDocument {
            framing: Framing {
                quarter_turns: 4,
                angle_tenths: 0,
            },
            ..base.clone()
        };
        assert_eq!(four.clone().normalized(EXTENT).framing, Framing::NEUTRAL);
        assert_eq!(
            four.normalized(EXTENT).content_key(),
            base.content_key(),
            "等价转数不得产生第二个身份"
        );
        // 整幅裁框（含转 90° 后交换的宽高）= 没有裁框
        let full_frame = EditDocument {
            framing: Framing {
                quarter_turns: 1,
                angle_tenths: 0,
            },
            crop: Some(CropRect::full(EXTENT.1, EXTENT.0)),
            ..base.clone()
        };
        let normalized = full_frame.clone().normalized(EXTENT);
        assert_eq!(normalized.crop, None);
        assert!(
            !normalized.is_unmodified(EXTENT),
            "转 90° 本身就是编辑，只是不该再叠一个整幅裁框"
        );
        assert_eq!(
            full_frame.clone().normalized(EXTENT).content_key(),
            EditDocument {
                framing: full_frame.framing,
                ..base.clone()
            }
            .normalized(EXTENT)
            .content_key()
        );
        // 单位曲线 = 没有曲线
        let identity = EditDocument {
            curves: Curves {
                rgb: Some(curve(&[(0, 0), (CURVE_TICKS, CURVE_TICKS)])),
                ..Curves::default()
            },
            ..base.clone()
        };
        assert!(identity.clone().normalized(EXTENT).curves.is_neutral());
        assert_eq!(
            identity.clone().normalized(EXTENT).content_key(),
            base.content_key()
        );
        assert!(identity.is_unmodified(EXTENT));
    }

    #[test]
    fn curve_points_are_ticks_with_fixed_endpoints_and_strict_order() {
        assert_eq!(
            curve(&[(0, 0), (2048, 2600), (CURVE_TICKS, CURVE_TICKS)]).validate(),
            Ok(())
        );
        assert!(curve(&[(0, 0), (CURVE_TICKS, CURVE_TICKS)]).is_identity());
        assert!(!curve(&[(0, 0), (CURVE_TICKS, 4000)]).is_identity());
        // 点数 2…16
        assert_eq!(curve(&[(0, 0)]).validate(), Err(DocumentError::CurveLength));
        let mut sixteen = vec![(0u16, 0u16)];
        for step in 1..15u16 {
            sixteen.push((step * 256, 0));
        }
        sixteen.push((CURVE_TICKS, 0));
        assert_eq!(sixteen.len(), 16);
        assert_eq!(curve(&sixteen).validate(), Ok(()));
        let mut seventeen = sixteen.clone();
        seventeen.insert(1, (1, 0));
        assert_eq!(
            curve(&seventeen).validate(),
            Err(DocumentError::CurveLength)
        );
        // 端点 x 固定
        assert_eq!(
            curve(&[(1, 0), (CURVE_TICKS, CURVE_TICKS)]).validate(),
            Err(DocumentError::CurveEndpoint)
        );
        assert_eq!(
            curve(&[(0, 0), (CURVE_TICKS - 1, CURVE_TICKS)]).validate(),
            Err(DocumentError::CurveEndpoint)
        );
        // 内部 x 严格递增
        assert_eq!(
            curve(&[(0, 0), (100, 0), (100, 4096), (CURVE_TICKS, CURVE_TICKS)]).validate(),
            Err(DocumentError::CurveOrder)
        );
        assert_eq!(
            curve(&[(0, 0), (200, 0), (100, 4096), (CURVE_TICKS, CURVE_TICKS)]).validate(),
            Err(DocumentError::CurveOrder)
        );
        // 刻度上限
        assert_eq!(
            curve(&[(0, 0), (2048, 4097), (CURVE_TICKS, CURVE_TICKS)]).validate(),
            Err(DocumentError::CurveTicks)
        );
        // 通道取值只属于固定四个
        assert_eq!(
            CurveChannel::ALL.map(CurveChannel::as_str),
            ["rgb", "red", "green", "blue"]
        );
        let mut curves = Curves::default();
        curves.set(
            CurveChannel::Green,
            Some(curve(&[(0, 0), (2048, 1024), (CURVE_TICKS, CURVE_TICKS)])),
        );
        assert_eq!(
            curves.get(CurveChannel::Green).map(|c| c.points.len()),
            Some(3)
        );
        assert!(curves.get(CurveChannel::Red).is_none());
        assert_eq!(curves.iter().count(), 4);
    }

    #[test]
    fn color_mix_axes_are_bounded_and_neutral_only_at_zero() {
        assert!(ColorMix::default().is_neutral());
        assert_eq!(ColorMix::default().validate(), Ok(()));
        assert_eq!(
            BandAdjust {
                hue_shift: 30,
                saturation: -100,
                lightness: 100,
            }
            .validate(),
            Ok(())
        );
        assert_eq!(
            BandAdjust {
                hue_shift: 31,
                ..BandAdjust::NEUTRAL
            }
            .validate(),
            Err(DocumentError::ColorMixRange)
        );
        assert_eq!(
            BandAdjust {
                saturation: 101,
                ..BandAdjust::NEUTRAL
            }
            .validate(),
            Err(DocumentError::ColorMixRange)
        );
        assert_eq!(
            BandAdjust {
                lightness: -101,
                ..BandAdjust::NEUTRAL
            }
            .validate(),
            Err(DocumentError::ColorMixRange)
        );
        // 色相中心固定，顺序即环上顺序
        assert_eq!(
            HueBand::ALL.map(HueBand::center_degrees),
            [0, 30, 60, 120, 180, 240, 280, 320]
        );
        assert_eq!(
            HueBand::ALL.map(HueBand::as_str),
            [
                "red", "orange", "yellow", "green", "cyan", "blue", "purple", "magenta"
            ]
        );
        let mut mix = ColorMix::default();
        mix.set(
            HueBand::Blue,
            BandAdjust {
                hue_shift: -10,
                ..BandAdjust::NEUTRAL
            },
        );
        assert!(!mix.is_neutral());
        assert_eq!(mix.get(HueBand::Blue).hue_shift, -10);
        assert!(mix.get(HueBand::Red).is_neutral(), "不得连带改到其它色域");
        assert_eq!(mix.iter().count(), 8);
        // 覆盖该色域不得影响其它七项
        mix.set(HueBand::Blue, BandAdjust::NEUTRAL);
        assert!(mix.is_neutral());
    }

    #[test]
    fn new_slices_enter_identity_without_touching_other_slices() {
        let base = EditDocument::baseline();
        let curve_doc = EditDocument {
            curves: Curves {
                rgb: Some(curve(&[(0, 0), (2048, 2200), (CURVE_TICKS, CURVE_TICKS)])),
                ..Curves::default()
            },
            ..base.clone()
        };
        let mut mix = ColorMix::default();
        mix.set(
            HueBand::Blue,
            BandAdjust {
                saturation: 40,
                ..BandAdjust::NEUTRAL
            },
        );
        let mix_doc = EditDocument {
            color_mix: mix,
            ..base.clone()
        };
        assert!(!curve_doc.is_unmodified(EXTENT));
        assert!(!mix_doc.is_unmodified(EXTENT));
        assert_ne!(curve_doc.content_key(), base.content_key());
        assert_ne!(mix_doc.content_key(), base.content_key());
        assert_ne!(curve_doc.content_key(), mix_doc.content_key());
        // 只改下游数据：全局参数、构图与裁框都不动
        for doc in [&curve_doc, &mix_doc] {
            assert!(doc.global.is_empty());
            assert_eq!(doc.framing, Framing::NEUTRAL);
            assert!(doc.crop.is_none());
        }
        // 曲线文档不因颜色混合中性而改变身份，反之亦然
        assert_eq!(
            curve_doc.content_key(),
            EditDocument {
                curves: curve_doc.curves.clone(),
                ..base.clone()
            }
            .content_key()
        );
    }

    #[test]
    fn display_never_carries_user_values() {
        for e in [
            DocumentError::CropOutOfBounds {
                right: 101,
                bottom: 51,
                width: 100,
                height: 50,
            },
            DocumentError::LocalExposure(Some("999.5".into())),
            DocumentError::UnknownGlobalKey("skin.smooth".into()),
            DocumentError::QuarterTurnsOutOfRange,
            DocumentError::FineAngleOutOfRange,
            DocumentError::CropRequiredForAngle,
            DocumentError::CurveLength,
            DocumentError::CurveEndpoint,
            DocumentError::CurveOrder,
            DocumentError::CurveTicks,
            DocumentError::ColorMixRange,
        ] {
            let text = e.to_string();
            assert!(
                text.starts_with("geometry.")
                    || text.starts_with("param.")
                    || text.starts_with("curve.")
                    || text.starts_with("color_mix."),
                "{text}"
            );
            assert!(!text.contains("999.5"), "数值不得进日志: {text}");
        }
    }

    #[test]
    fn global_validation_uses_c05_admission_and_keeps_old_negatives_elsewhere() {
        let mut doc = EditDocument::baseline();
        doc.global
            .insert_unchecked(&ParamKey::new(Domain::Skin, "smooth"), ParamValue::F32(0.5));
        let e = doc.validate(EXTENT, SourceKind::Raw).unwrap_err();
        assert_eq!(e, DocumentError::UnknownGlobalKey("skin.smooth".into()));
        assert_eq!(e.to_string(), "param.unknown_key (skin.smooth)");
        // 越界/非有限按 C03 细分错误返回，不再冒充未知 key
        let mut out_of_range = EditDocument::baseline();
        out_of_range.global.insert_unchecked(
            &ParamKey::new(Domain::Tone, "contrast"),
            ParamValue::F32(2.0),
        );
        assert!(matches!(
            out_of_range.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::Parameter(
                crate::ParamError::OutOfRange { .. }
            ))
        ));
        let mut not_finite = EditDocument::baseline();
        not_finite.global.insert_unchecked(
            &ParamKey::new(Domain::Detail, "texture"),
            ParamValue::F32(f32::NAN),
        );
        assert!(matches!(
            not_finite.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::Parameter(
                crate::ParamError::NotFinite { .. }
            ))
        ));
        // C05：普通图的色温/色调是合法编辑；旧版本标签的负例由 T06 按版本组拒绝
        let mut ordinary_wb = EditDocument::baseline();
        ordinary_wb
            .global
            .insert(
                &ParamKey::new(Domain::Color, "temperature"),
                ParamValue::F32(0.5),
                SourceKind::Ordinary,
            )
            .unwrap();
        assert_eq!(ordinary_wb.validate(EXTENT, SourceKind::Ordinary), Ok(()));
        assert_eq!(ordinary_wb.validate(EXTENT, SourceKind::Raw), Ok(()));
        // 十四项的端点/默认在文档层都准入（逐项由 param 规格测试覆盖）
        let mut full = EditDocument::baseline();
        for key in GLOBAL_PARAM_KEYS {
            let (domain, name) = key.split_once('.').unwrap();
            let domain = match domain {
                "exposure" => Domain::Exposure,
                "color" => Domain::Color,
                "tone" => Domain::Tone,
                _ => Domain::Detail,
            };
            full.global
                .insert(
                    &ParamKey::new(domain, name),
                    ParamValue::F32(0.15),
                    SourceKind::Ordinary,
                )
                .unwrap();
        }
        assert_eq!(full.validate(EXTENT, SourceKind::Ordinary), Ok(()));
        assert_eq!(
            full.global.iter().count(),
            GLOBAL_PARAM_KEYS.len(),
            "全局准入覆盖十四项基础调整与两条画质轴"
        );
    }

    #[test]
    fn legacy_documents_parse_validate_on_the_source_grid_and_map_to_neutral_slices() {
        let legacy = LegacyDocument {
            schema: LEGACY_DOCUMENT_SCHEMA_VERSION,
            global: doc_with_global("exposure.ev", 1.0).global,
            crop: Some(CropRect {
                x: 1,
                y: 2,
                width: 30,
                height: 20,
            }),
            gradient: Some(gradient((0.0, 0.0), (50.0, 25.0), 0.5)),
        };
        let text = legacy.to_json().unwrap();
        assert!(text.contains("\"schema\":1"), "{text}");
        assert!(!text.contains("framing"), "v1 没有构图角字段: {text}");
        let back = LegacyDocument::from_json(&text).unwrap();
        assert_eq!(back, legacy);
        // 按 v1 的规则在 S 上校验：越界框与非法局部曝光都拒
        assert_eq!(legacy.validate(EXTENT, SourceKind::Ordinary), Ok(()));
        let out_of_bounds = LegacyDocument {
            crop: Some(CropRect {
                x: 90,
                y: 0,
                width: 20,
                height: 10,
            }),
            ..legacy.clone()
        };
        assert!(matches!(
            out_of_bounds.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::CropOutOfBounds { .. })
        ));
        // 迁读：零构图、中性曲线与颜色，裁框与渐变原样
        let current = back.into_current();
        assert_eq!(current.schema, DOCUMENT_SCHEMA_VERSION);
        assert_eq!(current.framing, Framing::NEUTRAL);
        assert!(current.curves.is_neutral());
        assert!(current.color_mix.is_neutral());
        assert_eq!(current.crop, legacy.crop);
        assert_eq!(current.local_regions, migrate_gradient(legacy.gradient));
        assert_eq!(
            current.global.f32(&ParamKey::new(Domain::Exposure, "ev")),
            1.0
        );
        // v1 也只认自己的 schema 与四字段
        assert_eq!(
            LegacyDocument::from_json(&text.replace("\"schema\":1", "\"schema\":2")),
            Err(DocumentError::UnsupportedSchema(2))
        );
        let extra = text.replace("\"schema\":1", "\"schema\":1,\"framing\":{}");
        assert_eq!(
            LegacyDocument::from_json(&extra),
            Err(DocumentError::Malformed)
        );
    }

    #[test]
    fn c06_documents_migrate_the_single_gradient_into_one_enabled_region() {
        let previous = C06Document {
            schema: C06_DOCUMENT_SCHEMA_VERSION,
            global: doc_with_global("exposure.ev", 0.5).global,
            crop: Some(CropRect {
                x: 2,
                y: 3,
                width: 40,
                height: 30,
            }),
            gradient: Some(gradient((1.0, 2.0), (60.0, 40.0), -0.75)),
            framing: Framing {
                quarter_turns: 1,
                angle_tenths: 0,
            },
            curves: Curves::default(),
            color_mix: ColorMix::default(),
        };
        let text = previous.to_json().unwrap();
        assert!(text.contains("\"schema\":2"), "{text}");
        let back = C06Document::from_json(&text).unwrap();
        assert_eq!(back, previous);
        back.clone().validate(EXTENT, SourceKind::Ordinary).unwrap();
        let current = back.into_current();
        assert_eq!(current.schema, DOCUMENT_SCHEMA_VERSION);
        assert_eq!(current.crop, previous.crop);
        assert_eq!(current.framing, previous.framing);
        assert_eq!(current.local_regions.len(), 1);
        let region = &current.local_regions[0];
        assert_eq!(region.id, 1);
        assert!(region.enabled);
        assert_eq!(
            region.geometry,
            RegionGeometry::Linear {
                start: GradientEnd { x: 1.0, y: 2.0 },
                end: GradientEnd { x: 60.0, y: 40.0 },
            }
        );
        assert_eq!(region.param("exposure.ev"), -0.75);
        // 迁读只补空点列：旧档本来没有修补点
        assert_eq!(current.repair_spots.len(), 0);
        // 零 EV 的旧渐变也保留几何：它仍是一个可选中的选区
        let zero = C06Document {
            gradient: Some(gradient((0.0, 0.0), (10.0, 0.0), 0.0)),
            ..previous
        };
        let current = zero.into_current();
        assert_eq!(current.local_regions.len(), 1);
        assert!(current.local_regions[0].params.is_empty());
        assert!(current.local_regions[0].geometry.is_effective());
        // v2 只认自己的 schema 与七个字段
        assert_eq!(
            C06Document::from_json(&text.replace("\"schema\":2", "\"schema\":3")),
            Err(DocumentError::UnsupportedSchema(3))
        );
        let extra = text.replace("\"schema\":2", "\"schema\":2,\"local_regions\":[]");
        assert_eq!(
            C06Document::from_json(&extra),
            Err(DocumentError::Malformed),
            "旧档不得混入新字段"
        );
    }

    #[test]
    fn c07_documents_migrate_by_adding_empty_spots_and_neutral_detail() {
        let previous = PreviousDocument {
            schema: PREVIOUS_DOCUMENT_SCHEMA_VERSION,
            global: doc_with_global("exposure.ev", 0.5).global,
            crop: Some(CropRect {
                x: 2,
                y: 3,
                width: 40,
                height: 30,
            }),
            local_regions: vec![LocalRegion::linear(
                7,
                GradientEnd { x: 1.0, y: 2.0 },
                GradientEnd { x: 60.0, y: 40.0 },
                -0.75,
            )],
            framing: Framing::NEUTRAL,
            curves: Curves::default(),
            color_mix: ColorMix::default(),
        };
        let text = previous.to_json().unwrap();
        assert!(text.contains("\"schema\":3"), "{text}");
        let back = PreviousDocument::from_json(&text).unwrap();
        assert_eq!(back, previous);
        back.clone().validate(EXTENT, SourceKind::Ordinary).unwrap();
        let current = back.into_current();
        assert_eq!(current.schema, DOCUMENT_SCHEMA_VERSION);
        // 既有选区的 ID 与几何原样保留：不重新生成、不量化
        assert_eq!(current.local_regions.len(), 1);
        assert_eq!(current.local_regions[0].id, 7);
        assert_eq!(current.local_regions[0].param("exposure.ev"), -0.75);
        // 只补空点列与中性画质
        assert_eq!(current.repair_spots.len(), 0);
        assert_eq!(
            current
                .global
                .f32(&ParamKey::new(Domain::Detail, "sharpen")),
            0.0
        );
        assert_eq!(
            current
                .global
                .f32(&ParamKey::new(Domain::Detail, "denoise")),
            0.0
        );
        // v3 只认自己的 schema
        assert_eq!(
            PreviousDocument::from_json(&text.replace("\"schema\":3", "\"schema\":4")),
            Err(DocumentError::UnsupportedSchema(4))
        );
        // 旧档不得偷带新 key 或空点列
        let mut with_detail = previous.clone();
        with_detail.global = doc_with_global("detail.sharpen", 0.0).global;
        assert_eq!(
            with_detail.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::UnknownGlobalKey(
                "detail.sharpen".to_string()
            )),
            "v3 不得带上 C08 的画质轴"
        );
        let extra = text.replace("\"schema\":3", "\"schema\":3,\"repair_spots\":[]");
        assert_eq!(
            PreviousDocument::from_json(&extra),
            Err(DocumentError::Malformed),
            "旧档不得混入修补点"
        );
    }
}

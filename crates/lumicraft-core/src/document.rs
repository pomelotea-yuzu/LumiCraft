//! 编辑文档（C04 任务 1.1 冻结的 Schema v1）。
//!
//! 一句话分工：**文档只描述"这张照片被修成什么样"**。视口尺寸、缩放、平移、前后对比
//! 状态、当前工具、撤销历史、派生像素与渲染计划都不进来——它们会因为拖窗口而变，一旦入档
//! 就等于把观察条件写成了成像事实（设计 §1）。
//!
//! 三个可编辑切片，对应三种坐标无关的内容：
//! - 全局：C05 冻结的十四项稳定 key（[`crate::C05_KEYS`]；C03 的三项仍是其历史子集）；
//! - 构图：一个轴对齐裁剪矩形，**整数半开区间**，锚在方向校正后的未裁剪源网格；
//! - 局部：唯一一条线性渐变，携带两个源坐标端点与一个局部曝光 EV。
//!
//! "全局／局部"是**目标维度**，不是两套同义 key：局部曝光直接复用 `exposure.ev` 的
//! f32／EV／值域／默认值定义，但它的算子语义是显影后的局部增益，永不写回 RAW 显影参数。

use core::fmt;

use serde::{Deserialize, Serialize};

use crate::param::{ParamSet, ParamValue, SourceKind, spec_for_str};
use crate::plan::digest;

/// 文档 schema 版本。与 `user_version`、成像版本互相独立校验（设计 §2）。
pub const DOCUMENT_SCHEMA_VERSION: u32 = 1;

/// 全局作用域开放的 key，顺序即对外呈现顺序（C05 十四项）。
pub use crate::param::C05_KEYS as GLOBAL_PARAM_KEYS;

/// 局部作用域唯一开放的 key：C04 只给渐变提供曝光。
pub const LOCAL_PARAM_KEYS: [&str; 1] = ["exposure.ev"];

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
    /// 渐变端点非有限。
    GradientNotFinite,
    /// 渐变端点越出源边界（含负值）。
    GradientOutOfBounds,
    /// 两端点距离小于 1 个源像素：权重分母退化，无法定义 0→1 的过渡。
    GradientTooClose,
    /// 局部曝光不满足 `exposure.ev` 的规格（非有限或越界）。
    LocalExposure(Option<String>),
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
            Self::GradientNotFinite => write!(f, "geometry.gradient_not_finite"),
            Self::GradientOutOfBounds => write!(f, "geometry.gradient_out_of_bounds"),
            Self::GradientTooClose => write!(f, "geometry.gradient_too_close"),
            Self::LocalExposure(_) => write!(f, "param.invalid_local_exposure"),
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

    /// 校验矩形自身与源边界。`extent` 是方向校正后的未裁剪尺寸。
    ///
    /// # Errors
    ///
    /// 空矩形、加法溢出、越出源边界。
    pub fn validate(&self, extent: (u32, u32)) -> Result<(), DocumentError> {
        if self.width == 0 || self.height == 0 {
            return Err(DocumentError::CropEmpty);
        }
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

/// 一份编辑文档。字段即 Schema v1 的对外形态，`schema` 让 JSON 自描述。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditDocument {
    /// 文档 schema 版本，写入时必须是 [`DOCUMENT_SCHEMA_VERSION`]。
    pub schema: u32,
    /// 全局参数。未出现的 key 取规格默认值，因此**空集合就是"没动过"**。
    pub global: ParamSet,
    /// 裁剪；`None` 表示全图。
    pub crop: Option<CropRect>,
    /// 唯一的线性渐变；`None` 表示无局部调整。
    pub gradient: Option<LinearGradient>,
}

impl Default for EditDocument {
    fn default() -> Self {
        Self {
            schema: DOCUMENT_SCHEMA_VERSION,
            global: ParamSet::new(),
            crop: None,
            gradient: None,
        }
    }
}

impl EditDocument {
    /// 默认基线：全局默认值、无裁剪、无渐变。无档打开时用它，但**不写库**（设计 §1）。
    #[must_use]
    pub fn baseline() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_baseline(&self) -> bool {
        self.crop.is_none() && self.gradient.is_none() && self.global.is_empty()
    }

    /// 校验整份文档。`extent` 为方向校正后的未裁剪源尺寸，`source` 为实际源类型。
    ///
    /// 全局参数逐条走 C03 校验表：表外 key 与源不适用都拒绝，不做静默忽略。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`]。
    pub fn validate(&self, extent: (u32, u32), source: SourceKind) -> Result<(), DocumentError> {
        if self.schema != DOCUMENT_SCHEMA_VERSION {
            return Err(DocumentError::UnsupportedSchema(self.schema));
        }
        for (key, value) in self.global.iter() {
            let spec = spec_for_str(key)
                .ok_or_else(|| DocumentError::UnknownGlobalKey(key.to_string()))?;
            spec.validate(value, source).map_err(|e| match e {
                crate::ParamError::UnsupportedForSource { .. } => {
                    DocumentError::GlobalNotApplicable(key.to_string())
                }
                // 类型错、非有限、越界保留 C03 的细分错误，不再冒充「未知 key」
                other => DocumentError::Parameter(other),
            })?;
        }
        if let Some(crop) = &self.crop {
            crop.validate(extent)?;
        }
        if let Some(gradient) = &self.gradient {
            gradient.validate(extent)?;
        }
        Ok(())
    }

    /// 把"覆盖全图的裁剪矩形"归一成 `None`，让无裁剪只有一种表示。
    ///
    /// 不做这件事的话，同一份成像会因为 `Some(full)` 与 `None` 两种写法产生两个身份，
    /// 缓存与存档都会出现无意义的分叉。
    #[must_use]
    pub fn normalized(mut self, extent: (u32, u32)) -> Self {
        if self.crop.is_some_and(|c| c.covers_all(extent)) {
            self.crop = None;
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
        self.global_defaults_are_untouched()
            && self.crop.is_none_or(|c| c.covers_all(extent))
            && self.gradient.is_none()
    }

    fn global_defaults_are_untouched(&self) -> bool {
        self.global
            .iter()
            .all(|(key, value)| is_default_value(key, value))
    }

    /// 身份用规范文本：字段顺序稳定、参数顺序无关、负零与正零合并。
    #[must_use]
    pub fn canonical_parts(&self) -> Vec<String> {
        let mut parts = vec![
            "schema".to_string(),
            self.schema.to_string(),
            "crop".to_string(),
            crate::plan::canonical_crop(self.crop),
            "gradient".to_string(),
            crate::plan::canonical_gradient(self.gradient),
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

impl From<crate::ParamError> for DocumentError {
    fn from(value: crate::ParamError) -> Self {
        match value {
            crate::ParamError::UnknownKey(k) => Self::UnknownGlobalKey(k),
            crate::ParamError::UnsupportedForSource { key, .. } => Self::GlobalNotApplicable(key),
            other => Self::Parameter(other),
        }
    }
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
        CropRect, DOCUMENT_SCHEMA_VERSION, DocumentError, EditDocument, GLOBAL_PARAM_KEYS,
        GradientEnd, LOCAL_PARAM_KEYS, LinearGradient, ParamScope, local_exposure_spec,
    };
    use crate::param::{Domain, ParamKey, ParamValue, SourceKind};

    const EXTENT: (u32, u32) = (100, 50);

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
            ]
        );
        assert_eq!(LOCAL_PARAM_KEYS, ["exposure.ev"]);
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
            gradient: Some(gradient((0.0, 0.0), (50.0, 25.0), 1.0)),
            ..EditDocument::baseline()
        };
        let g2 = EditDocument {
            gradient: Some(gradient((0.0, 0.0), (50.0, 25.000_004), 1.0)),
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
        let doc = EditDocument {
            global: doc_with_global("exposure.ev", 1.5).global,
            crop: Some(CropRect {
                x: 4,
                y: 5,
                width: 6,
                height: 7,
            }),
            gradient: Some(gradient((1.0, 2.0), (30.0, 40.0), -0.75)),
            schema: DOCUMENT_SCHEMA_VERSION,
        };
        let text = doc.to_json().unwrap();
        // typed JSON：值带类型标签，schema 号自描述，字段名稳定
        assert!(text.contains("\"f32\":1.5"), "{text}");
        assert!(text.contains("\"schema\":1"), "{text}");
        let back = EditDocument::from_json(&text).unwrap();
        assert_eq!(back.content_key(), doc.content_key());
        assert_eq!(back.gradient, doc.gradient);
        assert_eq!(back.crop, doc.crop);

        let unknown_field = text.replace("\"schema\":1", "\"schema\":1,\"tool\":\"crop\"");
        assert_eq!(
            EditDocument::from_json(&unknown_field),
            Err(DocumentError::Malformed),
            "未知字段必须当坏记录，不能被忽略"
        );
        let missing = "{\"schema\":1}";
        assert_eq!(
            EditDocument::from_json(missing),
            Err(DocumentError::Malformed)
        );
        let future = text.replace("\"schema\":1", "\"schema\":2");
        assert_eq!(
            EditDocument::from_json(&future),
            Err(DocumentError::UnsupportedSchema(2))
        );
        assert_eq!(
            EditDocument::from_json("not json"),
            Err(DocumentError::Malformed)
        );
        assert_eq!(EditDocument::from_json(""), Err(DocumentError::Malformed));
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
        assert_eq!(full.global.iter().count(), 14);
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
        ] {
            let text = e.to_string();
            assert!(
                text.starts_with("geometry.") || text.starts_with("param."),
                "{text}"
            );
            assert!(!text.contains("999.5"), "数值不得进日志: {text}");
        }
    }
}

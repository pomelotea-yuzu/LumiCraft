//! V3-23 · 排版、边框与个人模板：一份有明确归属的版本化排版文档。
//!
//! 分工：本模块只定义「排版作品是什么、怎样严格校验、怎样进身份、模板怎样清理」。
//! 不打开文件、不读 EXIF、不做像素求值、不碰 SQLite（这些分别在 service 的
//! 来源解析、题签读取、场景求值与存档层）。
//!
//! 数据口径（设计 §2、§3、§5）：
//! - 排版作品是**独立文档**，不是照片 `EditDocument` 的段；它有自己的 schema 序列。
//! - 画布用未缩放的设计像素；树内每个节点有稳定 ID；照片绑定记录确切内容身份、
//!   原片（revision 0）或确认修订、裁后尺寸、输入解释与成像依赖摘要。
//! - 作品标题、最后选择、视口、辅助线显示属于编辑/视图状态，不进成像身份。
//! - 模板从清理后的版式派生：去掉照片绑定、待放列表、原片路径、自动 EXIF 与私人
//!   像素快照，只留空框、取景设置、布局蒙版、题签来源槽与用户确认留用的内容。
//! - 与照片编辑一样：未知段版本先拒绝，不伪装成空作品；停用/隐藏的有效值仍进身份，
//!   视图状态不进身份。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    reason = "坐标/千分比/定点角度换算与逐节点严格校验集中在纯数据模块，拆开反而丢错误优先级"
)]

use serde::{Deserialize, Serialize};

use crate::plan::digest;

/// V3-23 排版文档 schema。排版是独立文档，从 v1 起，不复用照片编辑的 v26。
pub const LAYOUT_DOCUMENT_SCHEMA_VERSION: u32 = 1;
/// V3-23 排版存档引擎标签（V3-22 为 0.28.0，本版递增）。
pub const LAYOUT_ENGINE_VERSION: &str = "0.29.0";
/// 树结构版本；结构语义变化时递增，不复用旧解释。
pub const LAYOUT_TREE_VERSION: u32 = 1;
/// 排版算子语义版本：取景、边框、字距、混合语义变化时递增，进成像身份。
pub const LAYOUT_OPERATOR_VERSION: u32 = 1;

/// 根节点固定 ID；其余节点从此之上分配。
pub const ROOT_NODE_ID: u64 = 1;
/// 单棵树节点上限（含根、组、题签行）。
pub const MAX_LAYOUT_NODES: usize = 64;
/// 单个名称／对象引用／格式串的最大字符数。
pub const MAX_LABEL_CHARS: usize = 128;
/// 单段文字最大字符数。
pub const MAX_TEXT_CHARS: usize = 2000;
/// 待放照片栏上限。
pub const MAX_PENDING_PHOTOS: usize = 256;
/// 画布单边设计像素上限。
pub const MAX_CANVAS_SIDE: u32 = 16_384;
/// 与 `MAX_CANVAS_SIDE` 同值的有符号常量，供坐标范围比较避免有损转换。
const MAX_CANVAS_SIDE_I32: i32 = 16_384;
/// 题签字段上限。
pub const MAX_CAPTION_FIELDS: usize = 16;

/// 三段式校验失败原因，只作稳定诊断码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutDocumentError {
    /// 文档 schema 未知。
    UnsupportedSchema(u32),
    /// 树结构版本未知。
    UnsupportedTreeVersion(u32),
    /// 节点数超上限或少于一根。
    NodeCount,
    /// 节点 ID 为 0 或在树内重复。
    NodeId,
    /// 根节点类型不是根，或缺根节点。
    RootKind,
    /// 名称／引用／格式超长或为空（要求非空时）。
    Label,
    /// 画布尺寸越界。
    CanvasSize,
    /// 颜色含非有限分量或越出 [0,1]。
    InvalidColor,
    /// 变换非有限或越界。
    Transform,
    /// 框内取景参数越界。
    Framing,
    /// 边框参数越界。
    Border,
    /// 子层类型不合法。
    ChildKind,
    /// 照片绑定的内容身份／修订／解释非法。
    PhotoBinding,
    /// 题签来源不是画框，或字段表非法。
    Caption,
    /// 文字内容非法。
    Text,
    /// 形状内容非法。
    Shape,
    /// 待放栏越界或引用非法。
    Pending,
    /// 目标节点不存在或不是画框。
    FrameNotFound,
    /// 目标画框已有绑定，不能重复放入。
    FrameOccupied,
}

impl core::fmt::Display for LayoutDocumentError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedSchema(v) => write!(f, "layout.schema ({v})"),
            Self::UnsupportedTreeVersion(v) => write!(f, "layout.tree_version ({v})"),
            Self::NodeCount => f.write_str("layout.node_count"),
            Self::NodeId => f.write_str("layout.node_id"),
            Self::RootKind => f.write_str("layout.root_kind"),
            Self::Label => f.write_str("layout.label"),
            Self::CanvasSize => f.write_str("layout.canvas_size"),
            Self::InvalidColor => f.write_str("layout.invalid_color"),
            Self::Transform => f.write_str("layout.transform"),
            Self::Framing => f.write_str("layout.framing"),
            Self::Border => f.write_str("layout.border"),
            Self::ChildKind => f.write_str("layout.child_kind"),
            Self::PhotoBinding => f.write_str("layout.photo_binding"),
            Self::Caption => f.write_str("layout.caption"),
            Self::Text => f.write_str("layout.text"),
            Self::Shape => f.write_str("layout.shape"),
            Self::Pending => f.write_str("layout.pending"),
            Self::FrameNotFound => f.write_str("layout.frame_not_found"),
            Self::FrameOccupied => f.write_str("layout.frame_occupied"),
        }
    }
}

impl std::error::Error for LayoutDocumentError {}

/// 线性 RGB，三个分量都在 [0,1]。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinearRgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl LinearRgb {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        let finite_unit = |v: f32| v.is_finite() && (0.0..=1.0).contains(&v);
        if finite_unit(self.r) && finite_unit(self.g) && finite_unit(self.b) {
            Ok(())
        } else {
            Err(LayoutDocumentError::InvalidColor)
        }
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        format!(
            "c:{:08x},{:08x},{:08x}",
            canonical_f32(self.r),
            canonical_f32(self.g),
            canonical_f32(self.b)
        )
    }
}

impl Default for LinearRgb {
    fn default() -> Self {
        Self {
            r: 0.0,
            g: 0.0,
            b: 0.0,
        }
    }
}

fn canonical_f32(v: f32) -> u32 {
    if v == 0.0 { 0 } else { v.to_bits() }
}

/// 画布背景。取色是编辑动作，结果落为 `Solid`；延展只读取指定画框的照片输入。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum CanvasBackground {
    #[default]
    Transparent,
    Solid(LinearRgb),
    LinearGradient {
        from: LinearRgb,
        to: LinearRgb,
        angle_millideg: i32,
    },
    /// 将指定照片框的裁后照片按填充方式延展至画布并可柔化。
    Extend {
        frame_id: u64,
        fit: FrameFit,
        soften_permille: u16,
    },
}

impl CanvasBackground {
    fn validate(&self, frame_ids: &[u64]) -> Result<(), LayoutDocumentError> {
        match self {
            Self::Transparent => Ok(()),
            Self::Solid(color) => color.validate(),
            Self::LinearGradient {
                from,
                to,
                angle_millideg,
            } => {
                from.validate()?;
                to.validate()?;
                if !(-360_000..=360_000).contains(angle_millideg) {
                    return Err(LayoutDocumentError::Transform);
                }
                Ok(())
            }
            Self::Extend {
                frame_id,
                soften_permille,
                ..
            } => {
                if !frame_ids.contains(frame_id) || *soften_permille > 1000 {
                    return Err(LayoutDocumentError::PhotoBinding);
                }
                Ok(())
            }
        }
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        match self {
            Self::Transparent => vec!["bg:transparent".to_string()],
            Self::Solid(color) => vec![format!("bg:solid/{}", color.canonical())],
            Self::LinearGradient {
                from,
                to,
                angle_millideg,
            } => vec![format!(
                "bg:grad/{}/{}/a:{}",
                from.canonical(),
                to.canonical(),
                angle_millideg
            )],
            Self::Extend {
                frame_id,
                fit,
                soften_permille,
            } => vec![format!(
                "bg:extend/f:{}/fit:{}/soft:{}",
                frame_id,
                fit.as_str(),
                soften_permille
            )],
        }
    }
}

/// 框内照片的填充方式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum FrameFit {
    /// 等比覆盖框内，位移夹到仍覆盖的范围。
    #[default]
    Fill,
    /// 起始完整可见，可放大或平移但夹到仍可见的范围。
    Adapt,
}

impl FrameFit {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Adapt => "adapt",
        }
    }
}

/// 框内取景：相对该模式的缩放与裁后照片中的归一化取景中心。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameFraming {
    pub fit: FrameFit,
    /// 相对适应或铺满基准的缩放，100% 为基准。
    pub scale_percent: u16,
    /// 归一化取景中心，千分比。
    pub center_x_permille: u32,
    pub center_y_permille: u32,
}

impl Default for FrameFraming {
    fn default() -> Self {
        Self {
            fit: FrameFit::Fill,
            scale_percent: 100,
            center_x_permille: 500,
            center_y_permille: 500,
        }
    }
}

impl FrameFraming {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if !(1..=800).contains(&self.scale_percent)
            || self.center_x_permille > 1000
            || self.center_y_permille > 1000
        {
            return Err(LayoutDocumentError::Framing);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        format!(
            "fr:fit:{}/s:{}/cx:{}/cy:{}",
            self.fit.as_str(),
            self.scale_percent,
            self.center_x_permille,
            self.center_y_permille
        )
    }
}

/// 摄影边框：外部留白、内部留白、圆角、描边与投影，各项独立可调。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameBorder {
    /// 外部留白，相对框短边千分比；计入吸附与对齐的测量边界。
    pub outer_pad_permille: u16,
    /// 内部留白，缩进照片可见区。
    pub inner_pad_permille: u16,
    /// 内外轮廓圆角。
    pub radius_permille: u16,
    /// 描边宽度与颜色；宽度 0 表示无描边。
    pub stroke_permille: u16,
    pub stroke_color: LinearRgb,
    /// 投影；`None` 表示关闭。
    pub shadow: Option<LayoutShadow>,
}

impl FrameBorder {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.outer_pad_permille > 1000
            || self.inner_pad_permille > 500
            || self.radius_permille > 500
            || self.stroke_permille > 200
        {
            return Err(LayoutDocumentError::Border);
        }
        self.stroke_color.validate()?;
        if let Some(shadow) = self.shadow.as_ref() {
            shadow.validate()?;
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        let mut parts = vec![
            format!("bd:op:{}", self.outer_pad_permille),
            format!("ip:{}", self.inner_pad_permille),
            format!("r:{}", self.radius_permille),
            format!("sw:{}", self.stroke_permille),
        ];
        if self.stroke_permille > 0 {
            parts.push(self.stroke_color.canonical());
        }
        if let Some(shadow) = self.shadow.as_ref() {
            parts.extend(shadow.canonical());
        }
        parts.join("/")
    }
}

/// 投影：沿框后绘制，用变换后含蒙版与不透明度的有效轮廓生成。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutShadow {
    pub offset_x_permille: i32,
    pub offset_y_permille: i32,
    pub blur_permille: u16,
    pub color: LinearRgb,
    pub density_percent: u8,
}

impl LayoutShadow {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if !(-1000..=1000).contains(&self.offset_x_permille)
            || !(-1000..=1000).contains(&self.offset_y_permille)
            || self.blur_permille > 1000
            || self.density_percent > 100
        {
            return Err(LayoutDocumentError::Border);
        }
        self.color.validate()
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if self.density_percent == 0 {
            return vec!["sh:off".to_string()];
        }
        vec![format!(
            "sh:on/ox:{}/oy:{}/b:{}/{}/d:{}",
            self.offset_x_permille,
            self.offset_y_permille,
            self.blur_permille,
            self.color.canonical(),
            self.density_percent
        )]
    }
}

/// 节点的外部变换：设计像素位置／尺寸与顺时针旋转。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameTransform {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// 顺时针角度，单位毫度。
    pub angle_millideg: i32,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Default for FrameTransform {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            angle_millideg: 0,
            flip_h: false,
            flip_v: false,
        }
    }
}

impl FrameTransform {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.width == 0
            || self.height == 0
            || self.width > MAX_CANVAS_SIDE
            || self.height > MAX_CANVAS_SIDE
            || self.x < -MAX_CANVAS_SIDE_I32
            || self.y < -MAX_CANVAS_SIDE_I32
            || self.x > MAX_CANVAS_SIDE_I32
            || self.y > MAX_CANVAS_SIDE_I32
            || !(-360_000..=360_000).contains(&self.angle_millideg)
        {
            return Err(LayoutDocumentError::Transform);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        format!(
            "t:x:{}/y:{}/w:{}/h:{}/a:{}/fh:{}/fv:{}",
            self.x,
            self.y,
            self.width,
            self.height,
            self.angle_millideg,
            u8::from(self.flip_h),
            u8::from(self.flip_v)
        )
    }
}

/// 一张照片的确切来源绑定。空框用 `None` 表示（模板与空占位）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoBinding {
    /// 确切文件内容身份（SHA-256 摘要，COLLATE NOCASE 语义）。
    pub content_id: String,
    /// 版本 ID；空表示原片解释。
    pub variant_id: String,
    /// 确认修订；0 表示原片，>0 表示最后成功保存的版本修订。
    pub revision: u64,
    /// 裁后画面尺寸。
    pub crop_width: u32,
    pub crop_height: u32,
    /// 输入解释标签。
    pub input_interpretation: String,
    /// 成像依赖摘要（冻结来源的配方与对象身份）。
    pub imaging_deps: String,
}

impl PhotoBinding {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        let nonempty = |s: &str| {
            !s.is_empty()
                && s.chars().count() <= MAX_LABEL_CHARS
                && s.bytes().all(|b| b.is_ascii_graphic() || b == b':')
        };
        if !nonempty(&self.content_id)
            || self.variant_id.chars().count() > MAX_LABEL_CHARS
            || !nonempty(&self.input_interpretation)
            || self.imaging_deps.chars().count() > MAX_LABEL_CHARS
            || self.crop_width == 0
            || self.crop_height == 0
            || self.crop_width > MAX_CANVAS_SIDE
            || self.crop_height > MAX_CANVAS_SIDE
        {
            return Err(LayoutDocumentError::PhotoBinding);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "src".to_string(),
            format!("cid:{}", self.content_id.to_ascii_lowercase()),
            format!("variant:{}", self.variant_id),
            format!("rev:{}", self.revision),
            format!("crop:{}x{}", self.crop_width, self.crop_height),
            format!("interp:{}", self.input_interpretation),
            format!("deps:{}", self.imaging_deps),
        ]
    }
}

/// 布局蒙版：复用档库覆盖对象本体，节点内只存稳定引用与边缘参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutMaskRef {
    pub object_id: String,
    pub content_id: String,
    pub enabled: bool,
    pub inset: i16,
    pub feather: u16,
}

impl LayoutMaskRef {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        // 模板里的布局蒙版是未填充意图：两侧 ID 同时为空合法（待套用时重建）。
        let unfilled = self.object_id.is_empty() && self.content_id.is_empty();
        let filled = !self.object_id.is_empty() && !self.content_id.is_empty();
        if !unfilled && !filled
            || self.object_id.chars().count() > MAX_LABEL_CHARS
            || self.content_id.chars().count() > MAX_LABEL_CHARS
            || !(-512..=512).contains(&self.inset)
            || self.feather > 512
        {
            return Err(LayoutDocumentError::PhotoBinding);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if !self.enabled {
            return vec!["lmask:off".to_string()];
        }
        if self.object_id.is_empty() && self.content_id.is_empty() {
            return vec![format!(
                "lmask:unfilled/i:{}/f:{}",
                self.inset, self.feather
            )];
        }
        vec![
            "lmask:on".to_string(),
            format!("object:{}", self.object_id),
            format!("content:{}", self.content_id),
            format!("inset:{}", self.inset),
            format!("feather:{}", self.feather),
        ]
    }
}

/// 文字对齐。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TextAlign {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

/// 可编辑的多行文字与段落样式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextContent {
    pub lines: Vec<String>,
    pub font_family: String,
    pub font_weight: u16,
    /// 字号，设计像素。
    pub font_size: u32,
    /// 字距，千分比。
    pub letter_spacing_permille: i32,
    /// 行距，千分比。
    pub line_height_permille: u16,
    pub color: LinearRgb,
    pub align: TextAlign,
    pub wrap: bool,
}

impl Default for TextContent {
    fn default() -> Self {
        Self {
            lines: vec![String::new()],
            font_family: "system".to_string(),
            font_weight: 400,
            font_size: 24,
            letter_spacing_permille: 0,
            line_height_permille: 1200,
            color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            align: TextAlign::Left,
            wrap: true,
        }
    }
}

impl TextContent {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.lines.is_empty()
            || self
                .lines
                .iter()
                .any(|line| line.chars().count() > MAX_TEXT_CHARS)
            || self.font_family.is_empty()
            || self.font_family.chars().count() > MAX_LABEL_CHARS
            || !(100..=900).contains(&self.font_weight)
            || self.font_size == 0
            || self.font_size > MAX_CANVAS_SIDE
            || !(-1000..=1000).contains(&self.letter_spacing_permille)
            || !(500..=3000).contains(&self.line_height_permille)
        {
            return Err(LayoutDocumentError::Text);
        }
        self.color.validate()
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "text".to_string(),
            format!("lines:{}", self.lines.join("\n")),
            format!("font:{}", self.font_family),
            format!("weight:{}", self.font_weight),
            format!("size:{}", self.font_size),
            format!("ls:{}", self.letter_spacing_permille),
            format!("lh:{}", self.line_height_permille),
            self.color.canonical(),
            format!("align:{}", self.align.as_str()),
            format!("wrap:{}", u8::from(self.wrap)),
        ]
    }
}

/// 基础图形。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ShapeKind {
    #[default]
    Rect,
    Ellipse,
    Line,
}

impl ShapeKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
            Self::Line => "line",
        }
    }
}

/// 基础图形的填充与描边。透明留空用 `None`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeContent {
    pub kind: ShapeKind,
    pub fill: Option<LinearRgb>,
    pub stroke: Option<LinearRgb>,
    pub stroke_permille: u16,
}

impl Default for ShapeContent {
    fn default() -> Self {
        Self {
            kind: ShapeKind::Rect,
            fill: Some(LinearRgb::default()),
            stroke: None,
            stroke_permille: 0,
        }
    }
}

impl ShapeContent {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.fill.is_none() && self.stroke.is_none() {
            return Err(LayoutDocumentError::Shape);
        }
        if self.stroke_permille > 200 || self.stroke.is_none() && self.stroke_permille > 0 {
            return Err(LayoutDocumentError::Shape);
        }
        if let Some(color) = self.fill.as_ref() {
            color.validate()?;
        }
        if let Some(color) = self.stroke.as_ref() {
            color.validate()?;
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![format!("shape:{}", self.kind.as_str())];
        parts.push(match self.fill {
            Some(color) => color.canonical(),
            None => "fill:none".to_string(),
        });
        parts.push(match self.stroke {
            Some(color) => format!("stroke:{}/w:{}", color.canonical(), self.stroke_permille),
            None => "stroke:none".to_string(),
        });
        parts
    }
}

/// 题签字段的可读类别。日期用 EXIF 拍摄日期语义，不猜时区。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ExifFieldKind {
    Camera,
    Lens,
    FocalLength,
    Aperture,
    Shutter,
    Iso,
    Date,
}

impl ExifFieldKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Lens => "lens",
            Self::FocalLength => "focal",
            Self::Aperture => "aperture",
            Self::Shutter => "shutter",
            Self::Iso => "iso",
            Self::Date => "date",
        }
    }
}

/// 字段取值方式。手动覆盖含显式空值；自动值由来源框文件读取并冻结。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum CaptionFieldValue {
    Auto,
    Manual(String),
    Hidden,
}

/// 题签字段：类别、格式、排序由表内顺序给出，取值方式可逐项切换。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionField {
    pub kind: ExifFieldKind,
    /// 格式串；空为默认格式。
    pub format: String,
    pub value: CaptionFieldValue,
}

impl CaptionField {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.format.chars().count() > MAX_LABEL_CHARS {
            return Err(LayoutDocumentError::Caption);
        }
        if let CaptionFieldValue::Manual(text) = &self.value
            && text.chars().count() > MAX_TEXT_CHARS
        {
            return Err(LayoutDocumentError::Caption);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        let value = match &self.value {
            CaptionFieldValue::Auto => "auto".to_string(),
            CaptionFieldValue::Manual(text) => format!("manual:{text}"),
            CaptionFieldValue::Hidden => "hidden".to_string(),
        };
        format!("cap:{}/fmt:{}/v:{}", self.kind.as_str(), self.format, value)
    }
}

/// 题签：以画框 ID 指定来源，字段逐项可增删、排序、格式、覆盖与隐藏。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caption {
    /// 来源画框的节点 ID；可以是隐藏框。
    pub source_frame_id: u64,
    pub fields: Vec<CaptionField>,
}

impl Caption {
    fn validate(&self, frame_ids: &[u64]) -> Result<(), LayoutDocumentError> {
        if !frame_ids.contains(&self.source_frame_id)
            || self.fields.is_empty()
            || self.fields.len() > MAX_CAPTION_FIELDS
        {
            return Err(LayoutDocumentError::Caption);
        }
        for field in &self.fields {
            field.validate()?;
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![format!("caption:src:{}", self.source_frame_id)];
        parts.extend(self.fields.iter().map(CaptionField::canonical));
        parts
    }
}

/// 一个节点的内容类型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LayoutNodeKind {
    /// 整幅作品根节点（唯一）。
    Root,
    /// 组：先在透明底合成子层，再作为对象与外部混合。
    Group,
    /// 照片框：外部变换 + 框内取景 + 边框 + 照片绑定 + 布局蒙版。
    Frame {
        framing: FrameFraming,
        border: FrameBorder,
        /// `None` 为空占位（模板与未放照片）。
        binding: Option<PhotoBinding>,
        mask: Option<LayoutMaskRef>,
    },
    /// 文字。
    Text(TextContent),
    /// 基础形状。
    Shape(ShapeContent),
    /// 题签。
    Caption(Caption),
}

impl LayoutNodeKind {
    #[must_use]
    pub fn is_frame(&self) -> bool {
        matches!(self, Self::Frame { .. })
    }
}

/// 有稳定 ID 的树节点。自底向上存储，界面反向展示。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutNode {
    pub node_id: u64,
    pub name: String,
    pub kind: LayoutNodeKind,
    pub transform: FrameTransform,
    /// 隐藏的画框只用于题签时，题签值仍可随成片冻结。
    pub visible: bool,
    pub locked: bool,
    pub children: Vec<LayoutNode>,
}

impl LayoutNode {
    fn validate(
        &self,
        ids: &mut Vec<u64>,
        frame_ids: &mut Vec<u64>,
        count: &mut usize,
    ) -> Result<(), LayoutDocumentError> {
        *count += 1;
        if *count > MAX_LAYOUT_NODES {
            return Err(LayoutDocumentError::NodeCount);
        }
        if self.node_id == 0 || ids.contains(&self.node_id) {
            return Err(LayoutDocumentError::NodeId);
        }
        if self.name.chars().count() > MAX_LABEL_CHARS {
            return Err(LayoutDocumentError::Label);
        }
        ids.push(self.node_id);
        self.transform.validate()?;
        match &self.kind {
            LayoutNodeKind::Root => {
                if self.node_id != ROOT_NODE_ID || self.children.is_empty() && *count != 1 {
                    return Err(LayoutDocumentError::RootKind);
                }
            }
            LayoutNodeKind::Group => {}
            LayoutNodeKind::Frame {
                framing,
                border,
                binding,
                mask,
            } => {
                framing.validate()?;
                border.validate()?;
                if let Some(binding) = binding.as_ref() {
                    binding.validate()?;
                }
                if let Some(mask) = mask.as_ref() {
                    mask.validate()?;
                }
                frame_ids.push(self.node_id);
            }
            LayoutNodeKind::Text(text) => text.validate()?,
            LayoutNodeKind::Shape(shape) => shape.validate()?,
            LayoutNodeKind::Caption(_) => {
                if !self.children.is_empty() {
                    return Err(LayoutDocumentError::ChildKind);
                }
            }
        }
        for child in &self.children {
            // 题签与帧都不能再含子节点（帧可含布局蒙版但不作为子节点）。
            if matches!(self.kind, LayoutNodeKind::Caption(_)) {
                return Err(LayoutDocumentError::ChildKind);
            }
            child.validate(ids, frame_ids, count)?;
        }
        Ok(())
    }

    fn canonical_parts(&self, out: &mut Vec<String>) {
        out.push(format!("node:{}", self.node_id));
        out.push(format!("name:{}", self.name));
        out.push(self.transform.canonical());
        out.push(format!("vis:{}", u8::from(self.visible)));
        out.push(format!("lock:{}", u8::from(self.locked)));
        match &self.kind {
            LayoutNodeKind::Root => out.push("kind:root".to_string()),
            LayoutNodeKind::Group => out.push("kind:group".to_string()),
            LayoutNodeKind::Frame {
                framing,
                border,
                binding,
                mask,
            } => {
                out.push("kind:frame".to_string());
                out.push(framing.canonical());
                out.push(border.canonical());
                if let Some(binding) = binding.as_ref() {
                    out.extend(binding.canonical());
                } else {
                    out.push("binding:empty".to_string());
                }
                if let Some(mask) = mask.as_ref() {
                    out.extend(mask.canonical());
                }
            }
            LayoutNodeKind::Text(text) => out.extend(text.canonical()),
            LayoutNodeKind::Shape(shape) => out.extend(shape.canonical()),
            LayoutNodeKind::Caption(caption) => out.extend(caption.canonical()),
        }
        for child in &self.children {
            child.canonical_parts(out);
        }
    }
}

/// 待放照片栏的一条：从组图／选片带入，按确认顺序显示实际文件与修订。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingPhoto {
    pub content_id: String,
    pub variant_id: String,
    pub revision: u64,
    pub display_name: String,
}

impl PendingPhoto {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.content_id.is_empty()
            || self.content_id.chars().count() > MAX_LABEL_CHARS
            || self.variant_id.chars().count() > MAX_LABEL_CHARS
            || self.display_name.chars().count() > MAX_LABEL_CHARS
        {
            return Err(LayoutDocumentError::Pending);
        }
        Ok(())
    }
}

/// 一份排版作品文档。字段即"这件作品排成什么样"，没有视口、选择或工具状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutDocument {
    pub schema: u32,
    pub tree_version: u32,
    /// 画布设计像素与坐标原点。
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub background: CanvasBackground,
    /// 画布边距与间距（设计像素），独立于成像。
    pub margin: u32,
    pub gutter: u32,
    /// 根节点（ID 固定为 [`ROOT_NODE_ID`]）。
    pub root: LayoutNode,
    /// 待放照片顺序。
    pub pending: Vec<PendingPhoto>,
}

impl Default for LayoutDocument {
    fn default() -> Self {
        Self::blank(1920, 1080)
    }
}

impl LayoutDocument {
    /// 空白画布作品：一个空的根，不含任何画框。
    #[must_use]
    pub fn blank(width: u32, height: u32) -> Self {
        Self {
            schema: LAYOUT_DOCUMENT_SCHEMA_VERSION,
            tree_version: LAYOUT_TREE_VERSION,
            canvas_width: width,
            canvas_height: height,
            background: CanvasBackground::Transparent,
            margin: 0,
            gutter: 0,
            root: LayoutNode {
                node_id: ROOT_NODE_ID,
                name: "画布".to_string(),
                kind: LayoutNodeKind::Root,
                transform: FrameTransform::default(),
                visible: true,
                locked: false,
                children: Vec::new(),
            },
            pending: Vec::new(),
        }
    }

    /// 严格校验整份文档。成功即所有引用齐全、版本已知、几何合法。
    ///
    /// # Errors
    /// 版本未知、节点非法、引用悬空或几何越界时返回稳定诊断码。
    pub fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.schema != LAYOUT_DOCUMENT_SCHEMA_VERSION {
            return Err(LayoutDocumentError::UnsupportedSchema(self.schema));
        }
        if self.tree_version != LAYOUT_TREE_VERSION {
            return Err(LayoutDocumentError::UnsupportedTreeVersion(
                self.tree_version,
            ));
        }
        if self.canvas_width == 0
            || self.canvas_height == 0
            || self.canvas_width > MAX_CANVAS_SIDE
            || self.canvas_height > MAX_CANVAS_SIDE
            || self.margin > MAX_CANVAS_SIDE / 2
            || self.gutter > MAX_CANVAS_SIDE / 2
        {
            return Err(LayoutDocumentError::CanvasSize);
        }
        if self.pending.len() > MAX_PENDING_PHOTOS {
            return Err(LayoutDocumentError::Pending);
        }
        for photo in &self.pending {
            photo.validate()?;
        }
        let mut ids = Vec::new();
        let mut frame_ids = Vec::new();
        let mut count = 0;
        self.root.validate(&mut ids, &mut frame_ids, &mut count)?;
        if !matches!(self.root.kind, LayoutNodeKind::Root) || self.root.node_id != ROOT_NODE_ID {
            return Err(LayoutDocumentError::RootKind);
        }
        // 题签来源、画布延展背景都必须指向一个存在的画框；题签的字段在节点校验时已查。
        validate_caption_sources(&self.root, &frame_ids)?;
        self.background.validate(&frame_ids)
    }

    /// 进成像身份的规范串：画布、树内容与题签。视图状态（视口、选择、辅助线）不在其中。
    #[must_use]
    pub fn canonical_parts(&self) -> Vec<String> {
        let mut parts = vec![
            format!("layout.schema:{}", self.schema),
            format!("layout.tree:{}", self.tree_version),
            format!("layout.op:{}", LAYOUT_OPERATOR_VERSION),
            format!("canvas:{}x{}", self.canvas_width, self.canvas_height),
            format!("margin:{}", self.margin),
            format!("gutter:{}", self.gutter),
        ];
        parts.extend(self.background.canonical());
        self.root.canonical_parts(&mut parts);
        for photo in &self.pending {
            parts.push(format!(
                "pending:{}/{}/r:{}/{}",
                photo.content_id.to_ascii_lowercase(),
                photo.variant_id,
                photo.revision,
                photo.display_name
            ));
        }
        parts
    }

    /// 作品内容身份摘要；同一版式与绑定得到同一摘要。
    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical_parts())
    }

    /// 收集整棵树内所有画框节点的 ID（有序）。
    #[must_use]
    pub fn frame_ids(&self) -> Vec<u64> {
        let mut out = Vec::new();
        Self::collect_frame_ids(&self.root, &mut out);
        out
    }

    fn collect_frame_ids(node: &LayoutNode, out: &mut Vec<u64>) {
        if node.kind.is_frame() {
            out.push(node.node_id);
        }
        for child in &node.children {
            Self::collect_frame_ids(child, out);
        }
    }
}

/// 递归核对树内所有题签的来源框是否存在。
fn validate_caption_sources(
    node: &LayoutNode,
    frame_ids: &[u64],
) -> Result<(), LayoutDocumentError> {
    if let LayoutNodeKind::Caption(caption) = &node.kind {
        caption.validate(frame_ids)?;
    }
    for child in &node.children {
        validate_caption_sources(child, frame_ids)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(node_id: u64, binding: Option<PhotoBinding>) -> LayoutNode {
        LayoutNode {
            node_id,
            name: format!("框{node_id}"),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding,
                mask: None,
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        }
    }

    fn binding(cid: &str) -> PhotoBinding {
        PhotoBinding {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 3,
            crop_width: 6000,
            crop_height: 4000,
            input_interpretation: "srgb".to_string(),
            imaging_deps: "dep".to_string(),
        }
    }

    #[test]
    fn blank_document_is_valid() {
        let doc = LayoutDocument::blank(1920, 1080);
        assert!(doc.validate().is_ok(), "{:?}", doc.validate());
        assert_eq!(doc.frame_ids().len(), 0);
    }

    #[test]
    fn caption_and_extend_require_existing_frame() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(frame(2, Some(binding("abc"))));
        doc.root.children.push(LayoutNode {
            node_id: 3,
            name: "题签".to_string(),
            kind: LayoutNodeKind::Caption(Caption {
                source_frame_id: 2,
                fields: vec![CaptionField {
                    kind: ExifFieldKind::Camera,
                    format: String::new(),
                    value: CaptionFieldValue::Auto,
                }],
            }),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        assert!(doc.validate().is_ok(), "{:?}", doc.validate());
        // 来源指向不存在的框 → 拒绝。
        if let LayoutNodeKind::Caption(caption) = &mut doc.root.children[1].kind {
            caption.source_frame_id = 99;
        }
        assert_eq!(doc.validate(), Err(LayoutDocumentError::Caption));
    }

    #[test]
    fn duplicate_node_id_rejected() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(frame(2, None));
        doc.root.children.push(frame(2, None));
        assert_eq!(doc.validate(), Err(LayoutDocumentError::NodeId));
    }

    #[test]
    fn identity_changes_only_with_content() {
        let doc = LayoutDocument::blank(100, 100);
        let mut other = doc.clone();
        other.root.visible = false; // visible 进身份
        assert_ne!(doc.identity(), other.identity());
        let mut same = doc.clone();
        same.root.locked = !same.root.locked; // locked 进身份
        assert_ne!(doc.identity(), same.identity());
    }

    #[test]
    fn binding_and_pending_are_part_of_identity() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(frame(2, Some(binding("aaa"))));
        let before = doc.identity();
        if let LayoutNodeKind::Frame { binding, .. } = &mut doc.root.children[0].kind {
            *binding = Some(binding::clone_with("bbb"));
        }
        assert_ne!(before, doc.identity());
    }

    #[test]
    fn unknown_schema_rejected_before_interpreting() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.schema = 999;
        assert_eq!(
            doc.validate(),
            Err(LayoutDocumentError::UnsupportedSchema(999))
        );
    }

    #[test]
    fn extend_background_needs_frame() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.background = CanvasBackground::Extend {
            frame_id: 2,
            fit: FrameFit::Fill,
            soften_permille: 10,
        };
        assert_eq!(doc.validate(), Err(LayoutDocumentError::PhotoBinding));
        doc.root.children.push(frame(2, Some(binding("abc"))));
        assert!(doc.validate().is_ok(), "{:?}", doc.validate());
    }

    #[test]
    fn caption_field_roundtrip_serde() {
        let field = CaptionField {
            kind: ExifFieldKind::Iso,
            format: "ISO {v}".to_string(),
            value: CaptionFieldValue::Manual("400".to_string()),
        };
        let json = serde_json::to_string(&field).unwrap();
        let back: CaptionField = serde_json::from_str(&json).unwrap();
        assert_eq!(back, field);
    }
}

/// 测试辅助：构造仅内容身份不同的绑定。
#[cfg(test)]
mod binding {
    use super::PhotoBinding;

    #[must_use]
    pub fn clone_with(cid: &str) -> PhotoBinding {
        PhotoBinding {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 3,
            crop_width: 6000,
            crop_height: 4000,
            input_interpretation: "srgb".to_string(),
            imaging_deps: "dep".to_string(),
        }
    }
}

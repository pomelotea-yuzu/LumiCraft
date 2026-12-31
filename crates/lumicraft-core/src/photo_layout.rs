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

/// V3-24 排版文档 schema。排版是独立文档，从 v1 起，不复用照片编辑的 v26。
///
/// v2 增加切片设置、`PendingPhoto` 稳定项身份与前景节点；v1（V3-23）文档按原样
/// 读取，缺省字段走 `Default`，成像解释保持 v1 语义。
pub const LAYOUT_DOCUMENT_SCHEMA_VERSION: u32 = 2;
/// V3-23 排版文档 schema：存档读取仍兼容，历史步骤按保存版本解释。
pub const LAYOUT_DOCUMENT_SCHEMA_V1: u32 = 1;
/// V3-24 排版存档引擎标签（V3-23 为 0.29.0，本版递增）。
pub const LAYOUT_ENGINE_VERSION: &str = "0.30.0";
/// V3-23 排版存档引擎标签，读取兼容。
pub const LAYOUT_ENGINE_V1: &str = "0.29.0";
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
    /// 切片设置非法（行列、乘积、留隙、顺序或裁切框越界）。
    Slice,
    /// 本机标识节点非法（受管素材引用或尺寸非法）。
    Badge,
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
            Self::Slice => f.write_str("layout.slice"),
            Self::Badge => f.write_str("layout.badge"),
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
    ///
    /// V4-20：空槽底色随背景一起保存；`None` 为透明（旧文档缺省），`Some` 为实色。
    /// 空框显示底色，填图后从新片求值。
    Extend {
        frame_id: u64,
        fit: FrameFit,
        soften_permille: u16,
        #[serde(default)]
        empty_color: Option<LinearRgb>,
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
                empty_color,
                ..
            } => {
                if !frame_ids.contains(frame_id) || *soften_permille > 1000 {
                    return Err(LayoutDocumentError::PhotoBinding);
                }
                if let Some(color) = empty_color {
                    color.validate()?;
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
                empty_color,
            } => {
                let empty = match empty_color {
                    Some(color) => color.canonical(),
                    None => "none".to_string(),
                };
                vec![format!(
                    "bg:extend/f:{}/fit:{}/soft:{}/empty:{}",
                    frame_id,
                    fit.as_str(),
                    soften_permille,
                    empty
                )]
            }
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
        if !self.is_valid() {
            return Err(LayoutDocumentError::Framing);
        }
        Ok(())
    }

    /// V4-20 · 取景参数是否在合法范围内（逐行取景草稿核对用）。
    #[must_use]
    pub fn is_valid(&self) -> bool {
        (1..=800).contains(&self.scale_percent)
            && self.center_x_permille <= 1000
            && self.center_y_permille <= 1000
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
    /// 是否已填具体覆盖引用（非模板空槽）。
    #[must_use]
    pub fn is_filled(&self) -> bool {
        !self.object_id.is_empty() && !self.content_id.is_empty()
    }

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

/// V4-20 · 手绘蒙版的布局引用身份：`object_id = brush:<选区 ID>` 与内容摘要。
///
/// 覆盖保存在该修法确认文档的局部选区里，不需要分析对象即可在离线时映射采用；
/// 摘要含构图几何身份，换裁切、旋转、翻转或形变后旧引用不再命中。
#[must_use]
pub fn brush_mask_identity(
    geometry_id: &str,
    region_id: u32,
    strokes: &[crate::BrushStroke],
) -> (String, String) {
    let canonical = crate::local::canonical_brush_strokes(strokes);
    let digest = crate::plan::digest(&[
        "layout-brush-mask".to_string(),
        geometry_id.to_string(),
        region_id.to_string(),
        canonical,
    ]);
    (format!("brush:{region_id}"), digest)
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

/// V4-20 · 题签缺失策略：确认缺失的自动字段默认省略该项并跳过相邻多余分隔符；
/// 也可为缺失字段显示占位文字。旧文档缺省为省略。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum CaptionMissingPolicy {
    #[default]
    Omit,
    Placeholder(String),
}

impl CaptionMissingPolicy {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if let Self::Placeholder(text) = self
            && text.chars().count() > MAX_TEXT_CHARS
        {
            return Err(LayoutDocumentError::Caption);
        }
        Ok(())
    }

    /// 确认缺失时排进画面的占位文字；省略策略返回 `None`。
    #[must_use]
    pub fn placeholder(&self) -> Option<&str> {
        match self {
            Self::Omit => None,
            Self::Placeholder(text) => Some(text),
        }
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        match self {
            Self::Omit => "capmiss:omit".to_string(),
            Self::Placeholder(text) => format!("capmiss:ph:{text}"),
        }
    }
}

/// V4-20 · 题签文字样式：复用普通文字的字体、字重、字号、颜色、对齐、间距和
/// 换行参数，内容由字段生成。旧文档缺省用普通文字默认样式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CaptionStyle {
    pub font_family: String,
    pub font_weight: u16,
    pub font_size: u32,
    pub letter_spacing_permille: i32,
    pub line_height_permille: u16,
    pub color: LinearRgb,
    pub align: TextAlign,
    pub wrap: bool,
}

impl Default for CaptionStyle {
    fn default() -> Self {
        let text = TextContent::default();
        Self {
            font_family: text.font_family,
            font_weight: text.font_weight,
            font_size: text.font_size,
            letter_spacing_permille: text.letter_spacing_permille,
            line_height_permille: text.line_height_permille,
            color: text.color,
            align: text.align,
            wrap: text.wrap,
        }
    }
}

impl CaptionStyle {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.font_family.is_empty()
            || self.font_family.chars().count() > MAX_LABEL_CHARS
            || !(100..=900).contains(&self.font_weight)
            || self.font_size == 0
            || self.font_size > MAX_CANVAS_SIDE
            || !(-1000..=1000).contains(&self.letter_spacing_permille)
            || !(500..=3000).contains(&self.line_height_permille)
        {
            return Err(LayoutDocumentError::Caption);
        }
        self.color
            .validate()
            .map_err(|_| LayoutDocumentError::Caption)
    }

    /// 把题签样式套到由字段生成的文字行上，供画布与成片共用同一段落解释。
    #[must_use]
    pub fn text_content(&self, lines: Vec<String>) -> TextContent {
        TextContent {
            lines: if lines.is_empty() {
                vec![String::new()]
            } else {
                lines
            },
            font_family: self.font_family.clone(),
            font_weight: self.font_weight,
            font_size: self.font_size,
            letter_spacing_permille: self.letter_spacing_permille,
            line_height_permille: self.line_height_permille,
            color: self.color,
            align: self.align,
            wrap: self.wrap,
        }
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "cstyle".to_string(),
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

/// 题签：以画框 ID 指定来源，字段逐项可增删、排序、格式、覆盖与隐藏。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caption {
    /// 来源画框的节点 ID；可以是隐藏框。
    pub source_frame_id: u64,
    pub fields: Vec<CaptionField>,
    /// V4-20：文字样式与缺失策略；旧文档缺省为普通文字默认样式与省略策略。
    #[serde(default)]
    pub style: CaptionStyle,
    #[serde(default)]
    pub missing: CaptionMissingPolicy,
}

impl Caption {
    /// 新题签的默认字段：机身、焦距、光圈、快门、感光度，可继续增删、排序。
    #[must_use]
    pub fn default_fields() -> Vec<CaptionField> {
        [
            ExifFieldKind::Camera,
            ExifFieldKind::FocalLength,
            ExifFieldKind::Aperture,
            ExifFieldKind::Shutter,
            ExifFieldKind::Iso,
        ]
        .into_iter()
        .map(|kind| CaptionField {
            kind,
            format: String::new(),
            value: CaptionFieldValue::Auto,
        })
        .collect()
    }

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
        self.style.validate()?;
        self.missing.validate()?;
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![format!("caption:src:{}", self.source_frame_id)];
        parts.extend(self.fields.iter().map(CaptionField::canonical));
        parts.extend(self.style.canonical());
        parts.push(self.missing.canonical());
        parts
    }
}

/// 跨格前景：从确切来源修订采用的命名蒙版，作为独立图层跨出原框。
///
/// 持有确切照片绑定与采用时的覆盖对象引用；保存采用时来源框的内边距、取景与
/// 变换，使前景初次放置与源框对齐；之后可独立移动、缩放、旋转、调层序与投影。
/// 换源框的照片不改变已采用的前景。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForegroundContent {
    /// 来源画框节点 ID（采用时的源，仅溯源，不驱动后续更新）。
    pub source_frame_id: u64,
    /// 确切照片绑定；失联时预检拦下，求值不拿空素材顶替。
    pub binding: Option<PhotoBinding>,
    /// 采用的覆盖对象引用（命名蒙版/手绘蒙版，绑定裁后照片坐标）。
    pub mask: LayoutMaskRef,
    /// 采用时来源框的框内取景，供与源框共享同一源到画布映射。
    pub framing: FrameFraming,
    /// 采用时来源框的内留白（千分比），决定图像可见区。
    pub inner_pad_permille: u16,
    /// 轮廓投影（方向与软硬可调）。
    pub shadow: Option<LayoutShadow>,
}

impl ForegroundContent {
    fn validate(&self, frame_ids: &[u64]) -> Result<(), LayoutDocumentError> {
        if !frame_ids.contains(&self.source_frame_id) {
            return Err(LayoutDocumentError::PhotoBinding);
        }
        if self.inner_pad_permille > 500 {
            return Err(LayoutDocumentError::Framing);
        }
        self.framing.validate()?;
        self.mask.validate()?;
        if let Some(binding) = self.binding.as_ref() {
            binding.validate()?;
        }
        if let Some(shadow) = self.shadow.as_ref() {
            shadow.validate()?;
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            format!("fg:src:{}", self.source_frame_id),
            format!("fg.ip:{}", self.inner_pad_permille),
        ];
        parts.extend(self.framing.canonical().split('/').map(str::to_string));
        parts.extend(self.mask.canonical());
        if let Some(binding) = self.binding.as_ref() {
            parts.extend(binding.canonical());
        } else {
            parts.push("fg.binding:empty".to_string());
        }
        if let Some(shadow) = self.shadow.as_ref() {
            parts.extend(shadow.canonical());
        }
        parts
    }
}

/// V4-20 · 本机标识：独立节点，保存受管素材引用与布局变换（层序由节点顺序给出）。
///
/// 预览与出片以受管素材的内容身份装配；`locator` 是本机定位（可重绑），不进成像身份。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BadgeContent {
    pub asset: crate::CompositionAssetRef,
}

impl BadgeContent {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        let asset = &self.asset;
        let nonempty = |s: &str, max: usize| !s.is_empty() && s.chars().count() <= max;
        if asset.width == 0
            || asset.height == 0
            || asset.width > MAX_CANVAS_SIDE
            || asset.height > MAX_CANVAS_SIDE
            || !nonempty(&asset.content_id, MAX_LABEL_CHARS)
            || asset.interpretation == 0
            || asset.operator_version == 0
            || asset.byte_sha256.chars().count() > MAX_LABEL_CHARS
            || asset.locator.chars().count() > 1024
            || asset.builtin.chars().count() > MAX_LABEL_CHARS
        {
            return Err(LayoutDocumentError::Badge);
        }
        Ok(())
    }

    /// 成像身份：只含受管素材的内容身份，不含本机定位与原字节摘要。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "badge".to_string(),
            format!("content:{}", self.asset.content_id.to_ascii_lowercase()),
            format!("size:{}x{}", self.asset.width, self.asset.height),
            format!("interp:{}", self.asset.interpretation),
            format!("op:{}", self.asset.operator_version),
            format!("builtin:{}", self.asset.builtin),
        ]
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
    /// 跨格前景（独立图层，采用源框的命名蒙版）。
    Foreground(ForegroundContent),
    /// 文字。
    Text(TextContent),
    /// 基础形状。
    Shape(ShapeContent),
    /// 题签。
    Caption(Caption),
    /// 本机标识（受管素材）。
    Badge(BadgeContent),
}

impl LayoutNodeKind {
    #[must_use]
    pub fn is_frame(&self) -> bool {
        matches!(self, Self::Frame { .. })
    }

    #[must_use]
    pub fn is_foreground(&self) -> bool {
        matches!(self, Self::Foreground(_))
    }

    #[must_use]
    pub fn is_badge(&self) -> bool {
        matches!(self, Self::Badge(_))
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
            LayoutNodeKind::Group | LayoutNodeKind::Foreground(_) => {
                // 前景来源框引用在整树遍历后统一核对（前景可能位于源框之前）。
            }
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
            LayoutNodeKind::Badge(badge) => {
                badge.validate()?;
                if !self.children.is_empty() {
                    return Err(LayoutDocumentError::ChildKind);
                }
            }
        }
        for child in &self.children {
            // 题签、标识与帧都不能再含子节点（帧可含布局蒙版但不作为子节点）。
            if matches!(
                self.kind,
                LayoutNodeKind::Caption(_) | LayoutNodeKind::Badge(_)
            ) {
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
            LayoutNodeKind::Foreground(fg) => {
                out.push("kind:foreground".to_string());
                out.extend(fg.canonical());
            }
            LayoutNodeKind::Text(text) => out.extend(text.canonical()),
            LayoutNodeKind::Shape(shape) => out.extend(shape.canonical()),
            LayoutNodeKind::Caption(caption) => out.extend(caption.canonical()),
            LayoutNodeKind::Badge(badge) => out.extend(badge.canonical()),
        }
        for child in &self.children {
            child.canonical_parts(out);
        }
    }
}

/// 待放照片栏的一条：从实际选中范围或命名组图成员序列捕获，按确认顺序显示。
///
/// `item_id` 是独立稳定项 ID：同一原片的两个修法各占一项，换片后仍按该 ID 找回。
/// `source_photo_id` 记录带入时的确切工作区条目身份，`source_revision` 冻结所选修订；
/// 二者用于放置前核验。`verified` 为假表示只有摘要、原修订不可解析，放置前须确认。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingPhoto {
    pub content_id: String,
    pub variant_id: String,
    pub revision: u64,
    pub display_name: String,
    /// V3-24 稳定待放项 ID；v1 文档缺省为空，读取时按内容身份兜底。
    #[serde(default)]
    pub item_id: String,
    /// 带入时的来源工作区条目身份（核验用，缺省空表示旧档）。
    #[serde(default)]
    pub source_photo_id: String,
    /// 带入时冻结的确切修订；0 表示未记录（旧档按 `revision` 解释）。
    #[serde(default)]
    pub source_revision: u64,
    /// 是否已核验来源与确切修订；v1 文档缺省为真（旧档按已验处理）。
    #[serde(default = "default_true")]
    pub verified: bool,
    /// 未核验/失联原因（稳定码，不携带用户数值）。
    #[serde(default)]
    pub unavailable_reason: String,
}

fn default_true() -> bool {
    true
}

impl Default for PendingPhoto {
    fn default() -> Self {
        Self {
            content_id: String::new(),
            variant_id: String::new(),
            revision: 0,
            display_name: String::new(),
            item_id: String::new(),
            source_photo_id: String::new(),
            source_revision: 0,
            verified: true,
            unavailable_reason: String::new(),
        }
    }
}

impl PendingPhoto {
    /// 从工作区条目构造一条已核验的待放项。
    #[must_use]
    pub fn new(
        item_id: &str,
        content_id: &str,
        variant_id: &str,
        revision: u64,
        source_photo_id: &str,
        display_name: &str,
    ) -> Self {
        Self {
            content_id: content_id.to_string(),
            variant_id: variant_id.to_string(),
            revision,
            display_name: display_name.to_string(),
            item_id: item_id.to_string(),
            source_photo_id: source_photo_id.to_string(),
            source_revision: revision,
            verified: true,
            unavailable_reason: String::new(),
        }
    }

    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.content_id.is_empty()
            || self.content_id.chars().count() > MAX_LABEL_CHARS
            || self.variant_id.chars().count() > MAX_LABEL_CHARS
            || self.display_name.chars().count() > MAX_LABEL_CHARS
            || self.item_id.chars().count() > MAX_LABEL_CHARS
            || self.source_photo_id.chars().count() > MAX_LABEL_CHARS
            || self.unavailable_reason.chars().count() > MAX_LABEL_CHARS
        {
            return Err(LayoutDocumentError::Pending);
        }
        Ok(())
    }

    /// 稳定身份键：优先独立项 ID，旧档回退到内容身份 + 修订。
    #[must_use]
    pub fn identity_key(&self) -> String {
        if self.item_id.is_empty() {
            format!(
                "{}:{}:{}",
                self.content_id.to_ascii_lowercase(),
                self.variant_id,
                self.revision
            )
        } else {
            self.item_id.clone()
        }
    }
}

/// 单批切片出片项上限；在生成矩形、缩略图与队列行前据此校验行列乘积。
pub const MAX_SLICE_CELLS: usize = 256;
/// 切片行列单边上限。
pub const MAX_SLICE_AXIS: u32 = 64;
/// 外沿裁切框与分割线的归一化坐标基准（千分比）。
const SLICE_PERMILLE: u32 = 1000;

/// 切片外沿裁切框：相对画布的归一化千分比矩形，参与出片的部分。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceCrop {
    pub left_permille: u32,
    pub top_permille: u32,
    pub right_permille: u32,
    pub bottom_permille: u32,
}

impl Default for SliceCrop {
    fn default() -> Self {
        Self {
            left_permille: 0,
            top_permille: 0,
            right_permille: SLICE_PERMILLE,
            bottom_permille: SLICE_PERMILLE,
        }
    }
}

impl SliceCrop {
    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.left_permille >= self.right_permille
            || self.top_permille >= self.bottom_permille
            || self.right_permille > SLICE_PERMILLE
            || self.bottom_permille > SLICE_PERMILLE
        {
            return Err(LayoutDocumentError::Slice);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        format!(
            "crop:l:{}/t:{}/r:{}/b:{}",
            self.left_permille, self.top_permille, self.right_permille, self.bottom_permille
        )
    }
}

/// 规则切片的几何与出片顺序。相对画布保存归一化坐标，端点按目标像素整数解析。
///
/// 首版为贯穿裁切框的直线分割：`v_cuts` 长度 = `columns - 1`、`h_cuts` 长度 =
/// `rows - 1`；留隙数组与对应切线等长，正值从线两侧各去掉一半。`order` 是
/// `0..rows*columns` 的一个排列（位置索引 = row * columns + column），默认行优先。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceSettings {
    pub rows: u32,
    pub columns: u32,
    pub crop: SliceCrop,
    /// 竖直切线（列间），相对裁切框宽度的归一化千分比，严格递增。
    pub v_cuts_permille: Vec<u32>,
    /// 水平切线（行间），相对裁切框高度的归一化千分比，严格递增。
    pub h_cuts_permille: Vec<u32>,
    /// 每条竖直切线的留隙（设计像素）。
    pub v_gutters: Vec<u32>,
    /// 每条水平切线的留隙（设计像素）。
    pub h_gutters: Vec<u32>,
    /// 出片顺序：位置索引排列。
    pub order: Vec<u32>,
}

impl Default for SliceSettings {
    fn default() -> Self {
        Self::grid(3, 3)
    }
}

impl SliceSettings {
    /// 在整幅裁切框内构造等分网格，默认行优先顺序、零留隙。
    #[must_use]
    pub fn grid(rows: u32, columns: u32) -> Self {
        let rows = rows.max(1);
        let columns = columns.max(1);
        let v_cuts = (1..columns).map(|i| i * SLICE_PERMILLE / columns).collect();
        let h_cuts = (1..rows).map(|i| i * SLICE_PERMILLE / rows).collect();
        let order = (0..rows * columns).collect();
        Self {
            rows,
            columns,
            crop: SliceCrop::default(),
            v_cuts_permille: v_cuts,
            h_cuts_permille: h_cuts,
            v_gutters: vec![0; columns.saturating_sub(1) as usize],
            h_gutters: vec![0; rows.saturating_sub(1) as usize],
            order,
        }
    }

    /// 行列乘积（带溢出检查）。
    #[must_use]
    pub fn cell_count(&self) -> Option<usize> {
        (self.rows as usize).checked_mul(self.columns as usize)
    }

    pub(crate) fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.rows == 0
            || self.columns == 0
            || self.rows > MAX_SLICE_AXIS
            || self.columns > MAX_SLICE_AXIS
            || self.cell_count().is_none_or(|n| n > MAX_SLICE_CELLS)
        {
            return Err(LayoutDocumentError::Slice);
        }
        self.crop.validate()?;
        let v_count = self.columns.saturating_sub(1) as usize;
        let h_count = self.rows.saturating_sub(1) as usize;
        if self.v_cuts_permille.len() != v_count
            || self.h_cuts_permille.len() != h_count
            || self.v_gutters.len() != v_count
            || self.h_gutters.len() != h_count
        {
            return Err(LayoutDocumentError::Slice);
        }
        let strictly_inside = |cuts: &[u32]| {
            let mut prev = 0;
            cuts.iter().all(|&c| {
                let ok = c > prev && c < SLICE_PERMILLE;
                prev = c;
                ok
            })
        };
        if !strictly_inside(&self.v_cuts_permille)
            || !strictly_inside(&self.h_cuts_permille)
            || self.v_gutters.iter().any(|&g| g > MAX_CANVAS_SIDE / 2)
            || self.h_gutters.iter().any(|&g| g > MAX_CANVAS_SIDE / 2)
        {
            return Err(LayoutDocumentError::Slice);
        }
        // 顺序必须是 0..rows*columns 的一个排列。
        let cells = self.cell_count().ok_or(LayoutDocumentError::Slice)?;
        if self.order.len() != cells {
            return Err(LayoutDocumentError::Slice);
        }
        let mut seen = vec![false; cells];
        for &idx in &self.order {
            let i = idx as usize;
            if i >= cells || seen[i] {
                return Err(LayoutDocumentError::Slice);
            }
            seen[i] = true;
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let parts = vec![
            format!("slice:r:{}/c:{}", self.rows, self.columns),
            self.crop.canonical(),
            format!(
                "slice.vcuts:{}",
                self.v_cuts_permille
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            format!(
                "slice.hcuts:{}",
                self.h_cuts_permille
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            format!(
                "slice.vgut:{}",
                self.v_gutters
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            format!(
                "slice.hgut:{}",
                self.h_gutters
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            format!(
                "slice.order:{}",
                self.order
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        ];
        parts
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
    /// 切片出片设置。V3-23 的 v1 文档没有该字段，读取时缺省为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slices: Option<SliceSettings>,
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
            slices: None,
        }
    }

    /// 严格校验整份文档。成功即所有引用齐全、版本已知、几何合法。
    ///
    /// # Errors
    /// 版本未知、节点非法、引用悬空或几何越界时返回稳定诊断码。
    pub fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.schema != LAYOUT_DOCUMENT_SCHEMA_VERSION && self.schema != LAYOUT_DOCUMENT_SCHEMA_V1
        {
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
        validate_foreground_sources(&self.root, &frame_ids)?;
        self.background.validate(&frame_ids)?;
        if let Some(slices) = self.slices.as_ref() {
            slices.validate()?;
        }
        Ok(())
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
        if let Some(slices) = self.slices.as_ref() {
            parts.extend(slices.canonical());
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

/// 递归核对树内所有前景的来源框存在、绑定/蒙版/投影合法。
fn validate_foreground_sources(
    node: &LayoutNode,
    frame_ids: &[u64],
) -> Result<(), LayoutDocumentError> {
    if let LayoutNodeKind::Foreground(fg) = &node.kind {
        fg.validate(frame_ids)?;
    }
    for child in &node.children {
        validate_foreground_sources(child, frame_ids)?;
    }
    Ok(())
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
                style: CaptionStyle::default(),
                missing: CaptionMissingPolicy::default(),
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
    fn old_caption_document_defaults_style_and_missing_policy() {
        // V4-20 之前的题签 JSON 只有来源框与字段：读取时补普通文字默认样式与省略策略。
        let json =
            r#"{"source_frame_id":2,"fields":[{"kind":"Camera","format":"","value":"Auto"}]}"#;
        let caption: Caption = serde_json::from_str(json).unwrap();
        assert_eq!(caption.style, CaptionStyle::default());
        assert_eq!(caption.missing, CaptionMissingPolicy::default());
        let defaults = TextContent::default();
        assert_eq!(caption.style.font_family, defaults.font_family);
        assert_eq!(caption.style.font_size, defaults.font_size);
        assert_eq!(caption.style.font_weight, defaults.font_weight);
        assert_eq!(caption.style.align, defaults.align);
        assert_eq!(caption.style.wrap, defaults.wrap);
        assert_eq!(caption.style.color, defaults.color);
        assert!(caption.missing.placeholder().is_none());
    }

    #[test]
    fn caption_style_and_missing_policy_roundtrip_and_validate() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(frame(2, Some(binding("abc"))));
        doc.root.children.push(LayoutNode {
            node_id: 3,
            name: "题签".to_string(),
            kind: LayoutNodeKind::Caption(Caption {
                source_frame_id: 2,
                fields: Caption::default_fields(),
                style: CaptionStyle {
                    font_family: "PingFang SC".to_string(),
                    font_weight: 600,
                    font_size: 32,
                    letter_spacing_permille: 20,
                    line_height_permille: 1400,
                    color: LinearRgb {
                        r: 0.2,
                        g: 0.2,
                        b: 0.2,
                    },
                    align: TextAlign::Center,
                    wrap: false,
                },
                missing: CaptionMissingPolicy::Placeholder("—".to_string()),
            }),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        assert!(doc.validate().is_ok(), "{:?}", doc.validate());
        let json = serde_json::to_string(&doc).unwrap();
        let back: LayoutDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(back, doc, "样式与缺失策略随文档保存并读回");
        assert_eq!(back.identity(), doc.identity(), "风格与缺失策略进成像身份");
        // 样式另写一份：身份必须不同。
        let mut other = doc.clone();
        if let LayoutNodeKind::Caption(caption) = &mut other.root.children[1].kind {
            caption.style.font_size = 33;
        }
        assert_ne!(other.identity(), doc.identity());
        // 缺失策略另写一份：身份必须不同。
        let mut third = doc.clone();
        if let LayoutNodeKind::Caption(caption) = &mut third.root.children[1].kind {
            caption.missing = CaptionMissingPolicy::Omit;
        }
        assert_ne!(third.identity(), doc.identity());
        // 非法样式与超长占位文字被拒。
        let mut bad_style = doc.clone();
        if let LayoutNodeKind::Caption(caption) = &mut bad_style.root.children[1].kind {
            caption.style.font_size = 0;
        }
        assert_eq!(bad_style.validate(), Err(LayoutDocumentError::Caption));
        let mut long_placeholder = doc.clone();
        if let LayoutNodeKind::Caption(caption) = &mut long_placeholder.root.children[1].kind {
            caption.missing = CaptionMissingPolicy::Placeholder("x".repeat(MAX_TEXT_CHARS + 1));
        }
        assert_eq!(
            long_placeholder.validate(),
            Err(LayoutDocumentError::Caption)
        );
        // 样式套到文字行：段落参数原样保留。
        let text = match &doc.root.children[1].kind {
            LayoutNodeKind::Caption(caption) => caption
                .style
                .text_content(vec!["a".to_string(), "b".to_string()]),
            _ => panic!("应为题签"),
        };
        assert_eq!(text.lines, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(text.font_weight, 600);
        assert_eq!(text.align, TextAlign::Center);
        assert!(!text.wrap);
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
    fn v1_schema_document_is_accepted() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.schema = LAYOUT_DOCUMENT_SCHEMA_V1;
        assert!(doc.validate().is_ok(), "{:?}", doc.validate());
    }

    #[test]
    fn default_grid_slices_are_valid() {
        let mut doc = LayoutDocument::blank(1920, 1080);
        doc.slices = Some(SliceSettings::grid(3, 3));
        assert!(doc.validate().is_ok(), "{:?}", doc.validate());
        let s = doc.slices.as_ref().unwrap();
        assert_eq!(s.cell_count(), Some(9));
        assert_eq!(s.v_cuts_permille, vec![333, 666]);
        assert_eq!(s.order, (0..9).collect::<Vec<_>>());
    }

    #[test]
    fn slice_settings_are_part_of_identity() {
        let mut doc = LayoutDocument::blank(100, 100);
        let before = doc.identity();
        doc.slices = Some(SliceSettings::grid(2, 2));
        assert_ne!(before, doc.identity(), "切片设置进成像身份");
    }

    #[test]
    fn slice_rejects_zero_axis_and_bad_product() {
        let mut doc = LayoutDocument::blank(100, 100);
        // grid() 会把 0 夹到 1，这里直接构造零行以覆盖非法输入。
        let mut zero = SliceSettings::grid(1, 1);
        zero.rows = 0;
        doc.slices = Some(zero);
        assert_eq!(doc.validate(), Err(LayoutDocumentError::Slice));
        // 超出单批项上限的行列乘积被拒（64×64 = 4096 > 256）。
        doc.slices = Some(SliceSettings::grid(64, 64));
        assert_eq!(doc.validate(), Err(LayoutDocumentError::Slice));
    }

    #[test]
    fn slice_rejects_bad_order_and_cuts() {
        let mut doc = LayoutDocument::blank(100, 100);
        let mut s = SliceSettings::grid(2, 2);
        s.order = vec![0, 0, 2, 3]; // 重复索引
        doc.slices = Some(s);
        assert_eq!(doc.validate(), Err(LayoutDocumentError::Slice));
        let mut s2 = SliceSettings::grid(2, 2);
        s2.v_cuts_permille = vec![0]; // 不在 (0, 1000)
        doc.slices = Some(s2);
        assert_eq!(doc.validate(), Err(LayoutDocumentError::Slice));
    }

    #[test]
    fn slice_roundtrip_serde_and_v1_missing_field() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.slices = Some(SliceSettings::grid(2, 3));
        let json = serde_json::to_string(&doc).unwrap();
        let back: LayoutDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(back, doc);
        // v1 文档缺少 slices 字段，读取时缺省为 None；schema 也回到 v1。
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value.as_object_mut().unwrap().remove("slices");
        value["schema"] = serde_json::json!(LAYOUT_DOCUMENT_SCHEMA_V1);
        let legacy: LayoutDocument = serde_json::from_value(value).unwrap();
        assert!(legacy.slices.is_none());
        assert!(legacy.validate().is_ok());
    }

    #[test]
    fn extend_background_needs_frame() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.background = CanvasBackground::Extend {
            frame_id: 2,
            fit: FrameFit::Fill,
            soften_permille: 10,
            empty_color: None,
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

    fn foreground_node(source_frame: u64, with_binding: bool) -> LayoutNode {
        LayoutNode {
            node_id: 10,
            name: "跨格主体".to_string(),
            kind: LayoutNodeKind::Foreground(ForegroundContent {
                source_frame_id: source_frame,
                binding: with_binding.then(|| binding("src")),
                mask: LayoutMaskRef {
                    object_id: "obj-1".to_string(),
                    content_id: "mask-hash".to_string(),
                    enabled: true,
                    inset: 0,
                    feather: 4,
                },
                framing: FrameFraming::default(),
                inner_pad_permille: 20,
                shadow: None,
            }),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        }
    }

    #[test]
    fn foreground_requires_existing_source_frame() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(foreground_node(99, true));
        assert_eq!(doc.validate(), Err(LayoutDocumentError::PhotoBinding));
        doc.root.children.push(frame(99, Some(binding("src"))));
        // 前景位于源框之前也应通过整树后核对。
        assert!(doc.validate().is_ok(), "{:?}", doc.validate());
    }

    #[test]
    fn foreground_is_part_of_identity() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(frame(2, Some(binding("src"))));
        let before = doc.identity();
        doc.root.children.push(foreground_node(2, true));
        assert_ne!(before, doc.identity(), "前景进成像身份");
    }

    #[test]
    fn foreground_roundtrip_serde() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(frame(2, Some(binding("src"))));
        doc.root.children.push(foreground_node(2, true));
        let json = serde_json::to_string(&doc).unwrap();
        let back: LayoutDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(back, doc);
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

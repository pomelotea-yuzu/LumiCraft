//! C19 · 有版本的合成栈、规范素材引用与 O 网格合成数学。
//!
//! 设计边界（见 C19 D1/D2/D3/D5）：
//! - 栈自底向顶，最多 [`MAX_COMPOSITION_LAYERS`] 层，恰一层当前照片，至多一层标记
//!   「背景」；纯色铺满 O，图片层按等比变换取样。层身份、顺序、显隐、透明度与变换
//!   进配方身份；本机定位与原字节摘要只作追溯，不进身份。
//! - 照片层可用已确认的 C18 主体覆盖裁切；覆盖只在源 S 样点上乘一次照片 alpha，
//!   再随形变／构图 taps 进 O（见 [`subject_cutout_alpha`] 与
//!   [`apply_subject_cutout_to_working`]）。合成的 premultiply / source-over 只在
//!   O 网格的目标取样阶段发生，不污染非预乘工作表示。
//! - Core 不读文件、不找路径、不调用供应者；只认已解码的规范 RGBA 内容与请求键。

// 合成取样在固定网格上做整数→浮点换算，坐标与安全域先核对；索引在切片范围内。
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap
)]

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::external::digest_bytes;
use crate::plan::{canonical_f32, digest};

/// C19 存档标签：仅标记文档含合成段；显影前缀仍按基础语义计算。
pub const COMPOSITION_ENGINE_VERSION: &str = "0.12.0";
/// C19 文档 schema 版本（含合成栈）。
pub const COMPOSITION_DOCUMENT_SCHEMA_VERSION: u32 = 11;
/// 合成栈结构版本；变化走新版本，不复用旧语义。
pub const COMPOSITION_STACK_VERSION: u32 = 1;
/// 合成算子解释版本；参与配方身份。
pub const COMPOSITION_OPERATOR_VERSION: u32 = 1;
/// 规范线性 RGBA 的输入解释版本（sRGB 8-bit → 线性 f32）；参与素材身份。
pub const COMPOSITION_INPUT_INTERPRETATION: u32 = 1;
/// 栈内最大层数（含照片层）。
pub const MAX_COMPOSITION_LAYERS: usize = 8;
/// 层中心千分比范围（相对 O 宽高）。
pub const CENTER_MIN_PER_MILLE: i32 = -2000;
pub const CENTER_MAX_PER_MILLE: i32 = 3000;
/// 等比缩放百分比范围（100% 为各层基准尺寸）。
pub const SCALE_MIN_PERCENT: u16 = 1;
pub const SCALE_MAX_PERCENT: u16 = 800;
/// 中心默认：O 的正中。
pub const CENTER_DEFAULT: i32 = 500;
/// 缩放默认：基准尺寸。
pub const SCALE_DEFAULT_PERCENT: u16 = 100;
/// 「照片卡片」模板标识（随应用固定数据，不是运行时解释器）。
pub const TEMPLATE_PHOTO_CARD: &str = "photo-card.v1";
/// 内置角标素材标识：内容由应用固定算法生成，不取外部材料。
pub const BUILTIN_BADGE_ID: &str = "builtin:photo-card-badge.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositionError {
    /// 层数越界（0 或超过上限）。
    LayerCount,
    /// 层 ID 重复或为 0。
    LayerId,
    /// 没有恰好一层当前照片。
    PhotoLayer,
    /// 背景标记超过一层。
    BackgroundCount,
    /// 透明度越出 [0,100]。
    Opacity,
    /// 中心或缩放越界。
    Transform,
    /// 纯色值非法（非有限或越出 [0,1]）。
    InvalidColor,
    /// 素材引用字段非法（尺寸为 0、摘要为空或版本为 0）。
    InvalidAsset,
    /// 栈版本不受支持。
    UnsupportedVersion,
    /// 模板名未知。
    UnknownTemplate,
}

impl fmt::Display for CompositionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = match self {
            Self::LayerCount => "composition.layer_count",
            Self::LayerId => "composition.layer_id",
            Self::PhotoLayer => "composition.photo_layer",
            Self::BackgroundCount => "composition.background_count",
            Self::Opacity => "composition.opacity",
            Self::Transform => "composition.transform",
            Self::InvalidColor => "composition.invalid_color",
            Self::InvalidAsset => "composition.invalid_asset",
            Self::UnsupportedVersion => "composition.unsupported_version",
            Self::UnknownTemplate => "composition.unknown_template",
        };
        write!(f, "{code}")
    }
}

impl std::error::Error for CompositionError {}

/// 一层的等比变换。中心是相对成片 O 宽高的整数千分比；缩放是百分比。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerTransform {
    pub center_x_permille: i32,
    pub center_y_permille: i32,
    pub scale_percent: u16,
}

impl Default for LayerTransform {
    fn default() -> Self {
        Self {
            center_x_permille: CENTER_DEFAULT,
            center_y_permille: CENTER_DEFAULT,
            scale_percent: SCALE_DEFAULT_PERCENT,
        }
    }
}

impl LayerTransform {
    fn validate(&self) -> Result<(), CompositionError> {
        let in_center = |v| (CENTER_MIN_PER_MILLE..=CENTER_MAX_PER_MILLE).contains(&v);
        if !in_center(self.center_x_permille)
            || !in_center(self.center_y_permille)
            || !(SCALE_MIN_PERCENT..=SCALE_MAX_PERCENT).contains(&self.scale_percent)
        {
            return Err(CompositionError::Transform);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("cx:{}", self.center_x_permille),
            format!("cy:{}", self.center_y_permille),
            format!("s:{}", self.scale_percent),
        ]
    }
}

/// 规范素材引用：只有身份字段进配方；`locator` 与 `byte_sha256` 仅追溯。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompositionAssetRef {
    /// 规范线性 RGBA 内容摘要（等价于解码样点的 `content_id`）。
    pub content_id: String,
    pub width: u32,
    pub height: u32,
    /// 解释版本：同一像素按不同解释参与成像必须换身份。
    pub interpretation: u32,
    /// 算子版本：解码／归一化语义变化时递增。
    pub operator_version: u32,
    /// 原字节 SHA-256；只作校验与追溯，不进身份。
    pub byte_sha256: String,
    /// 本机定位（设备路径）；不进身份，可随重绑改变。
    pub locator: String,
    /// 内置应用生成素材标识；非空时内容由应用算法派生，不读文件。
    pub builtin: String,
}

impl CompositionAssetRef {
    fn validate(&self) -> Result<(), CompositionError> {
        if self.width == 0
            || self.height == 0
            || self.content_id.is_empty()
            || self.interpretation == 0
            || self.operator_version == 0
        {
            return Err(CompositionError::InvalidAsset);
        }
        Ok(())
    }

    /// 进配方身份的规范串：不含 `locator` 与 `byte_sha256`。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "asset".to_string(),
            format!("w:{}", self.width),
            format!("h:{}", self.height),
            format!("content:{}", self.content_id),
            format!("interpretation:{}", self.interpretation),
            format!("operator:{}", self.operator_version),
            if self.builtin.is_empty() {
                "source:file".to_string()
            } else {
                format!("source:builtin:{}", self.builtin)
            },
        ]
    }
}

/// 一层的内容类型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LayerContent {
    /// 当前照片层；`subject_cutout` 表示是否消费已确认 C18 主体覆盖。
    Photo { subject_cutout: bool },
    /// 纯色填充，铺满 O。线性 RGB。
    Solid { color: [f32; 3] },
    /// 本机或内置图片素材。
    Image { asset: CompositionAssetRef },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompositionLayer {
    pub id: u32,
    pub content: LayerContent,
    pub visible: bool,
    /// 整数百分比 0–100。
    pub opacity: u8,
    /// 变换；纯色层不使用，但保留默认值以简化落档。
    pub transform: LayerTransform,
    /// 是否为「背景」层（至多一层）。
    pub background: bool,
}

impl CompositionLayer {
    fn validate(&self) -> Result<(), CompositionError> {
        if self.id == 0 {
            return Err(CompositionError::LayerId);
        }
        if self.opacity > 100 {
            return Err(CompositionError::Opacity);
        }
        self.transform.validate()?;
        match &self.content {
            LayerContent::Photo { .. } => {}
            LayerContent::Solid { color } => {
                if color
                    .iter()
                    .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
                {
                    return Err(CompositionError::InvalidColor);
                }
            }
            LayerContent::Image { asset } => asset.validate()?,
        }
        Ok(())
    }

    /// 纯色层不接受位置或缩放。
    #[must_use]
    pub fn accepts_transform(&self) -> bool {
        !matches!(self.content, LayerContent::Solid { .. })
    }

    #[must_use]
    pub fn is_photo(&self) -> bool {
        matches!(self.content, LayerContent::Photo { .. })
    }

    #[must_use]
    pub fn subject_cutout(&self) -> bool {
        matches!(
            self.content,
            LayerContent::Photo {
                subject_cutout: true
            }
        )
    }

    /// 层签名：进配方与块身份，不含定位与字节摘要。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "layer".to_string(),
            format!("id:{}", self.id),
            format!("visible:{}", u8::from(self.visible)),
            format!("opacity:{}", self.opacity),
            format!("bg:{}", u8::from(self.background)),
        ];
        match &self.content {
            LayerContent::Photo { subject_cutout } => {
                parts.push("photo".to_string());
                parts.push(format!("cutout:{}", u8::from(*subject_cutout)));
                parts.extend(self.transform.canonical());
            }
            LayerContent::Solid { color } => {
                parts.push("solid".to_string());
                for channel in color {
                    parts.push(format!("{:08x}", canonical_f32(*channel)));
                }
            }
            LayerContent::Image { asset } => {
                parts.push("image".to_string());
                parts.extend(asset.canonical());
                parts.extend(self.transform.canonical());
            }
        }
        parts
    }

    /// 层变换的局部签名，供块键按实际贡献失效；与完整层签名的区别是不含素材内容。
    #[must_use]
    pub fn transform_signature(&self) -> String {
        if !self.accepts_transform() {
            return "none".to_string();
        }
        format!(
            "{}:{}:{:08x}",
            self.id, self.transform.center_x_permille, self.transform.center_y_permille
        ) + &format!(":{:08x}", self.transform.scale_percent)
    }
}

/// 一份可编辑、可恢复的合成栈（保存在方案里，不烘焙成像素）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompositionStack {
    pub version: u32,
    /// 整体停用保留栈；旁路回现有成像链，可撤销。
    pub enabled: bool,
    /// 模板来源（仅记录，重开不重新套用）。
    pub template: String,
    /// 自底向顶。
    pub layers: Vec<CompositionLayer>,
}

impl CompositionStack {
    #[must_use]
    pub fn new() -> Self {
        Self {
            version: COMPOSITION_STACK_VERSION,
            enabled: true,
            template: String::new(),
            layers: Vec::new(),
        }
    }

    /// 规范校验：版本、层 ID、层类型组合、槽约束与值域。
    ///
    /// # Errors
    ///
    /// 见 [`CompositionError`]；空栈视为合法（表示"未启用合成"）。
    pub fn validate(&self) -> Result<(), CompositionError> {
        if self.version != COMPOSITION_STACK_VERSION {
            return Err(CompositionError::UnsupportedVersion);
        }
        if self.layers.is_empty() {
            return Ok(());
        }
        if self.layers.len() > MAX_COMPOSITION_LAYERS {
            return Err(CompositionError::LayerCount);
        }
        let mut ids = std::collections::HashSet::new();
        let mut photos = 0usize;
        let mut backgrounds = 0usize;
        for layer in &self.layers {
            layer.validate()?;
            if !ids.insert(layer.id) {
                return Err(CompositionError::LayerId);
            }
            if layer.is_photo() {
                photos += 1;
            }
            if layer.background {
                backgrounds += 1;
            }
        }
        if photos != 1 {
            return Err(CompositionError::PhotoLayer);
        }
        if backgrounds > 1 {
            return Err(CompositionError::BackgroundCount);
        }
        Ok(())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    #[must_use]
    pub fn photo_layer(&self) -> Option<&CompositionLayer> {
        self.layers.iter().find(|layer| layer.is_photo())
    }

    #[must_use]
    pub fn subject_cutout(&self) -> bool {
        self.enabled
            && !self.is_empty()
            && self
                .photo_layer()
                .is_some_and(CompositionLayer::subject_cutout)
    }

    /// 进配方身份的规范串。停用或空栈不追加任何合成身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if !self.enabled || self.is_empty() {
            return Vec::new();
        }
        let mut parts = vec![
            "composition".to_string(),
            format!("v:{}", self.version),
            format!("operator:{}", COMPOSITION_OPERATOR_VERSION),
            format!("template:{}", self.template),
        ];
        for layer in &self.layers {
            parts.extend(layer.canonical());
        }
        parts
    }

    /// 不含本机定位与字节摘要的内容身份，供素材层重绑核对。
    #[must_use]
    pub fn content_identity(&self) -> String {
        digest(&self.canonical())
    }
}

impl Default for CompositionStack {
    fn default() -> Self {
        Self::new()
    }
}

/// 「照片卡片」模板展开：底层纯色、居中缩到 80% 的照片、右下角自制双彩图形。
///
/// 纯数据展开，不含运行时解释器；`subject_cutout` 由用户在应用时明确选定。
///
/// # Errors
///
/// 模板名未知时返回 [`CompositionError::UnknownTemplate`]。
pub fn expand_template(
    template: &str,
    subject_cutout: bool,
) -> Result<CompositionStack, CompositionError> {
    if template != TEMPLATE_PHOTO_CARD {
        return Err(CompositionError::UnknownTemplate);
    }
    let badge = |id: u32, content_id: &str, loc: &str| CompositionLayer {
        id,
        content: LayerContent::Image {
            asset: CompositionAssetRef {
                content_id: content_id.to_string(),
                width: 128,
                height: 128,
                interpretation: COMPOSITION_INPUT_INTERPRETATION,
                operator_version: COMPOSITION_OPERATOR_VERSION,
                byte_sha256: String::new(),
                locator: loc.to_string(),
                builtin: if loc.is_empty() {
                    BUILTIN_BADGE_ID.to_string()
                } else {
                    String::new()
                },
            },
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform {
            center_x_permille: 860,
            center_y_permille: 860,
            scale_percent: 18,
        },
        background: false,
    };
    let stack = CompositionStack {
        version: COMPOSITION_STACK_VERSION,
        enabled: true,
        template: template.to_string(),
        layers: vec![
            CompositionLayer {
                id: 1,
                content: LayerContent::Solid {
                    color: [0.12, 0.14, 0.18],
                },
                visible: true,
                opacity: 100,
                transform: LayerTransform::default(),
                background: true,
            },
            CompositionLayer {
                id: 2,
                content: LayerContent::Photo { subject_cutout },
                visible: true,
                opacity: 100,
                transform: LayerTransform {
                    center_x_permille: CENTER_DEFAULT,
                    center_y_permille: CENTER_DEFAULT,
                    scale_percent: 80,
                },
                background: false,
            },
            // 自制双彩角标：内置内容，不取外部材料，可被本机图替换。
            // content_id 与装配层 canonical 摘要同源，保证模板应用后能装配出片。
            badge(3, &builtin_badge_content_id(), ""),
        ],
    };
    stack.validate()?;
    Ok(stack)
}

/// 生成内置角标的规范线性 RGBA（128×128，双彩斜分）。内容由版本固定，不取外部素材。
#[must_use]
pub fn builtin_badge_rgba() -> Arc<[f32]> {
    const EDGE: usize = 128;
    let mut samples = Vec::with_capacity(EDGE * EDGE * 4);
    for y in 0..EDGE {
        for x in 0..EDGE {
            let upper = x + y < EDGE;
            let (r, g, b) = if upper {
                (0.95f32, 0.42, 0.18)
            } else {
                (0.10f32, 0.32, 0.78)
            };
            let inside = x > 4 && x + 5 < EDGE && y > 4 && y + 5 < EDGE;
            samples.extend_from_slice(&[r, g, b, if inside { 1.0 } else { 0.0 }]);
        }
    }
    Arc::from(samples.into_boxed_slice())
}

/// 内置角标的规范内容 ID（与 [`builtin_badge_rgba`] 的固定像素同源）。
///
/// FIX08：与装配层 `canonical_rgba_bytes` 用同一字节布局（类型前缀 + 样点数 + f32 位），
/// 使模板引用、装配核对与按层诊断三处口径一致；旧实现的独立摘要布局与装配层冲突，
/// 导致内置角标装配恒被判内容不符。角标不进用户存档语义，身份变更无需迁移。
#[must_use]
pub fn builtin_badge_content_id() -> String {
    let samples = builtin_badge_rgba();
    let mut bytes = Vec::with_capacity(30 + samples.len() * 4);
    bytes.extend_from_slice(b"lumicraft.composition.rgba.v1");
    bytes.extend_from_slice(
        &u32::try_from(samples.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    for value in samples.iter() {
        bytes.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    digest_bytes(&bytes)
}

/// 一层已核对的素材像素（规范线性 RGBA，非预乘），按层 ID 装配进绑定。
#[derive(Debug, Clone, PartialEq)]
pub struct CompositionAsset {
    pub layer_id: u32,
    pub width: u32,
    pub height: u32,
    pub samples: Arc<[f32]>,
    /// 规范内容摘要，进配方身份；与栈内引用须一致。
    pub content_id: String,
}

/// 一份已核对的合成绑定：确认栈 + 主体裁切消费者 + 逐级已解码素材。
///
/// 由服务在窄编译入口从确切快照装配；Core 不读文件、不猜定位。附件进成像／计划身份，
/// 不进显影键。主体消费者与素材都不自证：服务侧按源／显影键与内容摘要独立核对。
#[derive(Debug, Clone, PartialEq)]
pub struct CompositionBinding {
    pub stack: CompositionStack,
    /// 照片层主体裁切消费者（`stack.subject_cutout()` 为真时必须提供）。
    pub subject: Option<crate::SubjectCutout>,
    /// 已解码的非预乘线性 RGBA 素材，按层 ID 索引。
    pub assets: Vec<CompositionAsset>,
}

impl CompositionBinding {
    /// 核对绑定自洽：栈合法、素材尺寸与摘要字段齐全、主体依赖存在。
    ///
    /// # Errors
    ///
    /// 栈非法、素材形状错误或照片层声明主体裁切却缺消费者时返回错误。
    pub fn validate(&self) -> Result<(), CompositionError> {
        self.stack.validate()?;
        for asset in &self.assets {
            if !asset.validate_shape() {
                return Err(CompositionError::InvalidAsset);
            }
        }
        if self.stack.subject_cutout() && self.subject.is_none() {
            return Err(CompositionError::InvalidAsset);
        }
        Ok(())
    }

    /// 进配方身份的规范串：栈内容 + 主体裁切签名 + 素材内容 ID。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = self.stack.canonical();
        if parts.is_empty() {
            return parts;
        }
        if let Some(subject) = self.subject.as_ref() {
            parts.extend([
                "subject.cutout".to_string(),
                subject.signature().to_string(),
            ]);
        }
        for asset in &self.assets {
            parts.extend([
                format!("asset.layer:{}", asset.layer_id),
                asset.content_id.clone(),
            ]);
        }
        parts
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    /// 取某层的已解码素材。
    #[must_use]
    pub fn asset(&self, layer_id: u32) -> Option<&CompositionAsset> {
        self.assets.iter().find(|asset| asset.layer_id == layer_id)
    }
}

impl CompositionAsset {
    fn validate_shape(&self) -> bool {
        self.width > 0
            && self.height > 0
            && !self.content_id.is_empty()
            && self.samples.len() == self.width as usize * self.height as usize * 4
            && self.samples.iter().all(|value| value.is_finite())
    }
}

/// 主体裁切在源 S 样点上的 alpha 求值：只乘一次，返回裁切后的 alpha。
///
/// `coverage` 是已确认 C18 覆盖（含反选与有序笔迹求值）在 S 像素中心的结果，范围 [0,1]。
#[must_use]
pub fn subject_cutout_alpha(photo_alpha: f32, coverage: f32) -> f32 {
    (photo_alpha * coverage.clamp(0.0, 1.0)).clamp(0.0, 1.0)
}

/// 把主体裁切覆盖乘到一份非预乘线性工作图的 alpha 上（仅照片贡献）。
///
/// 覆盖按 S 像素中心 1:1 求值；RGB 保持不变，alpha 只乘一次。
///
/// # Errors
///
/// 覆盖长度与像素数不符时返回错误码文本。
pub fn apply_subject_cutout_to_working(
    working: &mut [f32],
    pixels: usize,
    coverage: &[f32],
) -> Result<(), &'static str> {
    if coverage.len() != pixels {
        return Err("composition.coverage_length");
    }
    for (index, weight) in coverage.iter().take(pixels).enumerate() {
        let alpha = &mut working[index * 4 + 3];
        *alpha = subject_cutout_alpha(*alpha, *weight);
    }
    Ok(())
}

/// O 网格上的有序线性 source-over（预乘域累加，输出非预乘）。
///
/// `dst` 与 `src` 都是非预乘线性 RGBA；`src` 先按 `opacity` 预乘，再按
/// `p = p上 + (1−A上)·p下`、`A = A上 + (1−A上)·A下` 累加。全透明输出 RGBA 归零。
pub fn source_over(dst: &mut [f32; 4], src: [f32; 4], opacity: f32) {
    let opacity = opacity.clamp(0.0, 1.0);
    let sa = src[3].clamp(0.0, 1.0) * opacity;
    if sa <= 0.0 {
        return;
    }
    let da = dst[3].clamp(0.0, 1.0);
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        *dst = [0.0; 4];
        return;
    }
    // 预乘源与被积目标；不在半透明样点上重复乘 alpha。
    for channel in 0..3 {
        let premul = src[channel].clamp(0.0, f32::MAX) * sa;
        dst[channel] = (premul + dst[channel] * da * (1.0 - sa)) / out_a;
    }
    dst[3] = out_a;
}

/// 按等比变换把 O 像素中心反投到一层素材的像素中心，双线性取样（预乘域）。
///
/// `center` 是千分比，`scale` 是百分比；100% 时素材按 `contain`（图片）基准铺入 O。
/// 域外返回全透明，不把内部块边当图边。
#[must_use]
#[allow(
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "反投一次给定全部坐标与变换；坐标先钳到素材范围"
)]
pub fn sample_layer_bilinear_premul(
    samples: &[f32],
    width: u32,
    height: u32,
    ox: f32,
    oy: f32,
    o_width: u32,
    o_height: u32,
    transform: &LayerTransform,
    contain: bool,
) -> [f32; 4] {
    if width == 0 || height == 0 || o_width == 0 || o_height == 0 {
        return [0.0; 4];
    }
    let map = LayerSampling::new(width, height, o_width, o_height, transform, contain);
    let (x, y) = (map.x(ox), map.y(oy));
    // Preserve the existing image-layer center support; placed photos below
    // instead use the contracted individual transparent out-of-domain taps.
    if x < 0.0 || y < 0.0 || x > (width - 1) as f32 || y > (height - 1) as f32 {
        return [0.0; 4];
    }
    bilinear_premul(width, height, x, y, |x, y| rgba_at(samples, width, x, y))
}

/// Inverse layer placement in full-grid coordinates. The same arithmetic is
/// used for querying a source-row footprint and sampling inside that footprint.
#[derive(Clone, Copy)]
struct LayerSampling {
    left: f32,
    top: f32,
    draw_width: f32,
    draw_height: f32,
    width: f32,
    height: f32,
}

impl LayerSampling {
    fn new(width: u32, height: u32, ow: u32, oh: u32, t: &LayerTransform, contain: bool) -> Self {
        let (w, h, ow, oh) = (width as f32, height as f32, ow as f32, oh as f32);
        let scale = f32::from(t.scale_percent) / 100.0;
        let base = if contain {
            (ow / w).min(oh / h)
        } else {
            (ow / w).max(oh / h)
        };
        let (dw, dh) = (w * base * scale, h * base * scale);
        Self {
            left: t.center_x_permille as f32 / 1000.0 * ow - dw * 0.5,
            top: t.center_y_permille as f32 / 1000.0 * oh - dh * 0.5,
            draw_width: dw,
            draw_height: dh,
            width: w,
            height: h,
        }
    }

    fn x(self, center: f32) -> f32 {
        (center - self.left) / self.draw_width * self.width - 0.5
    }

    fn y(self, center: f32) -> f32 {
        (center - self.top) / self.draw_height * self.height - 0.5
    }
}

fn rgba_at(samples: &[f32], width: u32, x: u32, y: u32) -> [f32; 4] {
    let i = (y as usize * width as usize + x as usize) * 4;
    [samples[i], samples[i + 1], samples[i + 2], samples[i + 3]]
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "坐标校验在取整前"
)]
fn bilinear_premul(
    width: u32,
    height: u32,
    lx: f32,
    ly: f32,
    read: impl Fn(u32, u32) -> [f32; 4],
) -> [f32; 4] {
    if lx <= -1.0 || ly <= -1.0 || lx >= width as f32 || ly >= height as f32 {
        return [0.0; 4];
    }
    let (x0, y0) = (lx.floor() as i64, ly.floor() as i64);
    let (x1, y1) = (x0 + 1, y0 + 1);
    let (tx, ty) = (lx - x0 as f32, ly - y0 as f32);
    let at = |x: i64, y: i64| {
        if x < 0 || y < 0 || x >= i64::from(width) || y >= i64::from(height) {
            [0.0; 4]
        } else {
            read(x as u32, y as u32)
        }
    };
    let taps = [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)];
    let interp = |c: usize| {
        // RGB is premultiplied once; alpha itself is interpolated, not squared.
        let value = |p: [f32; 4]| if c < 3 { p[c] * p[3] } else { p[3] };
        let top = value(taps[0]) * (1.0 - tx) + value(taps[1]) * tx;
        let bottom = value(taps[2]) * (1.0 - tx) + value(taps[3]) * tx;
        top * (1.0 - ty) + bottom * ty
    };
    let a = interp(3);
    if a > 0.0 {
        [interp(0) / a, interp(1) / a, interp(2) / a, a]
    } else {
        [0.0; 4]
    }
}

/// The extra immutable photo rows required by placement, in global, half-open O
/// coordinates. None means all destination row centers miss the photo.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "反投坐标钳到源范围后取整"
)]
pub(crate) fn photo_source_rows(
    w: u32,
    h: u32,
    y: u32,
    rows: u32,
    t: &LayerTransform,
) -> Option<std::ops::Range<u32>> {
    if w == 0 || h == 0 || rows == 0 {
        return None;
    }
    let map = LayerSampling::new(w, h, w, h, t, true);
    let first = map.y(y as f32 + 0.5);
    let last = map.y(y.saturating_add(rows - 1) as f32 + 0.5);
    if first >= h as f32 || last <= -1.0 {
        return None;
    }
    let start = first.max(0.0).floor() as u32;
    let end = if last < 0.0 {
        1
    } else {
        (last.min((h - 1) as f32).floor() as u32)
            .saturating_add(2)
            .min(h)
    };
    Some(start..end)
}

/// Active transformed photo, as distinct from identity/no-photo paths.
pub(crate) fn photo_placement(binding: &CompositionBinding) -> Option<&LayerTransform> {
    binding
        .stack
        .photo_layer()
        .filter(|layer| {
            layer.visible && layer.opacity > 0 && layer.transform != LayerTransform::default()
        })
        .map(|layer| &layer.transform)
}

/// Compose the full O grid; a placed photo samples the immutable original O
/// result (including any confirmed scatter) before adding other layers.
///
/// # Errors
/// Invalid bounds or missing bound inputs.
pub fn compose_stack_on_o_grid(
    frame: &mut [f32],
    o_width: u32,
    o_height: u32,
    binding: &CompositionBinding,
) -> Result<(), &'static str> {
    let source = photo_placement(binding).map(|_| frame.to_vec());
    compose_with_photo_rows(
        frame,
        o_width,
        o_height,
        0,
        binding,
        source.as_deref().map(|p| (p, 0)),
    )
}

/// Compose a band whose neutral photo samples already lie on its O rows.
/// The placed-photo producer instead calls `compose_with_photo_rows` with the
/// bounded inverse-mapped O rows; a partial band cannot fake those samples.
///
/// # Errors
/// Invalid bounds, missing binding, or an unavailable placed-photo footprint.
pub fn compose_stack_on_o_band(
    frame: &mut [f32],
    o_width: u32,
    o_height: u32,
    y_offset: u32,
    binding: &CompositionBinding,
) -> Result<(), &'static str> {
    if y_offset == 0 && frame.len() / 4 == o_width as usize * o_height as usize {
        return compose_stack_on_o_grid(frame, o_width, o_height, binding);
    }
    compose_with_photo_rows(frame, o_width, o_height, y_offset, binding, None)
}

pub(crate) fn compose_with_photo_rows(
    frame: &mut [f32],
    w: u32,
    h: u32,
    y_offset: u32,
    binding: &CompositionBinding,
    photo_rows: Option<(&[f32], u32)>,
) -> Result<(), &'static str> {
    if !binding.stack.enabled || binding.stack.is_empty() {
        return Ok(());
    }
    let stride = w as usize * 4;
    if h == 0 || stride == 0 || frame.is_empty() || !frame.len().is_multiple_of(stride) {
        return Err("composition.frame_length");
    }
    let rows = u32::try_from(frame.len() / stride).map_err(|_| "composition.frame_length")?;
    if y_offset.checked_add(rows).is_none_or(|end| end > h) {
        return Err("composition.frame_length");
    }
    binding.validate().map_err(|_| "composition.binding")?;
    let transformed = if let Some(t) = photo_placement(binding) {
        if let Some(required) = photo_source_rows(w, h, y_offset, rows, t) {
            let (pixels, base) = photo_rows.ok_or("composition.photo_footprint")?;
            let row_count =
                u32::try_from(pixels.len() / stride).map_err(|_| "composition.photo_footprint")?;
            if !pixels.len().is_multiple_of(stride)
                || base > required.start
                || base
                    .checked_add(row_count)
                    .is_none_or(|end| end < required.end || end > h)
            {
                return Err("composition.photo_footprint");
            }
            Some(Some((
                LayerSampling::new(w, h, w, h, t, true),
                pixels,
                base,
            )))
        } else {
            Some(None)
        }
    } else {
        None
    };
    for (row, band) in frame.chunks_exact_mut(stride).enumerate() {
        let oy = (y_offset as usize + row) as f32 + 0.5;
        for (col, out) in band.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let ox = col as f32 + 0.5;
            let mut acc = [0.0f32; 4];
            for layer in &binding.stack.layers {
                if !layer.visible || layer.opacity == 0 {
                    continue;
                }
                let src = match &layer.content {
                    LayerContent::Photo { .. } => match transformed {
                        None => [out[0], out[1], out[2], out[3]],
                        Some(None) => [0.0; 4],
                        Some(Some((map, pixels, base))) => {
                            bilinear_premul(w, h, map.x(ox), map.y(oy), |x, y| {
                                rgba_at(pixels, w, x, y - base)
                            })
                        }
                    },
                    LayerContent::Solid { color } => [color[0], color[1], color[2], 1.0],
                    LayerContent::Image { .. } => {
                        let asset = binding.asset(layer.id).ok_or("composition.asset_missing")?;
                        sample_layer_bilinear_premul(
                            &asset.samples,
                            asset.width,
                            asset.height,
                            ox,
                            oy,
                            w,
                            h,
                            &layer.transform,
                            !layer.background,
                        )
                    }
                };
                source_over(&mut acc, src, f32::from(layer.opacity) / 100.0);
            }
            out.copy_from_slice(&acc);
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(
    clippy::assert_is_empty,
    clippy::bool_assert_comparison,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "测试用直接断言与字节换算表达见证"
)]
mod tests {
    use super::*;

    fn photo() -> CompositionLayer {
        CompositionLayer {
            id: 1,
            content: LayerContent::Photo {
                subject_cutout: false,
            },
            visible: true,
            opacity: 100,
            transform: LayerTransform::default(),
            background: false,
        }
    }

    fn solid(bg: bool) -> CompositionLayer {
        CompositionLayer {
            id: 2,
            content: LayerContent::Solid {
                color: [0.2, 0.3, 0.4],
            },
            visible: true,
            opacity: 100,
            transform: LayerTransform::default(),
            background: bg,
        }
    }

    #[test]
    fn stack_validation() {
        let mut stack = CompositionStack::new();
        assert!(stack.validate().is_ok());
        // 只有纯色、没有照片层 → 非法。
        stack.layers.push(solid(true));
        assert_eq!(stack.validate(), Err(CompositionError::PhotoLayer));
        // 加一层照片 → 合法。
        stack.layers.push(photo());
        assert!(stack.validate().is_ok());
        assert!(stack.photo_layer().is_some());
        // 第二个背景 → 非法。
        let mut again = stack.clone();
        let mut second_bg = solid(true);
        second_bg.id = 7;
        again.layers.push(second_bg);
        assert_eq!(again.validate(), Err(CompositionError::BackgroundCount));
        // 第二个照片层 → 非法（层 ID 需不同以先过 ID 检查）。
        let mut two_photos = stack.clone();
        let mut p2 = photo();
        p2.id = 9;
        two_photos.layers.push(p2);
        assert_eq!(two_photos.validate(), Err(CompositionError::PhotoLayer));
        // 重复 ID → 非法。
        let mut dup = stack.clone();
        dup.layers.push(photo());
        assert_eq!(dup.validate(), Err(CompositionError::LayerId));
    }

    #[test]
    fn disabled_stack_has_no_identity() {
        let mut stack = CompositionStack::new();
        stack.layers.push(solid(true));
        stack.layers.push(photo());
        assert!(!stack.canonical().is_empty());
        stack.enabled = false;
        assert!(stack.canonical().is_empty());
    }

    #[test]
    fn template_expansion() {
        let stack = expand_template(TEMPLATE_PHOTO_CARD, true).unwrap();
        assert_eq!(stack.layers.len(), 3);
        assert!(stack.photo_layer().unwrap().subject_cutout());
        assert_eq!(stack.layers.iter().filter(|l| l.background).count(), 1);
        assert!(!stack.layers[0].accepts_transform());
        assert_eq!(stack.layers[1].transform.scale_percent, 80);
        assert_eq!(
            expand_template("unknown", false),
            Err(CompositionError::UnknownTemplate)
        );
    }

    #[test]
    fn subject_cutout_alpha_multiplies_once() {
        // A原片=0.5, 覆盖=0.5 -> A=0.25, RGBA8 alpha=64
        let alpha = subject_cutout_alpha(0.5, 0.5);
        assert!((alpha - 0.25).abs() < 1e-6);
        assert_eq!((alpha * 255.0).round() as u8, 64);
    }

    #[test]
    fn apply_cutout_preserves_rgb() {
        let mut working = vec![0.4f32, 0.5, 0.6, 1.0, 0.1, 0.2, 0.3, 0.8];
        apply_subject_cutout_to_working(&mut working, 2, &[0.5, 0.25]).unwrap();
        assert_eq!(&working[..3], &[0.4, 0.5, 0.6]);
        assert!((working[3] - 0.5).abs() < 1e-6);
        assert_eq!(&working[4..7], &[0.1, 0.2, 0.3]);
        assert!((working[7] - 0.2).abs() < 1e-6);
        assert!(apply_subject_cutout_to_working(&mut working, 2, &[1.0]).is_err());
    }

    #[test]
    fn source_over_no_alpha_squared() {
        // 内部 tap A=0.5，覆盖=0.5 已预先乘进 src alpha=0.25；在纯透明底上合成
        // 应得 alpha=0.25，而不是 0.25*0.25。
        let mut dst = [0.0f32; 4];
        source_over(&mut dst, [0.8, 0.6, 0.4, 0.25], 1.0);
        assert!((dst[3] - 0.25).abs() < 1e-6);
        assert!((dst[0] - 0.8).abs() < 1e-5);
    }

    #[test]
    fn source_over_stack_order() {
        let mut dst = [0.0f32; 4];
        // 底层不透明蓝
        source_over(&mut dst, [0.0, 0.0, 1.0, 1.0], 1.0);
        // 上层半透明红：结果应是红蓝各半
        source_over(&mut dst, [1.0, 0.0, 0.0, 0.5], 1.0);
        assert!((dst[3] - 1.0).abs() < 1e-6);
        assert!((dst[0] - 0.5).abs() < 1e-5);
        assert!((dst[2] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn source_over_opacity_and_transparent() {
        let mut dst = [0.9, 0.8, 0.7, 1.0];
        source_over(&mut dst, [1.0, 1.0, 1.0, 1.0], 0.0);
        assert_eq!(dst, [0.9, 0.8, 0.7, 1.0]);
        let mut empty = [0.0; 4];
        source_over(&mut empty, [0.5, 0.5, 0.5, 0.0], 1.0);
        assert_eq!(empty, [0.0; 4]);
    }

    #[test]
    fn bilinear_domain_and_center() {
        // 2x2 全不透明红，100% contain 到 4x4 O：中心 (2,2) 应在素材内取样到红。
        let samples = vec![
            1.0f32, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0,
        ];
        let t = LayerTransform::default();
        let px = sample_layer_bilinear_premul(&samples, 2, 2, 2.0, 2.0, 4, 4, &t, true);
        assert!((px[0] - 1.0).abs() < 1e-5);
        assert!(px[3] > 0.9);
        let outside = sample_layer_bilinear_premul(&samples, 2, 2, 0.0, 0.0, 4, 4, &t, true);
        assert_eq!(outside, [0.0; 4]);
    }

    #[test]
    fn compose_background_under_cutout_photo() {
        // 2x2 O：照片层 alpha=0.5（已裁切），底层纯色不透明；合成后 alpha=1，
        // 颜色为照片与背景按 alpha 混合，透明处不出现透明下藏色污染。
        let mut stack = CompositionStack::new();
        stack.layers.push(solid(true)); // 纯色背景
        stack.layers.push(photo());
        let binding = CompositionBinding {
            stack,
            subject: None,
            assets: Vec::new(),
        };
        let mut frame = vec![[0.8f32, 0.6, 0.4, 0.5]; 4]
            .into_iter()
            .flatten()
            .collect::<Vec<f32>>(); // 4 像素，每像素 alpha 0.5
        compose_stack_on_o_grid(&mut frame, 2, 2, &binding).unwrap();
        for pixel in frame.chunks(4) {
            assert!((pixel[3] - 1.0).abs() < 1e-6);
            // 0.5*photo + 0.5*background
            assert!((pixel[0] - (0.8 * 0.5 + 0.2 * 0.5)).abs() < 1e-5);
        }
    }

    #[test]
    fn compose_no_background_keeps_transparency() {
        // 不透明原片、主体裁切后 alpha=0.25、无底层：输出 alpha 必须是 0.25，
        // 正好 RGBA8 的 64，不能被不透明快路抹成 1.0。
        let mut stack = CompositionStack::new();
        stack.layers.push(photo());
        let binding = CompositionBinding {
            stack,
            subject: None,
            assets: Vec::new(),
        };
        let mut frame = vec![[0.9f32, 0.5, 0.2, 0.25]; 4]
            .into_iter()
            .flatten()
            .collect::<Vec<f32>>();
        compose_stack_on_o_grid(&mut frame, 2, 2, &binding).unwrap();
        for pixel in frame.chunks(4) {
            assert!((pixel[3] - 0.25).abs() < 1e-6, "alpha must stay 0.25");
            assert_eq!((pixel[3] * 255.0).round() as u8, 64);
        }
    }

    #[test]
    fn compose_hidden_layer_ignored() {
        let mut stack = CompositionStack::new();
        let mut bg = solid(true);
        bg.visible = false;
        stack.layers.push(bg);
        stack.layers.push(photo());
        let binding = CompositionBinding {
            stack,
            subject: None,
            assets: Vec::new(),
        };
        let mut frame = vec![[0.9f32, 0.5, 0.2, 0.5]; 4]
            .into_iter()
            .flatten()
            .collect::<Vec<f32>>();
        compose_stack_on_o_grid(&mut frame, 2, 2, &binding).unwrap();
        for pixel in frame.chunks(4) {
            assert!((pixel[3] - 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn asset_identity_excludes_locator() {
        let mut a = CompositionAssetRef {
            content_id: "abc".to_string(),
            width: 10,
            height: 10,
            interpretation: 1,
            operator_version: 1,
            byte_sha256: "dead".to_string(),
            locator: "/tmp/a.png".to_string(),
            builtin: String::new(),
        };
        let canonical = a.canonical();
        a.locator = "/other/b.png".to_string();
        a.byte_sha256 = "beef".to_string();
        assert_eq!(a.canonical(), canonical);
    }
}

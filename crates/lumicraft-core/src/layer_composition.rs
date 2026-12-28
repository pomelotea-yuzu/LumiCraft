//! V3-22 · 图层与背景合成：一份有明确归属的版本化图层树。
//!
//! 分工：本模块只定义「树是什么、怎样严格校验、怎样进身份、旧平铺栈怎样一次性转换」。
//! 不打开文件、不调用模型、不做像素求值（求值在能力块 3 接入）。
//!
//! 数据口径（设计 §2、§7）：
//! - 树自底向上存储，界面反向展示；根是「整幅作品」，组拥有有序子层，
//!   照片／纯色／组占叠放位置，调整和修复作为效果行缩进在作用对象下。
//! - 每个节点有稳定 ID；剪贴按 ID 指向同组紧邻底层，背景用稳定 ID 关联主体。
//! - 身份只看有效内容及顺序：改名、锁定、停用参数属于编辑记录，不进成像身份。
//! - 与旧 `CompositionStack` 互斥：两者不能同时为非空有效树。
//! - 旧主体裁切在源图阶段乘一次 alpha，转换时保留该标志，不能在图层阶段再乘一次。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    reason = "坐标/千分比/定点角度换算与逐节点校验集中在纯数据模块，拆开反而丢掉错误优先级"
)]

use serde::{Deserialize, Serialize};

use crate::plan::{canonical_f32, digest};

/// V3-22 文档 schema：带合法 `layer_composition` 段时写 v26（当前最高）。
pub const LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION: u32 = 26;
/// V3-22 存档引擎标签；树是下游步骤，成像身份仍按基础语义计算。
pub const LAYER_COMPOSITION_ENGINE_VERSION: &str = "0.28.0";
/// 段版本：未知版本在归一前先拒绝，不伪装成空段。
pub const LAYER_COMPOSITION_SEGMENT_VERSION: u32 = 1;
/// 树结构版本；结构语义变化时递增，不复用旧解释。
pub const LAYER_COMPOSITION_TREE_VERSION: u32 = 1;
/// 合成算子解释版本；混合/剪贴/投影语义变化时递增，进成像身份。
pub const LAYER_COMPOSITION_OPERATOR_VERSION: u32 = 1;

/// 根节点固定 ID；其余节点从此之上分配。
pub const ROOT_NODE_ID: u64 = 1;
/// 单棵树节点上限（含根、组、效果行）。
pub const MAX_LAYER_NODES: usize = 64;
/// 单个名称／对象引用的最大字符数，反序列化安全边界。
pub const MAX_LABEL_CHARS: usize = 128;

/// 三段式校验失败原因，只作稳定诊断码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerCompositionError {
    /// 段版本未知。
    UnsupportedSegmentVersion(u32),
    /// 树结构版本未知。
    UnsupportedTreeVersion(u32),
    /// 节点数超过上限或少于一根。
    NodeCount,
    /// 节点 ID 为 0 或在树内重复。
    NodeId,
    /// 根节点类型不是根，或缺根节点。
    RootKind,
    /// 名称／引用超长或为空（引用要求非空时）。
    Label,
    /// 透明度越出 0…100。
    Opacity,
    /// 中心／缩放／角度／距离越界，或变换非有限。
    Transform,
    /// 纯色或投影颜色含非有限分量或越出 [0,1]。
    InvalidColor,
    /// 调整参数含非有限值或越界。
    Adjustment,
    /// 子层类型不合法（根/组只能含内容层与效果行；效果行不能再含子节点）。
    ChildKind,
    /// 剪贴目标不是同组紧邻的内容底层。
    ClipTarget,
    /// 背景关联指向的主体不存在或类型不符。
    BackgroundTarget,
    /// 修复引用的来源照片不存在或不是照片节点。
    RepairTarget,
    /// 蒙版引用缺少对象或内容身份。
    MaskRef,
    /// 与旧平铺合成栈同时非空有效。
    LegacyConflict,
}

impl core::fmt::Display for LayerCompositionError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedSegmentVersion(v) => {
                write!(f, "layer_composition.segment_version ({v})")
            }
            Self::UnsupportedTreeVersion(v) => write!(f, "layer_composition.tree_version ({v})"),
            Self::NodeCount => f.write_str("layer_composition.node_count"),
            Self::NodeId => f.write_str("layer_composition.node_id"),
            Self::RootKind => f.write_str("layer_composition.root_kind"),
            Self::Label => f.write_str("layer_composition.label"),
            Self::Opacity => f.write_str("layer_composition.opacity"),
            Self::Transform => f.write_str("layer_composition.transform"),
            Self::InvalidColor => f.write_str("layer_composition.invalid_color"),
            Self::Adjustment => f.write_str("layer_composition.adjustment"),
            Self::ChildKind => f.write_str("layer_composition.child_kind"),
            Self::ClipTarget => f.write_str("layer_composition.clip_target"),
            Self::BackgroundTarget => f.write_str("layer_composition.background_target"),
            Self::RepairTarget => f.write_str("layer_composition.repair_target"),
            Self::MaskRef => f.write_str("layer_composition.mask_ref"),
            Self::LegacyConflict => f.write_str("layer_composition.legacy_conflict"),
        }
    }
}

impl std::error::Error for LayerCompositionError {}

/// 首版三种混合模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LayerBlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
}

/// 内容从自身中心出发的放置：先翻转、等比缩放，再按画面顺时针旋转、平移到父级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeTransform {
    /// 中心相对父画幅宽高的整数千分比。
    pub center_x_permille: i32,
    pub center_y_permille: i32,
    /// 等比缩放，相对原取景的适应或铺满比例，100% 为基准。
    pub scale_percent: u16,
    /// 顺时针角度，单位毫度（360000 为一圈）。
    pub angle_millideg: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    /// 蒙版是否随内容一起变换；解链时蒙版留在父级原位。
    pub mask_linked: bool,
}

impl Default for NodeTransform {
    fn default() -> Self {
        Self {
            center_x_permille: 500,
            center_y_permille: 500,
            scale_percent: 100,
            angle_millideg: 0,
            flip_h: false,
            flip_v: false,
            mask_linked: true,
        }
    }
}

impl NodeTransform {
    fn validate(&self) -> Result<(), LayerCompositionError> {
        let in_center = |v: i32| (-2000..=3000).contains(&v);
        if !in_center(self.center_x_permille)
            || !in_center(self.center_y_permille)
            || !(1..=800).contains(&self.scale_percent)
            || !(-360_000..=360_000).contains(&self.angle_millideg)
        {
            return Err(LayerCompositionError::Transform);
        }
        Ok(())
    }

    /// 进成像身份的规范串；`mask_linked` 只是放置关系，进身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("cx:{}", self.center_x_permille),
            format!("cy:{}", self.center_y_permille),
            format!("s:{}", self.scale_percent),
            format!("a:{}", self.angle_millideg),
            format!("fh:{}", u8::from(self.flip_h)),
            format!("fv:{}", u8::from(self.flip_v)),
            format!("ml:{}", u8::from(self.mask_linked)),
        ]
    }
}

/// 图层蒙版：复用档库覆盖对象本体，边缘处理与去边色作为编辑记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerMaskRef {
    /// 档库覆盖对象 ID；空表示尚未建立覆盖。
    pub object_id: String,
    /// 已核验的对象内容身份；重开与续跑逐项核对。
    pub content_id: String,
    pub enabled: bool,
    /// 内缩（正）/外扩（负）的局部像素数。
    pub inset: i16,
    /// 平滑半径（局部像素）。
    pub smooth: u16,
    /// 羽化半径（局部像素）。
    pub feather: u16,
    /// 是否开启去边色（半透明窄边向内色渐变）。
    pub defringe: bool,
    /// 解链时的独立蒙版变换；`None` 表示沿用内容变换。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached_transform: Option<Box<NodeTransform>>,
    /// 重链接后相对内容变换的足够精度残差；移动内容时带动蒙版且不跳位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_transform: Option<Box<NodeTransform>>,
}

impl LayerMaskRef {
    fn validate(&self) -> Result<(), LayerCompositionError> {
        if self.object_id.is_empty()
            || self.content_id.is_empty()
            || self.object_id.chars().count() > MAX_LABEL_CHARS
            || self.content_id.chars().count() > MAX_LABEL_CHARS
        {
            return Err(LayerCompositionError::MaskRef);
        }
        if !(-512..=512).contains(&self.inset) || self.smooth > 512 || self.feather > 512 {
            return Err(LayerCompositionError::Transform);
        }
        if let Some(transform) = self.detached_transform.as_deref() {
            transform.validate()?;
        }
        if let Some(transform) = self.relative_transform.as_deref() {
            transform.validate()?;
        }
        Ok(())
    }

    /// 进成像身份的规范串：只有启用且引用齐全的蒙版才改变成像。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if !self.enabled {
            return vec!["mask:off".to_string()];
        }
        let mut parts = vec![
            "mask:on".to_string(),
            format!("object:{}", self.object_id),
            format!("content:{}", self.content_id),
            format!("inset:{}", self.inset),
            format!("smooth:{}", self.smooth),
            format!("feather:{}", self.feather),
            format!("defringe:{}", u8::from(self.defringe)),
        ];
        if let Some(transform) = self.detached_transform.as_deref() {
            parts.push("detached".to_string());
            parts.extend(transform.canonical());
        }
        if let Some(transform) = self.relative_transform.as_deref() {
            parts.push("relative".to_string());
            parts.extend(transform.canonical());
        }
        parts
    }
}

/// 投影：默认关闭；用变换后含蒙版与不透明度的有效 alpha 生成轮廓。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowParams {
    pub enabled: bool,
    /// 偏移方向与距离（本级画幅宽高的千分比）。
    pub offset_x_permille: i32,
    pub offset_y_permille: i32,
    /// 柔化半径（本级画幅短边的千分比）。
    pub blur_permille: u16,
    /// 线性 RGB。
    pub color: [f32; 3],
    /// 浓度 0…100。
    pub density_percent: u8,
}

impl ShadowParams {
    fn validate(&self) -> Result<(), LayerCompositionError> {
        if self
            .color
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return Err(LayerCompositionError::InvalidColor);
        }
        if !(-1000..=1000).contains(&self.offset_x_permille)
            || !(-1000..=1000).contains(&self.offset_y_permille)
            || self.blur_permille > 1000
            || self.density_percent > 100
        {
            return Err(LayerCompositionError::Transform);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if !self.enabled || self.density_percent == 0 {
            return vec!["shadow:off".to_string()];
        }
        vec![
            "shadow:on".to_string(),
            format!("ox:{}", self.offset_x_permille),
            format!("oy:{}", self.offset_y_permille),
            format!("blur:{}", self.blur_permille),
            format!(
                "color:{}",
                self.color
                    .map(canonical_f32)
                    .map(|v| format!("{v:08x}"))
                    .join(",")
            ),
            format!("density:{}", self.density_percent),
        ]
    }
}

/// 单色外描边：默认关闭；宽度按本级画幅短边千分比。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StrokeParams {
    pub enabled: bool,
    /// 线性 RGB。
    pub color: [f32; 3],
    /// 外描边宽度（本级画幅短边千分比）。
    pub width_permille: u16,
    /// 不透明度 0…100。
    pub opacity_percent: u8,
}

impl Default for StrokeParams {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [0.0, 0.0, 0.0],
            width_permille: 12,
            opacity_percent: 100,
        }
    }
}

impl StrokeParams {
    fn validate(&self) -> Result<(), LayerCompositionError> {
        if self
            .color
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return Err(LayerCompositionError::InvalidColor);
        }
        if self.width_permille > 200 || self.opacity_percent > 100 {
            return Err(LayerCompositionError::Transform);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if !self.enabled || self.width_permille == 0 || self.opacity_percent == 0 {
            return vec!["stroke:off".to_string()];
        }
        vec![
            "stroke:on".to_string(),
            format!("width:{}", self.width_permille),
            format!("opacity:{}", self.opacity_percent),
            format!(
                "color:{}",
                self.color
                    .map(canonical_f32)
                    .map(|v| format!("{v:08x}"))
                    .join(",")
            ),
        ]
    }
}

/// 调整层六项光色 + 柔化半径；零值表示该项不调。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentParams {
    pub exposure_ev: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub temperature: f32,
    pub tint: f32,
    pub saturation: f32,
    /// 柔化半径，按对象完整画幅短边的千分比。
    pub soften_permille: u16,
    /// 匹配光色的来源标记；只作说明与换底联动，不参与成像身份。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub match_source: String,
}

impl AdjustmentParams {
    fn validate(&self) -> Result<(), LayerCompositionError> {
        let finite_unit = |v: f32| v.is_finite() && (-1.0..=1.0).contains(&v);
        if !self.exposure_ev.is_finite()
            || !(-4.0..=4.0).contains(&self.exposure_ev)
            || !finite_unit(self.highlights)
            || !finite_unit(self.shadows)
            || !finite_unit(self.temperature)
            || !finite_unit(self.tint)
            || !finite_unit(self.saturation)
            || self.soften_permille > 1000
            || self.match_source.chars().count() > MAX_LABEL_CHARS
            || self.match_source.chars().any(char::is_control)
        {
            return Err(LayerCompositionError::Adjustment);
        }
        Ok(())
    }

    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.exposure_ev == 0.0
            && self.highlights == 0.0
            && self.shadows == 0.0
            && self.temperature == 0.0
            && self.tint == 0.0
            && self.saturation == 0.0
            && self.soften_permille == 0
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("ev:{:08x}", canonical_f32(self.exposure_ev)),
            format!("hi:{:08x}", canonical_f32(self.highlights)),
            format!("sh:{:08x}", canonical_f32(self.shadows)),
            format!("temp:{:08x}", canonical_f32(self.temperature)),
            format!("tint:{:08x}", canonical_f32(self.tint)),
            format!("sat:{:08x}", canonical_f32(self.saturation)),
            format!("soft:{}", self.soften_permille),
        ]
    }
}

impl Default for AdjustmentParams {
    fn default() -> Self {
        Self {
            exposure_ev: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            soften_permille: 0,
            match_source: String::new(),
        }
    }
}

/// 修复层引用：笔迹本体在档库，树内只存来源照片与稳定 ID。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairRef {
    /// 本修复层服务于哪张照片节点。
    pub photo_id: u64,
    /// 修复对象稳定 ID（档库笔迹）。
    pub object_id: String,
    pub content_id: String,
    pub enabled: bool,
}

impl RepairRef {
    fn validate(&self, photo_ids: &[u64]) -> Result<(), LayerCompositionError> {
        if self.object_id.is_empty()
            || self.content_id.is_empty()
            || self.object_id.chars().count() > MAX_LABEL_CHARS
            || self.content_id.chars().count() > MAX_LABEL_CHARS
        {
            return Err(LayerCompositionError::MaskRef);
        }
        if !photo_ids.contains(&self.photo_id) {
            return Err(LayerCompositionError::RepairTarget);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if !self.enabled {
            return vec!["repair:off".to_string()];
        }
        vec![
            "repair:on".to_string(),
            format!("photo:{}", self.photo_id),
            format!("object:{}", self.object_id),
            format!("content:{}", self.content_id),
        ]
    }
}

/// 固定版本快照的来源身份：区分画面对象与具体照片、版本与确切修订。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionSnapshotSource {
    pub photo_id: String,
    pub version_id: String,
    pub revision_token: String,
}

/// 固定版本快照引用：选定文件、版本名、修订与高精度画面身份。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotRef {
    pub object_id: String,
    pub content_id: String,
    /// 来源修订号，快照按该修订取画面，后续来源改版不自动变化。
    pub revision: u64,
    /// 快照画面尺寸（裁后）。
    pub width: u32,
    pub height: u32,
    /// 来源照片、版本与确切修订身份；旧档无此字段时按原解释读取。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<VersionSnapshotSource>,
}

impl SnapshotRef {
    fn validate(&self) -> Result<(), LayerCompositionError> {
        if self.object_id.is_empty()
            || self.content_id.is_empty()
            || self.object_id.chars().count() > MAX_LABEL_CHARS
            || self.content_id.chars().count() > MAX_LABEL_CHARS
            || self.width == 0
            || self.height == 0
            || self.revision == 0
        {
            return Err(LayerCompositionError::MaskRef);
        }
        if let Some(source) = &self.source
            && (source.photo_id.is_empty() || source.version_id.is_empty())
        {
            return Err(LayerCompositionError::MaskRef);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "snapshot".to_string(),
            format!("object:{}", self.object_id),
            format!("content:{}", self.content_id),
            format!("revision:{}", self.revision),
            format!("w:{}", self.width),
            format!("h:{}", self.height),
        ];
        if let Some(source) = &self.source {
            parts.push(format!(
                "source:{}|{}|{}",
                source.photo_id, source.version_id, source.revision_token
            ));
        }
        parts
    }
}

/// 纯色：按输入空间解释转换到工作空间，铺满所在画幅。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SolidColor {
    pub color: [f32; 3],
    /// 输入解释版本；同一色值不同解释参与成像必须换身份。
    pub interpretation: u32,
}

/// 一张照片的来源。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PhotoSource {
    /// 当前照片；`instance` 为副本实例，共享上游，`subject_cutout` 保留旧主体裁切一次。
    CurrentPhoto {
        instance: bool,
        subject_cutout: bool,
    },
    /// 本机／受管素材，复用规范素材引用。
    ManagedImage { asset: crate::CompositionAssetRef },
    /// 已保存版本的固定快照。
    VersionSnapshot { snapshot: SnapshotRef },
}

/// 节点内容类型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LayerKind {
    /// 整幅作品根节点（唯一）。
    Root,
    /// 组：先在透明底合成子层，再作为对象与外部混合。
    Group,
    /// 照片层。
    Photo(PhotoSource),
    /// 纯色层。
    Solid(SolidColor),
    /// 调整层：作用对象由其在树中的位置（父节点）隐含。
    Adjustment(AdjustmentParams),
    /// 修复层：只属于一张照片。
    Repair(RepairRef),
}

impl LayerKind {
    #[must_use]
    pub fn is_effect(&self) -> bool {
        matches!(self, Self::Adjustment(_) | Self::Repair(_))
    }

    #[must_use]
    pub fn is_content(&self) -> bool {
        matches!(self, Self::Group | Self::Photo(_) | Self::Solid(_))
    }
}

/// 一个图层节点。子层自底向上；效果行缩进在作用对象下。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerNode {
    pub id: u64,
    pub name: String,
    pub kind: LayerKind,
    pub visible: bool,
    pub locked: bool,
    /// 整数百分比 0…100。
    pub opacity: u8,
    pub blend: LayerBlendMode,
    pub transform: NodeTransform,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<LayerMaskRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<ShadowParams>,
    /// 单色外描边，默认关闭；旧档无此字段按关闭读取。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<StrokeParams>,
    /// 剪贴底层 ID：必须指向同父下紧邻的内容层。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_to: Option<u64>,
    /// 指定背景关联的主体 ID：本层是主体的背景。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_for: Option<u64>,
    /// 子层；只有根与组可非空。
    #[serde(default)]
    pub children: Vec<LayerNode>,
}

impl LayerNode {
    fn root() -> Self {
        Self {
            id: ROOT_NODE_ID,
            name: "整幅作品".to_string(),
            kind: LayerKind::Root,
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        }
    }
}

/// 一份可编辑、可恢复的图层树。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerComposition {
    pub version: u32,
    /// 整体停用保留树；旁路回当前照片原有配方，可撤销。
    pub enabled: bool,
    /// 模板来源（仅记录，重开不重新套用）。
    pub template: String,
    pub root: LayerNode,
}

impl Default for LayerComposition {
    fn default() -> Self {
        Self::new()
    }
}

impl LayerComposition {
    #[must_use]
    pub fn new() -> Self {
        Self {
            version: LAYER_COMPOSITION_TREE_VERSION,
            enabled: true,
            template: String::new(),
            root: LayerNode::root(),
        }
    }

    /// 是否是一棵有效且有内容的树：空树（只有根）或未启用都不算。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled && !self.root.children.is_empty()
    }

    /// 严格校验：版本、节点唯一性、目标类型、剪贴／背景关系、可逆变换、
    /// 有限参数、引用完整与反序列化安全边界。
    ///
    /// # Errors
    ///
    /// 见 [`LayerCompositionError`]；空树（只有根）视为合法。
    pub fn validate(&self) -> Result<(), LayerCompositionError> {
        if self.version != LAYER_COMPOSITION_TREE_VERSION {
            return Err(LayerCompositionError::UnsupportedTreeVersion(self.version));
        }
        if self.root.kind != LayerKind::Root || self.root.id != ROOT_NODE_ID {
            return Err(LayerCompositionError::RootKind);
        }
        let mut ids = std::collections::HashSet::new();
        let mut count = 0usize;
        let mut photo_ids = Vec::new();
        Self::collect(&self.root, &mut ids, &mut count, &mut photo_ids)?;
        if count > MAX_LAYER_NODES {
            return Err(LayerCompositionError::NodeCount);
        }
        self.validate_node(&self.root, &photo_ids)?;
        Self::validate_siblings(&self.root)?;
        Ok(())
    }

    fn collect(
        node: &LayerNode,
        ids: &mut std::collections::HashSet<u64>,
        count: &mut usize,
        photo_ids: &mut Vec<u64>,
    ) -> Result<(), LayerCompositionError> {
        *count += 1;
        if node.id == 0 || !ids.insert(node.id) {
            return Err(LayerCompositionError::NodeId);
        }
        if node.kind.is_effect() && !node.children.is_empty() {
            return Err(LayerCompositionError::ChildKind);
        }
        if matches!(node.kind, LayerKind::Photo(_)) {
            photo_ids.push(node.id);
        }
        for child in &node.children {
            Self::collect(child, ids, count, photo_ids)?;
        }
        Ok(())
    }

    fn validate_node(
        &self,
        node: &LayerNode,
        photo_ids: &[u64],
    ) -> Result<(), LayerCompositionError> {
        if node.name.chars().count() > MAX_LABEL_CHARS {
            return Err(LayerCompositionError::Label);
        }
        if node.opacity > 100 {
            return Err(LayerCompositionError::Opacity);
        }
        node.transform.validate()?;
        if let Some(mask) = node.mask.as_ref() {
            mask.validate()?;
        }
        if let Some(shadow) = node.shadow.as_ref() {
            shadow.validate()?;
        }
        if let Some(stroke) = node.stroke.as_ref() {
            stroke.validate()?;
        }
        match &node.kind {
            LayerKind::Root | LayerKind::Group => {
                for child in &node.children {
                    self.validate_node(child, photo_ids)?;
                }
            }
            LayerKind::Photo(source) => match source {
                PhotoSource::CurrentPhoto { .. } => {}
                PhotoSource::ManagedImage { asset } => {
                    if asset.width == 0
                        || asset.height == 0
                        || asset.content_id.is_empty()
                        || asset.interpretation == 0
                        || asset.operator_version == 0
                    {
                        return Err(LayerCompositionError::MaskRef);
                    }
                }
                PhotoSource::VersionSnapshot { snapshot } => snapshot.validate()?,
            },
            LayerKind::Solid(color) => {
                if color
                    .color
                    .iter()
                    .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
                    || color.interpretation == 0
                {
                    return Err(LayerCompositionError::InvalidColor);
                }
            }
            LayerKind::Adjustment(params) => params.validate()?,
            LayerKind::Repair(repair) => repair.validate(photo_ids)?,
        }
        // 内容层的剪贴关系：目标必须是同父下紧邻的前一个内容层。由父在下面统一校验，
        // 这里只校验背景关联目标的合法性。
        if let Some(subject) = node.background_for
            && (subject == node.id || !self.has_node(subject))
        {
            return Err(LayerCompositionError::BackgroundTarget);
        }
        Ok(())
    }

    fn has_node(&self, id: u64) -> bool {
        fn walk(node: &LayerNode, id: u64) -> bool {
            node.id == id || node.children.iter().any(|child| walk(child, id))
        }
        walk(&self.root, id)
    }

    /// 校验每个父级下剪贴与同父背景关系：剪贴共享紧邻内容底层，背景与主体同父且唯一。
    fn validate_siblings(node: &LayerNode) -> Result<(), LayerCompositionError> {
        let mut clip_base: Option<u64> = None;
        let mut background_subjects = std::collections::HashSet::new();
        for child in &node.children {
            if let Some(target) = child.clip_to {
                if !child.kind.is_content() || clip_base != Some(target) {
                    return Err(LayerCompositionError::ClipTarget);
                }
            } else if child.kind.is_content() {
                clip_base = Some(child.id);
            }
            if let Some(subject) = child.background_for {
                if !child.kind.is_content() {
                    return Err(LayerCompositionError::BackgroundTarget);
                }
                let Some(target) = node.children.iter().find(|c| c.id == subject) else {
                    return Err(LayerCompositionError::BackgroundTarget);
                };
                if target.id == child.id
                    || !target.kind.is_content()
                    || !background_subjects.insert(subject)
                {
                    return Err(LayerCompositionError::BackgroundTarget);
                }
            }
            if child.kind.is_content() {
                Self::validate_siblings(child)?;
            }
        }
        Ok(())
    }

    /// 树里是否有随畸变错位的定位编辑（照片实例上的蒙版或修复笔迹/变换）。
    /// 同步白平衡/畸变时据此保留目标原畸变，避免源坐标覆盖错位。
    #[must_use]
    pub fn has_positioned_edits(&self) -> bool {
        fn walk(node: &LayerNode) -> bool {
            let here = matches!(node.kind, LayerKind::Repair(_))
                || node
                    .mask
                    .as_ref()
                    .is_some_and(|m| m.enabled && !m.object_id.is_empty())
                || node.transform.angle_millideg != 0
                || node.transform.flip_h
                || node.transform.flip_v;
            here || node.children.iter().any(walk)
        }
        self.enabled && walk(&self.root)
    }

    /// 进配方身份的规范串。停用或空树不追加任何树身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if !self.enabled || self.root.children.is_empty() {
            return Vec::new();
        }
        let mut parts = vec![
            "layer_composition".to_string(),
            format!("v:{}", self.version),
            format!("operator:{}", LAYER_COMPOSITION_OPERATOR_VERSION),
            format!("template:{}", self.template),
        ];
        Self::canonical_node(&self.root, &mut parts);
        parts
    }

    fn canonical_node(node: &LayerNode, parts: &mut Vec<String>) {
        // 隐藏或零不透明度的层不参与成像；仍记一个占位以保留层序对后续的影响判断。
        if !node.visible || node.opacity == 0 {
            parts.push(format!("node:{}:hidden", node.id));
            return;
        }
        parts.push(format!("node:{}", node.id));
        parts.push(format!("op:{}", node.opacity));
        parts.push(format!("blend:{:?}", node.blend));
        parts.extend(node.transform.canonical());
        if let Some(mask) = node.mask.as_ref() {
            parts.extend(mask.canonical());
        }
        if let Some(shadow) = node.shadow.as_ref() {
            parts.extend(shadow.canonical());
        }
        if let Some(stroke) = node.stroke.as_ref() {
            parts.extend(stroke.canonical());
        }
        if let Some(target) = node.clip_to {
            parts.push(format!("clip:{target}"));
        }
        if let Some(subject) = node.background_for {
            parts.push(format!("bgfor:{subject}"));
        }
        match &node.kind {
            LayerKind::Root | LayerKind::Group => {}
            LayerKind::Photo(source) => match source {
                PhotoSource::CurrentPhoto {
                    instance,
                    subject_cutout,
                } => {
                    parts.push("photo.current".to_string());
                    parts.push(format!("instance:{}", u8::from(*instance)));
                    parts.push(format!("cutout:{}", u8::from(*subject_cutout)));
                }
                PhotoSource::ManagedImage { asset } => {
                    parts.push("photo.image".to_string());
                    parts.extend(asset.canonical());
                }
                PhotoSource::VersionSnapshot { snapshot } => {
                    parts.push("photo.snapshot".to_string());
                    parts.extend(snapshot.canonical());
                }
            },
            LayerKind::Solid(color) => {
                parts.push("solid".to_string());
                for channel in color.color {
                    parts.push(format!("{:08x}", canonical_f32(channel)));
                }
                parts.push(format!("interpretation:{}", color.interpretation));
            }
            LayerKind::Adjustment(params) => {
                parts.push("adjust".to_string());
                parts.extend(params.canonical());
            }
            LayerKind::Repair(repair) => parts.extend(repair.canonical()),
        }
        for child in &node.children {
            Self::canonical_node(child, parts);
        }
    }

    /// 不含本机定位与字节摘要的内容身份，供素材重绑核对。
    #[must_use]
    pub fn content_identity(&self) -> String {
        digest(&self.canonical())
    }

    /// 从旧平铺合成栈一次性转换。保留原层序、显隐、透明度、位置、混合与主体裁切，
    /// 不引入新的分组或效果行。空栈返回空树。
    #[must_use]
    pub fn from_legacy_stack(stack: &crate::CompositionStack) -> Self {
        let mut tree = Self::new();
        if !stack.enabled || stack.layers.is_empty() {
            tree.enabled = stack.enabled && !stack.layers.is_empty();
            return tree;
        }
        tree.template.clone_from(&stack.template);
        for (next_id, layer) in (ROOT_NODE_ID + 1..).zip(stack.layers.iter()) {
            let kind = match &layer.content {
                crate::LayerContent::Photo { subject_cutout } => {
                    LayerKind::Photo(PhotoSource::CurrentPhoto {
                        instance: false,
                        subject_cutout: *subject_cutout,
                    })
                }
                crate::LayerContent::Solid { color } => LayerKind::Solid(SolidColor {
                    color: *color,
                    interpretation: crate::composition::COMPOSITION_INPUT_INTERPRETATION,
                }),
                crate::LayerContent::Image { asset } => {
                    LayerKind::Photo(PhotoSource::ManagedImage {
                        asset: asset.clone(),
                    })
                }
            };
            let node = LayerNode {
                id: next_id,
                name: format!("图层 {next_id}"),
                kind,
                visible: layer.visible,
                locked: false,
                opacity: layer.opacity,
                blend: LayerBlendMode::Normal,
                transform: NodeTransform {
                    center_x_permille: layer.transform.center_x_permille,
                    center_y_permille: layer.transform.center_y_permille,
                    scale_percent: layer.transform.scale_percent,
                    ..NodeTransform::default()
                },
                mask: None,
                shadow: None,
                stroke: None,
                clip_to: None,
                background_for: None,
                children: Vec::new(),
            };
            tree.root.children.push(node);
        }
        tree
    }

    /// 从旧平铺栈显式转换：把原栈实际采用的已确认主体覆盖转入树中显式蒙版，
    /// 主体 `subject_cutout` 归零，保证裁切只执行一次。缺覆盖或无法核验时拒绝转换。
    ///
    /// # Errors
    /// 旧栈启用了主体裁切却没有可核验的覆盖引用，或转换后的树不合法。
    pub fn from_legacy_stack_with_cover(
        stack: &crate::CompositionStack,
        cover: Option<LayerMaskRef>,
    ) -> Result<Self, LayerCompositionError> {
        let mut tree = Self::from_legacy_stack(stack);
        if !tree.is_effective() {
            return Ok(tree);
        }
        let needs_cover = stack.layers.iter().any(|layer| {
            matches!(
                layer.content,
                crate::LayerContent::Photo {
                    subject_cutout: true
                }
            )
        });
        let Some(cover) = cover else {
            if needs_cover {
                return Err(LayerCompositionError::MaskRef);
            }
            return Ok(tree);
        };
        cover.validate()?;
        let mut assigned = false;
        for node in &mut tree.root.children {
            if let LayerKind::Photo(PhotoSource::CurrentPhoto { subject_cutout, .. }) =
                &mut node.kind
                && *subject_cutout
            {
                *subject_cutout = false;
                node.mask = Some(cover.clone());
                assigned = true;
                break;
            }
        }
        if needs_cover && !assigned {
            return Err(LayerCompositionError::MaskRef);
        }
        tree.validate()?;
        Ok(tree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo_node(id: u64) -> LayerNode {
        LayerNode {
            id,
            name: "人物".to_string(),
            kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
                instance: false,
                subject_cutout: true,
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: Some(LayerMaskRef {
                object_id: "mask-1".to_string(),
                content_id: "c-mask-1".to_string(),
                enabled: true,
                inset: 0,
                smooth: 0,
                feather: 2,
                defringe: false,
                detached_transform: None,
                relative_transform: None,
            }),
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        }
    }

    fn texture_node(id: u64, clip_to: u64) -> LayerNode {
        LayerNode {
            id,
            name: "纹理".to_string(),
            kind: LayerKind::Photo(PhotoSource::ManagedImage {
                asset: crate::CompositionAssetRef {
                    content_id: "c-tex".to_string(),
                    width: 100,
                    height: 100,
                    interpretation: 1,
                    operator_version: 1,
                    byte_sha256: "sha".to_string(),
                    locator: "/tmp/tex.png".to_string(),
                    builtin: String::new(),
                },
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Multiply,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: Some(clip_to),
            background_for: None,
            children: Vec::new(),
        }
    }

    #[test]
    fn empty_tree_valid_and_no_identity() {
        let tree = LayerComposition::new();
        assert!(tree.validate().is_ok());
        assert!(!tree.is_effective());
        assert_eq!(tree.canonical(), Vec::<String>::new());
    }

    #[test]
    fn tree_with_photo_valid_and_has_identity() {
        let mut tree = LayerComposition::new();
        tree.root.children.push(photo_node(2));
        assert!(tree.validate().is_ok());
        assert!(tree.is_effective());
        assert_ne!(tree.canonical(), Vec::<String>::new());
    }

    #[test]
    fn duplicate_node_id_rejected() {
        let mut tree = LayerComposition::new();
        tree.root.children.push(photo_node(2));
        let mut dup = photo_node(2);
        dup.id = 2;
        tree.root.children.push(dup);
        assert_eq!(tree.validate(), Err(LayerCompositionError::NodeId));
    }

    #[test]
    fn clip_to_non_adjacent_rejected() {
        let mut tree = LayerComposition::new();
        tree.root.children.push(photo_node(2));
        // 2 与 4 之间隔一个背景层 3，4 剪贴到 2 → 非紧邻，拒绝。
        let mut bg = texture_node(3, 0);
        bg.clip_to = None;
        tree.root.children.push(bg);
        tree.root.children.push(texture_node(4, 2));
        assert_eq!(tree.validate(), Err(LayerCompositionError::ClipTarget));
    }

    #[test]
    fn adjacent_clip_valid() {
        let mut tree = LayerComposition::new();
        tree.root.children.push(photo_node(2));
        tree.root.children.push(texture_node(3, 2));
        assert!(tree.validate().is_ok());
    }

    #[test]
    fn consecutive_clips_share_same_base_while_chain_is_rejected() {
        let mut tree = LayerComposition::new();
        tree.root.children.push(photo_node(2));
        tree.root.children.push(texture_node(3, 2));
        tree.root.children.push(texture_node(4, 2));
        assert!(
            tree.validate().is_ok(),
            "连续剪贴共享同一底层应合法，与求值器一致"
        );
        tree.root.children[2].clip_to = Some(3);
        assert_eq!(tree.validate(), Err(LayerCompositionError::ClipTarget));
    }

    #[test]
    fn background_must_be_same_parent_content_and_unique() {
        let mut tree = LayerComposition::new();
        let mut group = photo_node(3);
        group.kind = LayerKind::Group;
        group.children.push(photo_node(4));
        tree.root.children.push(photo_node(2));
        tree.root.children.push(group);
        tree.root.children[1].background_for = Some(2);
        assert!(tree.validate().is_ok(), "同父内容层可作背景关联");

        let mut cross_parent = tree.clone();
        cross_parent.root.children[1].background_for = Some(4);
        assert_eq!(
            cross_parent.validate(),
            Err(LayerCompositionError::BackgroundTarget)
        );

        let mut non_content = tree.clone();
        let mut effect = texture_node(5, 2);
        effect.kind = LayerKind::Adjustment(AdjustmentParams::default());
        effect.clip_to = None;
        non_content.root.children.push(effect);
        non_content.root.children[1].background_for = Some(5);
        assert_eq!(
            non_content.validate(),
            Err(LayerCompositionError::BackgroundTarget)
        );

        let mut duplicate = tree;
        let mut second = texture_node(5, 2);
        second.clip_to = None;
        second.background_for = Some(2);
        duplicate.root.children.push(second);
        assert_eq!(
            duplicate.validate(),
            Err(LayerCompositionError::BackgroundTarget)
        );
    }

    #[test]
    fn repair_target_must_be_photo() {
        let mut tree = LayerComposition::new();
        tree.root.children.push(photo_node(2));
        tree.root.children.push(LayerNode {
            id: 3,
            name: "修复".to_string(),
            kind: LayerKind::Repair(RepairRef {
                photo_id: 999,
                object_id: "repair-1".to_string(),
                content_id: "c-repair-1".to_string(),
                enabled: true,
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        assert_eq!(tree.validate(), Err(LayerCompositionError::RepairTarget));
    }

    #[test]
    fn disabled_and_neutral_params_do_not_change_identity() {
        let mut tree = LayerComposition::new();
        tree.root.children.push(photo_node(2));
        let base = tree.content_identity();
        tree.enabled = false;
        assert_eq!(tree.canonical(), Vec::<String>::new());
        tree.enabled = true;
        // 锁定与改名属于编辑记录，不改变成像身份。
        tree.root.children[0].locked = true;
        tree.root.children[0].name = "改名".to_string();
        assert_eq!(tree.content_identity(), base);
    }

    #[test]
    fn legacy_stack_roundtrip_preserves_cutout_and_opacity() {
        use crate::composition::{
            CompositionLayer, CompositionStack, LayerContent, LayerTransform,
        };
        let mut stack = CompositionStack::new();
        stack.layers.push(CompositionLayer {
            id: 1,
            content: LayerContent::Photo {
                subject_cutout: true,
            },
            visible: true,
            opacity: 80,
            transform: LayerTransform::default(),
            background: false,
        });
        let tree = LayerComposition::from_legacy_stack(&stack);
        assert!(tree.validate().is_ok());
        assert_eq!(tree.root.children.len(), 1);
        let node = &tree.root.children[0];
        assert_eq!(node.opacity, 80);
        match &node.kind {
            LayerKind::Photo(PhotoSource::CurrentPhoto { subject_cutout, .. }) => {
                assert!(*subject_cutout);
            }
            other => panic!("期望照片节点，得到 {other:?}"),
        }
    }

    #[test]
    fn disabled_legacy_stack_converts_to_empty_tree() {
        use crate::composition::{
            CompositionLayer, CompositionStack, LayerContent, LayerTransform,
        };
        let mut stack = CompositionStack::new();
        stack.enabled = false;
        stack.layers.push(CompositionLayer {
            id: 1,
            content: LayerContent::Photo {
                subject_cutout: false,
            },
            visible: true,
            opacity: 100,
            transform: LayerTransform::default(),
            background: false,
        });
        let tree = LayerComposition::from_legacy_stack(&stack);
        assert!(!tree.is_effective());
        assert_eq!(tree.canonical(), Vec::<String>::new());
    }

    #[test]
    fn explicit_legacy_conversion_moves_cover_to_mask_once() {
        use crate::composition::{
            CompositionLayer, CompositionStack, LayerContent, LayerTransform,
        };
        let mut stack = CompositionStack::new();
        stack.layers.push(CompositionLayer {
            id: 1,
            content: LayerContent::Photo {
                subject_cutout: true,
            },
            visible: true,
            opacity: 80,
            transform: LayerTransform {
                center_x_permille: 540,
                ..LayerTransform::default()
            },
            background: false,
        });
        stack.layers.push(CompositionLayer {
            id: 2,
            content: LayerContent::Photo {
                subject_cutout: false,
            },
            visible: true,
            opacity: 100,
            transform: LayerTransform::default(),
            background: true,
        });
        assert!(
            LayerComposition::from_legacy_stack_with_cover(&stack, None).is_err(),
            "缺覆盖拒绝转换"
        );
        let cover = LayerMaskRef {
            object_id: "cover-1".into(),
            content_id: "cover-content".into(),
            enabled: true,
            inset: 0,
            smooth: 0,
            feather: 2,
            defringe: false,
            detached_transform: None,
            relative_transform: None,
        };
        let tree =
            LayerComposition::from_legacy_stack_with_cover(&stack, Some(cover.clone())).unwrap();
        assert_eq!(tree.root.children.len(), 2, "层序保留");
        let subject = &tree.root.children[0];
        assert_eq!(subject.opacity, 80);
        assert_eq!(subject.transform.center_x_permille, 540);
        assert_eq!(
            subject.mask.as_ref(),
            Some(&cover),
            "已确认覆盖转入显式蒙版"
        );
        match &subject.kind {
            LayerKind::Photo(PhotoSource::CurrentPhoto { subject_cutout, .. }) => {
                assert!(!subject_cutout, "裁切只执行一次");
            }
            other => panic!("期望照片节点，得到 {other:?}"),
        }
    }
}

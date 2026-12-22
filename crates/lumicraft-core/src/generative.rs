//! V3-25 · 可选生成式处理：文档段、补片数据契约与 O 网格融合求值。
//!
//! 文档只保存对象身份、放置依据、开关、次序与修边参数，不内联像素；服务在窄编译
//! 入口按对象引用核对并注入逐像素数据。补片在完成原画幅上的创意光色与胶片后按
//! 采用顺序融合，只按本机覆盖改 RGB，保留原有 alpha；透明留白与覆盖为零处原样通过。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::chunks_exact_to_as_chunks,
    clippy::manual_range_contains,
    clippy::default_trait_access,
    clippy::identity_op,
    clippy::erasing_op,
    reason = "补片像素数与覆盖尺寸受对象上限约束，核宽为小奇数"
)]

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// V3-25 文档 schema：带有效 `generative` 段时写 v27（当前最高）。
pub const GENERATIVE_DOCUMENT_SCHEMA_VERSION: u32 = 27;
/// V3-25 存档引擎标签；段是下游步骤，成像身份仍按基础语义计算。
pub const GENERATIVE_ENGINE_VERSION: &str = "0.31.0";
/// 段版本与算子解释版本。
pub const GENERATIVE_SEGMENT_VERSION: u32 = 1;
pub const GENERATIVE_OPERATOR_VERSION: u32 = 1;
/// 生成对象像素解释：线性 sRGB 直通 RGB + 基础覆盖度 A（f32）。
pub const GENERATIVE_OBJECT_INTERPRETATION: u32 = 1;
/// 单版本补片数量与几何上限。
pub const MAX_GENERATIVE_PATCHES: usize = 16;
pub const MAX_GENERATIVE_LABEL_CHARS: usize = 64;
pub const MAX_GENERATIVE_ID_CHARS: usize = 128;
pub const MAX_GENERATIVE_BLEND: u32 = 64;
pub const MAX_GENERATIVE_FEATHER: u32 = 64;
pub const MAX_GENERATIVE_OBJECT_PIXELS: u64 = 64_000_000;
/// 扩图允许的内侧接缝带上限与四侧增量上限。
pub const MAX_GENERATIVE_INNER_SEAM: u32 = 512;
pub const MAX_GENERATIVE_EXTEND: u32 = 16_384;
/// 受管生成图层素材的来源标识：档库生成对象经图层树装配为图片层。
pub const GENERATIVE_LAYER_ASSET_BUILTIN: &str = "lumicraft:generative-background";
/// 生成式背景对象的档库种类标签。
pub const GENERATIVE_BACKGROUND_OBJECT_KIND: &str = "background";
/// 生成式扩图对象的档库种类标签（全画幅线性 RGBA + 覆盖）。
pub const GENERATIVE_EXPANSION_OBJECT_KIND: &str = "expansion";

/// 修边／校验失败原因，只作稳定诊断码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerativeError {
    UnsupportedSegmentVersion(u32),
    UnsupportedInterpretation,
    PatchCount,
    PatchId,
    PatchField,
    PatchKind,
    PatchGeometry,
    PatchBlend,
    PatchFeather,
    Basis,
    Origin,
    Expansion,
    ExpansionEmpty,
    ExpansionOverflow,
    ExpansionTooLarge,
    MissingBinding,
    ObjectShape,
    RectOutOfBounds,
    NonFinite,
    NotFinite,
}

impl core::fmt::Display for GenerativeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedSegmentVersion(v) => {
                write!(f, "generative.segment_version ({v})")
            }
            Self::UnsupportedInterpretation => f.write_str("generative.interpretation"),
            Self::PatchCount => f.write_str("generative.patch_count"),
            Self::PatchId => f.write_str("generative.patch_id"),
            Self::PatchField => f.write_str("generative.patch_field"),
            Self::PatchKind => f.write_str("generative.patch_kind"),
            Self::PatchGeometry => f.write_str("generative.patch_geometry"),
            Self::PatchBlend => f.write_str("generative.patch_blend"),
            Self::PatchFeather => f.write_str("generative.patch_feather"),
            Self::Basis => f.write_str("generative.basis"),
            Self::Origin => f.write_str("generative.origin"),
            Self::Expansion => f.write_str("generative.expansion"),
            Self::ExpansionEmpty => f.write_str("generative.expansion_empty"),
            Self::ExpansionOverflow => f.write_str("generative.expansion_overflow"),
            Self::ExpansionTooLarge => f.write_str("generative.expansion_too_large"),
            Self::MissingBinding => f.write_str("generative.missing_binding"),
            Self::ObjectShape => f.write_str("generative.object_shape"),
            Self::RectOutOfBounds => f.write_str("generative.rect_out_of_bounds"),
            Self::NonFinite | Self::NotFinite => f.write_str("generative.non_finite"),
        }
    }
}

impl std::error::Error for GenerativeError {}

/// 补片操作类型；采用后保留以定位与展示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerativePatchKind {
    Erase,
    Replace,
}

impl GenerativePatchKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Erase => "erase",
            Self::Replace => "replace",
        }
    }
}

/// O 网格上的整数像素矩形（左闭右开）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerativeRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl GenerativeRect {
    #[must_use]
    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    #[must_use]
    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    #[must_use]
    pub fn pixels(self) -> Option<u64> {
        u64::from(self.width).checked_mul(u64::from(self.height))
    }
}

/// 生成来源记录：只用于追溯与展示，不携带密钥。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerativeOrigin {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub request_id: String,
}

impl GenerativeOrigin {
    fn validate(&self) -> Result<(), GenerativeError> {
        if self.provider.is_empty()
            || self.provider.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.model.is_empty()
            || self.model.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.request_id.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.provider.chars().any(char::is_control)
            || self.model.chars().any(char::is_control)
            || self.request_id.chars().any(char::is_control)
        {
            return Err(GenerativeError::Origin);
        }
        Ok(())
    }

    fn canonical(&self, parts: &mut Vec<String>) {
        parts.push("origin".to_string());
        parts.push(format!(
            "{}|{}|{}",
            self.provider, self.model, self.request_id
        ));
    }
}

/// 放置依据：原片身份、O 尺寸、源到 O 映射与影响位置的图层结构摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacementBasis {
    pub source_hex: String,
    pub o_width: u32,
    pub o_height: u32,
    pub mapping_key: String,
    pub layer_key: String,
}

impl PlacementBasis {
    fn validate(&self) -> Result<(), GenerativeError> {
        if self.source_hex.is_empty()
            || self.source_hex.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.o_width == 0
            || self.o_height == 0
            || self.mapping_key.is_empty()
            || self.mapping_key.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.layer_key.is_empty()
            || self.layer_key.chars().count() > MAX_GENERATIVE_ID_CHARS
        {
            return Err(GenerativeError::Basis);
        }
        Ok(())
    }

    fn canonical(&self, parts: &mut Vec<String>) {
        parts.push("basis".to_string());
        parts.push(format!(
            "{}|{}x{}|{}|{}",
            self.source_hex, self.o_width, self.o_height, self.mapping_key, self.layer_key
        ));
    }

    /// 当前作品的空间关系是否仍与采用时一致。
    #[must_use]
    pub fn matches(
        &self,
        source_hex: &str,
        o_width: u32,
        o_height: u32,
        mapping_key: &str,
        layer_key: &str,
    ) -> bool {
        self.source_hex.eq_ignore_ascii_case(source_hex)
            && self.o_width == o_width
            && self.o_height == o_height
            && self.mapping_key == mapping_key
            && self.layer_key == layer_key
    }
}

/// 源到 O 映射摘要：构图角、裁框与构图扩展段共同决定原画面位置。
#[must_use]
pub fn placement_mapping_key(
    framing: crate::Framing,
    crop: Option<crate::CropRect>,
    frame_extras: Option<&crate::FrameExtras>,
) -> String {
    crate::digest(&[
        "framing".to_string(),
        serde_json::to_string(&framing).unwrap_or_default(),
        "crop".to_string(),
        serde_json::to_string(&crop).unwrap_or_default(),
        "frame_extras".to_string(),
        serde_json::to_string(&frame_extras).unwrap_or_default(),
    ])
}

/// 影响画面位置的图层结构摘要（含变换、层序、内容引用与关联）。
#[must_use]
pub fn placement_layer_key(tree: Option<&crate::LayerComposition>) -> String {
    crate::digest(&[
        "layers".to_string(),
        serde_json::to_string(&tree).unwrap_or_default(),
    ])
}

/// 一个已采用的生成补片；像素与覆盖保存在档库不可变对象中，不内联在文档里。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerativePatch {
    pub id: String,
    pub kind: GenerativePatchKind,
    pub enabled: bool,
    pub object_id: String,
    pub content_id: String,
    pub interpretation: u32,
    pub rect: GenerativeRect,
    pub blend_radius: u32,
    pub edge_feather: u32,
    pub basis: PlacementBasis,
    pub origin: GenerativeOrigin,
}

impl GenerativePatch {
    fn validate(&self) -> Result<(), GenerativeError> {
        if self.id.is_empty()
            || self.id.chars().count() > MAX_GENERATIVE_LABEL_CHARS
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(GenerativeError::PatchId);
        }
        if self.object_id.is_empty()
            || self.object_id.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.content_id.is_empty()
            || self.content_id.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.object_id.chars().any(char::is_control)
            || self.content_id.chars().any(char::is_control)
        {
            return Err(GenerativeError::PatchField);
        }
        if self.interpretation != GENERATIVE_OBJECT_INTERPRETATION {
            return Err(GenerativeError::UnsupportedInterpretation);
        }
        if self.rect.width == 0
            || self.rect.height == 0
            || self.rect.x.checked_add(self.rect.width).is_none()
            || self.rect.y.checked_add(self.rect.height).is_none()
            || self
                .rect
                .pixels()
                .is_none_or(|pixels| pixels > MAX_GENERATIVE_OBJECT_PIXELS)
        {
            return Err(GenerativeError::PatchGeometry);
        }
        if self.blend_radius > MAX_GENERATIVE_BLEND {
            return Err(GenerativeError::PatchBlend);
        }
        if self.edge_feather > MAX_GENERATIVE_FEATHER {
            return Err(GenerativeError::PatchFeather);
        }
        self.basis.validate()?;
        self.origin.validate()?;
        Ok(())
    }

    fn canonical(&self, parts: &mut Vec<String>, include_disabled: bool) {
        if !include_disabled && !self.enabled {
            return;
        }
        parts.push("patch".to_string());
        parts.push(format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}x{}:{},{},{},{}",
            self.id,
            self.kind.as_str(),
            u8::from(self.enabled),
            self.object_id,
            self.content_id,
            self.interpretation,
            self.blend_radius,
            self.edge_feather,
            self.rect.width,
            self.rect.height,
            self.rect.x,
            self.rect.y,
            self.rect.width,
            self.rect.height
        ));
        self.basis.canonical(parts);
        self.origin.canonical(parts);
    }
}

/// 画幅扩展：原画幅固定保留在整数偏移处，只扩展画布并保存边缘像素对象。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerativeExpansion {
    pub enabled: bool,
    pub object_id: String,
    pub content_id: String,
    pub interpretation: u32,
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub inner_seam: u32,
    pub basis: PlacementBasis,
    pub origin: GenerativeOrigin,
}

impl GenerativeExpansion {
    fn validate(&self) -> Result<(), GenerativeError> {
        if self.object_id.is_empty()
            || self.object_id.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.content_id.is_empty()
            || self.content_id.chars().count() > MAX_GENERATIVE_ID_CHARS
            || self.object_id.chars().any(char::is_control)
            || self.content_id.chars().any(char::is_control)
        {
            return Err(GenerativeError::Expansion);
        }
        if self.interpretation != GENERATIVE_OBJECT_INTERPRETATION {
            return Err(GenerativeError::UnsupportedInterpretation);
        }
        if self.left > MAX_GENERATIVE_EXTEND
            || self.top > MAX_GENERATIVE_EXTEND
            || self.right > MAX_GENERATIVE_EXTEND
            || self.bottom > MAX_GENERATIVE_EXTEND
            || self.left.saturating_add(self.right) == 0
                && self.top.saturating_add(self.bottom) == 0
                && self.enabled
        {
            return Err(if self.enabled {
                GenerativeError::ExpansionEmpty
            } else {
                GenerativeError::Expansion
            });
        }
        if self.inner_seam > MAX_GENERATIVE_INNER_SEAM {
            return Err(GenerativeError::Expansion);
        }
        if self
            .basis
            .o_width
            .checked_add(self.left)
            .and_then(|v| v.checked_add(self.right))
            .is_none()
            || self
                .basis
                .o_height
                .checked_add(self.top)
                .and_then(|v| v.checked_add(self.bottom))
                .is_none()
        {
            return Err(GenerativeError::ExpansionOverflow);
        }
        let final_width = self
            .basis
            .o_width
            .saturating_add(self.left)
            .saturating_add(self.right);
        let final_height = self
            .basis
            .o_height
            .saturating_add(self.top)
            .saturating_add(self.bottom);
        if u64::from(final_width).saturating_mul(u64::from(final_height))
            > MAX_GENERATIVE_OBJECT_PIXELS
        {
            return Err(GenerativeError::ExpansionTooLarge);
        }
        self.basis.validate()?;
        self.origin.validate()?;
        Ok(())
    }

    fn canonical(&self, parts: &mut Vec<String>, include_disabled: bool) {
        if !include_disabled && !self.enabled {
            return;
        }
        parts.push("expansion".to_string());
        parts.push(format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}",
            u8::from(self.enabled),
            self.object_id,
            self.content_id,
            self.interpretation,
            self.left,
            self.top,
            self.right,
            self.bottom,
            self.inner_seam
        ));
        self.basis.canonical(parts);
        self.origin.canonical(parts);
    }

    /// 最终画幅宽高；加法溢出返回 `None`。
    #[must_use]
    pub fn final_size(&self) -> Option<(u32, u32)> {
        let width = self
            .basis
            .o_width
            .checked_add(self.left)?
            .checked_add(self.right)?;
        let height = self
            .basis
            .o_height
            .checked_add(self.top)?
            .checked_add(self.bottom)?;
        Some((width, height))
    }

    /// 对给定原画幅 O 求最终画幅；停用时返回原画幅，放置依据不符或超限拒绝。
    ///
    /// # Errors
    ///
    /// 放置依据的 O 尺寸与当前画面不符、加法溢出或超过对象像素上限。
    pub fn output_extent(&self, base: (u32, u32)) -> Result<(u32, u32), GenerativeError> {
        if !self.enabled {
            return Ok(base);
        }
        if self.basis.o_width != base.0 || self.basis.o_height != base.1 {
            return Err(GenerativeError::Basis);
        }
        let width = base
            .0
            .checked_add(self.left)
            .and_then(|value| value.checked_add(self.right))
            .ok_or(GenerativeError::ExpansionOverflow)?;
        let height = base
            .1
            .checked_add(self.top)
            .and_then(|value| value.checked_add(self.bottom))
            .ok_or(GenerativeError::ExpansionOverflow)?;
        if u64::from(width).saturating_mul(u64::from(height)) > MAX_GENERATIVE_OBJECT_PIXELS {
            return Err(GenerativeError::ExpansionTooLarge);
        }
        Ok((width, height))
    }
}

/// 版本化生成段：补片按采用顺序排列，外加至多一项画幅扩展。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerativeSegment {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<GenerativePatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expansion: Option<GenerativeExpansion>,
}

impl Default for GenerativeSegment {
    fn default() -> Self {
        Self {
            version: GENERATIVE_SEGMENT_VERSION,
            patches: Vec::new(),
            expansion: None,
        }
    }
}

impl GenerativeSegment {
    /// 严格校验版本、数量、唯一 ID、字段与几何上限。
    ///
    /// # Errors
    ///
    /// 见 [`GenerativeError`]。
    pub fn validate(&self) -> Result<(), GenerativeError> {
        if self.version != GENERATIVE_SEGMENT_VERSION {
            return Err(GenerativeError::UnsupportedSegmentVersion(self.version));
        }
        if self.patches.len() > MAX_GENERATIVE_PATCHES {
            return Err(GenerativeError::PatchCount);
        }
        let mut ids = std::collections::HashSet::new();
        for patch in &self.patches {
            patch.validate()?;
            if !ids.insert(patch.id.as_str()) {
                return Err(GenerativeError::PatchId);
            }
        }
        if let Some(expansion) = self.expansion.as_ref() {
            expansion.validate()?;
        }
        Ok(())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.patches.is_empty() && self.expansion.is_none()
    }

    /// 是否有实际生效的补片或扩图。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.patches.iter().any(|patch| patch.enabled)
            || self
                .expansion
                .as_ref()
                .is_some_and(|expansion| expansion.enabled)
    }

    /// 文档内容身份：包含停用项保留的数据与开关、采用顺序。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "generative".to_string(),
            format!("v{}", self.version),
            format!("op{}", GENERATIVE_OPERATOR_VERSION),
        ];
        for patch in &self.patches {
            patch.canonical(&mut parts, true);
        }
        if let Some(expansion) = self.expansion.as_ref() {
            expansion.canonical(&mut parts, true);
        }
        parts
    }

    /// 成像身份：只计生效补片与生效扩图；停用项保留的数据不击穿缓存。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "generative".to_string(),
            format!("op{}", GENERATIVE_OPERATOR_VERSION),
        ];
        for patch in &self.patches {
            patch.canonical(&mut parts, false);
        }
        if let Some(expansion) = self.expansion.as_ref() {
            expansion.canonical(&mut parts, false);
        }
        parts
    }

    /// 是否引用了某个生成对象。
    #[must_use]
    pub fn references_object(&self, object_id: &str) -> bool {
        self.patches
            .iter()
            .any(|patch| patch.object_id == object_id)
            || self
                .expansion
                .as_ref()
                .is_some_and(|expansion| expansion.object_id == object_id)
    }
}

/// 已核对补片像素数据：RGBA 线性直通 f32，前 3 通道候选 RGB，第 4 通道基础覆盖度。
#[derive(Debug, Clone, PartialEq)]
pub struct GenerativePatchData {
    pub width: u32,
    pub height: u32,
    pub samples: Arc<[f32]>,
}

/// 执行侧生成绑定：段本体来自文档，逐像素数据由服务按对象身份核对后注入。
#[derive(Debug, Clone, PartialEq)]
pub struct GenerativeBinding {
    pub segment: GenerativeSegment,
    /// 与 `segment.patches` 一一对应；停用项可为 `None`。
    pub patches: Vec<Option<GenerativePatchData>>,
    /// 生效扩展对象的全画幅像素与基础覆盖；未启用或无扩展时为 `None`。
    pub expansion: Option<GenerativePatchData>,
    /// 与 `segment.patches` 对应：空间关系仍匹配的补片为 true，失配项按停用旁路。
    pub placement_valid: Vec<bool>,
    /// 扩展的放置依据是否仍匹配；失配时按停用处理并恢复原画幅。
    pub expansion_placement_valid: bool,
}

impl GenerativeBinding {
    /// 补片是否仍按当前空间关系放置（缺省视为有效）。
    #[must_use]
    pub fn patch_placed(&self, index: usize) -> bool {
        self.placement_valid.get(index).copied().unwrap_or(true)
    }

    /// 扩展是否仍按当前空间关系放置。
    #[must_use]
    pub fn expansion_placed(&self) -> bool {
        self.expansion_placement_valid
    }

    /// 是否有生效补片（含放置仍有效）。
    #[must_use]
    pub fn has_patches(&self) -> bool {
        self.segment
            .patches
            .iter()
            .enumerate()
            .any(|(index, patch)| patch.enabled && self.patch_placed(index))
    }

    /// 是否有生效的画幅扩展（含放置仍有效）。
    #[must_use]
    pub fn has_expansion(&self) -> bool {
        self.expansion_placed()
            && self
                .segment
                .expansion
                .as_ref()
                .is_some_and(|expansion| expansion.enabled)
    }

    /// 当前空间关系下是否还有任何生效的生成项。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.has_patches() || self.has_expansion()
    }
}

/// 补片对象的内容身份：维度与线性 RGBA 样点的规范摘要。
#[must_use]
pub fn patch_content_id(width: u32, height: u32, samples: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(16 + samples.len() * 4);
    bytes.extend_from_slice(b"lumicraft.generative.patch.v1");
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_bits().to_le_bytes());
    }
    crate::digest_bytes(&bytes)
}

/// 在完整 O 帧上按采用顺序融合生效补片；覆盖为零、保护处与透明留白原样通过。
///
/// # Errors
///
/// 补片数据缺失、形状不符、矩形越界或含非有限值。
pub fn apply_patches(
    frame: &mut [f32],
    width: u32,
    height: u32,
    binding: &GenerativeBinding,
) -> Result<(), GenerativeError> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(GenerativeError::ObjectShape)?;
    if frame.len() != expected {
        return Err(GenerativeError::ObjectShape);
    }
    for (index, patch) in binding.segment.patches.iter().enumerate() {
        if !patch.enabled || !binding.patch_placed(index) {
            continue;
        }
        let data = binding
            .patches
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(GenerativeError::MissingBinding)?;
        let patch_pixels = u64::from(data.width)
            .checked_mul(u64::from(data.height))
            .ok_or(GenerativeError::ObjectShape)?;
        if data.width != patch.rect.width
            || data.height != patch.rect.height
            || data.samples.len() != (patch_pixels as usize).saturating_mul(4)
        {
            return Err(GenerativeError::ObjectShape);
        }
        let right = patch
            .rect
            .x
            .checked_add(patch.rect.width)
            .ok_or(GenerativeError::RectOutOfBounds)?;
        let bottom = patch
            .rect
            .y
            .checked_add(patch.rect.height)
            .ok_or(GenerativeError::RectOutOfBounds)?;
        if right > width || bottom > height {
            return Err(GenerativeError::RectOutOfBounds);
        }
        let mut coverage: Vec<f32> = data
            .samples
            .chunks_exact(4)
            .map(|pixel| {
                if pixel[3].is_finite() {
                    pixel[3].clamp(0.0, 1.0)
                } else {
                    f32::NAN
                }
            })
            .collect();
        if coverage.iter().any(|value| value.is_nan()) {
            return Err(GenerativeError::NonFinite);
        }
        if patch.edge_feather > 0 {
            coverage = feather_coverage(&coverage, data.width, data.height, patch.edge_feather);
        }
        for local_y in 0..data.height {
            for local_x in 0..data.width {
                let local = (local_y as usize) * (data.width as usize) + local_x as usize;
                let cov = coverage[local];
                if cov <= 0.0 {
                    continue;
                }
                let target = ((patch.rect.y + local_y) as usize) * (width as usize)
                    + (patch.rect.x + local_x) as usize;
                let base = target * 4;
                if frame[base + 3] <= 0.0 {
                    continue;
                }
                let source = local * 4;
                for channel in 0..3 {
                    let value = data.samples[source + channel];
                    if !value.is_finite() {
                        return Err(GenerativeError::NonFinite);
                    }
                    frame[base + channel] = frame[base + channel] * (1.0 - cov) + value * cov;
                }
            }
        }
    }
    Ok(())
}

/// 在补片之后的 O 帧上执行画幅扩展：原画面按整数偏移放入新画布，扩展像素只在
/// 新增区域与对象覆盖允许的内侧接缝参与融合；原画幅内透明留白保持透明。
///
/// 返回 `None` 表示没有生效扩展；否则返回最终画幅宽高与完整的最终帧。
///
/// # Errors
///
/// 扩展对象缺失或形状不符、原帧形状不符、放置依据不符或含非有限值。
pub fn apply_expansion(
    frame: &[f32],
    width: u32,
    height: u32,
    binding: &GenerativeBinding,
) -> Result<Option<(u32, u32, Vec<f32>)>, GenerativeError> {
    let Some(expansion) = binding
        .segment
        .expansion
        .as_ref()
        .filter(|expansion| expansion.enabled && binding.expansion_placed())
    else {
        return Ok(None);
    };
    expansion.validate()?;
    let (final_w, final_h) = expansion.output_extent((width, height))?;
    let data = binding
        .expansion
        .as_ref()
        .ok_or(GenerativeError::MissingBinding)?;
    let expected_final = (final_w as usize)
        .checked_mul(final_h as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(GenerativeError::ObjectShape)?;
    if data.width != final_w || data.height != final_h || data.samples.len() != expected_final {
        return Err(GenerativeError::ObjectShape);
    }
    let expected_base = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(GenerativeError::ObjectShape)?;
    if frame.len() != expected_base {
        return Err(GenerativeError::ObjectShape);
    }
    let mut out = vec![0.0_f32; expected_final];
    let row_len = width as usize * 4;
    let stride = final_w as usize * 4;
    for y in 0..height {
        let src = y as usize * row_len;
        let dst = (y + expansion.top) as usize * stride + expansion.left as usize * 4;
        out[dst..dst + row_len].copy_from_slice(&frame[src..src + row_len]);
    }
    let left = expansion.left;
    let top = expansion.top;
    for fy in 0..final_h {
        for fx in 0..final_w {
            let index = ((fy * final_w + fx) * 4) as usize;
            let alpha = data.samples[index + 3];
            if !alpha.is_finite() {
                return Err(GenerativeError::NonFinite);
            }
            if alpha <= 0.0 {
                continue;
            }
            let coverage = alpha.clamp(0.0, 1.0);
            for channel in 0..3 {
                if !data.samples[index + channel].is_finite() {
                    return Err(GenerativeError::NonFinite);
                }
            }
            let inside = fx >= left && fx < left + width && fy >= top && fy < top + height;
            if inside {
                // 原画幅内透明留白保持透明；其余像素按覆盖权重混入扩展颜色，保留原 alpha。
                if out[index + 3] <= 0.0 {
                    continue;
                }
                for channel in 0..3 {
                    let generated = data.samples[index + channel];
                    out[index + channel] =
                        out[index + channel] * (1.0 - coverage) + generated * coverage;
                }
            } else {
                for channel in 0..3 {
                    out[index + channel] = data.samples[index + channel];
                }
                out[index + 3] = coverage;
            }
        }
    }
    Ok(Some((final_w, final_h, out)))
}

/// 覆盖度羽化：可分离均值核，只改覆盖不改候选像素。
fn feather_coverage(coverage: &[f32], width: u32, height: u32, radius: u32) -> Vec<f32> {
    let (w, h) = (width as usize, height as usize);
    let r = (radius as usize)
        .min(w.saturating_sub(1) / 2)
        .min(h.saturating_sub(1) / 2);
    if r == 0 {
        return coverage.to_vec();
    }
    let denom = (2 * r + 1) as f32;
    let mut horizontal = vec![0.0_f32; coverage.len()];
    for y in 0..h {
        let row = y * w;
        let mut sum = coverage[row] * (r as f32 + 1.0);
        for i in 1..=r {
            sum += coverage[row + i];
        }
        for x in 0..w {
            horizontal[row + x] = sum / denom;
            let remove = x.saturating_sub(r);
            let add = (x + r + 1).min(w - 1);
            sum += coverage[row + add] - coverage[row + remove];
        }
    }
    let mut out = vec![0.0_f32; coverage.len()];
    for x in 0..w {
        let mut sum = horizontal[x] * (r as f32 + 1.0);
        for i in 1..=r {
            sum += horizontal[i * w + x];
        }
        for y in 0..h {
            out[y * w + x] = sum / denom;
            let remove = y.saturating_sub(r);
            let add = (y + r + 1).min(h - 1);
            sum += horizontal[add * w + x] - horizontal[remove * w + x];
        }
    }
    out
}
/// 构造一个启用补片的默认段，供服务在采用时使用。
#[must_use]
pub fn segment_with_patch(patch: GenerativePatch) -> GenerativeSegment {
    GenerativeSegment {
        version: GENERATIVE_SEGMENT_VERSION,
        patches: vec![patch],
        expansion: None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn basis() -> PlacementBasis {
        PlacementBasis {
            source_hex: "abc123".to_string(),
            o_width: 64,
            o_height: 48,
            mapping_key: "map".to_string(),
            layer_key: "layers".to_string(),
        }
    }

    fn patch(id: &str, enabled: bool) -> GenerativePatch {
        GenerativePatch {
            id: id.to_string(),
            kind: GenerativePatchKind::Replace,
            enabled,
            object_id: "obj-1".to_string(),
            content_id: "content-1".to_string(),
            interpretation: GENERATIVE_OBJECT_INTERPRETATION,
            rect: GenerativeRect {
                x: 10,
                y: 8,
                width: 8,
                height: 6,
            },
            blend_radius: 4,
            edge_feather: 0,
            basis: basis(),
            origin: GenerativeOrigin {
                provider: "openai".to_string(),
                model: "gpt-image-2.5-sunburst".to_string(),
                request_id: "req-1".to_string(),
            },
        }
    }

    fn frame(width: u32, height: u32, color: [f32; 4]) -> Vec<f32> {
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            out.extend_from_slice(&color);
        }
        out
    }

    fn binding_with_coverage(
        patch: &GenerativePatch,
        rgb: [f32; 3],
        coverage_fn: impl Fn(u32, u32) -> f32,
    ) -> GenerativeBinding {
        let mut samples = Vec::new();
        for y in 0..patch.rect.height {
            for x in 0..patch.rect.width {
                samples.extend_from_slice(&rgb);
                samples.push(coverage_fn(x, y));
            }
        }
        GenerativeBinding {
            segment: GenerativeSegment {
                version: GENERATIVE_SEGMENT_VERSION,
                patches: vec![patch.clone()],
                expansion: None,
            },
            patches: vec![Some(GenerativePatchData {
                width: patch.rect.width,
                height: patch.rect.height,
                samples: samples.into(),
            })],
            expansion: None,
            placement_valid: vec![true],
            expansion_placement_valid: true,
        }
    }

    #[test]
    fn blend_only_changes_covered_pixels_and_keeps_alpha() {
        let p = patch("g1", true);
        let binding = binding_with_coverage(&p, [1.0, 0.0, 0.0], |x, y| {
            if x >= 2 && x < 6 && y >= 1 && y < 4 {
                1.0
            } else {
                0.0
            }
        });
        let mut img = frame(64, 48, [0.2, 0.4, 0.6, 0.8]);
        apply_patches(&mut img, 64, 48, &binding).unwrap();
        // 覆盖为零处原样
        let outside = ((8 * 64 + 9) * 4) as usize;
        assert_eq!(&img[outside..outside + 4], &[0.2, 0.4, 0.6, 0.8]);
        // 覆盖 1 处改为候选 RGB、alpha 保留
        let inside = ((9 * 64 + 12) * 4) as usize;
        assert_eq!(&img[inside..inside + 3], &[1.0, 0.0, 0.0]);
        assert_eq!(img[inside + 3], 0.8);
    }

    #[test]
    fn soft_coverage_and_protection_partial_blend() {
        let p = patch("g1", true);
        let binding = binding_with_coverage(&p, [1.0, 1.0, 1.0], |x, _| {
            if x == 0 {
                0.25
            } else if x == 1 {
                0.5
            } else {
                0.0
            }
        });
        let mut img = frame(64, 48, [0.0, 0.0, 0.0, 1.0]);
        apply_patches(&mut img, 64, 48, &binding).unwrap();
        let base = ((8 * 64 + 10) * 4) as usize;
        assert!((img[base] - 0.25).abs() < 1e-6);
        let base2 = ((8 * 64 + 11) * 4) as usize;
        assert!((img[base2] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn transparent_input_pixels_stay_untouched() {
        let p = patch("g1", true);
        let binding = binding_with_coverage(&p, [1.0, 0.0, 0.0], |_, _| 1.0);
        let mut img = frame(64, 48, [0.1, 0.2, 0.3, 0.0]);
        apply_patches(&mut img, 64, 48, &binding).unwrap();
        let inside = ((9 * 64 + 12) * 4) as usize;
        assert_eq!(&img[inside..inside + 4], &[0.1, 0.2, 0.3, 0.0]);
    }

    #[test]
    fn patches_apply_in_adoption_order() {
        let mut first = patch("g1", true);
        first.rect = GenerativeRect {
            x: 10,
            y: 8,
            width: 4,
            height: 4,
        };
        let mut second = patch("g2", true);
        second.rect = GenerativeRect {
            x: 10,
            y: 8,
            width: 4,
            height: 4,
        };
        let data = GenerativePatchData {
            width: 4,
            height: 4,
            samples: [0.5, 0.5, 0.5, 1.0].repeat(16).into(),
        };
        let binding = GenerativeBinding {
            segment: GenerativeSegment {
                version: GENERATIVE_SEGMENT_VERSION,
                patches: vec![first, second],
                expansion: None,
            },
            patches: vec![
                Some(GenerativePatchData {
                    width: 4,
                    height: 4,
                    samples: [1.0, 0.0, 0.0, 1.0].repeat(16).into(),
                }),
                Some(data),
            ],
            expansion: None,
            placement_valid: vec![true, true],
            expansion_placement_valid: true,
        };
        let mut img = frame(64, 48, [0.0, 0.0, 1.0, 1.0]);
        apply_patches(&mut img, 64, 48, &binding).unwrap();
        let inside = ((9 * 64 + 11) * 4) as usize;
        // 第二项覆盖第一项：结果应为灰 0.5。
        assert!((img[inside] - 0.5).abs() < 1e-6);
        assert!((img[inside + 1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn feather_blurs_coverage_edge() {
        let mut p = patch("g1", true);
        p.edge_feather = 2;
        let binding = binding_with_coverage(&p, [1.0, 1.0, 1.0], |x, y| {
            if x >= 2 && x < 6 && y >= 1 && y < 5 {
                1.0
            } else {
                0.0
            }
        });
        let mut img = frame(64, 48, [0.0, 0.0, 0.0, 1.0]);
        apply_patches(&mut img, 64, 48, &binding).unwrap();
        let edge = ((8 * 64 + 10) * 4) as usize;
        assert!(
            img[edge] > 0.0 && img[edge] < 1.0,
            "边缘应羽化为部分覆盖：{}",
            img[edge]
        );
        let center = ((11 * 64 + 13) * 4) as usize;
        assert!(img[center] > 0.5, "中心应保持较高覆盖：{}", img[center]);
    }

    #[test]
    fn disabled_patch_and_out_of_bounds_are_handled() {
        let disabled = patch("g1", false);
        let binding = GenerativeBinding {
            segment: GenerativeSegment {
                version: GENERATIVE_SEGMENT_VERSION,
                patches: vec![disabled],
                expansion: None,
            },
            patches: vec![None],
            expansion: None,
            placement_valid: vec![true],
            expansion_placement_valid: true,
        };
        let mut img = frame(64, 48, [0.2, 0.2, 0.2, 1.0]);
        apply_patches(&mut img, 64, 48, &binding).unwrap();
        let inside = ((9 * 64 + 12) * 4) as usize;
        assert_eq!(img[inside], 0.2);

        let mut too_big = patch("g2", true);
        too_big.rect = GenerativeRect {
            x: 60,
            y: 8,
            width: 8,
            height: 6,
        };
        let binding = binding_with_coverage(&too_big, [1.0, 0.0, 0.0], |_, _| 1.0);
        let mut img = frame(64, 48, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(
            apply_patches(&mut img, 64, 48, &binding).unwrap_err(),
            GenerativeError::RectOutOfBounds
        );
        // 缺少数据 fail closed
        let enabled = patch("g3", true);
        let missing = GenerativeBinding {
            segment: GenerativeSegment {
                version: GENERATIVE_SEGMENT_VERSION,
                patches: vec![enabled],
                expansion: None,
            },
            patches: vec![None],
            expansion: None,
            placement_valid: vec![true],
            expansion_placement_valid: true,
        };
        assert_eq!(
            apply_patches(&mut img, 64, 48, &missing).unwrap_err(),
            GenerativeError::MissingBinding
        );
    }

    #[test]
    fn segment_validation_and_identity_distinguish_effective_items() {
        let p = patch("g1", true);
        let segment = segment_with_patch(p.clone());
        segment.validate().unwrap();
        assert!(segment.is_effective());
        assert!(segment.references_object("obj-1"));
        let mut dup = segment.clone();
        dup.patches.push(patch("g1", false));
        assert_eq!(dup.validate().unwrap_err(), GenerativeError::PatchId);
        let mut bad_version = segment.clone();
        bad_version.version = 9;
        assert!(matches!(
            bad_version.validate().unwrap_err(),
            GenerativeError::UnsupportedSegmentVersion(9)
        ));
        let mut disabled = segment.clone();
        disabled.patches[0].enabled = false;
        assert!(!disabled.is_effective());
        assert_ne!(segment.imaging_canonical(), disabled.imaging_canonical());
        // 停用项调参不改变成像身份
        let mut tweaked = disabled.clone();
        tweaked.patches[0].blend_radius = 9;
        assert_eq!(disabled.imaging_canonical(), tweaked.imaging_canonical());
        // 但内容身份保留停用数据与开关
        assert_ne!(disabled.canonical(), tweaked.canonical());
    }

    #[test]
    fn expansion_validation_checks_empty_and_overflow() {
        let mut expansion = GenerativeExpansion {
            enabled: true,
            object_id: "obj-exp".to_string(),
            content_id: "content-exp".to_string(),
            interpretation: GENERATIVE_OBJECT_INTERPRETATION,
            left: 10,
            top: 5,
            right: 0,
            bottom: 0,
            inner_seam: 0,
            basis: basis(),
            origin: GenerativeOrigin {
                provider: "openai".to_string(),
                model: "gpt-image-2.5-sunburst".to_string(),
                request_id: String::new(),
            },
        };
        let segment = GenerativeSegment {
            version: GENERATIVE_SEGMENT_VERSION,
            patches: Vec::new(),
            expansion: Some(expansion.clone()),
        };
        segment.validate().unwrap();
        assert_eq!(expansion.final_size(), Some((74, 53)));
        expansion.left = 0;
        expansion.top = 0;
        let segment = GenerativeSegment {
            version: GENERATIVE_SEGMENT_VERSION,
            patches: Vec::new(),
            expansion: Some(expansion.clone()),
        };
        assert_eq!(
            segment.validate().unwrap_err(),
            GenerativeError::ExpansionEmpty
        );
    }
}

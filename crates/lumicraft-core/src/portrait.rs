//! V3-15 · 按人精修段：稳定条目 ID、肤质/肤色/光影三组参数与独立开关。
//!
//! 这里只描述"每个人修成什么样"的文档数据。范围对象、保护与取样引用在后续任务接入：
//! 空引用允许先存在于结构里，但中性条目不进成像身份、不查任何附件（与 C15 的槽一致）。
//! 正式入口必须用"确切方案 + 已核对附件"的窄编译入口装配，缺席或损坏都 fail closed。

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::analysis::AnalysisError;
use crate::plan::digest;

/// 文档 schema：带按人段的版本，高于自动选区 v19。
pub const PORTRAIT_DOCUMENT_SCHEMA_VERSION: u32 = 20;
/// 存档标签：只标记文档含按人精修段，显影前缀仍按基础语义计算。
pub const PORTRAIT_ENGINE_VERSION: &str = "0.21.0";
/// 段版本：字段语义变化必须递增。
pub const PORTRAIT_SEGMENT_VERSION: u32 = 1;
/// 逐人算子版本；语义变化必须递增并推进 `imaging_engine()` 归一。
pub const PORTRAIT_OPERATOR_VERSION: u32 = 1;
/// 单图按人条目上限（与人物候选上限一致）。
pub const MAX_PORTRAIT_ENTRIES: usize = 8;
/// 单条恢复笔迹的点数上限。
pub const MAX_PORTRAIT_STROKE_POINTS: usize = 512;

fn bits(value: f32) -> String {
    // 负零与正零归一，避免写法不同产生假修订。
    let value = if value == 0.0 { 0.0 } else { value };
    format!("{:08x}", value.to_bits())
}

/// 肤质：保纹理平滑。局部恢复用 `restore_strokes` 降低本项权重，不改肤色组。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureParams {
    /// 保纹理柔肤强度 0…1。
    pub smooth: f32,
}

impl TextureParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self { smooth: 0.0 }
    }

    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.smooth == 0.0
    }

    /// # Errors
    /// 非有限或越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        if self.smooth.is_finite() && (0.0..=1.0).contains(&self.smooth) {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }

    #[must_use]
    pub fn canonical(self) -> Vec<String> {
        vec![bits(self.smooth)]
    }
}

/// 肤色：均匀、减红、冷暖与脸颈协调。脸颈协调需在 2.2 明确选子区后才生效。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToneParams {
    /// 均匀肤色 0…1。
    pub even: f32,
    /// 减红 0…1。
    pub reduce_red: f32,
    /// 冷暖：-1 偏冷，+1 偏暖。
    pub cool_warm: f32,
    /// 脸颈协调 0…1。
    pub neck: f32,
}

impl ToneParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            even: 0.0,
            reduce_red: 0.0,
            cool_warm: 0.0,
            neck: 0.0,
        }
    }

    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.even == 0.0 && self.reduce_red == 0.0 && self.cool_warm == 0.0 && self.neck == 0.0
    }

    /// # Errors
    /// 任一参数非有限或越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        let ok = self.even.is_finite()
            && (0.0..=1.0).contains(&self.even)
            && self.reduce_red.is_finite()
            && (0.0..=1.0).contains(&self.reduce_red)
            && self.cool_warm.is_finite()
            && (-1.0..=1.0).contains(&self.cool_warm)
            && self.neck.is_finite()
            && (0.0..=1.0).contains(&self.neck);
        if ok {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }

    #[must_use]
    pub fn canonical(self) -> Vec<String> {
        vec![
            bits(self.even),
            bits(self.reduce_red),
            bits(self.cool_warm),
            bits(self.neck),
        ]
    }
}

/// 面部光影：眼下、油光、细小明暗，各自独立调节。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightParams {
    /// 眼下暗部软化 0…1。
    pub under_eye: f32,
    /// 油光收敛 0…1。
    pub shine: f32,
    /// 细小明暗修正 0…1。
    pub fine_light: f32,
}

impl LightParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            under_eye: 0.0,
            shine: 0.0,
            fine_light: 0.0,
        }
    }

    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.under_eye == 0.0 && self.shine == 0.0 && self.fine_light == 0.0
    }

    /// # Errors
    /// 任一参数非有限或越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        let ok = self.under_eye.is_finite()
            && (0.0..=1.0).contains(&self.under_eye)
            && self.shine.is_finite()
            && (0.0..=1.0).contains(&self.shine)
            && self.fine_light.is_finite()
            && (0.0..=1.0).contains(&self.fine_light);
        if ok {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }

    #[must_use]
    pub fn canonical(self) -> Vec<String> {
        vec![
            bits(self.under_eye),
            bits(self.shine),
            bits(self.fine_light),
        ]
    }
}

/// 一个按人精修条目。`entry_id` 在版本内稳定：同一人后续选中回到本条，
/// 识别编号与画面左右位置只用于当前候选展示，不进稳定身份。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "三个效果组开关加条目总开关是文档 schema 的稳定字段，拆成枚举会改动存档格式"
)]
pub struct PortraitEntry {
    /// 稳定编辑 ID；非空且段内唯一。
    pub entry_id: String,
    /// 期望的上游 C14 人物对象；范围替换或停用都不自动改绑。
    pub person_object_id: String,
    /// 条目总开关。
    pub enabled: bool,
    /// 肤质组开关；关保留参数值。
    #[serde(default)]
    pub texture_enabled: bool,
    /// 肤色组开关；关保留参数值。
    #[serde(default)]
    pub tone_enabled: bool,
    /// 光影组开关；关保留参数值。
    #[serde(default)]
    pub light_enabled: bool,
    #[serde(default)]
    pub texture: TextureParams,
    #[serde(default)]
    pub tone: ToneParams,
    #[serde(default)]
    pub light: LightParams,
    /// 肤质组的局部恢复笔迹（降低该项局部权重，不改肤色组）。
    #[serde(default)]
    pub restore_strokes: Vec<crate::SkinStroke>,
    /// 1.2 接：确认皮肤范围对象。空表示尚未确认，条目不产生成像效果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin_object_id: Option<String>,
    /// 1.2 接：本人保护范围对象。空表示无保护。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection_object_id: Option<String>,
    /// V3-16：五官细节、头发与妆容段。可选、带解释版本；缺省即无本次编辑。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<crate::portrait_features::PortraitFeatures>,
    /// V4-17：本条目归属的取样修复项 ID（逐人祛瑕）；同一修复项只归属一人。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blemish_repair_ids: Vec<u32>,
}

impl PortraitEntry {
    /// 新建一条中性等值条目：只带稳定 ID 与人物引用，参数全零、三组开（2.x 再调值）。
    #[must_use]
    pub fn new(entry_id: String, person_object_id: String) -> Self {
        Self {
            entry_id,
            person_object_id,
            enabled: true,
            texture_enabled: true,
            tone_enabled: true,
            light_enabled: true,
            texture: TextureParams::identity(),
            tone: ToneParams::identity(),
            light: LightParams::identity(),
            restore_strokes: Vec::new(),
            skin_object_id: None,
            protection_object_id: None,
            features: None,
            blemish_repair_ids: Vec::new(),
        }
    }

    /// 是否对画面有贡献：总开关与至少一组开关都在、且该组参数非中性。
    /// V3-16 的五官/头发/妆容段独立贡献；即使三组肤质参数全中性也算生效。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled
            && (((self.texture_enabled && !self.texture.is_neutral())
                || (self.tone_enabled && !self.tone.is_neutral())
                || (self.light_enabled && !self.light.is_neutral()))
                || self
                    .features
                    .as_ref()
                    .is_some_and(crate::portrait_features::PortraitFeatures::is_effective))
    }

    /// V3-15 三组（肤质/肤色/光影）是否生效，不含 V3-16 新段。
    #[must_use]
    pub fn skin_is_effective(&self) -> bool {
        self.enabled
            && ((self.texture_enabled && !self.texture.is_neutral())
                || (self.tone_enabled && !self.tone.is_neutral())
                || (self.light_enabled && !self.light.is_neutral()))
    }

    /// 单项复位：把指定组参数清零，其他组与开关不动。
    pub fn reset(&mut self, group: EffectGroup) {
        match group {
            EffectGroup::Texture => self.texture = TextureParams::identity(),
            EffectGroup::Tone => self.tone = ToneParams::identity(),
            EffectGroup::Light => self.light = LightParams::identity(),
        }
    }

    /// 内容身份：停用与中性条目也参与（保留参数即保留编辑意图）。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "entry".to_string(),
            self.entry_id.clone(),
            self.person_object_id.clone(),
            self.enabled.to_string(),
            self.texture_enabled.to_string(),
            self.tone_enabled.to_string(),
            self.light_enabled.to_string(),
        ];
        parts.extend(self.texture.canonical());
        parts.extend(self.tone.canonical());
        parts.extend(self.light.canonical());
        for stroke in &self.restore_strokes {
            parts.extend(stroke.canonical());
        }
        parts.push(self.skin_object_id.clone().unwrap_or_default());
        parts.push(self.protection_object_id.clone().unwrap_or_default());
        if let Some(features) = &self.features {
            parts.extend(features.canonical());
        }
        for id in &self.blemish_repair_ids {
            parts.push(format!("blemish:{id}"));
        }
        parts
    }

    /// 成像身份：只有生效条目参与；停用组的值不进身份（审阅 R5 口径）。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        if !self.is_effective() {
            return Vec::new();
        }
        let mut parts = vec![
            "entry".to_string(),
            self.entry_id.clone(),
            self.person_object_id.clone(),
        ];
        if self.texture_enabled && !self.texture.is_neutral() {
            parts.push("texture".to_string());
            parts.extend(self.texture.canonical());
            for stroke in &self.restore_strokes {
                parts.extend(stroke.canonical());
            }
        }
        if self.tone_enabled && !self.tone.is_neutral() {
            parts.push("tone".to_string());
            parts.extend(self.tone.canonical());
        }
        if self.light_enabled && !self.light.is_neutral() {
            parts.push("light".to_string());
            parts.extend(self.light.canonical());
        }
        if self.skin_is_effective() {
            parts.push(self.skin_object_id.clone().unwrap_or_default());
            parts.push(self.protection_object_id.clone().unwrap_or_default());
        }
        if let Some(features) = &self.features {
            parts.extend(features.imaging_canonical());
        }
        parts
    }
}

/// 可单独复位的一个效果组。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectGroup {
    Texture,
    Tone,
    Light,
}

/// 文档里的按人精修段。空段归一为缺段；按条目稳定 ID 定位，不按数组位置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortraitSegment {
    pub version: u32,
    pub entries: Vec<PortraitEntry>,
}

impl Default for PortraitSegment {
    fn default() -> Self {
        Self {
            version: PORTRAIT_SEGMENT_VERSION,
            entries: Vec::new(),
        }
    }
}

impl PortraitSegment {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 按稳定 ID 找条目。
    #[must_use]
    pub fn find(&self, entry_id: &str) -> Option<&PortraitEntry> {
        self.entries.iter().find(|entry| entry.entry_id == entry_id)
    }

    /// 按稳定 ID 找可变条目。
    pub fn find_mut(&mut self, entry_id: &str) -> Option<&mut PortraitEntry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.entry_id == entry_id)
    }

    /// 段校验：版本、条目数、ID 非空且唯一、人物引用非空、参数与笔迹合法。
    ///
    /// # Errors
    /// 见 [`crate::DocumentError::Portrait`]。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.version != PORTRAIT_SEGMENT_VERSION || self.entries.len() > MAX_PORTRAIT_ENTRIES {
            return Err(AnalysisError::WeightOutOfRange);
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut repair_ids = std::collections::BTreeSet::new();
        for entry in &self.entries {
            if entry.entry_id.is_empty()
                || entry.person_object_id.is_empty()
                || !ids.insert(entry.entry_id.as_str())
            {
                return Err(AnalysisError::WeightOutOfRange);
            }
            for repair_id in &entry.blemish_repair_ids {
                if *repair_id == 0 || !repair_ids.insert(*repair_id) {
                    return Err(AnalysisError::WeightOutOfRange);
                }
            }
            entry.texture.validate()?;
            entry.tone.validate()?;
            entry.light.validate()?;
            if let Some(features) = &entry.features {
                features.validate()?;
            }
            for stroke in &entry.restore_strokes {
                if stroke.points.len() > MAX_PORTRAIT_STROKE_POINTS
                    || !stroke.radius.is_finite()
                    || stroke.radius <= 0.0
                    || stroke
                        .points
                        .iter()
                        .any(|(x, y)| !x.is_finite() || !y.is_finite())
                {
                    return Err(AnalysisError::WeightOutOfRange);
                }
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        let mut text = format!("v{};", self.version);
        for entry in &self.entries {
            let _ = writeln!(text, "{}", entry.canonical().join(","));
        }
        text
    }

    /// 成像身份规范文本：只有生效条目参与；全中性时为空，沿用等效配方身份。
    #[must_use]
    pub fn imaging_canonical(&self) -> String {
        let mut text = format!("v{};", self.version);
        for entry in &self.entries {
            let parts = entry.imaging_canonical();
            if !parts.is_empty() {
                let _ = writeln!(text, "{}", parts.join(","));
            }
        }
        text
    }

    /// 是否有任何生效条目。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.entries.iter().any(PortraitEntry::is_effective)
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&[self.canonical()])
    }
}

/// 3.3：从文档段与已冻结的范围对象纯构造成像绑定（不读档库、不依赖当前编辑状态）。
///
/// 出片接纳时已把 `snapshot.range_object_ids()` 指向的范围对象冻结进票；执行时只凭
/// 冻结文档 + 冻结范围重建同一份绑定，故改参数/重开后队列仍按接纳时的解释出片。
///
/// # Errors
/// 生效条目缺范围对象或覆盖样点非法时返回错误。
pub fn binding_from_document_ranges(
    doc: &crate::EditDocument,
    ranges: &[crate::manual_mask::RangeBinding],
) -> Result<Option<PortraitBinding>, AnalysisError> {
    binding_from_segment_ranges(doc.portrait.as_ref(), ranges)
}

/// [`binding_from_document_ranges`] 的段级形式：票内冻结快照只带段，不带整份文档。
///
/// # Errors
/// 生效条目缺范围对象或覆盖样点非法时返回错误。
pub fn binding_from_segment_ranges(
    segment: Option<&PortraitSegment>,
    ranges: &[crate::manual_mask::RangeBinding],
) -> Result<Option<PortraitBinding>, AnalysisError> {
    let Some(segment) = segment else {
        return Ok(None);
    };
    let find = |id: &str| -> Option<crate::CoverageMap> {
        ranges
            .iter()
            .find(|binding| binding.object_id == id)
            .map(|binding| binding.coverage.clone())
    };
    let mut bound = Vec::new();
    for entry in &segment.entries {
        // V3-16：只有 V3-15 三组生效的条目才进 PortraitBinding；纯 V3-16 条目走 FeatureBinding。
        if !entry.skin_is_effective() {
            continue;
        }
        let skin = entry
            .skin_object_id
            .as_deref()
            .and_then(find)
            .ok_or(AnalysisError::MissingRangeObject)?;
        let protection = entry.protection_object_id.as_deref().and_then(find);
        bound.push(BoundPortraitEntry::new(entry.clone(), skin, protection)?);
    }
    if bound.is_empty() {
        return Ok(None);
    }
    Ok(Some(PortraitBinding::new(bound)))
}

// ---------- 成像绑定与求值 ----------
// 与 C15/C17 同构：档库里不可变的覆盖对象由服务按引用解析，编译入口核对源/显影/人物后
// 装成绑定；求值只消费绑定，不接触平台对象、视口或文档。预览与导出共用这里的算子。

use crate::analysis::CoverageMap;

/// 一条已核对的逐人成像输入：条目参数 + 已解析的皮肤/保护覆盖。
#[derive(Debug, Clone, PartialEq)]
pub struct BoundPortraitEntry {
    entry: PortraitEntry,
    skin: CoverageMap,
    protection: Option<CoverageMap>,
}

impl BoundPortraitEntry {
    /// 由条目与已核对覆盖封装。皮肤覆盖必填；保护可缺。
    ///
    /// # Errors
    /// 覆盖样点非法时返回错误。
    pub fn new(
        entry: PortraitEntry,
        skin: CoverageMap,
        protection: Option<CoverageMap>,
    ) -> Result<Self, AnalysisError> {
        if skin.samples().is_empty() {
            return Err(AnalysisError::SkinMaskMismatch);
        }
        Ok(Self {
            entry,
            skin,
            protection,
        })
    }

    #[must_use]
    pub const fn entry(&self) -> &PortraitEntry {
        &self.entry
    }

    /// 有效权重：皮肤覆盖 × (1 − 本人保护)。保护全处为零，人物范围外由覆盖自身为零。
    #[must_use]
    pub fn weight_at_pixel(&self, x: u32, y: u32) -> f32 {
        let skin = self.skin.weight_at_pixel(x, y);
        if skin <= 0.0 {
            return 0.0;
        }
        let protection = self
            .protection
            .as_ref()
            .map_or(0.0, |map| map.weight_at_pixel(x, y).clamp(0.0, 1.0));
        skin * (1.0 - protection)
    }

    /// 肤质有效权重：在有效权重上再应用局部恢复笔（只影响保纹理柔肤，不改肤色/光影）。
    #[must_use]
    pub fn texture_weight_at_pixel(&self, x: u32, y: u32) -> f32 {
        let base = self.weight_at_pixel(x, y);
        if base <= 0.0 || self.entry.restore_strokes.is_empty() {
            return base;
        }
        base * (1.0 - restore_factor(&self.entry.restore_strokes, x, y).clamp(0.0, 1.0))
    }
}

/// 恢复笔在某像素上的局部权重：普通笔累加恢复、擦除笔收回恢复；线性衰减。
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    reason = "源像素坐标与笔刷半径受上限约束，转 f32 足够"
)]
fn restore_factor(strokes: &[crate::SkinStroke], x: u32, y: u32) -> f32 {
    let px = x as f32 + 0.5;
    let py = y as f32 + 0.5;
    let mut restore = 0.0_f32;
    for stroke in strokes {
        if !stroke.radius.is_finite() || stroke.radius <= 0.0 || stroke.points.is_empty() {
            continue;
        }
        let radius = stroke.radius.max(1.0);
        for &(sx, sy) in &stroke.points {
            if !sx.is_finite() || !sy.is_finite() {
                continue;
            }
            let distance = (px - sx).hypot(py - sy);
            if distance >= radius {
                continue;
            }
            let alpha = (1.0 - distance / radius).clamp(0.0, 1.0);
            if stroke.erase {
                restore *= 1.0 - alpha;
            } else {
                restore += (1.0 - restore) * alpha;
            }
        }
    }
    restore.clamp(0.0, 1.0)
}

/// 已核对的逐人精修输入集合；按条目稳定 ID 顺序，与文档顺序一致。
#[derive(Debug, Clone, PartialEq)]
pub struct PortraitBinding {
    entries: Vec<BoundPortraitEntry>,
}

impl PortraitBinding {
    #[must_use]
    pub const fn new(entries: Vec<BoundPortraitEntry>) -> Self {
        Self { entries }
    }

    #[must_use]
    pub fn entries(&self) -> &[BoundPortraitEntry] {
        &self.entries
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "portrait".to_string(),
            PORTRAIT_OPERATOR_VERSION.to_string(),
        ];
        for bound in &self.entries {
            let entry = bound.entry();
            if !entry.skin_is_effective() {
                continue;
            }
            parts.extend(entry.imaging_canonical());
            parts.push(bound.skin.content_id().to_string());
            parts.push(
                bound
                    .protection
                    .as_ref()
                    .map_or_else(String::new, |map| map.content_id().to_string()),
            );
        }
        parts
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }
}

/// 把绑定内容追加到目标无关的身份，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_portrait_canonical(parts: &mut Vec<String>, binding: &PortraitBinding) {
    parts.extend(binding.canonical());
}

/// 工作线性 sRGB 亮度；与执行器和美妆算子同系数。
#[must_use]
pub fn working_luma(rgb: &[f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// 肤色 + 光影的逐像素求值（保纹理平滑在邻域块级执行，见 `apply_portrait_stage`）。
///
/// 同一投影像素可能落在多人的软覆盖内；各人按稳定顺序合成，后一人以前一人的结果为输入，
/// 在已消解归属的范围上作用。全保护／范围外精确旁路。alpha 原样传递。
#[allow(
    clippy::cast_precision_loss,
    reason = "增益系数为有界常量，f32 精度足够"
)]
pub fn mix_pixel(binding: &PortraitBinding, px: &mut [f32; 4], x: u32, y: u32) {
    if px[3] <= 0.0 {
        return;
    }
    for bound in binding.entries() {
        let entry = bound.entry();
        if !entry.skin_is_effective() {
            continue;
        }
        let weight = bound.weight_at_pixel(x, y);
        if weight <= 0.0 {
            continue;
        }
        let mut rgb = [px[0], px[1], px[2]];
        // 肤色组：均匀/减红/冷暖/脸颈按局部色度过渡，不拉向固定目标色。
        if entry.tone_enabled && !entry.tone.is_neutral() {
            let p = entry.tone;
            let luma = working_luma(&rgb);
            let chroma_r = rgb[0] - luma;
            let chroma_b = rgb[2] - luma;
            // 均匀与减红压低局部色度偏差；冷暖改色温；脸颈协调只作用于偏红区域。
            let even = p.even * weight;
            let red = p.reduce_red * weight;
            let warm = p.cool_warm * weight;
            let neck = p.neck * weight;
            rgb[0] += (-chroma_r * even - red * 0.06 + warm * 0.04 - neck * chroma_r * 0.05) * luma;
            rgb[2] += (-chroma_b * even + warm * -0.06 - neck * chroma_b * 0.05) * luma;
            rgb[1] += (-chroma_r * even * 0.1 - red * 0.02 + warm * 0.01) * luma;
        }
        // 光影组：眼下软化暗部、油光收敛高亮、细小明暗修正斑驳，保留大尺度光向。
        if entry.light_enabled && !entry.light.is_neutral() {
            let p = entry.light;
            let luma = working_luma(&rgb);
            let under_eye = p.under_eye * weight;
            let shine = p.shine * weight;
            let fine = p.fine_light * weight;
            // 暗部提亮（眼下）、高亮收敛（油光）都用渐进补偿，不动中间调大尺度层次。
            let shadow_lift = under_eye * (0.5 - luma).max(0.0) * 0.12;
            let highlight_cut = shine * (luma - 0.5).max(0.0) * 0.14;
            for channel in &mut rgb {
                *channel = (*channel + shadow_lift - highlight_cut).max(0.0);
            }
            // 细小明暗：向邻域均值收敛的残差由块级平滑提供，这里只做轻微对比收敛。
            let detail = (luma - 0.5) * fine * 0.03;
            for channel in &mut rgb {
                *channel = (*channel - detail).max(0.0);
            }
        }
        px[0] = rgb[0];
        px[1] = rgb[1];
        px[2] = rgb[2];
    }
}

// ---------- 逐版本同步的显式强度补丁（3.1） ----------
// 只携带三组有效强度；不含稳定 ID、人物 ID、范围、补擦、保护、瑕疵点与取样引用。
// 目标行须重新选人并核对部位，apply_to 只写强度，其余 photo-scope 编辑原样保留。

/// 一个只含强度的可跨图补丁。`None` 表示该组不选（保留目标原值）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortraitPatch {
    pub texture: Option<TextureParams>,
    pub tone: Option<ToneParams>,
    pub light: Option<LightParams>,
}

impl PortraitPatch {
    /// 从参考条目只抽取显式勾选的组的强度；身份与范围一律不进补丁。
    #[must_use]
    pub fn capture(entry: &PortraitEntry, texture: bool, tone: bool, light: bool) -> Self {
        Self {
            texture: texture.then_some(entry.texture),
            tone: tone.then_some(entry.tone),
            light: light.then_some(entry.light),
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.texture.is_none() && self.tone.is_none() && self.light.is_none()
    }

    /// 把选中组的强度写到目标条目；目标条目自己的 ID、人物、范围、保护、笔迹、点全部保留。
    pub fn apply_to(&self, target: &mut PortraitEntry) {
        if let Some(texture) = self.texture {
            target.texture = texture;
        }
        if let Some(tone) = self.tone {
            target.tone = tone;
        }
        if let Some(light) = self.light {
            target.light = light;
        }
    }

    /// 补丁内容身份：只含选中组的强度，供同步预检与确认凭据冻结。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec!["portrait_patch".to_string()];
        if let Some(texture) = self.texture {
            parts.push("texture".to_string());
            parts.extend(texture.canonical());
        }
        if let Some(tone) = self.tone {
            parts.push("tone".to_string());
            parts.extend(tone.canonical());
        }
        if let Some(light) = self.light {
            parts.push("light".to_string());
            parts.extend(light.canonical());
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn entry(id: &str, person: &str) -> PortraitEntry {
        PortraitEntry {
            entry_id: id.to_string(),
            person_object_id: person.to_string(),
            enabled: true,
            texture_enabled: true,
            tone_enabled: true,
            light_enabled: true,
            texture: TextureParams { smooth: 0.4 },
            tone: ToneParams::identity(),
            light: LightParams::identity(),
            restore_strokes: Vec::new(),
            skin_object_id: None,
            protection_object_id: None,
            features: None,
            blemish_repair_ids: Vec::new(),
        }
    }

    #[test]
    fn neutral_entry_does_not_enter_imaging_identity() {
        let mut neutral = entry("e1", "p1");
        neutral.texture = TextureParams::identity();
        let segment = PortraitSegment {
            version: PORTRAIT_SEGMENT_VERSION,
            entries: vec![neutral],
        };
        assert!(segment.validate().is_ok());
        assert!(!segment.is_effective());
        // 中性段与空段的成像身份一致（都只带版本前缀）。
        assert_eq!(
            segment.imaging_canonical(),
            PortraitSegment::default().imaging_canonical()
        );
        // 但内容身份不同，保留编辑意图。
        assert_ne!(segment.canonical(), PortraitSegment::default().canonical());
    }

    #[test]
    fn stable_id_and_single_group_reset() {
        let mut segment = PortraitSegment {
            version: PORTRAIT_SEGMENT_VERSION,
            entries: vec![entry("e1", "p1"), entry("e2", "p2")],
        };
        assert!(segment.validate().is_ok());
        assert_eq!(segment.find("e2").unwrap().person_object_id, "p2");
        let first = segment.find_mut("e1").unwrap();
        first.tone = ToneParams {
            even: 0.3,
            reduce_red: 0.2,
            cool_warm: -0.1,
            neck: 0.5,
        };
        first.reset(EffectGroup::Tone);
        assert!(first.tone.is_neutral());
        // 肤质组未受复位影响。
        assert_eq!(first.texture.smooth, 0.4);
    }

    #[test]
    fn rejects_duplicate_id_and_out_of_range() {
        let segment = PortraitSegment {
            version: PORTRAIT_SEGMENT_VERSION,
            entries: vec![entry("same", "p1"), entry("same", "p2")],
        };
        assert!(segment.validate().is_err());
        let mut bad = entry("e1", "p1");
        bad.texture.smooth = 1.5;
        let segment = PortraitSegment {
            version: PORTRAIT_SEGMENT_VERSION,
            entries: vec![bad],
        };
        assert!(segment.validate().is_err());
    }

    fn full_coverage() -> crate::analysis::CoverageMap {
        let key = crate::analysis::AnalysisRequestKey {
            source_hex: "aa".to_string(),
            develop_key: "dev".to_string(),
            source_size: (16, 16),
            result_type: "portrait.coverage.v1".to_string(),
            provider_version: "probe".to_string(),
            spec_version: 1,
        };
        crate::analysis::CoverageMap::new(
            key,
            1,
            1,
            crate::analysis::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 16,
                y1: 16,
            },
            vec![1.0].into(),
        )
        .unwrap()
    }

    fn bound_with(
        entry: PortraitEntry,
        protection: Option<crate::analysis::CoverageMap>,
    ) -> PortraitBinding {
        PortraitBinding::new(vec![
            BoundPortraitEntry::new(entry, full_coverage(), protection).unwrap(),
        ])
    }

    #[test]
    fn protection_zeroes_effective_weight() {
        let mut entry = entry("e1", "p1");
        entry.tone = ToneParams {
            even: 0.8,
            ..ToneParams::identity()
        };
        let binding = bound_with(entry, Some(full_coverage()));
        let mut px = [0.4, 0.5, 0.6, 1.0];
        let before = px;
        crate::portrait::mix_pixel(&binding, &mut px, 8, 8);
        assert_eq!(px, before, "全保护位置必须精确旁路");
    }

    #[test]
    fn tone_and_light_change_pixels_within_coverage() {
        let mut entry = entry("e1", "p1");
        entry.tone = ToneParams {
            reduce_red: 1.0,
            ..ToneParams::identity()
        };
        entry.light = LightParams {
            under_eye: 1.0,
            ..LightParams::identity()
        };
        let binding = bound_with(entry, None);
        let mut px = [0.6, 0.3, 0.2, 1.0];
        crate::portrait::mix_pixel(&binding, &mut px, 8, 8);
        assert!(px[0] < 0.6, "减红应压低红通道");
        assert!(px[1] > 0.3, "暗部提亮应抬高暗通道");
        // 范围外精确旁路。
        let mut outside = [0.6, 0.3, 0.2, 1.0];
        let before = outside;
        crate::portrait::mix_pixel(&binding, &mut outside, 20, 20);
        assert_eq!(outside, before);
    }

    #[test]
    fn imaging_identity_tracks_effective_params_only() {
        let base = entry("e1", "p1");
        let mut changed = base.clone();
        changed.texture.smooth = 0.5;
        let b0 = bound_with(base, None);
        let b1 = bound_with(changed, None);
        assert_ne!(b0.identity(), b1.identity(), "生效参数必须改变成像身份");
        // 停用条目不进成像身份：与全中性条目的一致。
        let mut neutral = entry("e1", "p1");
        neutral.texture = TextureParams::identity();
        neutral.tone = ToneParams::identity();
        let bn = bound_with(neutral, None);
        let mut disabled = b1.entries()[0].entry().clone();
        disabled.enabled = false;
        let bd = bound_with(disabled, None);
        assert_eq!(bn.identity(), bd.identity(), "停用条目与全中性条目身份一致");
    }

    #[test]
    fn sync_patch_carries_only_selected_intensity() {
        let mut reference = entry("src-entry", "src-person");
        reference.tone = ToneParams {
            reduce_red: 0.7,
            ..ToneParams::identity()
        };
        reference.skin_object_id = Some("src-skin-object".to_string());
        reference.protection_object_id = Some("src-protect-object".to_string());
        let patch = PortraitPatch::capture(&reference, false, true, false);
        assert!(patch.texture.is_none() && patch.light.is_none());
        // 补丁里没有源身份、范围或保护的字节。
        let canonical = patch.canonical().join(";");
        assert!(!canonical.contains("src-entry"));
        assert!(!canonical.contains("src-person"));
        assert!(!canonical.contains("src-skin-object"));
        assert!(!canonical.contains("src-protect-object"));

        // 应用到目标条目：只改选中组，目标自己的身份/范围/保护/笔迹保留。
        let mut target = entry("dst-entry", "dst-person");
        target.skin_object_id = Some("dst-skin-object".to_string());
        target.protection_object_id = Some("dst-protect-object".to_string());
        patch.apply_to(&mut target);
        assert_eq!(target.tone.reduce_red, 0.7);
        assert_eq!(target.texture.smooth, 0.4, "未选组保留目标原值");
        assert_eq!(target.entry_id, "dst-entry");
        assert_eq!(target.person_object_id, "dst-person");
        assert_eq!(target.skin_object_id.as_deref(), Some("dst-skin-object"));
        assert_eq!(
            target.protection_object_id.as_deref(),
            Some("dst-protect-object")
        );
    }
}

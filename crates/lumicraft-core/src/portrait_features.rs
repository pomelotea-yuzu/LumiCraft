//! V3-16 · 五官细节、头发与妆容段：稳定项 ID、左右侧、三组各自参数与开关。
//!
//! 只描述"每个人每个部位修成什么样"的文档数据，挂在 V3-15 [`crate::PortraitEntry`]
//! 之下作为可选段。范围对象、保护与取样引用只存 ID，由服务按稳定条目解析；空引用
//! 允许先存在于结构里，但中性项不进成像身份、不查任何附件（与 portrait 段同构）。
//! 正式入口必须用"确切方案 + 已核对附件"的窄编译入口装配，缺席或损坏都 fail closed。

use serde::{Deserialize, Serialize};

use crate::analysis::AnalysisError;
use crate::plan::digest;

/// 文档 schema：五官细节、头发与妆容段，高于按人精修 v20。
pub const FEATURES_DOCUMENT_SCHEMA_VERSION: u32 = 21;
/// 存档标签：标记文档含五官/头发/妆容段，成像引擎归一口径见 `imaging_engine()`。
pub const FEATURES_ENGINE_VERSION: &str = "0.22.0";
/// 段版本：字段语义变化必须递增。
pub const FEATURES_SEGMENT_VERSION: u32 = 1;
/// 逐部位算子版本；语义变化必须递增并推进 `imaging_engine()` 归一。
pub const FEATURES_OPERATOR_VERSION: u32 = 1;
/// 单条目内每个部位族（左眼/右眼/唇/牙/发/眉/眼影/腮红/唇妆）的项数上限。
pub const MAX_FEATURE_ITEMS_PER_FAMILY: usize = 4;

fn bits(value: f32) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    format!("{:08x}", value.to_bits())
}

fn unit(value: f32) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

fn signed(value: f32) -> bool {
    value.is_finite() && (-1.0..=1.0).contains(&value)
}

// ---------- 五官：眼 ----------

/// 一只眼的参数。左右以人物自身为准；翻转只改显示，不交换两侧参数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EyeParams {
    /// 眼白提亮 0…1：向低色度收敛并软肩轻提亮度。
    pub whiten: f32,
    /// 眼白减偏 0…1：压低局部色偏，保护虹膜与瞳孔。
    pub reduce_cast: f32,
    /// 虹膜细节 0…1：对有效区域内细节残差作受限增强。
    pub iris_detail: f32,
    /// 眼神光 0…1：只提升已确认的真实高光。
    pub sparkle: f32,
}

impl EyeParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            whiten: 0.0,
            reduce_cast: 0.0,
            iris_detail: 0.0,
            sparkle: 0.0,
        }
    }
    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.whiten == 0.0
            && self.reduce_cast == 0.0
            && self.iris_detail == 0.0
            && self.sparkle == 0.0
    }
    /// # Errors
    /// 任一参数非有限或越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        if unit(self.whiten)
            && unit(self.reduce_cast)
            && unit(self.iris_detail)
            && unit(self.sparkle)
        {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }
    #[must_use]
    pub fn canonical(self) -> Vec<String> {
        vec![
            bits(self.whiten),
            bits(self.reduce_cast),
            bits(self.iris_detail),
            bits(self.sparkle),
        ]
    }
}

// ---------- 五官：唇、牙 ----------

/// 唇的参数：轻调色相与饱和度、唇纹细节残差增减。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LipParams {
    /// 唇色相偏移 -1…1。
    pub hue: f32,
    /// 唇饱和度偏移 -1…1。
    pub saturation: f32,
    /// 唇纹 -1…1：正向增强细节残差、负向柔化，零保留自然唇纹。
    pub wrinkle: f32,
}

impl LipParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            hue: 0.0,
            saturation: 0.0,
            wrinkle: 0.0,
        }
    }
    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.hue == 0.0 && self.saturation == 0.0 && self.wrinkle == 0.0
    }
    /// # Errors
    /// 任一参数非有限或越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        if signed(self.hue) && signed(self.saturation) && signed(self.wrinkle) {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }
    #[must_use]
    pub fn canonical(self) -> Vec<String> {
        vec![bits(self.hue), bits(self.saturation), bits(self.wrinkle)]
    }
}

/// 牙齿参数：减偏与提亮分别控制。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeethParams {
    /// 减偏（降黄）0…1。
    pub reduce_cast: f32,
    /// 提亮 0…1。
    pub whiten: f32,
}

impl TeethParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            reduce_cast: 0.0,
            whiten: 0.0,
        }
    }
    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.reduce_cast == 0.0 && self.whiten == 0.0
    }
    /// # Errors
    /// 任一参数非有限或越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        if unit(self.reduce_cast) && unit(self.whiten) {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }
    #[must_use]
    pub fn canonical(self) -> Vec<String> {
        vec![bits(self.reduce_cast), bits(self.whiten)]
    }
}

// ---------- 头发 ----------

/// 头发参数：发色混入与沿现有发丝亮部的光泽提亮。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HairParams {
    /// 发色强度 0…1：按颜色目标软混入并保留亮度层次。
    pub tint: f32,
    /// 光泽 0…1：沿发丝亮部受限提亮，发丝间隙保持原背景。
    pub gloss: f32,
}

impl HairParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            tint: 0.0,
            gloss: 0.0,
        }
    }
    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.tint == 0.0 && self.gloss == 0.0
    }
    /// # Errors
    /// 任一参数非有限或越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        if unit(self.tint) && unit(self.gloss) {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }
    #[must_use]
    pub fn canonical(self) -> Vec<String> {
        vec![bits(self.tint), bits(self.gloss)]
    }
}

// ---------- 妆容 ----------

/// 妆容部位：眉色、眼影、腮红、唇妆，各自独立选色与不透明度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum CosmeticPart {
    Brow,
    EyeShadow,
    Blush,
    Lipstick,
}

impl CosmeticPart {
    #[must_use]
    pub const fn all() -> [Self; 4] {
        [Self::Brow, Self::EyeShadow, Self::Blush, Self::Lipstick]
    }
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Brow => "brow",
            Self::EyeShadow => "eyeshadow",
            Self::Blush => "blush",
            Self::Lipstick => "lipstick",
        }
    }
    /// 执行顺序：眉→眼影→腮红→唇妆。
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Brow => 0,
            Self::EyeShadow => 1,
            Self::Blush => 2,
            Self::Lipstick => 3,
        }
    }
}

/// 妆容参数：线性工作 RGB 目标色 + 不透明度。色域余量不足时沿混色方向减小幅度。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CosmeticParams {
    /// 线性工作 RGB 目标色（各分量 0…4），求值按当前像素亮度归一。
    pub color: [f32; 3],
    /// 不透明度 0…1。
    pub opacity: f32,
}

impl Default for CosmeticParams {
    fn default() -> Self {
        Self::identity()
    }
}

impl CosmeticParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            color: [1.0, 1.0, 1.0],
            opacity: 0.0,
        }
    }
    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.opacity == 0.0
    }
    /// # Errors
    /// 颜色分量或透明度非有限/越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        let color_ok = self
            .color
            .iter()
            .all(|c| c.is_finite() && (0.0..=4.0).contains(c));
        if color_ok && unit(self.opacity) {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }
    #[must_use]
    pub fn canonical(self) -> Vec<String> {
        let mut parts = vec!["cosmetic".to_string()];
        for component in self.color {
            parts.push(bits(component));
        }
        parts.push(bits(self.opacity));
        parts
    }
}

// ---------- 部位族：稳定项 ID + 左右侧 + 开关 + 范围引用 ----------

/// 左右侧：以人物自身为准；翻转只改显示，不交换参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum EyeSide {
    Left,
    Right,
}

impl EyeSide {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// 一个可独立启用/复位/对照的部位项。
///
/// `item_id` 在条目内稳定：左右眼、唇、牙、发、眉、眼影、腮红、唇妆各占一项。
/// `range_object_id` 为空表示待设置（可正常预览/出片，旁路该项）；已确认但附件缺失
/// 才 fail closed。`enabled` 为假保留设置、只旁路效果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureItem<T> {
    /// 稳定项 ID，条目内唯一。
    pub item_id: String,
    /// 部位启用开关；关保留参数值。
    pub enabled: bool,
    /// 已确认的部位范围对象；空为待设置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_object_id: Option<String>,
    /// 本人保护范围对象；空表示无保护。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection_object_id: Option<String>,
    pub params: T,
}

impl<T> FeatureItem<T>
where
    T: Copy + Default,
{
    /// 新建一项中性、启用、待设置范围的部位项。
    #[must_use]
    pub fn new(item_id: String) -> Self {
        Self {
            item_id,
            enabled: true,
            range_object_id: None,
            protection_object_id: None,
            params: T::default(),
        }
    }
}

/// 五官族：左右眼各自、唇、牙。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FacialFeatures {
    /// 该人物的左眼（自身左右）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_eye: Option<FeatureItem<EyeParams>>,
    /// 该人物的右眼。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_eye: Option<FeatureItem<EyeParams>>,
    /// 唇（唇色+唇纹）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lips: Option<FeatureItem<LipParams>>,
    /// 牙齿（减偏+提亮）；闭嘴时可留待设置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teeth: Option<FeatureItem<TeethParams>>,
}

/// 头发族。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HairFeatures {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hair: Option<FeatureItem<HairParams>>,
}

/// 妆容族：四项各自颜色/不透明度/范围。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CosmeticFeatures {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brow: Option<FeatureItem<CosmeticParams>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eyeshadow: Option<FeatureItem<CosmeticParams>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blush: Option<FeatureItem<CosmeticParams>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lipstick: Option<FeatureItem<CosmeticParams>>,
}

impl CosmeticFeatures {
    /// 按部位取可变项引用。
    #[must_use]
    pub fn get_mut(&mut self, part: CosmeticPart) -> &mut Option<FeatureItem<CosmeticParams>> {
        match part {
            CosmeticPart::Brow => &mut self.brow,
            CosmeticPart::EyeShadow => &mut self.eyeshadow,
            CosmeticPart::Blush => &mut self.blush,
            CosmeticPart::Lipstick => &mut self.lipstick,
        }
    }
    /// 按部位取项引用。
    #[must_use]
    pub fn get(&self, part: CosmeticPart) -> Option<&FeatureItem<CosmeticParams>> {
        match part {
            CosmeticPart::Brow => self.brow.as_ref(),
            CosmeticPart::EyeShadow => self.eyeshadow.as_ref(),
            CosmeticPart::Blush => self.blush.as_ref(),
            CosmeticPart::Lipstick => self.lipstick.as_ref(),
        }
    }
}

/// 挂在单条 V3-15 条目下的五官/头发/妆容数据。`None` 等价无本次编辑。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortraitFeatures {
    /// 解释版本：字段语义或算子语义变化时递增。
    pub version: u32,
    /// 本次三组各自的总开关（关保留设置）。
    #[serde(default)]
    pub facial_enabled: bool,
    #[serde(default)]
    pub hair_enabled: bool,
    #[serde(default)]
    pub cosmetic_enabled: bool,
    #[serde(default)]
    pub facial: FacialFeatures,
    #[serde(default)]
    pub hair: HairFeatures,
    #[serde(default)]
    pub cosmetic: CosmeticFeatures,
}

impl Default for PortraitFeatures {
    fn default() -> Self {
        Self {
            version: FEATURES_SEGMENT_VERSION,
            facial_enabled: true,
            hair_enabled: true,
            cosmetic_enabled: true,
            facial: FacialFeatures::default(),
            hair: HairFeatures::default(),
            cosmetic: CosmeticFeatures::default(),
        }
    }
}

impl PortraitFeatures {
    /// 是否有任何生效项：对应组开关开、项启用、参数非中性。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        let facial = self.facial_enabled
            && [
                self.facial
                    .left_eye
                    .as_ref()
                    .map(|i| i.enabled && !i.params.is_neutral()),
                self.facial
                    .right_eye
                    .as_ref()
                    .map(|i| i.enabled && !i.params.is_neutral()),
                self.facial
                    .lips
                    .as_ref()
                    .map(|i| i.enabled && !i.params.is_neutral()),
                self.facial
                    .teeth
                    .as_ref()
                    .map(|i| i.enabled && !i.params.is_neutral()),
            ]
            .into_iter()
            .flatten()
            .any(std::convert::identity);
        let hair = self.hair_enabled
            && self
                .hair
                .hair
                .as_ref()
                .is_some_and(|item| item.enabled && !item.params.is_neutral());
        let cosmetic = self.cosmetic_enabled
            && CosmeticPart::all().into_iter().any(|part| {
                self.cosmetic
                    .get(part)
                    .is_some_and(|item| item.enabled && !item.params.is_neutral())
            });
        facial || hair || cosmetic
    }

    /// 校验：版本、项数、ID 唯一且非空、参数合法。
    ///
    /// # Errors
    /// 版本不符、项超上限、ID 重复或参数越界时返回错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.version != FEATURES_SEGMENT_VERSION {
            return Err(AnalysisError::WeightOutOfRange);
        }
        let mut left = 0usize;
        let mut right = 0usize;
        let mut ids: Vec<String> = Vec::new();
        let mut check = |id: &str, params_ok: bool| -> Result<(), AnalysisError> {
            if id.is_empty() || !params_ok {
                return Err(AnalysisError::WeightOutOfRange);
            }
            ids.push(id.to_string());
            Ok(())
        };
        if let Some(item) = &self.facial.left_eye {
            check(&item.item_id, item.params.validate().is_ok())?;
            left += 1;
        }
        if let Some(item) = &self.facial.right_eye {
            check(&item.item_id, item.params.validate().is_ok())?;
            right += 1;
        }
        if let Some(item) = &self.facial.lips {
            check(&item.item_id, item.params.validate().is_ok())?;
            left += 1;
        }
        if let Some(item) = &self.facial.teeth {
            check(&item.item_id, item.params.validate().is_ok())?;
            left += 1;
        }
        if let Some(item) = &self.hair.hair {
            check(&item.item_id, item.params.validate().is_ok())?;
        }
        for part in CosmeticPart::all() {
            if let Some(item) = self.cosmetic.get(part) {
                check(&item.item_id, item.params.validate().is_ok())?;
            }
        }
        let total_items = ids.len();
        let unique: std::collections::BTreeSet<String> = ids.into_iter().collect();
        if unique.len() != total_items {
            return Err(AnalysisError::WeightOutOfRange);
        }
        if left > MAX_FEATURE_ITEMS_PER_FAMILY || right > MAX_FEATURE_ITEMS_PER_FAMILY {
            return Err(AnalysisError::WeightOutOfRange);
        }
        Ok(())
    }

    /// 内容身份：停用与中性项也参与（保留编辑意图）。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "features".to_string(),
            self.version.to_string(),
            self.facial_enabled.to_string(),
            self.hair_enabled.to_string(),
            self.cosmetic_enabled.to_string(),
        ];
        Self::push_item(&mut parts, "left_eye", self.facial.left_eye.as_ref());
        Self::push_item(&mut parts, "right_eye", self.facial.right_eye.as_ref());
        Self::push_item(&mut parts, "lips", self.facial.lips.as_ref());
        Self::push_item(&mut parts, "teeth", self.facial.teeth.as_ref());
        Self::push_item(&mut parts, "hair", self.hair.hair.as_ref());
        for part in CosmeticPart::all() {
            Self::push_item(&mut parts, part.label(), self.cosmetic.get(part));
        }
        parts
    }

    fn push_item<T: CanonicalParams>(
        parts: &mut Vec<String>,
        label: &str,
        item: Option<&FeatureItem<T>>,
    ) {
        let Some(item) = item else { return };
        parts.push(label.to_string());
        parts.push(item.item_id.clone());
        parts.push(item.enabled.to_string());
        parts.extend(item.params.canonical());
        parts.push(item.range_object_id.clone().unwrap_or_default());
        parts.push(item.protection_object_id.clone().unwrap_or_default());
    }

    /// 成像身份：只有生效组的生效项参与；停用项的值不进身份。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        if !self.is_effective() {
            return Vec::new();
        }
        let mut parts = vec![
            "features".to_string(),
            FEATURES_OPERATOR_VERSION.to_string(),
        ];
        if self.facial_enabled {
            Self::push_imaging(&mut parts, "left_eye", self.facial.left_eye.as_ref());
            Self::push_imaging(&mut parts, "right_eye", self.facial.right_eye.as_ref());
            Self::push_imaging(&mut parts, "lips", self.facial.lips.as_ref());
            Self::push_imaging(&mut parts, "teeth", self.facial.teeth.as_ref());
        }
        if self.hair_enabled {
            Self::push_imaging(&mut parts, "hair", self.hair.hair.as_ref());
        }
        if self.cosmetic_enabled {
            for part in CosmeticPart::all() {
                Self::push_imaging(&mut parts, part.label(), self.cosmetic.get(part));
            }
        }
        parts
    }

    fn push_imaging<T: CanonicalParams>(
        parts: &mut Vec<String>,
        label: &str,
        item: Option<&FeatureItem<T>>,
    ) {
        let Some(item) = item else { return };
        if !item.enabled || item.params.is_neutral() {
            return;
        }
        parts.push(label.to_string());
        parts.push(item.item_id.clone());
        parts.extend(item.params.canonical());
        parts.push(item.range_object_id.clone().unwrap_or_default());
        parts.push(item.protection_object_id.clone().unwrap_or_default());
    }

    /// 该段实际用到的全部范围对象 ID（生效项才需要，随快照解析）。
    #[must_use]
    pub fn range_object_ids(&self) -> Vec<&str> {
        let mut refs: Vec<&dyn RangeRefs> = Vec::new();
        if self.facial_enabled {
            if let Some(item) = &self.facial.left_eye {
                refs.push(item);
            }
            if let Some(item) = &self.facial.right_eye {
                refs.push(item);
            }
            if let Some(item) = &self.facial.lips {
                refs.push(item);
            }
            if let Some(item) = &self.facial.teeth {
                refs.push(item);
            }
        }
        if self.hair_enabled
            && let Some(item) = &self.hair.hair
        {
            refs.push(item);
        }
        if self.cosmetic_enabled {
            for part in CosmeticPart::all() {
                if let Some(item) = self.cosmetic.get(part) {
                    refs.push(item);
                }
            }
        }
        let mut ids = Vec::new();
        for item in refs {
            ids.extend(item.range_refs());
        }
        ids
    }

    /// 参数复位：按部位族标签把某项恢复中性参数，保留范围/保护/开关。
    pub fn reset(&mut self, label: &str) {
        match label {
            "left_eye" => {
                if let Some(item) = &mut self.facial.left_eye {
                    item.params = EyeParams::identity();
                }
            }
            "right_eye" => {
                if let Some(item) = &mut self.facial.right_eye {
                    item.params = EyeParams::identity();
                }
            }
            "lips" => {
                if let Some(item) = &mut self.facial.lips {
                    item.params = LipParams::identity();
                }
            }
            "teeth" => {
                if let Some(item) = &mut self.facial.teeth {
                    item.params = TeethParams::identity();
                }
            }
            "hair" => {
                if let Some(item) = &mut self.hair.hair {
                    item.params = HairParams::identity();
                }
            }
            "brow" | "eyeshadow" | "blush" | "lipstick" => {
                let part = match label {
                    "brow" => CosmeticPart::Brow,
                    "eyeshadow" => CosmeticPart::EyeShadow,
                    "blush" => CosmeticPart::Blush,
                    _ => CosmeticPart::Lipstick,
                };
                if let Some(item) = self.cosmetic.get_mut(part) {
                    item.params = CosmeticParams::identity();
                }
            }
            _ => {}
        }
    }
}

/// 参数族共用的身份与中性判定。
pub trait CanonicalParams: Copy {
    fn is_neutral(self) -> bool;
    fn canonical(self) -> Vec<String>;
}

macro_rules! impl_canonical_params {
    ($t:ty) => {
        impl CanonicalParams for $t {
            fn is_neutral(self) -> bool {
                <$t>::is_neutral(self)
            }
            fn canonical(self) -> Vec<String> {
                <$t>::canonical(self)
            }
        }
    };
}

impl_canonical_params!(EyeParams);
impl_canonical_params!(LipParams);
impl_canonical_params!(TeethParams);
impl_canonical_params!(HairParams);
impl_canonical_params!(CosmeticParams);

/// 范围引用集合：生效项用来收集待核对的对象 ID。
pub trait RangeRefs {
    fn range_refs(&self) -> Vec<&str>;
}

impl<T> RangeRefs for FeatureItem<T> {
    fn range_refs(&self) -> Vec<&str> {
        let mut ids = Vec::new();
        if let Some(id) = self.range_object_id.as_deref() {
            ids.push(id);
        }
        if let Some(id) = self.protection_object_id.as_deref() {
            ids.push(id);
        }
        ids
    }
}

// ---------- 冻结绑定（从文档 + 冻结范围纯构造，不读档库） ----------

use crate::analysis::CoverageMap;

/// 一处已核对的部位成像输入：稳定项标签 + 参数 + 已解析的范围/保护覆盖。
#[derive(Debug, Clone, PartialEq)]
pub struct BoundFeature {
    pub label: String,
    pub item_id: String,
    pub params: FeatureValues,
    range: CoverageMap,
    protection: Option<CoverageMap>,
}

/// 绑定里统一携带的参数值，避免泛型。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FeatureValues {
    Eye(EyeParams),
    Lip(LipParams),
    Teeth(TeethParams),
    Hair(HairParams),
    Cosmetic(CosmeticPart, CosmeticParams),
}

impl FeatureValues {
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        match self {
            Self::Eye(p) => p.is_neutral(),
            Self::Lip(p) => p.is_neutral(),
            Self::Teeth(p) => p.is_neutral(),
            Self::Hair(p) => p.is_neutral(),
            Self::Cosmetic(_, p) => p.is_neutral(),
        }
    }
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        match self {
            Self::Eye(p) => p.canonical(),
            Self::Lip(p) => p.canonical(),
            Self::Teeth(p) => p.canonical(),
            Self::Hair(p) => p.canonical(),
            Self::Cosmetic(part, p) => {
                let mut parts = vec![part.label().to_string()];
                parts.extend(p.canonical());
                parts
            }
        }
    }
}

impl BoundFeature {
    /// 有效权重：范围覆盖 × (1 − 本人保护)。范围外由覆盖自身为零。
    #[must_use]
    pub fn weight_at_pixel(&self, x: u32, y: u32) -> f32 {
        let range = self.range.weight_at_pixel(x, y);
        if range <= 0.0 {
            return 0.0;
        }
        let protection = self
            .protection
            .as_ref()
            .map_or(0.0, |map| map.weight_at_pixel(x, y).clamp(0.0, 1.0));
        range * (1.0 - protection)
    }
    #[must_use]
    pub const fn range(&self) -> &CoverageMap {
        &self.range
    }
}

/// 一条已核对的五官/头发/妆容输入集合；顺序即求值顺序。
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureBinding {
    items: Vec<BoundFeature>,
}

impl FeatureBinding {
    #[must_use]
    pub const fn new(items: Vec<BoundFeature>) -> Self {
        Self { items }
    }
    #[must_use]
    pub fn items(&self) -> &[BoundFeature] {
        &self.items
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "features".to_string(),
            FEATURES_OPERATOR_VERSION.to_string(),
        ];
        for item in &self.items {
            if item.params.is_neutral() {
                continue;
            }
            parts.push(item.label.clone());
            parts.push(item.item_id.clone());
            parts.extend(item.params.canonical());
            parts.push(item.range.content_id().to_string());
            parts.push(
                item.protection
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

/// 从冻结段与冻结范围构造绑定（不读档库、不依赖当前编辑状态）。
///
/// 生效项缺范围对象、覆盖样点非法时 fail closed；待设置（范围 ID 为空）的生效项
/// 不进绑定——设计上待设置可正常预览/出片，但只有真正生效且已确认的项才求值。
///
/// # Errors
/// 生效项缺对象或覆盖样点非法时返回错误。
pub fn binding_from_features_ranges(
    features: Option<&PortraitFeatures>,
    ranges: &[crate::manual_mask::RangeBinding],
) -> Result<Option<FeatureBinding>, AnalysisError> {
    let Some(features) = features else {
        return Ok(None);
    };
    if !features.is_effective() {
        return Ok(None);
    }
    let find = |id: &str| -> Option<CoverageMap> {
        ranges
            .iter()
            .find(|binding| binding.object_id == id)
            .map(|binding| binding.coverage.clone())
    };
    let mut items = Vec::new();
    let push = |label: &str,
                item: &dyn BoundItem,
                values: FeatureValues,
                items: &mut Vec<BoundFeature>|
     -> Result<(), AnalysisError> {
        if !item.enabled() || values.is_neutral() {
            return Ok(());
        }
        let Some(range_id) = item.range_id() else {
            return Ok(()); // 待设置：不进绑定，正常旁路
        };
        let range = find(range_id).ok_or(AnalysisError::MissingRangeObject)?;
        if range.samples().is_empty() {
            return Err(AnalysisError::RangeObjectMismatch);
        }
        // 已确认的保护对象缺失也必须 fail closed（设计 §5），不能静默当无保护。
        let protection = item
            .protection_id()
            .map(|id| find(id).ok_or(AnalysisError::MissingRangeObject))
            .transpose()?;
        if let Some(protection) = &protection
            && protection.samples().is_empty()
        {
            return Err(AnalysisError::RangeObjectMismatch);
        }
        items.push(BoundFeature {
            label: label.to_string(),
            item_id: item.item_id().to_string(),
            params: values,
            range,
            protection,
        });
        Ok(())
    };
    if features.facial_enabled {
        if let Some(item) = &features.facial.left_eye {
            push(
                "left_eye",
                item,
                FeatureValues::Eye(item.params),
                &mut items,
            )?;
        }
        if let Some(item) = &features.facial.right_eye {
            push(
                "right_eye",
                item,
                FeatureValues::Eye(item.params),
                &mut items,
            )?;
        }
        if let Some(item) = &features.facial.lips {
            push("lips", item, FeatureValues::Lip(item.params), &mut items)?;
        }
        if let Some(item) = &features.facial.teeth {
            push("teeth", item, FeatureValues::Teeth(item.params), &mut items)?;
        }
    }
    if features.hair_enabled
        && let Some(item) = &features.hair.hair
    {
        push("hair", item, FeatureValues::Hair(item.params), &mut items)?;
    }
    if features.cosmetic_enabled {
        for part in CosmeticPart::all() {
            if let Some(item) = features.cosmetic.get(part) {
                push(
                    part.label(),
                    item,
                    FeatureValues::Cosmetic(part, item.params),
                    &mut items,
                )?;
            }
        }
    }
    if items.is_empty() {
        return Ok(None);
    }
    Ok(Some(FeatureBinding::new(items)))
}

/// 绑定构造用的项读取接口（消除泛型闭包的类型分歧）。
pub trait BoundItem {
    fn enabled(&self) -> bool;
    fn item_id(&self) -> &str;
    fn range_id(&self) -> Option<&str>;
    fn protection_id(&self) -> Option<&str>;
}

impl<T> BoundItem for FeatureItem<T> {
    fn enabled(&self) -> bool {
        self.enabled
    }
    fn item_id(&self) -> &str {
        &self.item_id
    }
    fn range_id(&self) -> Option<&str> {
        self.range_object_id.as_deref()
    }
    fn protection_id(&self) -> Option<&str> {
        self.protection_object_id.as_deref()
    }
}

/// 从整条按人段的每个条目派生 unified 五官/头发/妆容绑定。
///
/// 供 core 编译入口从快照 + 已传入范围自派生，无需服务层改动编译入口签名。
/// 各条目按稳定 ID 顺序合并，求值顺序与单条目一致。
///
/// # Errors
/// 任一生效项缺范围对象或覆盖样点非法时返回错误（fail closed）。
pub fn binding_from_portrait_features(
    segment: Option<&crate::PortraitSegment>,
    ranges: &[crate::manual_mask::RangeBinding],
) -> Result<Option<FeatureBinding>, AnalysisError> {
    let Some(segment) = segment else {
        return Ok(None);
    };
    let mut merged: Option<FeatureBinding> = None;
    for entry in &segment.entries {
        let Some(features) = &entry.features else {
            continue;
        };
        let Some(binding) = binding_from_features_ranges(Some(features), ranges)? else {
            continue;
        };
        match &mut merged {
            Some(all) => {
                let mut items = binding.items().to_vec();
                all.append(&mut items);
            }
            None => merged = Some(binding),
        }
    }
    Ok(merged)
}

impl FeatureBinding {
    /// 合并另一批部位项到本绑定（顺序追加，用于多条目汇总）。
    pub fn append(&mut self, items: &mut Vec<BoundFeature>) {
        self.items.append(items);
    }
}

/// 把五官/头发/妆容绑定身份追加到目标无关的身份，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_features_canonical(parts: &mut Vec<String>, binding: &FeatureBinding) {
    parts.extend(binding.canonical());
}

// ---------- 逐像素求值（预览与导出共用） ----------

/// 工作线性 sRGB 亮度；与 portrait/makeup 算子同系数。
#[must_use]
pub fn working_luma(rgb: &[f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn mix_toward_chroma(rgb: &mut [f32; 3], luma: f32, chroma: [f32; 3], amount: f32) {
    for (channel, target) in rgb.iter_mut().zip(chroma) {
        *channel = (*channel + (target * luma - *channel) * amount).max(0.0);
    }
}

/// 五官、头发、妆容的逐像素求值。顺序：五官 → 头发 → 妆容（眉/眼影/腮红/唇妆）。
///
/// 虹膜与唇纹的细节残差由块级阶段在有效邻域提供（见 `neighborhood::apply_features_stage`，
/// 与肤质同源的扩大边缘）；此函数只做逐像素的颜色/亮度/细节残差应用。保护区域、
/// 范围外与 alpha 保持输入不变；零值、停用、待设置项直接旁路。
#[allow(
    clippy::cast_precision_loss,
    reason = "增益系数为有界常量，f32 精度足够"
)]
pub fn mix_pixel(binding: &FeatureBinding, px: &mut [f32; 4], x: u32, y: u32) {
    if px[3] <= 0.0 {
        return;
    }
    for item in binding.items() {
        let weight = item.weight_at_pixel(x, y);
        if weight <= 0.0 {
            continue;
        }
        let mut rgb = [px[0], px[1], px[2]];
        match item.params {
            FeatureValues::Eye(p) => {
                if p.whiten > 0.0 || p.reduce_cast > 0.0 {
                    let luma = working_luma(&rgb);
                    let cast = p.reduce_cast * weight;
                    let whiten = p.whiten * weight;
                    // 眼白减偏：压低色度偏差；提亮：软肩轻提、向低色度收敛。
                    let cr = rgb[0] - luma;
                    let cb = rgb[2] - luma;
                    rgb[0] += -cr * cast * 0.5;
                    rgb[2] += -cb * cast * 0.5;
                    rgb[1] += -(cr + cb) * cast * 0.1;
                    let soft = (0.85 - luma).max(0.0) * whiten * 0.10;
                    for channel in &mut rgb {
                        *channel += soft;
                    }
                }
                // 虹膜细节与眼神光在块级阶段按残差/高光应用；这里保留占位以便顺序一致。
            }
            FeatureValues::Lip(p) => {
                if p.hue != 0.0 || p.saturation != 0.0 {
                    let luma = working_luma(&rgb);
                    let hue = p.hue * weight;
                    let sat = p.saturation * weight;
                    // 色相：在 R/B 通道间做有界轮换；饱和：拉离亮度。
                    let r = rgb[0];
                    rgb[0] = (r + (rgb[2] - r) * hue * 0.5).max(0.0);
                    rgb[2] = (rgb[2] + (r - rgb[2]) * hue * 0.5).max(0.0);
                    for channel in &mut rgb {
                        *channel = (*channel + (*channel - luma) * sat * 0.4).max(0.0);
                    }
                }
                // 唇纹残差在块级阶段应用。
            }
            FeatureValues::Teeth(p) => {
                if p.reduce_cast > 0.0 {
                    let cast = p.reduce_cast * weight;
                    // 减偏（降黄）：压低红相对绿的比例，保留梯度。
                    rgb[0] = (rgb[0] - rgb[0] * cast * 0.08).max(0.0);
                }
                if p.whiten > 0.0 {
                    let luma = working_luma(&rgb);
                    let lift = (0.92 - luma).max(0.0) * p.whiten * weight * 0.12;
                    for channel in &mut rgb {
                        *channel += lift;
                    }
                }
            }
            FeatureValues::Hair(p) => {
                if p.tint > 0.0 {
                    // 发色：按亮度归一目标色软混入（目标色由绑定阶段统一，默认暖棕基准）。
                    let luma = working_luma(&rgb);
                    let chroma = [1.35_f32, 0.82, 0.55];
                    mix_toward_chroma(&mut rgb, luma, chroma, p.tint * weight * 0.5);
                }
                if p.gloss > 0.0 {
                    let luma = working_luma(&rgb);
                    let gloss = (luma - 0.55).max(0.0) * p.gloss * weight * 0.20;
                    for channel in &mut rgb {
                        *channel = (*channel + gloss).min(1.5);
                    }
                }
            }
            FeatureValues::Cosmetic(_, p) => {
                if p.opacity > 0.0 {
                    let luma = working_luma(&rgb);
                    // 妆容：按当前像素亮度归一目标色，只混色度、保纹理与明暗。
                    let amount = p.opacity * weight;
                    mix_toward_chroma(&mut rgb, luma, p.color, amount);
                }
            }
        }
        px[0] = rgb[0];
        px[1] = rgb[1];
        px[2] = rgb[2];
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn eye() -> FeatureItem<EyeParams> {
        let mut item = FeatureItem::new("eye-left".to_string());
        item.params = EyeParams {
            whiten: 0.5,
            ..EyeParams::identity()
        };
        item
    }

    #[test]
    fn neutral_features_do_not_enter_imaging_identity() {
        let features = PortraitFeatures::default();
        assert!(!features.is_effective());
        assert_eq!(features.imaging_canonical(), Vec::<String>::new());
        assert!(!features.canonical().is_empty(), "中性也要保留内容身份");
    }

    #[test]
    fn effective_item_and_group_gate() {
        let mut features = PortraitFeatures::default();
        features.facial.left_eye = Some(eye());
        assert!(features.is_effective());
        features.facial_enabled = false;
        assert!(!features.is_effective(), "组开关关闭后不生效");
    }

    #[test]
    fn reset_keeps_range_but_clears_params() {
        let mut features = PortraitFeatures::default();
        let mut item = eye();
        item.range_object_id = Some("range-1".to_string());
        features.facial.left_eye = Some(item);
        features.reset("left_eye");
        let item = features.facial.left_eye.as_ref().unwrap();
        assert!(item.params.is_neutral());
        assert_eq!(item.range_object_id.as_deref(), Some("range-1"));
    }

    #[test]
    fn validate_rejects_bad_ids_and_params() {
        let mut features = PortraitFeatures::default();
        let mut a = eye();
        a.item_id = "dup".to_string();
        features.facial.left_eye = Some(a);
        let mut b = eye();
        b.item_id = "dup".to_string();
        features.facial.right_eye = Some(b);
        assert!(features.validate().is_err(), "重名 ID 应拒绝");
        features.facial.right_eye = None;
        features.facial.left_eye.as_mut().unwrap().params.whiten = 2.0;
        assert!(features.validate().is_err(), "越界参数应拒绝");
    }

    #[test]
    fn binding_pending_item_is_skipped() {
        let features = PortraitFeatures {
            facial: FacialFeatures {
                left_eye: Some(eye()), // 生效但无范围：待设置
                ..FacialFeatures::default()
            },
            ..PortraitFeatures::default()
        };
        let binding = binding_from_features_ranges(Some(&features), &[]).unwrap();
        assert!(binding.is_none(), "待设置项不进绑定");
    }

    #[test]
    fn cosmetic_order_is_stable() {
        let parts = CosmeticPart::all();
        assert_eq!(parts[0], CosmeticPart::Brow);
        assert_eq!(parts[3], CosmeticPart::Lipstick);
        assert_eq!(parts[1].index(), 1);
    }

    fn coverage(id: &str, value: f32) -> crate::manual_mask::RangeBinding {
        let key = crate::analysis::AnalysisRequestKey {
            source_hex: "aa".to_string(),
            develop_key: "dev".to_string(),
            source_size: (16, 16),
            result_type: "features.coverage.v1".to_string(),
            provider_version: "probe".to_string(),
            spec_version: 1,
        };
        let map = crate::analysis::CoverageMap::new(
            key,
            1,
            1,
            crate::analysis::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 16,
                y1: 16,
            },
            vec![value].into(),
        )
        .unwrap();
        crate::manual_mask::RangeBinding {
            object_id: id.to_string(),
            coverage: map,
        }
    }

    fn bound(values: FeatureValues, range_id: &str, protection: Option<&str>) -> FeatureBinding {
        let ranges = [coverage(range_id, 1.0)];
        if let Some(p) = protection {
            let ranges2 = [coverage(range_id, 1.0), coverage(p, 1.0)];
            return binding_from_features_ranges(
                Some(&features_with(values, range_id, Some(p))),
                &ranges2,
            )
            .unwrap()
            .unwrap();
        }
        binding_from_features_ranges(Some(&features_with(values, range_id, None)), &ranges)
            .unwrap()
            .unwrap()
    }

    fn features_with(
        values: FeatureValues,
        range_id: &str,
        protection: Option<&str>,
    ) -> PortraitFeatures {
        let mut f = PortraitFeatures::default();
        match values {
            FeatureValues::Eye(p) => {
                f.facial.left_eye = Some(FeatureItem {
                    item_id: "eye".to_string(),
                    enabled: true,
                    range_object_id: Some(range_id.to_string()),
                    protection_object_id: protection.map(str::to_string),
                    params: p,
                });
            }
            FeatureValues::Lip(p) => {
                f.facial.lips = Some(FeatureItem {
                    item_id: "lip".to_string(),
                    enabled: true,
                    range_object_id: Some(range_id.to_string()),
                    protection_object_id: protection.map(str::to_string),
                    params: p,
                });
            }
            _ => {}
        }
        f
    }

    #[test]
    fn binding_missing_confirmed_object_fails_closed() {
        let mut f = PortraitFeatures::default();
        let mut item = eye();
        item.range_object_id = Some("confirmed-range".to_string());
        f.facial.left_eye = Some(item);
        // 生效项有范围引用但表里没有对应对象 → fail closed。
        assert!(binding_from_features_ranges(Some(&f), &[]).is_err());
    }

    #[test]
    fn eye_whiten_changes_pixels_within_range() {
        let binding = bound(
            FeatureValues::Eye(EyeParams {
                whiten: 1.0,
                ..EyeParams::identity()
            }),
            "r",
            None,
        );
        let mut px = [0.5, 0.5, 0.5, 1.0];
        let before = px;
        mix_pixel(&binding, &mut px, 8, 8);
        assert!(px[0] > before[0], "眼白提亮应抬高亮度");
        let mut outside = [0.5, 0.5, 0.5, 1.0];
        let outside_before = outside;
        mix_pixel(&binding, &mut outside, 20, 20);
        assert_eq!(outside, outside_before, "范围外必须精确旁路");
    }

    #[test]
    fn protection_zeroes_effect() {
        let binding = bound(
            FeatureValues::Eye(EyeParams {
                whiten: 1.0,
                ..EyeParams::identity()
            }),
            "r",
            Some("protect"),
        );
        let mut px = [0.5, 0.5, 0.5, 1.0];
        let before = px;
        mix_pixel(&binding, &mut px, 8, 8);
        assert_eq!(px, before, "全保护位置必须精确旁路");
    }

    #[test]
    fn missing_confirmed_protection_fails_closed() {
        let mut f = PortraitFeatures::default();
        let mut item = eye();
        item.range_object_id = Some("confirmed-range".to_string());
        item.protection_object_id = Some("lost-protection".to_string());
        f.facial.left_eye = Some(item);
        // 范围存在但保护对象缺失 → 整项不可求值（成片受阻）。
        let ranges = [coverage("confirmed-range", 1.0)];
        assert!(binding_from_features_ranges(Some(&f), &ranges).is_err());
    }

    #[test]
    fn imaging_identity_tracks_effective_params() {
        let a = bound(
            FeatureValues::Eye(EyeParams {
                whiten: 0.3,
                ..EyeParams::identity()
            }),
            "r",
            None,
        );
        let b = bound(
            FeatureValues::Eye(EyeParams {
                whiten: 0.7,
                ..EyeParams::identity()
            }),
            "r",
            None,
        );
        assert_ne!(a.identity(), b.identity(), "生效参数必须改变成像身份");
    }
}

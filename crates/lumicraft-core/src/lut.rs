//! C13 · 单段 3D LUT 步骤：规范立方表、已验证绑定与像素算子。
//!
//! 算子只做一件事：在曲线之后、颜色混合之前，把工作线性 RGB 编码成归一化 sRGB 码值，
//! 在码值域做三线性查表，解码回线性域后按强度混合。表本身由 I/O 层从候选文件解码成
//! 规范 `f32`，core 不打开文件、不认路径、不认扩展名。
//!
//! 数值边界：输入 RGB 先验有限；有限但越出 `[0,1]³` 的整组 RGB 旁路，保留工作高光；
//! 查表、解码与混合各自校验有限性，失败向上返回，绝不产出"看起来正常"的帧。

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::color::{srgb_decode, srgb_encode};
use crate::composite::LutCube;
use crate::external::InputLease;

/// 规范二进制的格式标签；与原文本、标题、路径和原字节摘要无关。
pub const LOCAL_LUT_CANONICAL_TAG: &str = "lumicraft.lut.cube.v1";
/// 规范二进制的布局版本；布局变化即换标签内容摘要。
pub const LOCAL_LUT_CANONICAL_VERSION: u32 = 1;
/// 默认成像解释：归一化 SDR sRGB 色域 + sRGB 传递曲线的单段 3D 表。
pub const LOCAL_LUT_INTERPRETATION: &str = "style.lut.srgb.v1";
/// V3-09：sRGB 色域 + 线性传递（无曲线，直接对线性光查表）。
pub const LUT_INTERPRETATION_SRGB_LINEAR: &str = "style.lut.srgb_linear.v1";
/// V3-09：Display P3 色域 + sRGB 传递曲线。
pub const LUT_INTERPRETATION_P3_SRGB: &str = "style.lut.p3_srgb.v1";
/// 全部受支持的 LUT 输入解释，顺序即界面呈现顺序。
pub const LUT_INTERPRETATIONS: [&str; 3] = [
    LOCAL_LUT_INTERPRETATION,
    LUT_INTERPRETATION_SRGB_LINEAR,
    LUT_INTERPRETATION_P3_SRGB,
];

/// 判断一个解释标识是否受支持。
#[must_use]
pub fn is_supported_interpretation(interpretation: &str) -> bool {
    LUT_INTERPRETATIONS.contains(&interpretation)
}

/// 一个解释的可读标签（给面板显示输入条件）。
#[must_use]
pub fn interpretation_label(interpretation: &str) -> &'static str {
    match interpretation {
        LOCAL_LUT_INTERPRETATION => "sRGB 色域 · sRGB 曲线 · 0–1",
        LUT_INTERPRETATION_SRGB_LINEAR => "sRGB 色域 · 线性",
        LUT_INTERPRETATION_P3_SRGB => "Display P3 色域 · sRGB 曲线",
        _ => "未知解释",
    }
}

/// sRGB 线性 ↔ Display P3 线性 的 3×3 适配矩阵（D65, Bradford）。
/// 标准色度换算常量，工作像素经它往返到 P3 查表域；不是第三方实现。
const SRGB_TO_P3: [[f32; 3]; 3] = [
    [0.822_462_1, 0.177_538, 0.0],
    [0.033_194_2, 0.966_805_8, 0.0],
    [0.017_082_7, 0.072_397_4, 0.910_519_9],
];
const P3_TO_SRGB: [[f32; 3]; 3] = [
    [1.224_940_1, -0.224_940_1, 0.0],
    [-0.042_056_9, 1.042_056_9, 0.0],
    [-0.019_637_6, -0.078_636_1, 1.098_273_6],
];

fn apply_matrix(rgb: &[f32; 3], m: &[[f32; 3]; 3]) -> [f32; 3] {
    [
        m[0][0] * rgb[0] + m[0][1] * rgb[1] + m[0][2] * rgb[2],
        m[1][0] * rgb[0] + m[1][1] * rgb[1] + m[1][2] * rgb[2],
        m[2][0] * rgb[0] + m[2][1] * rgb[1] + m[2][2] * rgb[2],
    ]
}

/// 算子语义版本；默认 sRGB 分支语义不变，新解释由 `interpretation` 字符串区分身份。
pub const LOCAL_LUT_OPERATOR_VERSION: u32 = 1;
/// 强度上限（百分比整数）。
pub const LOCAL_LUT_MAX_STRENGTH: u8 = 100;
/// 规范内容摘要的十六进制长度（SHA-256）。
pub const LOCAL_LUT_SHA256_LEN: usize = 64;

/// 单 LUT 步骤的失败分类。稳定码不含用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LutError {
    /// 强度越出 `1..=100`（零强度不编步骤）。
    InvalidStrength,
    /// 解释标识不是本构建支持的那一个。
    UnsupportedInterpretation,
    /// 内容摘要格式非法（不是 64 位小写十六进制）。
    InvalidDigest,
    /// 文档引用与附件的规范内容或解释不一致。
    ReferenceMismatch,
    /// 文档引用了非零强度却没有交来附件。
    MissingBinding,
    /// 输入 RGB 含非有限值。
    NonFiniteInput,
    /// 查表结果非有限。
    NonFiniteLookup,
    /// 解码结果非有限（有限码值也可能在幂运算里溢出）。
    NonFiniteDecode,
    /// 混合结果非有限。
    NonFiniteBlend,
    /// 规范二进制头不合法。
    InvalidCanonicalHeader,
    /// 规范二进制的维长越界。
    InvalidCanonicalSize,
    /// 规范二进制的样点长度与维长不符。
    InvalidCanonicalLength,
    /// 规范二进制含非有限样点。
    NonFiniteSample,
    /// 有序栈段版本未知。
    UnsupportedStackVersion,
    /// 条目 ID 为零或超限。
    InvalidEntryId,
    /// 段内条目 ID 重复。
    DuplicateEntryId,
    /// 条目数超过单版本上限。
    TooManyEntries,
}

impl fmt::Display for LutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = match self {
            Self::InvalidStrength => "lut.invalid_strength",
            Self::UnsupportedInterpretation => "lut.unsupported_interpretation",
            Self::InvalidDigest => "lut.invalid_digest",
            Self::ReferenceMismatch => "lut.reference_mismatch",
            Self::MissingBinding => "lut.missing_binding",
            Self::NonFiniteInput => "lut.non_finite_input",
            Self::NonFiniteLookup => "lut.non_finite_lookup",
            Self::NonFiniteDecode => "lut.non_finite_decode",
            Self::NonFiniteBlend => "lut.non_finite_blend",
            Self::InvalidCanonicalHeader => "lut.invalid_canonical_header",
            Self::InvalidCanonicalSize => "lut.invalid_canonical_size",
            Self::InvalidCanonicalLength => "lut.invalid_canonical_length",
            Self::NonFiniteSample => "lut.non_finite_sample",
            Self::UnsupportedStackVersion => "lut.stack_unsupported_version",
            Self::InvalidEntryId => "lut.invalid_entry_id",
            Self::DuplicateEntryId => "lut.duplicate_entry_id",
            Self::TooManyEntries => "lut.too_many_entries",
        };
        write!(f, "{code}")
    }
}

impl std::error::Error for LutError {}

/// 编辑文档里的本地 LUT 槽：只有引用、解释与强度，没有名称、路径、像素或租约。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalLutRef {
    /// 规范二进制内容的 SHA-256（小写十六进制）。
    pub content_sha256: String,
    /// 成像解释标识。
    pub interpretation: String,
    /// 混合强度，百分比整数 `0..=100`。
    pub strength_percent: u8,
    /// V3-11：作用范围。None 为整张照片；Some 为同版本手动蒙版的稳定 ID，
    /// LUT 混合量 = 强度 × 该蒙版最终权重。缺省沿用旧档的整图语义。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_id: Option<crate::manual_mask::MaskId>,
}

impl LocalLutRef {
    /// 构造并校验一个槽。
    ///
    /// # Errors
    ///
    /// 摘要格式非法、解释不受支持或强度越界。
    pub fn new(
        content_sha256: impl Into<String>,
        interpretation: impl Into<String>,
        strength_percent: u8,
    ) -> Result<Self, LutError> {
        let reference = Self {
            content_sha256: content_sha256.into(),
            interpretation: interpretation.into(),
            strength_percent,
            mask_id: None,
        };
        reference.validate()?;
        Ok(reference)
    }

    /// V3-11：把整图 LUT 槽限定到同版本的一个手动蒙版。绑定靠稳定 ID。
    #[must_use]
    pub fn with_mask(mut self, mask_id: crate::manual_mask::MaskId) -> Self {
        self.mask_id = Some(mask_id);
        self
    }

    /// V3-11/R4：清掉蒙版范围，回到整图作用（跨照片同步/预设只携带全图 LUT）。
    #[must_use]
    pub fn with_no_mask(mut self) -> Self {
        self.mask_id = None;
        self
    }

    /// 校验摘要格式、解释与强度范围。
    ///
    /// # Errors
    ///
    /// 见 [`LutError`]。
    pub fn validate(&self) -> Result<(), LutError> {
        if !is_sha256_hex(&self.content_sha256) {
            return Err(LutError::InvalidDigest);
        }
        if !is_supported_interpretation(&self.interpretation) {
            return Err(LutError::UnsupportedInterpretation);
        }
        if self.strength_percent > LOCAL_LUT_MAX_STRENGTH {
            return Err(LutError::InvalidStrength);
        }
        Ok(())
    }

    /// 是否需要绑定资源并编成算子步骤（零强度保留选择但不编步骤）。
    #[must_use]
    pub const fn is_effective(&self) -> bool {
        self.strength_percent > 0
    }

    /// 文档内容身份的规范文本。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "local_lut".to_string(),
            "content".to_string(),
            self.content_sha256.clone(),
            "interpretation".to_string(),
            self.interpretation.clone(),
            "strength".to_string(),
            self.strength_percent.to_string(),
            // V3-11：作用范围进内容身份（改名/换表/同强度换范围都可区分）。
            "scope".to_string(),
            self.mask_id
                .map_or_else(|| "full".to_string(), |id| format!("mask:{id}")),
        ]
    }
}

fn is_sha256_hex(text: &str) -> bool {
    text.len() == LOCAL_LUT_SHA256_LEN
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

// ── V4-13：有序多 LUT 栈 ──────────────────────────────────────────────────────

/// 有序栈段版本。
pub const LUT_STACK_SEGMENT_VERSION: u32 = 1;
/// 有序栈算子版本：并入每项成像身份；语义变化必须升此版本。
pub const LUT_STACK_OPERATOR_VERSION: u32 = 1;
/// 单个版本最多保存的 LUT 条目数。
pub const LUT_STACK_MAX_ENTRIES: usize = 16;

/// 有序栈中的一条 LUT：稳定条目 ID、表内容、解释、强度、启停与作用范围。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LutStackEntry {
    /// 版本内稳定条目 ID（>=1，段内唯一）。
    pub id: u32,
    pub content_sha256: String,
    pub interpretation: String,
    pub strength_percent: u8,
    /// 停用保留表、强度与范围，但不贡献颜色也不要求资源可用。
    #[serde(default = "default_entry_enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_id: Option<crate::manual_mask::MaskId>,
}

const fn default_entry_enabled() -> bool {
    true
}

impl LutStackEntry {
    /// 构造并校验一条栈条目。
    ///
    /// # Errors
    ///
    /// 见 [`LutError`]。
    pub fn new(
        id: u32,
        content_sha256: impl Into<String>,
        interpretation: impl Into<String>,
        strength_percent: u8,
    ) -> Result<Self, LutError> {
        let entry = Self {
            id,
            content_sha256: content_sha256.into(),
            interpretation: interpretation.into(),
            strength_percent,
            enabled: true,
            mask_id: None,
        };
        entry.validate()?;
        Ok(entry)
    }

    /// 从旧单槽引用生成条目（迁移用；调用方分配 ID）。
    ///
    /// # Errors
    ///
    /// 见 [`LutError`]。
    pub fn from_reference(id: u32, reference: &LocalLutRef) -> Result<Self, LutError> {
        let entry = Self {
            id,
            content_sha256: reference.content_sha256.clone(),
            interpretation: reference.interpretation.clone(),
            strength_percent: reference.strength_percent,
            enabled: true,
            mask_id: reference.mask_id,
        };
        entry.validate()?;
        Ok(entry)
    }

    /// 当前条目对应的引用视图（强度、解释与范围）。
    #[must_use]
    pub fn reference(&self) -> LocalLutRef {
        LocalLutRef {
            content_sha256: self.content_sha256.clone(),
            interpretation: self.interpretation.clone(),
            strength_percent: self.strength_percent,
            mask_id: self.mask_id,
        }
    }

    /// 校验 ID、摘要、解释、强度与范围 ID。
    ///
    /// # Errors
    ///
    /// 见 [`LutError`]。
    pub fn validate(&self) -> Result<(), LutError> {
        if self.id == 0 {
            return Err(LutError::InvalidEntryId);
        }
        self.reference().validate()
    }

    /// 是否可能贡献颜色（启用且非零强度；蒙版是否有效由编译期判）。
    #[must_use]
    pub const fn is_effective(&self) -> bool {
        self.enabled && self.strength_percent > 0
    }

    /// 存档内容身份：包含条目 ID、启停与全部字段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut out = vec![
            "lut_entry".to_string(),
            format!("id:{}", self.id),
            format!("enabled:{}", u8::from(self.enabled)),
        ];
        out.extend(self.reference().canonical());
        out
    }
}

/// 有序 LUT 栈段：数组顺序即执行顺序，组内连续执行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LutStackSegment {
    pub version: u32,
    pub entries: Vec<LutStackEntry>,
}

impl LutStackSegment {
    /// 从单条旧槽迁移为一段（保持实际位置由首次写栈的锚点决定）。
    ///
    /// # Errors
    ///
    /// 引用本身不合法。
    pub fn from_legacy(reference: &LocalLutRef) -> Result<Self, LutError> {
        Ok(Self {
            version: LUT_STACK_SEGMENT_VERSION,
            entries: vec![LutStackEntry::from_reference(1, reference)?],
        })
    }

    /// 校验段版本、条目数、ID 唯一与逐条字段。
    ///
    /// # Errors
    ///
    /// 见 [`LutError`]。
    pub fn validate(&self) -> Result<(), LutError> {
        if self.version != LUT_STACK_SEGMENT_VERSION {
            return Err(LutError::UnsupportedStackVersion);
        }
        if self.entries.len() > LUT_STACK_MAX_ENTRIES {
            return Err(LutError::TooManyEntries);
        }
        let mut seen = std::collections::HashSet::with_capacity(self.entries.len());
        for entry in &self.entries {
            entry.validate()?;
            if !seen.insert(entry.id) {
                return Err(LutError::DuplicateEntryId);
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 段内下一个未占用的条目 ID（不回收已删 ID，避免控件身份复用）。
    #[must_use]
    pub fn next_entry_id(&self) -> u32 {
        self.entries
            .iter()
            .map(|entry| entry.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// 存档内容身份：完整有序状态（含停用与零强度条目）。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut out = vec![
            "lut_stack".to_string(),
            format!("version:{}", self.version),
            "operator".to_string(),
            LUT_STACK_OPERATOR_VERSION.to_string(),
        ];
        for entry in &self.entries {
            out.extend(entry.canonical());
        }
        out
    }
}

#[derive(Debug)]
struct VerifiedLutInner {
    cube: Arc<LutCube>,
    content_sha256: String,
    interpretation: String,
    lease: Option<Arc<InputLease>>,
}

/// 一份已核验的表：规范立方表、预计算摘要与租约由同一个持有者共享。
///
/// 准备、计划与票据只克隆这个持有者；准备者离场不会让执行独占的表提前退租，
/// 最后一个持有者退出才归还额度。
#[derive(Debug, Clone)]
pub struct VerifiedLut {
    inner: Arc<VerifiedLutInner>,
}

impl VerifiedLut {
    /// 封装一份已核验的表。摘要与解释由 I/O／服务按规范字节流算出后交进来。
    ///
    /// # Errors
    ///
    /// 摘要格式非法或解释不受支持。
    pub fn new(
        cube: Arc<LutCube>,
        content_sha256: impl Into<String>,
        interpretation: impl Into<String>,
        lease: Option<Arc<InputLease>>,
    ) -> Result<Self, LutError> {
        let content_sha256 = content_sha256.into();
        let interpretation = interpretation.into();
        if !is_sha256_hex(&content_sha256) {
            return Err(LutError::InvalidDigest);
        }
        if !is_supported_interpretation(&interpretation) {
            return Err(LutError::UnsupportedInterpretation);
        }
        Ok(Self {
            inner: Arc::new(VerifiedLutInner {
                cube,
                content_sha256,
                interpretation,
                lease,
            }),
        })
    }

    /// 规范立方表。
    #[must_use]
    pub fn cube(&self) -> &Arc<LutCube> {
        &self.inner.cube
    }

    /// 规范内容摘要。
    #[must_use]
    pub fn content_sha256(&self) -> &str {
        &self.inner.content_sha256
    }

    /// 成像解释标识。
    #[must_use]
    pub fn interpretation(&self) -> &str {
        &self.inner.interpretation
    }

    /// 当前持有者是否仍带着租约（准备者离场后票内持有者仍应持有）。
    #[must_use]
    pub fn holds_lease(&self) -> bool {
        self.inner.lease.is_some()
    }

    /// 与文档引用比对：规范内容与解释必须逐字段相等。
    ///
    /// # Errors
    ///
    /// [`LutError::ReferenceMismatch`]。
    pub fn matches(&self, reference: &LocalLutRef) -> Result<(), LutError> {
        if self.content_sha256() != reference.content_sha256
            || self.interpretation() != reference.interpretation
        {
            return Err(LutError::ReferenceMismatch);
        }
        Ok(())
    }
}

impl PartialEq for VerifiedLut {
    fn eq(&self, other: &Self) -> bool {
        // 摘要覆盖规范内容，解释覆盖成像语义：两者相等即同一份绑定。
        self.content_sha256() == other.content_sha256()
            && self.interpretation() == other.interpretation()
    }
}

/// LUT 的作用范围：整张照片，或同版本一个手动蒙版按最终权重混合。
#[derive(Debug, Clone)]
pub struct LutScope {
    pub(crate) masks: crate::manual_mask::CompiledMasks,
    pub(crate) mask_index: usize,
    pub(crate) mask_id: crate::manual_mask::MaskId,
}

impl PartialEq for LutScope {
    fn eq(&self, other: &Self) -> bool {
        // 范围身份只看蒙版 ID 与实际参与求值的蒙版内容；求值器含运行时绑定，
        // 其身份已由 CompiledMasks 的段内容在配方身份里表达。
        self.mask_id == other.mask_id && self.mask_index == other.mask_index
    }
}

/// 一次已核对的单 LUT 步骤：表 + 强度 + 作用范围。
#[derive(Debug, Clone, PartialEq)]
pub struct LocalLutBinding {
    lut: VerifiedLut,
    strength_percent: u8,
    /// V3-11：None 为整图（旧语义）；Some 为按蒙版权重混合。
    scope: Option<LutScope>,
}

impl LocalLutBinding {
    /// 构造步骤绑定（整图作用范围）。零强度不编步骤，因此这里直接拒绝。
    ///
    /// # Errors
    ///
    /// [`LutError::InvalidStrength`]。
    pub fn new(lut: VerifiedLut, strength_percent: u8) -> Result<Self, LutError> {
        if strength_percent == 0 || strength_percent > LOCAL_LUT_MAX_STRENGTH {
            return Err(LutError::InvalidStrength);
        }
        Ok(Self {
            lut,
            strength_percent,
            scope: None,
        })
    }

    /// V3-11：把 LUT 步骤限定到一个手动蒙版。混合量 = 强度 × 该蒙版最终权重。
    #[must_use]
    pub fn with_scope(mut self, scope: LutScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// 已核验的表持有者。
    #[must_use]
    pub const fn lut(&self) -> &VerifiedLut {
        &self.lut
    }

    /// 混合强度（百分比整数）。
    #[must_use]
    pub const fn strength_percent(&self) -> u8 {
        self.strength_percent
    }

    /// 是否整图作用域（未绑定手动蒙版）；绑定蒙版时需要逐像素掩码，GPU 后端暂不接。
    #[must_use]
    pub const fn is_full_scope(&self) -> bool {
        self.scope.is_none()
    }

    /// 进入成像／计划身份的规范文本：算子版本、解释、规范内容与强度。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "local_lut".to_string(),
            "operator".to_string(),
            LOCAL_LUT_OPERATOR_VERSION.to_string(),
            "interpretation".to_string(),
            self.lut.interpretation().to_string(),
            "content".to_string(),
            self.lut.content_sha256().to_string(),
            "strength".to_string(),
            self.strength_percent.to_string(),
            // V3-11：作用范围进成像身份（同表同强度换范围也算变更）。
            "scope".to_string(),
            self.scope.as_ref().map_or_else(
                || "full".to_string(),
                |scope| format!("mask:{}", scope.mask_id),
            ),
        ]
    }

    /// 整图施加单 LUT（旧语义，逐字节不变）。
    ///
    /// # Errors
    ///
    /// 输入、查表、解码或混合出现非有限值时返回对应分类。
    pub fn apply(&self, rgb: &mut [f32; 3]) -> Result<(), LutError> {
        self.apply_with_weight(rgb, 1.0)
    }

    /// V3-11：在源网格 S 的像素中心施加单 LUT。绑定蒙版时混合量按该蒙版最终权重缩放；
    /// 权重 ≤0 时完全旁路（可跳过读表），蒙版损坏（broken）时整步旁路。
    ///
    /// # Errors
    ///
    /// 同 [`Self::apply`]。
    #[allow(
        clippy::cast_precision_loss,
        reason = "像素索引远小于 2^24，u32→f32 精确"
    )]
    pub fn apply_at(&self, rgb: &mut [f32; 3], sx: u32, sy: u32) -> Result<(), LutError> {
        let weight = match &self.scope {
            None => 1.0,
            Some(scope) => {
                if scope.masks.is_empty()
                    || scope
                        .masks
                        .iter()
                        .nth(scope.mask_index)
                        .is_some_and(crate::manual_mask::CompiledMask::is_broken)
                {
                    return Ok(());
                }
                scope
                    .masks
                    .weight_at(scope.mask_index, sx as f32 + 0.5, sy as f32 + 0.5)
                    .clamp(0.0, 1.0)
            }
        };
        if weight <= 0.0 {
            return Ok(());
        }
        self.apply_with_weight(rgb, weight)
    }

    /// 在共享接缝上施加单 LUT：编码 → 三线性查表 → 解码 → 线性域混合。
    fn apply_with_weight(&self, rgb: &mut [f32; 3], weight: f32) -> Result<(), LutError> {
        if rgb.iter().any(|value| !value.is_finite()) {
            return Err(LutError::NonFiniteInput);
        }
        // 只有有限 RGB 越出 [0,1]³ 才整组旁路：工作高光不能被这一步剪掉。
        if rgb.iter().any(|value| !(0.0..=1.0).contains(value)) {
            return Ok(());
        }
        // V3-09：默认 sRGB 解释走原路径（逐字节不变）；新解释由 interpretation 区分。
        match self.lut.interpretation() {
            LUT_INTERPRETATION_SRGB_LINEAR => self.apply_in(rgb, |v| *v, |c| *c, weight),
            LUT_INTERPRETATION_P3_SRGB => {
                // 工作线性 sRGB → P3 线性 → sRGB 曲线编码 → 查表；回程反向。
                self.apply_in(
                    rgb,
                    |v| {
                        let p3 = apply_matrix(v, &SRGB_TO_P3);
                        [
                            encode_pinned(p3[0]).clamp(0.0, 1.0),
                            encode_pinned(p3[1]).clamp(0.0, 1.0),
                            encode_pinned(p3[2]).clamp(0.0, 1.0),
                        ]
                    },
                    |c| {
                        let p3 = [
                            decode_pinned(c[0]),
                            decode_pinned(c[1]),
                            decode_pinned(c[2]),
                        ];
                        apply_matrix(&p3, &P3_TO_SRGB)
                    },
                    weight,
                )
            }
            _ => self.apply_in(rgb, default_encode, default_decode, weight),
        }
    }

    /// 按给定的「工作线性 → 查表码值」与「查表码值 → 工作线性」函数施加单槽。
    fn apply_in<E, D>(
        &self,
        rgb: &mut [f32; 3],
        encode: E,
        decode: D,
        weight: f32,
    ) -> Result<(), LutError>
    where
        E: Fn(&[f32; 3]) -> [f32; 3],
        D: Fn(&[f32; 3]) -> [f32; 3],
    {
        // V3-11：混合量 = 强度 × 作用范围权重（整图为 1）。
        let mix = (f32::from(self.strength_percent) / 100.0) * weight;
        let encoded = encode(rgb);
        let looked = self.lut.cube().sample(encoded);
        if looked.iter().any(|value| !value.is_finite()) {
            return Err(LutError::NonFiniteLookup);
        }
        let working = decode(&looked);
        if working.iter().any(|value| !value.is_finite()) {
            return Err(LutError::NonFiniteDecode);
        }
        let mut out = [0.0f32; 3];
        for (slot, (source, decoded)) in out.iter_mut().zip(rgb.iter().zip(working.iter())) {
            let mixed = *source * (1.0 - mix) + *decoded * mix;
            if !mixed.is_finite() {
                return Err(LutError::NonFiniteBlend);
            }
            *slot = mixed;
        }
        *rgb = out;
        Ok(())
    }
}

/// 有序 LUT 组中的一个已核对步骤；旧单槽迁移前以 `entry_id = 0` 表示。
#[derive(Debug, Clone, PartialEq)]
pub struct LocalLutStackStep {
    pub entry_id: u32,
    pub binding: LocalLutBinding,
}

/// 一次已核对的有序 LUT 组：按确认顺序解析出的生效步骤与创意调色锚点。
///
/// 锚点是创意调色有效效果中位于本组之前的数量：旧单槽固定 0（创意调色之前），
/// 新栈按 `color_order` 中 LUT 键的位置决定，组内条目连续执行。
#[derive(Debug, Clone, PartialEq)]
pub struct LocalLutGroupBinding {
    steps: Vec<LocalLutStackStep>,
    color_anchor: usize,
}

impl LocalLutGroupBinding {
    /// 构造一个非空有序组。
    ///
    /// # Errors
    ///
    /// 空组返回 [`LutError::MissingBinding`]。
    pub fn new(steps: Vec<LocalLutStackStep>, color_anchor: usize) -> Result<Self, LutError> {
        if steps.is_empty() {
            return Err(LutError::MissingBinding);
        }
        Ok(Self {
            steps,
            color_anchor,
        })
    }

    #[must_use]
    pub fn steps(&self) -> &[LocalLutStackStep] {
        &self.steps
    }

    #[must_use]
    pub const fn color_anchor(&self) -> usize {
        self.color_anchor
    }

    #[must_use]
    pub fn is_full_scope(&self) -> bool {
        self.steps.iter().all(|step| step.binding.is_full_scope())
    }

    /// 进入成像／计划身份的规范文本：旧单槽保持原单步身份，新栈带算子版本与顺序。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if self.color_anchor == 0 && self.steps.len() == 1 && self.steps[0].entry_id == 0 {
            return self.steps[0].binding.canonical();
        }
        let mut out = vec![
            "local_lut_group".to_string(),
            "operator".to_string(),
            LUT_STACK_OPERATOR_VERSION.to_string(),
            "color_anchor".to_string(),
            self.color_anchor.to_string(),
        ];
        out.push(format!("steps:{}", self.steps.len()));
        for step in &self.steps {
            out.extend(step.binding.canonical());
        }
        out
    }

    /// 按组内顺序逐项施加（整图旧语义）。
    ///
    /// # Errors
    ///
    /// 任一条目出现非有限输入／溢出时返回对应分类。
    pub fn apply(&self, rgb: &mut [f32; 3]) -> Result<(), LutError> {
        for step in &self.steps {
            step.binding.apply(rgb)?;
        }
        Ok(())
    }

    /// 在源网格 S 像素中心按组内顺序逐项施加；每项独立按自己的蒙版权重混合。
    ///
    /// # Errors
    ///
    /// 同 [`Self::apply`]。
    pub fn apply_at(&self, rgb: &mut [f32; 3], sx: u32, sy: u32) -> Result<(), LutError> {
        for step in &self.steps {
            step.binding.apply_at(rgb, sx, sy)?;
        }
        Ok(())
    }
}

/// 默认 sRGB 解释的编码：逐分量 `encode_pinned` 后钳在 [0,1]。
fn default_encode(rgb: &[f32; 3]) -> [f32; 3] {
    [
        encode_pinned(rgb[0]).clamp(0.0, 1.0),
        encode_pinned(rgb[1]).clamp(0.0, 1.0),
        encode_pinned(rgb[2]).clamp(0.0, 1.0),
    ]
}

/// 默认 sRGB 解释的解码：逐分量 `decode_pinned`。
fn default_decode(code: &[f32; 3]) -> [f32; 3] {
    [
        decode_pinned(code[0]),
        decode_pinned(code[1]),
        decode_pinned(code[2]),
    ]
}

/// 线性 → sRGB 码值，端点 0／1 固定到精确值。
#[allow(
    clippy::float_cmp,
    reason = "端点必须逐位固定：1.055−0.055 在 f32 里不是精确的 1"
)]
fn encode_pinned(linear: f32) -> f32 {
    if linear == 0.0 {
        0.0
    } else if linear == 1.0 {
        1.0
    } else {
        srgb_encode(linear)
    }
}

/// sRGB 码值 → 线性，端点 0／1 固定到精确值；扩展码值照常解码（可能溢出，由调用方判有限）。
#[allow(
    clippy::float_cmp,
    reason = "端点必须逐位固定：1.055−0.055 在 f32 里不是精确的 1"
)]
fn decode_pinned(code: f32) -> f32 {
    if code == 0.0 {
        0.0
    } else if code == 1.0 {
        1.0
    } else {
        srgb_decode(code)
    }
}

impl LutCube {
    /// 规范二进制头：格式标签 + 布局版本 + 单轴维长（全部小端）。
    #[must_use]
    pub fn canonical_header(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(LOCAL_LUT_CANONICAL_TAG.len() + 8);
        out.extend_from_slice(LOCAL_LUT_CANONICAL_TAG.as_bytes());
        out.extend_from_slice(&LOCAL_LUT_CANONICAL_VERSION.to_le_bytes());
        out.extend_from_slice(&self.size.to_le_bytes());
        out
    }

    /// 规范样点字节流：固定 R/G/B 轴序的 `f32 LE`，全表按位。
    pub fn canonical_sample_chunks(&self) -> impl Iterator<Item = [u8; 4]> + '_ {
        self.samples
            .iter()
            .map(|value| value.to_bits().to_le_bytes())
    }

    /// 把规范二进制流式写给 `sink`（摘要与落盘共用同一趟，不物化整块副本）。
    pub fn write_canonical(&self, sink: &mut dyn FnMut(&[u8])) {
        sink(&self.canonical_header());
        for chunk in self.canonical_sample_chunks() {
            sink(&chunk);
        }
    }

    /// 规范二进制总长度（字节）。
    #[must_use]
    pub fn canonical_len(&self) -> usize {
        LOCAL_LUT_CANONICAL_TAG.len() + 8 + self.samples.len() * 4
    }

    /// 从规范二进制还原立方表；标签、版本、维长、长度与有限性逐项校验。
    ///
    /// # Errors
    ///
    /// 见 [`LutError`]。
    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<Self, LutError> {
        let header_len = LOCAL_LUT_CANONICAL_TAG.len() + 8;
        if bytes.len() < header_len
            || &bytes[..LOCAL_LUT_CANONICAL_TAG.len()] != LOCAL_LUT_CANONICAL_TAG.as_bytes()
        {
            return Err(LutError::InvalidCanonicalHeader);
        }
        let version_at = LOCAL_LUT_CANONICAL_TAG.len();
        let version = u32::from_le_bytes([
            bytes[version_at],
            bytes[version_at + 1],
            bytes[version_at + 2],
            bytes[version_at + 3],
        ]);
        let size_at = version_at + 4;
        let size = u32::from_le_bytes([
            bytes[size_at],
            bytes[size_at + 1],
            bytes[size_at + 2],
            bytes[size_at + 3],
        ]);
        if version != LOCAL_LUT_CANONICAL_VERSION {
            return Err(LutError::InvalidCanonicalHeader);
        }
        let body = &bytes[header_len..];
        if !body.len().is_multiple_of(4) {
            return Err(LutError::InvalidCanonicalLength);
        }
        let mut samples = Vec::with_capacity(body.len() / 4);
        for chunk in body.as_chunks::<4>().0 {
            let value = f32::from_bits(u32::from_le_bytes(*chunk));
            if !value.is_finite() {
                return Err(LutError::NonFiniteSample);
            }
            samples.push(value);
        }
        let cube = Self::new(size, Arc::from(samples)).map_err(|error| match error {
            crate::composite::CompositeError::InvalidLutSize => LutError::InvalidCanonicalSize,
            crate::composite::CompositeError::LutLengthMismatch => LutError::InvalidCanonicalLength,
            _ => LutError::NonFiniteSample,
        })?;
        Ok(cube)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{
        LOCAL_LUT_INTERPRETATION, LOCAL_LUT_SHA256_LEN, LocalLutBinding, LocalLutRef, LutError,
        VerifiedLut,
    };
    use crate::composite::LutCube;
    use std::sync::Arc;

    fn identity_cube(size: u32) -> Arc<LutCube> {
        let mut samples = Vec::new();
        let last = f32::from(u16::try_from(size - 1).unwrap());
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    samples.push(f32::from(u16::try_from(r).unwrap()) / last);
                    samples.push(f32::from(u16::try_from(g).unwrap()) / last);
                    samples.push(f32::from(u16::try_from(b).unwrap()) / last);
                }
            }
        }
        Arc::new(LutCube::new(size, Arc::from(samples)).unwrap())
    }

    fn digest() -> String {
        "a".repeat(LOCAL_LUT_SHA256_LEN)
    }

    fn binding(strength: u8) -> LocalLutBinding {
        let lut =
            VerifiedLut::new(identity_cube(3), digest(), LOCAL_LUT_INTERPRETATION, None).unwrap();
        LocalLutBinding::new(lut, strength).unwrap()
    }

    #[test]
    fn reference_validation_rejects_bad_digest_interpretation_and_strength() {
        assert!(LocalLutRef::new(digest(), LOCAL_LUT_INTERPRETATION, 0).is_ok());
        assert_eq!(
            LocalLutRef::new("A".repeat(64), LOCAL_LUT_INTERPRETATION, 10),
            Err(LutError::InvalidDigest)
        );
        assert_eq!(
            LocalLutRef::new(digest(), "style.lut.log.v1", 10),
            Err(LutError::UnsupportedInterpretation)
        );
        assert_eq!(
            LocalLutRef::new(digest(), LOCAL_LUT_INTERPRETATION, 101),
            Err(LutError::InvalidStrength)
        );
    }

    #[test]
    fn zero_strength_keeps_selection_but_never_becomes_a_step() {
        let reference = LocalLutRef::new(digest(), LOCAL_LUT_INTERPRETATION, 0).unwrap();
        assert!(!reference.is_effective());
        let lut =
            VerifiedLut::new(identity_cube(2), digest(), LOCAL_LUT_INTERPRETATION, None).unwrap();
        assert_eq!(LocalLutBinding::new(lut, 0), Err(LutError::InvalidStrength));
    }

    #[test]
    fn identity_table_at_full_strength_keeps_in_domain_pixels() {
        let step = binding(100);
        let mut rgb = [0.18f32, 0.5, 0.9];
        step.apply(&mut rgb).unwrap();
        for (got, want) in rgb.iter().zip([0.18f32, 0.5, 0.9].iter()) {
            assert!((got - want).abs() < 1e-5, "{got} vs {want}");
        }
    }

    #[test]
    fn out_of_domain_rgb_is_bypassed_as_a_whole() {
        let step = binding(100);
        let mut rgb = [1.4f32, 0.5, 0.9];
        step.apply(&mut rgb).unwrap();
        assert_eq!(rgb, [1.4, 0.5, 0.9]);
    }

    #[test]
    fn non_finite_input_is_an_error_not_a_bypass() {
        let step = binding(100);
        let mut rgb = [f32::NAN, 0.5, 0.9];
        assert_eq!(step.apply(&mut rgb), Err(LutError::NonFiniteInput));
    }

    #[test]
    fn finite_code_that_overflows_on_decode_fails() {
        let mut samples = Vec::new();
        for _ in 0..8 {
            samples.extend_from_slice(&[1.0e20f32, 0.0, 0.0]);
        }
        let cube = Arc::new(LutCube::new(2, Arc::from(samples)).unwrap());
        let lut = VerifiedLut::new(cube, digest(), LOCAL_LUT_INTERPRETATION, None).unwrap();
        let step = LocalLutBinding::new(lut, 100).unwrap();
        let mut rgb = [1.0f32, 1.0, 1.0];
        assert_eq!(step.apply(&mut rgb), Err(LutError::NonFiniteDecode));
    }

    #[test]
    fn canonical_bytes_round_trip_and_reject_bad_headers() {
        let cube = identity_cube(3);
        let mut bytes = Vec::new();
        cube.write_canonical(&mut |chunk| bytes.extend_from_slice(chunk));
        assert_eq!(bytes.len(), cube.canonical_len());
        let back = LutCube::from_canonical_bytes(&bytes).unwrap();
        assert_eq!(back, *cube);
        assert_eq!(
            LutCube::from_canonical_bytes(&bytes[..bytes.len() - 4]),
            Err(LutError::InvalidCanonicalLength)
        );
        let mut broken = bytes.clone();
        broken[0] = b'x';
        assert_eq!(
            LutCube::from_canonical_bytes(&broken),
            Err(LutError::InvalidCanonicalHeader)
        );
    }

    fn binding_with_interpretation(interpretation: &str, strength: u8) -> LocalLutBinding {
        let lut = VerifiedLut::new(identity_cube(3), digest(), interpretation, None).unwrap();
        LocalLutBinding::new(lut, strength).unwrap()
    }

    fn binding_with_dense_identity(interpretation: &str) -> LocalLutBinding {
        // 17 点表把三线性量化误差压到 <1e-3，用于验证色域往返的数学正确性。
        let lut = VerifiedLut::new(identity_cube(17), digest(), interpretation, None).unwrap();
        LocalLutBinding::new(lut, 100).unwrap()
    }

    #[test]
    fn new_interpretations_are_accepted_and_labelled() {
        for interp in super::LUT_INTERPRETATIONS {
            assert!(super::is_supported_interpretation(interp));
            assert_ne!(super::interpretation_label(interp), "");
            assert!(LocalLutRef::new(digest(), interp, 50).is_ok());
        }
        assert!(!super::is_supported_interpretation("style.lut.log.v1"));
    }

    #[test]
    fn identity_table_stays_neutral_under_every_interpretation() {
        // 密恒等表在任何解释下都不改变画面：编码/解码互逆，色域矩阵往返互逆，
        // 只有三线性查表的量化误差（3 点表在 P3 往返可达 ~1e-2，属查表固有）。
        for interp in super::LUT_INTERPRETATIONS {
            let step = binding_with_dense_identity(interp);
            let mut rgb = [0.18f32, 0.5, 0.9];
            step.apply(&mut rgb).unwrap();
            for (got, want) in rgb.iter().zip([0.18f32, 0.5, 0.9].iter()) {
                assert!((got - want).abs() < 2e-3, "{interp}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn non_identity_table_distinguishes_interpretations() {
        // 一张把码值 0.5 抬高的表：sRGB 曲线解释与线性解释作用于不同输入点，
        // 同一像素应产生不同输出，证明解释真的进入成像而不是只改标签。
        let mut samples = Vec::new();
        for _ in 0..27 {
            samples.extend_from_slice(&[0.8f32, 0.2, 0.5]);
        }
        let cube = Arc::new(LutCube::new(3, Arc::from(samples)).unwrap());
        let apply_for = |interp: &str| {
            let lut = VerifiedLut::new(cube.clone(), digest(), interp, None).unwrap();
            let step = LocalLutBinding::new(lut, 100).unwrap();
            let mut rgb = [0.5f32, 0.5, 0.5];
            step.apply(&mut rgb).unwrap();
            rgb
        };
        let srgb = apply_for(super::LOCAL_LUT_INTERPRETATION);
        let linear = apply_for(super::LUT_INTERPRETATION_SRGB_LINEAR);
        let p3 = apply_for(super::LUT_INTERPRETATION_P3_SRGB);
        // sRGB(0.5)≈0.214，线性 0.5，P3 适配后各异 → 三路采样点不同。
        let differs =
            |a: [f32; 3], b: [f32; 3]| a.iter().zip(b.iter()).any(|(x, y)| (x - y).abs() > 1e-3);
        assert!(differs(srgb, linear), "sRGB 与线性解释应产生不同效果");
        assert!(differs(p3, linear), "P3 与线性解释应产生不同效果");
    }

    #[test]
    fn out_of_domain_bypass_holds_for_new_interpretations() {
        for interp in super::LUT_INTERPRETATIONS {
            let step = binding_with_interpretation(interp, 100);
            let mut rgb = [1.4f32, 0.5, 0.9];
            step.apply(&mut rgb).unwrap();
            assert_eq!(rgb, [1.4, 0.5, 0.9], "{interp}");
        }
    }

    /// 红通道置零的 LUT：G/B 恒等，R=0。这样混合后 R 直接反映混合量。
    fn zero_red_cube(size: u32) -> Arc<LutCube> {
        let mut samples = Vec::new();
        let last = f32::from(u16::try_from(size - 1).unwrap());
        for b in 0..size {
            for g in 0..size {
                for _ in 0..size {
                    samples.push(0.0f32);
                    samples.push(f32::from(u16::try_from(g).unwrap()) / last);
                    samples.push(f32::from(u16::try_from(b).unwrap()) / last);
                }
            }
        }
        Arc::new(LutCube::new(size, Arc::from(samples)).unwrap())
    }

    fn scoped_binding(strength: u8) -> LocalLutBinding {
        use crate::manual_mask::{
            BlendOp, CompiledMasks, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment,
            MaskComponent,
        };
        use crate::param::ParamSet;
        let component = MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Linear {
                start: crate::GradientEnd { x: 0.0, y: 0.0 },
                end: crate::GradientEnd { x: 10.0, y: 0.0 },
            },
        };
        let mask = ManualMask {
            id: 7,
            name: "m".into(),
            enabled: true,
            components: vec![component],
            edge: EdgeAdjust::NEUTRAL,
            refine: Vec::new(),
            inverted: false,
            params: ParamSet::new(),
            boundary: None,
            protection: None,
        };
        let segment = ManualMaskSegment::new(vec![mask]);
        let masks = CompiledMasks::compile(Some(&segment), &[]);
        let lut =
            VerifiedLut::new(zero_red_cube(3), digest(), LOCAL_LUT_INTERPRETATION, None).unwrap();
        LocalLutBinding::new(lut, strength)
            .unwrap()
            .with_scope(super::LutScope {
                masks,
                mask_index: 0,
                mask_id: 7,
            })
    }

    #[test]
    fn scoped_lut_blends_by_mask_weight() {
        let step = scoped_binding(100);
        // 线性渐变 start=(0,0) end=(10,0)，像素中心 x+0.5：起点权重≈0.05，
        // 中点≈0.55，终点≈1.05→截断 1。红通道置零 LUT 生效越多，R 越接近 0。
        let mut at_start = [0.8f32, 0.5, 0.5];
        step.apply_at(&mut at_start, 0, 0).unwrap();
        let mut at_mid = [0.8f32, 0.5, 0.5];
        step.apply_at(&mut at_mid, 5, 0).unwrap();
        let mut at_end = [0.8f32, 0.5, 0.5];
        step.apply_at(&mut at_end, 10, 0).unwrap();
        assert!(
            at_start[0] > at_mid[0] && at_mid[0] > at_end[0],
            "权重越大 R 越低: {} > {} > {}",
            at_start[0],
            at_mid[0],
            at_end[0]
        );
        assert!(at_end[0] < 1e-4, "满覆盖 R 置零: {}", at_end[0]);
        assert!(at_start[0] > 0.6, "低覆盖几乎保留原值: {}", at_start[0]);
    }

    #[test]
    fn scoped_lut_keeps_gb_and_records_scope_in_identity() {
        let step = scoped_binding(100);
        let full = step.canonical();
        assert!(full.iter().any(|s| s == "scope"));
        assert!(full.iter().any(|s| s == "mask:7"));
        // 满覆盖只改 R，G/B 恒等（zero_red_cube 的定义）。
        let mut rgb = [0.3f32, 0.5, 0.7];
        step.apply_at(&mut rgb, 10, 0).unwrap();
        assert!((rgb[1] - 0.5).abs() < 1e-5);
        assert!((rgb[2] - 0.7).abs() < 1e-5);
    }
}

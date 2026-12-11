//! C17 · 本地美妆的规范覆盖、确认槽与限域上色算子。
//!
//! 只消费方向已校正的 **S** 网格上两套软覆盖与硬排除：唇色在内唇孔和口腔处
//! 严格为零，腮红在眼眉、鼻、唇、发际及遮挡边界严格为零。混色在源域完成，
//! 随后沿既有形变与构图取样；这里不出现平台对象、视口或出片目标。

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisError, CoverageMap, CoverageRect};
use crate::plan::digest;

/// 美妆覆盖的规范结果类型；与人物／皮肤／BR03 消费者分开解释。
pub const MAKEUP_COVERAGE_RESULT_TYPE: &str = "makeup.coverage.v1";
/// 覆盖存档 schema、S 回投映射、结果解释与算子版本。
pub const MAKEUP_MASK_SCHEMA_VERSION: u32 = 1;
pub const MAKEUP_MAPPING_VERSION: u32 = 1;
pub const MAKEUP_RESULT_VERSION: u32 = 1;
pub const MAKEUP_OPERATOR_VERSION: u32 = 1;
/// 单点强度值域：UI 的 0–100 在存档里归一到 0–1。
pub const MAKEUP_MAX_STRENGTH: f32 = 100.0;

/// 两种内建色的线性工作 RGB；按工作亮度归一，混色只改写色度。
const LIP_CHROMA: [f64; 3] = [2.72, 0.78, 1.02];
const BLUSH_CHROMA: [f64; 3] = [1.82, 0.72, 0.70];

/// 可独立上色与复位的部位。顺序即执行顺序：唇色在腮红之前。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum MakeupPart {
    Lip,
    Blush,
}

impl MakeupPart {
    #[must_use]
    pub const fn all() -> [Self; 2] {
        [Self::Lip, Self::Blush]
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Lip => 0,
            Self::Blush => 1,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lip => "lip",
            Self::Blush => "blush",
        }
    }

    /// 内建色的单位工作亮度向量；只由常量派生，不能逐图调整。
    #[must_use]
    pub const fn chroma(self) -> [f64; 3] {
        match self {
            Self::Lip => LIP_CHROMA,
            Self::Blush => BLUSH_CHROMA,
        }
    }
}

/// 两项强度。零值不追加成像身份，也不查覆盖对象。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MakeupParams {
    pub lip: f32,
    pub blush: f32,
}

impl MakeupParams {
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            lip: 0.0,
            blush: 0.0,
        }
    }

    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.lip == 0.0 && self.blush == 0.0
    }

    /// 强度是归一化的 0…1，非有限与越界都拒绝。
    ///
    /// # Errors
    /// 非有限或越界时返回 `WeightOutOfRange`。
    pub fn validate(self) -> Result<(), AnalysisError> {
        if !self.lip.is_finite()
            || !(0.0..=1.0).contains(&self.lip)
            || !self.blush.is_finite()
            || !(0.0..=1.0).contains(&self.blush)
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        Ok(())
    }

    #[must_use]
    pub fn strength(self, part: MakeupPart) -> f32 {
        match part {
            MakeupPart::Lip => self.lip,
            MakeupPart::Blush => self.blush,
        }
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("{:08x}", self.lip.to_bits()),
            format!("{:08x}", self.blush.to_bits()),
        ]
    }
}

/// 文档里的确认槽。只有引用、可用性、解释版本和两项强度；对象本体在档库。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MakeupSlot {
    pub object_id: String,
    /// 确认时冻结的供应者版本；系统升级不改已确认对象的解释。
    pub provider_version: String,
    /// 唯一启用的 C14 人物对象与其确认修边共同确定的有效范围身份。
    pub person_range_id: String,
    pub interpretation: u32,
    pub lip_available: bool,
    pub blush_available: bool,
    pub params: MakeupParams,
}

impl MakeupSlot {
    /// 无槽等价：对象脱链、两项为零，保留引用以便重开后显式恢复。
    #[must_use]
    pub fn neutral(&self) -> bool {
        self.params.is_neutral()
    }

    #[must_use]
    pub fn available(&self, part: MakeupPart) -> bool {
        match part {
            MakeupPart::Lip => self.lip_available,
            MakeupPart::Blush => self.blush_available,
        }
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "makeup_slot".to_string(),
            self.object_id.clone(),
            self.provider_version.clone(),
            self.person_range_id.clone(),
            self.interpretation.to_string(),
            format!("lip={}", self.lip_available),
            format!("blush={}", self.blush_available),
        ];
        parts.extend(self.params.canonical());
        parts
    }
}

/// 一条期望引用：对象身份、内容与解释必须逐项吻合，不能由对象自证。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MakeupMaskRef {
    pub object_id: String,
    pub schema: u32,
    pub source_hex: String,
    pub develop_key: String,
    pub source_size: (u32, u32),
    pub rect: CoverageRect,
    pub width: u32,
    pub height: u32,
    /// 不可读部位用空串，不伪造内容。
    pub lip_content_id: String,
    pub blush_content_id: String,
    pub mapping_version: u32,
    pub result_version: u32,
    pub provider_version: String,
    pub os_version: String,
    pub person_object_id: String,
    pub person_content_id: String,
    pub person_range_id: String,
    pub interpretation: u32,
}

/// 不可变的确认美妆结果：两套软覆盖、两套硬排除与期望引用。
#[derive(Debug, Clone, PartialEq)]
pub struct MakeupMask {
    reference: MakeupMaskRef,
    parts: [Option<CoverageMap>; 2],
    exclusion: [Vec<u8>; 2],
}

impl MakeupMask {
    /// 校验引用、两套栅格与硬排除；至少有一个可确认部位。
    ///
    /// # Errors
    /// 引用版本、槽映射、栅格几何、排除长度或内容 ID 不合法。
    pub fn new(
        reference: MakeupMaskRef,
        parts: [Option<CoverageMap>; 2],
        exclusion: [Vec<u8>; 2],
    ) -> Result<Self, AnalysisError> {
        let expected = usize::try_from(reference.width)
            .ok()
            .and_then(|w| {
                usize::try_from(reference.height)
                    .ok()
                    .and_then(|h| w.checked_mul(h))
            })
            .ok_or(AnalysisError::LengthMismatch)?;
        if reference.schema != MAKEUP_MASK_SCHEMA_VERSION
            || reference.mapping_version != MAKEUP_MAPPING_VERSION
            || reference.result_version != MAKEUP_RESULT_VERSION
            || reference.object_id.is_empty()
            || reference.person_object_id.is_empty()
            || reference.person_content_id.is_empty()
            || reference.person_range_id.is_empty()
        {
            return Err(AnalysisError::MakeupMaskMismatch);
        }
        let mut parts = parts;
        for (part, map) in parts.iter_mut().enumerate() {
            let Some(map) = map else { continue };
            let content = if part == MakeupPart::Lip.index() {
                &reference.lip_content_id
            } else {
                &reference.blush_content_id
            };
            if content.is_empty()
                || exclusion[part].len() != expected
                || exclusion[part].iter().any(|v| *v > 1)
            {
                return Err(AnalysisError::MakeupMaskMismatch);
            }
            let request = map.request();
            if request.result_type != MAKEUP_COVERAGE_RESULT_TYPE
                || reference.source_hex != request.source_hex
                || reference.develop_key != request.develop_key
                || reference.source_size != request.source_size
                || reference.provider_version != request.provider_version
                || reference.rect != map.rect()
                || reference.width != map.width()
                || reference.height != map.height()
                || content != &map.content_id().to_string()
            {
                return Err(AnalysisError::MakeupMaskMismatch);
            }
        }
        if parts[0].is_none() && parts[1].is_none() {
            return Err(AnalysisError::MakeupMaskMismatch);
        }
        Ok(Self {
            reference,
            parts,
            exclusion,
        })
    }

    #[must_use]
    pub const fn reference(&self) -> &MakeupMaskRef {
        &self.reference
    }

    #[must_use]
    pub const fn coverage(&self, part: MakeupPart) -> Option<&CoverageMap> {
        self.parts[part.index()].as_ref()
    }

    #[must_use]
    pub fn exclusion(&self, part: MakeupPart) -> &[u8] {
        &self.exclusion[part.index()]
    }

    /// 对象内容身份，随覆盖、排除与解释变化。
    #[must_use]
    pub fn identity(&self) -> String {
        let mut parts = vec![
            "makeup".to_string(),
            MAKEUP_MASK_SCHEMA_VERSION.to_string(),
            self.reference.object_id.clone(),
            self.reference.mapping_version.to_string(),
            self.reference.result_version.to_string(),
            self.reference.provider_version.clone(),
            self.reference.person_content_id.clone(),
            self.reference.person_range_id.clone(),
            self.reference.interpretation.to_string(),
        ];
        for part in MakeupPart::all() {
            if let Some(map) = self.coverage(part) {
                parts.push(format!("{}:{}", part.label(), map.content_id()));
                let mut excluded = String::new();
                for value in self.exclusion(part) {
                    let _ = write!(excluded, "{value}");
                }
                parts.push(excluded);
            }
        }
        digest(&parts)
    }
}

/// 随配方装配的已核对美妆输入。
#[derive(Debug, Clone, PartialEq)]
pub struct MakeupBinding {
    mask: MakeupMask,
    params: MakeupParams,
}

impl MakeupBinding {
    #[must_use]
    pub const fn new(mask: MakeupMask, params: MakeupParams) -> Self {
        Self { mask, params }
    }

    #[must_use]
    pub const fn mask(&self) -> &MakeupMask {
        &self.mask
    }

    #[must_use]
    pub const fn params(&self) -> MakeupParams {
        self.params
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![MAKEUP_OPERATOR_VERSION.to_string(), self.mask.identity()];
        parts.extend(self.params.canonical());
        parts
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }

    /// 只把与本次 S 读集相交的生效贡献追加到目标块键。
    ///
    /// 强度归零或覆盖移除时对应贡献消失，原块回到旧键；不相交的块不因此失效。
    pub fn extend_key_for_region(&self, deps: &mut Vec<String>, region: crate::PixelRegion) {
        let rx1 = region.x.saturating_add(region.width);
        let ry1 = region.y.saturating_add(region.height);
        for part in MakeupPart::all() {
            if self.params().strength(part) <= 0.0 {
                continue;
            }
            let Some(map) = self.mask().coverage(part) else {
                continue;
            };
            let rect = map.rect();
            let x1 = rect.x0.saturating_add(rect.width());
            let y1 = rect.y0.saturating_add(rect.height());
            if rect.x0 >= rx1 || x1 <= region.x || rect.y0 >= ry1 || y1 <= region.y {
                continue;
            }
            deps.push(format!(
                "makeup:{}:{}:{}:{}:{}",
                MAKEUP_OPERATOR_VERSION,
                part.label(),
                format_args!("{:08x}", self.params().strength(part).to_bits()),
                self.mask().reference().interpretation,
                map.content_id()
            ));
        }
    }
}

/// 把绑定内容追加到目标无关的身份，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_makeup_canonical(parts: &mut Vec<String>, binding: &MakeupBinding) {
    parts.push("makeup".to_string());
    parts.extend(binding.canonical());
}

/// 按 S 像素中心读取覆盖：先双线性插值软权重，再用**同一 S 中心**的硬排除门控。
/// 孔洞与保护点在插值之后精确为零，不能靠邻点补回。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "样点栅格小于 2^24，f32→u32 精确"
)]
#[must_use = "权重决定是否上色，不可丢弃"]
pub fn weight_at_pixel(binding: &MakeupBinding, part: MakeupPart, px: u32, py: u32) -> f32 {
    let Some(map) = binding.mask().coverage(part) else {
        return 0.0;
    };
    let rect = map.rect();
    if px < rect.x0 || py < rect.y0 || px >= rect.x1 || py >= rect.y1 {
        return 0.0;
    }
    let w = map.width();
    let h = map.height();
    let fx = (f64::from(px - rect.x0) + 0.5) * f64::from(w) / f64::from(rect.width()) - 0.5;
    let fy = (f64::from(py - rect.y0) + 0.5) * f64::from(h) / f64::from(rect.height()) - 0.5;
    let exclusion = binding.mask().exclusion(part);
    let sample = |x: i64, y: i64| -> f64 {
        if x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) {
            return 0.0;
        }
        let at = (y as usize) * (w as usize) + (x as usize);
        if exclusion[at] != 0 {
            return 0.0;
        }
        f64::from(map.samples()[at])
    };
    let (x0, x1, tx) = axis(fx, w);
    let (y0, y1, ty) = axis(fy, h);
    let top = sample(x0, y0) * (1.0 - tx) + sample(x1, y0) * tx;
    let bottom = sample(x0, y1) * (1.0 - tx) + sample(x1, y1) * tx;
    let soft = top * (1.0 - ty) + bottom * ty;
    // 同一 S 中心的硬门控：非整数映射处的孔洞也不能被邻点插值还原。
    let gx = fx.round() as i64;
    let gy = fy.round() as i64;
    if gx < 0 || gy < 0 || gx >= i64::from(w) || gy >= i64::from(h) {
        return 0.0;
    }
    if exclusion[gy as usize * w as usize + gx as usize] != 0 {
        return 0.0;
    }
    (soft * f64::from(binding.params().strength(part))) as f32
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "轴索引由有限栅格尺寸钳制，换算在范围内"
)]
fn axis(f: f64, n: u32) -> (i64, i64, f64) {
    if n <= 1 {
        return (0, 0, 0.0);
    }
    let last = f64::from(n - 1);
    let f = f.clamp(0.0, last);
    let i = f.floor();
    (i as i64, (i + 1.0).min(last) as i64, f - i)
}

/// 工作线性 sRGB 亮度；与执行器 `luma` 的系数和顺序一致。
#[must_use]
pub fn working_luma(rgb: &[f64; 3]) -> f64 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// 在源网格上按唇色→腮红的固定顺序混色，alpha 原样传递。
///
/// 目标是非预乘扩展线性 sRGB 上的 `p + t·(Y(p)·q − p)`；`t` 取不超过强度×覆盖、
/// 且使各通道留在 `[min(0,min(p)), max(1,max(p))]` 的最大非负值。只沿混色方向收缩，
/// 不逐通道夹断；`Y(p)≤0`、零权重或无色域余量时精确旁路。
#[allow(
    clippy::cast_possible_truncation,
    reason = "最后一次 f64→f32 转换是定义的一部分"
)]
pub fn mix_pixel(binding: &MakeupBinding, px: &mut [f32; 4], x: u32, y: u32) {
    if binding.params().is_neutral() {
        return;
    }
    let mut p = [f64::from(px[0]), f64::from(px[1]), f64::from(px[2])];
    let y0 = working_luma(&p);
    if y0 <= 0.0 || !y0.is_finite() {
        return;
    }
    let lower = p.iter().copied().fold(0.0_f64, f64::min);
    let upper = p.iter().copied().fold(1.0_f64, f64::max);
    for part in MakeupPart::all() {
        let coverage = weight_at_pixel(binding, part, x, y);
        if coverage <= 0.0 || !coverage.is_finite() {
            continue;
        }
        let chroma = part.chroma();
        let target = [y0 * chroma[0], y0 * chroma[1], y0 * chroma[2]];
        let mut limit = f64::from(coverage);
        for channel in 0..3 {
            let delta = target[channel] - p[channel];
            if delta > 0.0 {
                limit = limit.min((upper - p[channel]) / delta);
            } else if delta < 0.0 {
                limit = limit.min((lower - p[channel]) / delta);
            }
        }
        if limit <= 0.0 || !limit.is_finite() {
            continue;
        }
        for channel in 0..3 {
            p[channel] = p[channel] + limit * (target[channel] - p[channel]);
        }
    }
    px[0] = p[0] as f32;
    px[1] = p[1] as f32;
    px[2] = p[2] as f32;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn mask(rect: CoverageRect, samples: Vec<f32>, exclusion: Vec<u8>) -> MakeupMask {
        let key = crate::AnalysisRequestKey {
            source_hex: "ab".to_string(),
            develop_key: "dev".to_string(),
            source_size: (4, 4),
            result_type: MAKEUP_COVERAGE_RESULT_TYPE.to_string(),
            provider_version: "probe".to_string(),
            spec_version: crate::ANALYSIS_SPEC_VERSION,
        };
        let map = CoverageMap::new(key.clone(), 2, 2, rect, samples.into()).unwrap();
        let reference = MakeupMaskRef {
            object_id: "makeup-1".to_string(),
            schema: MAKEUP_MASK_SCHEMA_VERSION,
            source_hex: "ab".to_string(),
            develop_key: "dev".to_string(),
            source_size: (4, 4),
            rect,
            width: 2,
            height: 2,
            lip_content_id: map.content_id().to_string(),
            blush_content_id: String::new(),
            mapping_version: MAKEUP_MAPPING_VERSION,
            result_version: MAKEUP_RESULT_VERSION,
            provider_version: "probe".to_string(),
            os_version: "local".to_string(),
            person_object_id: "person-1".to_string(),
            person_content_id: "person-digest".to_string(),
            person_range_id: "range-1".to_string(),
            interpretation: 1,
        };
        MakeupMask::new(reference, [Some(map), None], [exclusion, vec![0u8; 4]]).unwrap()
    }

    #[test]
    fn hard_exclusion_gates_interpolated_weight_at_s_center() {
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 4,
        };
        let binding = MakeupBinding::new(
            mask(rect, vec![1.0; 4], vec![0, 0, 0, 0]),
            MakeupParams {
                lip: 1.0,
                blush: 0.0,
            },
        );
        assert!(weight_at_pixel(&binding, MakeupPart::Lip, 2, 2) > 0.0);
        let binding = MakeupBinding::new(
            mask(rect, vec![1.0; 4], vec![1, 1, 1, 1]),
            MakeupParams {
                lip: 1.0,
                blush: 0.0,
            },
        );
        assert_eq!(weight_at_pixel(&binding, MakeupPart::Lip, 2, 2), 0.0);
    }

    #[test]
    fn mixing_keeps_alpha_and_never_exceeds_extended_range() {
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 4,
        };
        let binding = MakeupBinding::new(
            mask(rect, vec![1.0; 4], vec![0; 4]),
            MakeupParams {
                lip: 1.0,
                blush: 0.0,
            },
        );
        let mut px = [0.2_f32, 0.1, 0.1, 0.73];
        mix_pixel(&binding, &mut px, 1, 1);
        assert_eq!(px[3], 0.73, "alpha 必须精确不变");
        assert!(px[0] > 0.2, "唇色必须产生可见红度变化");
        let mut highlight = [5.0_f32, 0.2, 0.2, 1.0];
        mix_pixel(&binding, &mut highlight, 1, 1);
        assert!(highlight[0] >= 1.0, "扩展高光不能被夹成 SDR 白");
    }
}

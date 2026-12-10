//! C15 · 人像精修的规范皮肤覆盖、确认槽与限域成像算子。
//!
//! 只消费方向已校正的 **S** 网格上的规范软覆盖与硬排除；供应者、平台对象、
//! 视口和下游强度都不在这里出现。与 C14 一样，正式入口必须用「确切方案 +
//! 已核对附件」的窄编译入口装配，缺席或损坏都 fail closed。

use std::fmt::Write as _;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisError, CoverageMap, CoverageRect};
use crate::plan::digest;

/// 皮肤覆盖的规范结果类型；与人物／BR03 测试消费者分开解释。
pub const SKIN_COVERAGE_RESULT_TYPE: &str = "skin.coverage.v1";
/// 覆盖存档 schema／S 回投映射／解释版本。
pub const SKIN_MASK_SCHEMA_VERSION: u32 = 1;
pub const SKIN_MAPPING_VERSION: u32 = 1;
pub const SKIN_RESULT_VERSION: u32 = 1;
/// 柔肤、肤色与限域祛瑕的算子版本；语义变化必须递增。
pub const SKIN_OPERATOR_VERSION: u32 = 1;
/// 单点最大半径（S 像素）与每槽点数上限。
pub const SKIN_MAX_RADIUS: f32 = 96.0;
pub const SKIN_MIN_RADIUS: f32 = 1.0;
pub const SKIN_MAX_SPOTS: usize = 32;
/// 逐级 halo 的最大半径；区域请求按它反查前序块。
pub const SKIN_SMOOTH_RADIUS: u32 = 6;
pub const SKIN_HALO: u32 = SKIN_SMOOTH_RADIUS + 2;

/// 一套可独立归零的精修参数。零值不追加成像身份，也不查皮肤附件。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinParams {
    /// 保纹理柔肤强度，0…1。
    pub smooth: f32,
    /// 冷暖：-1 偏冷，+1 偏暖。
    pub cool_warm: f32,
    /// 减红：0…1。
    pub reduce_red: f32,
}

impl SkinParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            smooth: 0.0,
            cool_warm: 0.0,
            reduce_red: 0.0,
        }
    }

    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.smooth == 0.0 && self.cool_warm == 0.0 && self.reduce_red == 0.0
    }

    /// # Errors
    /// 参数非有限或越界时返回权重错误。
    pub fn validate(self) -> Result<(), AnalysisError> {
        if !self.smooth.is_finite()
            || !(0.0..=1.0).contains(&self.smooth)
            || !self.cool_warm.is_finite()
            || !(-1.0..=1.0).contains(&self.cool_warm)
            || !self.reduce_red.is_finite()
            || !(0.0..=1.0).contains(&self.reduce_red)
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("{:08x}", self.smooth.to_bits()),
            format!("{:08x}", self.cool_warm.to_bits()),
            format!("{:08x}", self.reduce_red.to_bits()),
        ]
    }
}

/// 一处手动落点。供体坐标来自「C08 后、C15 前」的同一份不可变输入，
/// 与点一起冻结；`reason` 只作诊断，不进入成像。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinSpot {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub donor: Option<(f32, f32)>,
}

impl SkinSpot {
    /// 点与半径必须落在 S 内，半径有界且有限。
    ///
    /// # Errors
    /// 参数非法时返回 `SkinMaskMismatch`。
    #[allow(
        clippy::cast_precision_loss,
        clippy::map_unwrap_or,
        reason = "S 尺寸远小于 f32 精确整数上限"
    )]
    pub fn validate(&self, size: (u32, u32)) -> Result<(), AnalysisError> {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let finite = self.x.is_finite()
            && self.y.is_finite()
            && self.radius.is_finite()
            && (SKIN_MIN_RADIUS..=SKIN_MAX_RADIUS).contains(&self.radius);
        let inside = self.x >= 0.0 && self.x < w && self.y >= 0.0 && self.y < h;
        let donor_ok = self.donor.is_none_or(|(x, y)| {
            x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0 && x < w && y < h
        });
        if !finite || !inside || !donor_ok {
            return Err(AnalysisError::SkinSpotInvalid);
        }
        let in_bounds = self.x - self.radius >= 0.0
            && self.y - self.radius >= 0.0
            && self.x + self.radius <= w
            && self.y + self.radius <= h;
        if !in_bounds {
            return Err(AnalysisError::SkinFootprint);
        }
        Ok(())
    }

    /// 稳定身份；点的位置和半径变化都会改变配方。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let donor = self.donor.map_or_else(
            || "none".to_string(),
            |(x, y)| format!("{:08x},{:08x}", x.to_bits(), y.to_bits()),
        );
        vec![
            self.id.to_string(),
            format!("{:08x}", self.x.to_bits()),
            format!("{:08x}", self.y.to_bits()),
            format!("{:08x}", self.radius.to_bits()),
            donor,
        ]
    }
}

/// 确认槽中的 S 坐标笔迹。候选阶段的笔迹只在内存里叠加，不进档。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinStroke {
    pub erase: bool,
    pub radius: f32,
    /// S 像素中心坐标，单点即圆形刷头。
    pub points: Vec<(f32, f32)>,
}

impl SkinStroke {
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            if self.erase { "erase" } else { "add" }.to_string(),
            format!("{:08x}", self.radius.to_bits()),
        ];
        for (x, y) in &self.points {
            parts.push(format!("{:08x},{:08x}", x.to_bits(), y.to_bits()));
        }
        parts
    }
}

/// 文档里的确认精修槽。至少一个非零参数或点位才产生成像效果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinSlot {
    pub object_id: String,
    /// 确认时冻结的候选键供应者标识：只用于核对原对象，不随当前系统版本变化。
    pub provider_version: String,
    /// 期望的上游 C14 人物对象；范围替换或停用都不自动改绑。
    pub person_object_id: String,
    pub enabled: bool,
    pub params: SkinParams,
    pub strokes: Vec<SkinStroke>,
    pub spots: Vec<crate::SkinSpot>,
}

impl SkinSlot {
    #[must_use]
    pub fn neutral(&self) -> bool {
        let params = self.params;
        !self.enabled
            || (params.smooth == 0.0
                && params.cool_warm == 0.0
                && params.reduce_red == 0.0
                && self.spots.is_empty())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "skin_slot".to_string(),
            self.object_id.clone(),
            self.provider_version.clone(),
            self.person_object_id.clone(),
            self.enabled.to_string(),
            format!("{:08x}", self.params.smooth.to_bits()),
            format!("{:08x}", self.params.cool_warm.to_bits()),
            format!("{:08x}", self.params.reduce_red.to_bits()),
        ];
        for stroke in &self.strokes {
            parts.extend(stroke.canonical());
        }
        for spot in &self.spots {
            parts.extend(spot.canonical());
        }
        parts
    }
}

/// 一条期望引用：从确切方案推导，不能由附件自证。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinMaskRef {
    pub object_id: String,
    pub schema: u32,
    pub source_hex: String,
    pub develop_key: String,
    pub source_size: (u32, u32),
    pub rect: CoverageRect,
    pub width: u32,
    pub height: u32,
    pub content_id: String,
    pub mapping_version: u32,
    pub result_version: u32,
    pub provider_version: String,
    /// 记录来源系统版本；升级系统不废弃仍可按原解释读取的对象。
    pub os_version: String,
    pub person_object_id: String,
    pub person_content_id: String,
}

/// 不可变的已确认皮肤结果：软覆盖 + 硬排除 + 期望引用。
#[derive(Debug, Clone, PartialEq)]
pub struct SkinMask {
    reference: SkinMaskRef,
    coverage: CoverageMap,
    /// 每个栅格样点 `1` 表示硬排除（眼唇眉发及不可手加的邻接带）。
    exclusion: Arc<[u8]>,
}

impl SkinMask {
    /// 校验并封装确认对象。样点可以稀疏于覆盖矩形，但不能是空栅格。
    ///
    /// # Errors
    ///
    /// 引用版本／请求键／栅格几何／硬排除长度或取值不合法。
    pub fn new(
        reference: SkinMaskRef,
        coverage: CoverageMap,
        exclusion: Arc<[u8]>,
    ) -> Result<Self, AnalysisError> {
        let expected = usize::try_from(coverage.width())
            .ok()
            .and_then(|w| {
                usize::try_from(coverage.height())
                    .ok()
                    .and_then(|h| w.checked_mul(h))
            })
            .ok_or(AnalysisError::LengthMismatch)?;
        if exclusion.len() != expected || exclusion.iter().any(|v| *v > 1) {
            return Err(AnalysisError::SkinMaskMismatch);
        }
        if reference.schema != SKIN_MASK_SCHEMA_VERSION
            || reference.mapping_version != SKIN_MAPPING_VERSION
            || reference.result_version != SKIN_RESULT_VERSION
            || reference.object_id.is_empty()
            || reference.person_object_id.is_empty()
            || reference.content_id.is_empty()
        {
            return Err(AnalysisError::SkinMaskMismatch);
        }
        let request = coverage.request();
        if request.result_type != SKIN_COVERAGE_RESULT_TYPE
            || reference.source_hex != request.source_hex
            || reference.develop_key != request.develop_key
            || reference.source_size != request.source_size
            || reference.provider_version != request.provider_version
            || reference.rect != coverage.rect()
            || reference.width != coverage.width()
            || reference.height != coverage.height()
        {
            return Err(AnalysisError::SkinMaskMismatch);
        }
        Ok(Self {
            reference,
            coverage,
            exclusion,
        })
    }

    #[must_use]
    pub const fn reference(&self) -> &SkinMaskRef {
        &self.reference
    }

    #[must_use]
    pub const fn coverage(&self) -> &CoverageMap {
        &self.coverage
    }

    #[must_use]
    pub fn exclusion(&self) -> &[u8] {
        &self.exclusion
    }

    /// 对象内容的规范文本；与接纳代次、当前供应者版本分开。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "skin".to_string(),
            SKIN_MASK_SCHEMA_VERSION.to_string(),
            self.reference.object_id.clone(),
            self.reference.person_object_id.clone(),
            self.reference.person_content_id.clone(),
            self.reference.mapping_version.to_string(),
            self.reference.result_version.to_string(),
            self.reference.provider_version.clone(),
        ];
        parts.extend(self.coverage.canonical());
        let mut exclusions = String::new();
        for value in self.exclusion.iter() {
            let _ = write!(exclusions, "{value}");
        }
        parts.push(exclusions);
        parts
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }
}

/// 随配方装配的已核对精修输入。对象本体在档库，这里只持有读视图。
#[derive(Debug, Clone, PartialEq)]
pub struct SkinBinding {
    mask: SkinMask,
    params: SkinParams,
    strokes: Vec<SkinStroke>,
    spots: Vec<crate::SkinSpot>,
}

impl SkinBinding {
    #[must_use]
    pub fn new(
        mask: SkinMask,
        params: SkinParams,
        strokes: Vec<SkinStroke>,
        spots: Vec<crate::SkinSpot>,
    ) -> Self {
        Self {
            mask,
            params,
            strokes,
            spots,
        }
    }

    #[must_use]
    pub const fn mask(&self) -> &SkinMask {
        &self.mask
    }

    #[must_use]
    pub const fn params(&self) -> SkinParams {
        self.params
    }

    #[must_use]
    pub fn spots(&self) -> &[crate::SkinSpot] {
        &self.spots
    }

    #[must_use]
    pub fn strokes(&self) -> &[SkinStroke] {
        &self.strokes
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            SKIN_OPERATOR_VERSION.to_string(),
            self.mask.identity(),
            format!("{:08x}", self.params.smooth.to_bits()),
            format!("{:08x}", self.params.cool_warm.to_bits()),
            format!("{:08x}", self.params.reduce_red.to_bits()),
        ];
        for stroke in &self.strokes {
            parts.extend(stroke.canonical());
        }
        for spot in &self.spots {
            parts.extend(spot.canonical());
        }
        parts
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }
}

/// 把绑定内容追加到目标无关的身份，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_skin_canonical(parts: &mut Vec<String>, binding: &SkinBinding) {
    parts.push("skin".to_string());
    parts.extend(binding.canonical());
}

/// 按 S 像素中心读取修边后的有效权重；保护区与人物范围外严格为零。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "样点栅格小于 2^24，f32→u32 精确"
)]
#[must_use = "权重用于有效区判定，不可丢弃"]
pub fn weight_at_pixel(binding: &SkinBinding, px: u32, py: u32) -> f32 {
    let rect = binding.mask().coverage().rect();
    if px < rect.x0 || py < rect.y0 || px >= rect.x1 || py >= rect.y1 {
        return 0.0;
    }
    let w = binding.mask().coverage().width();
    let h = binding.mask().coverage().height();
    let fx = (f64::from(px - rect.x0) + 0.5) * f64::from(w) / f64::from(rect.width()) - 0.5;
    let fy = (f64::from(py - rect.y0) + 0.5) * f64::from(h) / f64::from(rect.height()) - 0.5;
    let sample = |x: i64, y: i64| -> f32 {
        if x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) {
            return 0.0;
        }
        let at = (y as usize) * (w as usize) + (x as usize);
        if binding.mask().exclusion()[at] != 0 {
            return 0.0;
        }
        binding.mask().coverage().samples()[at]
    };
    let (x0, x1, tx) = axis(fx, w);
    let (y0, y1, ty) = axis(fy, h);
    let top = f64::from(sample(x0, y0)) * (1.0 - tx) + f64::from(sample(x1, y0)) * tx;
    let bottom = f64::from(sample(x0, y1)) * (1.0 - tx) + f64::from(sample(x1, y1)) * tx;
    (top * (1.0 - ty) + bottom * ty) as f32
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "轴索引由有限栅格尺寸钳制，换算在范围内"
)]
#[must_use = "轴索引用于双线性采样"]
fn axis(f: f64, n: u32) -> (i64, i64, f64) {
    if n <= 1 {
        return (0, 0, 0.0);
    }
    let last = f64::from(n - 1);
    let f = f.clamp(0.0, last);
    let i = f.floor();
    (i as i64, (i + 1.0).min(last) as i64, f - i)
}

/// 把持久笔迹烘焙进候选覆盖。只在确认／保存编辑时调用，不改确认对象本体。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::map_unwrap_or,
    reason = "样点栅格小于 2^24，笔迹半径与索引均已钳制"
)]
#[must_use = "烘焙后的样点用于执行视图，不可丢弃"]
pub fn bake_strokes(
    coverage: &CoverageMap,
    exclusion: &[u8],
    strokes: &[SkinStroke],
) -> Arc<[f32]> {
    let width = coverage.width() as usize;
    let height = coverage.height() as usize;
    let rect = coverage.rect();
    let mut samples: Vec<f32> = coverage.samples().to_vec();
    for stroke in strokes {
        if stroke.radius <= 0.0 || stroke.points.is_empty() {
            continue;
        }
        let radius = f64::from(stroke.radius.max(1.0));
        for (sx, sy) in &stroke.points {
            // 笔迹存 S 像素中心；先换算到样点网格中心。
            let gx = ((f64::from(*sx) + 0.5 - f64::from(rect.x0)) * width as f64
                / f64::from(rect.width())
                - 0.5)
                .round() as i64;
            let gy = ((f64::from(*sy) + 0.5 - f64::from(rect.y0)) * height as f64
                / f64::from(rect.height())
                - 0.5)
                .round() as i64;
            let grid_radius = radius * width as f64 / f64::from(rect.width());
            let span = grid_radius.ceil() as i64;
            for gy0 in (gy - span).max(0)..=(gy + span).min(height as i64 - 1) {
                for gx0 in (gx - span).max(0)..=(gx + span).min(width as i64 - 1) {
                    let at = gy0 as usize * width + gx0 as usize;
                    if exclusion[at] != 0 {
                        continue;
                    }
                    let distance = ((gx0 - gx) as f64).hypot((gy0 - gy) as f64);
                    if distance >= grid_radius {
                        continue;
                    }
                    let alpha = (1.0 - distance / grid_radius) as f32;
                    let value = if stroke.erase {
                        samples[at] * (1.0 - alpha)
                    } else {
                        samples[at] + (1.0 - samples[at]) * alpha
                    };
                    samples[at] = value.clamp(0.0, 1.0);
                }
            }
        }
    }
    samples.into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::analysis::AnalysisRequestKey;

    fn key() -> AnalysisRequestKey {
        AnalysisRequestKey {
            source_hex: "aabb".to_string(),
            develop_key: "dev".to_string(),
            source_size: (16, 16),
            result_type: SKIN_COVERAGE_RESULT_TYPE.to_string(),
            provider_version: "probe".to_string(),
            spec_version: 1,
        }
    }

    #[test]
    fn mask_validation_and_hard_exclusion_gate() {
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 16,
            y1: 16,
        };
        let coverage = CoverageMap::new(key(), 4, 4, rect, vec![0.5; 16].into()).unwrap();
        let reference = SkinMaskRef {
            object_id: "skin-1".to_string(),
            schema: SKIN_MASK_SCHEMA_VERSION,
            source_hex: "aabb".to_string(),
            develop_key: "dev".to_string(),
            source_size: (16, 16),
            rect,
            width: 4,
            height: 4,
            content_id: coverage.content_id().to_string(),
            mapping_version: SKIN_MAPPING_VERSION,
            result_version: SKIN_RESULT_VERSION,
            provider_version: "probe".to_string(),
            os_version: "local".to_string(),
            person_object_id: "pm-1".to_string(),
            person_content_id: "person-digest".to_string(),
        };
        let mut exclusion = vec![0u8; 16];
        // 像素中心落在样点 5/6/9/10 的双线性足迹内，四者都必须硬排除。
        for at in [5, 6, 9, 10] {
            exclusion[at] = 1;
        }
        let mask = SkinMask::new(
            reference.clone(),
            coverage.clone(),
            exclusion.clone().into(),
        )
        .unwrap();
        let binding = SkinBinding::new(mask, SkinParams::default(), Vec::new(), Vec::new());
        assert_eq!(weight_at_pixel(&binding, 6, 6), 0.0, "硬排除样点为零");
        assert!(weight_at_pixel(&binding, 0, 0) > 0.0);
        assert_eq!(weight_at_pixel(&binding, 17, 0), 0.0);
        assert!(SkinMask::new(reference, coverage, vec![0u8; 3].into()).is_err());
    }
}

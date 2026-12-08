//! C30 D4 · 类型化复合步骤：RGB 立方表 + 线性辅助 RGBA + 覆盖度。
//!
//! 这是共享成像接缝上的一个固定步骤，位于曲线之后、颜色混合之前。它不是通用节点图：
//! 两个资源槽的角色、轴序、形状与并存额度在这里定死，覆盖度消费显影后 S 工作图的
//! 分析结果（与曲线后的消费点分开），不复用局部曝光的 `consumer_ev`。
//!
//! core 只认已解码的规范内容与请求键，不找路径、不读存档、不调用供应者。所有内容只
//! 从窄编译入口装配，进入配方身份；显影缓存键不受影响。

use std::fmt;
use std::sync::Arc;

use crate::analysis::{AnalysisRequestKey, CoverageMap};
use crate::plan::digest;

/// 复合资源总并存上限（字节）。分配前按此拒绝，不绕过绑定与租约。
pub const COMPOSITE_MAX_BYTES: u64 = 96 * 1024 * 1024;
/// 立方表单轴最小维长。
pub const LUT_MIN_SIZE: u32 = 2;
/// 立方表单轴最大维长，防止维度乘积溢出与畸形分配。
pub const LUT_MAX_SIZE: u32 = 65;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositeError {
    /// 立方表维度非法（过小、过大或乘积溢出）。
    InvalidLutSize,
    /// 立方表通道数不是 3。
    InvalidLutChannels,
    /// 立方表长度与维度不符。
    LutLengthMismatch,
    /// 立方表含非有限样点。
    LutNonFinite,
    /// 辅助图尺寸与请求声明的 S 尺寸不符。
    AuxSizeMismatch,
    /// 辅助图长度与尺寸不符。
    AuxLengthMismatch,
    /// 辅助图含非有限样点或 alpha 越界。
    AuxInvalidSample,
    /// 强度非法（非有限或越出 [0,1]）。
    InvalidStrength,
    /// 分析请求键与实际消费快照不一致。
    KeyMismatch,
    /// 资源并存字节超过上限。
    OverBudget { needed: u64, limit: u64 },
}

impl fmt::Display for CompositeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = match self {
            Self::InvalidLutSize => "composite.invalid_lut_size",
            Self::InvalidLutChannels => "composite.invalid_lut_channels",
            Self::LutLengthMismatch => "composite.lut_length_mismatch",
            Self::LutNonFinite => "composite.lut_non_finite",
            Self::AuxSizeMismatch => "composite.aux_size_mismatch",
            Self::AuxLengthMismatch => "composite.aux_length_mismatch",
            Self::AuxInvalidSample => "composite.aux_invalid_sample",
            Self::InvalidStrength => "composite.invalid_strength",
            Self::KeyMismatch => "composite.key_mismatch",
            Self::OverBudget { .. } => "composite.over_budget",
        };
        write!(f, "{code}")
    }
}

impl std::error::Error for CompositeError {}

/// 规范 RGB 立方表：轴从快到慢 R/G/B，每点 RGB 三个连续 `f32`。
#[derive(Debug, Clone, PartialEq)]
pub struct LutCube {
    /// 单轴维长，三轴等长。
    pub size: u32,
    pub samples: Arc<[f32]>,
}

impl LutCube {
    /// 校验并封装立方表。
    ///
    /// # Errors
    ///
    /// 维度、长度或数值非法时返回 [`CompositeError`]。
    pub fn new(size: u32, samples: Arc<[f32]>) -> Result<Self, CompositeError> {
        if !(LUT_MIN_SIZE..=LUT_MAX_SIZE).contains(&size) {
            return Err(CompositeError::InvalidLutSize);
        }
        let per_axis = u64::from(size);
        let points = per_axis
            .checked_mul(per_axis)
            .and_then(|v| v.checked_mul(per_axis))
            .ok_or(CompositeError::InvalidLutSize)?;
        let needed = points
            .checked_mul(3)
            .ok_or(CompositeError::InvalidLutSize)?;
        if u64::try_from(samples.len()) != Ok(needed) {
            return Err(CompositeError::LutLengthMismatch);
        }
        if samples.iter().any(|v| !v.is_finite()) {
            return Err(CompositeError::LutNonFinite);
        }
        Ok(Self { size, samples })
    }

    #[must_use]
    pub fn content_id(&self) -> String {
        let mut parts = vec![format!("lut{}", self.size)];
        for value in self.samples.iter() {
            parts.push(format!("{:08x}", value.to_bits()));
        }
        digest(&parts)
    }

    /// 在 `[0,1]^3` 上做三线性采样；区间外保留输入 `rgb`（已声明的工作高光规则）。
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "索引已钳到 [0,size-1]，浮点插值系数在 [0,1]"
    )]
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        if rgb.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return rgb;
        }
        let n = self.size;
        let last = n - 1;
        let coord = |v: f32| {
            let t = f64::from(v) * f64::from(last);
            let base = t.floor();
            let frac = t - base;
            (base as u32, frac as f32)
        };
        let (x0, tx) = coord(rgb[0]);
        let (y0, ty) = coord(rgb[1]);
        let (z0, tz) = coord(rgb[2]);
        let x1 = (x0 + 1).min(last);
        let y1 = (y0 + 1).min(last);
        let z1 = (z0 + 1).min(last);
        let mut out = [0.0f32; 3];
        let at = |x: u32, y: u32, z: u32, c: usize| -> f32 {
            let index = (((z * n + y) * n + x) * 3 + c as u32) as usize;
            self.samples[index]
        };
        for (c, slot) in out.iter_mut().enumerate() {
            let c00 = at(x0, y0, z0, c) * (1.0 - tx) + at(x1, y0, z0, c) * tx;
            let c10 = at(x0, y1, z0, c) * (1.0 - tx) + at(x1, y1, z0, c) * tx;
            let c01 = at(x0, y0, z1, c) * (1.0 - tx) + at(x1, y0, z1, c) * tx;
            let c11 = at(x0, y1, z1, c) * (1.0 - tx) + at(x1, y1, z1, c) * tx;
            let c0 = c00 * (1.0 - ty) + c10 * ty;
            let c1 = c01 * (1.0 - ty) + c11 * ty;
            *slot = c0 * (1.0 - tz) + c1 * tz;
        }
        out
    }
}

/// 规范线性辅助图：与有效 S 同尺寸、非预乘 RGBA，按 S 像素中心 1:1 取样。
#[derive(Debug, Clone, PartialEq)]
pub struct AuxImage {
    pub width: u32,
    pub height: u32,
    pub samples: Arc<[f32]>,
}

impl AuxImage {
    /// 校验并封装辅助图。
    ///
    /// # Errors
    ///
    /// 尺寸、长度、数值或 alpha 非法时返回 [`CompositeError`]。
    pub fn new(
        width: u32,
        height: u32,
        samples: Arc<[f32]>,
        expected: (u32, u32),
    ) -> Result<Self, CompositeError> {
        if width == 0 || height == 0 || (width, height) != expected {
            return Err(CompositeError::AuxSizeMismatch);
        }
        let needed = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|p| p.checked_mul(4))
            .ok_or(CompositeError::AuxLengthMismatch)?;
        if u64::try_from(samples.len()) != Ok(needed) {
            return Err(CompositeError::AuxLengthMismatch);
        }
        for px in samples.as_chunks::<4>().0 {
            if px.iter().any(|v| !v.is_finite()) || !(0.0..=1.0).contains(&px[3]) {
                return Err(CompositeError::AuxInvalidSample);
            }
        }
        Ok(Self {
            width,
            height,
            samples,
        })
    }

    #[must_use]
    pub fn content_id(&self) -> String {
        let mut parts = vec![format!("aux{}x{}", self.width, self.height)];
        for value in self.samples.iter() {
            parts.push(format!("{:08x}", value.to_bits()));
        }
        digest(&parts)
    }

    /// S 像素中心的非预乘样本；矩形外返回透明，让混合退回主图。
    #[must_use]
    pub fn sample_pixel(&self, sx: u32, sy: u32) -> [f32; 4] {
        if sx >= self.width || sy >= self.height {
            return [0.0; 4];
        }
        let i = (sy as usize * self.width as usize + sx as usize) * 4;
        [
            self.samples[i],
            self.samples[i + 1],
            self.samples[i + 2],
            self.samples[i + 3],
        ]
    }
}

/// 一次已核对的复合绑定：两个资源槽 + 独立覆盖度 + 强度。
///
/// 覆盖度的请求键由服务侧从确切修订独立推导，附件不得为自身确立预期。
#[derive(Debug, Clone, PartialEq)]
pub struct CompositeBinding {
    pub lut: Arc<LutCube>,
    pub aux: Arc<AuxImage>,
    pub coverage: Arc<CoverageMap>,
    /// [0,1] 混合强度。
    pub strength: f32,
}

impl CompositeBinding {
    /// 校验绑定与请求键、快照源／显影键自洽，并核算并存字节上限。
    ///
    /// # Errors
    ///
    /// 见 [`CompositeError`]；覆盖度自身的栅格错误原样上报。
    pub fn validate(
        &self,
        expected: &AnalysisRequestKey,
        source_hex: &str,
        develop_key: &str,
    ) -> Result<(), CompositeError> {
        if !self.strength.is_finite() || !(0.0..=1.0).contains(&self.strength) {
            return Err(CompositeError::InvalidStrength);
        }
        if self.coverage.request() != expected
            || expected.source_hex != source_hex
            || expected.develop_key != develop_key
        {
            return Err(CompositeError::KeyMismatch);
        }
        let bytes = (self.lut.samples.len() + self.aux.samples.len()) as u64 * 4
            + self.coverage.samples().len() as u64 * 4;
        if bytes > COMPOSITE_MAX_BYTES {
            return Err(CompositeError::OverBudget {
                needed: bytes,
                limit: COMPOSITE_MAX_BYTES,
            });
        }
        Ok(())
    }

    /// 内容身份的规范文本；与源、显影键并列进入成像／计划身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "composite".to_string(),
            "lut".to_string(),
            self.lut.content_id(),
            "aux".to_string(),
            self.aux.content_id(),
            "coverage".to_string(),
            self.coverage.content_id().to_string(),
            "strength".to_string(),
            format!("{:08x}", self.strength.to_bits()),
        ];
        parts.extend(self.coverage.canonical());
        parts
    }

    /// 在共享接缝上施加复合：曲线后按 S 像素中心取样，混色前完成。
    ///
    /// `main` 是非预乘线性工作 RGBA；alpha 原样保留。
    pub fn apply(&self, main: &mut [f32; 4], sx: u32, sy: u32) {
        if self.strength == 0.0 {
            return;
        }
        let aux = self.aux.sample_pixel(sx, sy);
        let base = [main[0], main[1], main[2]];
        // 辅助图按 alpha 与主图线性插值得到查表输入 u。
        let mut u = [0.0f32; 3];
        for c in 0..3 {
            u[c] = base[c] + (aux[c] - base[c]) * aux[3];
        }
        let mapped = self.lut.sample(u);
        let weight = self.coverage.weight_at_pixel(sx, sy) * self.strength;
        for c in 0..3 {
            main[c] = base[c] + (mapped[c] - base[c]) * weight;
        }
    }
}

/// 把复合绑定追加到一份规范输入，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_composite_canonical(parts: &mut Vec<String>, binding: &CompositeBinding) {
    parts.extend(binding.canonical());
}

/// 分析消费者类型：复合覆盖度与局部曝光互不混用。
pub const COMPOSITE_COVERAGE_RESULT_TYPE: &str = "coverage.v1";

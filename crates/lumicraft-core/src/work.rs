//! 工作像素表示：扩展线性 sRGB、`f32` RGBA、非预乘。
//!
//! 契约（设计稿 §3、选型 §1）：
//! - 值域**不**限制在 `[0,1]`：负值与 `>1` 必须活到共享输出变换，否则高光与暗部
//!   的可区分性会在中途被抹掉（V06、V08）；
//! - alpha 是线性量，不做传递函数编码；
//! - `A == 0` 的像素按约定规范化为 RGBA 全 0，避免"透明下藏色"被混入边缘；
//! - 分配前做尺寸与乘法溢出检查，超预算明确失败而不是先分配再崩（V17）。

use core::fmt;
pub(crate) mod storage;
use storage::FloatSamples;

/// 每像素通道数：R、G、B、A。
pub const SAMPLES_PER_PIXEL: usize = 4;

/// 工作色彩表示标识。C03 只有一种，保留类型以便日后迁移不靠字符串猜测。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingColorSpace {
    /// sRGB 原色与白点、线性传递、允许扩展值。
    ExtendedLinearSrgb,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkError {
    /// 宽或高为 0。
    EmptyDimension,
    /// `宽 × 高 × 每像素字节` 溢出目标整数宽度。
    SizeOverflow,
    /// The OS would not provide the already checked sized allocation.
    AllocationFailed,
    /// 超过调用方给出的像素或字节上限。
    OverBudget { needed_pixels: u64, limit: u64 },
    /// 行长与尺寸不匹配：`data.len() < stride * height`。
    StrideMismatch {
        stride: usize,
        height: usize,
        actual: usize,
        expected_at_least: usize,
    },
}

impl fmt::Display for WorkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDimension => write!(f, "工作图尺寸不得为 0"),
            Self::AllocationFailed => write!(f, "工作图无法分配"),
            Self::SizeOverflow => write!(f, "工作图尺寸乘法溢出"),
            Self::OverBudget {
                needed_pixels,
                limit,
            } => write!(f, "工作图需要 {needed_pixels} 像素，超出上限 {limit} 像素"),
            Self::StrideMismatch {
                stride,
                height,
                actual,
                expected_at_least,
            } => write!(
                f,
                "行长不符：stride={stride} height={height} 至少需要 {expected_at_least} 个样本，实际 {actual}"
            ),
        }
    }
}

impl std::error::Error for WorkError {}

/// 估算 `width × height` 的 RGBA `f32` 缓冲字节数，溢出即返回 [`WorkError::SizeOverflow`]。
///
/// 分配前调用：让"超大尺寸"在拿到内存之前就被拦下（V17）。
///
/// # Errors
///
/// 尺寸含 0 时返回 [`WorkError::EmptyDimension`]；像素数或字节数溢出时返回
/// [`WorkError::SizeOverflow`]。
pub fn estimate_bytes(width: u32, height: u32) -> Result<usize, WorkError> {
    if width == 0 || height == 0 {
        return Err(WorkError::EmptyDimension);
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or(WorkError::SizeOverflow)?;
    let bytes = pixels
        .checked_mul(SAMPLES_PER_PIXEL as u64)
        .and_then(|v| v.checked_mul(core::mem::size_of::<f32>() as u64))
        .ok_or(WorkError::SizeOverflow)?;
    usize::try_from(bytes).map_err(|_| WorkError::SizeOverflow)
}

/// 带显式行跨距的 `f32` RGBA 工作图。
pub struct WorkingImage {
    width: u32,
    height: u32,
    /// 每行样本数，允许 `>= width * 4`（承接外部解码器的对齐跨距）。
    stride: usize,
    data: FloatSamples,
    color_space: WorkingColorSpace,
}

impl WorkingImage {
    /// 全 0 初始化的工作图（紧凑布局）。
    ///
    /// # Errors
    ///
    /// 尺寸含 0 或乘法溢出时报错。
    pub fn zeros(width: u32, height: u32) -> Result<Self, WorkError> {
        Self::with_limits(width, height, u64::MAX)
    }

    /// 带像素上限的构造：超预算返回 [`WorkError::OverBudget`]。
    ///
    /// # Errors
    ///
    /// 尺寸含 0、乘法溢出或超出 `max_pixels` 时报错，不进入分配。
    pub fn with_limits(width: u32, height: u32, max_pixels: u64) -> Result<Self, WorkError> {
        if width == 0 || height == 0 {
            return Err(WorkError::EmptyDimension);
        }
        let pixels = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or(WorkError::SizeOverflow)?;
        if pixels > max_pixels {
            return Err(WorkError::OverBudget {
                needed_pixels: pixels,
                limit: max_pixels,
            });
        }
        let stride = usize::try_from(u64::from(width) * SAMPLES_PER_PIXEL as u64)
            .map_err(|_| WorkError::SizeOverflow)?;
        let len = stride
            .checked_mul(usize::try_from(height).map_err(|_| WorkError::SizeOverflow)?)
            .ok_or(WorkError::SizeOverflow)?;
        Ok(Self {
            width,
            height,
            stride,
            data: FloatSamples::filled(len, 0.0)?,
            color_space: WorkingColorSpace::ExtendedLinearSrgb,
        })
    }

    /// 从已有样本缓冲构造，校验行长与总长。
    ///
    /// # Errors
    ///
    /// 尺寸非法、行长不足或缓冲过短时报错。
    pub fn from_samples(
        width: u32,
        height: u32,
        stride: usize,
        data: Vec<f32>,
    ) -> Result<Self, WorkError> {
        if width == 0 || height == 0 {
            return Err(WorkError::EmptyDimension);
        }
        let min_stride = usize::try_from(u64::from(width) * SAMPLES_PER_PIXEL as u64)
            .map_err(|_| WorkError::SizeOverflow)?;
        if stride < min_stride {
            return Err(WorkError::StrideMismatch {
                stride,
                height: height as usize,
                actual: data.len(),
                expected_at_least: min_stride * height as usize,
            });
        }
        let height_us = usize::try_from(height).map_err(|_| WorkError::SizeOverflow)?;
        let needed = stride
            .checked_mul(height_us)
            .ok_or(WorkError::SizeOverflow)?;
        if data.len() < needed {
            return Err(WorkError::StrideMismatch {
                stride,
                height: height_us,
                actual: data.len(),
                expected_at_least: needed,
            });
        }
        Ok(Self {
            width,
            height,
            stride,
            data: FloatSamples::Heap(data),
            color_space: WorkingColorSpace::ExtendedLinearSrgb,
        })
    }

    /// Copy using the same reclaimable storage for a large duplicate.
    ///
    /// # Errors
    /// Allocation of the identically sized private storage failed.
    pub fn try_clone(&self) -> Result<Self, WorkError> {
        Ok(Self {
            width: self.width,
            height: self.height,
            stride: self.stride,
            data: self.data.try_copy()?,
            color_space: self.color_space,
        })
    }

    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    #[must_use]
    pub const fn stride(&self) -> usize {
        self.stride
    }

    #[must_use]
    pub const fn color_space(&self) -> WorkingColorSpace {
        self.color_space
    }

    /// 读取像素；坐标越界返回 `None`，不 panic。
    #[must_use = "像素值未被使用"]
    pub fn pixel(&self, x: u32, y: u32) -> Option<[f32; SAMPLES_PER_PIXEL]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = self.index(x, y);
        Some([
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        ])
    }

    /// 写入像素。越界返回 `false`，不 panic：让上层把它当作区域校验失败。
    pub fn set_pixel(&mut self, x: u32, y: u32, px: [f32; SAMPLES_PER_PIXEL]) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let i = self.index(x, y);
        self.data[i..i + SAMPLES_PER_PIXEL].copy_from_slice(&px);
        true
    }

    #[must_use]
    pub fn data(&self) -> &[f32] {
        &self.data
    }

    #[must_use]
    pub fn as_slice(&self) -> &[f32] {
        &self.data
    }

    /// C19：O 网格上合成栈写入用的可变样点视图（含 stride 尾部填充）。
    pub fn as_slice_mut(&mut self) -> &mut [f32] {
        &mut self.data
    }

    const fn index(&self, x: u32, y: u32) -> usize {
        (y as usize) * self.stride + (x as usize) * SAMPLES_PER_PIXEL
    }

    /// 一次线性增益 `× 2^EV`。**不**钳位：扩展值必须保留（V06、V08）。
    ///
    /// 调用方负责保证同一快照只施加一次用户曝光（V08/V09 的双调检出）。
    pub fn apply_linear_gain(&mut self, gain: f32) {
        for chunk in self.data.chunks_mut(SAMPLES_PER_PIXEL) {
            for v in &mut chunk[..3] {
                *v *= gain;
            }
        }
    }

    /// 把 `A == 0` 的像素规范化为 RGBA 全 0。
    ///
    /// 透明下藏的颜色若留在缓冲里，缩放取样会把它混进可见边缘（V06）。
    pub fn normalize_fully_transparent(&mut self) -> usize {
        let mut touched = 0usize;
        for chunk in self.data.chunks_mut(SAMPLES_PER_PIXEL) {
            if chunk[3] == 0.0 && (chunk[0] != 0.0 || chunk[1] != 0.0 || chunk[2] != 0.0) {
                chunk.copy_from_slice(&[0.0, 0.0, 0.0, 0.0]);
                touched += 1;
            }
        }
        touched
    }

    /// 工作缓冲里 RGB 的最小值／最大值，供"扩展值确实活到输出前"的断言使用。
    #[must_use]
    pub fn rgb_range(&self) -> (f32, f32) {
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for chunk in self.data.chunks(SAMPLES_PER_PIXEL) {
            for v in &chunk[..3] {
                if *v < lo {
                    lo = *v;
                }
                if *v > hi {
                    hi = *v;
                }
            }
        }
        if lo == f32::INFINITY {
            (0.0, 0.0)
        } else {
            (lo, hi)
        }
    }
}

impl Clone for WorkingImage {
    fn clone(&self) -> Self {
        self.try_clone()
            .unwrap_or_else(|error| panic!("cannot duplicate work image: {error}"))
    }
}

impl fmt::Debug for WorkingImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不打印像素内容：诊断日志不应带图像数据。
        write!(
            f,
            "WorkingImage {}x{} stride={} {:?}",
            self.width, self.height, self.stride, self.color_space
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_matches_design_arithmetic() {
        // 设计稿：5568×3712 的 RGBA f32 单缓冲约 315 MiB
        let bytes = estimate_bytes(5568, 3712).expect("fits");
        assert_eq!(bytes, 5568 * 3712 * 16);
        // 用整数换算核对 MiB，避免 usize→f64 的精度告警
        let mib = bytes / (1024 * 1024);
        assert!((315..=316).contains(&mib), "实测 {mib} MiB");
    }

    #[test]
    fn zero_dimension_is_rejected_before_alloc() {
        assert_eq!(
            WorkingImage::zeros(0, 10).err(),
            Some(WorkError::EmptyDimension)
        );
        assert!(estimate_bytes(10, 0).is_err());
    }

    #[test]
    fn absurd_size_overflows_instead_of_allocating() {
        // u32::MAX 边长：乘法必须溢出而不是先算出错的字节数
        assert_eq!(
            estimate_bytes(u32::MAX, u32::MAX),
            Err(WorkError::SizeOverflow)
        );
        assert!(WorkingImage::with_limits(u32::MAX, 2, 1_000).is_err());
    }

    #[test]
    fn budget_limit_rejects_before_allocating() {
        let err = WorkingImage::with_limits(2000, 2000, 1_000).unwrap_err();
        assert_eq!(
            err,
            WorkError::OverBudget {
                needed_pixels: 4_000_000,
                limit: 1_000
            }
        );
    }

    #[test]
    fn stride_smaller_than_row_is_rejected() {
        let err = WorkingImage::from_samples(4, 2, 12, vec![0.0; 24]).unwrap_err();
        assert!(matches!(err, WorkError::StrideMismatch { .. }));
    }

    #[test]
    fn short_buffer_is_rejected() {
        let err = WorkingImage::from_samples(4, 2, 16, vec![0.0; 31]).unwrap_err();
        assert_eq!(
            err,
            WorkError::StrideMismatch {
                stride: 16,
                height: 2,
                actual: 31,
                expected_at_least: 32
            }
        );
    }

    #[test]
    fn padded_stride_rows_roundtrip() {
        // 每行多留 4 个样本（1 像素填充），取值仍须落在正确的行上
        let mut img = WorkingImage::from_samples(2, 2, 12, vec![0.0; 24]).unwrap();
        assert!(img.set_pixel(1, 1, [0.25, 0.5, 0.75, 1.0]));
        assert_eq!(img.pixel(1, 1), Some([0.25, 0.5, 0.75, 1.0]));
        // 填充区不应被当成像素
        assert_eq!(img.pixel(2, 0), None);
        assert_eq!(img.pixel(0, 2), None);
    }

    #[test]
    fn gain_keeps_values_above_one() {
        let mut img = WorkingImage::zeros(1, 1).unwrap();
        img.set_pixel(0, 0, [0.75, 0.5, 0.25, 1.0]);
        img.apply_linear_gain(2.0);
        assert_eq!(img.pixel(0, 0), Some([1.5, 1.0, 0.5, 1.0]));
        // alpha 不得被增益改动
        assert_eq!(img.rgb_range(), (0.5, 1.5));
    }

    #[test]
    fn gain_can_produce_negative_from_negative() {
        let mut img = WorkingImage::zeros(1, 1).unwrap();
        img.set_pixel(0, 0, [-0.2, 0.0, 1.2, 1.0]);
        img.apply_linear_gain(2.0);
        let px = img.pixel(0, 0).unwrap();
        assert!(px[0] < 0.0 && px[2] > 1.0);
    }

    #[test]
    fn fully_transparent_pixels_lose_hidden_color() {
        let mut img = WorkingImage::zeros(3, 1).unwrap();
        img.set_pixel(0, 0, [1.0, 0.0, 1.0, 0.0]);
        img.set_pixel(1, 0, [0.0, 0.0, 0.0, 0.0]);
        img.set_pixel(2, 0, [0.4, 0.4, 0.4, 0.5]);
        let touched = img.normalize_fully_transparent();
        assert_eq!(touched, 1, "只有一个像素需要规范化");
        assert_eq!(img.pixel(0, 0), Some([0.0, 0.0, 0.0, 0.0]));
        assert_eq!(img.pixel(2, 0), Some([0.4, 0.4, 0.4, 0.5]));
    }

    #[test]
    fn debug_output_does_not_leak_pixels() {
        let mut img = WorkingImage::zeros(2, 2).unwrap();
        img.set_pixel(0, 0, [0.111_111, 0.0, 0.0, 1.0]);
        let text = format!("{img:?}");
        assert!(!text.contains("0.111111"), "Debug 不应打印像素值: {text}");
        assert!(text.contains("2x2"));
    }
}

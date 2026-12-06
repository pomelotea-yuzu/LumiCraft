//! 外部成像输入的绑定契约（BR02）。
//!
//! 引用由「输入槽 + 规范内容 ID + 解释版本」组成；候选定位、路径与原字节摘要都不是身份。
//! 服务先把候选字节解码成规范样点，再用解码结果核对内容和解释；这里不打开任何文件。
//! 显影缓存键不消费这些内容，只有成像／计划身份会随引用变化。

use std::fmt;
use std::sync::Arc;

/// 本 Change 唯一的合成样点表类型与规范布局版本。
pub const TABLE_KIND: &str = "lumicraft.synthetic.sample_table";
pub const TABLE_LAYOUT_VERSION: u32 = 1;
/// 两种受支持解释：换解释必须改成像身份，不能伪装成存储重排。
pub const SUPPORTED_INTERPRETATIONS: [u32; 2] = [1, 2];

/// 步骤内的输入槽。发布后语义固定；C13 再定义实际槽位分配。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InputSlot(pub u32);

/// 已验证引用的最小契约。无路径、无文件名、无原字节摘要。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExternalRef {
    pub slot: InputSlot,
    /// 规范样点内容的摘要；由 [`SampleTable::content_id`] 得出。
    pub content_id: String,
    /// 独立描述「如何使用这张表」，与存储布局版本无关。
    pub interpretation: u32,
}

impl ExternalRef {
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "slot".to_string(),
            self.slot.0.to_string(),
            "content".to_string(),
            self.content_id.clone(),
            "interpretation".to_string(),
            self.interpretation.to_string(),
        ]
    }
}

/// 候选的存储表示；服务按它解码，不信任候选自报的内容 ID。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisOrder {
    /// 规范轴序：y 外层、x 内层、通道最内层。
    RowMajor,
    /// x 与 y 互换存储，解码时先还原。
    ColumnMajor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    Little,
    Big,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageLayout {
    pub axis: AxisOrder,
    pub byte_order: ByteOrder,
}

impl StorageLayout {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match (self.axis, self.byte_order) {
            (AxisOrder::RowMajor, ByteOrder::Little) => "row-le",
            (AxisOrder::RowMajor, ByteOrder::Big) => "row-be",
            (AxisOrder::ColumnMajor, ByteOrder::Little) => "column-le",
            (AxisOrder::ColumnMajor, ByteOrder::Big) => "column-be",
        }
    }

    /// 存储索引 → 规范索引，按 (x, y, c) 给出。
    #[must_use]
    pub const fn canonical_index(
        self,
        x: u32,
        y: u32,
        c: u32,
        width: u32,
        height: u32,
        channels: u32,
    ) -> usize {
        let (major, major_len, minor) = match self.axis {
            AxisOrder::RowMajor => (y, width, x),
            AxisOrder::ColumnMajor => (x, height, y),
        };
        ((major * major_len + minor) * channels + c) as usize
    }
}

/// 解码后的规范样点表。规范顺序恒为 y → x → channel，有限 `f32`。
#[derive(Debug, Clone, PartialEq)]
pub struct SampleTable {
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    pub samples: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalError {
    InvalidDimensions,
    InvalidLength,
    NonFiniteSample,
    UnsupportedInterpretation,
    SlotLimit,
    DuplicateSlot,
    MissingBinding,
    ReferenceMismatch,
    ContentMismatch,
}

impl fmt::Display for ExternalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = match self {
            Self::InvalidDimensions => "invalid_dimensions",
            Self::InvalidLength => "invalid_length",
            Self::NonFiniteSample => "non_finite_sample",
            Self::UnsupportedInterpretation => "unsupported_interpretation",
            Self::SlotLimit => "slot_limit",
            Self::DuplicateSlot => "duplicate_slot",
            Self::MissingBinding => "missing_binding",
            Self::ReferenceMismatch => "reference_mismatch",
            Self::ContentMismatch => "content_mismatch",
        };
        write!(f, "{code}")
    }
}

impl std::error::Error for ExternalError {}

/// 带长度前缀的 FNV-1a/64；原字节摘要与规范内容摘要共用这一份，不用近似比较。
#[must_use]
pub fn digest_bytes(bytes: &[u8]) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash ^= 0xFF;
    hash = hash.wrapping_mul(PRIME);
    format!("{hash:016x}")
}

impl SampleTable {
    /// 按固定字节序的固定布局写出规范内容：类型前缀 + 布局版本 + 维度 + 通道 + 样点。
    /// 与候选的存储表示无关，因此等价表示得到逐字节相同的规范内容。
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(TABLE_KIND.len() + 20 + self.samples.len() * 4);
        out.extend_from_slice(TABLE_KIND.as_bytes());
        out.extend_from_slice(&TABLE_LAYOUT_VERSION.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        for sample in &self.samples {
            out.extend_from_slice(&sample.to_bits().to_le_bytes());
        }
        out
    }

    #[must_use]
    pub fn content_id(&self) -> String {
        digest_bytes(&self.canonical_bytes())
    }

    /// 从候选原字节解码；不信任候选自报的内容 ID，非法尺寸／长度／非有限值一律拒绝。
    ///
    /// # Errors
    ///
    /// 见 [`ExternalError`]。
    pub fn from_stored_bytes(
        bytes: &[u8],
        width: u32,
        height: u32,
        channels: u32,
        layout: StorageLayout,
    ) -> Result<Self, ExternalError> {
        if width == 0 || height == 0 || channels == 0 {
            return Err(ExternalError::InvalidDimensions);
        }
        let count = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(u64::from(channels)))
            .ok_or(ExternalError::InvalidDimensions)?;
        let expected = count
            .checked_mul(4)
            .ok_or(ExternalError::InvalidDimensions)?;
        if u64::try_from(bytes.len()) != Ok(expected) {
            return Err(ExternalError::InvalidLength);
        }
        let mut samples =
            vec![0.0f32; usize::try_from(count).map_err(|_| ExternalError::InvalidDimensions)?];
        for x in 0..width {
            for y in 0..height {
                for c in 0..channels {
                    let source = layout.canonical_index(x, y, c, width, height, channels) * 4;
                    let target = ((y * width + x) * channels + c) as usize;
                    let raw = match layout.byte_order {
                        ByteOrder::Little => u32::from_le_bytes([
                            bytes[source],
                            bytes[source + 1],
                            bytes[source + 2],
                            bytes[source + 3],
                        ]),
                        ByteOrder::Big => u32::from_be_bytes([
                            bytes[source],
                            bytes[source + 1],
                            bytes[source + 2],
                            bytes[source + 3],
                        ]),
                    };
                    let value = f32::from_bits(raw);
                    if !value.is_finite() {
                        return Err(ExternalError::NonFiniteSample);
                    }
                    samples[target] = value;
                }
            }
        }
        Ok(Self {
            width,
            height,
            channels,
            samples,
        })
    }

    #[must_use]
    pub fn sample(&self, x: u32, y: u32, c: u32) -> f32 {
        let index = ((y * self.width + x) * self.channels + c) as usize;
        self.samples[index]
    }

    /// 按线性亮度选列；样点表宽度很小，转换在这里集中并显式限定范围。
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    pub fn column_for_luma(&self, y: f32) -> u32 {
        let width = y.clamp(0.0, 1.0) * self.width as f32;
        (width as u32).min(self.width - 1)
    }
}

/// 绑定对象的最后持有者令牌。核心只负责在最后一个 `Arc` 释放时回调，不知道预算实现。
pub struct InputLease {
    release: Option<Box<dyn FnOnce() + Send + Sync>>,
}

impl InputLease {
    #[must_use]
    pub fn new(release: impl FnOnce() + Send + Sync + 'static) -> Self {
        Self {
            release: Some(Box::new(release)),
        }
    }
}

impl Drop for InputLease {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

impl fmt::Debug for InputLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InputLease")
    }
}

impl PartialEq for InputLease {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// 一份已核对的输入。租约随最后一个持有者归还，视图与票共享同一个只读对象。
#[derive(Debug, Clone, PartialEq)]
pub struct BoundInput {
    pub reference: ExternalRef,
    pub table: Arc<SampleTable>,
    /// 实际读取的原字节摘要；只用于追溯，不参与内容校验。
    pub raw_digest: String,
    /// 实际读取的表示描述；同上。
    pub representation: &'static str,
    /// 内容摘要，等价于 `table.content_id()`；留在票里便于对照。
    pub content_id: String,
    /// 由服务安装的归还回调；不参与身份。
    pub lease: Option<Arc<InputLease>>,
}

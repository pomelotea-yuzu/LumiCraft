//! C13 · 有界 `.cube` 导入器：候选文本 → 规范 `f32` 样点。
//!
//! 只认内容，不认扩展名；流式逐行读入，单行与整文件都有硬上限，不按未经检查的尺寸
//! 分配，也不把整份文本装进大字符串再分词。维数先由头部确定，调用方据此先租预算再
//! 分配样点缓冲，因此这里不预留任何与文件大小相关的内存。
//!
//! 支持子集由 C13-02 锁定：UTF-8（可带 BOM）、空行、`#` 注释（可尾随）、可选 `TITLE`、
//! 必填 `LUT_3D_SIZE`（2–65）、恰好 `N³` 行 RGB 三元样点（R 最快，其次 G、B），域可省略、
//! 用成对的单位 `DOMAIN_MIN`／`DOMAIN_MAX`，或用单个 `LUT_3D_INPUT_RANGE 0 1`，不混用。
//!
//! V4-13：本机样本的失败项均为带控制字节的二进制容器而非编码异常，因此继续拒绝 UTF-16
//! 与局部非 UTF-8 元数据，并将二进制内容单列为 `binary_content` 以便给出可执行提示。

use std::fmt;
use std::io::BufRead;

use lumicraft_core::{LUT_MAX_SIZE, LUT_MIN_SIZE};

/// 单个候选文件的最大字节数。
pub const CUBE_MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// 单行的最大字节数（含换行）。
pub const CUBE_MAX_LINE_BYTES: usize = 4096;

/// 导入失败分类。稳定码不含用户数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CubeError {
    /// 读入失败。
    ReadFailed,
    /// 实际读入字节超过文件上限。
    FileTooLarge,
    /// 单行超过行上限。
    LineTooLong,
    /// 不是合法 UTF-8。
    InvalidEncoding,
    /// 内容含 NUL 或其他控制字节，不是 `.cube` 文本（常见于压缩／加密容器）。
    BinaryContent,
    /// 未知指令。
    UnknownDirective,
    /// 头部字段重复。
    DuplicateHeader,
    /// 头部字段出现在首个样点之后。
    HeaderAfterSample,
    /// 缺 `LUT_3D_SIZE`，或样点先于它出现。
    MissingSize,
    /// `LUT_3D_SIZE` 不是 2–65 的整数。
    InvalidSize,
    /// 1D 表或混合表。
    UnsupportedTable,
    /// `DOMAIN_MIN`／`DOMAIN_MAX` 只出现一半。
    IncompleteDomain,
    /// 域声明混用两种写法。
    MixedDomain,
    /// 域不是单位域。
    UnsupportedDomain,
    /// 样点行不是三个有限 `f32`。
    InvalidSample,
    /// 样点行数与 `N³` 不符（短表或多行）。
    SampleCountMismatch,
}

impl fmt::Display for CubeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = match self {
            Self::ReadFailed => "read_failed",
            Self::FileTooLarge => "file_too_large",
            Self::LineTooLong => "line_too_long",
            Self::InvalidEncoding => "invalid_encoding",
            Self::BinaryContent => "binary_content",
            Self::UnknownDirective => "unknown_directive",
            Self::DuplicateHeader => "duplicate_header",
            Self::HeaderAfterSample => "header_after_sample",
            Self::MissingSize => "missing_size",
            Self::InvalidSize => "invalid_size",
            Self::UnsupportedTable => "unsupported_table",
            Self::IncompleteDomain => "incomplete_domain",
            Self::MixedDomain => "mixed_domain",
            Self::UnsupportedDomain => "unsupported_domain",
            Self::InvalidSample => "invalid_sample",
            Self::SampleCountMismatch => "sample_count_mismatch",
        };
        write!(f, "cube.{code}")
    }
}

impl std::error::Error for CubeError {}

/// 读入上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CubeLimits {
    /// 整份候选文件的字节上限。
    pub max_file_bytes: u64,
    /// 单行字节上限（含换行）。
    pub max_line_bytes: usize,
}

impl Default for CubeLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: CUBE_MAX_FILE_BYTES,
            max_line_bytes: CUBE_MAX_LINE_BYTES,
        }
    }
}

/// 头部结论：维长、可选标题与已读字节数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CubeHeader {
    /// 单轴维长。
    pub size: u32,
    /// `TITLE` 文本（已去掉包裹引号）；没有则为空。
    pub title: Option<String>,
    /// 到首个样点行之前实际读入的字节数。
    pub bytes_read: u64,
}

/// `N³ × 3 × 4` 的 checked 换算：先算维数乘积，再决定要不要租预算。
#[must_use]
pub fn cube_sample_bytes(size: u32) -> Option<u64> {
    u64::from(size)
        .checked_mul(u64::from(size))
        .and_then(|plane| plane.checked_mul(u64::from(size)))
        .and_then(|points| points.checked_mul(3))
        .and_then(|values| values.checked_mul(4))
}

/// 样点总数（`N³ × 3`）。
#[must_use]
pub fn cube_sample_count(size: u32) -> Option<usize> {
    usize::try_from(u64::from(size) * u64::from(size) * u64::from(size) * 3).ok()
}

/// 流式 `.cube` 读入器：头部与样点分两段读，中间由调用方先租预算再分配。
pub struct CubeReader<R> {
    inner: R,
    limits: CubeLimits,
    bytes_read: u64,
    pending: Option<Vec<u8>>,
    first_line: bool,
}

impl<R: BufRead> CubeReader<R> {
    /// 包装一个已缓冲的读入源。
    #[must_use]
    pub fn new(inner: R, limits: CubeLimits) -> Self {
        Self {
            inner,
            limits,
            bytes_read: 0,
            pending: None,
            first_line: true,
        }
    }

    /// 读头部：到首个样点行为止。样点行留在内部，等 [`Self::read_samples`] 接着读。
    ///
    /// # Errors
    ///
    /// 见 [`CubeError`]。
    pub fn read_header(&mut self) -> Result<CubeHeader, CubeError> {
        let mut size: Option<u32> = None;
        let mut title: Option<String> = None;
        let mut domain_min = false;
        let mut domain_max = false;
        let mut input_range = false;
        while let Some(raw) = self.next_line()? {
            let text = strip_comment(&raw)?;
            let tokens: Vec<&str> = text.split_whitespace().collect();
            let Some(first) = tokens.first() else {
                continue;
            };
            if first.parse::<f32>().is_ok() {
                if size.is_none() {
                    return Err(CubeError::MissingSize);
                }
                self.pending = Some(raw);
                break;
            }
            match *first {
                "TITLE" => {
                    if title.is_some() {
                        return Err(CubeError::DuplicateHeader);
                    }
                    title = Some(unquote(text[first.len()..].trim()));
                }
                "LUT_3D_SIZE" => {
                    if size.is_some() {
                        return Err(CubeError::DuplicateHeader);
                    }
                    size = Some(parse_size(&tokens)?);
                }
                "LUT_1D_SIZE" => return Err(CubeError::UnsupportedTable),
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    if input_range {
                        return Err(CubeError::MixedDomain);
                    }
                    let is_min = *first == "DOMAIN_MIN";
                    if (is_min && domain_min) || (!is_min && domain_max) {
                        return Err(CubeError::DuplicateHeader);
                    }
                    require_unit_triplet(&tokens, is_min)?;
                    if is_min {
                        domain_min = true;
                    } else {
                        domain_max = true;
                    }
                }
                "LUT_3D_INPUT_RANGE" => {
                    if domain_min || domain_max {
                        return Err(CubeError::MixedDomain);
                    }
                    if input_range {
                        return Err(CubeError::DuplicateHeader);
                    }
                    require_unit_range(&tokens)?;
                    input_range = true;
                }
                _ => return Err(CubeError::UnknownDirective),
            }
        }
        let size = size.ok_or(CubeError::MissingSize)?;
        if domain_min != domain_max {
            return Err(CubeError::IncompleteDomain);
        }
        Ok(CubeHeader {
            size,
            title,
            bytes_read: self.bytes_read,
        })
    }

    /// 读样点：恰好 `N³` 行，每行三个有限 `f32`；`-0` 规范成 `+0`，不重采样。
    ///
    /// `out` 由调用方按 [`cube_sample_count`] 预先分配；这里只按已核对的上限写入。
    ///
    /// # Errors
    ///
    /// 见 [`CubeError`]。
    pub fn read_samples(
        &mut self,
        header: &CubeHeader,
        out: &mut Vec<f32>,
    ) -> Result<(), CubeError> {
        let expected = cube_sample_count(header.size).ok_or(CubeError::InvalidSize)?;
        while let Some(raw) = self.next_line()? {
            let text = strip_comment(&raw)?;
            let tokens: Vec<&str> = text.split_whitespace().collect();
            if tokens.is_empty() {
                continue;
            }
            if tokens.first().and_then(|t| t.parse::<f32>().ok()).is_none() {
                return Err(CubeError::HeaderAfterSample);
            }
            if tokens.len() != 3 {
                return Err(CubeError::InvalidSample);
            }
            if out.len() + 3 > expected {
                return Err(CubeError::SampleCountMismatch);
            }
            for token in &tokens {
                let value = token.parse::<f32>().map_err(|_| CubeError::InvalidSample)?;
                if !value.is_finite() {
                    return Err(CubeError::InvalidSample);
                }
                // 负零规范成正零：同一份表不该因为写法不同得到两份规范内容。
                out.push(if value == 0.0 { 0.0 } else { value });
            }
        }
        if out.len() != expected {
            return Err(CubeError::SampleCountMismatch);
        }
        Ok(())
    }

    /// 读下一行原始字节（含换行）；EOF 返回 `None`。
    fn next_line(&mut self) -> Result<Option<Vec<u8>>, CubeError> {
        if let Some(line) = self.pending.take() {
            return Ok(Some(line));
        }
        let mut line = Vec::new();
        loop {
            let chunk = {
                let available = self.inner.fill_buf().map_err(|_| CubeError::ReadFailed)?;
                if available.is_empty() {
                    break;
                }
                let take = available
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .map_or(available.len(), |index| index + 1);
                available[..take].to_vec()
            };
            self.inner.consume(chunk.len());
            self.bytes_read = self
                .bytes_read
                .checked_add(chunk.len() as u64)
                .ok_or(CubeError::FileTooLarge)?;
            if self.bytes_read > self.limits.max_file_bytes {
                return Err(CubeError::FileTooLarge);
            }
            line.extend_from_slice(&chunk);
            if line.len() > self.limits.max_line_bytes {
                return Err(CubeError::LineTooLong);
            }
            if chunk.last() == Some(&b'\n') {
                break;
            }
        }
        if line.is_empty() {
            return Ok(None);
        }
        if self.first_line {
            self.first_line = false;
            if let Some(rest) = line.strip_prefix(b"\xEF\xBB\xBF") {
                line = rest.to_vec();
            }
        }
        Ok(Some(line))
    }
}

/// 去掉注释与首尾空白；二进制控制字节与非法 UTF-8 分别拒绝。
fn strip_comment(raw: &[u8]) -> Result<&str, CubeError> {
    // UTF-16 BOM 是可识别的非 UTF-8 编码；样本里没有，按拒绝原因报告而不是当成二进制。
    if raw.starts_with(&[0xFF, 0xFE]) || raw.starts_with(&[0xFE, 0xFF]) {
        return Err(CubeError::InvalidEncoding);
    }
    let has_control = raw
        .iter()
        .any(|byte| (*byte < 0x20 && !matches!(*byte, b'\t' | b'\r' | b'\n')) || *byte == 0x7F);
    if has_control {
        return Err(CubeError::BinaryContent);
    }
    let text = std::str::from_utf8(raw).map_err(|_| CubeError::InvalidEncoding)?;
    let text = match text.find('#') {
        Some(index) => &text[..index],
        None => text,
    };
    Ok(text.trim())
}

fn unquote(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_size(tokens: &[&str]) -> Result<u32, CubeError> {
    if tokens.len() != 2 {
        return Err(CubeError::InvalidSize);
    }
    let size = tokens[1]
        .parse::<u32>()
        .map_err(|_| CubeError::InvalidSize)?;
    if !(LUT_MIN_SIZE..=LUT_MAX_SIZE).contains(&size) {
        return Err(CubeError::InvalidSize);
    }
    Ok(size)
}

#[allow(clippy::float_cmp, reason = "域必须逐值等于单位域；近似相等不算支持")]
fn require_unit_triplet(tokens: &[&str], is_min: bool) -> Result<(), CubeError> {
    if tokens.len() != 4 {
        return Err(CubeError::UnsupportedDomain);
    }
    let want = if is_min { 0.0f32 } else { 1.0f32 };
    for token in &tokens[1..] {
        let value = token
            .parse::<f32>()
            .map_err(|_| CubeError::UnsupportedDomain)?;
        if value != want {
            return Err(CubeError::UnsupportedDomain);
        }
    }
    Ok(())
}

#[allow(clippy::float_cmp, reason = "域必须逐值等于单位域；近似相等不算支持")]
fn require_unit_range(tokens: &[&str]) -> Result<(), CubeError> {
    if tokens.len() != 3 {
        return Err(CubeError::UnsupportedDomain);
    }
    let low = tokens[1]
        .parse::<f32>()
        .map_err(|_| CubeError::UnsupportedDomain)?;
    let high = tokens[2]
        .parse::<f32>()
        .map_err(|_| CubeError::UnsupportedDomain)?;
    if low != 0.0 || high != 1.0 {
        return Err(CubeError::UnsupportedDomain);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{
        CUBE_MAX_LINE_BYTES, CubeError, CubeLimits, CubeReader, cube_sample_bytes,
        cube_sample_count,
    };
    use std::fmt::Write as _;
    use std::io::BufReader;

    fn samples(size: u32) -> String {
        let mut text = String::new();
        let last = f32::from(u16::try_from(size - 1).unwrap());
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    let _ = writeln!(
                        text,
                        "{} {} {}",
                        f32::from(u16::try_from(r).unwrap()) / last,
                        f32::from(u16::try_from(g).unwrap()) / last,
                        f32::from(u16::try_from(b).unwrap()) / last
                    );
                }
            }
        }
        text
    }

    fn parse(text: &str) -> Result<(u32, Vec<f32>), CubeError> {
        let mut reader = CubeReader::new(BufReader::new(text.as_bytes()), CubeLimits::default());
        let header = reader.read_header()?;
        let mut out = Vec::with_capacity(cube_sample_count(header.size).unwrap());
        reader.read_samples(&header, &mut out)?;
        Ok((header.size, out))
    }

    fn header_only(text: &str) -> Result<u32, CubeError> {
        let mut reader = CubeReader::new(BufReader::new(text.as_bytes()), CubeLimits::default());
        Ok(reader.read_header()?.size)
    }

    #[test]
    fn minimal_table_parses_with_r_fastest_axis_order() {
        let text = format!("LUT_3D_SIZE 2\n{}", samples(2));
        let (size, out) = parse(&text).unwrap();
        assert_eq!(size, 2);
        assert_eq!(out.len(), 24);
        // R 最快：前两行只差 R，G 与 B 不变。
        assert_eq!(&out[0..3], &[0.0, 0.0, 0.0]);
        assert_eq!(&out[3..6], &[1.0, 0.0, 0.0]);
        assert_eq!(&out[6..9], &[0.0, 1.0, 0.0]);
    }

    #[test]
    fn comments_blank_lines_bom_title_and_unit_domains_are_accepted() {
        let text = format!(
            "\u{feff}# 头部注释\nTITLE \"My Look\"  # 尾随注释\nLUT_3D_SIZE 2\n\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n{}",
            samples(2)
        );
        let mut reader = CubeReader::new(BufReader::new(text.as_bytes()), CubeLimits::default());
        let header = reader.read_header().unwrap();
        assert_eq!(header.size, 2);
        assert_eq!(header.title.as_deref(), Some("My Look"));
        let mut out = Vec::with_capacity(24);
        reader.read_samples(&header, &mut out).unwrap();
        assert_eq!(out.len(), 24);
    }

    #[test]
    fn input_range_is_accepted_but_must_not_mix_with_domain_pair() {
        let text = format!("LUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0 1\n{}", samples(2));
        assert_eq!(header_only(&text).unwrap(), 2);
        let mixed = "LUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0 1\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n";
        assert_eq!(header_only(mixed), Err(CubeError::MixedDomain));
    }

    #[test]
    fn negative_zero_is_normalized_to_positive_zero() {
        let text = "LUT_3D_SIZE 2\n-0.0 -0 -0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n";
        let (_, out) = parse(text).unwrap();
        assert_eq!(out[0].to_bits(), 0.0f32.to_bits());
        assert_eq!(out[1].to_bits(), 0.0f32.to_bits());
        assert_eq!(out[2].to_bits(), 0.0f32.to_bits());
    }

    #[test]
    fn table_driven_rejections() {
        let body = samples(2);
        let cases: Vec<(&str, String, CubeError)> = vec![
            (
                "尺寸过小",
                "LUT_3D_SIZE 1\n".to_string(),
                CubeError::InvalidSize,
            ),
            (
                "尺寸过大",
                "LUT_3D_SIZE 66\n".to_string(),
                CubeError::InvalidSize,
            ),
            ("缺尺寸", body.clone(), CubeError::MissingSize),
            (
                "样点先于尺寸",
                format!("0 0 0\nLUT_3D_SIZE 2\n{body}"),
                CubeError::MissingSize,
            ),
            (
                "短表",
                format!(
                    "LUT_3D_SIZE 2\n{}",
                    body.lines().take(7).collect::<Vec<_>>().join("\n")
                ),
                CubeError::SampleCountMismatch,
            ),
            (
                "多行",
                format!("LUT_3D_SIZE 2\n{body}0 0 0\n"),
                CubeError::SampleCountMismatch,
            ),
            (
                "非法样点",
                format!("LUT_3D_SIZE 2\n{}", body.replacen("0 0 0\n", "0 x 0\n", 1)),
                CubeError::InvalidSample,
            ),
            (
                "非有限样点",
                format!(
                    "LUT_3D_SIZE 2\n{}",
                    body.replacen("0 0 0\n", "nan 0 0\n", 1)
                ),
                CubeError::InvalidSample,
            ),
            (
                "样点列数不对",
                format!("LUT_3D_SIZE 2\n{}", body.replacen("0 0 0\n", "0 0\n", 1)),
                CubeError::InvalidSample,
            ),
            (
                "重复头",
                format!("LUT_3D_SIZE 2\nLUT_3D_SIZE 2\n{body}"),
                CubeError::DuplicateHeader,
            ),
            (
                "重复 TITLE",
                format!("TITLE a\nTITLE b\nLUT_3D_SIZE 2\n{body}"),
                CubeError::DuplicateHeader,
            ),
            (
                "未知指令",
                format!("LUT_3D_SIZE 2\nFOO 1\n{body}"),
                CubeError::UnknownDirective,
            ),
            (
                "1D 表",
                format!("LUT_1D_SIZE 4\nLUT_3D_SIZE 2\n{body}"),
                CubeError::UnsupportedTable,
            ),
            (
                "非单位域",
                format!("LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n{body}"),
                CubeError::UnsupportedDomain,
            ),
            (
                "域不完整",
                format!("LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\n{body}"),
                CubeError::IncompleteDomain,
            ),
            (
                "头部在样点之后",
                "LUT_3D_SIZE 2\n0 0 0\nTITLE late\n".to_string(),
                CubeError::HeaderAfterSample,
            ),
        ];
        for (name, text, want) in cases {
            assert_eq!(parse(&text), Err(want), "{name}");
        }
    }

    #[test]
    fn utf8_title_comment_and_crlf_are_accepted() {
        let body = samples(2).replace('\n', "\r\n");
        let text = format!("# 中文注释：拍摄风格\r\nTITLE \"暖调 01\"\r\nLUT_3D_SIZE 2\r\n{body}");
        let mut reader = CubeReader::new(BufReader::new(text.as_bytes()), CubeLimits::default());
        let header = reader.read_header().unwrap();
        assert_eq!(header.title.as_deref(), Some("暖调 01"));
        let mut out = Vec::new();
        reader.read_samples(&header, &mut out).unwrap();
        assert_eq!(out.len(), 24);
    }

    #[test]
    fn binary_content_and_encoding_failures_keep_distinct_reasons() {
        // 本机 30 份失败样本均为可打印签名后跟控制字节的二进制容器（非文本 .cube）。
        let mut binary = b"LUT0".to_vec();
        binary.extend_from_slice(&[0x01, 0x00, 0x00, 0x00, 0x10, 0x80, 0x0D, 0x00]);
        let mut reader = CubeReader::new(BufReader::new(binary.as_slice()), CubeLimits::default());
        assert_eq!(reader.read_header(), Err(CubeError::BinaryContent));

        let mut utf16 = vec![0xFF, 0xFE];
        for unit in "LUT_3D_SIZE 2\n".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        let mut reader = CubeReader::new(BufReader::new(utf16.as_slice()), CubeLimits::default());
        assert_eq!(reader.read_header(), Err(CubeError::InvalidEncoding));

        let invalid_comment = b"LUT_3D_SIZE 2\n# \xFF\xFE\n0 0 0\n".to_vec();
        let mut reader = CubeReader::new(
            BufReader::new(invalid_comment.as_slice()),
            CubeLimits::default(),
        );
        assert_eq!(reader.read_header(), Err(CubeError::InvalidEncoding));
    }

    #[test]
    fn line_and_file_limits_are_enforced_while_streaming() {
        let long_line = format!("LUT_3D_SIZE 2\n# {}\n", "x".repeat(CUBE_MAX_LINE_BYTES));
        let mut reader =
            CubeReader::new(BufReader::new(long_line.as_bytes()), CubeLimits::default());
        assert_eq!(reader.read_header(), Err(CubeError::LineTooLong));

        let limits = CubeLimits {
            max_file_bytes: 16,
            max_line_bytes: CUBE_MAX_LINE_BYTES,
        };
        let mut reader = CubeReader::new(
            BufReader::new(b"LUT_3D_SIZE 2\n# tail\n".as_slice()),
            limits,
        );
        assert_eq!(reader.read_header(), Err(CubeError::FileTooLarge));
    }

    #[test]
    fn sample_byte_math_is_checked() {
        assert_eq!(cube_sample_bytes(2), Some(96));
        assert_eq!(cube_sample_bytes(65), Some(3_295_500));
        assert_eq!(cube_sample_count(2), Some(24));
        assert_eq!(cube_sample_bytes(u32::MAX), None);
    }
}

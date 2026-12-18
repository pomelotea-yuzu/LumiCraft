//! BR03 · 分析结果契约：请求键、规范软蒙版、S 网格采样与测试消费者。
//!
//! 设计分工（`openspec/changes/2026-12-06-align-analysis-results/design.md` D1–D3）：
//! - 请求键只含**实际分析输入**：源身份、显影键、方向校正后的 S 尺寸、结果类型、
//!   供应者／解释版本和规格版本；修订、视口与下游强度不在其中。
//! - 结果是不可变的规范覆盖度图：紧凑行序单通道 `f32`、覆盖 S 内整数半开矩形、
//!   独立 x/y 尺度。平台缓冲与原生坐标只在适配层出现。
//! - core 只认规范结果，不认识供应者；服务在接纳边界核对实际消费快照后，才经
//!   [`crate::RenderPlan::compile_with_analysis`] 把权重接到既有局部阶段。

use std::fmt::Write as _;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::plan::digest;

/// 本轮唯一的规范结果类型：单通道覆盖度。
pub const COVERAGE_RESULT_TYPE: &str = "coverage.v1";
/// 请求规格版本；规格变化必须换版本，不复用旧结果的身份。
pub const ANALYSIS_SPEC_VERSION: u32 = 1;
/// 结果解释版本；改变取值语义时递增，不让旧蒙版冒充新解释。
pub const COVERAGE_RESULT_VERSION: u32 = 1;
/// C14 确认人物覆盖的规范结果类型。与 BR03 的测试消费者分开，避免同一份结果
/// 被两种解释消费；两者共用 S 网格取样与双线性解释。
pub const PERSON_COVERAGE_RESULT_TYPE: &str = "person.coverage.v1";
/// 确认覆盖对象的存档／解释规范版本。
pub const PERSON_MASK_SCHEMA_VERSION: u32 = 1;
/// Vision 栅格到 S 的像素中心回投规范版本；改变取整或原点规则必须递增。
pub const PERSON_MAPPING_VERSION: u32 = 1;

/// 分析输入键。只描述输入，不描述结果内容，也不含服务接纳代次。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AnalysisRequestKey {
    pub source_hex: String,
    pub develop_key: String,
    pub source_size: (u32, u32),
    pub result_type: String,
    pub provider_version: String,
    pub spec_version: u32,
}

impl AnalysisRequestKey {
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "source".to_string(),
            self.source_hex.clone(),
            "develop".to_string(),
            self.develop_key.clone(),
            "size".to_string(),
            format!("{}x{}", self.source_size.0, self.source_size.1),
            "type".to_string(),
            self.result_type.clone(),
            "provider".to_string(),
            self.provider_version.clone(),
            "spec".to_string(),
            self.spec_version.to_string(),
        ]
    }

    /// 请求键的规范摘要；服务用它做同键复用与失效比较。
    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }
}

/// 覆盖度栅格在方向校正后的 S 中覆盖的整数半开矩形（格边坐标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageRect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl CoverageRect {
    #[must_use]
    pub const fn width(self) -> u32 {
        self.x1 - self.x0
    }

    #[must_use]
    pub const fn height(self) -> u32 {
        self.y1 - self.y0
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        format!("{},{},{},{}", self.x0, self.y0, self.x1, self.y1)
    }
}

/// 输入、映射、样点或值域不合法。调用方必须明确拒绝，不能退化成全零／全图。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisError {
    EmptyRaster,
    EmptyRect,
    RectOutsideSource,
    SizeMismatch,
    LengthMismatch,
    NonFinite,
    WeightOutOfRange,
    KeyMismatch,
    SourceSizeMismatch,
    /// 文档引用了确认覆盖对象，但本次执行没有解析到对应附件。
    MissingPersonObject,
    /// 确认覆盖对象的绑定、尺寸或内容与文档引用不符。
    PersonMaskMismatch,
    /// 文档引用了确认皮肤对象，但本次执行没有解析到对应附件。
    MissingSkinObject,
    /// 确认皮肤对象的绑定、硬排除、尺寸或内容与文档引用不符。
    SkinMaskMismatch,
    /// 祛瑕点参数、落点或供体坐标非法。
    SkinSpotInvalid,
    /// 祛瑕点的目标足迹越界或落在不可靠区域。
    SkinFootprint,
    /// 确认美妆对象的绑定、硬排除、尺寸或内容与文档引用不符。
    MakeupMaskMismatch,
    /// 文档引用了确认的主体／天空对象，但本次执行没有解析到对应附件。
    MissingAutoObject,
    /// 自动覆盖对象的类型、绑定、尺寸或内容与文档引用不符。
    AutoMaskMismatch,
    /// 文档引用了确认的手动范围对象，但本次执行没有解析到对应附件。
    MissingRangeObject,
    /// 手动范围对象的源身份、尺寸、几何解释、版本或内容与文档引用不符。
    RangeObjectMismatch,
}

impl core::fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let text = match self {
            Self::EmptyRaster => "empty raster",
            Self::EmptyRect => "empty rect",
            Self::RectOutsideSource => "rect outside source",
            Self::SizeMismatch => "size mismatch",
            Self::LengthMismatch => "length mismatch",
            Self::NonFinite => "non-finite sample",
            Self::WeightOutOfRange => "weight out of range",
            Self::KeyMismatch => "request key mismatch",
            Self::SourceSizeMismatch => "source size mismatch",
            Self::MissingPersonObject => "missing confirmed person object",
            Self::PersonMaskMismatch => "confirmed person object mismatch",
            Self::MissingSkinObject => "missing confirmed skin object",
            Self::SkinMaskMismatch => "confirmed skin object mismatch",
            Self::SkinSpotInvalid => "invalid skin spot",
            Self::SkinFootprint => "skin spot footprint",
            Self::MakeupMaskMismatch => "confirmed makeup object mismatch",
            Self::MissingAutoObject => "missing confirmed auto object",
            Self::AutoMaskMismatch => "confirmed auto object mismatch",
            Self::MissingRangeObject => "missing confirmed range object",
            Self::RangeObjectMismatch => "confirmed range object mismatch",
        };
        f.write_str(text)
    }
}

impl std::error::Error for AnalysisError {}

/// 不可变的规范软蒙版。样点由服务按有界缓冲填充后移交；`Arc` 让计划和执行共用
/// 同一份只读持有，租约随最后一个引用归还（服务侧封装）。
#[derive(Debug, Clone, PartialEq)]
pub struct CoverageMap {
    request: AnalysisRequestKey,
    content_id: String,
    width: u32,
    height: u32,
    rect: CoverageRect,
    samples: Arc<[f32]>,
}

impl CoverageMap {
    /// 校验并封装一份规范结果。
    ///
    /// # Errors
    ///
    /// 尺寸、矩形、长度、数值或请求键自洽性不合法时返回 [`AnalysisError`]。
    pub fn new(
        request: AnalysisRequestKey,
        width: u32,
        height: u32,
        rect: CoverageRect,
        samples: Arc<[f32]>,
    ) -> Result<Self, AnalysisError> {
        let (sw, sh) = request.source_size;
        if width == 0 || height == 0 {
            return Err(AnalysisError::EmptyRaster);
        }
        if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
            return Err(AnalysisError::EmptyRect);
        }
        if rect.x1 > sw || rect.y1 > sh {
            return Err(AnalysisError::RectOutsideSource);
        }
        // 栅格可以比覆盖矩形稀疏：独立 x/y 尺度就是为此存在的，不要求一比一。
        let expected = usize::try_from(width)
            .ok()
            .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
            .ok_or(AnalysisError::LengthMismatch)?;
        if samples.len() != expected {
            return Err(AnalysisError::LengthMismatch);
        }
        if samples.iter().any(|v| !v.is_finite()) {
            return Err(AnalysisError::NonFinite);
        }
        if samples.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return Err(AnalysisError::WeightOutOfRange);
        }
        let mut parts = Vec::with_capacity(4 + expected);
        parts.push(format!("v{COVERAGE_RESULT_VERSION}"));
        parts.push(request.identity());
        parts.push(rect.canonical());
        for value in samples.iter() {
            parts.push(format!("{:08x}", value.to_bits()));
        }
        Ok(Self {
            request,
            content_id: digest(&parts),
            width,
            height,
            rect,
            samples,
        })
    }

    #[must_use]
    pub const fn request(&self) -> &AnalysisRequestKey {
        &self.request
    }

    #[must_use]
    pub fn content_id(&self) -> &str {
        &self.content_id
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
    pub const fn rect(&self) -> CoverageRect {
        self.rect
    }

    #[must_use]
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// 结果内容身份的规范文本；与请求键、接纳代次分开。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "coverage".to_string(),
            COVERAGE_RESULT_VERSION.to_string(),
            self.content_id.clone(),
            self.request.identity(),
            format!("{}x{}", self.width, self.height),
            self.rect.canonical(),
        ]
    }

    /// S 上任意点的覆盖度：矩形外为 0，内部按边缘钳制的双线性取值。
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "样点索引小于 2^24，f32 到 u32 精确"
    )]
    pub fn weight_at(&self, x: f32, y: f32) -> f32 {
        let rect = self.rect;
        if x < rect.x0 as f32 || x >= rect.x1 as f32 || y < rect.y0 as f32 || y >= rect.y1 as f32 {
            return 0.0;
        }
        let fx = (x - rect.x0 as f32) * self.width as f32 / rect.width() as f32 - 0.5;
        let fy = (y - rect.y0 as f32) * self.height as f32 / rect.height() as f32 - 0.5;
        let (ix0, ix1, tx) = axis(fx, self.width);
        let (iy0, iy1, ty) = axis(fy, self.height);
        let row0 = usize::try_from(iy0).unwrap_or(0) * usize::try_from(self.width).unwrap_or(0);
        let row1 = usize::try_from(iy1).unwrap_or(0) * usize::try_from(self.width).unwrap_or(0);
        let ix0 = usize::try_from(ix0).unwrap_or(0);
        let ix1 = usize::try_from(ix1).unwrap_or(0);
        let top = self.samples[row0 + ix0] * (1.0 - tx) + self.samples[row0 + ix1] * tx;
        let bottom = self.samples[row1 + ix0] * (1.0 - tx) + self.samples[row1 + ix1] * tx;
        top * (1.0 - ty) + bottom * ty
    }

    /// S 像素中心的覆盖度。
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "源像素索引小于 2^24，u32→f32 精确"
    )]
    pub fn weight_at_pixel(&self, px: u32, py: u32) -> f32 {
        self.weight_at(px as f32 + 0.5, py as f32 + 0.5)
    }
}

/// 把连续样点位置钳到边缘后拆成两个相邻索引与插值系数。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "此处只接收非负且已钳到 [0,n-1] 的有限值"
)]
fn axis(f: f32, n: u32) -> (u32, u32, f32) {
    if n == 1 {
        return (0, 0, 0.0);
    }
    let last = n - 1;
    if f <= 0.0 {
        return (0, 0, 0.0);
    }
    if f >= last as f32 {
        return (last, last, 0.0);
    }
    let i = f.floor() as u32;
    (i, i + 1, f - i as f32)
}

/// 方案文档里保存的人物覆盖引用。
///
/// `object_id` 是确认时生成的稳定标识，不是检测序号；换人、重分析或更换样片都会
/// 生成新对象。源／显影前缀与规范样点摘要用于独立核对实际输入，历史供应者版本
/// 只作为来源记录，不要求等于当前运行环境。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonMaskRef {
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
    pub provider_version: String,
    /// 记录来源系统版本；不进成像身份，历史对象不因系统升级失效。
    pub os_version: String,
}

impl PersonMaskRef {
    /// 核对这条引用描述的是同一份确认覆盖；不检查当前供应者或系统版本。
    ///
    /// # Errors
    ///
    /// 版本、身份、尺寸或摘要不匹配。
    pub fn validate(&self, coverage: &CoverageMap) -> Result<(), AnalysisError> {
        if self.schema != PERSON_MASK_SCHEMA_VERSION
            || self.object_id.is_empty()
            || self.content_id.is_empty()
        {
            return Err(AnalysisError::PersonMaskMismatch);
        }
        let request = coverage.request();
        if self.source_hex != request.source_hex
            || self.develop_key != request.develop_key
            || self.source_size != request.source_size
            || request.result_type != PERSON_COVERAGE_RESULT_TYPE
            || request.provider_version != self.provider_version
            || request.spec_version != ANALYSIS_SPEC_VERSION
        {
            return Err(AnalysisError::PersonMaskMismatch);
        }
        if self.rect != coverage.rect()
            || self.width != coverage.width()
            || self.height != coverage.height()
            || self.content_id != coverage.content_id()
        {
            return Err(AnalysisError::PersonMaskMismatch);
        }
        Ok(())
    }
}

/// 已解析、已核对的人物覆盖附件。只在正式编译入口装配；对象本体留在档库。
#[derive(Debug, Clone, PartialEq)]
pub struct PersonMaskBinding {
    reference: PersonMaskRef,
    coverage: CoverageMap,
}

impl PersonMaskBinding {
    /// 引用与规范样点一起封装；不合法时不产生可用附件。
    ///
    /// # Errors
    ///
    /// 引用版本、请求键、栅格几何或内容摘要不一致。
    pub fn new(reference: PersonMaskRef, coverage: CoverageMap) -> Result<Self, AnalysisError> {
        reference.validate(&coverage)?;
        Ok(Self {
            reference,
            coverage,
        })
    }

    #[must_use]
    pub const fn reference(&self) -> &PersonMaskRef {
        &self.reference
    }

    #[must_use]
    pub const fn coverage(&self) -> &CoverageMap {
        &self.coverage
    }

    /// 内容与映射的规范文本；与显影键、接纳代次以及旧方案头分开。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "person".to_string(),
            PERSON_MASK_SCHEMA_VERSION.to_string(),
            self.reference.object_id.clone(),
            self.reference.mapping_version.to_string(),
            self.reference.provider_version.clone(),
        ];
        parts.extend(self.coverage.canonical());
        parts
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }

    /// 执行时核对工作图仍是该对象绑定的方向校正 S 网格。
    ///
    /// # Errors
    ///
    /// 实际工作图尺寸与存档引用不符。
    pub fn check_source_size(&self, size: (u32, u32)) -> Result<(), AnalysisError> {
        if self.reference.source_size != size {
            return Err(AnalysisError::SourceSizeMismatch);
        }
        Ok(())
    }
}

/// 把人物覆盖附件追加到规范输入，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_person_canonical(parts: &mut Vec<String>, binding: &PersonMaskBinding) {
    parts.push("person".to_string());
    parts.extend(binding.canonical());
}

/// 测试消费者：把一份已核对的覆盖度作为既有局部曝光步骤的额外权重来源。
/// 产品路径不装配它，也不因此新增文档几何或参数 key。
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisBinding {
    pub coverage: CoverageMap,
    /// 唯一测试消费者的固定曝光量；随内容一起进两种像素身份。
    pub consumer_ev: f32,
}

impl AnalysisBinding {
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = self.coverage.canonical();
        parts.push("consumer".to_string());
        parts.push("local_exposure".to_string());
        parts.push("ev".to_string());
        parts.push(format!("{:08x}", self.consumer_ev.to_bits()));
        parts
    }

    /// 固定目标下换内容也必须同时改变成像与计划身份；显影键不受影响。
    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }

    /// 执行时核对实际工作图尺寸与绑定一致。
    ///
    /// # Errors
    ///
    /// 工作图尺寸与请求声明的 S 尺寸不同。
    pub fn check_source_size(&self, size: (u32, u32)) -> Result<(), AnalysisError> {
        if self.coverage.request().source_size != size {
            return Err(AnalysisError::SourceSizeMismatch);
        }
        Ok(())
    }
}

/// 把绑定内容追加到一份规范输入，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_canonical(parts: &mut Vec<String>, binding: &AnalysisBinding) {
    parts.push("analysis".to_string());
    parts.extend(binding.canonical());
}

/// 格式化一个 f32 的位模式，供诊断文本使用（身份只用规范文本，不靠它比较）。
#[must_use]
pub fn canonical_f32_bits(value: f32) -> String {
    let mut out = String::new();
    let _ = write!(out, "{:08x}", value.to_bits());
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::cast_possible_truncation)]

    use super::*;

    fn key(size: (u32, u32)) -> AnalysisRequestKey {
        AnalysisRequestKey {
            source_hex: "abc".to_string(),
            develop_key: "dev".to_string(),
            source_size: size,
            result_type: COVERAGE_RESULT_TYPE.to_string(),
            provider_version: "synthetic-1".to_string(),
            spec_version: ANALYSIS_SPEC_VERSION,
        }
    }

    #[test]
    fn rect_edge_bilinear_and_single_row() {
        // 3×1 覆盖 S 中 [2,8)×[0,1)，权重非对称，检验独立轴尺度和边缘钳制。
        let samples: Arc<[f32]> = vec![0.25, 0.5, 0.75].into();
        let map = CoverageMap::new(
            key((8, 1)),
            3,
            1,
            CoverageRect {
                x0: 2,
                y0: 0,
                x1: 8,
                y1: 1,
            },
            samples,
        )
        .unwrap();
        assert_eq!(map.weight_at(1.5, 0.5), 0.0, "矩形外为零");
        assert_eq!(map.weight_at(2.5, 0.5), 0.25, "首样点中心");
        assert_eq!(map.weight_at(7.5, 0.5), 0.75, "末样点中心");
        // 第二样点中心：x=2+1.5*(6/3)=5
        assert_eq!(map.weight_at(5.0, 0.5), 0.5);
        assert_eq!(map.weight_at(3.5, 0.5), 0.3125, "四分之一插值系数");
    }

    #[test]
    fn rejects_bad_geometry_length_and_values() {
        let base = key((8, 8));
        let rect = CoverageRect {
            x0: 1,
            y0: 1,
            x1: 3,
            y1: 3,
        };
        let ok: Arc<[f32]> = vec![0.1; 4].into();
        assert_eq!(
            CoverageMap::new(base.clone(), 0, 2, rect, ok.clone()).err(),
            Some(AnalysisError::EmptyRaster)
        );
        assert_eq!(
            CoverageMap::new(base.clone(), 2, 2, rect, ok.clone())
                .unwrap()
                .width(),
            2
        );
        assert_eq!(
            CoverageMap::new(
                base.clone(),
                2,
                2,
                CoverageRect {
                    x0: 7,
                    y0: 0,
                    x1: 9,
                    y1: 2
                },
                ok.clone()
            )
            .err(),
            Some(AnalysisError::RectOutsideSource)
        );
        let short: Arc<[f32]> = vec![0.1; 3].into();
        assert_eq!(
            CoverageMap::new(base.clone(), 2, 2, rect, short).err(),
            Some(AnalysisError::LengthMismatch)
        );
        let nan: Arc<[f32]> = vec![f32::NAN, 0.1, 0.1, 0.1].into();
        assert_eq!(
            CoverageMap::new(base.clone(), 2, 2, rect, nan).err(),
            Some(AnalysisError::NonFinite)
        );
        let high: Arc<[f32]> = vec![1.5, 0.1, 0.1, 0.1].into();
        assert_eq!(
            CoverageMap::new(base, 2, 2, rect, high).err(),
            Some(AnalysisError::WeightOutOfRange)
        );
    }

    #[test]
    fn binding_identity_tracks_content_not_acceptance() {
        let samples_a: Arc<[f32]> = vec![0.25, 0.5].into();
        let samples_b: Arc<[f32]> = vec![0.75, 0.5].into();
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 1,
        };
        let build = |samples: Arc<[f32]>| {
            let coverage = CoverageMap::new(key((2, 1)), 2, 1, rect, samples).unwrap();
            AnalysisBinding {
                coverage,
                consumer_ev: 1.0,
            }
        };
        let a = build(samples_a);
        let b = build(samples_b);
        assert_ne!(a.identity(), b.identity());
        assert_eq!(a.identity(), build(vec![0.25, 0.5].into()).identity());
        assert!(a.check_source_size((2, 1)).is_ok());
        assert_eq!(
            a.check_source_size((3, 1)),
            Err(AnalysisError::SourceSizeMismatch)
        );
    }
}

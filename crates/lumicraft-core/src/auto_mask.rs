//! C18 · 主体／天空自动覆盖的规范对象契约。
//!
//! 与 C14 人物覆盖同构：只承载 S 网格上的规范软样点、来源／显影前缀和解释版本。
//! 供应者、平台张量、实例编号与当前解析版本都不进 Core；对象本体在有版本档库，
//! 方案文档只保存稳定引用、反选标记与按序手修。

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::analysis::{ANALYSIS_SPEC_VERSION, AnalysisError, AnalysisRequestKey, CoverageMap};
use crate::plan::digest;

/// 主体覆盖的规范结果类型。与人物、BR03 测试消费者分开解释。
pub const SUBJECT_COVERAGE_RESULT_TYPE: &str = "subject.coverage.v1";
/// 天空覆盖的规范结果类型；不得由主体或人物结果代签。
pub const SKY_COVERAGE_RESULT_TYPE: &str = "sky.coverage.v1";
/// 确认对象的存档／解释规范版本。
pub const AUTO_MASK_SCHEMA_VERSION: u32 = 1;
/// 平台输出回投到 S 的像素中心与逆映射规范版本。
pub const AUTO_MAPPING_VERSION: u32 = 1;
/// 覆盖取值与阈值解释版本；改变语义必须递增，不能复用旧对象。
pub const AUTO_RESULT_VERSION: u32 = 1;

/// 两类自动区互斥：同一方案各至多一区，且不等于人物区。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoRegionKind {
    Subject,
    Sky,
}

impl AutoRegionKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Sky => "sky",
        }
    }

    #[must_use]
    pub const fn result_type(self) -> &'static str {
        match self {
            Self::Subject => SUBJECT_COVERAGE_RESULT_TYPE,
            Self::Sky => SKY_COVERAGE_RESULT_TYPE,
        }
    }

    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::Subject => Self::Sky,
            Self::Sky => Self::Subject,
        }
    }
}

impl fmt::Display for AutoRegionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 方案文档保存的自动覆盖引用。对象本体留在档库；历史供应者与系统版本
/// 只作为来源记录，不要求等于当前运行环境。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoMaskRef {
    pub object_id: String,
    pub kind: AutoRegionKind,
    pub schema: u32,
    pub source_hex: String,
    pub develop_key: String,
    pub source_size: (u32, u32),
    pub rect: crate::analysis::CoverageRect,
    pub width: u32,
    pub height: u32,
    pub content_id: String,
    pub mapping_version: u32,
    pub result_version: u32,
    pub provider_version: String,
    pub os_version: String,
}

impl AutoMaskRef {
    /// 从确切快照与已验证源独立推导期望请求键；不让附件自报尺寸或类型。
    #[must_use]
    pub fn expected_request(&self) -> AnalysisRequestKey {
        AnalysisRequestKey {
            source_hex: self.source_hex.clone(),
            develop_key: self.develop_key.clone(),
            source_size: self.source_size,
            result_type: self.kind.result_type().to_string(),
            provider_version: self.provider_version.clone(),
            spec_version: ANALYSIS_SPEC_VERSION,
        }
    }

    /// 核对引用自身与其描述的规范覆盖；不检查当前供应者或系统版本。
    ///
    /// # Errors
    ///
    /// 版本、身份、尺寸、类型或摘要不匹配。
    pub fn validate(&self, coverage: &CoverageMap) -> Result<(), AnalysisError> {
        if self.object_id.is_empty()
            || self.content_id.is_empty()
            || self.schema != AUTO_MASK_SCHEMA_VERSION
            || self.mapping_version != AUTO_MAPPING_VERSION
            || self.result_version != AUTO_RESULT_VERSION
        {
            return Err(AnalysisError::AutoMaskMismatch);
        }
        let request = coverage.request();
        if request != &self.expected_request()
            || self.rect != coverage.rect()
            || self.width != coverage.width()
            || self.height != coverage.height()
            || self.content_id != coverage.content_id()
        {
            return Err(AnalysisError::AutoMaskMismatch);
        }
        Ok(())
    }
}

/// 已解析并核对的自动覆盖附件。只在正式编译入口装配；对象本体留在档库。
#[derive(Debug, Clone, PartialEq)]
pub struct AutoMaskBinding {
    reference: AutoMaskRef,
    coverage: CoverageMap,
}

impl AutoMaskBinding {
    /// 引用与规范样点一起封装；不合法时不产生可用附件。
    ///
    /// # Errors
    ///
    /// 引用版本、请求键、栅格几何或内容摘要不一致。
    pub fn new(reference: AutoMaskRef, coverage: CoverageMap) -> Result<Self, AnalysisError> {
        reference.validate(&coverage)?;
        Ok(Self {
            reference,
            coverage,
        })
    }

    #[must_use]
    pub const fn reference(&self) -> &AutoMaskRef {
        &self.reference
    }

    #[must_use]
    pub const fn coverage(&self) -> &CoverageMap {
        &self.coverage
    }

    #[must_use]
    pub const fn kind(&self) -> AutoRegionKind {
        self.reference.kind
    }

    #[must_use]
    pub fn object_id(&self) -> &str {
        &self.reference.object_id
    }

    /// 内容与映射的规范文本；与显影键、接纳代次以及旧方案头分开。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "auto".to_string(),
            self.reference.kind.as_str().to_string(),
            AUTO_MASK_SCHEMA_VERSION.to_string(),
            self.reference.object_id.clone(),
            self.reference.mapping_version.to_string(),
            self.reference.result_version.to_string(),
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

/// 把自动覆盖附件追加到规范输入，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_auto_canonical(parts: &mut Vec<String>, binding: &AutoMaskBinding) {
    parts.push("auto_mask".to_string());
    parts.extend(binding.canonical());
}

/// 从规范样点封装一份自动覆盖；供服务在预算预留之后调用。
///
/// # Errors
///
/// 尺寸、矩形、长度、数值或请求键不合法。
pub fn build_coverage(
    reference: &AutoMaskRef,
    width: u32,
    height: u32,
    samples: Arc<[f32]>,
) -> Result<CoverageMap, AnalysisError> {
    CoverageMap::new(
        reference.expected_request(),
        width,
        height,
        reference.rect,
        samples,
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::analysis::CoverageRect;

    fn reference(kind: AutoRegionKind) -> AutoMaskRef {
        AutoMaskRef {
            object_id: "auto-1".to_string(),
            kind,
            schema: AUTO_MASK_SCHEMA_VERSION,
            source_hex: "abc".to_string(),
            develop_key: "dev".to_string(),
            source_size: (8, 4),
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: 8,
                y1: 4,
            },
            width: 2,
            height: 2,
            content_id: String::new(),
            mapping_version: AUTO_MAPPING_VERSION,
            result_version: AUTO_RESULT_VERSION,
            provider_version: "fake-1".to_string(),
            os_version: "test".to_string(),
        }
    }

    #[test]
    fn binding_identity_tracks_kind_and_content() {
        let mut subject = reference(AutoRegionKind::Subject);
        let samples: Arc<[f32]> = vec![0.0, 0.5, 0.8, 1.0].into();
        let coverage = build_coverage(&subject, 2, 2, samples.clone()).unwrap();
        subject.content_id = coverage.content_id().to_string();
        let subject_binding = AutoMaskBinding::new(subject.clone(), coverage.clone()).unwrap();
        let mut sky = reference(AutoRegionKind::Sky);
        let sky_coverage = build_coverage(&sky, 2, 2, samples).unwrap();
        sky.content_id = sky_coverage.content_id().to_string();
        let sky_binding = AutoMaskBinding::new(sky, sky_coverage).unwrap();
        assert_ne!(subject_binding.identity(), sky_binding.identity());
        assert_eq!(subject_binding.object_id(), "auto-1");
        assert!(subject_binding.check_source_size((8, 4)).is_ok());
        assert_eq!(
            subject_binding.check_source_size((8, 5)),
            Err(AnalysisError::SourceSizeMismatch)
        );
    }
}

//! V3-10 · 批量同步的 RAW 显影与几何构图段合并（设计 §2、审阅 R3）。
//!
//! 这两段不是 C05 标量，也不进 `AdjustmentPatch` 信封：RAW 段逐片绑定解码器与拍摄
//! 白平衡初值，几何段绑定有效网格。因此按**保守规则**作为独立可选项合并：
//! - RAW：只把源已设置的手动覆盖（overrides/lens）复制到同为 RAW 的目标，目标保留
//!   自己的 baseline 与解码能力；普通图目标、能力不支持的项单独标不适用而不写入。
//! - 几何：默认不勾选；勾选时按文件方向校正后的网格维度判断是否相容，维度相等才
//!   作为一组复制 framing/crop/frame_extras，否则保留目标整套构图并给出原因。
//!
//! 纯文档 → 文档函数，不碰会话、档库或渲染；结果与 `merge_effective` 的候选继续合并。

#![allow(
    clippy::default_trait_access,
    clippy::manual_is_multiple_of,
    clippy::if_not_else,
    clippy::comparison_chain,
    clippy::bool_comparison,
    clippy::assigning_clones,
    reason = "段合并按字段逐一表达默认比较与方向判断，避免依赖隐式特征写法"
)]

use lumicraft_core::{EditDocument, SourceKind};

/// 一段同步的不适用原因（稳定码，不带用户数值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentSkip {
    /// 目标不是 RAW，不能承接 RAW 显影段。
    RawTargetNotRaw,
    /// 源没有已设置的手动显影覆盖，复制无意义。
    RawNoManual,
    /// 源与目标的有效网格方向／尺寸不相容。
    GridMismatch,
    /// 源没有可复制的构图（全中性）。
    GeometryNeutral,
}

/// 同步选项。几何默认不勾选（设计 §2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentSyncOptions {
    pub raw_develop: bool,
    pub geometry: bool,
}

/// 一次段同步的结果：候选文档 + 各段的不适用原因。
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentSyncOutcome {
    pub document: EditDocument,
    pub changed: bool,
    pub skips: Vec<SegmentSkip>,
}

/// 把源段的手动项与构图合并到目标候选。两个 extent 都是按文件方向校正后的有效尺寸。
#[must_use]
pub fn merge_segments(
    target: &EditDocument,
    source: &EditDocument,
    kind: SourceKind,
    source_extent: (u32, u32),
    target_extent: (u32, u32),
    options: SegmentSyncOptions,
) -> SegmentSyncOutcome {
    let mut out = target.clone();
    let mut skips = Vec::new();

    if options.raw_develop {
        match (&source.raw_develop, kind) {
            (Some(src_raw), SourceKind::Raw) => {
                let has_manual =
                    src_raw.overrides != Default::default() || src_raw.lens != Default::default();
                if has_manual {
                    // 目标保留自己的 baseline（逐片解码器与拍摄白平衡）；只替换手动覆盖。
                    let mut merged = out.raw_develop.clone().unwrap_or_else(|| src_raw.clone());
                    merged.overrides = src_raw.overrides;
                    merged.lens = src_raw.lens;
                    merged.version = src_raw.version;
                    out.raw_develop = Some(merged.normalized());
                } else {
                    skips.push(SegmentSkip::RawNoManual);
                }
            }
            (Some(_), SourceKind::Ordinary) => skips.push(SegmentSkip::RawTargetNotRaw),
            (None, _) => skips.push(SegmentSkip::RawNoManual),
        }
    }

    if options.geometry {
        let source_geometry_nonneutral = source.framing.quarter_turns % 4 != 0
            || source.framing.angle_tenths != 0
            || source.crop.is_some()
            || source
                .frame_extras
                .as_ref()
                .is_some_and(|extra| !extra.is_neutral());
        if !source_geometry_nonneutral {
            skips.push(SegmentSkip::GeometryNeutral);
        } else {
            // 保守网格兼容（设计 §2、审阅 R3）：按文件方向校正后的未裁网格，
            // 横／竖／方三类方向须一致，且源网格高等比换算到目标宽度后须精确落在
            // 目标高度（不放大、不产生半像素）。满足才把 framing/crop/frame_extras
            // 作为一组复制；任一条不满足，保留目标整套构图并列原因。
            let (sw, sh) = source_extent;
            let (tw, th) = target_extent;
            let kind_of = |w: u32, h: u32| {
                if w > h {
                    1u8
                } else if h > w {
                    2u8
                } else {
                    0u8
                }
            };
            let direction_ok = kind_of(sw, sh) == kind_of(tw, th);
            let scaled_height = (u64::from(sh) * u64::from(tw)).checked_div(u64::from(sw));
            let scale_ok = scaled_height == Some(u64::from(th));
            if direction_ok && scale_ok && sw != 0 {
                out.framing = source.framing;
                out.crop = source.crop;
                out.frame_extras = source.frame_extras.clone();
            } else {
                skips.push(SegmentSkip::GridMismatch);
            }
        }
    }

    let before = target.clone().normalized(target_extent);
    let after = out.normalized(target_extent);
    let changed = before.content_key() != after.content_key();
    SegmentSyncOutcome {
        document: after,
        changed,
        skips,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use lumicraft_core::{Framing, raw_develop::LensManuals, raw_develop::RawOverrides};

    fn raw_doc() -> EditDocument {
        let mut doc = EditDocument::baseline();
        doc.raw_develop = Some(lumicraft_core::raw_develop::RawDevelopSegment {
            version: 1,
            baseline: lumicraft_core::raw_develop::RawBaseline {
                version: 1,
                decoder_id: "src-decoder".into(),
                wb_basis: lumicraft_core::raw_develop::WhiteBalanceBasis::AsShot,
                neutral_temperature: 5500.0,
                neutral_tint: 0.0,
                highlight_recovery: true,
                luminance_denoise: 10,
                color_denoise: 20,
                sharpen: 30,
                lens_state: lumicraft_core::raw_develop::LensCorrectionState::Independent,
            },
            overrides: RawOverrides {
                sharpen: Some(55),
                ..RawOverrides::default()
            },
            lens: LensManuals::default(),
        });
        doc
    }

    #[test]
    fn raw_manual_copies_overrides_but_keeps_target_baseline() {
        let source = raw_doc();
        let mut target = raw_doc();
        target.raw_develop.as_mut().unwrap().baseline.decoder_id = "target-decoder".into();
        target.raw_develop.as_mut().unwrap().overrides = RawOverrides::default();
        let outcome = merge_segments(
            &target,
            &source,
            SourceKind::Raw,
            (100, 100),
            (100, 100),
            SegmentSyncOptions {
                raw_develop: true,
                geometry: false,
            },
        );
        assert!(outcome.changed);
        let merged = outcome.document.raw_develop.unwrap();
        assert_eq!(merged.overrides.sharpen, Some(55));
        assert_eq!(merged.baseline.decoder_id, "target-decoder");
    }

    #[test]
    fn raw_to_ordinary_is_skipped_with_reason() {
        let source = raw_doc();
        let target = EditDocument::baseline();
        let outcome = merge_segments(
            &target,
            &source,
            SourceKind::Ordinary,
            (100, 100),
            (100, 100),
            SegmentSyncOptions {
                raw_develop: true,
                geometry: false,
            },
        );
        assert!(!outcome.changed);
        assert!(outcome.skips.contains(&SegmentSkip::RawTargetNotRaw));
    }

    #[test]
    fn geometry_neutral_source_is_skipped() {
        let doc = EditDocument::baseline();
        let outcome = merge_segments(
            &doc,
            &doc,
            SourceKind::Ordinary,
            (100, 100),
            (100, 100),
            SegmentSyncOptions {
                raw_develop: false,
                geometry: true,
            },
        );
        assert!(outcome.skips.contains(&SegmentSkip::GeometryNeutral));
    }

    #[test]
    fn geometry_same_direction_copies_framing() {
        let mut source = EditDocument::baseline();
        source.framing = Framing {
            quarter_turns: 0,
            angle_tenths: 30,
        };
        let target = EditDocument::baseline();
        let outcome = merge_segments(
            &target,
            &source,
            SourceKind::Ordinary,
            (100, 50),
            (200, 100),
            SegmentSyncOptions {
                raw_develop: false,
                geometry: true,
            },
        );
        assert!(outcome.changed);
        assert_eq!(outcome.document.framing.angle_tenths, 30);
    }
}

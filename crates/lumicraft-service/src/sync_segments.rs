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

/// 按参考构图把源裁框映射到目标网格。返回 `None` 表示网格不相容或校验失败。
///
/// 步骤：方向一致 + 高等比换算（四舍五入）落在目标高 → 用参考构图算源/目标 G →
/// 四边按 G 相对位置映射取整 → 用同一构图校验裁框在目标 G 内合法。
enum GeometryMap {
    /// 网格相容，裁框按相对位置映射后的结果（`None` 表示源本就无裁框）。
    Compatible(Option<lumicraft_core::CropRect>),
    /// 网格不相容或校验失败。
    Incompatible,
}

fn map_geometry(
    source: &EditDocument,
    source_extent: (u32, u32),
    target_extent: (u32, u32),
) -> GeometryMap {
    use lumicraft_core::{Extent, FrameGeometry};

    let (sw, sh) = source_extent;
    let (tw, th) = target_extent;
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return GeometryMap::Incompatible;
    }
    let direction = |w: u32, h: u32| -> u8 {
        if w > h {
            1
        } else if h > w {
            2
        } else {
            0
        }
    };
    if direction(sw, sh) != direction(tw, th) {
        return GeometryMap::Incompatible;
    }
    // 高等比换算：round(sh * tw / sw) 须等于目标高。
    let scaled = (u64::from(sh) * u64::from(tw) + u64::from(sw / 2)) / u64::from(sw);
    if scaled != u64::from(th) {
        return GeometryMap::Incompatible;
    }
    // 用参考构图（源 framing + frame_extras）计算两张图的裁框网格 G。
    let Some(src_geom) = FrameGeometry::grid_of_extras(
        Extent::new(sw, sh),
        source.framing,
        source.frame_extras.clone(),
    )
    .ok() else {
        return GeometryMap::Incompatible;
    };
    let Some(dst_geom) = FrameGeometry::grid_of_extras(
        Extent::new(tw, th),
        source.framing,
        source.frame_extras.clone(),
    )
    .ok() else {
        return GeometryMap::Incompatible;
    };
    let src_grid = src_geom.grid();
    let dst_grid = dst_geom.grid();
    let Some(crop) = source.crop else {
        // 源没有裁框：整组构图（旋转/变换/空白策略）仍可直接复制。
        return GeometryMap::Compatible(None);
    };
    // 四边按 G 的相对位置映射：左/右比例乘目标宽、上/下比例乘目标高，四舍五入。
    let map = |value: u32, span: u32, target_span: u32| -> u32 {
        if span == 0 {
            return 0;
        }
        let scaled =
            (u64::from(value) * u64::from(target_span) + u64::from(span / 2)) / u64::from(span);
        u32::try_from(scaled.min(u64::from(target_span))).unwrap_or(target_span)
    };
    let x = map(crop.x, src_grid.width, dst_grid.width);
    let y = map(crop.y, src_grid.height, dst_grid.height);
    let right = map(
        crop.x.saturating_add(crop.width),
        src_grid.width,
        dst_grid.width,
    );
    let bottom = map(
        crop.y.saturating_add(crop.height),
        src_grid.height,
        dst_grid.height,
    );
    let mapped = lumicraft_core::CropRect {
        x,
        y,
        width: right.saturating_sub(x),
        height: bottom.saturating_sub(y),
    };
    if mapped.width == 0 || mapped.height == 0 {
        return GeometryMap::Incompatible;
    }
    // 用同一构图校验裁框在目标 G 内合法（有效区与空白策略一致）。
    let Some(checked) = FrameGeometry::new_extras(
        Extent::new(tw, th),
        source.framing,
        Some(mapped),
        source.frame_extras.clone(),
    )
    .ok() else {
        return GeometryMap::Incompatible;
    };
    let _ = checked;
    GeometryMap::Compatible(Some(mapped))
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
            // 网格兼容与裁框映射（设计 §2、审阅 R3）：
            // 1) 按文件方向校正后的未裁网格，横/竖/方三类方向须一致；
            // 2) 源高按目标宽等比换算并四舍五入，须等于目标高（半像素容差内）；
            // 3) 用同一构图（源的 framing + frame_extras）算两张图的裁框网格 G，
            //    源裁框四边按 G 的相对位置映射到目标 G，取整后用同一构图校验有效区。
            // 任一条不满足，保留目标整套构图并列出原因。
            match map_geometry(source, source_extent, target_extent) {
                GeometryMap::Compatible(candidate) => {
                    out.framing = source.framing;
                    out.frame_extras = source.frame_extras.clone();
                    out.crop = candidate;
                }
                GeometryMap::Incompatible => skips.push(SegmentSkip::GridMismatch),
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
    fn generative_items_are_not_copied_by_segment_sync() {
        use lumicraft_core::{
            Framing, GENERATIVE_OBJECT_INTERPRETATION, GENERATIVE_SEGMENT_VERSION,
            GenerativeOrigin, GenerativePatch, GenerativePatchKind, GenerativeRect,
            GenerativeSegment, PlacementBasis,
        };
        let mut source = EditDocument::baseline();
        source.framing = Framing {
            quarter_turns: 0,
            angle_tenths: 30,
        };
        source.generative = Some(GenerativeSegment {
            version: GENERATIVE_SEGMENT_VERSION,
            patches: vec![GenerativePatch {
                id: "g1".to_string(),
                kind: GenerativePatchKind::Erase,
                enabled: true,
                object_id: "obj-src".to_string(),
                content_id: "content-src".to_string(),
                interpretation: GENERATIVE_OBJECT_INTERPRETATION,
                rect: GenerativeRect {
                    x: 0,
                    y: 0,
                    width: 4,
                    height: 4,
                },
                blend_radius: 2,
                edge_feather: 0,
                basis: PlacementBasis {
                    source_hex: "a".repeat(64),
                    o_width: 100,
                    o_height: 100,
                    mapping_key: "map".to_string(),
                    layer_key: "layers".to_string(),
                },
                origin: GenerativeOrigin {
                    provider: "openai".to_string(),
                    model: "m".to_string(),
                    request_id: "r".to_string(),
                },
            }],
            expansion: None,
        });
        let target = EditDocument::baseline();
        let outcome = merge_segments(
            &target,
            &source,
            SourceKind::Ordinary,
            (100, 100),
            (100, 100),
            SegmentSyncOptions {
                raw_develop: false,
                geometry: true,
            },
        );
        assert_eq!(outcome.document.framing.angle_tenths, 30);
        assert!(
            outcome.document.generative.is_none(),
            "同步仅沿用现有参数/几何复用内容，不复制源生成项"
        );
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
    #[test]
    fn geometry_maps_crop_by_relative_position_across_sizes() {
        use lumicraft_core::CropRect;
        let mut source = EditDocument::baseline();
        source.crop = Some(CropRect {
            x: 100,
            y: 50,
            width: 200,
            height: 100,
        });
        let target = EditDocument::baseline();
        // 源 400x200 → 目标 800x400，同比例；裁框应按相对位置翻倍。
        let outcome = merge_segments(
            &target,
            &source,
            SourceKind::Ordinary,
            (400, 200),
            (800, 400),
            SegmentSyncOptions {
                raw_develop: false,
                geometry: true,
            },
        );
        assert!(outcome.changed);
        assert_eq!(
            outcome.document.crop,
            Some(CropRect {
                x: 200,
                y: 100,
                width: 400,
                height: 200,
            })
        );
    }

    #[test]
    fn geometry_rejects_mismatched_direction() {
        use lumicraft_core::CropRect;
        let mut source = EditDocument::baseline();
        source.framing = Framing {
            quarter_turns: 0,
            angle_tenths: 10,
        };
        source.crop = Some(CropRect {
            x: 10,
            y: 10,
            width: 80,
            height: 80,
        });
        let target = EditDocument::baseline();
        // 源横、目标竖：方向不一致，保留目标。
        let outcome = merge_segments(
            &target,
            &source,
            SourceKind::Ordinary,
            (400, 200),
            (200, 400),
            SegmentSyncOptions {
                raw_develop: false,
                geometry: true,
            },
        );
        assert!(!outcome.changed);
        assert!(outcome.skips.contains(&SegmentSkip::GridMismatch));
    }
}

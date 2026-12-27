//! V4-16 · 修复新解释核心回归：固定来源、单层保护混合、有界找源与供体检查。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "核心集成测试：构造有限小夹具并比较像素权重"
)]

use lumicraft_core::local::BrushStroke;
use lumicraft_core::sampled_repair::{CoverageRefine, Protection};
use lumicraft_core::{
    AnalysisRequestKey, AutoCoverRef, CoverageMap, CoverageRect, GradientEnd, RepairEntry,
    RepairKind, RepairShape, SAMPLED_REPAIR_OPERATOR_V1, SAMPLED_REPAIR_OPERATOR_VERSION,
    SampledRepair, SampledRepairResolver, SampledRepairSegment, SourceMode, WorkingImage,
    repair_protection_weight, search_sampled_source,
};

fn image_from(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [f32; 4]) -> WorkingImage {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&pixel(x, y));
        }
    }
    WorkingImage::from_samples(width, height, (width * 4) as usize, data).unwrap()
}

fn point_repair(
    id: u32,
    anchor: GradientEnd,
    radius: f32,
    source: GradientEnd,
    mode: SourceMode,
    version: u32,
) -> SampledRepair {
    SampledRepair {
        id,
        kind: RepairKind::Point,
        enabled: true,
        strength: 1.0,
        algorithm_version: version,
        target: RepairShape::Circle {
            center: anchor,
            radius,
            feather: 0.0,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: None,
        protection_cover: None,
        donor_cover: None,
        target_anchor: anchor,
        source_anchor: source,
        source_mode: mode,
        range_refs: Vec::new(),
    }
}

fn flat_binding(object_id: &str, weight: f32) -> lumicraft_core::RangeBinding {
    let request = AnalysisRequestKey {
        source_hex: "f".to_string(),
        develop_key: "d".to_string(),
        source_size: (16, 16),
        result_type: "manual.color_range.v1".to_string(),
        provider_version: "1".to_string(),
        spec_version: 1,
    };
    let coverage = CoverageMap::new(
        request,
        1,
        1,
        CoverageRect {
            x0: 0,
            y0: 0,
            x1: 16,
            y1: 16,
        },
        vec![weight].into(),
    )
    .unwrap();
    lumicraft_core::RangeBinding {
        object_id: object_id.to_string(),
        coverage,
    }
}

fn evaluate(image: &WorkingImage, item: SampledRepair, px: u32, py: u32) -> [f32; 3] {
    let segment = SampledRepairSegment {
        version: lumicraft_core::SAMPLED_REPAIR_SEGMENT_VERSION,
        items: vec![RepairEntry::Sampled(item)],
    };
    let resolver = SampledRepairResolver::new(image, Some(&segment), &[]);
    let original = image.pixel(px, py).unwrap();
    resolver.color_at(
        px,
        py,
        [original[0], original[1], original[2]],
        &|_, _, _| {},
    )
}

#[test]
fn v2_fixed_source_without_dynamic_search() {
    // 灰底只有来源像素是蓝：外环全同色（补偿为零），固定来源可被精确观察。
    let image = image_from(16, 16, |x, y| {
        if x == 12 && y == 8 {
            [0.0, 0.0, 1.0, 1.0]
        } else {
            [0.5, 0.5, 0.5, 1.0]
        }
    });
    let target = GradientEnd { x: 3.5, y: 8.5 };
    let source = GradientEnd { x: 12.5, y: 8.5 };
    let item = point_repair(
        1,
        target,
        2.0,
        source,
        SourceMode::Auto,
        SAMPLED_REPAIR_OPERATOR_VERSION,
    );
    let out = evaluate(&image, item, 3, 8);
    assert!(
        out[2] > 0.95 && out[0] < 0.1,
        "v2 应固定使用所见来源: {out:?}"
    );

    // 同锚点的 v1 Auto 保留动态搜索语义（不取固定蓝点，结果不等于固定来源）。
    let legacy = point_repair(
        1,
        target,
        2.0,
        source,
        SourceMode::Auto,
        SAMPLED_REPAIR_OPERATOR_V1,
    );
    let resolver = SampledRepairResolver::new(
        &image,
        Some(&SampledRepairSegment {
            version: lumicraft_core::SAMPLED_REPAIR_SEGMENT_VERSION,
            items: vec![RepairEntry::Sampled(legacy)],
        }),
        &[],
    );
    let px = image.pixel(3, 8).unwrap();
    let old = resolver.color_at(3, 8, [px[0], px[1], px[2]], &|_, _, _| {});
    assert!(old.iter().all(|v| v.is_finite()), "旧 Auto 仍可求值");
    assert!(old[2] < 0.9, "旧 Auto 保留动态搜索而非固定蓝源: {old:?}");
}

#[test]
fn v2_protection_blends_base_and_strokes_deducted_once() {
    let binding = flat_binding("cover-1", 0.5);
    let bindings = vec![binding];
    let anchor = GradientEnd { x: 5.5, y: 5.5 };
    let mut item = point_repair(
        1,
        anchor,
        4.0,
        GradientEnd { x: 15.5, y: 5.5 },
        SourceMode::Manual,
        SAMPLED_REPAIR_OPERATOR_VERSION,
    );
    item.protection_cover = Some(AutoCoverRef {
        object_id: "cover-1".to_string(),
        develop_prefix: "d".to_string(),
    });
    // 仅借用覆盖：单层扣一次 → 0.5（旧双层同值无法区分，继续看笔迹混合）。
    let weight = repair_protection_weight(&item, &bindings, 5.5, 5.5);
    assert!((weight - 0.5).abs() < 1e-6, "借用权重作为底: {weight}");

    // 全权重补画笔迹：混合到 1；随后全权重擦除：回到 0。
    let paint = BrushStroke {
        erase: false,
        radius: 3.0,
        feather: 0.0,
        paths: vec![vec![anchor]],
    };
    let erase = BrushStroke {
        erase: true,
        radius: 3.0,
        feather: 0.0,
        paths: vec![vec![anchor]],
    };
    item.protection = Some(Protection {
        shape: RepairShape::Brush {
            strokes: vec![paint.clone()],
        },
        refine: CoverageRefine::default(),
    });
    let painted = repair_protection_weight(&item, &bindings, 5.5, 5.5);
    assert!((painted - 1.0).abs() < 1e-6, "补画到全保护: {painted}");

    item.protection = Some(Protection {
        shape: RepairShape::Brush {
            strokes: vec![paint, erase.clone()],
        },
        refine: CoverageRefine::default(),
    });
    let erased = repair_protection_weight(&item, &bindings, 5.5, 5.5);
    assert!(erased < 1e-6, "擦除到零保护: {erased}");

    // 半权重笔尖覆盖：0.5*(1-0.5)+1*0.5 = 0.75 → 剩余效果 0.25（只扣一次）。
    let half = BrushStroke {
        erase: false,
        radius: 6.0,
        feather: 1.0,
        paths: vec![vec![GradientEnd { x: 8.5, y: 5.5 }]],
    };
    let brush = lumicraft_core::local::brush_coverage(&half, 5.5, 5.5);
    assert!(brush > 0.0 && brush < 1.0, "夹具应落在羽化半权重: {brush}");
    item.protection = Some(Protection {
        shape: RepairShape::Brush {
            strokes: vec![half],
        },
        refine: CoverageRefine::default(),
    });
    let mixed = repair_protection_weight(&item, &bindings, 5.5, 5.5);
    let expected = 0.5 * (1.0 - brush) + brush;
    assert!(
        (mixed - expected).abs() < 1e-5,
        "按笔尖覆盖量混合: {mixed} vs {expected}"
    );

    // 旧 v1 双层（手绘形状 0.5 + 借用覆盖 0.5）仍分别扣权 → 0.75。
    let mut old = point_repair(
        2,
        anchor,
        4.0,
        GradientEnd { x: 15.5, y: 5.5 },
        SourceMode::Manual,
        SAMPLED_REPAIR_OPERATOR_V1,
    );
    old.protection_cover = Some(AutoCoverRef {
        object_id: "cover-1".to_string(),
        develop_prefix: "d".to_string(),
    });
    old.protection = Some(Protection {
        shape: RepairShape::Area {
            components: vec![lumicraft_core::MaskComponent {
                id: 1,
                enabled: true,
                blend: lumicraft_core::BlendOp::Add,
                inverted: false,
                geometry: lumicraft_core::ComponentGeometry::Linear {
                    start: GradientEnd { x: 0.5, y: 0.5 },
                    end: GradientEnd { x: 10.5, y: 0.5 },
                },
            }],
            inverted: false,
        },
        refine: CoverageRefine::default(),
    });
    let mut base = old.clone();
    base.protection = Some(Protection {
        shape: RepairShape::Brush { strokes: vec![] },
        refine: CoverageRefine::default(),
    });
    let double = repair_protection_weight(&old, &bindings, 5.5, 5.5);
    let shape_only = repair_protection_weight(&base, &bindings, 5.5, 5.5);
    assert!(
        double > shape_only,
        "旧双层应比仅借用覆盖扣得更多: double={double} cover={shape_only}"
    );
}

#[test]
fn protection_stroke_restores_pixel_effect() {
    // 灰底：目标处是瑕疵绿点，来源处是蓝点；外环同色使光色补偿为零。
    let image = image_from(16, 8, |x, y| {
        if x == 4 && y == 4 {
            [0.0, 1.0, 0.0, 1.0]
        } else if x == 10 && y == 4 {
            [0.0, 0.0, 1.0, 1.0]
        } else {
            [0.5, 0.5, 0.5, 1.0]
        }
    });
    let anchor = GradientEnd { x: 4.5, y: 4.5 };
    let source = GradientEnd { x: 10.5, y: 4.5 };
    let mut item = point_repair(
        1,
        anchor,
        2.0,
        source,
        SourceMode::Manual,
        SAMPLED_REPAIR_OPERATOR_VERSION,
    );
    let unprot = evaluate(&image, item.clone(), 4, 4);
    assert!(unprot[2] > 0.9, "未保护时应被来源蓝覆盖: {unprot:?}");

    let paint = BrushStroke {
        erase: false,
        radius: 2.0,
        feather: 0.0,
        paths: vec![vec![anchor]],
    };
    item.protection = Some(Protection {
        shape: RepairShape::Brush {
            strokes: vec![paint.clone()],
        },
        refine: CoverageRefine::default(),
    });
    let full = evaluate(&image, item.clone(), 4, 4);
    assert!(
        full[1] > 0.9 && full[2] < 0.1,
        "全保护处保留原像素: {full:?}"
    );

    let erase = BrushStroke {
        erase: true,
        radius: 2.0,
        feather: 0.0,
        paths: vec![vec![anchor]],
    };
    item.protection = Some(Protection {
        shape: RepairShape::Brush {
            strokes: vec![paint, erase],
        },
        refine: CoverageRefine::default(),
    });
    let restored = evaluate(&image, item, 4, 4);
    assert!(restored[2] > 0.9, "擦除保护后恢复修复效果: {restored:?}");
}

#[test]
fn bounded_search_rejects_transparent_donors_and_limits_range() {
    // 全透明背景上只有目标所在的色块：没有可用供体。
    let empty = image_from(32, 32, |_, _| [0.0, 0.0, 0.0, 0.0]);
    let target = GradientEnd { x: 16.5, y: 16.5 };
    let repair = point_repair(
        1,
        target,
        3.0,
        target,
        SourceMode::Auto,
        SAMPLED_REPAIR_OPERATOR_VERSION,
    );
    assert!(
        search_sampled_source(&empty, &repair, &[]).is_none(),
        "全透明供体不可通过"
    );

    // 有纹理的实心画面：能给出有界距离内的建议，且部分/有效比例自洽。
    let image = image_from(64, 48, |x, y| {
        let v = if (x + y) % 7 < 3 { 0.2 } else { 0.8 };
        [v, v * 0.5, 1.0 - v, 1.0]
    });
    let suggested = search_sampled_source(&image, &repair, &[]).expect("应找到可用来源");
    let dist =
        ((suggested.anchor.x - target.x).powi(2) + (suggested.anchor.y - target.y).powi(2)).sqrt();
    assert!(dist >= 3.0 * 1.5 - 1.0, "来源须离开目标足迹: {dist}");
    assert!(
        dist <= 3.0 * 3.6 + 1.0,
        "来源搜索距离应按足迹尺度有界: {dist}"
    );
    assert!(suggested.valid_ratio > 0.0 && suggested.valid_ratio <= 1.0);
}

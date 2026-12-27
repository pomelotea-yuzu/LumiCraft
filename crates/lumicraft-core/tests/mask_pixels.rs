//! V3-11 · 手动蒙版像素夹具（审阅 R6）：软边、零覆盖、半透明与重叠区。
//!
//! 固定范围覆盖与组合求值在 S 网格上按权重 [0,1] 计算；所有执行路径（原尺寸／适窗／
//! 视口／导出）共用 `CompiledMasks::weight_at`。本夹具独立构造样点并核对加／减／相交、
//! 反选补集、边缘羽化与"空蒙版恒空""坏对象旁路"，不调用被测算子产生期望值。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "像素夹具按断言式风格展开，panic 即取证失败"
)]

use std::sync::Arc;

use lumicraft_core::{
    BlendOp, ComponentGeometry, CoverageRect, EdgeAdjust, ManualMask, ManualMaskSegment,
    MaskComponent, ParamSet, RangeBinding, RangeKind, RangeObjectRef,
};

fn coverage(object_id: &str, size: (u32, u32), samples: Vec<f32>) -> lumicraft_core::CoverageMap {
    let reference = RangeObjectRef {
        object_id: object_id.to_string(),
        kind: RangeKind::Color,
        schema: lumicraft_core::RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: "abc".to_string(),
        source_size: size,
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: size.0,
            y1: size.1,
        },
        width: size.0,
        height: size.1,
        content_id: String::new(),
        geometry_interpretation: lumicraft_core::RANGE_GEOMETRY_VERSION,
        object_version: 1,
    };
    lumicraft_core::build_range_coverage(&reference, size.0, size.1, Arc::from(samples)).unwrap()
}

fn component(id: u32, blend: BlendOp, object_id: &str) -> MaskComponent {
    MaskComponent {
        id,
        enabled: true,
        blend,
        inverted: false,
        geometry: ComponentGeometry::ColorRange {
            object_id: object_id.to_string(),
            develop_prefix: "dev".to_string(),
            recipe: None,
        },
    }
}

fn segment(components: Vec<MaskComponent>, inverted: bool) -> ManualMaskSegment {
    ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "m".to_string(),
        enabled: true,
        components,
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }])
}

#[test]
fn range_weight_is_bilinear_at_pixel_centers_and_zero_outside() {
    // 2x2 样点：左上 1，右上 0，左下 0，右下 1（对角软边）。
    let cov = coverage("a", (2, 2), vec![1.0, 0.0, 0.0, 1.0]);
    let binding = RangeBinding {
        object_id: "a".to_string(),
        coverage: cov,
    };
    let masks = lumicraft_core::CompiledMasks::compile(
        Some(&segment(vec![component(1, BlendOp::Add, "a")], false)),
        &[binding],
    );
    assert_eq!(
        masks.weight_at(0, 0.0 + 0.5, 0.0 + 0.5),
        1.0,
        "左上像素中心满覆盖"
    );
    assert_eq!(
        masks.weight_at(0, 1.0 + 0.5, 0.0 + 0.5),
        0.0,
        "右上像素中心零覆盖"
    );
    assert!(
        (masks.weight_at(0, 1.0, 1.0) - 0.5).abs() < 0.01,
        "网格中心对角软边约半，实际 {}",
        masks.weight_at(0, 1.0, 1.0)
    );
    // 矩形外（负坐标中心）为零。
    assert_eq!(masks.weight_at(0, -1.5, 0.5), 0.0, "矩形外为零");
}

#[test]
fn add_subtract_intersect_and_inverted_complement() {
    // 两块互补范围：A 左半满、B 右半满（2 个像素中心）。
    let a = coverage("a", (2, 1), vec![1.0, 0.0]);
    let b = coverage("b", (2, 1), vec![0.0, 1.0]);
    let bindings = vec![
        RangeBinding {
            object_id: "a".to_string(),
            coverage: a,
        },
        RangeBinding {
            object_id: "b".to_string(),
            coverage: b,
        },
    ];
    // 加：a+(1-a)b，两块各覆盖一半，非重叠处满。
    let add = lumicraft_core::CompiledMasks::compile(
        Some(&segment(
            vec![
                component(1, BlendOp::Add, "a"),
                component(2, BlendOp::Add, "b"),
            ],
            false,
        )),
        &bindings,
    );
    assert_eq!(add.weight_at(0, 0.0 + 0.5, 0.0 + 0.5), 1.0);
    assert_eq!(add.weight_at(0, 1.0 + 0.5, 0.0 + 0.5), 1.0);
    // 相交：ab，两块不重叠 ⇒ 处处为零。
    let intersect = lumicraft_core::CompiledMasks::compile(
        Some(&segment(
            vec![
                component(1, BlendOp::Add, "a"),
                component(2, BlendOp::Intersect, "b"),
            ],
            false,
        )),
        &bindings,
    );
    assert_eq!(intersect.weight_at(0, 0.0 + 0.5, 0.0 + 0.5), 0.0);
    assert_eq!(intersect.weight_at(0, 1.0 + 0.5, 0.0 + 0.5), 0.0);
    // 减：a(1-b)，左半保留、右半清零。
    let subtract = lumicraft_core::CompiledMasks::compile(
        Some(&segment(
            vec![
                component(1, BlendOp::Add, "a"),
                component(2, BlendOp::Subtract, "b"),
            ],
            false,
        )),
        &bindings,
    );
    assert_eq!(subtract.weight_at(0, 0.0 + 0.5, 0.0 + 0.5), 1.0);
    assert_eq!(subtract.weight_at(0, 1.0 + 0.5, 0.0 + 0.5), 0.0);
    // 整蒙版反选：有效组成结果恰为零时得补集（审阅 R5）。
    let inverted = lumicraft_core::CompiledMasks::compile(
        Some(&segment(vec![component(1, BlendOp::Add, "a")], true)),
        &bindings,
    );
    assert_eq!(
        inverted.weight_at(0, 0.0 + 0.5, 0.0 + 0.5),
        0.0,
        "A 满处反选为零"
    );
    assert_eq!(
        inverted.weight_at(0, 1.0 + 0.5, 0.0 + 0.5),
        1.0,
        "A 零处反选为满"
    );
}

#[test]
fn overlapping_regions_combine_by_order() {
    // 两块重叠软范围：重叠区按 a+(1-a)b 单调增，不超过 1。
    let a = coverage("a", (1, 1), vec![0.6]);
    let b = coverage("b", (1, 1), vec![0.5]);
    let bindings = vec![
        RangeBinding {
            object_id: "a".to_string(),
            coverage: a,
        },
        RangeBinding {
            object_id: "b".to_string(),
            coverage: b,
        },
    ];
    let add = lumicraft_core::CompiledMasks::compile(
        Some(&segment(
            vec![
                component(1, BlendOp::Add, "a"),
                component(2, BlendOp::Add, "b"),
            ],
            false,
        )),
        &bindings,
    );
    let expected = 0.6 + (1.0 - 0.6) * 0.5; // 0.8
    assert!(
        (add.weight_at(0, 0.0 + 0.5, 0.0 + 0.5) - expected).abs() < 0.01,
        "重叠相加应为 a+(1-a)b"
    );
}

#[test]
fn empty_and_broken_masks_are_zero_even_when_inverted() {
    // 无组件：空蒙版恒空，反选也不铺满（R5）。
    let empty = lumicraft_core::CompiledMasks::compile(Some(&segment(vec![], true)), &[]);
    assert_eq!(empty.weight_at(0, 0.0 + 0.5, 0.0 + 0.5), 0.0);
    // 引用缺失对象：整张蒙版 broken，旁路为零。
    let broken = lumicraft_core::CompiledMasks::compile(
        Some(&segment(vec![component(1, BlendOp::Add, "missing")], true)),
        &[],
    );
    assert_eq!(
        broken.weight_at(0, 0.0 + 0.5, 0.0 + 0.5),
        0.0,
        "坏对象旁路不铺满"
    );
}

#[test]
fn feather_softens_edge_without_changing_flat_regions() {
    // 左半满、右半空的硬边范围；羽化=0 时边缘逐位保留，羽化>0 时边缘软化为 (0,1)。
    let cov = coverage("a", (4, 1), vec![1.0, 1.0, 0.0, 0.0]);
    let binding = RangeBinding {
        object_id: "a".to_string(),
        coverage: cov,
    };
    let mut seg = segment(vec![component(1, BlendOp::Add, "a")], false);
    // 羽化为零：边缘权重逐位保留（左半=1、右半=0）。
    let neutral =
        lumicraft_core::CompiledMasks::compile(Some(&seg), std::slice::from_ref(&binding));
    assert_eq!(neutral.weight_at(0, 1.5, 0.5), 1.0, "羽化为零保留满权重");
    assert_eq!(neutral.weight_at(0, 2.5, 0.5), 0.0, "羽化为零保留零权重");
    // 羽化>0：边缘像素软化到 (0,1)。
    seg.masks[0].edge = EdgeAdjust {
        inset: 0,
        smooth: 0,
        feather: 4,
    };
    let masks = lumicraft_core::CompiledMasks::compile(Some(&seg), &[binding]);
    let edge = masks.weight_at(0, 2.5, 0.5);
    assert!(
        edge > 0.0 && edge < 1.0,
        "羽化后边缘应软化到 (0,1)，实际 {edge}"
    );
}

#[test]
fn local_at_respects_zero_coverage_and_monochrome() {
    // 覆盖为零处，局部参数不改变曝光；满覆盖处，曝光指数按权重累加。
    let cov = coverage("a", (2, 1), vec![0.0, 1.0]);
    let binding = RangeBinding {
        object_id: "a".to_string(),
        coverage: cov,
    };
    let mut seg = segment(vec![component(1, BlendOp::Add, "a")], false);
    let mut params = ParamSet::new();
    let source = lumicraft_core::SourceKind::Ordinary;
    for (key, value) in [
        ("exposure.ev", lumicraft_core::ParamValue::F32(1.0)),
        ("color.temperature", lumicraft_core::ParamValue::F32(0.5)),
    ] {
        let spec = lumicraft_core::param::spec_for_str(key).unwrap();
        params.insert(&spec.key, value, source).unwrap();
    }
    seg.masks[0].params = params;
    let masks = lumicraft_core::CompiledMasks::compile(Some(&seg), &[binding]);
    let (exp_zero, color_zero) = masks.local_at(0.0, 0.0, 0.5, false);
    assert_eq!(exp_zero, 0.0, "零覆盖不叠加曝光");
    assert_eq!(color_zero, [1.0, 1.0, 1.0], "零覆盖不叠加颜色");
    let (exp_full, color_full) = masks.local_at(1.0, 0.0, 0.5, false);
    assert!(exp_full > 0.0, "满覆盖叠加曝光");
    assert_ne!(color_full, [1.0, 1.0, 1.0], "满覆盖叠加颜色");
    // 全局黑白：明暗仍生效、颜色项旁路。
    let (exp_mono, color_mono) = masks.local_at(1.0, 0.0, 0.5, true);
    assert_eq!(exp_mono, exp_full, "黑白不旁路明暗");
    assert_eq!(color_mono, [1.0, 1.0, 1.0], "黑白旁路局部颜色项");
}

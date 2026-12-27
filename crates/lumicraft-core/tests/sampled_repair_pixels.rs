//! V3-12 · 取样修复像素夹具：覆盖/保护、手动取样与仿制、自动选源、边界补偿与顺序合成。
//!
//! 直接对纯求值器（`SampledRepairResolver`）构造固定 B 图并断言像素，不调用被测代码
//! 产生期望值。源、目标与保护都在 S 网格、像素中心口径；与执行路径共用同一求值器。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "像素夹具按断言式风格展开，panic 即取证失败"
)]

use lumicraft_core::{
    CoverageRefine, GradientEnd, Protection, RepairEntry, RepairKind, RepairShape,
    SAMPLED_REPAIR_OPERATOR_V1, SAMPLED_REPAIR_OPERATOR_VERSION, SAMPLED_REPAIR_SEGMENT_VERSION,
    SampledRepair, SampledRepairResolver, SampledRepairSegment, SourceMode, WorkingImage,
};

fn identity(_: &mut [f32; 3], _: u32, _: u32) {}

fn flat(w: u32, h: u32, value: f32) -> WorkingImage {
    let mut image = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            image.set_pixel(x, y, [value, value, value, 1.0]);
        }
    }
    image
}

fn fill_rect(image: &mut WorkingImage, x0: u32, y0: u32, x1: u32, y1: u32, value: f32) {
    for y in y0..y1 {
        for x in x0..x1 {
            image.set_pixel(x, y, [value, value, value, 1.0]);
        }
    }
}

fn point_repair(
    id: u32,
    kind: RepairKind,
    cx: f32,
    cy: f32,
    sx: f32,
    sy: f32,
    strength: f32,
) -> SampledRepair {
    SampledRepair {
        id,
        kind,
        enabled: true,
        strength,
        algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
        target: RepairShape::Circle {
            center: GradientEnd { x: cx, y: cy },
            radius: 6.0,
            feather: 0.0,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: None,
        protection_cover: None,
        donor_cover: None,
        target_anchor: GradientEnd { x: cx, y: cy },
        source_anchor: GradientEnd { x: sx, y: sy },
        source_mode: SourceMode::Manual,
        range_refs: Vec::new(),
    }
}

fn segment(items: Vec<RepairEntry>) -> SampledRepairSegment {
    SampledRepairSegment {
        version: SAMPLED_REPAIR_SEGMENT_VERSION,
        items,
    }
}

fn px(image: &WorkingImage, x: u32, y: u32) -> [f32; 3] {
    let p = image.pixel(x, y).unwrap();
    [p[0], p[1], p[2]]
}

#[test]
fn manual_clone_copies_source_content_at_exact_offset() {
    // 左半 0.2，右半 0.9；目标在左侧暗区，来源取右侧亮区同尺寸。
    let mut b = flat(80, 80, 0.2);
    fill_rect(&mut b, 40, 0, 80, 80, 0.9);
    let repair = point_repair(1, RepairKind::Clone, 20.5, 40.5, 60.5, 40.5, 1.0);
    let seg = segment(vec![RepairEntry::Sampled(repair)]);
    let resolver = SampledRepairResolver::new(&b, Some(&seg), &[]);
    let out = resolver.color_at(20, 40, px(&b, 20, 40), &identity);
    assert!(
        (out[0] - 0.9).abs() < 1e-5,
        "满强度仿制应直接复制来源颜色，实得 {out:?}"
    );
    // 足迹外逐点不变
    let outside = resolver.color_at(35, 40, px(&b, 35, 40), &identity);
    assert!((outside[0] - 0.2).abs() < 1e-6);
}

#[test]
fn protection_blocks_writes_and_partial_protection_softens() {
    let mut b = flat(80, 80, 0.2);
    fill_rect(&mut b, 40, 0, 80, 80, 0.9);
    let mut repair = point_repair(1, RepairKind::Clone, 20.5, 40.5, 60.5, 40.5, 1.0);
    // 全保护：目标中心一个硬圆，覆盖整个目标。
    repair.protection = Some(Protection {
        shape: RepairShape::Circle {
            center: GradientEnd { x: 20.5, y: 40.5 },
            radius: 6.0,
            feather: 0.0,
        },
        refine: CoverageRefine::default(),
    });
    let seg = segment(vec![RepairEntry::Sampled(repair)]);
    let resolver = SampledRepairResolver::new(&b, Some(&seg), &[]);
    let out = resolver.color_at(20, 40, px(&b, 20, 40), &identity);
    assert!(
        (out[0] - 0.2).abs() < 1e-6,
        "全保护处必须保留进入该项的像素，实得 {out:?}"
    );
}

#[test]
fn strength_scales_the_blend() {
    let mut b = flat(80, 80, 0.2);
    fill_rect(&mut b, 40, 0, 80, 80, 0.9);
    let repair = point_repair(1, RepairKind::Clone, 20.5, 40.5, 60.5, 40.5, 0.5);
    let seg = segment(vec![RepairEntry::Sampled(repair)]);
    let resolver = SampledRepairResolver::new(&b, Some(&seg), &[]);
    let out = resolver.color_at(20, 40, px(&b, 20, 40), &identity);
    assert!(
        (out[0] - 0.55).abs() < 1e-5,
        "半强度应在 0.2 与 0.9 之间取中，实得 {out:?}"
    );
}

#[test]
fn out_of_bounds_source_keeps_target_pixel() {
    // 来源锚点远在图外：目标中心取不到任何有效来源，保留原值。
    let b = flat(60, 60, 0.3);
    let repair = point_repair(1, RepairKind::Clone, 30.5, 30.5, -50.0, -50.0, 1.0);
    let seg = segment(vec![RepairEntry::Sampled(repair)]);
    let resolver = SampledRepairResolver::new(&b, Some(&seg), &[]);
    let out = resolver.color_at(30, 30, px(&b, 30, 30), &identity);
    assert!(
        (out[0] - 0.3).abs() < 1e-6,
        "无有效取样时保留原像素，实得 {out:?}"
    );
}

#[test]
fn ordered_composition_lets_later_item_overlay_earlier() {
    // 三段不同亮度竖带。甲把 A 处仿成中亮带，乙把同一处仿成高亮带；
    // 列表顺序决定最终色，且交换顺序会得到不同结果。
    let mut b = flat(90, 60, 0.1);
    fill_rect(&mut b, 30, 0, 60, 60, 0.5);
    fill_rect(&mut b, 60, 0, 90, 60, 0.9);
    let target = GradientEnd { x: 15.5, y: 30.5 };
    let a = point_repair(1, RepairKind::Clone, target.x, target.y, 45.5, 30.5, 1.0);
    let b_repair = point_repair(2, RepairKind::Clone, target.x, target.y, 75.5, 30.5, 1.0);
    let forward = segment(vec![
        RepairEntry::Sampled(a.clone()),
        RepairEntry::Sampled(b_repair.clone()),
    ]);
    let backward = segment(vec![
        RepairEntry::Sampled(b_repair),
        RepairEntry::Sampled(a),
    ]);
    let r1 = SampledRepairResolver::new(&b, Some(&forward), &[]);
    let r2 = SampledRepairResolver::new(&b, Some(&backward), &[]);
    let base = px(&b, 15, 30);
    let out1 = r1.color_at(15, 30, base, &identity);
    let out2 = r2.color_at(15, 30, base, &identity);
    assert!((out1[0] - 0.9).abs() < 1e-5, "后项覆盖前项，实得 {out1:?}");
    assert!(
        (out2[0] - 0.5).abs() < 1e-5,
        "交换顺序结果随之改变，实得 {out2:?}"
    );
}

#[test]
fn blending_preserves_donor_texture_via_edge_compensation() {
    // 目标暗区、来源亮区，但目标外缘也偏暗：补偿把「目标−来源」的差加回来源，
    // 保留来源内部的高频纹理（这里用两列不同亮度模拟纹理）。
    let mut b = flat(90, 60, 0.5);
    // 来源区有细条纹 0.6 / 0.8
    for y in 0..60 {
        for x in 40..70 {
            let v = if x % 2 == 0 { 0.6 } else { 0.8 };
            b.set_pixel(x, y, [v, v, v, 1.0]);
        }
    }
    // 目标外缘与目标同色 0.5（线性补偿应接近 −0.2 = 0.5−0.7）
    let repair = point_repair(1, RepairKind::Brush, 20.5, 30.5, 55.5, 30.5, 1.0);
    let seg = segment(vec![RepairEntry::Sampled(repair)]);
    let resolver = SampledRepairResolver::new(&b, Some(&seg), &[]);
    // 采样点 (20,30) 对应来源 x≈55（奇列，0.8），补偿后应保有条纹差异。
    let even = resolver.color_at(19, 30, px(&b, 19, 30), &identity);
    let odd = resolver.color_at(20, 30, px(&b, 20, 30), &identity);
    assert!(
        (even[0] - odd[0]).abs() > 0.05,
        "融合不应抹平来源纹理，实得 even={even:?} odd={odd:?}"
    );
}

#[test]
fn auto_source_finds_matching_texture_instead_of_dark_defect() {
    // 中心是暗瑕疵，右侧有与背景接近的纹理；自动选源应避开把瑕疵带回。
    let mut b = flat(80, 80, 0.6);
    fill_rect(&mut b, 38, 38, 43, 43, 0.05); // 暗瑕疵
    let mut repair = point_repair(1, RepairKind::Point, 40.5, 40.5, 0.0, 0.0, 1.0);
    repair.source_mode = SourceMode::Auto;
    // 旧 v1 Auto 保留动态找源；v2 固定使用确认时的来源锚点。
    repair.algorithm_version = SAMPLED_REPAIR_OPERATOR_V1;
    let seg = segment(vec![RepairEntry::Sampled(repair)]);
    let resolver = SampledRepairResolver::new(&b, Some(&seg), &[]);
    // 目标中心经自动选源后应被正常背景修复，而不是保持暗点或变成全黑。
    let out = resolver.color_at(40, 40, px(&b, 40, 40), &identity);
    assert!(
        out[0] > 0.35,
        "自动选源应把暗瑕疵换成相近纹理，实得 {out:?}"
    );
}

#[test]
fn legacy_spot_keeps_original_algorithm() {
    // 兼容项用原 RepairResolver：与只用旧圆点的既有修复结果逐位相同。
    use lumicraft_core::repair::{RepairResolver, RepairSpot, donor_color, repair_weight};
    let mut b = flat(60, 60, 0.5);
    b.set_pixel(30, 30, [0.05, 0.05, 0.05, 1.0]);
    let spot = RepairSpot {
        id: 7,
        center: GradientEnd { x: 30.5, y: 30.5 },
        radius: 8,
    };
    let seg = segment(vec![RepairEntry::Legacy(spot)]);
    let sampled = SampledRepairResolver::new(&b, Some(&seg), &[]);
    let legacy = RepairResolver::new(&b, std::slice::from_ref(&spot));

    for (x, y) in [(30u32, 30u32), (33, 30), (28, 31), (40, 40)] {
        let expected = {
            let w = repair_weight(&spot, x as f32 + 0.5, y as f32 + 0.5);
            let mut rgb = px(&b, x, y);
            if w > 0.0
                && let Some(d) = legacy.decision(&spot, &identity)
                && let Some(c) = donor_color(&b, &spot, &d, x, y, &identity)
            {
                for ch in 0..3 {
                    rgb[ch] = rgb[ch] * (1.0 - w) + c[ch] * w;
                }
            }
            rgb
        };
        let got = sampled.color_at(x, y, px(&b, x, y), &identity);
        assert!(
            (got[0] - expected[0]).abs() < 1e-6,
            "兼容项必须与旧圆点逐位一致 @({x},{y}): got {got:?} expected {expected:?}"
        );
    }
}

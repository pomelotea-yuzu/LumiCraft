#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::float_cmp
)]

use super::*;

fn solid(w: u32, h: u32, px: [f32; 4]) -> WorkingImage {
    let mut img = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            img.set_pixel(x, y, px);
        }
    }
    img
}

/// 左上亮、右下暗的不对称图：任何上下／左右错位都会在这里露出来。
fn asymmetric(w: u32, h: u32) -> WorkingImage {
    let mut img = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            let v = 0.25 + 0.75 * (x + y * w) as f32 / (w * h) as f32;
            img.set_pixel(x, y, [v, v * 0.5, 1.0 - v, 1.0]);
        }
    }
    img
}

const ALL: u64 = u64::MAX;

#[test]
fn full_target_delivers_the_untouched_working_image() {
    let src = asymmetric(7, 5);
    let out = execute(&src, &RenderTarget::Full, ALL).unwrap();
    assert_eq!((out.width(), out.height()), (7, 5));
    assert_eq!(out.as_slice(), src.as_slice());
}

#[test]
fn region_is_one_to_one_and_bit_exact() {
    // 100% 必须是物理像素 1:1：与源同坐标逐样本相等，不发生任何重采样
    let src = asymmetric(32, 20);
    for region in [
        PixelRegion {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        },
        PixelRegion {
            x: 11,
            y: 3,
            width: 5,
            height: 7,
        },
        // 恰好贴右／贴下边界（半开区间）
        PixelRegion {
            x: 24,
            y: 12,
            width: 8,
            height: 8,
        },
    ] {
        let out = execute(&src, &RenderTarget::Region(region), ALL).unwrap();
        assert_eq!((out.width(), out.height()), (region.width, region.height));
        for y in 0..region.height {
            for x in 0..region.width {
                assert_eq!(
                    out.pixel(x, y).unwrap(),
                    src.pixel(region.x + x, region.y + y).unwrap(),
                    "({x},{y}) 不是 1:1 取片"
                );
            }
        }
    }
}

#[test]
fn half_open_bounds_are_enforced() {
    let src = solid(10, 10, [0.5, 0.5, 0.5, 1.0]);
    // 越界一格就要报错，而不是悄悄夹到边界
    let e = execute(
        &src,
        &RenderTarget::Region(PixelRegion {
            x: 5,
            y: 5,
            width: 6,
            height: 1,
        }),
        ALL,
    )
    .unwrap_err();
    assert!(matches!(e, ExecError::RegionOutside { .. }), "{e}");
    // 恰好到边界合法
    assert!(
        execute(
            &src,
            &RenderTarget::Region(PixelRegion {
                x: 5,
                y: 5,
                width: 5,
                height: 5,
            }),
            ALL,
        )
        .is_ok()
    );
    for zero in [
        PixelRegion {
            x: 0,
            y: 0,
            width: 0,
            height: 4,
        },
        PixelRegion {
            x: 10,
            y: 0,
            width: 1,
            height: 1,
        },
    ] {
        assert!(
            execute(&src, &RenderTarget::Region(zero), ALL).is_err(),
            "{zero:?} 不该被接受"
        );
    }
}

#[test]
fn fit_never_upscales() {
    let src = solid(64, 48, [0.2, 0.4, 0.6, 1.0]);
    for (w, h) in [(1024, 1024), (64, 48), (200, 30), (30, 200)] {
        let out = execute(
            &src,
            &RenderTarget::Fit {
                width: w,
                height: h,
            },
            ALL,
        )
        .unwrap();
        let (ow, oh) = (out.width(), out.height());
        assert!(
            ow <= src.width() && oh <= src.height(),
            "{w}x{h} → {ow}x{oh} 放大了"
        );
    }
    // 框比图大：原样交付，逐样本一致（"缩小的位图放大交付"就是靠这条拦住）
    let big = execute(
        &src,
        &RenderTarget::Fit {
            width: 4000,
            height: 4000,
        },
        ALL,
    )
    .unwrap();
    assert_eq!(big.as_slice(), src.as_slice());
    assert_eq!((big.width(), big.height()), (64, 48));
}

#[test]
fn fit_keeps_aspect_and_fits_inside_the_box() {
    let src = asymmetric(120, 80);
    let out = execute(
        &src,
        &RenderTarget::Fit {
            width: 30,
            height: 30,
        },
        ALL,
    )
    .unwrap();
    assert_eq!((out.width(), out.height()), (30, 20));
    assert!(f64::from(out.width()) / f64::from(out.height()) - 1.5 < 0.01);
    // 非整数比：100×70 装进 33×33 → 33×23（等比且不超过框）
    let src = asymmetric(100, 70);
    let out = execute(
        &src,
        &RenderTarget::Fit {
            width: 33,
            height: 33,
        },
        ALL,
    )
    .unwrap();
    assert!(out.width() <= 33 && out.height() <= 33);
    assert_eq!((out.width(), out.height()), (33, 23));
}

#[test]
fn uniform_field_stays_uniform_under_scaling() {
    // 面积平均的基本正确性：均匀场缩放后仍逐点等于同一值（无偏移、无边缘渗色）
    let src = solid(64, 64, [0.25, 0.5, 0.75, 1.0]);
    let out = execute(
        &src,
        &RenderTarget::Fit {
            width: 20,
            height: 20,
        },
        ALL,
    )
    .unwrap();
    let want = [0.25f32, 0.5, 0.75, 1.0];
    for y in 0..out.height() {
        for x in 0..out.width() {
            let px = out.pixel(x, y).unwrap();
            for c in 0..4 {
                assert!(
                    (f64::from(px[c]) - f64::from(want[c])).abs() < 1e-5,
                    "({x},{y}) = {px:?}"
                );
            }
        }
    }
}

#[test]
fn checkerboard_downscale_averages_exactly() {
    // 1 px 棋盘整 2 倍缩小：每格黑白各半，均值必须是 0.5（参考像素由构造直接给出）
    let mut src = WorkingImage::zeros(8, 8).unwrap();
    for y in 0..8 {
        for x in 0..8 {
            let v = if (x + y) % 2 == 0 { 1.0 } else { 0.0 };
            src.set_pixel(x, y, [v, v, v, 1.0]);
        }
    }
    let out = execute(
        &src,
        &RenderTarget::Fit {
            width: 4,
            height: 4,
        },
        ALL,
    )
    .unwrap();
    for y in 0..4 {
        for x in 0..4 {
            let px = out.pixel(x, y).unwrap();
            assert!((px[0] - 0.5).abs() < 1e-6, "({x},{y}) = {px:?}");
        }
    }
}

#[test]
fn transparent_pixels_do_not_bleed_colour_into_edges() {
    // 一半不透明纯白、一半全透明但藏着饱和颜色：
    // 非预乘直接平均会得到"发白的杂色"，预乘空间平均必须仍是纯白
    let mut src = WorkingImage::zeros(4, 1).unwrap();
    for x in 0..2 {
        src.set_pixel(x, 0, [1.0, 1.0, 1.0, 1.0]);
    }
    for x in 2..4 {
        // 约定：A==0 的像素按全 0 存（先规范化），缩放不得从透明区带出色
        src.set_pixel(x, 0, [0.0, 0.0, 0.0, 0.0]);
    }
    src.normalize_fully_transparent();
    let out = execute(
        &src,
        &RenderTarget::Fit {
            width: 2,
            height: 1,
        },
        ALL,
    )
    .unwrap();
    let left = out.pixel(0, 0).unwrap();
    let right = out.pixel(1, 0).unwrap();
    assert!(
        (left[0] - 1.0).abs() < 1e-6 && (left[3] - 1.0).abs() < 1e-6,
        "{left:?}"
    );
    assert_eq!(
        right,
        [0.0, 0.0, 0.0, 0.0],
        "透明区被平均成了可见颜色：{right:?}"
    );
}

#[test]
fn partial_alpha_is_weighted_not_dropped() {
    // 预乘平均后还原：0.5 透明的白与不透明的白各半 ⇒ 结果仍是白，alpha 为 0.5
    let mut src = WorkingImage::zeros(2, 1).unwrap();
    src.set_pixel(0, 0, [1.0, 1.0, 1.0, 1.0]);
    src.set_pixel(1, 0, [1.0, 1.0, 1.0, 0.0]);
    let out = execute(
        &src,
        &RenderTarget::Fit {
            width: 1,
            height: 1,
        },
        ALL,
    )
    .unwrap();
    let px = out.pixel(0, 0).unwrap();
    assert!((px[3] - 0.5).abs() < 1e-6, "alpha {px:?}");
    assert!((px[0] - 1.0).abs() < 1e-5, "RGB 被预乘搞偏：{px:?}");
}

#[test]
fn budget_is_checked_before_allocating() {
    let src = asymmetric(64, 64);
    let e = execute(&src, &RenderTarget::Full, 100).unwrap_err();
    assert_eq!(
        e,
        ExecError::OverBudget {
            needed_pixels: 64 * 64,
            limit: 100
        }
    );
    // 区域目标按裁片大小收账，不是按原图
    let e = execute(
        &src,
        &RenderTarget::Region(PixelRegion {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        }),
        50,
    )
    .unwrap_err();
    assert!(matches!(
        e,
        ExecError::OverBudget {
            needed_pixels: 100,
            ..
        }
    ));
}

#[test]
fn target_extent_matches_execute_for_every_target() {
    let src = asymmetric(41, 17);
    for target in [
        RenderTarget::Full,
        RenderTarget::Fit {
            width: 12,
            height: 12,
        },
        RenderTarget::Region(PixelRegion {
            x: 3,
            y: 4,
            width: 9,
            height: 6,
        }),
    ] {
        let predicted = target_extent((src.width(), src.height()), &target);
        let got = execute(&src, &target, ALL).unwrap();
        assert_eq!(
            (got.width(), got.height()),
            predicted,
            "{target:?} 的预测尺寸与实际不符"
        );
    }
}

#[test]
fn strided_input_is_read_through_its_real_row_length() {
    // 带跨距填充的工作图（RAW 显影就是这种）：取片必须按 stride 走，不能按紧凑行算
    let mut img = WorkingImage::zeros(6, 4).unwrap();
    for y in 0..4 {
        for x in 0..6 {
            img.set_pixel(x, y, [x as f32, y as f32, 0.0, 1.0]);
        }
    }
    let padded = WorkingImage::from_samples(6, 4, 8 * SAMPLES_PER_PIXEL, {
        let mut data = vec![0f32; 8 * SAMPLES_PER_PIXEL * 4];
        for y in 0..4usize {
            for x in 0..6usize {
                let o = y * 8 * SAMPLES_PER_PIXEL + x * SAMPLES_PER_PIXEL;
                data[o] = x as f32;
                data[o + 1] = y as f32;
                data[o + 2] = 0.0;
                data[o + 3] = 1.0;
            }
        }
        data
    })
    .unwrap();
    assert_eq!(padded.stride(), 8 * SAMPLES_PER_PIXEL);
    let out = execute(
        &padded,
        &RenderTarget::Region(PixelRegion {
            x: 2,
            y: 1,
            width: 3,
            height: 2,
        }),
        ALL,
    )
    .unwrap();
    assert_eq!(out.pixel(0, 0).unwrap(), [2.0, 1.0, 0.0, 1.0]);
    assert_eq!(out.pixel(2, 1).unwrap(), [4.0, 2.0, 0.0, 1.0]);
    assert_eq!(out.stride(), 3 * SAMPLES_PER_PIXEL, "裁片应回到紧凑布局");
}

#[test]
fn spans_partition_each_axis_without_gaps() {
    // 覆盖区间不重不漏，且权重和为 1
    let span = spans(8, 4);
    assert_eq!(span.len(), 4);
    assert_eq!((span[0].lo, span[0].hi), (0, 2));
    assert_eq!((span[3].lo, span[3].hi), (6, 8));
    // 每个输出像素的权重和为 1，且所有区间拼起来覆盖整行不重不漏
    for s in &span {
        let sum: f64 = weights(s).map(|(_, w)| w).sum();
        assert!((sum - 1.0).abs() < 1e-12, "{s:?} 权重和 {sum}");
    }
    let non_integer = spans(7, 3);
    for s in &non_integer {
        let sum: f64 = weights(s).map(|(_, w)| w).sum();
        assert!((sum - 1.0).abs() < 1e-12, "非整数比 {s:?} 权重和 {sum}");
    }
}

// ---- C04 任务 2.1：裁剪与局部渐变的像素规则 ----

use crate::document::{GradientEnd, LinearGradient};
use crate::local::{LocalOps, LocalRegion};

/// `WorkingImage::pixel` 返回 Option：越界就该炸测试，不想每处都 unwrap
fn px(img: &WorkingImage, x: u32, y: u32) -> [f32; 4] {
    img.pixel(x, y).expect("夹具内坐标必然在界内")
}

fn region(g: LinearGradient) -> LocalRegion {
    LocalRegion::linear(1, g.start, g.end, g.exposure_ev)
}

fn grad(x0: f32, y0: f32, x1: f32, y1: f32, ev: f32) -> LinearGradient {
    LinearGradient {
        start: GradientEnd { x: x0, y: y0 },
        end: GradientEnd { x: x1, y: y1 },
        exposure_ev: ev,
    }
}

/// 从取样定义独立重算一遍期望增益（不复用实现的辅助函数）。
fn expected_gain(g: &LinearGradient, px: u32, py: u32) -> f32 {
    let cx = px as f32 + 0.5;
    let cy = py as f32 + 0.5;
    let dx = g.end.x - g.start.x;
    let dy = g.end.y - g.start.y;
    let denom = dx * dx + dy * dy;
    let t = ((cx - g.start.x) * dx + (cy - g.start.y) * dy) / denom;
    (2f32).powf(t.clamp(0.0, 1.0) * g.exposure_ev)
}

#[test]
fn crop_defines_the_composed_grid_and_region_maps_back_to_source() {
    // 8×6 的不对称图：裁 [2,3) × [1,5)，100% 取片按**裁后**坐标给
    let src = asymmetric(8, 6);
    let crop = CropRect {
        x: 3,
        y: 2,
        width: 5,
        height: 4,
    };
    let composition = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: Some(crop),
        local_regions: Vec::new(),

        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    let full = execute_composed(&src, &composition, &RenderTarget::Full, ALL).unwrap();
    assert_eq!((full.width(), full.height()), (5, 4), "成片尺寸 = 裁剪宽高");
    // 裁后 (0,0) 必须等于源 (3,2)：错位一格就会被这条抓到
    assert_eq!(px(&full, 0, 0), px(&src, 3, 2));
    assert_eq!(px(&full, 4, 3), px(&src, 7, 5));
    // 裁后网格上的 100% 取片与"先裁再取"结果一致
    let tile = execute_composed(
        &src,
        &composition,
        &RenderTarget::Region(PixelRegion {
            x: 1,
            y: 1,
            width: 3,
            height: 2,
        }),
        ALL,
    )
    .unwrap();
    assert_eq!((tile.width(), tile.height()), (3, 2));
    for y in 0..2 {
        for x in 0..3 {
            assert_eq!(px(&tile, x, y), px(&full, x + 1, y + 1));
        }
    }
    // 裁后坐标越界必须被拒（不是静默夹到边界）
    assert!(matches!(
        execute_composed(
            &src,
            &composition,
            &RenderTarget::Region(PixelRegion {
                x: 3,
                y: 0,
                width: 3,
                height: 2,
            }),
            ALL
        ),
        Err(ExecError::RegionOutside { .. })
    ));
}

#[test]
fn crop_outside_the_working_image_is_refused() {
    let src = asymmetric(8, 6);
    let composition = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: Some(CropRect {
            x: 6,
            y: 0,
            width: 4,
            height: 4,
        }),
        local_regions: Vec::new(),

        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    assert!(matches!(
        execute_composed(&src, &composition, &RenderTarget::Full, ALL),
        Err(ExecError::RegionOutside { .. })
    ));
}

#[test]
fn local_gain_follows_source_coordinates_and_leaves_alpha_alone() {
    // 半透明样本：alpha 必须逐位不变，RGB 按源坐标乘增益
    let mut src = WorkingImage::zeros(10, 4).unwrap();
    for y in 0..4 {
        for x in 0..10 {
            src.set_pixel(x, y, [0.5, 0.25, 0.75, 0.4]);
        }
    }
    let g = grad(2.0, 0.0, 6.0, 0.0, 1.5);
    let composition = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: None,
        local_regions: vec![region(g)],

        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    let out = execute_composed(&src, &composition, &RenderTarget::Full, ALL).unwrap();
    for x in 0..10 {
        let gain = expected_gain(&g, x, 0);
        let got = px(&out, x, 2);
        assert_eq!(got[3], 0.4, "alpha 不得被局部增益改写");
        assert_eq!(got[0], 0.5 * gain, "x={x} 的线性 RGB 增益");
        assert_eq!(got[1], 0.25 * gain);
        assert_eq!(got[2], 0.75 * gain);
    }
    // 起点侧恰为 1、终点侧恰为 2^EV、两侧之外截断
    assert_eq!(px(&out, 0, 0)[0], 0.5);
    assert_eq!(px(&out, 9, 0)[0], 0.5 * (2f32).powf(1.5));
}

/// C07-05 的像素等价腿：旧单渐变迁成的选区必须与**独立旧公式**逐位一致。
/// 同一二进制内自比，不用新管线对拍新管线。
#[test]
fn migrated_single_gradient_matches_the_independent_legacy_reference() {
    let src = asymmetric(40, 24);
    let old = grad(3.5, 2.0, 30.0, 18.0, -1.25);
    let composition = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: None,
        local_regions: vec![crate::migrate_gradient(Some(old)).remove(0)],

        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    let out = execute_composed(&src, &composition, &RenderTarget::Full, ALL).unwrap();
    for y in 0..src.height() {
        for x in 0..src.width() {
            let px = px(&out, x, y);
            let expected = expected_gain(&old, x, y);
            for (channel, value) in px.iter().enumerate().take(3) {
                assert_eq!(
                    value,
                    &(src.pixel(x, y).unwrap()[channel] * expected),
                    "迁移后的选区增益必须与旧公式逐位一致 ({x},{y})"
                );
            }
            assert_eq!(px[3], src.pixel(x, y).unwrap()[3], "alpha 不变");
        }
    }
}

#[test]
fn crop_does_not_move_the_gradient_field() {
    // 先设渐变再裁剪：被裁掉的区域不改变保留区域的权重；扩大裁剪时
    // 新露出的区域仍按原源坐标计算（W05 的"端点不漂移"）
    let src = asymmetric(12, 3);
    let g = grad(0.0, 0.0, 12.0, 0.0, 1.0);
    let small = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: Some(CropRect {
            x: 4,
            y: 0,
            width: 4,
            height: 3,
        }),
        local_regions: vec![region(g)],

        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    let big = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: Some(CropRect {
            x: 2,
            y: 0,
            width: 8,
            height: 3,
        }),
        local_regions: vec![region(g)],

        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    let a = execute_composed(&src, &small, &RenderTarget::Full, ALL).unwrap();
    let b = execute_composed(&src, &big, &RenderTarget::Full, ALL).unwrap();
    // 重叠区域逐位相同：裁剪没有把渐变场跟着平移
    for x in 0..4 {
        for y in 0..3 {
            assert_eq!(px(&a, x, y), px(&b, x + 2, y), "重叠列 {x}");
        }
    }
    // 新露出的列按源坐标取值，而不是按新起点重算
    assert_eq!(px(&b, 0, 1)[0], px(&src, 2, 1)[0] * expected_gain(&g, 2, 1));
}

#[test]
fn fit_resamples_the_cropped_frame_only_and_keeps_no_upscale_rule() {
    // 60×40 裁到 30×20，再适窗 10×10：只缩不放，且缩放的是裁后网格
    let src = asymmetric(60, 40);
    let composition = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: Some(CropRect {
            x: 10,
            y: 5,
            width: 30,
            height: 20,
        }),
        local_regions: Vec::new(),

        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    let fit = execute_composed(
        &src,
        &composition,
        &RenderTarget::Fit {
            width: 10,
            height: 10,
        },
        ALL,
    )
    .unwrap();
    assert_eq!(
        (fit.width(), fit.height()),
        (10, 7),
        "按裁后 30×20 等比缩放"
    );
    let small_frame = execute_composed(
        &src,
        &Composition {
            frame_extras: None,
            manual_masks: None,
            range_bindings: Vec::new(),
            monochrome: false,
            framing: Framing::NEUTRAL,
            crop: Some(CropRect {
                x: 10,
                y: 5,
                width: 30,
                height: 20,
            }),
            local_regions: Vec::new(),

            repair_spots: Vec::new(),
            sampled_repairs: None,
            analysis: None,
            auto_masks: Vec::new(),
            composition: None,
            layer_tree: None,
            generative: None,
            film: None,
            effect_ops: None,
            lens: None,
            photo_blur: None,
            photo_blur_depth: None,
            person: None,
        },
        &RenderTarget::Fit {
            width: 64,
            height: 64,
        },
        ALL,
    )
    .unwrap();
    assert_eq!(
        (small_frame.width(), small_frame.height()),
        (30, 20),
        "框够大时交付裁后原尺寸，绝不放大"
    );
}

#[test]
fn uniform_field_with_gain_stays_exact_after_scaling() {
    // 均匀场 + 局部增益 + 缩放：每个输出像素都应等于同一个值（面积权重和为 1）
    let mut src = WorkingImage::zeros(16, 16).unwrap();
    for y in 0..16 {
        for x in 0..16 {
            src.set_pixel(x, y, [0.5, 0.5, 0.5, 1.0]);
        }
    }
    let g = grad(0.0, 0.0, 16.0, 0.0, 1.0);
    let out = execute_composed(
        &src,
        &Composition {
            frame_extras: None,
            manual_masks: None,
            range_bindings: Vec::new(),
            monochrome: false,
            framing: Framing::NEUTRAL,
            crop: None,
            local_regions: vec![region(g)],

            repair_spots: Vec::new(),
            sampled_repairs: None,
            analysis: None,
            auto_masks: Vec::new(),
            composition: None,
            layer_tree: None,
            generative: None,
            film: None,
            effect_ops: None,
            lens: None,
            photo_blur: None,
            photo_blur_depth: None,
            person: None,
        },
        &RenderTarget::Fit {
            width: 4,
            height: 4,
        },
        ALL,
    )
    .unwrap();
    // 每列跨 4 个源像素，增益在该列内不恒定 → 得到该列的平均增益，
    // 但同一列的 4 行必须完全相同（横向无关的渐变不该纵向变化）
    for x in 0..4 {
        let first = px(&out, x, 0);
        for y in 1..4 {
            assert_eq!(px(&out, x, y), first, "列 {x} 上下必须一致");
        }
        assert!(first[0] > 0.5, "渐变正向必须变亮");
        assert_eq!(first[3], 1.0);
    }
    assert!(px(&out, 3, 0)[0] > px(&out, 0, 0)[0], "权重沿渐变方向递增");
}

#[test]
fn identity_composition_is_bitwise_identical_to_c03_path() {
    // 无裁剪无渐变必须走 C03 的既有语义：逐位相同，且不额外拷贝
    let src = asymmetric(13, 7);
    for target in [
        RenderTarget::Full,
        RenderTarget::Region(PixelRegion {
            x: 2,
            y: 1,
            width: 5,
            height: 4,
        }),
        RenderTarget::Fit {
            width: 6,
            height: 6,
        },
    ] {
        let legacy = execute(&src, &target, ALL).unwrap();
        let composed = execute_composed(&src, &Composition::none(), &target, ALL).unwrap();
        assert_eq!(composed.as_slice(), legacy.as_slice(), "{target:?}");
    }
}

#[test]
fn budget_is_checked_against_the_cropped_extent() {
    let src = asymmetric(40, 40);
    let composition = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: Some(CropRect {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        }),
        local_regions: Vec::new(),

        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    // 裁后只有 16 像素：按成片网格判预算，而不是按源 1600 像素
    assert!(execute_composed(&src, &composition, &RenderTarget::Full, 16).is_ok());
    let big = execute(&src, &RenderTarget::Full, 100).unwrap_err();
    assert!(matches!(big, ExecError::OverBudget { .. }));
}

fn wb_snapshot(ev: f32, temperature: f32, tint: f32) -> crate::ImagingSnapshot {
    use crate::{Domain, ImageVersions, ParamKey, ParamSet, ParamValue, SourceKind};
    let mut params = ParamSet::new();
    for (key, value) in [
        ("exposure.ev", ev),
        ("color.temperature", temperature),
        ("color.tint", tint),
    ] {
        let domain = if key.starts_with("exposure") {
            Domain::Exposure
        } else {
            Domain::Color
        };
        let name = key.split_once('.').unwrap().1;
        params
            .insert(
                &ParamKey::new(domain, name),
                ParamValue::F32(value),
                SourceKind::Ordinary,
            )
            .unwrap();
    }
    crate::ImagingSnapshot {
        frame_extras: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        light_color: None,
        source: crate::SourceIdentity::new("a".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params,
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: crate::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
        synthetic_probe: None,
    }
}

#[test]
fn ordinary_white_balance_applies_after_ev_and_keeps_alpha() {
    // EV 由 io 的工作图入口施加；执行器只负责 EV 之后的校色
    let src = asymmetric(3, 2);
    let mut src_ev = src.clone();
    for y in 0..src.height() {
        for x in 0..src.width() {
            let p = src.pixel(x, y).unwrap();
            src_ev.set_pixel(x, y, [p[0] * 2.0, p[1] * 2.0, p[2] * 2.0, p[3]]);
        }
    }
    let snapshot = wb_snapshot(1.0, 0.5, -0.25);
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let out = execute_plan(&plan, &src_ev, ALL).unwrap();
    let wb = crate::ordinary_white_balance_gains(0.5, -0.25);
    for y in 0..src.height() {
        for x in 0..src.width() {
            let before = src_ev.pixel(x, y).unwrap();
            let after = out.pixel(x, y).unwrap();
            for c in 0..3 {
                let expected = before[c] * wb[c];
                assert!(
                    (after[c] - expected).abs() <= 1e-6 * expected.abs().max(1.0),
                    "({x},{y})[c{c}] {} != {expected}",
                    after[c]
                );
            }
            assert_eq!(after[3], before[3], "alpha 必须不变");
        }
    }
    // 只复位白平衡：与从未设过白平衡的 EV-only 工作图像素逐样本一致
    let reset = wb_snapshot(1.0, 0.0, 0.0);
    let reset_plan = RenderPlan::compile(&reset, RenderTarget::Full).unwrap();
    let ev_only = execute_plan(&reset_plan, &src_ev, ALL).unwrap();
    assert_eq!(ev_only.as_slice(), src_ev.as_slice());
}

/// 独立双精度参考：逐输出像素扫描整个源窗，直接算覆盖比例后再预乘平均。
#[allow(clippy::too_many_lines)]
fn reference_fit(
    input: &WorkingImage,
    window: PixelRegion,
    out: (u32, u32),
    gradient: LinearGradient,
) -> Vec<[f64; 4]> {
    let (ow, oh) = out;
    let mut result = vec![[0f64; 4]; (ow * oh) as usize];
    for oy in 0..oh {
        let v0 = f64::from(oy) * f64::from(window.height) / f64::from(oh);
        let v1 = f64::from(oy + 1) * f64::from(window.height) / f64::from(oh);
        for ox in 0..ow {
            let u0 = f64::from(ox) * f64::from(window.width) / f64::from(ow);
            let u1 = f64::from(ox + 1) * f64::from(window.width) / f64::from(ow);
            let (mut pr, mut pg, mut pb, mut pa) = (0f64, 0f64, 0f64, 0f64);
            for sy in 0..window.height {
                let wy = overlap(v0, v1, sy) / (v1 - v0);
                if wy <= 0.0 {
                    continue;
                }
                for sx in 0..window.width {
                    let wx = overlap(u0, u1, sx) / (u1 - u0);
                    if wx <= 0.0 {
                        continue;
                    }
                    let px = input.pixel(window.x + sx, window.y + sy).unwrap();
                    let gain = f64::from(gradient.gain_at_pixel(window.x + sx, window.y + sy));
                    let w = wy * wx;
                    pr += f64::from(px[0]) * gain * f64::from(px[3]) * w;
                    pg += f64::from(px[1]) * gain * f64::from(px[3]) * w;
                    pb += f64::from(px[2]) * gain * f64::from(px[3]) * w;
                    pa += f64::from(px[3]) * w;
                }
            }
            result[(oy * ow + ox) as usize] = if pa == 0.0 {
                [0.0; 4]
            } else {
                [pr / pa, pg / pa, pb / pa, pa]
            };
        }
    }
    result
}

fn overlap(u0: f64, u1: f64, index: u32) -> f64 {
    let edge = f64::from(index);
    (u1.min(edge + 1.0) - u0.max(edge)).max(0.0)
}

#[test]
fn fit_matches_independent_linear_area_reference_with_alpha_and_gradient() {
    let (w, h) = (37u32, 23u32);
    let mut src = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            let alpha = match (x + y) % 4 {
                0 => 0.0,
                1 => 1.0 / 65535.0,
                2 => 0.5,
                _ => 1.0,
            };
            let r = 0.1 + 0.8 * f64::from(x) / f64::from(w - 1);
            let g = 0.2 + 0.6 * f64::from(y) / f64::from(h - 1);
            #[allow(clippy::cast_possible_truncation)]
            src.set_pixel(x, y, [r as f32, g as f32, (1.0 - r) as f32, alpha]);
        }
    }
    src.normalize_fully_transparent();
    let gradient = LinearGradient {
        start: crate::GradientEnd { x: 3.5, y: 2.0 },
        end: crate::GradientEnd { x: 30.0, y: 18.0 },
        exposure_ev: 1.2,
    };
    let out = execute_composed(
        &src,
        &Composition {
            frame_extras: None,
            manual_masks: None,
            range_bindings: Vec::new(),
            monochrome: false,
            framing: Framing::NEUTRAL,
            crop: None,
            local_regions: vec![region(gradient)],

            repair_spots: Vec::new(),
            sampled_repairs: None,
            analysis: None,
            auto_masks: Vec::new(),
            composition: None,
            layer_tree: None,
            generative: None,
            film: None,
            effect_ops: None,
            lens: None,
            photo_blur: None,
            photo_blur_depth: None,
            person: None,
        },
        &RenderTarget::Fit {
            width: 16,
            height: 10,
        },
        ALL,
    )
    .unwrap();
    assert_eq!((out.width(), out.height()), (16, 10), "非整数比缩放");
    let window = PixelRegion {
        x: 0,
        y: 0,
        width: w,
        height: h,
    };
    let reference = reference_fit(&src, window, (16, 10), gradient);
    for y in 0..out.height() {
        for x in 0..out.width() {
            let got = out.pixel(x, y).unwrap();
            let want = reference[(y * out.width() + x) as usize];
            for channel in 0..4 {
                let tolerance = 3e-6 * want[channel].abs().max(1.0);
                assert!(
                    (f64::from(got[channel]) - want[channel]).abs() <= tolerance,
                    "({x},{y})[c{channel}] {} vs {}",
                    got[channel],
                    want[channel]
                );
            }
        }
    }
}

#[test]
fn full_bands_stitch_into_the_single_full_result() {
    // 裁剪 + 纹理：逐带结果必须与一次性 Full 同坐标逐字节相同
    let src = gray_cosine(300, 40, 4.0);
    let mut snapshot = detail_snapshot(&[("detail.texture", 0.5)]);
    snapshot.crop = Some(CropRect {
        x: 17,
        y: 3,
        width: 260,
        height: 35,
    });
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let full = execute_plan(&plan, &src, ALL).unwrap();
    assert_eq!((full.width(), full.height()), (260, 35));
    for (first, rows) in [(0u32, 7u32), (7, 11), (18, 17)] {
        let band = execute_full_band(&plan, &src, first, rows).unwrap();
        assert_eq!((band.width(), band.height()), (260, rows));
        for y in 0..rows {
            for x in 0..260 {
                assert_eq!(
                    band.pixel(x, y).unwrap(),
                    full.pixel(x, first + y).unwrap(),
                    "带 {first}+{rows} 在 ({x},{y}) 不一致"
                );
            }
        }
    }
    assert!(
        execute_full_band(&plan, &src, 30, 10).is_err(),
        "越界行带必须拒绝"
    );
}

#[test]
fn fit_row_band_peak_is_bounded_and_smaller_than_full_accumulation() {
    let mut peaks = Vec::new();
    for (w, h) in [(64u32, 48u32), (1600u32, 1000u32), (3840u32, 2160u32)] {
        let peak = fit_band_peak_bytes(w, h).unwrap();
        assert!(
            peak <= FIT_BAND_BUDGET_BYTES,
            "{w}x{h} 行带峰值 {peak} 超 4 MiB"
        );
        peaks.push((w, h, peak));
    }
    // 生产预览尺寸的整目标累加面是 51.2 MB，行带必须显著小于它
    let whole = 1600u64 * ACC_BYTES_PER_PIXEL * 1000;
    assert!(fit_band_peak_bytes(1600, 1000).unwrap() < whole);
    println!("fit band peaks (w, h, bytes): {peaks:?}");
}

fn detail_snapshot(pairs: &[(&str, f32)]) -> crate::ImagingSnapshot {
    use crate::{Domain, ImageVersions, ParamKey, ParamSet, ParamValue, SourceKind};
    let mut params = ParamSet::new();
    for (key, value) in pairs {
        let (domain_name, name) = key.split_once('.').expect("domain.name");
        let domain = match domain_name {
            "exposure" => Domain::Exposure,
            "color" => Domain::Color,
            "tone" => Domain::Tone,
            "detail" => Domain::Detail,
            other => panic!("unknown domain {other}"),
        };
        params
            .insert(
                &ParamKey::new(domain, name),
                ParamValue::F32(*value),
                SourceKind::Ordinary,
            )
            .unwrap();
    }
    crate::ImagingSnapshot {
        frame_extras: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        light_color: None,
        source: crate::SourceIdentity::new("a".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params,
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: crate::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
        synthetic_probe: None,
    }
}

fn gray_cosine(width: u32, height: u32, period: f64) -> WorkingImage {
    let mut image = WorkingImage::zeros(width, height).unwrap();
    for y in 0..height {
        for x in 0..width {
            let value = 0.35 + 0.08 * (std::f64::consts::TAU * f64::from(x) / period).cos();
            image.set_pixel(x, y, [value as f32, value as f32, value as f32, 1.0]);
        }
    }
    image
}

#[test]
fn detail_plan_reaches_pixels_and_region_matches_full_across_blocks() {
    let src = gray_cosine(300, 40, 4.0);
    let snapshot = detail_snapshot(&[("detail.texture", 0.5)]);
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    assert_eq!(
        plan.stages(),
        vec!["io.normalize", "working.texture"],
        "质感必须进计划步骤"
    );
    let full = execute_plan(&plan, &src, ALL).unwrap();
    let changed = (0..40)
        .flat_map(|y| (0..300).map(move |x| (x, y)))
        .filter(|(x, y)| full.pixel(*x, *y).unwrap() != src.pixel(*x, *y).unwrap())
        .count();
    assert!(changed > 1000, "质感没有落到像素上: {changed}");

    // 跨越 256 块界的取片必须与全尺寸同坐标逐位相同
    let region = PixelRegion {
        x: 240,
        y: 8,
        width: 60,
        height: 24,
    };
    let tile_plan = RenderPlan::compile(&snapshot, RenderTarget::Region(region)).unwrap();
    let tile = execute_plan(&tile_plan, &src, ALL).unwrap();
    for y in 0..region.height {
        for x in 0..region.width {
            assert_eq!(
                tile.pixel(x, y).unwrap(),
                full.pixel(region.x + x, region.y + y).unwrap(),
                "块界两侧 ({x},{y}) 不一致"
            );
        }
    }
}

/// 独立的纹理单项参考：直接截窗求 Y 的半径 2 均值后平均到 2×2 目标。
fn textured_half_reference(src: &WorkingImage, amount: f32) -> Vec<[f64; 4]> {
    let (w, h) = (src.width(), src.height());
    let mut processed = vec![[0f64; 4]; (w * h) as usize];
    for y in 0..i64::from(h) {
        for x in 0..i64::from(w) {
            let center = src.pixel(x as u32, y as u32).unwrap();
            let (mut value, mut weight) = (0f64, 0f64);
            for sy in (y - 2).max(0)..=(y + 2).min(i64::from(h) - 1) {
                for sx in (x - 2).max(0)..=(x + 2).min(i64::from(w) - 1) {
                    let px = src.pixel(sx as u32, sy as u32).unwrap();
                    let alpha = f64::from(px[3]);
                    value += f64::from(0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]) * alpha;
                    weight += alpha;
                }
            }
            let fine = if weight > 0.0 { value / weight } else { 0.0 };
            let center_y = f64::from(0.2126 * center[0] + 0.7152 * center[1] + 0.0722 * center[2]);
            let delta = 0.45 * f64::from(amount) * (center_y - fine);
            processed[(y as usize) * (w as usize) + x as usize] = [
                f64::from(center[0]) + delta,
                f64::from(center[1]) + delta,
                f64::from(center[2]) + delta,
                f64::from(center[3]),
            ];
        }
    }
    let (ow, oh) = (w / 2, h / 2);
    let mut out = Vec::with_capacity((ow * oh) as usize);
    for oy in 0..oh {
        for ox in 0..ow {
            let mut sum = [0f64; 4];
            for dy in 0..2 {
                for dx in 0..2 {
                    let index = ((2 * oy + dy) * w + 2 * ox + dx) as usize;
                    for channel in 0..4 {
                        sum[channel] += processed[index][channel] * 0.25;
                    }
                }
            }
            out.push(sum);
        }
    }
    out
}

#[test]
fn fit_applies_neighborhood_plan_against_independent_reference() {
    let src = gray_cosine(64, 48, 8.0);
    let snapshot = detail_snapshot(&[("detail.texture", 0.5)]);
    let target = RenderTarget::Fit {
        width: 32,
        height: 24,
    };
    let plan = RenderPlan::compile(&snapshot, target).unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    assert_eq!((out.width(), out.height()), (32, 24));
    let reference = textured_half_reference(&src, 0.5);
    for y in 0..24 {
        for x in 0..32 {
            let got = out.pixel(x, y).unwrap();
            let want = reference[(y * 32 + x) as usize];
            for channel in 0..4 {
                let tolerance = 3e-6 * want[channel].abs().max(1.0);
                assert!(
                    (f64::from(got[channel]) - want[channel]).abs() <= tolerance,
                    "({x},{y})[c{channel}] {} vs {}",
                    got[channel],
                    want[channel]
                );
            }
        }
    }
    // 默认质感 Fit 不得与带值结果相同
    let neutral = RenderPlan::compile(&detail_snapshot(&[]), target).unwrap();
    let neutral_out = execute_plan(&neutral, &src, ALL).unwrap();
    assert_ne!(
        neutral_out.as_slice(),
        out.as_slice(),
        "Fit 必须消费带值质感计划"
    );
}

// ---- C06 T04：曲线步骤 ----

use crate::color::{srgb_decode, srgb_encode};
use crate::document::{CURVE_TICKS, CurveChannel, CurvePoint, Curves, ToneCurve};

fn tone_curve(points: &[(u16, u16)]) -> ToneCurve {
    ToneCurve {
        interpolation: crate::CurveInterpolation::default(),
        points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
    }
}

fn rgb_curves(points: &[(u16, u16)]) -> Curves {
    let mut curves = Curves::default();
    curves.set(CurveChannel::Rgb, Some(tone_curve(points)));
    curves
}

/// 与夹具同一条三点曲线的独立参考：段内线性 + 端点偏移延伸。
fn expected_midtone_code(code: f32) -> f32 {
    if code <= 0.0 {
        return code;
    }
    if code >= 1.0 {
        return code;
    }
    let x = f64::from(code) * f64::from(CURVE_TICKS);
    let mid = f64::from(CURVE_TICKS) / 2.0;
    let y = if x <= mid {
        x / mid * 2600.0
    } else {
        2600.0 + (x - mid) / mid * (f64::from(CURVE_TICKS) - 2600.0)
    };
    #[allow(clippy::cast_possible_truncation)]
    {
        (y / f64::from(CURVE_TICKS)) as f32
    }
}

#[test]
fn curves_run_after_point_ops_and_before_local_gain() {
    // 点算子（白平衡）→ 曲线 → 局部增益：三步的顺序由结果本身钉住
    let src = asymmetric(3, 2);
    let mut snapshot = wb_snapshot(0.0, 0.4, -0.2);
    let gradient = grad(0.0, 0.0, 3.0, 0.0, 1.0);
    snapshot.local_regions = vec![region(gradient)];
    snapshot.curves = rgb_curves(&[(0, 0), (2048, 2600), (CURVE_TICKS, CURVE_TICKS)]);
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    let wb = crate::ordinary_white_balance_gains(0.4, -0.2);
    for y in 0..src.height() {
        for x in 0..src.width() {
            let before = px(&src, x, y);
            let after = px(&out, x, y);
            let gain = f64::from(expected_gain(&gradient, x, y));
            for channel in 0..3 {
                let coded = srgb_encode(before[channel] * wb[channel]);
                let expected = f64::from(srgb_decode(expected_midtone_code(coded))) * gain;
                assert!(
                    (f64::from(after[channel]) - expected).abs() <= 3e-6,
                    "({x},{y})[c{channel}] {} vs {expected}",
                    after[channel]
                );
            }
            assert_eq!(after[3], before[3], "曲线不得改写 alpha");
        }
    }
}

#[test]
fn full_bands_apply_the_same_curves_as_the_full_target() {
    let src = asymmetric(5, 4);
    let mut snapshot = wb_snapshot(0.0, 0.15, 0.1);
    snapshot.curves = rgb_curves(&[(0, 0), (1024, 700), (CURVE_TICKS, CURVE_TICKS)]);
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let full = execute_plan(&plan, &src, ALL).unwrap();
    for (first_row, rows) in [(0u32, 2u32), (2, 2)] {
        let band = execute_full_band(&plan, &src, first_row, rows).unwrap();
        assert_eq!((band.width(), band.height()), (5, rows));
        for y in 0..rows {
            for x in 0..5 {
                assert_eq!(
                    px(&band, x, y),
                    px(&full, x, first_row + y),
                    "分带 ({x},{y}) 必须与全幅逐位相同"
                );
            }
        }
    }
}

#[test]
fn fit_averages_after_the_curve_not_before_it() {
    // 均匀场缩放：曲线是逐源像素的，缩放只在曲线之后做面积平均
    let src = solid(4, 4, [0.25, 0.25, 0.25, 0.6]);
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.curves = rgb_curves(&[(0, 0), (2048, 2600), (CURVE_TICKS, CURVE_TICKS)]);
    let plan = RenderPlan::compile(
        &snapshot,
        RenderTarget::Fit {
            width: 2,
            height: 2,
        },
    )
    .unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    assert_eq!((out.width(), out.height()), (2, 2));
    let expected = srgb_decode(expected_midtone_code(srgb_encode(0.25)));
    for y in 0..2 {
        for x in 0..2 {
            let got = px(&out, x, y);
            for (channel, value) in got.iter().take(3).enumerate() {
                assert!(
                    (value - expected).abs() <= 3e-6,
                    "({x},{y})[c{channel}] {value} vs {expected}"
                );
            }
            assert!(
                (got[3] - 0.6).abs() <= 1e-6,
                "alpha 由平均给出，不被曲线碰过"
            );
        }
    }
}

// ---- C06 T05：颜色混合步骤 ----

use crate::document::{BandAdjust, ColorMix, HueBand};

fn blue_mix(hue_shift: i16, saturation: i16, lightness: i16) -> ColorMix {
    let mut mix = ColorMix::default();
    mix.set(
        HueBand::Blue,
        BandAdjust {
            hue_shift,
            saturation,
            lightness,
        },
    );
    mix
}

/// 测试里要拿算子做逐像素参考时，从同一份文档切片建出来。
fn ops_of(mix: &ColorMix) -> crate::ColorMixOps {
    crate::ColorMixOps::from_mix(mix).expect("非中性必然建出算子")
}

#[test]
fn color_mix_runs_after_curves_and_before_local_gain() {
    // 蓝天：投影落到蓝—青段；曲线抬中间调、混合加饱和并压暗、渐变按源坐标给增益
    let sky = [0.10f32, 0.25, 0.80, 0.65];
    let src = solid(2, 2, sky);
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    let gradient = grad(0.0, 0.0, 2.0, 0.0, 1.0);
    snapshot.local_regions = vec![region(gradient)];
    snapshot.curves = rgb_curves(&[(0, 0), (2048, 2600), (CURVE_TICKS, CURVE_TICKS)]);
    let mix = blue_mix(20, 40, -10);
    snapshot.color_mix = mix;
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let curves = crate::CurveOps::from_curves(&snapshot.curves).expect("非中性");
    let mix = ops_of(&mix);
    let out = execute_plan(&plan, &src, ALL).unwrap();

    for y in 0..2 {
        for x in 0..2 {
            let gain = f64::from(expected_gain(&gradient, x, y));
            let mut expected = [sky[0], sky[1], sky[2]];
            curves.apply(&mut expected);
            mix.apply(&mut expected);
            let after = px(&out, x, y);
            for channel in 0..3 {
                let want = f64::from(expected[channel]) * gain;
                assert!(
                    (f64::from(after[channel]) - want).abs() <= 3e-6,
                    "({x},{y})[c{channel}] {} vs {want}",
                    after[channel]
                );
            }
            assert_eq!(after[3], sky[3], "颜色混合不得改写 alpha");
        }
    }

    // 两种顺序不可交换：先把混合放在曲线之前，结果会明显不同
    let mut swapped = [sky[0], sky[1], sky[2]];
    mix.apply(&mut swapped);
    curves.apply(&mut swapped);
    let mut ordered = [sky[0], sky[1], sky[2]];
    curves.apply(&mut ordered);
    mix.apply(&mut ordered);
    assert!(
        (swapped[2] - ordered[2]).abs() > 1e-3,
        "顺序在蓝天空上必须可分：{} vs {}",
        swapped[2],
        ordered[2]
    );
}

#[test]
fn full_bands_apply_the_same_mix_as_the_full_target() {
    let src = asymmetric(5, 4);
    let mut snapshot = wb_snapshot(0.0, 0.15, 0.1);
    snapshot.curves = rgb_curves(&[(0, 0), (1024, 700), (CURVE_TICKS, CURVE_TICKS)]);
    snapshot.color_mix = blue_mix(-15, 25, 10);
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let full = execute_plan(&plan, &src, ALL).unwrap();
    for (first_row, rows) in [(0u32, 2u32), (2, 2)] {
        let band = execute_full_band(&plan, &src, first_row, rows).unwrap();
        assert_eq!((band.width(), band.height()), (5, rows));
        for y in 0..rows {
            for x in 0..5 {
                assert_eq!(
                    px(&band, x, y),
                    px(&full, x, first_row + y),
                    "分带 ({x},{y}) 必须与全幅逐位相同"
                );
            }
        }
    }
}

#[test]
fn neutral_steps_match_the_baseline_execution() {
    // 全零（含显式单位曲线）时执行侧必须走旁路，输出与裸计划逐位相同
    let src = asymmetric(4, 3);
    let snapshot = wb_snapshot(0.0, 0.2, -0.1);
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    // 曲线／混合全中性时计划不携带算子，执行侧走旁路
    assert!(plan.curves_ops().is_none() && plan.mix_ops().is_none());
    // 与"同一快照、不新增任何步骤"的基线逐位相同
    let baseline = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    assert_eq!(
        execute_plan(&plan, &src, ALL).unwrap().as_slice(),
        execute_plan(&baseline, &src, ALL).unwrap().as_slice(),
        "全零不得改动任何像素"
    );
    // 只把蓝色域置零、其它色域保持中性时，算子是 None，同样原样返回
    assert!(crate::ColorMixOps::from_mix(&ColorMix::default()).is_none());
}

#[test]
fn fit_averages_after_the_mix_not_before_it() {
    // 两个色相差很远的像素缩到 1×1：先混合后平均 ≠ 先平均后混合（后者会把色相拉成灰紫）
    let mut src = WorkingImage::zeros(2, 2).unwrap();
    src.set_pixel(0, 0, [0.10, 0.25, 0.80, 0.6]);
    src.set_pixel(1, 0, [0.90, 0.30, 0.10, 0.6]);
    src.set_pixel(0, 1, [0.10, 0.25, 0.80, 0.6]);
    src.set_pixel(1, 1, [0.90, 0.30, 0.10, 0.6]);
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.color_mix = blue_mix(0, 80, 0);
    let plan = RenderPlan::compile(
        &snapshot,
        RenderTarget::Fit {
            width: 1,
            height: 1,
        },
    )
    .unwrap();
    let mix = ops_of(&snapshot.color_mix);
    let out = execute_plan(&plan, &src, ALL).unwrap();
    assert_eq!((out.width(), out.height()), (1, 1));

    let mixed_pixel = |c: [f32; 3]| {
        let mut rgb = c;
        mix.apply(&mut rgb);
        rgb
    };
    let mixed_blue = mixed_pixel([0.10, 0.25, 0.80]);
    let mixed_red = mixed_pixel([0.90, 0.30, 0.10]);
    let got = px(&out, 0, 0);
    for channel in 0..3 {
        let want = f64::from(f32::midpoint(mixed_blue[channel], mixed_red[channel]));
        assert!(
            (f64::from(got[channel]) - want).abs() <= 3e-6,
            "[c{channel}] {} vs {want}",
            got[channel]
        );
    }
    assert!((got[3] - 0.6).abs() <= 1e-6, "alpha 由平均给出");

    // 反证：先平均再混合会得到另一个值
    let average = [0.5f32, 0.275, 0.45];
    let wrong = mixed_pixel(average);
    let gap: f32 = (0..3).map(|i| (wrong[i] - got[i]).abs()).sum();
    assert!(gap > 1e-3, "两种次序必须可分：{gap}");
}

// ---- C06 T06：构图取样 ----

use crate::geometry::fit_crop;

/// 整个 G 的整数框，作为裁框求解的候选。
fn full_grid(geometry: &crate::FrameGeometry) -> CropRect {
    let grid = geometry.grid();
    CropRect::full(grid.width, grid.height)
}

fn framed(framing: Framing, crop: Option<CropRect>) -> crate::ImagingSnapshot {
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.framing = framing;
    snapshot.crop = crop;
    snapshot
}

/// 每像素三通道都唯一的合成图：任何错位／插值都会在数值上暴露。
fn ramp(w: u32, h: u32) -> WorkingImage {
    let mut img = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            let v = f32::from(u16::try_from(y * w + x).unwrap());
            img.set_pixel(
                x,
                y,
                [v / 100.0, (v + 30.0) / 100.0, (v + 60.0) / 100.0, 1.0],
            );
        }
    }
    img
}

/// 源像素 → 输出单元的映射必须是**单位分解**：每个输出单元的面积权重和恰为 1，
/// 每个源像素的总权重也恰为 1。少记一个共享像素就会让累加出的 alpha 掉到 1 以下。
#[test]
fn scatter_map_is_a_partition_of_unity() {
    for (src, dst) in [
        (3000u32, 1910u32),
        (2000, 1273),
        (2592, 1697),
        (64, 64),
        (65, 64),
        (100, 3),
        (7, 5),
        (5568, 3712),
    ] {
        let map = ScatterMap::build(&spans(src, dst), 0);
        let len = f64::from(src) / f64::from(dst);
        let mut per_dest = vec![0f64; dst as usize];
        let mut per_source = vec![0f64; src as usize];
        for (sx, source_sum) in per_source.iter_mut().enumerate() {
            let targets = map.targets(sx);
            assert!(
                (1..=2).contains(&targets.len()),
                "{src}->{dst} 源像素 {sx} 被 {} 个区间覆盖",
                targets.len()
            );
            for (dest, weight) in targets {
                assert!(*weight > 0.0, "{src}->{dst} 源像素 {sx} 权重必须为正");
                per_dest[*dest] += weight;
                // 权重按输出区间宽度归一；乘回去就是这个源像素被分掉的面积
                *source_sum += weight * len;
            }
        }
        for (dest, sum) in per_dest.iter().enumerate() {
            assert!(
                (sum - 1.0).abs() <= 1e-9,
                "{src}->{dst} 输出单元 {dest} 权重和 {sum} ≠ 1"
            );
        }
        for (sx, sum) in per_source.iter().enumerate() {
            assert!(
                (sum - 1.0).abs() <= 1e-9,
                "{src}->{dst} 源像素 {sx} 被分掉的面积 {sum} ≠ 1"
            );
        }
    }
}

/// UI01 T08 回归：r85 的真实构图（中性构图角 + 裁框 3000×2000 + 清晰度）走
/// `scale_window_detail`。适窗帧必须**保持不透明**——旧实现逐像素只记最后一个
/// 输出区间，累加 alpha 随 `frac(u0)` 在 0.36–1.0 之间起伏，前端把半透明帧盖在
/// 深色画布上就成了整幅规则网格（周期 7 物理像素）。
#[test]
fn fit_with_detail_keeps_opaque_alpha_on_the_r85_geometry() {
    let (w, h) = (5568u32, 3712u32);
    let mut src = WorkingImage::zeros(w, h).unwrap();
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        ((seed >> 11) % 2000) as f64 / 1000.0 - 0.5
    };
    for y in 0..h {
        for x in 0..w {
            let base = 0.4 + 0.1 * f64::from(x) / f64::from(w) + 0.05 * f64::from(y) / f64::from(h);
            let v = base + 0.004 * next();
            src.set_pixel(x, y, [v as f32, v as f32, v as f32, 1.0]);
        }
    }
    let frame = PixelRegion {
        x: 600,
        y: 400,
        width: 3000,
        height: 2000,
    };
    let out = scale_window_detail(
        &src,
        frame,
        (1910, 1273),
        &LocalOps::default(),
        SampleStage::NONE,
        &SourceStages {
            ops: crate::neighborhood::NeighborhoodOps {
                clarity: 0.22,
                ..Default::default()
            },
            repair: None,
            sampled: None,
            cancel: None,

            skin: None,
            makeup: None,
            portrait: None,
            features: None,
        },
    )
    .unwrap();
    assert_eq!((out.width(), out.height()), (1910, 1273));
    let worst = out
        .as_slice()
        .chunks(SAMPLES_PER_PIXEL)
        .map(|px| (f64::from(px[3]) - 1.0).abs())
        .fold(0f64, f64::max);
    assert!(worst <= 1e-9, "适窗帧 alpha 偏离 1 达 {worst}");
}

/// 同一份输入、同一目标：带质感路径与不带质感路径的取样必须**逐像素一致**
/// （质感本身是恒等时）。两条路过去用两套权重口径，适窗画面会随清晰度开关跳变。
#[test]
fn fit_with_identity_detail_equals_plain_fit() {
    let src = asymmetric(600, 400);
    let window = PixelRegion {
        x: 37,
        y: 19,
        width: 520,
        height: 333,
    };
    let plain = scale_window(
        &src,
        window,
        (191, 127),
        &LocalOps::default(),
        SampleStage::NONE,
    )
    .unwrap();
    let detailed = scale_window_detail(
        &src,
        window,
        (191, 127),
        &LocalOps::default(),
        SampleStage::NONE,
        &SourceStages {
            ops: crate::neighborhood::NeighborhoodOps::default(),
            repair: None,
            sampled: None,
            cancel: None,

            skin: None,
            makeup: None,
            portrait: None,
            features: None,
        },
    )
    .unwrap();
    assert_eq!((plain.width(), plain.height()), (191, 127));
    for y in 0..127u32 {
        for x in 0..191u32 {
            let a = plain.pixel(x, y).unwrap();
            let b = detailed.pixel(x, y).unwrap();
            for channel in 0..SAMPLES_PER_PIXEL {
                assert!(
                    (f64::from(a[channel]) - f64::from(b[channel])).abs() <= 1e-6,
                    "({x},{y}) ch{channel}: 无质感 {a:?} vs 恒等质感 {b:?}"
                );
            }
        }
    }
}

/// 旋转路径（`fit_rotated`）的同一缺陷：适窗 + 构图角 + 质感时 alpha 必须保持不透明。
#[test]
fn rotated_fit_with_detail_keeps_opaque_alpha() {
    let (w, h) = (900u32, 600u32);
    let mut src = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            let v = 0.3 + 0.4 * f64::from(x) / f64::from(w);
            src.set_pixel(x, y, [v as f32, v as f32, v as f32, 1.0]);
        }
    }
    let geometry = FrameGeometry::new(
        Extent::new(w, h),
        Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        },
        Some(CropRect {
            x: 97,
            y: 53,
            width: 431,
            height: 289,
        }),
    )
    .unwrap();
    let out = fit_rotated(
        &src,
        &geometry,
        (191, 127),
        &LocalOps::default(),
        SampleStage::NONE,
        Some(&SourceStages {
            ops: crate::neighborhood::NeighborhoodOps {
                clarity: 0.4,
                ..Default::default()
            },
            repair: None,
            sampled: None,
            cancel: None,

            skin: None,
            makeup: None,
            portrait: None,
            features: None,
        }),
        ALL,
        None,
        None,
    )
    .unwrap();
    let worst = out
        .as_slice()
        .chunks(SAMPLES_PER_PIXEL)
        .map(|px| (f64::from(px[3]) - 1.0).abs())
        .fold(0f64, f64::max);
    assert!(worst <= 1e-9, "旋转适窗帧 alpha 偏离 1 达 {worst}");
}

#[test]
fn quarter_turn_reorders_pixels_without_resampling() {
    let src = ramp(3, 2);
    let plan = RenderPlan::compile(
        &framed(
            Framing {
                quarter_turns: 1,
                angle_tenths: 0,
            },
            None,
        ),
        RenderTarget::Full,
    )
    .unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    assert_eq!((out.width(), out.height()), (2, 3), "转 90° 后宽高互换");
    let geometry = plan.geometry(Extent::new(3, 2)).unwrap();
    for oy in 0..3 {
        for ox in 0..2 {
            let p = geometry.output_pixel_center_to_source(ox, oy);
            let (sx, sy) = (p.x.floor() as u32, p.y.floor() as u32);
            assert_eq!(
                px(&out, ox, oy),
                px(&src, sx, sy),
                "({ox},{oy}) 必须逐位取原像素"
            );
        }
    }
    // 确认不是恒等：左上角换到了源图的左下角
    assert_ne!(px(&out, 0, 0), px(&src, 0, 0));
    assert_eq!(px(&out, 0, 0), px(&src, 0, 1));
}

#[test]
fn rotated_region_and_full_agree_band_by_band() {
    let src = ramp(6, 5);
    let framing = Framing {
        quarter_turns: 1,
        angle_tenths: 125,
    };
    let viewer = crate::FrameGeometry::grid_of(Extent::new(6, 5), framing).unwrap();
    let crop = fit_crop(&viewer, full_grid(&viewer), None);
    let plan = RenderPlan::compile(&framed(framing, crop), RenderTarget::Full).unwrap();
    let full = execute_plan(&plan, &src, ALL).unwrap();
    let output = plan.output_extent(Extent::new(6, 5)).unwrap();
    assert_eq!((full.width(), full.height()), output.as_tuple());
    for (first_row, rows) in [(0u32, 2u32), (2, output.height - 2)] {
        let band = execute_full_band(&plan, &src, first_row, rows).unwrap();
        for y in 0..rows {
            for x in 0..output.width {
                assert_eq!(
                    px(&band, x, y),
                    px(&full, x, first_row + y),
                    "分带 ({x},{y}) 必须与全幅逐位相同"
                );
            }
        }
    }
    // Region 也走同一条取样器
    let region = execute_plan(
        &RenderPlan::compile(
            &framed(framing, crop),
            RenderTarget::Region(crate::PixelRegion {
                x: 0,
                y: 1,
                width: output.width,
                height: 2,
            }),
        )
        .unwrap(),
        &src,
        ALL,
    )
    .unwrap();
    for y in 0..2 {
        for x in 0..output.width {
            assert_eq!(px(&region, x, y), px(&full, x, y + 1));
        }
    }
}

#[test]
fn fine_rotation_keeps_the_centre_and_leaves_the_corners_transparent() {
    // 均匀场：转动不该改颜色；源四边形之外的角落必须是透明，不能有黑边或底噪
    let src = solid(8, 8, [0.4, 0.5, 0.6, 1.0]);
    let framing = Framing {
        quarter_turns: 0,
        angle_tenths: 300,
    };
    // 查看完整 G（裁框缺省）：G 的四个角落必然落在有效源四边形之外
    let plan = RenderPlan::compile(&framed(framing, None), RenderTarget::Full).unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    let centre = px(&out, out.width() / 2, out.height() / 2);
    for channel in 0..3 {
        assert!((centre[channel] - [0.4, 0.5, 0.6][channel]).abs() <= 1e-5);
    }
    assert!((centre[3] - 1.0).abs() <= 1e-6);
    // 裁框四角贴着源四边形：不算透明；但 G 的角落（未裁时）一定在域外
    let corner = px(&out, 0, 0);
    assert!(corner[3] <= 1e-6, "细转后在域外取样必须得到透明");
    assert_eq!(corner, [0.0, 0.0, 0.0, 0.0], "域外不得带出底色");
}

#[test]
fn gradient_still_follows_source_coordinates_after_rotation() {
    let src = ramp(4, 4);
    let mut snapshot = framed(
        Framing {
            quarter_turns: 3,
            angle_tenths: 0,
        },
        None,
    );
    let gradient = grad(0.0, 0.0, 4.0, 0.0, 1.0);
    snapshot.local_regions = vec![region(gradient)];
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    let geometry = plan.geometry(Extent::new(4, 4)).unwrap();
    for oy in 0..4 {
        for ox in 0..4 {
            let p = geometry.output_pixel_center_to_source(ox, oy);
            let (sx, sy) = (p.x.floor() as u32, p.y.floor() as u32);
            let before = px(&src, sx, sy);
            let gain = expected_gain(&gradient, sx, sy);
            let after = px(&out, ox, oy);
            for channel in 0..3 {
                assert!(
                    (after[channel] - before[channel] * gain).abs() <= 1e-6,
                    "({ox},{oy})[c{channel}] 渐变的权重必须仍按源坐标算"
                );
            }
            assert_eq!(after[3], before[3], "旋转与渐变都不改 alpha");
        }
    }
}

#[test]
fn fit_of_a_rotated_frame_does_not_darken_the_edges() {
    // 均匀场的面积平均必须还是同一个颜色：取样窗若把域外算进来，边缘会变暗／发黑
    let src = solid(8, 8, [0.30, 0.45, 0.70, 1.0]);
    let framing = Framing {
        quarter_turns: 1,
        angle_tenths: 80,
    };
    let viewer = crate::FrameGeometry::grid_of(Extent::new(8, 8), framing).unwrap();
    let crop = Some(fit_crop(&viewer, full_grid(&viewer), None).expect("内接框可解"));
    let plan = RenderPlan::compile(
        &framed(framing, crop),
        RenderTarget::Fit {
            width: 4,
            height: 3,
        },
    )
    .unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    // 只缩不放且保比例：方形裁框放进 4×3 的框里只能得到 3×3
    assert_eq!((out.width(), out.height()), (3, 3));
    for y in 0..3 {
        for x in 0..3 {
            let got = px(&out, x, y);
            for channel in 0..3 {
                assert!(
                    (got[channel] - [0.30, 0.45, 0.70][channel]).abs() <= 1e-4,
                    "({x},{y})[c{channel}] {} 被边缘拉低了",
                    got[channel]
                );
            }
            assert!((got[3] - 1.0).abs() <= 1e-4, "裁框内应全不透明");
        }
    }
}

#[test]
fn rotation_carries_transparency_instead_of_inventing_colour() {
    // 源里一半透明：旋转后那块区域仍是 alpha 0，且不带出颜色
    let mut src = WorkingImage::zeros(6, 6).unwrap();
    for y in 0..6 {
        for x in 0..6 {
            let alpha = if x < 3 { 0.0 } else { 1.0 };
            src.set_pixel(x, y, [0.8, 0.2, 0.1, alpha]);
        }
    }
    let framing = Framing {
        quarter_turns: 0,
        angle_tenths: -200,
    };
    let viewer = crate::FrameGeometry::grid_of(Extent::new(6, 6), framing).unwrap();
    let crop = Some(fit_crop(&viewer, full_grid(&viewer), None).unwrap());
    let plan = RenderPlan::compile(&framed(framing, crop), RenderTarget::Full).unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    let geometry = plan.geometry(Extent::new(6, 6)).unwrap();
    let mut saw_transparent = false;
    for oy in 0..out.height() {
        for ox in 0..out.width() {
            let p = geometry.output_pixel_center_to_source(ox, oy);
            if p.x < 2.0 || p.x > 4.0 {
                continue;
            }
            let got = px(&out, ox, oy);
            if p.x < 2.5 {
                assert!(got[3] <= 1e-6, "透明区不得被其它像素填出 alpha");
                saw_transparent = true;
            } else if p.x > 3.5 {
                assert!((got[3] - 1.0).abs() <= 1e-6, "不透明区 alpha 必须保持 1");
                assert!((got[0] - 0.8).abs() <= 1e-5, "不透明区仍是原来的红");
                assert!((got[1] - 0.2).abs() <= 1e-5);
            }
        }
    }
    assert!(saw_transparent, "透明区必须真的出现在结果里");
}

#[test]
fn rotated_output_still_respects_the_pixel_budget() {
    let src = ramp(4, 4);
    let framing = Framing {
        quarter_turns: 1,
        angle_tenths: 0,
    };
    let plan = RenderPlan::compile(&framed(framing, None), RenderTarget::Full).unwrap();
    assert!(matches!(
        execute_plan(&plan, &src, 4),
        Err(ExecError::OverBudget { .. })
    ));
}

const PROBE_GAIN: f32 = 0.25;

fn apply_probe(image: &WorkingImage) -> WorkingImage {
    let mut out = image.clone();
    for y in 0..out.height() {
        for x in 0..out.width() {
            let mut px = out.pixel(x, y).unwrap();
            px[0] *= 1.0 + PROBE_GAIN;
            px[2] *= 1.0 - 0.5 * PROBE_GAIN;
            out.set_pixel(x, y, px);
        }
    }
    out
}

fn all_pixels(image: &WorkingImage) -> Vec<[f32; 4]> {
    (0..image.height())
        .flat_map(|y| (0..image.width()).map(move |x| px(image, x, y)))
        .collect()
}

#[test]
fn synthetic_probe_travels_the_shared_seam_into_every_target() {
    let mut snapshot = detail_snapshot(&[("detail.clarity", 0.2)]);
    snapshot.curves = rgb_curves(&[(0, 0), (2048, 2600), (4096, 4096)]);
    snapshot.color_mix = blue_mix(-10, 20, 10);
    let mut without_mix = snapshot.clone();
    without_mix.color_mix = ColorMix::default();
    let input = asymmetric(8, 6);

    let plain = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let probed = RenderPlan::compile_with_probe(&snapshot, RenderTarget::Full, PROBE_GAIN).unwrap();
    assert_eq!(plain.imaging_id, probed.imaging_id);
    assert_eq!(plain.plan_id, probed.plan_id, "测试步骤不改身份");
    let stages = probed.stages();
    let curves_at = stages.iter().position(|s| *s == "working.curves").unwrap();
    let probe_at = stages
        .iter()
        .position(|s| *s == "test.synthetic_probe")
        .unwrap();
    let mix_at = stages
        .iter()
        .position(|s| *s == "working.color_mix")
        .unwrap();
    assert!(
        curves_at < probe_at && probe_at < mix_at,
        "生成步骤必须夹在曲线与混色之间"
    );

    // 独立期望：只跑到曲线 → 探针 → 混色；不调用 BR01 的阶段分派。
    let mix = crate::ColorMixOps::from_mix(&snapshot.color_mix).unwrap();
    let expected_for = |target: RenderTarget, input: &WorkingImage| {
        let base = RenderPlan::compile(&without_mix, target).unwrap();
        let rendered = execute_plan(&base, input, u64::MAX).unwrap();
        let probed = apply_probe(&rendered);
        let mut out = probed;
        for y in 0..out.height() {
            for x in 0..out.width() {
                let mut px = out.pixel(x, y).unwrap();
                let mut rgb = [px[0], px[1], px[2]];
                mix.apply(&mut rgb);
                px[..3].copy_from_slice(&rgb);
                out.set_pixel(x, y, px);
            }
        }
        out
    };

    // Full 源块路径。
    let expected_full = expected_for(RenderTarget::Full, &input);
    let got_full = execute_plan(&probed, &input, u64::MAX).unwrap();
    assert_eq!(
        all_pixels(&got_full),
        all_pixels(&expected_full),
        "Full 源块路径"
    );

    // 缩小 Fit、非零偏移 Region 与多行 Full 拼接都走同一份编译配置。
    // 均匀图让「逐源样本施加色彩步骤」与「平均后再施加」同值，便于独立算期望。
    let flat = solid(8, 6, [0.4, 0.5, 0.6, 1.0]);
    let fit_target = RenderTarget::Fit {
        width: 4,
        height: 3,
    };
    let fit = RenderPlan::compile_with_probe(&snapshot, fit_target, PROBE_GAIN).unwrap();
    assert_eq!(
        all_pixels(&execute_plan(&fit, &flat, u64::MAX).unwrap()),
        all_pixels(&expected_for(fit_target, &flat)),
        "缩小 Fit"
    );

    let region = RenderTarget::Region(PixelRegion {
        x: 2,
        y: 1,
        width: 3,
        height: 2,
    });
    let probed_region = RenderPlan::compile_with_probe(&snapshot, region, PROBE_GAIN).unwrap();
    assert_eq!(
        all_pixels(&execute_plan(&probed_region, &input, u64::MAX).unwrap()),
        all_pixels(&expected_for(region, &input)),
        "非零偏移 Region"
    );

    let mut bands = Vec::new();
    for (first, rows) in [(0, 2), (2, 4)] {
        bands.extend_from_slice(&all_pixels(
            &execute_full_band(&probed, &input, first, rows).unwrap(),
        ));
    }
    assert_eq!(bands, all_pixels(&got_full), "两带 Full 与整幅一致");

    // 错序（先探针再曲线／混色）必须可见，说明步骤不是可交换的装饰。
    let curves = crate::CurveOps::from_curves(&snapshot.curves).unwrap();
    let mut wrong = px(&input, 0, 0);
    let mut rgb = [wrong[0], wrong[1], wrong[2]];
    rgb[0] *= 1.0 + PROBE_GAIN;
    rgb[2] *= 1.0 - 0.5 * PROBE_GAIN;
    curves.apply(&mut rgb);
    mix.apply(&mut rgb);
    wrong[..3].copy_from_slice(&rgb);
    assert_ne!(px(&got_full, 0, 0), wrong, "错序不能通过");
}

#[test]
fn synthetic_probe_survives_the_neutral_fast_path() {
    let snapshot = detail_snapshot(&[]);
    let input = solid(4, 3, [0.4, 0.5, 0.6, 1.0]);
    let probed = RenderPlan::compile_with_probe(&snapshot, RenderTarget::Full, PROBE_GAIN).unwrap();
    let out = execute_plan(&probed, &input, u64::MAX).unwrap();
    let want = apply_probe(&input);
    assert_eq!(px(&out, 1, 1), px(&want, 1, 1));
}

#[test]
fn lens_grid_coord_maps_o_through_letterbox_rect() {
    // 竖图铺边：rect 只占整格的一段。O 格边缘必须落在带内边界，而不是整格边缘。
    let lens = crate::lens_blur::LensOps {
        raster: std::sync::Arc::from(vec![0u8; 20 * 18 * 3].into_boxed_slice()),
        rect: crate::analysis::CoverageRect {
            x0: 10,
            y0: 2,
            x1: 30,
            y1: 20,
        },
        source_width: 32,
        source_height: 24,
        focus_x: 0.5,
        focus_y: 0.5,
        focus_depth: 0.5,
        strength_percent: crate::lens_blur::DEFAULT_LENS_STRENGTH,
        interpretation: crate::lens_blur::LENS_OPERATOR_VERSION,
        content_identity: "test".into(),
    };
    let (gx0, gy0) = lens_grid_coord(&lens, 0, 0, 20, 18);
    assert!((gx0 - 10.5).abs() < 1e-4, "左缘应贴带左界: {gx0}");
    assert!((gy0 - 2.5).abs() < 1e-4, "上缘应贴带上界: {gy0}");
    let (gx1, gy1) = lens_grid_coord(&lens, 19, 17, 20, 18);
    assert!((gx1 - 29.5).abs() < 1e-4, "右缘应贴带右界: {gx1}");
    assert!((gy1 - 19.5).abs() < 1e-4, "下缘应贴带下界: {gy1}");
}

#[test]
fn v303_scaled_target_samples_a_sub_region_into_physical_pixels() {
    // V3-03/2.1：中间倍率——把成片的一块区域取样到任意物理尺寸，
    // 缩小（>region）与放大（<region）都复用同一 area-sampling 算子。
    let src = asymmetric(8, 8);
    let region = PixelRegion {
        x: 2,
        y: 2,
        width: 4,
        height: 4,
    };
    // 1:1 的 Region 作为参照：4×4 的源块被照搬
    let one_to_one = execute(&src, &RenderTarget::Region(region), ALL).unwrap();
    // Scaled 取样同一区域、输出仍是 4×4：应与 1:1 逐字节一致（无钻位）
    let same = execute(
        &src,
        &RenderTarget::Scaled {
            region,
            width: 4,
            height: 4,
        },
        ALL,
    )
    .unwrap();
    assert_eq!((same.width(), same.height()), (4, 4));
    assert_eq!(same.as_slice(), one_to_one.as_slice());

    // 放大到 8×8：每源像素覆盖 2×2 输出，值不变（阶梯保持，细节来自该成片区域）
    let up = execute(
        &src,
        &RenderTarget::Scaled {
            region,
            width: 8,
            height: 8,
        },
        ALL,
    )
    .unwrap();
    assert_eq!((up.width(), up.height()), (8, 8));
    let p = |img: &WorkingImage, x, y| img.pixel(x, y).unwrap_or([0.0; 4]);
    for y in 0..4 {
        for x in 0..4 {
            let expected = p(&one_to_one, x, y);
            for dy in 0..2 {
                for dx in 0..2 {
                    let got = p(&up, x * 2 + dx, y * 2 + dy);
                    for (c, (g, e)) in got.iter().zip(expected.iter()).enumerate() {
                        assert!(
                            (g - e).abs() <= 1e-4,
                            "放大块 ({x},{y})+({dx},{dy}) 通道 {c}: {g} vs {e}"
                        );
                    }
                }
            }
        }
    }

    // 缩小到 2×2：每输出像素覆盖 2×2 源块，值等于该块的面积平均
    let down = execute(
        &src,
        &RenderTarget::Scaled {
            region,
            width: 2,
            height: 2,
        },
        ALL,
    )
    .unwrap();
    assert_eq!((down.width(), down.height()), (2, 2));
    let avg2 = |ox: u32, oy: u32, c: usize| -> f32 {
        let mut s = 0.0;
        for dy in 0..2 {
            for dx in 0..2 {
                s += p(&one_to_one, ox * 2 + dx, oy * 2 + dy)[c];
            }
        }
        s / 4.0
    };
    for oy in 0..2 {
        for ox in 0..2 {
            let got = p(&down, ox, oy);
            for (c, g) in got.iter().enumerate() {
                let avg = avg2(ox, oy, c);
                assert!(
                    (g - avg).abs() <= 1e-3,
                    "缩小块 ({ox},{oy}) 通道 {c}: {g} vs {avg}"
                );
            }
        }
    }
}

#[test]
fn v303_scaled_target_rejects_out_of_bounds_and_zero_size() {
    let src = asymmetric(8, 8);
    let outside = PixelRegion {
        x: 6,
        y: 6,
        width: 4,
        height: 4,
    };
    assert!(
        execute(
            &src,
            &RenderTarget::Scaled {
                region: outside,
                width: 4,
                height: 4,
            },
            ALL
        )
        .is_err()
    );
    let zero_out = PixelRegion {
        x: 0,
        y: 0,
        width: 4,
        height: 4,
    };
    assert!(
        execute(
            &src,
            &RenderTarget::Scaled {
                region: zero_out,
                width: 0,
                height: 4,
            },
            ALL
        )
        .is_err()
    );
}

#[test]
fn v303_scaled_target_translates_cropped_region_to_source() {
    // 裁后 O 网格上的 Scaled 取样：区域先按裁后坐标校验、平移回源，再缩放。
    let src = asymmetric(8, 6);
    let crop = CropRect {
        x: 3,
        y: 2,
        width: 5,
        height: 4,
    };
    let composition = Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: Framing::NEUTRAL,
        crop: Some(crop),
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    let full = execute_composed(&src, &composition, &RenderTarget::Full, ALL).unwrap();
    let region = PixelRegion {
        x: 1,
        y: 1,
        width: 4,
        height: 2,
    };
    // 参照：整幅成片 → 在成片上缩放同一区域到 8×4
    let expected = execute(
        &full,
        &RenderTarget::Scaled {
            region,
            width: 8,
            height: 4,
        },
        ALL,
    )
    .unwrap();
    // 实际：直接从源 + 裁剪构图，用 O 网格区域取样到同样尺寸
    let got = execute_composed(
        &src,
        &composition,
        &RenderTarget::Scaled {
            region,
            width: 8,
            height: 4,
        },
        ALL,
    )
    .unwrap();
    assert_eq!((got.width(), got.height()), (8, 4));
    assert_eq!(
        got.as_slice(),
        expected.as_slice(),
        "带裁剪的 Scaled 取样必须与先裁后缩放逐字节一致"
    );
}

// ---- V3-07：透视/缩放/空白的分带取样一致性 ----

#[test]
fn v37_framing_extras_bands_match_full_and_blank_is_transparent() {
    use crate::frame_extras::{BlankPolicy, FrameExtras};

    let (w, h) = (120u32, 80u32);
    // 四角方向可辨：每个像素编码唯一位置，任何反投错位都会暴露。
    let mut src = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            src.set_pixel(
                x,
                y,
                [
                    x as f32 / w as f32,
                    y as f32 / h as f32,
                    ((x + y) % 17) as f32 / 17.0,
                    1.0,
                ],
            );
        }
    }

    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.framing = Framing::NEUTRAL;
    // 缩小到 0.6，使有效四边形收缩、G 四角成为空白；保留空白纳入成片。
    snapshot.frame_extras = Some(FrameExtras {
        zoom_milli: 600,
        perspective_p_milli: 150,
        blank: BlankPolicy::KeepBlank,
        ..FrameExtras::default()
    });
    snapshot.crop = Some(CropRect {
        x: 0,
        y: 0,
        width: w,
        height: h,
    });

    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let full = execute_plan(&plan, &src, ALL).unwrap();
    assert_eq!((full.width(), full.height()), (w, h));

    // 分带与整幅逐字节一致（审阅 R2：透视域外空白跨极点时足迹仍保守）。
    for (first, rows) in [(0u32, 13u32), (13, 27), (40, 40)] {
        let band = execute_full_band(&plan, &src, first, rows).unwrap();
        assert_eq!((band.width(), band.height()), (w, rows));
        for yy in 0..rows {
            for x in 0..w {
                assert_eq!(
                    band.pixel(x, yy).unwrap(),
                    full.pixel(x, first + yy).unwrap(),
                    "带 {first}+{rows} 在 ({x},{yy}) 不一致"
                );
            }
        }
    }

    // 成片四角落在有效画面外：alpha 必须为 0（PNG 透明 / JPEG 白底的来源）。
    let corner = full.pixel(0, 0).unwrap();
    assert!(corner[3] < 1e-6, "空白角落应透明，实际 {corner:?}");
    // 中心仍在有效画面内：不透明。
    let center = full.pixel(w / 2, h / 2).unwrap();
    assert!(center[3] > 0.99, "有效区中心应不透明，实际 {center:?}");
}

#[test]
fn v37_horizontal_flip_mirrors_content() {
    use crate::frame_extras::{BlankPolicy, FrameExtras};

    let (w, h) = (40u32, 20u32);
    // 左半红、右半蓝：水平翻转应左右对调。
    let mut src = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            if x < w / 2 {
                src.set_pixel(x, y, [1.0, 0.0, 0.0, 1.0]);
            } else {
                src.set_pixel(x, y, [0.0, 0.0, 1.0, 1.0]);
            }
        }
    }
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.framing = Framing::NEUTRAL;
    snapshot.crop = Some(CropRect::full(w, h));
    snapshot.frame_extras = Some(FrameExtras {
        flip_h: true,
        blank: BlankPolicy::KeepBlank,
        ..FrameExtras::default()
    });
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let out = execute_plan(&plan, &src, ALL).unwrap();
    // 翻转后左侧应是蓝、右侧应是红。
    let left = out.pixel(4, 10).unwrap();
    let right = out.pixel(w - 5, 10).unwrap();
    assert!(left[2] > 0.9 && left[0] < 0.1, "左侧应翻成蓝: {left:?}");
    assert!(right[0] > 0.9 && right[2] < 0.1, "右侧应翻成红: {right:?}");
}

#[test]
fn v312_single_sampled_repair_bypasses_zero_copy_fast_path() {
    use crate::{
        CoverageRefine, GradientEnd, RepairEntry, RepairKind, RepairShape,
        SAMPLED_REPAIR_OPERATOR_VERSION, SAMPLED_REPAIR_SEGMENT_VERSION, SampledRepair,
        SampledRepairSegment, SourceMode,
    };
    // 左半亮、右半暗；在左侧放一处仿制，来源取右侧。若落进零拷贝快路，
    // 目标像素会原样保留 0.9；正确执行则应接近来源 0.2。
    let (w, h) = (40u32, 40u32);
    let mut src = crate::WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            let v = if x < 20 { 0.9 } else { 0.2 };
            src.set_pixel(x, y, [v, v, v, 1.0]);
        }
    }
    let repair = SampledRepair {
        id: 1,
        kind: RepairKind::Clone,
        enabled: true,
        strength: 1.0,
        algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
        target: RepairShape::Circle {
            center: GradientEnd { x: 10.5, y: 20.5 },
            radius: 5.0,
            feather: 0.0,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: None,
        protection_cover: None,
        donor_cover: None,
        target_anchor: GradientEnd { x: 10.5, y: 20.5 },
        source_anchor: GradientEnd { x: 30.5, y: 20.5 },
        source_mode: SourceMode::Manual,
        range_refs: Vec::new(),
    };
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.sampled_repairs = Some(SampledRepairSegment {
        version: SAMPLED_REPAIR_SEGMENT_VERSION,
        items: vec![RepairEntry::Sampled(repair)],
    });
    // 计划必须含修复步骤。
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    assert!(
        plan.snapshot
            .steps()
            .iter()
            .any(|s| matches!(s, crate::PlanStep::SampledRepairs)),
        "单一生效修复必须生成修复步骤"
    );
    // 工作内存预算必须包含源阶段额度（非空）。
    assert!(
        crate::warp_source_stage_bytes(&plan).unwrap() > 0,
        "修复必须启用源块工作内存预算"
    );
    let out = execute_plan(&plan, &src, ALL).unwrap();
    let center = out.pixel(10, 20).unwrap();
    assert!(
        (center[0] - 0.2).abs() < 1e-5,
        "目标应被来源替换（快路未跳过修复），实得 {center:?}"
    );
    // 足迹外逐点不变
    let outside = out.pixel(17, 20).unwrap();
    assert!((outside[0] - 0.9).abs() < 1e-6, "足迹外不得改动");
}

#[test]
fn v321_motion_blur_executes_through_shared_plan_and_changes_pixels() {
    use crate::photo_blur::{MotionBlurItem, PhotoBlurSegment};

    // 一张中间有亮点的图，水平方向拖影应把亮点沿 X 拉开。
    let (w, h) = (48u32, 24u32);
    let mut src = solid(w, h, [0.02, 0.02, 0.02, 1.0]);
    let cx = w / 2;
    let cy = h / 2;
    src.set_pixel(cx, cy, [1.0, 1.0, 1.0, 1.0]);
    let before = src.as_slice().to_vec();

    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.mode = crate::MotionMode::Directional;
    motion.angle_degrees = 0.0;
    motion.length = 600; // 短边的 60%
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.photo_blur = Some(PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: None,
        motion: Some(motion),
    });

    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    assert!(plan.recipe().steps().contains(&PlanStep::MotionBlur));
    let out = execute_plan(&plan, &src, ALL).unwrap();

    // 亮点被摊薄：中心变暗；水平邻域被点亮；竖直邻域基本不变。
    let center = (cy as usize * w as usize + cx as usize) * 4;
    let right = (cy as usize * w as usize + (cx + 4) as usize) * 4;
    let above = ((cy - 4) as usize * w as usize + cx as usize) * 4;
    assert!(out.as_slice()[center] < before[center], "亮点中心应被摊薄");
    assert!(out.as_slice()[right] > 0.02, "水平方向应出现拖影");
    assert!(
        out.as_slice()[right] > out.as_slice()[above] * 3.0,
        "水平拖影应明显强于竖直: right={} above={}",
        out.as_slice()[right],
        out.as_slice()[above]
    );
    // alpha 保持。
    assert_eq!(out.as_slice()[center + 3], 1.0);
}

#[test]
fn v321_no_depth_needed_for_manual_dof_and_motion_route() {
    use crate::photo_blur::{DepthOfFieldItem, MotionBlurItem, PhotoBlurSegment};

    let mut dof = DepthOfFieldItem::manual_initial();
    dof.enabled = true;
    dof.foreground_strength = 0;
    dof.background_strength = 80;
    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.length = 300;
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.photo_blur = Some(PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: Some(dof),
        motion: Some(motion),
    });
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    assert!(plan.recipe().steps().contains(&PlanStep::DepthOfField));
    assert!(plan.recipe().steps().contains(&PlanStep::MotionBlur));
    assert!(!plan.recipe().photo_blur().unwrap().needs_depth());
    // 手工景深 + 动态模糊无需深度对象即可执行。
    let src = asymmetric(32, 24);
    let out = execute_plan(&plan, &src, ALL).unwrap();
    assert_eq!((out.width(), out.height()), (32, 24));
}

#[test]
fn v321_shared_frame_matches_preview_for_export_same_source() {
    // 预览（execute_plan Full）与导出共享帧（produce_photo_blur_shared_frame）
    // 必须逐字节一致：同一配方、同一生产者、同一顺序。
    use crate::photo_blur::{MotionBlurItem, PhotoBlurSegment};

    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.angle_degrees = 30.0;
    motion.length = 400;
    motion.falloff = 300;
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.photo_blur = Some(PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: None,
        motion: Some(motion),
    });
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    assert!(plan.has_photo_blur());
    let src = asymmetric(40, 30);

    let preview = execute_plan(&plan, &src, ALL).unwrap();
    let shared = produce_photo_blur_shared_frame(&plan, &src, None, None).unwrap();
    assert_eq!(shared.width(), preview.width());
    assert_eq!(shared.height(), preview.height());
    assert_eq!(
        shared.as_slice(),
        preview.as_slice(),
        "导出共享帧须与预览逐字节一致"
    );

    // 逐带裁行也来自同一帧，拼接后与整帧一致。
    let band = band_from_lens_frame(&shared, 5, 7).unwrap();
    assert_eq!((band.width(), band.height()), (40, 7));
    for y in 0..7 {
        for x in 0..40 {
            let a = band.pixel(x, y).unwrap();
            let b = preview.pixel(x, y + 5).unwrap();
            assert_eq!(a, b);
        }
    }
}

#[test]
fn v321_auto_dof_uses_attached_depth_field() {
    use crate::photo_blur::{DepthObjectRefV2, DepthOfFieldItem, PhotoBlurSegment};
    use std::sync::Arc;

    // 自动景深段：引用一个 v2 深度对象；焦点 0.5，远侧清晰窄、背景强。
    let mut dof = DepthOfFieldItem::manual_initial();
    dof.enabled = true;
    dof.source = crate::DepthSource::Auto;
    dof.focus_depth = 0.5;
    dof.far_width = 0.05;
    dof.near_width = 0.05;
    dof.transition = 0.0;
    dof.foreground_strength = 0;
    dof.background_strength = 90;
    dof.depth_ref = Some(DepthObjectRefV2 {
        object_id: "depth-v2-test".into(),
        version: crate::DEPTH_OBJECT_VERSION_V2,
        interpretation: crate::DEPTH_INTERPRETATION_V2,
        model_signature: "m".into(),
        source_hex: "a".into(),
        develop_key: "b".into(),
        source_width: 8,
        source_height: 8,
        rect: crate::CoverageRect {
            x0: 0,
            y0: 0,
            x1: 8,
            y1: 8,
        },
        content_hex: "c".into(),
    });
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.photo_blur = Some(PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: Some(dof),
        motion: None,
    });
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    assert!(plan.recipe().photo_blur().unwrap().needs_depth());

    // 无深度附件时执行应 fail closed（不静默按无效果渲染）。
    let src = asymmetric(32, 24);
    assert!(
        execute_plan(&plan, &src, ALL).is_err(),
        "自动景深缺深度对象须受阻"
    );

    // 装上深度栅格（上半近景 0.9、下半远景 0.1）后可执行。
    let (w, h) = (8u32, 8u32);
    let mut raster = Vec::new();
    for y in 0..h {
        for _x in 0..w {
            let d = if y < 4 { 0.9 } else { 0.1 };
            let code = crate::encode_depth_v2(true, d);
            raster.extend_from_slice(&code.to_le_bytes());
            raster.push(128);
        }
    }
    let depth_ops = crate::LensOps {
        raster: Arc::from(raster),
        rect: crate::CoverageRect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        },
        source_width: w,
        source_height: h,
        focus_x: 0.5,
        focus_y: 0.5,
        focus_depth: 0.5,
        strength_percent: 100,
        interpretation: crate::DEPTH_INTERPRETATION_V2,
        content_identity: "c".into(),
    };
    let plan = plan.with_photo_blur_depth(Some(depth_ops));
    assert_eq!(
        plan.plan_id,
        RenderPlan::compile(&snapshot, RenderTarget::Full)
            .unwrap()
            .plan_id,
        "装深度不改计划身份"
    );
    let out = execute_plan(&plan, &src, ALL).unwrap();
    assert_eq!((out.width(), out.height()), (32, 24));
}

#[test]
fn v415_preview_work_box_follows_viewport_and_budget_items() {
    use crate::exec::photo_blur_work_bytes;
    let full = (4000u32, 3000u32);
    assert_eq!(
        photo_blur_preview_work_box(
            full,
            &RenderTarget::Fit {
                width: 800,
                height: 800
            }
        ),
        Some((800, 600)),
        "适窗按视口等比缩小整幅"
    );
    assert_eq!(
        photo_blur_preview_work_box(
            full,
            &RenderTarget::Fit {
                width: 8000,
                height: 8000
            }
        ),
        None,
        "视口不小于完整成片时无需工作格"
    );
    assert_eq!(
        photo_blur_preview_work_box(
            full,
            &RenderTarget::Region(PixelRegion {
                x: 0,
                y: 0,
                width: 800,
                height: 600
            })
        ),
        None,
        "100% 区域保留完整像素密度"
    );
    assert_eq!(
        photo_blur_preview_work_box(
            full,
            &RenderTarget::Scaled {
                region: PixelRegion {
                    x: 0,
                    y: 0,
                    width: 4000,
                    height: 3000
                },
                width: 800,
                height: 600,
            }
        ),
        Some((800, 600)),
        "自定倍率按输出/区域比例缩放"
    );
    assert_eq!(
        photo_blur_preview_work_box(
            full,
            &RenderTarget::Scaled {
                region: PixelRegion {
                    x: 0,
                    y: 0,
                    width: 1000,
                    height: 750
                },
                width: 1200,
                height: 900,
            }
        ),
        None,
        "放大观察不再缩工作格"
    );
    let both = photo_blur_work_bytes(800, 600, true, true).unwrap();
    let dof_only = photo_blur_work_bytes(800, 600, true, false).unwrap();
    let motion_only = photo_blur_work_bytes(800, 600, false, true).unwrap();
    assert!(both > dof_only && dof_only > motion_only);
}

#[test]
fn v415_work_grid_matches_full_producer_on_fit_preview() {
    use crate::photo_blur::{DepthOfFieldItem, MotionBlurItem, PhotoBlurSegment};

    let mut dof = DepthOfFieldItem::manual_initial();
    dof.enabled = true;
    dof.foreground_strength = 40;
    dof.background_strength = 85;
    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.angle_degrees = 20.0;
    motion.length = 500;
    motion.falloff = 250;
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.photo_blur = Some(PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: Some(dof),
        motion: Some(motion),
    });
    snapshot.crop = Some(CropRect {
        x: 4,
        y: 2,
        width: 88,
        height: 60,
    });
    let target = RenderTarget::Fit {
        width: 44,
        height: 30,
    };
    let full_plan = RenderPlan::compile(&snapshot, target).unwrap();
    let grid_plan = full_plan.clone().with_photo_blur_work_box(Some((44, 30)));
    assert_eq!(full_plan.plan_id, grid_plan.plan_id, "工作格不改计划身份");

    let mut src = asymmetric(96, 64);
    // 加入高反差亮点与竖条，避免平滑渐变被对称模糊相互抵消。
    for y in 12..52 {
        src.set_pixel(40, y, [1.0, 0.95, 0.9, 1.0]);
        src.set_pixel(58, y, [0.05, 0.05, 0.05, 1.0]);
    }
    src.set_pixel(40, 32, [1.0, 1.0, 1.0, 1.0]);
    let full = execute_plan(&full_plan, &src, ALL).unwrap();
    let grid = execute_plan(&grid_plan, &src, ALL).unwrap();
    assert_eq!((grid.width(), grid.height()), (44, 30));
    assert_eq!((full.width(), full.height()), (44, 30));
    let (mut sum, mut max, mut changed) = (0.0f32, 0.0f32, 0usize);
    let full_px = full.as_slice().as_chunks::<4>().0;
    let grid_px = grid.as_slice().as_chunks::<4>().0;
    for (a, b) in full_px.iter().zip(grid_px.iter()) {
        assert!(b.iter().all(|v| v.is_finite()), "工作格输出不得含非有限值");
        let diff = (a[0] - b[0])
            .abs()
            .max((a[1] - b[1]).abs())
            .max((a[2] - b[2]).abs());
        sum += diff;
        max = max.max(diff);
        if diff > 0.002 {
            changed += 1;
        }
        assert_eq!(a[3], b[3], "透明通道语义一致");
    }
    let mean = sum / (full.width() * full.height()) as f32;
    assert!(mean < 0.05, "工作格与完整生产者的平均差应受控: {mean}");
    assert!(max > 1e-4, "工作格并非空转直通: max={max}");
    assert!(changed > 0, "裁剪后的缩放工作格应有实际重采样差异");

    // 同一画面的未模糊版本必须与工作格输出明显不同，证明拖影/景深确实生效。
    let mut plain = snapshot;
    plain.photo_blur = None;
    let plain = execute_plan(&RenderPlan::compile(&plain, target).unwrap(), &src, ALL).unwrap();
    let plain_px = plain.as_slice().as_chunks::<4>().0;
    let effect: f32 = plain_px
        .iter()
        .zip(grid_px.iter())
        .map(|(a, b)| (a[0] - b[0]).abs())
        .sum::<f32>()
        / (plain.width() * plain.height()) as f32;
    assert!(effect > 0.002, "工作格上应生效模糊: {effect}");
}

#[test]
fn v415_work_box_never_changes_full_export_frame() {
    use crate::photo_blur::{MotionBlurItem, PhotoBlurSegment};

    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.length = 400;
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.photo_blur = Some(PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: None,
        motion: Some(motion),
    });
    let plain = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let boxed = plain.clone().with_photo_blur_work_box(Some((16, 12)));
    let src = asymmetric(48, 32);
    let expected = execute_plan(&plain, &src, ALL).unwrap();
    let got = execute_plan(&boxed, &src, ALL).unwrap();
    assert_eq!(
        got.as_slice(),
        expected.as_slice(),
        "Full 目标忽略交互工作格"
    );
    let shared = produce_photo_blur_shared_frame(&boxed, &src, None, None).unwrap();
    assert_eq!(
        shared.as_slice(),
        expected.as_slice(),
        "导出共享帧不受工作格影响"
    );
}

#[test]
fn v415_work_grid_scaled_protection_and_large_crop() {
    use crate::photo_blur::{MotionBlurItem, PhotoBlurSegment};

    // A. 大裁切 + 自定倍率缩放目标：完整网格与等比工作格在各自取样后差异受控。
    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.length = 800;
    motion.falloff = 300;
    let mut snapshot = wb_snapshot(0.0, 0.0, 0.0);
    snapshot.photo_blur = Some(PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: None,
        motion: Some(motion),
    });
    snapshot.crop = Some(CropRect {
        x: 150,
        y: 120,
        width: 400,
        height: 300,
    });
    let target = RenderTarget::Scaled {
        region: PixelRegion {
            x: 0,
            y: 0,
            width: 400,
            height: 300,
        },
        width: 100,
        height: 75,
    };
    let full_plan = RenderPlan::compile(&snapshot, target).unwrap();
    let work_box = photo_blur_preview_work_box((400, 300), &target).unwrap();
    assert_eq!(work_box, (100, 75));
    let grid_plan = full_plan.clone().with_photo_blur_work_box(Some(work_box));
    let mut src = asymmetric(800, 600);
    for y in 200..340 {
        src.set_pixel(350, y, [1.0, 0.9, 0.8, 1.0]);
        src.set_pixel(420, y, [0.02, 0.02, 0.02, 1.0]);
    }
    let full = execute_plan(&full_plan, &src, ALL).unwrap();
    let grid = execute_plan(&grid_plan, &src, ALL).unwrap();
    assert_eq!((grid.width(), grid.height()), (100, 75));
    let (mut sum, mut max) = (0.0f32, 0.0f32);
    for (a, b) in full
        .as_slice()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(grid.as_slice().as_chunks::<4>().0.iter())
    {
        assert!(b.iter().all(|v| v.is_finite()));
        let diff = (a[0] - b[0])
            .abs()
            .max((a[1] - b[1]).abs())
            .max((a[2] - b[2]).abs());
        sum += diff;
        max = max.max(diff);
    }
    let mean = sum / (grid.width() * grid.height()) as f32;
    assert!(mean < 0.08, "大裁切自定倍率下工作格平均差受控: {mean}");
    assert!(max > 1e-3, "工作格应有实际差异: max={max}");
    // B. 羽化保护：保护笔中心在完整网格与工作格上都应保留原像素，未保护区仍被拖影。
    let mut guarded = MotionBlurItem::initial();
    guarded.enabled = true;
    guarded.length = 900;
    guarded.protection.mode = crate::CoverageMode::Local;
    guarded.protection.refine.strokes.push(crate::BrushStroke {
        erase: false,
        radius: 14.0,
        feather: 0.4,
        paths: vec![vec![GradientEnd { x: 80.0, y: 60.0 }]],
    });
    let mut guarded_snapshot = wb_snapshot(0.0, 0.0, 0.0);
    guarded_snapshot.photo_blur = Some(PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: None,
        motion: Some(guarded),
    });
    let target = RenderTarget::Fit {
        width: 80,
        height: 60,
    };
    let plain_plan = RenderPlan::compile(&guarded_snapshot, target).unwrap();
    let grid_plan = plain_plan.clone().with_photo_blur_work_box(Some((80, 60)));
    let mut guarded_src = solid(160, 120, [0.05, 0.05, 0.05, 1.0]);
    for y in 56..65 {
        for x in 76..85 {
            guarded_src.set_pixel(x, y, [1.0, 1.0, 1.0, 1.0]);
        }
    }
    for (label, plan) in [("full", &plain_plan), ("grid", &grid_plan)] {
        let out = execute_plan(plan, &guarded_src, ALL).unwrap();
        assert_eq!((out.width(), out.height()), (80, 60), "{label} 输出尺寸");
        // 保护中心对应缩放后的 (40,30) 应保留高亮原值，远侧未保护区被拖影摊暗。
        let center = out.pixel(40, 30).unwrap()[0];
        let far = out.pixel(60, 30).unwrap()[0];
        assert!(
            center > 0.8,
            "{label} 羽化保护中心应基本保留原色: center={center}"
        );
        assert!(
            far < center * 0.5,
            "{label} 未保护区应被拖影摊暗: far={far} center={center}"
        );
    }
}

// ===== V3-22：图层树经正式配方→执行路径改变出片 =====

#[test]
fn v322_layer_tree_changes_executed_output() {
    use crate::{
        LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
        SolidColor,
    };

    let base = detail_snapshot(&[]);
    let mut with_tree = base.clone();
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "人物".into(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    tree.root.children.push(LayerNode {
        id: 3,
        name: "纯色".into(),
        kind: LayerKind::Solid(SolidColor {
            color: [0.0, 0.0, 0.0],
            interpretation: 1,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    assert!(tree.validate().is_ok());
    with_tree.layer_composition = Some(tree);
    with_tree.versions.engine = crate::LAYER_COMPOSITION_ENGINE_VERSION.into();

    let base_plan = RenderPlan::compile(&base, RenderTarget::Full).unwrap();
    let tree_plan = RenderPlan::compile(&with_tree, RenderTarget::Full).unwrap();
    assert_ne!(tree_plan.recipe().steps(), []);

    // 一张中灰源图：无树时输出中灰；带纯色覆盖树时输出被压到近黑。
    let src = solid(4, 4, [0.5, 0.5, 0.5, 1.0]);
    let base_out = execute_plan(&base_plan, &src, ALL).unwrap();
    let tree_out = execute_plan(&tree_plan, &src, ALL).unwrap();
    assert!(
        (px(&base_out, 0, 0)[0] - 0.5).abs() < 1e-4,
        "无树={:?}",
        px(&base_out, 0, 0)
    );
    assert!(
        px(&tree_out, 0, 0)[0] < 0.01,
        "带树={:?}",
        px(&tree_out, 0, 0)
    );
    // 两种计划身份不同：树内容进成像身份。
    assert_ne!(base_plan.imaging_id, tree_plan.imaging_id);
}

// ===== V3-22 / 3.4：图层树分带与整幅同源 =====

#[test]
fn v322_tree_band_matches_full() {
    use crate::{
        LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
        SolidColor,
    };
    let mut snapshot = detail_snapshot(&[]);
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "照片".into(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    tree.root.children.push(LayerNode {
        id: 3,
        name: "纯色".into(),
        kind: LayerKind::Solid(SolidColor {
            color: [0.3, 0.4, 0.5],
            interpretation: 1,
        }),
        visible: true,
        locked: false,
        opacity: 50,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    snapshot.layer_composition = Some(tree);
    snapshot.versions.engine = crate::LAYER_COMPOSITION_ENGINE_VERSION.into();
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let src = solid(8, 8, [0.6, 0.6, 0.6, 1.0]);
    let full = execute_plan(&plan, &src, ALL).unwrap();
    for (first, rows) in [(0u32, 3u32), (2, 4), (5, 3)] {
        let band = execute_full_band(&plan, &src, first, rows).unwrap();
        assert_eq!((band.width(), band.height()), (8, rows));
        for y in 0..rows {
            for x in 0..8 {
                assert_eq!(
                    band.pixel(x, y).unwrap(),
                    full.pixel(x, first + y).unwrap(),
                    "带({first},{rows}) 与整幅({x},{}) 同源",
                    first + y
                );
            }
        }
    }
}

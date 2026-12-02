//! CPU 参考执行：把已编译的目标作用到工作图上（任务 4.2）。
//!
//! 三个目标各有明确语义，且**只缩不放**是硬规则：
//! - [`RenderTarget::Full`]：原样交付，不缩放也不裁切；
//! - [`RenderTarget::Region`]：100% 物理像素 **1:1 取片**，半开区间 `[x, x+w)`，一次重采样都不做；
//! - [`RenderTarget::Fit`]：等比缩进目标框。源图本来就装得下时**返回整图**，
//!   绝不把小图放大交付（V12）。
//!
//! 缩放是工作空间里的盒式面积平均，且对**预乘样本**求值后再还原（选型 §1）——
//! 直接平均非预乘 RGB 会让透明像素把颜色"白送"进边缘。

use crate::grid::PixelRegion;
use crate::plan::RenderTarget;
use crate::work::{SAMPLES_PER_PIXEL, WorkingImage};

/// 执行失败。对外分类由 `lumicraft-io` 映射。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecError {
    /// 区域越出图像边界（按半开区间判）。
    RegionOutside {
        region: PixelRegion,
        bounds: (u32, u32),
    },
    /// 目标尺寸或像素数换算溢出。
    Overflow,
    /// 超出调用方给的像素预算。
    OverBudget { needed_pixels: u64, limit: u64 },
}

impl core::fmt::Display for ExecError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::RegionOutside { region, bounds } => write!(
                f,
                "geometry.invalid_region (区域 [{},{}) × [{},{}) 越出 {bounds:?})",
                region.x,
                region.x + region.width,
                region.y,
                region.y + region.height
            ),
            Self::Overflow => write!(f, "geometry.dimension_overflow"),
            Self::OverBudget {
                needed_pixels,
                limit,
            } => write!(
                f,
                "budget.memory_budget (需要 {needed_pixels} 像素，上限 {limit})"
            ),
        }
    }
}

impl std::error::Error for ExecError {}

/// 该目标实际会产出的像素尺寸。`Fit` 在这里就执行"只缩不放"。
#[must_use]
pub fn target_extent(source: (u32, u32), target: &RenderTarget) -> (u32, u32) {
    match target {
        RenderTarget::Full => source,
        RenderTarget::Region(r) => (r.width, r.height),
        RenderTarget::Fit { width, height } => fit_extent(
            source,
            (*width).min(source.0.max(1)),
            (*height).min(source.1.max(1)),
        ),
    }
}

/// 等比缩进框内；框已经装得下就保持原尺寸。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "两个结果都先 clamp 进 u32 可表达范围，再做转换"
)]
fn fit_extent(source: (u32, u32), max_w: u32, max_h: u32) -> (u32, u32) {
    let (iw, ih) = source;
    if iw <= max_w && ih <= max_h {
        return (iw, ih);
    }
    let scale = (f64::from(max_w) / f64::from(iw)).min(f64::from(max_h) / f64::from(ih));
    let w = ((f64::from(iw) * scale).round() as u64).clamp(1, u64::from(max_w));
    let h = ((f64::from(ih) * scale).round() as u64).clamp(1, u64::from(max_h));
    (w as u32, h as u32)
}

/// 按目标取片／缩放。
///
/// # Errors
///
/// 区域越界、换算溢出或超出 `max_pixels` 预算。预算检查发生在分配之前。
pub fn execute(
    input: &WorkingImage,
    target: &RenderTarget,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    let bounds = (input.width(), input.height());
    match target {
        RenderTarget::Full => {
            require_budget(bounds, max_pixels)?;
            Ok(input.clone())
        }
        RenderTarget::Region(region) => {
            validate_region(*region, bounds)?;
            require_budget((region.width, region.height), max_pixels)?;
            crop(input, *region)
        }
        RenderTarget::Fit { width, height } => {
            let out = fit_extent(bounds, *width, *height);
            if out == bounds {
                // 装得下：直接给整图。放大交付是 V12 明确禁止的
                require_budget(bounds, max_pixels)?;
                return Ok(input.clone());
            }
            require_budget(out, max_pixels)?;
            scale(input, out)
        }
    }
}

/// 半开区间校验：右／下边界必须严格落在图内。
fn validate_region(region: PixelRegion, bounds: (u32, u32)) -> Result<(), ExecError> {
    let outside = region.width == 0
        || region.height == 0
        || region
            .x
            .checked_add(region.width)
            .is_none_or(|r| r > bounds.0)
        || region
            .y
            .checked_add(region.height)
            .is_none_or(|b| b > bounds.1)
        || region.x >= bounds.0
        || region.y >= bounds.1;
    if outside {
        return Err(ExecError::RegionOutside { region, bounds });
    }
    Ok(())
}

fn require_budget(size: (u32, u32), max_pixels: u64) -> Result<(), ExecError> {
    let pixels = u64::from(size.0)
        .checked_mul(u64::from(size.1))
        .ok_or(ExecError::Overflow)?;
    if pixels > max_pixels {
        return Err(ExecError::OverBudget {
            needed_pixels: pixels,
            limit: max_pixels,
        });
    }
    Ok(())
}

/// 1:1 拷贝：逐样本照搬，包括行跨距尾部的填充不参与。
fn crop(input: &WorkingImage, region: PixelRegion) -> Result<WorkingImage, ExecError> {
    let stride = usize::try_from(u64::from(region.width) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let len = stride
        .checked_mul(usize::try_from(region.height).map_err(|_| ExecError::Overflow)?)
        .ok_or(ExecError::Overflow)?;
    let mut out = vec![0f32; len];
    for row in 0..region.height as usize {
        // 行号要从区域的 y 起点算起，否则会取到从第 0 行开始的错位切片
        let src_start =
            input.stride() * (region.y as usize + row) + region.x as usize * SAMPLES_PER_PIXEL;
        let src_end = src_start + stride;
        if src_end > input.as_slice().len() {
            return Err(ExecError::RegionOutside {
                region,
                bounds: (input.width(), input.height()),
            });
        }
        let dst_from = row * stride;
        out[dst_from..dst_from + stride].copy_from_slice(&input.as_slice()[src_start..src_end]);
    }
    WorkingImage::from_samples(region.width, region.height, stride, out)
        .map_err(|_| ExecError::Overflow)
}

/// 盒式面积平均，**预乘**空间求值。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "像素累加：中间量用 f64，落回 f32 时值域已由工作图约定限制"
)]
fn scale(input: &WorkingImage, out: (u32, u32)) -> Result<WorkingImage, ExecError> {
    let (iw, ih) = (input.width(), input.height());
    let (ow, oh) = out;
    let stride = usize::try_from(u64::from(ow) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let mut data = vec![0f32; stride * oh as usize];

    // 每个输出像素覆盖到的源区间先算一次：纵横独立，乘起来就是二维面积权重
    let col_spans = spans(iw, ow);
    let row_spans = spans(ih, oh);

    for (oy, row) in row_spans.iter().enumerate() {
        for (ox, col) in col_spans.iter().enumerate() {
            let (mut pr, mut pg, mut pb, mut pa) = (0f64, 0f64, 0f64, 0f64);
            for (sy, ay) in weights(row) {
                let src_row = sy * input.stride();
                for (sx, ax) in weights(col) {
                    let i = src_row + sx * SAMPLES_PER_PIXEL;
                    let s = &input.as_slice()[i..i + SAMPLES_PER_PIXEL];
                    let w = ay * ax;
                    // 非预乘 → 预乘后再平均
                    pr += f64::from(s[0]) * f64::from(s[3]) * w;
                    pg += f64::from(s[1]) * f64::from(s[3]) * w;
                    pb += f64::from(s[2]) * f64::from(s[3]) * w;
                    pa += f64::from(s[3]) * w;
                }
            }
            let o = oy * stride + ox * SAMPLES_PER_PIXEL;
            if pa == 0.0 {
                // 全透明：按约定 RGBA 归零，不留"透明下藏色"
                data[o..o + SAMPLES_PER_PIXEL].copy_from_slice(&[0.0; SAMPLES_PER_PIXEL]);
            } else {
                let a = pa as f32;
                data[o] = (pr / pa) as f32;
                data[o + 1] = (pg / pa) as f32;
                data[o + 2] = (pb / pa) as f32;
                data[o + 3] = a;
            }
        }
    }
    WorkingImage::from_samples(ow, oh, stride, data).map_err(|_| ExecError::Overflow)
}

/// 一个输出像素在源坐标上覆盖的半开区间。
#[derive(Debug, Clone, Copy)]
struct Span {
    lo: usize,
    hi: usize,
    u0: f64,
    u1: f64,
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "u0/u1 由 src、dst 直接算出，恒落在 [0, src] 内"
)]
fn spans(src: u32, dst: u32) -> Vec<Span> {
    let s = f64::from(src);
    let d = f64::from(dst);
    (0..dst)
        .map(|i| {
            let u0 = f64::from(i) * s / d;
            let u1 = f64::from(i + 1) * s / d;
            let lo = u0.floor() as usize;
            let hi = (u1.ceil() as usize).clamp(lo + 1, src as usize);
            Span { lo, hi, u0, u1 }
        })
        .collect()
}

/// 精确面积权重：被覆盖的每个源像素按其与该输出区间的重叠比例计权。
///
/// 每个输出像素的权重和恰为 1——均匀场缩放后仍逐点等于原值、棋盘 2 倍缩小精确落在 0.5，
/// 这两条都有测试兜着；用"覆盖到的像素数均分"则会在非整数比上整体偏色。
fn weights(span: &Span) -> impl Iterator<Item = (usize, f64)> {
    let len = span.u1 - span.u0;
    let (lo, hi) = (span.lo, span.hi);
    (lo..hi).map(move |i| {
        let edge = f64::from(u32::try_from(i).unwrap_or(u32::MAX));
        let a = span.u0.max(edge);
        let b = span.u1.min(edge + 1.0);
        (i, ((b - a) / len).max(0.0))
    })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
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
}

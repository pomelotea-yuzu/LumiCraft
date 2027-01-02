//! V4-24/1.2 · 生成式草稿的形状蒙版栅格化：把套索／画笔／已确认选区与保护交给
//! 扩展前 O 画幅。呈现帧坐标先按缩放与旋转反投（顺时针旋转由 O 到呈现帧，
//! 反投为逆旋转），扩展新增区按越界报告；已确认蒙版沿成像同一几何与形变反投到源网格求值。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    reason = "O 网格与呈现帧像素在受检尺寸内，坐标换算夹在有效范围后转整型；坐标分量沿用 x/y 记号"
)]

use lumicraft_core::{
    BrushStroke, ComponentGeometry, CoverageRefine, DeformField, FrameGeometry, Point,
    RangeBinding, RepairShape, repair_shape_weight,
};

use crate::generative::{ExpansionPixels, GenerativeShapeFrame};
use crate::generative_package::LocalMaskData;

/// 形状栅格化输入：形状、边缘补擦与当前文档范围绑定（区域形状引用范围时使用）。
pub(crate) struct ShapeRaster<'a> {
    pub shape: &'a RepairShape,
    pub refine: &'a CoverageRefine,
    pub bindings: &'a [RangeBinding],
}

fn weight_byte(weight: f32) -> u8 {
    (weight.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// 把形状栅格化为 O 网格目标／保护蒙版（0..=255）。
///
/// - `frame` 缺省：形状坐标即扩展前 O 画幅坐标（前端已按画布映射换算）。
/// - `frame` 提供：把 O 像素中心映射回呈现帧坐标后求形状权重；缩放由呈现帧与
///   最终画幅尺寸得出，旋转按 `rotation_degrees` 反向抵消。
/// - `frame.includes_expansion` 且当前有生效扩图时，形状覆盖到扩展新增区即报告
///   `expand_out_of_bounds`（补片只能作用于扩展前的 O 坐标空间）。
///
/// # Errors
///
/// `work_empty`、`shape_frame_invalid` 或 `expand_out_of_bounds`。
pub(crate) fn rasterize_shape(
    input: &ShapeRaster<'_>,
    o_size: (u32, u32),
    frame: Option<&GenerativeShapeFrame>,
    expansion: ExpansionPixels,
) -> Result<LocalMaskData, &'static str> {
    let (ow, oh) = o_size;
    if ow == 0 || oh == 0 {
        return Err("work_empty");
    }
    let mut values = vec![0_u8; (ow as usize) * (oh as usize)];
    let Some(frame) = frame else {
        for y in 0..oh {
            for x in 0..ow {
                let w = repair_shape_weight(
                    input.shape,
                    input.refine,
                    input.bindings,
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                );
                values[(y * ow + x) as usize] = weight_byte(w);
            }
        }
        return Ok(LocalMaskData {
            width: ow,
            height: oh,
            values,
        });
    };
    if frame.width == 0 || frame.height == 0 || !frame.rotation_degrees.is_finite() {
        return Err("shape_frame_invalid");
    }
    let use_expansion = frame.includes_expansion && !expansion.is_empty();
    let final_w = if use_expansion {
        ow.saturating_add(expansion.left)
            .saturating_add(expansion.right)
    } else {
        ow
    };
    let final_h = if use_expansion {
        oh.saturating_add(expansion.top)
            .saturating_add(expansion.bottom)
    } else {
        oh
    };
    if final_w == 0 || final_h == 0 {
        return Err("shape_frame_invalid");
    }
    let (offset_x, offset_y) = if use_expansion {
        (expansion.left, expansion.top)
    } else {
        (0, 0)
    };
    let (sin, cos) = frame.rotation_degrees.to_radians().sin_cos();
    if use_expansion {
        check_expansion_bounds(
            input,
            frame,
            (ow, oh),
            (final_w, final_h),
            (offset_x, offset_y),
            (sin, cos),
        )?;
    }
    let (fw, fh) = (f64::from(final_w), f64::from(final_h));
    for y in 0..oh {
        for x in 0..ow {
            // O → 最终画幅 → 绕最终画幅中心顺时针旋转 → 缩放到呈现帧尺寸。
            let cx = f64::from(x + offset_x) + 0.5 - fw / 2.0;
            let cy = f64::from(y + offset_y) + 0.5 - fh / 2.0;
            let rx = cx * cos - cy * sin;
            let ry = cx * sin + cy * cos;
            let u = (rx / fw + 0.5) * f64::from(frame.width);
            let v = (ry / fh + 0.5) * f64::from(frame.height);
            let w = repair_shape_weight(
                input.shape,
                input.refine,
                input.bindings,
                u as f32,
                v as f32,
            );
            values[(y * ow + x) as usize] = weight_byte(w);
        }
    }
    Ok(LocalMaskData {
        width: ow,
        height: oh,
        values,
    })
}

/// 沿成像同一几何与形变，把源网格权重（如已确认蒙版选区）反投到 O 画幅。
pub(crate) fn rasterize_source_weight(
    o_size: (u32, u32),
    geometry: &FrameGeometry,
    deform: Option<&DeformField<'_>>,
    source_size: (u32, u32),
    weight_at: impl Fn(f32, f32) -> f32,
) -> LocalMaskData {
    let (ow, oh) = o_size;
    let (sw, sh) = (f64::from(source_size.0), f64::from(source_size.1));
    let mut values = vec![0_u8; (ow as usize) * (oh as usize)];
    for y in 0..oh {
        for x in 0..ow {
            let displayed =
                geometry.output_point_to_source(Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5));
            let source = match deform {
                Some(field) => match field.try_inverse(displayed) {
                    Ok(point) => point,
                    Err(_) => continue,
                },
                None => displayed,
            };
            if !(source.x >= 0.0 && source.y >= 0.0 && source.x < sw && source.y < sh) {
                continue;
            }
            values[(y * ow + x) as usize] =
                weight_byte(weight_at(source.x as f32, source.y as f32));
        }
    }
    LocalMaskData {
        width: ow,
        height: oh,
        values,
    }
}

/// 形状在自身坐标空间的包围盒（含边缘补擦笔迹）；引用型组件无法静态界定返回 `None`。
fn shape_bounds(shape: &RepairShape, refine: &CoverageRefine) -> Option<(f64, f64, f64, f64)> {
    let mut bounds = shape_base_bounds(shape);
    for stroke in &refine.strokes {
        merge_stroke_bounds(&mut bounds, stroke);
    }
    bounds
}

fn expand_bounds(bounds: &mut Option<(f64, f64, f64, f64)>, point: &Point, pad: f64) {
    let entry = bounds.get_or_insert((point.x, point.y, point.x, point.y));
    entry.0 = entry.0.min(point.x - pad);
    entry.1 = entry.1.min(point.y - pad);
    entry.2 = entry.2.max(point.x + pad);
    entry.3 = entry.3.max(point.y + pad);
}

fn merge_stroke_bounds(bounds: &mut Option<(f64, f64, f64, f64)>, stroke: &BrushStroke) {
    let pad = f64::from(stroke.radius.max(0.0));
    for path in &stroke.paths {
        for point in path {
            expand_bounds(
                bounds,
                &Point::new(f64::from(point.x), f64::from(point.y)),
                pad,
            );
        }
    }
}

fn shape_base_bounds(shape: &RepairShape) -> Option<(f64, f64, f64, f64)> {
    let mut bounds = None;
    match shape {
        RepairShape::Circle { center, radius, .. } => {
            expand_bounds(
                &mut bounds,
                &Point::new(f64::from(center.x), f64::from(center.y)),
                f64::from(radius.max(0.0)),
            );
        }
        RepairShape::Brush { strokes } => {
            for stroke in strokes {
                merge_stroke_bounds(&mut bounds, stroke);
            }
        }
        RepairShape::Area { components, .. } => {
            for component in components {
                if !component.enabled {
                    continue;
                }
                match &component.geometry {
                    ComponentGeometry::Linear { start, end } => {
                        expand_bounds(
                            &mut bounds,
                            &Point::new(f64::from(start.x), f64::from(start.y)),
                            0.0,
                        );
                        expand_bounds(
                            &mut bounds,
                            &Point::new(f64::from(end.x), f64::from(end.y)),
                            0.0,
                        );
                    }
                    ComponentGeometry::Radial {
                        center,
                        radius_x,
                        radius_y,
                        ..
                    } => {
                        let pad = f64::from((*radius_x).max(*radius_y).max(0.0));
                        expand_bounds(
                            &mut bounds,
                            &Point::new(f64::from(center.x), f64::from(center.y)),
                            pad,
                        );
                    }
                    ComponentGeometry::Lasso { points, .. } => {
                        for point in points {
                            expand_bounds(
                                &mut bounds,
                                &Point::new(f64::from(point.x), f64::from(point.y)),
                                0.0,
                            );
                        }
                    }
                    ComponentGeometry::Brush { strokes } => {
                        for stroke in strokes {
                            merge_stroke_bounds(&mut bounds, stroke);
                        }
                    }
                    ComponentGeometry::ColorRange { .. }
                    | ComponentGeometry::LuminanceRange { .. }
                    | ComponentGeometry::Automatic { .. } => return None,
                }
            }
        }
    }
    bounds
}

/// 检查形状是否覆盖到扩图新增区（O 之外）；任一点有明显覆盖即报告越界。
fn check_expansion_bounds(
    input: &ShapeRaster<'_>,
    frame: &GenerativeShapeFrame,
    o_size: (u32, u32),
    final_size: (u32, u32),
    offsets: (u32, u32),
    (sin, cos): (f64, f64),
) -> Result<(), &'static str> {
    let (ow, oh) = (f64::from(o_size.0), f64::from(o_size.1));
    let (fw, fh) = (f64::from(final_size.0), f64::from(final_size.1));
    let region = shape_bounds(input.shape, input.refine).map_or(
        (0.0, 0.0, f64::from(final_size.0), f64::from(final_size.1)),
        |(min_x, min_y, max_x, max_y)| {
            // 呈现帧包围盒 → 最终画幅（逆旋转，与 O → 呈现帧互逆）。
            let mut out = (
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            );
            for (u, v) in [
                (min_x, min_y),
                (max_x, min_y),
                (max_x, max_y),
                (min_x, max_y),
            ] {
                let ux = u / f64::from(frame.width) - 0.5;
                let uy = v / f64::from(frame.height) - 0.5;
                // 呈现帧包围盒角点：转回最终画幅（逆旋转）。
                let rx = ux * fw;
                let ry = uy * fh;
                let fx = (rx * cos + ry * sin + fw / 2.0).clamp(0.0, fw);
                let fy = (-rx * sin + ry * cos + fh / 2.0).clamp(0.0, fh);
                out.0 = out.0.min(fx);
                out.1 = out.1.min(fy);
                out.2 = out.2.max(fx);
                out.3 = out.3.max(fy);
            }
            out
        },
    );
    let (ox0, oy0) = (f64::from(offsets.0), f64::from(offsets.1));
    // 整个包围盒落在 O 内即无越界。
    if region.0 >= ox0 - 0.001
        && region.1 >= oy0 - 0.001
        && region.2 <= ox0 + ow + 0.001
        && region.3 <= oy0 + oh + 0.001
    {
        return Ok(());
    }
    let width = (region.2 - region.0).max(1.0);
    let height = (region.3 - region.1).max(1.0);
    let samples = (width * height).max(1.0);
    let stride = ((samples / 30_000.0).sqrt().ceil() as u32).max(1);
    let x_start = region.0.floor().max(0.0) as u32;
    let y_start = region.1.floor().max(0.0) as u32;
    let x_end = (region.2.ceil().min(fw)) as u32;
    let y_end = (region.3.ceil().min(fh)) as u32;
    let mut y = y_start;
    while y < y_end {
        let mut x = x_start;
        while x < x_end {
            let fx = f64::from(x) + 0.5;
            let fy = f64::from(y) + 0.5;
            let inside_o = fx >= ox0 && fy >= oy0 && fx < ox0 + ow && fy < oy0 + oh;
            if !inside_o {
                // 最终画幅 → 呈现帧：绕中心逆旋转并缩放。
                let cx = fx - fw / 2.0;
                let cy = fy - fh / 2.0;
                let rx = cx * cos + cy * sin;
                let ry = -cx * sin + cy * cos;
                let u = (rx / fw + 0.5) * f64::from(frame.width);
                let v = (ry / fh + 0.5) * f64::from(frame.height);
                let w = repair_shape_weight(
                    input.shape,
                    input.refine,
                    input.bindings,
                    u as f32,
                    v as f32,
                );
                if w > 0.02 {
                    return Err("expand_out_of_bounds");
                }
            }
            x += stride;
        }
        y += stride;
    }
    Ok(())
}

/// 合并两份 O 网格蒙版（按最大值并集）：多种来源可同时提供。
pub(crate) fn merge_masks(base: Option<LocalMaskData>, extra: LocalMaskData) -> LocalMaskData {
    match base {
        None => extra,
        Some(mut base) => {
            if base.width == extra.width && base.height == extra.height {
                for (target, value) in base.values.iter_mut().zip(extra.values) {
                    *target = (*target).max(value);
                }
            }
            base
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use lumicraft_core::{GradientEnd, RepairShape};

    fn circle(center: (f32, f32), radius: f32) -> RepairShape {
        RepairShape::Circle {
            center: GradientEnd {
                x: center.0,
                y: center.1,
            },
            radius,
            feather: 0.2,
        }
    }

    fn raster(
        shape: &RepairShape,
        o: (u32, u32),
        frame: Option<&GenerativeShapeFrame>,
        expansion: ExpansionPixels,
    ) -> Result<LocalMaskData, &'static str> {
        let refine = CoverageRefine::default();
        rasterize_shape(
            &ShapeRaster {
                shape,
                refine: &refine,
                bindings: &[],
            },
            o,
            frame,
            expansion,
        )
    }

    fn value(mask: &LocalMaskData, x: u32, y: u32) -> u8 {
        mask.values[(y * mask.width + x) as usize]
    }

    #[test]
    fn presented_scale_inverse_projects_shape_into_o_grid() {
        // 呈现帧是 O 的两倍（预览缩小一半）：呈现帧中心区域反投影到 O 的对应中心。
        let shape = circle((150.0, 100.0), 8.0);
        let frame = GenerativeShapeFrame {
            width: 400,
            height: 200,
            rotation_degrees: 0.0,
            includes_expansion: false,
        };
        let mask = raster(&shape, (200, 100), Some(&frame), ExpansionPixels::default()).unwrap();
        assert_eq!(value(&mask, 75, 50), 255, "O (75,50) 对应呈现帧 (150,100)");
        assert_eq!(value(&mask, 25, 50), 0);
        assert_eq!(value(&mask, 175, 50), 0);
    }

    #[test]
    fn rotation_inverse_maps_presented_quarter_turn_back_to_o() {
        // 顺时针 90°：O (75,50) → 呈现帧 (50,75)（等价于逆时针反投）。
        let shape = circle((50.0, 75.0), 4.0);
        let frame = GenerativeShapeFrame {
            width: 100,
            height: 100,
            rotation_degrees: 90.0,
            includes_expansion: false,
        };
        let mask = raster(&shape, (100, 100), Some(&frame), ExpansionPixels::default()).unwrap();
        assert_eq!(value(&mask, 75, 50), 255);
        assert_eq!(value(&mask, 25, 50), 0, "另一侧不应出现镜像覆盖");
        // 同一呈现帧点反投到 O 的其他象限：呈现帧 (75,50) 对应 O (50,25)。
        assert_eq!(value(&mask, 50, 25), 0);
    }

    #[test]
    fn expansion_border_coverage_is_reported_as_out_of_bounds() {
        // 生效扩图：左侧新增 20 像素；O 100×100 → 最终 120×100，原画面位于 x=20。
        let expansion = ExpansionPixels {
            left: 20,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let frame = GenerativeShapeFrame {
            width: 120,
            height: 100,
            rotation_degrees: 0.0,
            includes_expansion: true,
        };
        // 圈在左侧新增区（呈现帧 x<20）→ 超出补片坐标空间。
        let border = circle((8.0, 50.0), 5.0);
        assert_eq!(
            raster(&border, (100, 100), Some(&frame), expansion).unwrap_err(),
            "expand_out_of_bounds"
        );
        // 跨入原画面的同一侧目标：既覆盖新增区也覆盖 O → 同样报告越界。
        let straddle = circle((18.0, 50.0), 8.0);
        assert_eq!(
            raster(&straddle, (100, 100), Some(&frame), expansion).unwrap_err(),
            "expand_out_of_bounds"
        );
        // 完全位于原画面（呈现帧 x≥20）→ 正常反投到 O（x 减 20）。
        let inside = circle((70.0, 50.0), 6.0);
        let mask = raster(&inside, (100, 100), Some(&frame), expansion).unwrap();
        assert_eq!(value(&mask, 50, 50), 255, "呈现帧 (70,50) → O (50,50)");
        assert_eq!(value(&mask, 10, 50), 0);
    }

    #[test]
    fn invalid_shape_frame_is_rejected() {
        let shape = circle((10.0, 10.0), 2.0);
        let zero = GenerativeShapeFrame {
            width: 0,
            height: 100,
            rotation_degrees: 0.0,
            includes_expansion: false,
        };
        assert_eq!(
            raster(&shape, (100, 100), Some(&zero), ExpansionPixels::default()).unwrap_err(),
            "shape_frame_invalid"
        );
        let nan = GenerativeShapeFrame {
            width: 100,
            height: 100,
            rotation_degrees: f64::NAN,
            includes_expansion: false,
        };
        assert_eq!(
            raster(&shape, (100, 100), Some(&nan), ExpansionPixels::default()).unwrap_err(),
            "shape_frame_invalid"
        );
    }

    #[test]
    fn source_weight_projection_matches_geometry_for_rotated_and_cropped_frames() {
        use lumicraft_core::{CropRect, Extent, FrameGeometry, Framing};
        let extent = Extent::new(100, 80);
        let framing = Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        };
        let crop = Some(CropRect {
            x: 5,
            y: 7,
            width: 60,
            height: 70,
        });
        let geometry = FrameGeometry::new_extras(extent, framing, crop, None).unwrap();
        let output = geometry.output();
        let weight = |x: f32, y: f32| {
            if (20.0..60.0).contains(&x) && (15.0..50.0).contains(&y) {
                1.0
            } else {
                0.0
            }
        };
        let mask = rasterize_source_weight(
            (output.width, output.height),
            &geometry,
            None,
            (100, 80),
            weight,
        );
        assert_eq!((mask.width, mask.height), (output.width, output.height));
        for y in 0..output.height {
            for x in 0..output.width {
                let source = geometry
                    .output_point_to_source(Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5));
                let expected = weight(source.x as f32, source.y as f32) > 0.0;
                let actual = mask.values[(y * output.width + x) as usize];
                assert_eq!(actual, if expected { 255 } else { 0 }, "({x},{y})");
            }
        }
        assert!(
            mask.values.iter().any(|value| *value > 0),
            "旋转裁后选区应落入 O"
        );
    }
}

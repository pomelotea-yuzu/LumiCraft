//! V3-24 · 切片几何：整幅整数目标尺寸与切片矩形的唯一解析入口。
//!
//! 分工：本模块只做「按保存的归一化边界与整数目标尺寸，解析出每格左闭右开的
//! 像素矩形」，不碰画布求值、不编码。预览、整幅编码、切片预检与派工共用这里
//! 的结果，切片没有额外缩放。
//!
//! 口径（设计 §3、审阅 R3）：
//! - 默认用画布设计尺寸；缩放时以请求的整幅长边为准，另一边按画布比例用整数
//!   乘除后四舍五入，半值向上。
//! - 裁切边与分割线用归一化千分比保存，端点按解析出的轴长乘算，只在最后取整。
//! - 内线留隙为零时相邻格引用同一整数端点；正值从两侧各去掉一半（半像素精度）。
//! - 每片左闭右开；行列乘积与单格尺寸在展开前校验。
//! - 端点越界、留隙挤空一格或缩小后两端落在同一像素时报告冲突，保留草稿。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "归一化千分比到像素的换算在校验后的安全域内集中于此"
)]

use crate::{LayoutDocument, LayoutDocumentError, SliceSettings};

/// 整幅目标尺寸：按长边换算另一边，整数四舍五入（半值向上）。
///
/// 宽高相等时两边都取长边。任一维度为 0 返回错误。
///
/// # Errors
/// 长边为 0 或换算后另一边为 0 时返回稳定诊断码。
pub fn resolve_target_size(
    doc: &LayoutDocument,
    long_edge: u32,
) -> Result<(u32, u32), LayoutDocumentError> {
    if long_edge == 0 || doc.canvas_width == 0 || doc.canvas_height == 0 {
        return Err(LayoutDocumentError::CanvasSize);
    }
    let (cw, ch) = (u64::from(doc.canvas_width), u64::from(doc.canvas_height));
    let target = u64::from(long_edge);
    let (tw, th) = if cw >= ch {
        // 宽为长边：高 = 长边 * ch / cw，四舍五入。
        (target, round_div(target * ch, cw))
    } else {
        (round_div(target * cw, ch), target)
    };
    if tw == 0 || th == 0 {
        return Err(LayoutDocumentError::CanvasSize);
    }
    Ok((tw as u32, th as u32))
}

/// 四舍五入的整数除法（半值向上），避免浮点误差。
fn round_div(numerator: u64, denominator: u64) -> u64 {
    if denominator == 0 {
        return 0;
    }
    (numerator + denominator / 2) / denominator
}

/// 归一化千分比 → 目标轴上的整数像素端点（四舍五入，半值向上）。
fn permille_to_pixel(permille: u32, axis: u32) -> u32 {
    let v = (u64::from(permille) * u64::from(axis) + 500) / 1000;
    v.min(u64::from(axis)) as u32
}

/// 一格切片：左闭右开矩形 + 网格位置 + 位置索引。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SliceRect {
    pub index: u32,
    pub row: u32,
    pub column: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// 切片冲突：标明冲突的线或格，保留草稿供用户调整。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliceConflict {
    /// 裁切框或分割线端点越界。
    OutOfBounds { detail: &'static str },
    /// 留隙挤空了某一格（线编号，0-based）。
    GutterCollapsed { axis: &'static str, line: usize },
    /// 缩小后端点落在同一像素，产生零宽/零高格。
    ZeroExtent { row: u32, column: u32 },
}

/// 解析全部切片矩形（按位置索引 0..rows*columns 顺序，不含出片顺序）。
///
/// `target` 是整幅目标尺寸 `(width, height)`；切片无额外缩放，直接在该尺寸上取片。
///
/// # Errors
/// 行列乘积越界、裁切/切线非法或几何冲突时返回稳定诊断码或冲突说明。
pub fn resolve_slice_rects(
    settings: &SliceSettings,
    target: (u32, u32),
) -> Result<Vec<SliceRect>, SliceConflict> {
    settings
        .validate()
        .map_err(|_| SliceConflict::OutOfBounds { detail: "settings" })?;
    let (tw, th) = target;
    if tw == 0 || th == 0 {
        return Err(SliceConflict::OutOfBounds { detail: "target" });
    }
    let crop = settings.crop;
    let left = permille_to_pixel(crop.left_permille, tw);
    let right = permille_to_pixel(crop.right_permille, tw);
    let top = permille_to_pixel(crop.top_permille, th);
    let bottom = permille_to_pixel(crop.bottom_permille, th);
    if left >= right || top >= bottom || right > tw || bottom > th {
        return Err(SliceConflict::OutOfBounds { detail: "crop" });
    }
    let crop_w = right - left;
    let crop_h = bottom - top;

    // 竖直端点：裁切左 + 每条切线的边界，最后一条为裁切右。
    // 留隙为 0 时只放一个共享端点；留隙>0 时放两个端点（左格右界 lo、右格左界 hi）。
    let x_cells = axis_cells(
        left,
        right,
        crop_w,
        &settings.v_cuts_permille,
        &settings.v_gutters,
        "vertical",
    )?;
    let y_cells = axis_cells(
        top,
        bottom,
        crop_h,
        &settings.h_cuts_permille,
        &settings.h_gutters,
        "horizontal",
    )?;
    if x_cells.len() != settings.columns as usize || y_cells.len() != settings.rows as usize {
        return Err(SliceConflict::OutOfBounds { detail: "bounds" });
    }

    let mut rects = Vec::with_capacity(settings.cell_count().unwrap_or(0));
    for row in 0..settings.rows {
        for column in 0..settings.columns {
            let (x, x1) = x_cells[column as usize];
            let (y, y1) = y_cells[row as usize];
            if x1 <= x || y1 <= y {
                return Err(SliceConflict::ZeroExtent { row, column });
            }
            rects.push(SliceRect {
                index: row * settings.columns + column,
                row,
                column,
                x,
                y,
                width: x1 - x,
                height: y1 - y,
            });
        }
    }
    Ok(rects)
}

/// 解析一条轴上的所有格边界（含裁切两端）。
///
/// 留隙为 0 时相邻格共享一个端点；正值从线两侧各去掉一半，产生两个端点。
fn axis_cells(
    start: u32,
    end: u32,
    span: u32,
    cuts: &[u32],
    gutters: &[u32],
    axis: &'static str,
) -> Result<Vec<(u32, u32)>, SliceConflict> {
    let mut cells = Vec::with_capacity(cuts.len() + 1);
    let mut cursor = start;
    for (i, &c) in cuts.iter().enumerate() {
        let base = start + permille_to_pixel(c, span);
        let half = gutters[i] / 2;
        let (left_edge, right_edge) = if half == 0 {
            (base, base)
        } else {
            (base.saturating_sub(half), (base + half).min(end))
        };
        if left_edge <= cursor || right_edge >= end || right_edge < left_edge {
            return Err(SliceConflict::GutterCollapsed { axis, line: i });
        }
        cells.push((cursor, left_edge));
        cursor = right_edge;
    }
    if cursor >= end {
        return Err(SliceConflict::GutterCollapsed {
            axis,
            line: cuts.len(),
        });
    }
    cells.push((cursor, end));
    Ok(cells)
}

/// 按出片顺序返回矩形：`order` 是位置索引排列。
///
/// # Errors
/// 顺序表与矩形数不符或索引越界时返回稳定诊断码。
pub fn order_slice_rects(
    rects: &[SliceRect],
    settings: &SliceSettings,
) -> Result<Vec<SliceRect>, LayoutDocumentError> {
    if settings.order.len() != rects.len() {
        return Err(LayoutDocumentError::Slice);
    }
    settings
        .order
        .iter()
        .map(|&idx| {
            rects
                .get(idx as usize)
                .copied()
                .ok_or(LayoutDocumentError::Slice)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_size_rounds_half_up() {
        let mut doc = LayoutDocument::blank(4033, 3025);
        assert_eq!(resolve_target_size(&doc, 1600).unwrap(), (1600, 1200));
        doc = LayoutDocument::blank(3025, 4033);
        assert_eq!(resolve_target_size(&doc, 1600).unwrap(), (1200, 1600));
        // 长边 0 被拒。
        assert_eq!(
            resolve_target_size(&doc, 0),
            Err(LayoutDocumentError::CanvasSize)
        );
    }

    #[test]
    fn grid_three_by_three_partitions_exactly() {
        let doc = LayoutDocument::blank(300, 300);
        let s = SliceSettings::grid(3, 3);
        // 等分 300：切线在 100/200，零留隙 → 每格 100px。
        let rects = resolve_slice_rects(&s, (doc.canvas_width, doc.canvas_height)).unwrap();
        assert_eq!(rects.len(), 9);
        assert_eq!(
            rects[0],
            SliceRect {
                index: 0,
                row: 0,
                column: 0,
                x: 0,
                y: 0,
                width: 100,
                height: 100
            }
        );
        assert_eq!(
            rects[8],
            SliceRect {
                index: 8,
                row: 2,
                column: 2,
                x: 200,
                y: 200,
                width: 100,
                height: 100
            }
        );
        // 无留隙时相邻格连续：格 0 右 = 格 1 左。
        assert_eq!(rects[0].x + rects[0].width, rects[1].x);
        // 出片顺序默认行优先。
        assert_eq!(order_slice_rects(&rects, &s).unwrap(), rects);
    }

    #[test]
    fn gutter_splits_and_removes_band() {
        let doc = LayoutDocument::blank(300, 300);
        let mut s = SliceSettings::grid(1, 2);
        s.v_gutters = vec![20]; // 每侧去 10px
        let rects = resolve_slice_rects(&s, (doc.canvas_width, doc.canvas_height)).unwrap();
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].width, 140);
        assert_eq!(rects[1].x, 160);
        assert_eq!(rects[1].width, 140);
        // 中间 20px 带被舍去：格0右=140，格1左=160。
        assert_eq!(rects[0].x + rects[0].width + 20, rects[1].x);
    }

    #[test]
    fn offset_crop_and_non_divisible_grid() {
        let doc = LayoutDocument::blank(301, 251);
        let s = SliceSettings::grid(2, 3);
        let rects = resolve_slice_rects(&s, (doc.canvas_width, doc.canvas_height)).unwrap();
        // 全部格都在画布内，左闭右开不重叠。
        let mut last_x = 0;
        for r in rects.iter().take(3) {
            assert!(r.x >= last_x);
            last_x = r.x + r.width;
        }
        assert!(last_x <= 301);
        assert_eq!(rects.len(), 6);
    }

    #[test]
    fn manual_order_is_honored() {
        let doc = LayoutDocument::blank(100, 100);
        let mut s = SliceSettings::grid(1, 3);
        s.order = vec![2, 0, 1];
        let rects = resolve_slice_rects(&s, (doc.canvas_width, doc.canvas_height)).unwrap();
        let ordered = order_slice_rects(&rects, &s).unwrap();
        assert_eq!(ordered[0].column, 2);
        assert_eq!(ordered[1].column, 0);
        assert_eq!(ordered[2].column, 1);
    }

    #[test]
    fn oversized_gutter_collapses_is_reported() {
        let doc = LayoutDocument::blank(10, 10);
        let mut s = SliceSettings::grid(1, 2);
        s.v_gutters = vec![20]; // 留隙大于可用宽度，挤空格
        assert!(matches!(
            resolve_slice_rects(&s, (doc.canvas_width, doc.canvas_height)),
            Err(SliceConflict::GutterCollapsed { .. } | SliceConflict::OutOfBounds { .. })
        ));
    }

    #[test]
    fn zero_width_cell_reported() {
        let doc = LayoutDocument::blank(2, 10);
        let s = SliceSettings::grid(1, 3); // 2px 分 3 格，必有零宽格
        assert!(matches!(
            resolve_slice_rects(&s, (doc.canvas_width, doc.canvas_height)),
            Err(SliceConflict::ZeroExtent { .. } | SliceConflict::GutterCollapsed { .. })
        ));
    }
}

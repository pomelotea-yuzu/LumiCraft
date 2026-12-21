//! V3-24 · 切片出片计划：把作品与切片设置解析成可预检、可确认的行计划。
//!
//! 分工：本模块只做「整数目标尺寸 → 切片矩形 → 出片顺序 → 命名与冲突」，
//! 不碰求值、不编码、不写队列。预览、预检、整幅与切片派工共用这里的结果。

#![allow(clippy::missing_errors_doc)]

use serde::{Deserialize, Serialize};

use lumicraft_core::{
    LayoutDocument, SliceConflict, SliceRect, order_slice_rects, resolve_slice_rects,
    resolve_target_size,
};

/// 一个出片计划行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlicePlanRow {
    /// 发布序号（从 1 起，按出片顺序）。
    pub ordinal: u32,
    /// 网格位置索引（row * columns + column）。
    pub index: u32,
    pub row: u32,
    pub column: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub file_name: String,
}

/// 切片出片计划。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlicePlan {
    /// 整幅目标尺寸（宽、高）。
    pub target_width: u32,
    pub target_height: u32,
    pub rows: u32,
    pub columns: u32,
    /// 出片行（按手动顺序）。
    pub lines: Vec<SlicePlanRow>,
    /// 固定 JPEG 质量（预检显示；本版固定 92）。
    pub jpeg_quality: u8,
}

/// 预检失败原因：保留草稿供用户调整。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlicePlanError {
    NoSlices,
    BadTarget,
    Conflict(SliceConflict),
}

impl SlicePlanError {
    #[must_use]
    pub fn stable_code(&self) -> &'static str {
        match self {
            Self::NoSlices => "layout_slice_plan.no_slices",
            Self::BadTarget => "layout_slice_plan.target",
            Self::Conflict(_) => "layout_slice_plan.conflict",
        }
    }
}

/// 生成切片出片计划。
///
/// `long_edge` 为请求的整幅长边；`base_name` 为文件名前缀。
///
/// # Errors
/// 作品无切片设置、目标非法或几何冲突时返回稳定原因。
pub fn build_slice_plan(
    doc: &LayoutDocument,
    long_edge: u32,
    base_name: &str,
) -> Result<SlicePlan, SlicePlanError> {
    let settings = doc.slices.as_ref().ok_or(SlicePlanError::NoSlices)?;
    let (tw, th) = resolve_target_size(doc, long_edge).map_err(|_| SlicePlanError::BadTarget)?;
    let rects = resolve_slice_rects(settings, (tw, th)).map_err(SlicePlanError::Conflict)?;
    let ordered = order_slice_rects(&rects, settings)
        .map_err(|_| SlicePlanError::Conflict(SliceConflict::OutOfBounds { detail: "order" }))?;
    let lines = ordered
        .into_iter()
        .zip(1..)
        .map(|(r, ordinal): (SliceRect, u32)| SlicePlanRow {
            ordinal,
            index: r.index,
            row: r.row,
            column: r.column,
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
            file_name: format!("{base_name}_{ordinal}.png"),
        })
        .collect();
    Ok(SlicePlan {
        target_width: tw,
        target_height: th,
        rows: settings.rows,
        columns: settings.columns,
        lines,
        jpeg_quality: 92,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_uses_manual_order_and_integer_size() {
        let mut doc = LayoutDocument::blank(4033, 3025);
        let mut s = lumicraft_core::SliceSettings::grid(2, 2);
        s.order = vec![3, 2, 1, 0];
        doc.slices = Some(s);
        let plan = build_slice_plan(&doc, 1600, "拼图").unwrap();
        assert_eq!((plan.target_width, plan.target_height), (1600, 1200));
        assert_eq!(plan.lines.len(), 4);
        assert_eq!(plan.lines[0].index, 3);
        assert_eq!(plan.lines[0].ordinal, 1);
        assert_eq!(plan.lines[0].file_name, "拼图_1.png");
        assert_eq!(plan.jpeg_quality, 92);
    }

    #[test]
    fn plan_without_slices_is_rejected() {
        let doc = LayoutDocument::blank(100, 100);
        assert_eq!(
            build_slice_plan(&doc, 100, "x").unwrap_err(),
            SlicePlanError::NoSlices
        );
    }
}

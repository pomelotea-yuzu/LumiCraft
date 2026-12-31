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

/// 切片预检的结构化冲突位置：指明受影响的切线或格，保留编辑状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SliceConflictInfo {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 切片预检结果：可行时带完整计划；几何冲突时带位置说明（整幅导出仍可独立预检）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlicePreflight {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<SlicePlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<SliceConflictInfo>,
}

fn conflict_info(conflict: &SliceConflict) -> SliceConflictInfo {
    match conflict {
        SliceConflict::ZeroExtent { row, column } => SliceConflictInfo {
            code: "layout_slice_plan.conflict.zero_extent".to_string(),
            message: format!(
                "空片：第 {} 行第 {} 列在目标尺寸下宽或高为 0（row={row}, column={column}）",
                row + 1,
                column + 1
            ),
            axis: None,
            line: None,
            row: Some(*row),
            column: Some(*column),
            detail: None,
        },
        SliceConflict::GutterCollapsed { axis, line } => SliceConflictInfo {
            code: "layout_slice_plan.conflict.gutter".to_string(),
            message: format!(
                "留隙挤空：{}向第 {} 条切线处无可用像素（line={line}）",
                if *axis == "vertical" { "竖" } else { "横" },
                line + 1
            ),
            axis: Some((*axis).to_string()),
            line: Some(u32::try_from(*line).unwrap_or(u32::MAX)),
            row: None,
            column: None,
            detail: None,
        },
        SliceConflict::OutOfBounds { detail } => SliceConflictInfo {
            code: "layout_slice_plan.conflict.bounds".to_string(),
            message: format!("切片边界越界（{detail}）"),
            axis: None,
            line: None,
            row: None,
            column: None,
            detail: Some((*detail).to_string()),
        },
    }
}

/// 生成切片预检结果：冲突不以错误吞掉，返回受影响的格或切线说明。
///
/// # Errors
/// 作品无切片设置或目标非法时返回稳定原因。
pub fn build_slice_preflight(
    doc: &LayoutDocument,
    long_edge: u32,
    base_name: &str,
) -> Result<SlicePreflight, SlicePlanError> {
    let settings = doc.slices.as_ref().ok_or(SlicePlanError::NoSlices)?;
    let (tw, th) = resolve_target_size(doc, long_edge).map_err(|_| SlicePlanError::BadTarget)?;
    let rects = match resolve_slice_rects(settings, (tw, th)) {
        Ok(rects) => rects,
        Err(conflict) => {
            return Ok(SlicePreflight {
                plan: None,
                conflict: Some(conflict_info(&conflict)),
            });
        }
    };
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
    Ok(SlicePreflight {
        plan: Some(SlicePlan {
            target_width: tw,
            target_height: th,
            rows: settings.rows,
            columns: settings.columns,
            lines,
            jpeg_quality: 92,
        }),
        conflict: None,
    })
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
    fn preflight_reports_remainder_columns_short_edge_and_conflict_locations() {
        use lumicraft_core::SliceSettings;
        // 短边取整 + 余数列：4033×3025 长边 1600 → 1600×1200；3 列宽 533/533/534。
        let mut doc = LayoutDocument::blank(4033, 3025);
        doc.slices = Some(SliceSettings::grid(3, 3));
        let report = build_slice_preflight(&doc, 1600, "拼图").unwrap();
        assert!(report.conflict.is_none());
        let plan = report.plan.unwrap();
        assert_eq!((plan.target_width, plan.target_height), (1600, 1200));
        let row0: Vec<u32> = plan
            .lines
            .iter()
            .filter(|line| line.row == 0)
            .map(|line| line.width)
            .collect();
        assert_eq!(row0, vec![533, 533, 534], "余数列在末列");
        assert_eq!(
            plan.lines
                .iter()
                .filter(|l| l.column == 2)
                .map(|l| l.height)
                .sum::<u32>(),
            1200
        );
        // 竖版：长边在下 → 短边宽取整半值向上（3025×4033 长边 1600 → 1200×1600）。
        let mut tall = LayoutDocument::blank(3025, 4033);
        tall.slices = Some(SliceSettings::grid(1, 1));
        let report = build_slice_preflight(&tall, 1600, "竖图")
            .unwrap()
            .plan
            .unwrap();
        assert_eq!((report.target_width, report.target_height), (1200, 1600));
        // 空片报错位置：2px 宽分 3 列，切线退到同一像素 → 指出受影响竖线与格尺寸为 0。
        let mut tiny = LayoutDocument::blank(2, 10);
        tiny.slices = Some(SliceSettings::grid(1, 3));
        let conflict = build_slice_preflight(&tiny, 10, "空片")
            .unwrap()
            .conflict
            .expect("产生空片冲突");
        assert_eq!(conflict.code, "layout_slice_plan.conflict.gutter");
        assert_eq!(conflict.axis.as_deref(), Some("vertical"));
        assert_eq!(conflict.line, Some(1));
        assert!(
            conflict.message.contains("竖向第 2 条切线"),
            "{}",
            conflict.message
        );
        // 留隙挤空：指向切线。
        let mut wide = LayoutDocument::blank(10, 10);
        let mut settings = SliceSettings::grid(1, 2);
        settings.v_gutters = vec![20];
        wide.slices = Some(settings);
        let conflict = build_slice_preflight(&wide, 10, "留隙")
            .unwrap()
            .conflict
            .expect("产生留隙冲突");
        assert_eq!(conflict.code, "layout_slice_plan.conflict.gutter");
        assert_eq!(conflict.axis.as_deref(), Some("vertical"));
        assert_eq!(conflict.line, Some(0));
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

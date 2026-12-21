//! V3-23 · 排版成片的冻结行与渲染编排。
//!
//! 分工：本模块定义「排队时要冻结什么」——整幅作品或逐张套版的一行，冻结画布、
//! 逐节点素材引用、题签冻结文本、字形键、输出规格与稳定行 ID。执行时按这份冻结
//! 数据装配 `LayoutInputs` 并调用共享求值器与编码器；预览与出片同源。
//!
//! 口径（设计 §6、审阅 R2/R3）：
//! - 稳定行 ID 贯穿清单/派工/发布/结算/重试；照片身份只用于来源核验。
//! - 首次预检无法绑定来源的行记为跳过、保留原因和「返回草稿」入口，不进入可重试集合。
//! - 冻结画布、各层、确切输入、有效依赖、题签值与字形键、成像版本与成片规格。

#![allow(clippy::too_many_lines)]

use serde::{Deserialize, Serialize};

use lumicraft_core::{LayoutDocument, LayoutInputs};

use crate::error::ServiceError;

/// 一个画框/图层冻结的素材引用（路径不进引用，只带内容身份与槽位）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrozenLayoutAsset {
    pub node_id: u64,
    /// 确切内容身份（SHA-256）。
    pub content_id: String,
    /// 相对应用数据根的对象定位（受管对象），或空表示来源照片绑定。
    pub object_ref: String,
    /// 冻结裁后尺寸。
    pub width: u32,
    pub height: u32,
}

/// 冻结的一行排版成片任务。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrozenLayoutRow {
    /// 稳定行 ID（出片全流程的键，与照片身份分离）。
    pub row_id: String,
    /// 来源照片身份（仅核验，不作行键）。
    pub source_content_id: String,
    /// 冻结的排版文档（画布、树、题签来源槽与格式）。
    pub document: LayoutDocument,
    /// 冻结的逐节点素材引用。
    pub assets: Vec<FrozenLayoutAsset>,
    /// 冻结的题签可见文本（按字段类别），续跑不再读原片。
    pub caption_text: Vec<(String, String)>,
    /// 输出规格。
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub file_name: String,
    /// 首次预检的不可用原因；非空表示该行跳过、不可重试。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<String>,
}

impl FrozenLayoutRow {
    #[must_use]
    pub fn identity(&self) -> &str {
        &self.row_id
    }

    #[must_use]
    pub fn is_skipped(&self) -> bool {
        self.skip_reason.is_some()
    }
}

/// 把冻结行按已装配素材渲染成成片字节（共享求值器 + 共享编码器）。
///
/// 只消费冻结数据，不读当前会话/模板/字体；缺素材 fail closed。
///
/// # Errors
/// 规格非法、素材形状不符或编码失败时返回稳定错误。
pub fn render_frozen_row(
    row: &FrozenLayoutRow,
    inputs: &LayoutInputs,
) -> Result<Vec<u8>, ServiceError> {
    if row.is_skipped() {
        return Err(ServiceError::Fault("layout_row.skipped"));
    }
    let format = match row.format.as_str() {
        "png" => crate::layout_export::LayoutExportFormat::Png,
        "jpeg" | "jpg" => crate::layout_export::LayoutExportFormat::Jpeg,
        _ => return Err(ServiceError::Fault("layout_row.format")),
    };
    let spec = crate::layout_export::LayoutExportSpec {
        width: row.width,
        height: row.height,
        format,
        quality: 90,
    };
    crate::layout_export::export_layout_bytes(&row.document, inputs, &spec)
}

/// 冻结一批排版行：按行 ID 隔离，返回可接纳行与跳过行（跳过行不进可重试集合）。
#[must_use]
pub fn partition_rows(rows: Vec<FrozenLayoutRow>) -> (Vec<FrozenLayoutRow>, Vec<FrozenLayoutRow>) {
    rows.into_iter().partition(|row| !row.is_skipped())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::{FrameFraming, FrameTransform, LayoutNode, LayoutNodeKind};

    fn row(row_id: &str, skip: Option<&str>) -> FrozenLayoutRow {
        let mut doc = LayoutDocument::blank(4, 4);
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: Some(lumicraft_core::PhotoBinding {
                    content_id: "abc".to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: 2,
                    crop_height: 2,
                    input_interpretation: "2:2".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: None,
            },
            transform: FrameTransform {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        FrozenLayoutRow {
            row_id: row_id.to_string(),
            source_content_id: "abc".to_string(),
            document: doc,
            assets: vec![FrozenLayoutAsset {
                node_id: 2,
                content_id: "abc".to_string(),
                object_ref: String::new(),
                width: 2,
                height: 2,
            }],
            caption_text: vec![("camera".to_string(), "A7".to_string())],
            width: 4,
            height: 4,
            format: "png".to_string(),
            file_name: format!("{row_id}.png"),
            skip_reason: skip.map(str::to_string),
        }
    }

    #[test]
    fn frozen_row_roundtrips_serde() {
        let r = row("r1", None);
        let json = serde_json::to_string(&r).unwrap();
        let back: FrozenLayoutRow = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn skip_rows_are_partitioned_out_of_retryable() {
        let rows = vec![
            row("r1", None),
            row("r2", Some("source_missing")),
            row("r3", None),
        ];
        let (renderable, skipped) = partition_rows(rows);
        assert_eq!(
            renderable
                .iter()
                .map(FrozenLayoutRow::identity)
                .collect::<Vec<_>>(),
            ["r1", "r3"]
        );
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].identity(), "r2");
    }

    #[test]
    fn skipped_row_rendering_rejected() {
        let r = row("r2", Some("source_missing"));
        assert_eq!(
            render_frozen_row(&r, &LayoutInputs::default())
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_row.skipped"
        );
    }

    #[test]
    fn frozen_row_renders_png() {
        let r = row("r1", None);
        let mut samples = Vec::new();
        for _ in 0..2 * 2 {
            samples.extend_from_slice(&[0.0, 1.0, 0.0, 1.0]);
        }
        let inputs = LayoutInputs {
            assets: vec![lumicraft_core::LayoutNodeAsset {
                node_id: 2,
                width: 2,
                height: 2,
                samples,
            }],
            masks: Vec::new(),
        };
        let bytes = render_frozen_row(&r, &inputs).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    }
}

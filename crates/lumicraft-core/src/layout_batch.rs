//! V3-23 · 逐张套版草稿。
//!
//! 分工：本模块只定义「一组照片按单框模板逐张套版」的可编辑草稿：稳定行 ID 与
//! 照片 ID 分离，逐行的取景/题签覆盖、排除与顺序，以及整批撤销的边界。
//! 不读文件、不读 EXIF、不碰存档（在 service 层）。
//!
//! 口径（设计 §5、审阅 R2）：
//! - 行 ID 是稳定身份，贯穿清单/派工/发布/结算/重试；同一照片的两个修法或同名
//!   照片占两行，照片身份只用于来源核验，不作为行键。
//! - 草稿里可以排除不可用项、微调取景、覆盖题签；确认后冻结成清单，草稿改动不
//!   影响已提交队列。整批撤销只作用于排版草稿，不动原片/修法/组图/已导出文件。

#![allow(clippy::too_many_lines)]

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::photo_layout::{
    FrameFraming, LayoutDocument, LayoutNodeKind, PendingPhoto, PhotoBinding,
};

/// 一行套版的确切来源与逐行微调。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutBatchRow {
    /// 稳定行 ID（与照片 ID 分离，贯穿出片全流程）。
    pub row_id: String,
    /// 来源照片身份（用于核验，不作为行键）。
    pub content_id: String,
    pub variant_id: String,
    pub revision: u64,
    pub display_name: String,
    /// V4-20：带入时冻结的选片条目身份（同一原片两个修法/同名不同文件各自定位）。
    #[serde(default)]
    pub item_id: String,
    /// V4-20：带入时的来源工作区条目身份（核验与重连用）。
    #[serde(default)]
    pub source_photo_id: String,
    /// 冻结的照片绑定；`None` 表示来源不可用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<PhotoBinding>,
    /// 该行是否可用（失联/无法绑定时为 false，附原因）。
    pub usable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 逐行取景微调（覆盖模板默认）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<FrameFraming>,
    /// 逐行题签手动覆盖：字段类别 → 文本。
    #[serde(default)]
    pub caption_overrides: Vec<(String, String)>,
    /// V4-20：最近一次「生成作品」回填的作品 ID（空表示尚未生成）。
    #[serde(default)]
    pub work_asset_id: String,
}

impl LayoutBatchRow {
    /// 建一行：默认可用，绑定未设。
    #[must_use]
    pub fn new(
        row_id: String,
        content_id: String,
        variant_id: String,
        revision: u64,
        display_name: String,
    ) -> Self {
        Self {
            row_id,
            content_id,
            variant_id,
            revision,
            display_name,
            item_id: String::new(),
            source_photo_id: String::new(),
            binding: None,
            usable: true,
            reason: None,
            framing: None,
            caption_overrides: Vec::new(),
            work_asset_id: String::new(),
        }
    }

    /// 标记不可用并记录原因；清空绑定防止误用。
    pub fn mark_unusable(&mut self, reason: String) {
        self.usable = false;
        self.reason = Some(reason);
        self.binding = None;
    }

    /// 稳定行键：出片清单、派工、发布与结算都以此为准。
    #[must_use]
    pub fn identity(&self) -> &str {
        &self.row_id
    }
}

/// 一份逐张套版草稿。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutBatchDraft {
    pub draft_id: String,
    /// 采用的单照片框模板修订。
    pub template_id: String,
    pub template_revision: u64,
    /// 来源范围（组图/选片），仅记录，确认时逐行核验。
    pub scope: String,
    /// 有序行列表；顺序即出片顺序。
    pub rows: Vec<LayoutBatchRow>,
    /// 被排除的行 ID（不删除，便于整批撤销与恢复）。
    #[serde(default)]
    pub excluded: Vec<String>,
    /// V4-20：草稿修订（保存/更新按期望修订条件写，确认时核对）。
    #[serde(default)]
    pub revision: u64,
    /// V4-20：模板确认修订的快照；模板后续改动不影响既有草稿。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_snapshot: Option<LayoutDocument>,
    /// V4-20：历次「生成作品」创建记录（整批撤回以该次创建为单位）。
    #[serde(default)]
    pub creations: Vec<LayoutBatchCreation>,
}

/// 一次创建中一行与生成作品的映射。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutBatchCreationRow {
    pub row_id: String,
    pub work_asset_id: String,
    /// 生成时作品的起始修订（之后大于此值即有独立编辑）。
    pub work_revision: u64,
}

/// 一次「生成作品」的创建记录（重试或丢回执按草稿修订与纳入行身份查回原作品）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutBatchCreation {
    pub creation_id: String,
    /// 提交时的草稿修订。
    pub draft_revision: u64,
    /// 提交时请求的纳入行 ID（丢回执重试按此核对同一提交）。
    #[serde(default)]
    pub submitted_rows: Vec<String>,
    pub rows: Vec<LayoutBatchCreationRow>,
}

impl LayoutBatchDraft {
    #[must_use]
    pub fn new(
        draft_id: String,
        template_id: String,
        template_revision: u64,
        scope: String,
    ) -> Self {
        Self {
            draft_id,
            template_id,
            template_revision,
            scope,
            rows: Vec::new(),
            excluded: Vec::new(),
            revision: 0,
            template_snapshot: None,
            creations: Vec::new(),
        }
    }

    fn next_row_id(&self) -> String {
        // 行 ID 稳定且不随行数/排除变化重复：取第一个未被占用的序号。
        let mut index = self.rows.len();
        loop {
            let candidate = format!("{}:r{}", self.draft_id, index);
            if !self.rows.iter().any(|row| row.row_id == candidate) {
                return candidate;
            }
            index += 1;
        }
    }

    /// 从待放栏逐条加入一行；行 ID 独立于内容身份分配。
    pub fn add_from_pending(
        &mut self,
        photo: &PendingPhoto,
        binding: Option<PhotoBinding>,
    ) -> String {
        let row_id = self.next_row_id();
        let mut row = LayoutBatchRow::new(
            row_id.clone(),
            photo.content_id.clone(),
            photo.variant_id.clone(),
            photo.revision,
            photo.display_name.clone(),
        );
        row.item_id.clone_from(&photo.item_id);
        row.source_photo_id.clone_from(&photo.source_photo_id);
        row.binding = binding;
        self.rows.push(row);
        row_id
    }

    /// 排除一行（可恢复）。
    pub fn exclude(&mut self, row_id: &str) -> bool {
        if self.rows.iter().any(|r| r.row_id == row_id)
            && !self.excluded.iter().any(|id| id == row_id)
        {
            self.excluded.push(row_id.to_string());
            true
        } else {
            false
        }
    }

    /// 恢复被排除的一行。
    pub fn restore(&mut self, row_id: &str) -> bool {
        if let Some(pos) = self.excluded.iter().position(|id| id == row_id) {
            self.excluded.remove(pos);
            true
        } else {
            false
        }
    }

    /// 按行 ID 找行。
    #[must_use]
    pub fn row(&self, row_id: &str) -> Option<&LayoutBatchRow> {
        self.rows.iter().find(|r| r.row_id == row_id)
    }

    /// 按行 ID 找可变行。
    pub fn row_mut(&mut self, row_id: &str) -> Option<&mut LayoutBatchRow> {
        self.rows.iter_mut().find(|r| r.row_id == row_id)
    }

    /// 确认输出用的行列表：按顺序、排除不可用与被排除项，只保留有绑定的行。
    /// 返回 (行 ID, 内容身份, 绑定) 供清单冻结；照片身份只用于核验。
    #[must_use]
    pub fn confirmable_rows(&self) -> Vec<(String, String, PhotoBinding)> {
        let excluded: BTreeSet<&str> = self.excluded.iter().map(String::as_str).collect();
        self.rows
            .iter()
            .filter(|r| r.usable && !excluded.contains(r.row_id.as_str()))
            .filter_map(|r| {
                r.binding
                    .clone()
                    .map(|b| (r.row_id.clone(), r.content_id.clone(), b))
            })
            .collect()
    }

    /// 全部行 ID（含不可用与排除），供结算保留占位与原因。
    #[must_use]
    pub fn all_row_ids(&self) -> Vec<String> {
        self.rows.iter().map(|r| r.row_id.clone()).collect()
    }
}

/// V4-20 · 模板中可填照片框的数量（空占位框）；逐张套版只接受恰好 1 个的模板。
#[must_use]
pub fn fillable_frame_count(document: &LayoutDocument) -> usize {
    fn walk(node: &crate::LayoutNode) -> usize {
        let mut count = usize::from(matches!(
            &node.kind,
            LayoutNodeKind::Frame { binding: None, .. }
        ));
        for child in &node.children {
            count += walk(child);
        }
        count
    }
    walk(&document.root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(cid: &str) -> PhotoBinding {
        PhotoBinding {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 1,
            crop_width: 100,
            crop_height: 100,
            input_interpretation: "100:100".to_string(),
            imaging_deps: "d".to_string(),
        }
    }

    fn pending(cid: &str) -> PendingPhoto {
        PendingPhoto {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 1,
            display_name: "a.jpg".to_string(),
            ..PendingPhoto::default()
        }
    }

    #[test]
    fn same_photo_two_versions_get_distinct_rows() {
        let mut draft = LayoutBatchDraft::new("b1".into(), "tpl".into(), 1, "set".into());
        let mut p = pending("same-cid");
        p.variant_id = "v1".into();
        let r1 = draft.add_from_pending(&p, Some(binding("same-cid")));
        p.variant_id = "v2".into();
        let r2 = draft.add_from_pending(&p, Some(binding("same-cid")));
        assert_ne!(r1, r2, "同一照片两个修法占两行");
        assert_eq!(draft.rows.len(), 2);
        assert_eq!(draft.confirmable_rows().len(), 2);
    }

    #[test]
    fn excluded_and_unusable_rows_are_not_confirmable() {
        let mut draft = LayoutBatchDraft::new("b2".into(), "tpl".into(), 1, "set".into());
        let r1 = draft.add_from_pending(&pending("a"), Some(binding("a")));
        let r2 = draft.add_from_pending(&pending("b"), Some(binding("b")));
        let r3 = draft.add_from_pending(&pending("c"), None);
        draft.row_mut(&r3).unwrap().mark_unusable("missing".into());
        assert!(draft.exclude(&r1));
        assert!(!draft.exclude(&r1), "重复排除无效");
        let confirmable = draft.confirmable_rows();
        assert_eq!(confirmable.len(), 1);
        assert_eq!(confirmable[0].0, r2);
        assert_eq!(draft.all_row_ids().len(), 3, "结算保留所有行占位");
        assert!(draft.restore(&r1));
        assert_eq!(draft.confirmable_rows().len(), 2);
    }

    #[test]
    fn row_identity_is_stable_across_edits() {
        let mut draft = LayoutBatchDraft::new("b3".into(), "tpl".into(), 1, "set".into());
        let r1 = draft.add_from_pending(&pending("a"), Some(binding("a")));
        let before = draft.row(&r1).unwrap().identity().to_string();
        draft.row_mut(&r1).unwrap().framing = Some(FrameFraming::default());
        draft
            .row_mut(&r1)
            .unwrap()
            .caption_overrides
            .push(("iso".into(), "400".into()));
        assert_eq!(draft.row(&r1).unwrap().identity(), before);
    }

    #[test]
    fn single_fillable_frame_count_and_stable_row_ids() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(crate::LayoutNode {
            node_id: 2,
            name: "框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: crate::FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: crate::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        assert_eq!(fillable_frame_count(&doc), 1);
        doc.root.children.push(crate::LayoutNode {
            node_id: 3,
            name: "文字".to_string(),
            kind: LayoutNodeKind::Shape(crate::ShapeContent::default()),
            transform: crate::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        assert_eq!(fillable_frame_count(&doc), 1, "非画框节点不计入");
        doc.root.children.push(crate::LayoutNode {
            node_id: 4,
            name: "框二".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: crate::FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: crate::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        assert_eq!(
            fillable_frame_count(&doc),
            2,
            "两个可填框不接受为逐张套版模板"
        );

        let mut draft = LayoutBatchDraft::new("b5".into(), "tpl".into(), 1, "set".into());
        let mut first = pending("a");
        first.item_id = "item-1".into();
        first.source_photo_id = "photo-1".into();
        let r1 = draft.add_from_pending(&first, Some(binding("a")));
        let row = draft.row(&r1).unwrap();
        assert_eq!(row.item_id, "item-1");
        assert_eq!(row.source_photo_id, "photo-1");
        let r2 = draft.add_from_pending(&pending("b"), Some(binding("b")));
        assert_ne!(r1, r2);
    }

    #[test]
    fn draft_order_is_preserved() {
        let mut draft = LayoutBatchDraft::new("b4".into(), "tpl".into(), 1, "set".into());
        let ids: Vec<String> = ["a", "b", "c"]
            .iter()
            .map(|cid| draft.add_from_pending(&pending(cid), Some(binding(cid))))
            .collect();
        assert_eq!(draft.all_row_ids(), ids);
        let confirmable: Vec<String> = draft.confirmable_rows().into_iter().map(|r| r.0).collect();
        assert_eq!(confirmable, ids, "确认顺序与组序一致");
    }
}

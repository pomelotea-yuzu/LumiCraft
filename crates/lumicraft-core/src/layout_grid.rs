//! V3-24 · 网格排布：按稳定待放项身份首建网格、重排与失联格恢复。
//!
//! 分工：本模块只做「按确认的行列、边距、间距编辑 `LayoutDocument` 的画框几何与
//! 绑定」，不碰存档、不读像素、不解来源。几何用设计像素，整份文档在出口校验。
//!
//! 口径（设计 §1）：
//! - 首建网格按从左到右、从上到下给待放项分格；未核验或失联的项保留空框，用
//!   `item_id` 关联，后续项仍按原序号落到后续格，不因失联项提前。
//! - 待放栏中超出容量的项留在栏内；也可按空框建立（无来源）。
//! - 重排按选中同级、未锁定照片框的中心纵坐标、横坐标与稳定层序依次落格；
//!   保留框 ID、来源、取景、样式和层序，归位时重置外框角度。
//! - 每个操作是调用方的一次确认；校验失败时调用方丢弃副本即可 fail closed。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    reason = "网格几何在设计像素安全域内换算，集中在此纯数据模块"
)]

use serde::{Deserialize, Serialize};

use crate::{
    FrameFraming, FrameTransform, LayoutDocument, LayoutDocumentError, LayoutNode, LayoutNodeKind,
    PhotoBinding, ROOT_NODE_ID,
};

/// 网格几何：行列、画布边距与格间距（设计像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GridSpec {
    pub rows: u32,
    pub columns: u32,
    pub margin: u32,
    pub gutter: u32,
}

impl GridSpec {
    fn cell_count(&self) -> Option<u64> {
        u64::from(self.rows).checked_mul(u64::from(self.columns))
    }

    fn validate(&self) -> Result<(), LayoutDocumentError> {
        if self.rows == 0
            || self.columns == 0
            || self
                .cell_count()
                .is_none_or(|n| n > crate::MAX_SLICE_CELLS as u64)
        {
            return Err(LayoutDocumentError::Slice);
        }
        Ok(())
    }
}

/// 一次网格构建的结果，供上层记账与提示。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GridBuildReport {
    /// 新建画框节点 ID（按落格次序，含空框）。
    pub frame_ids: Vec<u64>,
    /// 因来源未核验/失联而留空的格序号（0-based 格位）。
    pub empty_slots: Vec<usize>,
    /// 容量外留在待放栏的项数。
    pub overflow: usize,
}

fn next_node_id(doc: &LayoutDocument) -> u64 {
    fn walk(node: &LayoutNode, max: &mut u64) {
        *max = (*max).max(node.node_id);
        for child in &node.children {
            walk(child, max);
        }
    }
    let mut max = ROOT_NODE_ID;
    walk(&doc.root, &mut max);
    max + 1
}

fn empty_frame(node_id: u64, transform: FrameTransform) -> LayoutNode {
    LayoutNode {
        node_id,
        name: format!("照片框 {node_id}"),
        kind: LayoutNodeKind::Frame {
            framing: FrameFraming::default(),
            border: crate::FrameBorder::default(),
            binding: None,
            mask: None,
        },
        transform,
        visible: true,
        locked: false,
        children: Vec::new(),
    }
}

/// 计算第 `index` 个格位的画框矩形（设计像素）。
fn slot_transform(
    spec: &GridSpec,
    canvas: (u32, u32),
    index: usize,
) -> Result<FrameTransform, LayoutDocumentError> {
    let cells = spec.cell_count().ok_or(LayoutDocumentError::Slice)? as usize;
    if index >= cells {
        return Err(LayoutDocumentError::Slice);
    }
    let (cw, ch) = canvas;
    let inner_w = cw.saturating_sub(2 * spec.margin);
    let inner_h = ch.saturating_sub(2 * spec.margin);
    let avail_w = inner_w.saturating_sub(spec.gutter * (spec.columns - 1));
    let avail_h = inner_h.saturating_sub(spec.gutter * (spec.rows - 1));
    if avail_w == 0 || avail_h == 0 {
        return Err(LayoutDocumentError::Slice);
    }
    let cell_w = avail_w / spec.columns;
    let cell_h = avail_h / spec.rows;
    if cell_w == 0 || cell_h == 0 {
        return Err(LayoutDocumentError::Slice);
    }
    let row = (index / spec.columns as usize) as u32;
    let col = (index % spec.columns as usize) as u32;
    let x = spec.margin + col * (cell_w + spec.gutter);
    let y = spec.margin + row * (cell_h + spec.gutter);
    Ok(FrameTransform {
        x: x.cast_signed(),
        y: y.cast_signed(),
        width: cell_w,
        height: cell_h,
        ..FrameTransform::default()
    })
}

/// 首建网格：把待放栏按确认顺序分格，未核验项留空框并以 `item_id` 关联。
///
/// `bindings` 与 `pending` 等长、逐项对应：已核验且能解析确切修订的项给出
/// `Some(binding)`，否则 `None` 并由 `reason` 标明原因。放入的项从待放栏移除；
/// 留空与容量外的项留在待放栏，供后续恢复或替换。
///
/// # Errors
/// 几何非法、待放栏越界或文档校验失败时返回稳定诊断码。
#[allow(clippy::too_many_arguments)]
pub fn build_grid(
    document: &mut LayoutDocument,
    spec: &GridSpec,
    bindings: &[Option<PhotoBinding>],
    reasons: &[String],
) -> Result<GridBuildReport, LayoutDocumentError> {
    spec.validate()?;
    let cells = spec.cell_count().ok_or(LayoutDocumentError::Slice)? as usize;
    let pending = document.pending.clone();
    if bindings.len() != pending.len() || reasons.len() != pending.len() {
        return Err(LayoutDocumentError::Pending);
    }
    let base_id = next_node_id(document);
    let mut frame_ids = Vec::with_capacity(cells);
    let mut empty_slots = Vec::new();
    let mut placed = vec![false; pending.len()];

    // 先按格位建立全部画框；有待放项且已核验的填入绑定。节点 ID 从基数递增。
    for (index, node_id) in (0..cells).zip(base_id..) {
        let transform =
            slot_transform(spec, (document.canvas_width, document.canvas_height), index)?;
        let mut frame = empty_frame(node_id, transform);
        if let Some(photo) = pending.get(index) {
            if !photo.verified {
                // 未核验：留空框，原因留在待放项；后续项继续按原序号落到后续格。
                empty_slots.push(index);
            } else if let Some(binding) = bindings[index].as_ref() {
                if let LayoutNodeKind::Frame { binding: slot, .. } = &mut frame.kind {
                    *slot = Some(binding.clone());
                }
                placed[index] = true;
            } else {
                empty_slots.push(index);
            }
        } else {
            empty_slots.push(index);
        }
        frame_ids.push(frame.node_id);
        document.root.children.push(frame);
    }

    // 移除已放入的待放项（从后往前，避免索引漂移）；留空与容量外项保留。
    for i in (0..pending.len()).rev() {
        if placed[i] {
            document.pending.remove(i);
        }
    }
    let overflow = document
        .pending
        .len()
        .saturating_sub(cells.saturating_sub(placed.len()));
    document.validate()?;
    Ok(GridBuildReport {
        frame_ids,
        empty_slots,
        overflow,
    })
}

/// 重排：把选中、未锁定的照片框按中心纵坐标、横坐标、稳定层序依次落到本作品的
/// 画框几何槽位。只改这些框的外框位置/尺寸，保留 ID、来源、取景、样式、层序，
/// 归位时把外框角度与翻转复位。
///
/// `slot_transforms` 由调用方按当前网格几何生成并与目标框一一对应。
///
/// # Errors
/// 目标不存在、非画框、锁定或文档校验失败时返回稳定诊断码。
pub fn rearrange_frames(
    document: &mut LayoutDocument,
    node_ids: &[u64],
    slot_transforms: &[FrameTransform],
) -> Result<(), LayoutDocumentError> {
    if node_ids.len() != slot_transforms.len() {
        return Err(LayoutDocumentError::FrameNotFound);
    }
    // 解析目标节点的可变引用顺序：先按中心 y、x、稳定层序排序。
    let mut order: Vec<(u64, i64, i64, usize)> = Vec::with_capacity(node_ids.len());
    for (layer, &id) in node_ids.iter().enumerate() {
        let node =
            find_node_mut(&mut document.root, id).ok_or(LayoutDocumentError::FrameNotFound)?;
        if !node.kind.is_frame() || node.locked {
            return Err(LayoutDocumentError::FrameNotFound);
        }
        let t = &node.transform;
        let cy = i64::from(t.y) + i64::from(t.height) / 2;
        let cx = i64::from(t.x) + i64::from(t.width) / 2;
        order.push((id, cy, cx, layer));
    }
    order.sort_by_key(|&(_, cy, cx, layer)| (cy, cx, layer));

    for (slot, (id, _, _, _)) in slot_transforms.iter().zip(order.iter()) {
        let node =
            find_node_mut(&mut document.root, *id).ok_or(LayoutDocumentError::FrameNotFound)?;
        node.transform.x = slot.x;
        node.transform.y = slot.y;
        node.transform.width = slot.width;
        node.transform.height = slot.height;
        node.transform.angle_millideg = 0;
        node.transform.flip_h = false;
        node.transform.flip_v = false;
    }
    document.validate()
}

fn find_node_mut(node: &mut LayoutNode, target: u64) -> Option<&mut LayoutNode> {
    if node.node_id == target {
        return Some(node);
    }
    for child in &mut node.children {
        if let Some(found) = find_node_mut(child, target) {
            return Some(found);
        }
    }
    None
}

/// 从待放项恢复一个空框：把已解析的确切绑定填回框，并移除对应待放项。
///
/// `pending_identity` 用 [`PendingPhoto::identity_key`] 匹配；框必须为空。
///
/// # Errors
/// 待放项未找到、框不存在/已占用或文档非法时返回稳定诊断码。
pub fn restore_empty_frame(
    document: &mut LayoutDocument,
    frame_id: u64,
    pending_identity: &str,
    binding: PhotoBinding,
) -> Result<(), LayoutDocumentError> {
    let index = document
        .pending
        .iter()
        .position(|p| p.identity_key() == pending_identity)
        .ok_or(LayoutDocumentError::Pending)?;
    let node =
        find_node_mut(&mut document.root, frame_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    if let LayoutNodeKind::Frame { binding: slot, .. } = &mut node.kind {
        if slot.is_some() {
            return Err(LayoutDocumentError::FrameOccupied);
        }
        *slot = Some(binding);
    }
    document.pending.remove(index);
    document.validate()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PendingPhoto;

    fn binding(cid: &str) -> PhotoBinding {
        PhotoBinding {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 3,
            crop_width: 600,
            crop_height: 400,
            input_interpretation: "600:400".to_string(),
            imaging_deps: "d".to_string(),
        }
    }

    fn pending(item: &str, cid: &str, verified: bool) -> PendingPhoto {
        PendingPhoto {
            item_id: item.to_string(),
            content_id: cid.to_string(),
            display_name: item.to_string(),
            verified,
            ..PendingPhoto::default()
        }
    }

    #[test]
    fn grid_fills_frames_left_to_right_top_to_bottom() {
        let mut doc = LayoutDocument::blank(1000, 800);
        doc.pending = vec![
            pending("a", "ca", true),
            pending("b", "cb", true),
            pending("c", "cc", true),
        ];
        let binds = vec![
            Some(binding("ca")),
            Some(binding("cb")),
            Some(binding("cc")),
        ];
        let reasons = vec![String::new(); 3];
        let spec = GridSpec {
            rows: 2,
            columns: 2,
            margin: 10,
            gutter: 5,
        };
        let report = build_grid(&mut doc, &spec, &binds, &reasons).unwrap();
        assert_eq!(report.frame_ids.len(), 4);
        assert_eq!(doc.pending.len(), 0, "已放入的项从待放栏移除");
        assert_eq!(doc.root.children.len(), 4);
        // 首行两个框（index 0/1）x 随列递增；第 3 行（index 2）y 更大。
        assert_eq!(doc.root.children[0].transform.x, 10);
        assert!(doc.root.children[1].transform.x > doc.root.children[0].transform.x);
        assert!(doc.root.children[2].transform.y > doc.root.children[0].transform.y);
        assert_eq!(doc.root.children[2].transform.x, 10, "行首列回到 margin");
        assert!(report.empty_slots.contains(&3), "多余的一格留空");
    }

    #[test]
    fn unverified_item_keeps_empty_slot_and_later_items_keep_position() {
        let mut doc = LayoutDocument::blank(1000, 800);
        doc.pending = vec![
            pending("a", "ca", true),
            pending("b", "cb", false), // 未核验，留空
            pending("c", "cc", true),
        ];
        let binds = vec![Some(binding("ca")), None, Some(binding("cc"))];
        let reasons = vec![
            String::new(),
            "pending.unverified".to_string(),
            String::new(),
        ];
        let spec = GridSpec {
            rows: 1,
            columns: 3,
            margin: 0,
            gutter: 0,
        };
        let report = build_grid(&mut doc, &spec, &binds, &reasons).unwrap();
        assert_eq!(report.empty_slots, vec![1], "失联格在中间，后续项不被提前");
        assert_eq!(doc.pending.len(), 1, "未核验项留在待放栏");
        assert_eq!(doc.pending[0].item_id, "b");
        // 第 3 格填入 c 的绑定，位置不提前。
        match &doc.root.children[2].kind {
            LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => assert_eq!(b.content_id, "cc"),
            _ => panic!("第三格应填入 c"),
        }
    }

    #[test]
    fn overflow_items_stay_in_pending() {
        let mut doc = LayoutDocument::blank(1000, 800);
        doc.pending = (0..5)
            .map(|i| pending(&format!("p{i}"), &format!("c{i}"), true))
            .collect();
        let binds = (0..5)
            .map(|i| Some(binding(&format!("c{i}"))))
            .collect::<Vec<_>>();
        let reasons = vec![String::new(); 5];
        let spec = GridSpec {
            rows: 1,
            columns: 2,
            margin: 0,
            gutter: 0,
        };
        let report = build_grid(&mut doc, &spec, &binds, &reasons).unwrap();
        assert_eq!(doc.pending.len(), 3, "容量外留在待放栏");
        assert_eq!(report.overflow, 3, "未放入的 3 项都是容量外");
    }

    #[test]
    fn rearrange_sorts_by_center_and_resets_angle() {
        let mut doc = LayoutDocument::blank(1000, 800);
        spec_grid_frames(&mut doc, 3);
        // 让层序与中心序相反：节点 2 放到下排，节点 4 放到上排。
        doc.root.children[0].transform.y = 600;
        doc.root.children[0].transform.angle_millideg = 45000;
        doc.root.children[0].transform.flip_h = true;
        let ids = vec![2, 3, 4];
        let slots = vec![
            FrameTransform {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
                ..FrameTransform::default()
            },
            FrameTransform {
                x: 100,
                y: 0,
                width: 100,
                height: 100,
                ..FrameTransform::default()
            },
            FrameTransform {
                x: 200,
                y: 0,
                width: 100,
                height: 100,
                ..FrameTransform::default()
            },
        ];
        rearrange_frames(&mut doc, &ids, &slots).unwrap();
        // 中心最靠上的两个框（节点 3 x=300、节点 4 x=400）先落槽，节点 2（y=600）落末槽。
        // 排序 [3,4,2] → 节点 4 拿到第二槽 x=100，节点 2 拿到 x=200 且角度复位。
        assert_eq!(doc.root.children[2].transform.x, 100);
        assert_eq!(doc.root.children[0].transform.x, 200, "下排框落到末槽");
        assert_eq!(
            doc.root.children[0].transform.angle_millideg, 0,
            "归位重置角度"
        );
        assert!(!doc.root.children[0].transform.flip_h);
    }

    #[test]
    fn restore_empty_frame_refills_and_consumes_pending() {
        let mut doc = LayoutDocument::blank(1000, 800);
        doc.pending = vec![pending("a", "ca", false)];
        let spec = GridSpec {
            rows: 1,
            columns: 1,
            margin: 0,
            gutter: 0,
        };
        let report = build_grid(
            &mut doc,
            &spec,
            &[None],
            &["pending.unverified".to_string()],
        )
        .unwrap();
        assert_eq!(doc.pending.len(), 1);
        restore_empty_frame(&mut doc, report.frame_ids[0], "a", binding("ca-resolved")).unwrap();
        assert_eq!(doc.pending.len(), 0);
        match &doc.root.children[0].kind {
            LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => assert_eq!(b.content_id, "ca-resolved"),
            _ => panic!("空框应被填回"),
        }
        // 重复恢复：待放项已消费，按未找到拒绝。
        assert_eq!(
            restore_empty_frame(&mut doc, report.frame_ids[0], "a", binding("ca")),
            Err(LayoutDocumentError::Pending)
        );
    }

    fn spec_grid_frames(doc: &mut LayoutDocument, n: u64) {
        let mut id = 2;
        while id < 2 + n {
            doc.root.children.push(empty_frame(
                id,
                FrameTransform {
                    x: (id as i32) * 100,
                    y: 0,
                    width: 100,
                    height: 100,
                    ..FrameTransform::default()
                },
            ));
            id += 1;
        }
        doc.validate().unwrap();
    }
}

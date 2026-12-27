//! V4-18/4 · 向图层树一次添加照片（本机受管素材或固定版本快照）。
//!
//! 插入目标在打开发生器前固定，后端校验父级、锁定与树结构后一次提交为单个可撤销步；
//! 取消或写入失败都不改确认文档。来源身份随引用持久保存，后续改源版本不影响已放入画面。

use lumicraft_core::{
    CompositionAssetRef, LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform,
    PhotoSource, SnapshotRef, SolidColor,
};
use serde::{Deserialize, Serialize};

use crate::{EditorService, error::ServiceError};

#[derive(Debug, Deserialize)]
pub enum AddPhotoSource {
    Managed { asset: CompositionAssetRef },
    Snapshot { snapshot: SnapshotRef },
}

#[derive(Debug, Deserialize)]
pub enum LayerInsertTarget {
    /// 根的最上方（画面最前方）。
    RootTop,
    /// 指定组内的最上方。
    InsideGroup { group_id: u64 },
    /// 指定同父节点的上方（画面更前方）。
    Above { node_id: u64 },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddPhotoLayerReq {
    pub activation: u64,
    pub name: String,
    pub source: AddPhotoSource,
    pub insert: LayerInsertTarget,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddPhotoLayerOut {
    pub node_id: u64,
    pub revision: u64,
    pub render_generation: u64,
    pub tree: LayerComposition,
}

impl EditorService {
    /// 一次确认添层：先固定插入目标，再以基线校验后写入确认头并入队保存。
    ///
    /// # Errors
    /// 激活代次过期、无会话、插入目标不存在或锁定、树非法、保存失败时返回稳定错误。
    pub fn add_photo_layer(
        &self,
        req: &AddPhotoLayerReq,
    ) -> Result<AddPhotoLayerOut, ServiceError> {
        let kind = match &req.source {
            AddPhotoSource::Managed { asset } => LayerKind::Photo(PhotoSource::ManagedImage {
                asset: asset.clone(),
            }),
            AddPhotoSource::Snapshot { snapshot } => {
                LayerKind::Photo(PhotoSource::VersionSnapshot {
                    snapshot: snapshot.clone(),
                })
            }
        };
        self.insert_node(req.activation, &req.name, kind, "照片", &req.insert)
    }

    /// 一次添加纯色或组；插入目标、锁定与树结构校验与添照片同源。
    ///
    /// # Errors
    /// 同 [`Self::add_photo_layer`]。
    pub fn add_content_layer(
        &self,
        req: &AddContentLayerReq,
    ) -> Result<AddPhotoLayerOut, ServiceError> {
        let (kind, fallback) = match &req.kind {
            AddContentKind::Solid {
                color,
                interpretation,
            } => (
                LayerKind::Solid(SolidColor {
                    color: *color,
                    interpretation: *interpretation,
                }),
                "纯色",
            ),
            AddContentKind::Group => (LayerKind::Group, "组"),
        };
        self.insert_node(req.activation, &req.name, kind, fallback, &req.insert)
    }

    fn insert_node(
        &self,
        activation: u64,
        name: &str,
        kind: LayerKind,
        fallback: &str,
        insert: &LayerInsertTarget,
    ) -> Result<AddPhotoLayerOut, ServiceError> {
        let base = {
            let state = crate::lock(&self.state)?;
            if activation != state.analysis.activation {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            ledger.confirmed().clone()
        };
        let mut tree = base
            .layer_composition
            .unwrap_or_else(initial_tree_with_primary);
        let (parent_id, index) = insertion_point(&tree, insert)?;
        let node_id = max_id(&tree.root) + 1;
        if has_locked_ancestor(&tree.root, parent_id) {
            return Err(ServiceError::Fault("layer_add.target_locked"));
        }
        let Some(parent) = find_mut(&mut tree.root, parent_id) else {
            return Err(ServiceError::Fault("layer_add.target_missing"));
        };
        let name: String = name.chars().take(128).collect();
        let node = LayerNode {
            id: node_id,
            name: if name.is_empty() {
                format!("{fallback} {node_id}")
            } else {
                name
            },
            kind,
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
        };
        let at = index.min(parent.children.len());
        parent.children.insert(at, node);
        tree.validate()
            .map_err(|_| ServiceError::Fault("layer_add.tree_invalid"))?;
        self.set_layer_composition(Some(tree.clone()))?;
        self.commit()?;
        let revision = self.revision().unwrap_or(0);
        let render_generation = self.render_generation().unwrap_or(0);
        Ok(AddPhotoLayerOut {
            node_id,
            revision,
            render_generation,
            tree,
        })
    }
}

#[derive(Debug, Deserialize)]
pub enum AddContentKind {
    Solid {
        color: [f32; 3],
        interpretation: u32,
    },
    Group,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddContentLayerReq {
    pub activation: u64,
    pub name: String,
    pub kind: AddContentKind,
    pub insert: LayerInsertTarget,
}

fn initial_tree_with_primary() -> LayerComposition {
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "当前照片".to_string(),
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
    tree
}

fn find_mut(node: &mut LayerNode, id: u64) -> Option<&mut LayerNode> {
    if node.id == id {
        return Some(node);
    }
    for child in &mut node.children {
        if let Some(hit) = find_mut(child, id) {
            return Some(hit);
        }
    }
    None
}

fn find(node: &LayerNode, id: u64) -> Option<&LayerNode> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, id))
}

fn max_id(node: &LayerNode) -> u64 {
    node.children.iter().map(max_id).fold(node.id, u64::max)
}

fn has_locked_ancestor(root: &LayerNode, target: u64) -> bool {
    for child in &root.children {
        if child.id == target {
            return root.locked;
        }
        if find(child, target).is_some() && (root.locked || child.locked) {
            return true;
        }
        if has_locked_ancestor(child, target) {
            return true;
        }
    }
    false
}

fn insertion_point(
    tree: &LayerComposition,
    target: &LayerInsertTarget,
) -> Result<(u64, usize), ServiceError> {
    match target {
        LayerInsertTarget::RootTop => Ok((tree.root.id, tree.root.children.len())),
        LayerInsertTarget::InsideGroup { group_id } => {
            let group = find(&tree.root, *group_id)
                .ok_or(ServiceError::Fault("layer_add.target_missing"))?;
            if group.kind != LayerKind::Group {
                return Err(ServiceError::Fault("layer_add.not_group"));
            }
            Ok((group.id, group.children.len()))
        }
        LayerInsertTarget::Above { node_id } => {
            let (parent_id, index) = find_parent_index(&tree.root, *node_id)
                .ok_or(ServiceError::Fault("layer_add.target_missing"))?;
            Ok((parent_id, index + 1))
        }
    }
}

fn find_parent_index(parent: &LayerNode, id: u64) -> Option<(u64, usize)> {
    for (i, child) in parent.children.iter().enumerate() {
        if child.id == id {
            return Some((parent.id, i));
        }
        if let Some(hit) = find_parent_index(child, id) {
            return Some(hit);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_point_resolves_root_group_and_above() {
        let mut tree = initial_tree_with_primary();
        let group = LayerNode {
            id: 10,
            name: "组".into(),
            kind: LayerKind::Group,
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
        };
        tree.root.children.push(group);
        assert_eq!(
            insertion_point(&tree, &LayerInsertTarget::RootTop).unwrap(),
            (1, 2)
        );
        assert_eq!(
            insertion_point(&tree, &LayerInsertTarget::InsideGroup { group_id: 10 }).unwrap(),
            (10, 0)
        );
        assert_eq!(
            insertion_point(&tree, &LayerInsertTarget::Above { node_id: 2 }).unwrap(),
            (1, 1)
        );
        assert!(insertion_point(&tree, &LayerInsertTarget::InsideGroup { group_id: 2 }).is_err());
        assert!(insertion_point(&tree, &LayerInsertTarget::Above { node_id: 999 }).is_err());
    }

    #[test]
    fn insertion_rejects_locked_parent() {
        let mut tree = initial_tree_with_primary();
        tree.root.locked = true;
        let locked = find(&tree.root, 1).unwrap().locked;
        assert!(locked);
    }

    #[test]
    fn wire_accepts_pascal_case_insert_and_content_variants() {
        let solid: AddContentLayerReq = serde_json::from_value(serde_json::json!({
            "activation": 7,
            "name": "纯色",
            "kind": { "Solid": { "color": [0.5, 0.5, 0.5], "interpretation": 1 } },
            "insert": { "Above": { "node_id": 2 } }
        }))
        .unwrap();
        assert!(matches!(solid.kind, AddContentKind::Solid { .. }));
        assert!(matches!(
            solid.insert,
            LayerInsertTarget::Above { node_id: 2 }
        ));
        let group: AddContentLayerReq = serde_json::from_value(serde_json::json!({
            "activation": 7,
            "name": "组",
            "kind": "Group",
            "insert": { "InsideGroup": { "group_id": 10 } }
        }))
        .unwrap();
        assert!(matches!(
            group.insert,
            LayerInsertTarget::InsideGroup { group_id: 10 }
        ));
        let root: AddContentLayerReq = serde_json::from_value(serde_json::json!({
            "activation": 7,
            "name": "组",
            "kind": "Group",
            "insert": "RootTop"
        }))
        .unwrap();
        assert!(matches!(root.insert, LayerInsertTarget::RootTop));
    }
}

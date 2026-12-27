//! V4-18/13 · 图层级来源诊断：逐节点给出可核验的来源、缺件原因与下一步。
//!
//! 复用正式素材装配与快照回读，不另起身份核验；隐藏层也报告缺件，
//! 渲染仍按缺件阻塞，不把失联素材当透明或全显结果完成出片。

use std::sync::Arc;

use lumicraft_core::{LayerKind, LayerNode, PhotoSource};
use serde::{Deserialize, Serialize};

use crate::{EditorService, error::ServiceError};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerNodeDiagnostic {
    pub node_id: u64,
    pub name: String,
    pub status: String,
    pub reason: String,
    pub next_step: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkLayerSourceReq {
    pub activation: u64,
    pub node_id: u64,
    pub path: String,
    /// false 为同身份重连；true 为显式替换（画面会变化，保留层 ID 与放置）。
    #[serde(default)]
    pub allow_replace: bool,
}

impl EditorService {
    /// 按节点重连受管素材或显式替换：保留层 ID、放置、蒙版与子层。
    ///
    /// # Errors
    /// 激活过期、无会话、节点不存在或不是本机素材、同身份重连内容不符、导入失败。
    pub fn relink_layer_tree_source(&self, req: &RelinkLayerSourceReq) -> Result<(), ServiceError> {
        let mut doc = {
            let state = crate::lock(&self.state)?;
            if req.activation != state.analysis.activation {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            ledger.confirmed().clone()
        };
        let Some(tree) = doc.layer_composition.as_mut() else {
            return Err(ServiceError::Fault("layer_tree.no_tree"));
        };
        let Some(node) = find_mut(&mut tree.root, req.node_id) else {
            return Err(ServiceError::Fault("layer_tree.node_missing"));
        };
        let LayerKind::Photo(PhotoSource::ManagedImage { asset }) = &node.kind else {
            return Err(ServiceError::Fault("layer_relink.not_managed"));
        };
        let previous_id = asset.content_id.clone();
        let new_asset =
            self.import_composition_asset(std::path::Path::new(&req.path), &node.name)?;
        if !req.allow_replace && !previous_id.eq_ignore_ascii_case(&new_asset.content_id) {
            return Err(ServiceError::External(
                lumicraft_core::ExternalError::ContentMismatch.to_string(),
            ));
        }
        node.kind = LayerKind::Photo(PhotoSource::ManagedImage { asset: new_asset });
        self.set_layer_composition(Some(tree.clone()))?;
        self.commit()?;
        Ok(())
    }

    /// 逐节点诊断图层来源与蒙版附件的可用性。
    ///
    /// # Errors
    /// 无会话、provider 不可用或快照不可读时返回稳定错误；单节点缺件记入该行状态。
    pub fn layer_source_diagnostics(&self) -> Result<Vec<LayerNodeDiagnostic>, ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        let Some(tree) = snapshot
            .layer_composition
            .as_ref()
            .filter(|t| t.is_effective())
        else {
            return Ok(Vec::new());
        };
        let provider = self
            .composition_provider
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .ok_or(ServiceError::Fault("layer_tree.provider_unavailable"))?;
        let archive = self.archive_handle();
        let data_dir = archive
            .as_ref()
            .and_then(|a| a.db_path().parent())
            .map(std::path::Path::to_path_buf)
            .ok_or(ServiceError::NoSession)?;
        let mut out = Vec::new();
        walk(
            &tree.root,
            &provider,
            &data_dir,
            archive.as_deref(),
            &mut out,
        );
        Ok(out)
    }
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

fn walk(
    node: &LayerNode,
    provider: &Arc<dyn crate::compositing::CompositionAssetProvider>,
    data_dir: &std::path::Path,
    archive: Option<&crate::archive::Archive>,
    out: &mut Vec<LayerNodeDiagnostic>,
) {
    if node.id != lumicraft_core::ROOT_NODE_ID {
        let mut diagnostic = LayerNodeDiagnostic {
            node_id: node.id,
            name: node.name.clone(),
            status: "ok".to_string(),
            reason: String::new(),
            next_step: String::new(),
        };
        match &node.kind {
            LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
                if let Err(error) =
                    crate::layer_tree::load_node_asset(node.id, asset, provider, archive)
                {
                    diagnostic.status = "missing".to_string();
                    diagnostic.reason.clone_from(&error.stable_code());
                    diagnostic.next_step = "重新定位同名素材，或显式替换该层内容。".to_string();
                }
            }
            LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot }) => {
                if let Err(error) =
                    crate::version_snapshot::load_version_snapshot(data_dir, snapshot)
                {
                    diagnostic.status = "missing".to_string();
                    diagnostic.reason.clone_from(&error.stable_code());
                    diagnostic.next_step =
                        "从本机完整副本恢复固定版本画面，或显式替换。".to_string();
                }
            }
            _ => {}
        }
        if let Some(mask) = node.mask.as_ref()
            && mask.enabled
            && !mask.object_id.is_empty()
            && !mask.object_id.starts_with("builtin:")
        {
            let ok = archive
                .and_then(|a| a.load_range_object(&mask.object_id).ok().flatten())
                .is_some_and(|stored| stored.reference.content_id == mask.content_id);
            if !ok {
                diagnostic.status = "mask_missing".to_string();
                diagnostic.reason = "layer_mask.missing".to_string();
                diagnostic.next_step = "定位到该层蒙版，重选范围或重画覆盖。".to_string();
            }
        }
        out.push(diagnostic);
    }
    for child in &node.children {
        walk(child, provider, data_dir, archive, out);
    }
}

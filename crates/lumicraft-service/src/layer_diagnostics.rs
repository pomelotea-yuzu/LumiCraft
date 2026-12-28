//! V4-18/13 · 图层级来源诊断：逐节点给出可核验的来源、缺件原因与下一步。
//!
//! 复用正式素材装配与快照回读，不另起身份核验；隐藏层也报告缺件，
//! 渲染仍按缺件阻塞，不把失联素材当透明或全显结果完成出片。

use std::sync::Arc;

use lumicraft_core::{LayerKind, LayerNode, PhotoSource};
use serde::{Deserialize, Serialize};

use crate::confirm::{ConfirmContext, ConfirmReceipt};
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

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkLayerSourceReq {
    #[serde(flatten)]
    pub confirm: ConfirmContext,
    pub node_id: u64,
    pub path: String,
    /// false 为同身份重连；true 为显式替换（画面会变化，保留层 ID 与放置）。
    #[serde(default)]
    pub allow_replace: bool,
}

impl EditorService {
    /// 按节点重连受管素材或显式替换：保留层 ID、放置、蒙版与子层。
    /// 导入与解码在锁外完成后，以同一固定身份在写入边界重新核对基线。
    ///
    /// # Errors
    /// 激活/基线过期、无会话、节点不存在或不是本机素材、同身份重连内容不符、导入失败。
    pub fn relink_layer_tree_source(
        &self,
        req: &RelinkLayerSourceReq,
    ) -> Result<ConfirmReceipt, ServiceError> {
        let payload = serde_json::to_string(req).unwrap_or_default();
        if let Some(receipt) = self.find_confirm_replay(&req.confirm, "layer_relink", &payload)? {
            return Ok(receipt);
        }
        let (mut doc, previous_id, node_name) = {
            let state = crate::lock(&self.state)?;
            self.validate_confirm_locked(&state, &req.confirm)?;
            let doc = state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .confirmed()
                .clone();
            let (previous_id, node_name) = {
                let Some(tree) = doc.layer_composition.as_ref() else {
                    return Err(ServiceError::Fault("layer_tree.no_tree"));
                };
                let Some(node) = find_ref(&tree.root, req.node_id) else {
                    return Err(ServiceError::Fault("layer_tree.node_missing"));
                };
                let LayerKind::Photo(PhotoSource::ManagedImage { asset }) = &node.kind else {
                    return Err(ServiceError::Fault("layer_relink.not_managed"));
                };
                (asset.content_id.clone(), node.name.clone())
            };
            (doc, previous_id, node_name)
        };
        let new_asset =
            self.import_composition_asset(std::path::Path::new(&req.path), &node_name)?;
        if !req.allow_replace && !previous_id.eq_ignore_ascii_case(&new_asset.content_id) {
            return Err(ServiceError::External(
                lumicraft_core::ExternalError::ContentMismatch.to_string(),
            ));
        }
        let tree = {
            let state = crate::lock(&self.state)?;
            self.validate_confirm_locked(&state, &req.confirm)?;
            let fresh = state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .confirmed()
                .clone();
            if fresh.content_key() != doc.content_key() {
                return Err(ServiceError::Stale("revision"));
            }
            drop(state);
            let Some(tree) = doc.layer_composition.as_mut() else {
                return Err(ServiceError::Fault("layer_tree.no_tree"));
            };
            let Some(node) = find_mut(&mut tree.root, req.node_id) else {
                return Err(ServiceError::Fault("layer_tree.node_missing"));
            };
            node.kind = LayerKind::Photo(PhotoSource::ManagedImage { asset: new_asset });
            tree.clone()
        };
        tree.validate()
            .map_err(|_| ServiceError::Fault("layer_tree.tree_invalid"))?;
        self.validate_tree_objects(&tree)?;
        self.confirm_patches(
            &req.confirm,
            "layer_relink",
            &payload,
            &[crate::gesture::EditPatch::LayerComposition(Some(tree))],
            None,
        )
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
            .and_then(|archive| self.snapshot_data_root(archive))
            .ok_or(ServiceError::NoSession)?;
        let source_hex = snapshot.source.as_hex().to_string();
        let source_size = {
            let state = crate::lock(&self.state)?;
            state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source
                .effective_size
        };
        let geometry =
            snapshot.geometry(lumicraft_core::Extent::new(source_size.0, source_size.1))?;
        let output = geometry.output();
        let mut out = Vec::new();
        walk(
            &tree.root,
            None,
            &provider,
            &data_dir,
            archive.as_deref(),
            &source_hex,
            source_size,
            &geometry,
            output.width.max(1),
            output.height.max(1),
            &mut out,
        );
        Ok(out)
    }
}

fn find_ref(node: &LayerNode, id: u64) -> Option<&LayerNode> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter().find_map(|child| find_ref(child, id))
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

#[allow(clippy::too_many_arguments, reason = "诊断遍历沿用求值网格上下文")]
fn walk(
    node: &LayerNode,
    owner: Option<&LayerNode>,
    provider: &Arc<dyn crate::compositing::CompositionAssetProvider>,
    data_dir: &std::path::Path,
    archive: Option<&crate::archive::Archive>,
    source_hex: &str,
    source_size: (u32, u32),
    geometry: &lumicraft_core::FrameGeometry,
    ow: u32,
    oh: u32,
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
            let mask_owner = if node.kind.is_effect() { owner } else { None };
            match crate::layer_tree::resolve_node_mask_coverage(
                node,
                mask_owner,
                archive,
                source_hex,
                source_size,
                geometry,
                ow,
                oh,
            ) {
                Ok(_) => {}
                Err(error) => {
                    diagnostic.status = match error {
                        crate::layer_tree::LayerMaskError::Missing => "mask_missing".to_string(),
                        crate::layer_tree::LayerMaskError::Binding
                        | crate::layer_tree::LayerMaskError::Grid => "mask_mismatch".to_string(),
                    };
                    diagnostic.reason = error.reason().to_string();
                    diagnostic.next_step = match error {
                        crate::layer_tree::LayerMaskError::Missing => {
                            "定位到该层蒙版，重选范围或重画覆盖。".to_string()
                        }
                        _ => "核对蒙版绑定网格与范围尺寸，重选或重画覆盖。".to_string(),
                    };
                }
            }
        }
        out.push(diagnostic);
    }
    let child_owner = if node.kind.is_content() && node.id != lumicraft_core::ROOT_NODE_ID {
        Some(node)
    } else {
        None
    };
    for child in &node.children {
        walk(
            child,
            child_owner,
            provider,
            data_dir,
            archive,
            source_hex,
            source_size,
            geometry,
            ow,
            oh,
            out,
        );
    }
}

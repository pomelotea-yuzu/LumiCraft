//! V4-21/任务4-5 · 服务端分享派生、正式预检与按预检身份发布。
//!
//! 派生只依据**实际记录**：预设读确认补丁、LUT 读受管规范对象、模板按当前修订
//! 应用 V4-20 清理规则（`derive_template`）。授权逐项绑定资源身份与确切修订，
//! 多模板同号节点的选择互不串扰。预览、确认清单与最后载荷绑定同一份派生结果：
//! `preview_key` 由最终携带集合、授权、修订与分享名稳定计算，发布只接收预检身份
//! 与目标位置，不接受页面传参的派生 JSON 或文件映射。
//!
//! 包内口径（设计 §3）：模板派生文档进清单；素材载荷为去元数据的受管对象副本
//! （应用自研规范编码，无相机元数据），派生文档引用清除原文件摘要并指向包内
//! 路径（两者都不进成像身份）；字体等环境依赖只列可移植标识；原片、自动题签
//! 值、来源笔记与导入报告一律留包外。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

use crate::EditorService;
use crate::error::ServiceError;
use lumicraft_core::CaptionFieldValue;

/// 分享清单格式版本：v2 = 服务端派生 + 包内标识。
pub const SHARE_FORMAT_V2: u32 = 2;
/// 服务保留的派生结果上限（超出按最旧移除；发布认 `preview_key`）。
pub(crate) const SHARE_PREPARED_LIMIT: usize = 8;

/// 逐资源授权：普通文字、节点名、题签手动覆盖、标识节点与素材按
/// 资源身份 + 确切修订 + 资源内项目绑定，多模板同号节点互不串扰。
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShareAuthorization {
    pub entry_id: String,
    /// 授权绑定的模板修订（派生时与当前修订核对，过期整笔退回）。
    pub expected_revision: u64,
    /// 明确留用的普通文字节点。
    pub keep_text_nodes: BTreeSet<u64>,
    /// 明确留用的节点名称（否则换成通用名）。
    pub keep_node_names: BTreeSet<u64>,
    /// 明确留用的本机标识节点（节点级：位置/样式）。
    pub keep_badge_nodes: BTreeSet<u64>,
    /// 题签手动覆盖字段（节点 ID + 字段序号）。
    pub keep_manual_overrides: BTreeSet<(u64, usize)>,
    /// 允许携带的素材内容身份前缀（素材逐项授权）。
    pub keep_asset_ids: BTreeSet<String>,
}

/// 服务端派生请求。
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShareDeriveRequest {
    /// 目录条目 ID（`preset:<id>` / `builtin:<key>` / `lut:<asset>` / `template:<id>`）。
    pub entries: Vec<String>,
    pub authorizations: Vec<ShareAuthorization>,
    /// `entry_id` → 可分享显示名；缺省沿用资源显示名（预检可见并可改）。
    pub share_names: BTreeMap<String, String>,
}

/// 一条派生行：携带 / 缺失的逐项结论（未授权的个人内容在清理摘要中说明）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareRow {
    pub entry_id: String,
    pub category: String,
    pub share_name: String,
    /// `carry`（携带本体）| `missing`（本体缺失，不阻断其他条目）。
    pub decision: String,
    /// 稳定原因键（`carry` 时为空）。
    pub reason: String,
    /// 原始内容身份（预设补丁指纹 / LUT 摘要 / 模板 `asset_id`）。
    pub content_id: String,
    /// 派生后内容身份（模板为派生文档摘要；其余同原值）。
    pub derived_content_id: String,
    /// 模板条目的当前修订；其余类别 0。
    pub revision: u64,
}

/// 允许携带的受管素材（模板徽标）：包内定位 + 成像身份字段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareAssetEntry {
    pub content_id: String,
    pub package_path: String,
    pub width: u32,
    pub height: u32,
    pub interpretation: u32,
    pub operator_version: u32,
}

/// 清理摘要（逐项确认清单的数字部分）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareCleanupSummary {
    pub emptied_frames: usize,
    pub removed_nodes: usize,
    pub cleared_auto_fields: usize,
    pub cleared_pending: usize,
    pub cleared_foregrounds: usize,
    pub cleared_extend_source: bool,
}

/// 派生模板（进清单）：清理后文档 + 包内素材引用 + 分享名。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareTemplateEntry {
    pub entry_id: String,
    pub share_name: String,
    pub derived_content_id: String,
    pub revision: u64,
    pub document: lumicraft_core::LayoutDocument,
    pub cleanup: ShareCleanupSummary,
    pub assets: Vec<ShareAssetEntry>,
}

/// 载荷条目（文件本体不入清单，只记路径 + 摘要 + 长度 + 用途）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharePayloadEntry {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    /// `preset` | `lut` | `asset`。
    pub kind: String,
}

/// 分享清单（share.json，格式 2）：模板文档进清单，载荷按路径引用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareManifestV2 {
    pub format: u32,
    pub preview_key: String,
    pub rows: Vec<ShareRow>,
    /// 仅列依赖、不入包的可移植标识（字体族）。
    pub dependencies: Vec<String>,
    pub templates: Vec<ShareTemplateEntry>,
    pub payloads: Vec<SharePayloadEntry>,
}

/// 服务端派生结果（发布按 `preview_key` 取用）。
#[derive(Debug, Clone, PartialEq)]
pub struct SharePrepared {
    pub manifest: ShareManifestV2,
    /// `package_path` → 载荷字节（发布时写盘，不进清单）。
    pub payload_bytes: BTreeMap<String, Vec<u8>>,
    /// 模板 `entry_id` → 清理后场景渲染的小图 PNG。
    pub thumbnails: BTreeMap<String, Vec<u8>>,
    pub created_at: i64,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = out.write_fmt(format_args!("{byte:02x}"));
    }
    out
}

/// 稳定包内名（只留 ASCII 字母数字与连字符，截断到 48）。
fn package_name(id: &str) -> String {
    let mut out: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    out.truncate(48);
    if out.is_empty() {
        out.push_str("item");
    }
    out
}

/// 派生文档的内容身份：规范化 JSON 的 SHA-256。
fn document_content_id(document: &lumicraft_core::LayoutDocument) -> Result<String, ServiceError> {
    let json = serde_json::to_vec(document)
        .map_err(|_| ServiceError::Fault("share.document_serialize"))?;
    Ok(sha256_hex(&json))
}

/// 解析分享条目身份为类别与资源 ID。
fn split_share_entry(entry_id: &str) -> Option<(&str, &str)> {
    let (category, resource_id) = entry_id.split_once(':')?;
    if resource_id.is_empty() {
        return None;
    }
    match category {
        "preset" | "builtin" | "lut" | "template" => Some((category, resource_id)),
        _ => None,
    }
}

/// 未授权的节点名换成通用名（画框用「画框 {id}」，其余用「节点 {id}」）。
fn sanitize_node_names(document: &mut lumicraft_core::LayoutDocument, keep: &BTreeSet<u64>) {
    fn walk(node: &mut lumicraft_core::LayoutNode, keep: &BTreeSet<u64>) {
        if !keep.contains(&node.node_id) {
            node.name = if node.kind.is_frame() {
                format!("画框 {}", node.node_id)
            } else {
                format!("节点 {}", node.node_id)
            };
        }
        for child in &mut node.children {
            walk(child, keep);
        }
    }
    walk(&mut document.root, keep);
}

/// 收集文档中的徽标素材内容身份（派生后文档只含明确留用的徽标）。
fn collect_badge_assets(document: &lumicraft_core::LayoutDocument) -> Vec<String> {
    fn walk(node: &lumicraft_core::LayoutNode, out: &mut Vec<String>) {
        if let lumicraft_core::LayoutNodeKind::Badge(badge) = &node.kind {
            out.push(badge.asset.content_id.clone());
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    walk(&document.root, &mut out);
    out.sort();
    out.dedup();
    out
}

/// 派生文档素材引用指向包内路径并清除原文件摘要（两者都不进成像身份）。
fn sanitize_document_assets(
    document: &mut lumicraft_core::LayoutDocument,
    assets: &[ShareAssetEntry],
) {
    fn walk(node: &mut lumicraft_core::LayoutNode, by_prefix: &BTreeMap<String, String>) {
        if let lumicraft_core::LayoutNodeKind::Badge(badge) = &mut node.kind {
            let prefix: String = badge.asset.content_id.chars().take(24).collect();
            if let Some(package_path) = by_prefix.get(&prefix) {
                badge.asset.locator.clone_from(package_path);
            } else {
                badge.asset.locator.clear();
            }
            badge.asset.byte_sha256.clear();
        }
        for child in &mut node.children {
            walk(child, by_prefix);
        }
    }
    let by_prefix: BTreeMap<String, String> = assets
        .iter()
        .map(|asset| {
            (
                asset.content_id.chars().take(24).collect::<String>(),
                asset.package_path.clone(),
            )
        })
        .collect();
    walk(&mut document.root, &by_prefix);
}

/// `preview_key`：绑定行、授权、派生身份与分享名的稳定摘要（前 24 位十六进制）。
fn preview_key_of(
    rows: &[ShareRow],
    authorizations: &[ShareAuthorization],
    templates: &[ShareTemplateEntry],
) -> String {
    let mut summary = String::new();
    for row in rows {
        let _ = writeln!(
            summary,
            "row|{}|{}|{}|{}|{}|{}|{}",
            row.entry_id,
            row.category,
            row.share_name,
            row.decision,
            row.content_id,
            row.derived_content_id,
            row.revision
        );
    }
    for auth in authorizations {
        let _ = writeln!(
            summary,
            "auth|{}|{}|t:{:?}|n:{:?}|b:{:?}|o:{:?}|a:{:?}",
            auth.entry_id,
            auth.expected_revision,
            auth.keep_text_nodes,
            auth.keep_node_names,
            auth.keep_badge_nodes,
            auth.keep_manual_overrides,
            auth.keep_asset_ids
        );
    }
    for template in templates {
        let _ = writeln!(
            summary,
            "tpl|{}|{}|{}",
            template.entry_id, template.derived_content_id, template.revision
        );
    }
    sha256_hex(summary.as_bytes())[..24].to_string()
}

/// 模板可授权项（分享确认面板逐项勾选的来源）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareTemplateItems {
    pub entry_id: String,
    pub revision: u64,
    /// 普通文字节点（id + 名称 + 内容预览）。
    pub text_nodes: Vec<ShareItemNode>,
    /// 本机标识节点（id + 名称 + 素材内容身份前缀）。
    pub badge_nodes: Vec<ShareItemBadge>,
    /// 题签手动覆盖字段（节点 ID + 字段序号 + 字段类别 + 当前值）。
    pub manual_overrides: Vec<ShareItemOverride>,
}

/// 一个可授权节点（名称与内容预览）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareItemNode {
    pub node_id: u64,
    pub name: String,
    pub preview: String,
}

/// 一个可授权徽标节点。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareItemBadge {
    pub node_id: u64,
    pub name: String,
    /// 受管素材内容身份前缀（授权素材携带用）。
    pub asset_prefix: String,
}

/// 一个可授权题签覆盖字段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareItemOverride {
    pub node_id: u64,
    pub field_index: usize,
    pub kind: String,
    pub value: String,
}

/// 遍历模板文档收集可授权项（文字、徽标与题签手动覆盖）。
fn collect_share_items(
    node: &lumicraft_core::LayoutNode,
    text_nodes: &mut Vec<ShareItemNode>,
    badge_nodes: &mut Vec<ShareItemBadge>,
    manual_overrides: &mut Vec<ShareItemOverride>,
) {
    match &node.kind {
        lumicraft_core::LayoutNodeKind::Text(text) => {
            text_nodes.push(ShareItemNode {
                node_id: node.node_id,
                name: node.name.clone(),
                preview: text.lines.join(" / "),
            });
        }
        lumicraft_core::LayoutNodeKind::Badge(badge) => {
            badge_nodes.push(ShareItemBadge {
                node_id: node.node_id,
                name: node.name.clone(),
                asset_prefix: badge.asset.content_id.chars().take(24).collect(),
            });
        }
        lumicraft_core::LayoutNodeKind::Caption(caption) => {
            for (index, field) in caption.fields.iter().enumerate() {
                if let CaptionFieldValue::Manual(value) = &field.value {
                    manual_overrides.push(ShareItemOverride {
                        node_id: node.node_id,
                        field_index: index,
                        kind: format!("{:?}", field.kind),
                        value: value.clone(),
                    });
                }
            }
        }
        _ => {}
    }
    for child in &node.children {
        collect_share_items(child, text_nodes, badge_nodes, manual_overrides);
    }
}

impl EditorService {
    /// 模板可授权项清单（确认面板数据源；派生请求按它逐项勾选）。
    ///
    /// # Errors
    ///
    /// 未接入档库或模板缺失/损坏。
    pub fn share_items(&self, entry_id: &str) -> Result<ShareTemplateItems, ServiceError> {
        let Some(("template", resource_id)) = split_share_entry(entry_id) else {
            return Err(ServiceError::Fault("share.entry_id"));
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .load_layout_asset(resource_id)?
            .ok_or(ServiceError::Fault("resource.entry_missing"))?;
        let mut text_nodes = Vec::new();
        let mut badge_nodes = Vec::new();
        let mut manual_overrides = Vec::new();
        collect_share_items(
            &record.document.root,
            &mut text_nodes,
            &mut badge_nodes,
            &mut manual_overrides,
        );
        Ok(ShareTemplateItems {
            entry_id: entry_id.to_string(),
            revision: record.revision,
            text_nodes,
            badge_nodes,
            manual_overrides,
        })
    }

    /// 服务端派生分享包：读取实际记录，按授权与清理规则产出清单、载荷与小图。
    /// 结果按 `preview_key` 保留（有界），发布只认该身份。
    ///
    /// # Errors
    ///
    /// 未接入档库、条目缺失、授权修订过期、模板派生或载荷读取失败。
    #[allow(
        clippy::too_many_lines,
        reason = "逐类别派生集中一处：预设/LUT 载荷、模板清理派生与素材携带同批产出"
    )]
    pub fn share_derive(
        &self,
        request: &ShareDeriveRequest,
    ) -> Result<SharePrepared, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let lut = self.lut_snapshot()?;
        let mut rows = Vec::new();
        let mut templates = Vec::new();
        let mut payload_bytes: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut payload_entries: Vec<SharePayloadEntry> = Vec::new();
        let mut thumbnails = BTreeMap::new();
        let mut fonts: BTreeSet<String> = BTreeSet::new();

        // 显示名解析：目录投影显示名（元数据覆盖后），分享名可再覆盖。
        let display_names = self.resource_catalog_entries()?;
        let share_name_of = |entry_id: &str| -> String {
            request
                .share_names
                .get(entry_id)
                .cloned()
                .unwrap_or_else(|| {
                    if let Some(entry) = display_names.iter().find(|entry| entry.id == entry_id) {
                        entry.display_name.clone()
                    } else {
                        "未命名资源".to_string()
                    }
                })
        };
        let managed_root = lut
            .as_ref()
            .and_then(|lut| lut.data_dir().parent().map(PathBuf::from));

        for entry_id in &request.entries {
            let Some((category, resource_id)) = split_share_entry(entry_id) else {
                return Err(ServiceError::Fault("share.entry_id"));
            };
            match category {
                "preset" | "builtin" => {
                    let patch = if category == "builtin" {
                        crate::style_catalog::builtin_patch(resource_id)
                            .ok_or(ServiceError::Fault("share.entry_missing"))?
                    } else {
                        self.load_preset(resource_id)?.patch
                    };
                    let patch_json = crate::patch::to_json(&patch)
                        .map_err(|_| ServiceError::Fault("share.patch_serialize"))?;
                    let content_id = crate::preset::patch_fingerprint(&patch);
                    let payload_path = format!("resources/preset-{}.json", package_name(entry_id));
                    let bytes = patch_json.into_bytes();
                    payload_entries.push(SharePayloadEntry {
                        sha256: sha256_hex(&bytes),
                        bytes: bytes.len() as u64,
                        kind: "preset".to_string(),
                        path: payload_path.clone(),
                    });
                    payload_bytes.insert(payload_path, bytes);
                    rows.push(ShareRow {
                        entry_id: entry_id.clone(),
                        category: "preset".to_string(),
                        share_name: share_name_of(entry_id),
                        decision: "carry".to_string(),
                        reason: String::new(),
                        derived_content_id: content_id.clone(),
                        content_id,
                        revision: 0,
                    });
                }
                "lut" => {
                    let Some(asset) = archive.lut_asset(resource_id)? else {
                        rows.push(ShareRow {
                            entry_id: entry_id.clone(),
                            category: "lut".to_string(),
                            share_name: share_name_of(entry_id),
                            decision: "missing".to_string(),
                            reason: "share.lut_entry_missing".to_string(),
                            content_id: resource_id.to_string(),
                            derived_content_id: resource_id.to_string(),
                            revision: 0,
                        });
                        continue;
                    };
                    let bytes = lut
                        .as_ref()
                        .map(|lut| lut.data_dir().join(&asset.location))
                        .and_then(|path| std::fs::read(path).ok());
                    let Some(bytes) = bytes else {
                        rows.push(ShareRow {
                            entry_id: entry_id.clone(),
                            category: "lut".to_string(),
                            share_name: share_name_of(entry_id),
                            decision: "missing".to_string(),
                            reason: "share.lut_object_missing".to_string(),
                            content_id: asset.content_sha256.clone(),
                            derived_content_id: asset.content_sha256,
                            revision: 0,
                        });
                        continue;
                    };
                    let path = format!("resources/lut-{}.lut", package_name(entry_id));
                    payload_entries.push(SharePayloadEntry {
                        sha256: sha256_hex(&bytes),
                        bytes: bytes.len() as u64,
                        kind: "lut".to_string(),
                        path: path.clone(),
                    });
                    payload_bytes.insert(path, bytes);
                    rows.push(ShareRow {
                        entry_id: entry_id.clone(),
                        category: "lut".to_string(),
                        share_name: share_name_of(entry_id),
                        decision: "carry".to_string(),
                        reason: String::new(),
                        derived_content_id: asset.content_sha256.clone(),
                        content_id: asset.content_sha256,
                        revision: 0,
                    });
                }
                "template" => {
                    let record = archive
                        .load_layout_asset(resource_id)?
                        .ok_or(ServiceError::Fault("resource.entry_missing"))?;
                    let authorization = request
                        .authorizations
                        .iter()
                        .find(|auth| auth.entry_id == *entry_id)
                        .ok_or(ServiceError::Fault("share.authorization_missing"))?;
                    if authorization.expected_revision != record.revision {
                        return Err(ServiceError::Fault("share.authorization_stale"));
                    }
                    // 标识节点留用 = 节点级授权 ∧ 素材内容授权（逐项）。
                    let authorized_badge_nodes: Vec<u64> = record
                        .document
                        .root
                        .children
                        .iter()
                        .filter(|node| {
                            matches!(node.kind, lumicraft_core::LayoutNodeKind::Badge(_))
                                && authorization.keep_badge_nodes.contains(&node.node_id)
                        })
                        .filter(|node| match &node.kind {
                            lumicraft_core::LayoutNodeKind::Badge(badge) => {
                                authorization.keep_asset_ids.contains(
                                    &badge.asset.content_id.chars().take(24).collect::<String>(),
                                )
                            }
                            _ => false,
                        })
                        .map(|node| node.node_id)
                        .collect();
                    let options = lumicraft_core::TemplateSaveOptions {
                        keep_badge_nodes: authorized_badge_nodes,
                        keep_nodes: authorization.keep_text_nodes.iter().copied().collect(),
                        keep_manual_overrides: authorization
                            .keep_manual_overrides
                            .iter()
                            .copied()
                            .collect(),
                        fallback_background: lumicraft_core::CanvasBackground::Transparent,
                    };
                    let derivation = lumicraft_core::derive_template(&record.document, &options);
                    let mut document = derivation.document;
                    // 未授权的节点名换成通用名（授权绑定本资源，不影响同号节点的其他模板）。
                    sanitize_node_names(&mut document, &authorization.keep_node_names);
                    document
                        .validate()
                        .map_err(|_| ServiceError::Fault("share.derived_invalid"))?;
                    // 允许携带的徽标素材：读受管对象、产出规范副本载荷。
                    let mut asset_entries = Vec::new();
                    for content_id in collect_badge_assets(&document) {
                        let prefix: String = content_id.chars().take(24).collect();
                        let root = managed_root
                            .as_ref()
                            .ok_or(ServiceError::Fault("share.root_missing"))?;
                        let object = root
                            .join("composition-assets")
                            .join(format!("{prefix}.png"));
                        let bytes = std::fs::read(&object)
                            .map_err(|_| ServiceError::Fault("share.asset_missing"))?;
                        let (width, height) =
                            crate::composition_asset::probe_asset_dimensions(&bytes)
                                .map_err(|_| ServiceError::Fault("share.asset_invalid"))?;
                        let path = format!("resources/asset-{prefix}.png");
                        payload_entries.push(SharePayloadEntry {
                            sha256: sha256_hex(&bytes),
                            bytes: bytes.len() as u64,
                            kind: "asset".to_string(),
                            path: path.clone(),
                        });
                        payload_bytes.insert(path.clone(), bytes);
                        asset_entries.push(ShareAssetEntry {
                            content_id,
                            package_path: path,
                            width,
                            height,
                            interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
                            operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
                        });
                    }
                    // 小图从清理后场景渲染（此时徽标引用仍指向本机受管对象）；
                    // 渲染后再把引用改写为包内路径并清除原文件摘要。
                    let thumbnail =
                        self.render_layout_document_png(&archive, &document, None, 320)?;
                    thumbnails.insert(entry_id.clone(), thumbnail);
                    sanitize_document_assets(&mut document, &asset_entries);
                    document
                        .validate()
                        .map_err(|_| ServiceError::Fault("share.derived_invalid"))?;
                    for family in
                        crate::resource_catalog::document_font_families(&document).into_keys()
                    {
                        if !family.trim().is_empty() && !family.eq_ignore_ascii_case("system") {
                            fonts.insert(family);
                        }
                    }
                    let derived_content_id = document_content_id(&document)?;
                    rows.push(ShareRow {
                        entry_id: entry_id.clone(),
                        category: "template".to_string(),
                        share_name: share_name_of(entry_id),
                        decision: "carry".to_string(),
                        reason: String::new(),
                        derived_content_id: derived_content_id.clone(),
                        content_id: resource_id.to_string(),
                        revision: record.revision,
                    });
                    templates.push(ShareTemplateEntry {
                        entry_id: entry_id.clone(),
                        share_name: share_name_of(entry_id),
                        derived_content_id,
                        revision: record.revision,
                        document,
                        cleanup: ShareCleanupSummary {
                            emptied_frames: derivation.emptied_frames.len(),
                            removed_nodes: derivation.removed_nodes.len(),
                            cleared_auto_fields: derivation.cleared_auto_fields,
                            cleared_pending: derivation.cleared_pending,
                            cleared_foregrounds: derivation.cleared_foregrounds,
                            cleared_extend_source: derivation.cleared_extend_source,
                        },
                        assets: asset_entries,
                    });
                }
                _ => return Err(ServiceError::Fault("share.entry_id")),
            }
        }

        rows.sort_by(|a, b| a.entry_id.cmp(&b.entry_id));
        templates.sort_by(|a, b| a.entry_id.cmp(&b.entry_id));
        payload_entries.sort_by(|a, b| a.path.cmp(&b.path));
        let dependencies: Vec<String> = fonts.into_iter().collect();
        let preview_key = preview_key_of(&rows, &request.authorizations, &templates);
        let manifest = ShareManifestV2 {
            format: SHARE_FORMAT_V2,
            preview_key: preview_key.clone(),
            rows,
            dependencies,
            templates,
            payloads: payload_entries,
        };
        let prepared = SharePrepared {
            manifest,
            payload_bytes,
            thumbnails,
            created_at: crate::archive::now_seconds(),
        };
        self.remember_share_prepared(preview_key, prepared.clone());
        Ok(prepared)
    }

    /// 按 `preview_key` 取回已派生结果（发布与丢回执核对共用）。
    #[must_use]
    pub fn share_prepared(&self, preview_key: &str) -> Option<SharePrepared> {
        self.share_prepared
            .lock()
            .ok()?
            .iter()
            .find(|(key, _)| key == preview_key)
            .map(|(_, prepared)| prepared.clone())
    }

    /// 保留派生结果（有界 FIFO；同 key 刷新位置）。
    pub(crate) fn remember_share_prepared(&self, preview_key: String, prepared: SharePrepared) {
        let Ok(mut queue) = self.share_prepared.lock() else {
            return;
        };
        queue.retain(|(key, _)| key != &preview_key);
        queue.push_back((preview_key, prepared));
        while queue.len() > SHARE_PREPARED_LIMIT {
            queue.pop_front();
        }
    }

    /// 正式发布：只接收预检身份与目标位置。载荷按清单路径写出（临时文件同卷原子
    /// 发布），清单最后落盘作为提交点；目录以无覆盖创建占位。失败清理本次创建的
    /// 私有暂存目录，既有内容不受影响。
    ///
    /// # Errors
    ///
    /// 预检过期（`share.prepared_missing`）、目标已存在或不可写、路径越界或写盘失败。
    pub fn share_publish(
        &self,
        preview_key: &str,
        dest: &Path,
    ) -> Result<SharePublishOutcome, ServiceError> {
        let prepared = self
            .share_prepared(preview_key)
            .ok_or(ServiceError::Fault("share.prepared_missing"))?;
        // 失败清理在 publish_prepared 内部：只回收本次创建的目录，既有目标不动。
        publish_prepared(&prepared, dest)
    }

    /// 丢回执核对：按预检身份与目标位置核对实际包内容（清单格式、身份与载荷摘要）。
    /// 全部吻合才返回成功；否则返回未知（不冒充成功，也不允许重发覆盖）。
    ///
    /// # Errors
    ///
    /// 预检过期、目标不存在、清单不可读、身份不符或载荷缺件。
    pub fn share_publish_result(
        &self,
        preview_key: &str,
        dest: &Path,
    ) -> Result<SharePublishOutcome, ServiceError> {
        let prepared = self
            .share_prepared(preview_key)
            .ok_or(ServiceError::Fault("share.prepared_missing"))?;
        verify_published(&prepared, dest)?;
        Ok(SharePublishOutcome {
            path: dest.to_string_lossy().to_string(),
            preview_key: prepared.manifest.preview_key,
            item_count: prepared.manifest.rows.len(),
            payload_count: prepared.manifest.payloads.len(),
        })
    }
}

/// 发布结果摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharePublishOutcome {
    pub path: String,
    pub preview_key: String,
    pub item_count: usize,
    pub payload_count: usize,
}

/// 载荷路径必须留在包内（相对、纯普通成分）。
fn validate_package_path(path: &str) -> Result<(), ServiceError> {
    let rel = Path::new(path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(ServiceError::Fault("share.payload_path"));
    }
    Ok(())
}

/// 把派生结果写到目标目录（尚不存在）：清单最后落盘。
fn publish_prepared(
    prepared: &SharePrepared,
    dest: &Path,
) -> Result<SharePublishOutcome, ServiceError> {
    if dest.exists() {
        return Err(ServiceError::Fault("share.target_exists"));
    }
    let Some(parent) = dest.parent() else {
        return Err(ServiceError::Fault("share.target_unavailable"));
    };
    if !parent.is_dir() {
        return Err(ServiceError::Fault("share.target_unavailable"));
    }
    std::fs::create_dir(dest).map_err(|_| ServiceError::Fault("share.target_create"))?;
    let result = write_prepared_into(prepared, dest);
    if result.is_err() {
        // 归属可证的私有暂存：目录由本次创建，失败整目录回收；已有目标目录在上面已拒绝。
        let _ = std::fs::remove_dir_all(dest);
    }
    result?;
    Ok(SharePublishOutcome {
        path: dest.to_string_lossy().to_string(),
        preview_key: prepared.manifest.preview_key.clone(),
        item_count: prepared.manifest.rows.len(),
        payload_count: prepared.manifest.payloads.len(),
    })
}

fn write_prepared_into(prepared: &SharePrepared, dest: &Path) -> Result<(), ServiceError> {
    for entry in &prepared.manifest.payloads {
        validate_package_path(&entry.path)?;
        let bytes = prepared
            .payload_bytes
            .get(&entry.path)
            .ok_or(ServiceError::Fault("share.payload_missing"))?;
        if sha256_hex(bytes) != entry.sha256 || bytes.len() as u64 != entry.bytes {
            return Err(ServiceError::Fault("share.payload_mismatch"));
        }
        let target = dest.join(&entry.path);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|_| ServiceError::Fault("share.payload_dir"))?;
        }
        // 临时文件完整写入后同卷原子发布；并发或中断只留完整对象。
        let tmp = target.with_extension("part");
        std::fs::write(&tmp, bytes).map_err(|_| ServiceError::Fault("share.payload_write"))?;
        std::fs::rename(&tmp, &target).map_err(|_| ServiceError::Fault("share.payload_publish"))?;
    }
    // 清单最后落盘：只有载荷都写好才成为有效分享包。
    let manifest_path = dest.join("share.json");
    let text = serde_json::to_vec(&prepared.manifest)
        .map_err(|_| ServiceError::Fault("share.manifest_serialize"))?;
    let tmp = manifest_path.with_extension("part");
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| ServiceError::Fault("share.manifest_create"))?;
        file.write_all(&text)
            .map_err(|_| ServiceError::Fault("share.manifest_write"))?;
        file.sync_all()
            .map_err(|_| ServiceError::Fault("share.manifest_sync"))?;
    }
    std::fs::rename(&tmp, &manifest_path).map_err(|_| ServiceError::Fault("share.manifest_publish"))
}

/// 核对已发布包：清单格式与身份一致，声明的载荷逐一在场且摘要吻合。
fn verify_published(prepared: &SharePrepared, dest: &Path) -> Result<(), ServiceError> {
    if !dest.is_dir() {
        return Err(ServiceError::Fault("share.publish_unknown"));
    }
    let text = std::fs::read_to_string(dest.join("share.json"))
        .map_err(|_| ServiceError::Fault("share.publish_unknown"))?;
    let manifest: ShareManifestV2 =
        serde_json::from_str(&text).map_err(|_| ServiceError::Fault("share.publish_unknown"))?;
    if manifest.format != SHARE_FORMAT_V2 || manifest.preview_key != prepared.manifest.preview_key {
        return Err(ServiceError::Fault("share.publish_unknown"));
    }
    for entry in &manifest.payloads {
        let bytes = std::fs::read(dest.join(&entry.path))
            .map_err(|_| ServiceError::Fault("share.publish_unknown"))?;
        if sha256_hex(&bytes) != entry.sha256 {
            return Err(ServiceError::Fault("share.publish_unknown"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn package_name_keeps_safe_characters_only() {
        assert_eq!(package_name("preset:12"), "preset-12");
        assert_eq!(package_name("template:t/../x"), "template-t----x");
        assert_eq!(package_name(""), "item");
    }

    #[test]
    fn preview_key_binds_rows_and_authorizations() {
        let row = |entry: &str| ShareRow {
            entry_id: entry.to_string(),
            category: "template".to_string(),
            share_name: "分享".to_string(),
            decision: "carry".to_string(),
            reason: String::new(),
            content_id: "t1".to_string(),
            derived_content_id: "d1".to_string(),
            revision: 3,
        };
        let auth = |node: u64| ShareAuthorization {
            entry_id: "template:t1".to_string(),
            expected_revision: 3,
            keep_text_nodes: BTreeSet::from([node]),
            ..ShareAuthorization::default()
        };
        let a = preview_key_of(&[row("template:t1")], &[auth(1)], &[]);
        let b = preview_key_of(&[row("template:t1")], &[auth(2)], &[]);
        assert_ne!(a, b, "授权变化必须改变预检身份");
        let same = preview_key_of(&[row("template:t1")], &[auth(1)], &[]);
        assert_eq!(a, same, "同派生同授权身份稳定");
    }

    #[test]
    fn sanitize_node_names_replaces_unauthorized_only() {
        let mut document = lumicraft_core::LayoutDocument::blank(300, 200);
        document.root.children.push(lumicraft_core::LayoutNode {
            node_id: lumicraft_core::ROOT_NODE_ID + 1,
            name: "私人署名框".to_string(),
            kind: lumicraft_core::LayoutNodeKind::Frame {
                framing: lumicraft_core::FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: lumicraft_core::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        document.root.children.push(lumicraft_core::LayoutNode {
            node_id: lumicraft_core::ROOT_NODE_ID + 2,
            name: "标题".to_string(),
            kind: lumicraft_core::LayoutNodeKind::Shape(lumicraft_core::ShapeContent::default()),
            transform: lumicraft_core::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        sanitize_node_names(
            &mut document,
            &BTreeSet::from([lumicraft_core::ROOT_NODE_ID + 2]),
        );
        assert_eq!(
            document.root.children[0].name,
            format!("画框 {}", lumicraft_core::ROOT_NODE_ID + 1)
        );
        assert_eq!(document.root.children[1].name, "标题");
    }

    #[test]
    fn manifest_json_roundtrip_keeps_rows_and_templates() {
        let manifest = ShareManifestV2 {
            format: SHARE_FORMAT_V2,
            preview_key: "k".to_string(),
            rows: vec![ShareRow {
                entry_id: "preset:1".to_string(),
                category: "preset".to_string(),
                share_name: "胶片".to_string(),
                decision: "carry".to_string(),
                reason: String::new(),
                content_id: "fp".to_string(),
                derived_content_id: "fp".to_string(),
                revision: 0,
            }],
            dependencies: vec!["Songti SC".to_string()],
            templates: vec![],
            payloads: vec![SharePayloadEntry {
                path: "resources/preset-preset-1.json".to_string(),
                sha256: "ab".to_string(),
                bytes: 4,
                kind: "preset".to_string(),
            }],
        };
        let text = serde_json::to_string(&manifest).unwrap();
        let read: ShareManifestV2 = serde_json::from_str(&text).unwrap();
        assert_eq!(read, manifest);
    }
}

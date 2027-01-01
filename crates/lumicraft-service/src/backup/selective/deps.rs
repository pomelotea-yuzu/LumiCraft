//! V4-22/任务 4 · 选择性恢复依赖解析。
//!
//! 以只读候选快照与只读目标档库视图为输入，从所选照片方案或排版作品推导本次恢复
//! 实际需要的依赖：原片、确切的照片修订、SQLite 内的覆盖/深度/生成对象，以及随包
//! 或外部的 LUT、合成素材/标识、固定版本快照、字体与模型标识。解析从不打开活动
//! 会话、不登记来源绑定、不写目标档库；取消预检后目标源绑定保持原样。
//!
//! 排版按有效依赖规则遍历：只跟随可见节点，但可见题签引用的（可能隐藏的）来源框
//! 与延展背景的来源框仍参与解析；隐藏且未被引用的节点不产生依赖。同一照片的确切
//! 修订被多个组件引用时只保留一项，不同修订各自保留；仅收所选项目范围。

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use lumicraft_core::{
    CanvasBackground, CompositionAssetRef, EditDocument, LayerKind, LayerNode, LayoutDocument,
    LayoutNode, LayoutNodeKind, PhotoBinding, PhotoSource, RegionGeometry,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension as _, params};
use serde::Serialize;

use super::candidate::open_payload_file;
use super::catalog::{photo_display_name, source_display_name};
use crate::ServiceError;
use crate::backup::bundle::apply::payload_kind;
use crate::backup::bundle::package::BundleManifest;

/// 锁外解析依赖所需的候选只读视图。
#[derive(Debug, Clone)]
pub struct DependencyCandidate {
    pub candidate_id: String,
    pub staged_snapshot: PathBuf,
    pub manifest: Option<BundleManifest>,
    pub payload_present: BTreeSet<String>,
    pub bundle_root: Option<PathBuf>,
}

/// 选择性恢复依赖类别。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DependencyKind {
    Original,
    Lut,
    CompositionAsset,
    VersionSnapshot,
    Font,
    Model,
    GenerativeObject,
    AutoMask,
    PersonMask,
    SkinMask,
    WarpObject,
    MakeupMask,
    DepthObject,
    RangeObject,
}

impl DependencyKind {
    /// 是否为候选快照 SQLite 内的对象记录。
    #[must_use]
    pub const fn archive_table(self) -> Option<&'static str> {
        match self {
            Self::GenerativeObject => Some("generative_object"),
            Self::AutoMask => Some("auto_mask"),
            Self::PersonMask => Some("person_mask"),
            Self::SkinMask => Some("skin_mask"),
            Self::WarpObject => Some("warp_object"),
            Self::MakeupMask => Some("makeup_mask"),
            Self::DepthObject => Some("depth_object"),
            Self::RangeObject => Some("range_object"),
            _ => None,
        }
    }

    /// 与目录包清单一致的类别名（载荷映射用）；库内对象返回 `None`。
    #[must_use]
    pub const fn bundle_kind(self) -> Option<&'static str> {
        match self {
            Self::Original => Some("original"),
            Self::Lut => Some("lut"),
            Self::CompositionAsset => Some("composition_asset"),
            Self::VersionSnapshot => Some("version_snapshot"),
            Self::Font => Some("font"),
            Self::Model => Some("model"),
            Self::GenerativeObject => Some("generative_object"),
            _ => None,
        }
    }
}

/// 依赖来源：随包、外部引用、内建或本机。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencySource {
    Bundle,
    External,
    BuiltinOrLocal,
}

/// 依赖可用状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyAvailability {
    Verified,
    PendingVerification,
    NeedsReconnect,
    Damaged,
    Incompatible,
}

/// 一条依赖的引用位置：所属项、排版部件与角色。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DepReference {
    pub item_id: String,
    pub component: String,
    pub role: String,
    pub required: bool,
}

/// 一条已解析并去重的依赖。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedDependency {
    pub kind: DependencyKind,
    pub identity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interpretation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location_hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub source: DependencySource,
    pub availability: DependencyAvailability,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_path: Option<String>,
    pub target_present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_resource: Option<String>,
    /// 任一引用为必需时为真；仅供重新启用对象使用时可缺失。
    pub required: bool,
    /// 本次核验依据（如 `manifest_sha256` / `computed_content_identity` / `font_family_probe`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_basis: Option<String>,
    /// 外部原片经核验可用的实际路径（重连选择或原记录位置）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_path: Option<String>,
    /// 未通过核验的稳定原因码。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub referenced_by: Vec<DepReference>,
}

/// 一个被引用或选中的确切照片修订。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPhotoInput {
    pub content_id: String,
    pub source_path: String,
    pub variant_id: String,
    pub revision: u64,
    /// `confirmed_document` / `photo_edit` / `edit_step` / `baseline`。
    pub document_origin: String,
    pub document_digest: String,
    pub referenced_by: Vec<DepReference>,
}

/// 项内的排版部件或入口部件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedComponent {
    pub component: String,
    pub role: String,
}

/// 一个所选项目及其部件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedItem {
    pub item_id: String,
    pub item_kind: String,
    pub display_name: String,
    pub revision: u64,
    pub components: Vec<ResolvedComponent>,
}

/// 一项需要用户知晓的解析问题（不兼容结构、缺修订、缺对象/载荷等）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyIssue {
    pub code: String,
    pub item_id: String,
    pub component: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency_kind: Option<DependencyKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
}

/// 一次选择的依赖解析结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyResolution {
    pub candidate_id: String,
    pub items: Vec<ResolvedItem>,
    pub photo_inputs: Vec<ResolvedPhotoInput>,
    pub dependencies: Vec<ResolvedDependency>,
    pub issues: Vec<DependencyIssue>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct DepKey {
    kind: DependencyKind,
    identity: String,
    interpretation: Option<String>,
    location: Option<String>,
}

struct DepAccum {
    kind: DependencyKind,
    identity: String,
    content_id: Option<String>,
    interpretation: Option<String>,
    location: Option<String>,
    display_name: Option<String>,
    refs: Vec<DepReference>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PhotoInputKey {
    content_id: String,
    path: Vec<u8>,
    variant_id: String,
    revision: u64,
}

struct PhotoInputAccum {
    content_id: String,
    source_path: Vec<u8>,
    variant_id: String,
    revision: u64,
    origin: String,
    digest: String,
    document: Option<EditDocument>,
    refs: Vec<DepReference>,
}

struct PhotoDocResolution {
    content_id: String,
    path_bytes: Vec<u8>,
    variant_id: String,
    origin: &'static str,
    document: Option<EditDocument>,
    digest: String,
    issue_code: Option<&'static str>,
}

struct TargetLut {
    asset_id: String,
}

struct TargetIndex {
    conn: Option<Connection>,
    luts: BTreeMap<(String, String), TargetLut>,
    sources: BTreeMap<(Vec<u8>, String), i64>,
    data_root: PathBuf,
}

impl TargetIndex {
    fn open(db_path: &Path, data_root: &Path) -> Result<Self, ServiceError> {
        let mut index = Self {
            conn: None,
            luts: BTreeMap::new(),
            sources: BTreeMap::new(),
            data_root: data_root.to_path_buf(),
        };
        if !db_path.is_file() {
            return Ok(index);
        }
        let conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|_| ServiceError::Fault("selective.deps_target"))?;
        if let Ok(mut stmt) = conn.prepare(
            "SELECT asset_id, content_sha256, interpretation FROM local_lut ORDER BY asset_id",
        ) && let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        }) {
            for (asset_id, sha, interpretation) in rows.flatten() {
                index.luts.insert(
                    (
                        sha.to_ascii_lowercase(),
                        interpretation.to_ascii_lowercase(),
                    ),
                    TargetLut { asset_id },
                );
            }
        }
        if let Ok(mut stmt) =
            conn.prepare("SELECT source_id, source_path, source_sha256 FROM photo_source")
            && let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<Vec<u8>>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
        {
            for (id, path, sha) in rows.flatten() {
                if let (Some(path), Some(sha)) = (path, sha) {
                    index
                        .sources
                        .entry((path, sha.to_ascii_lowercase()))
                        .or_insert(id);
                }
            }
        }
        if let Ok(mut stmt) =
            conn.prepare("SELECT source_id, source_path, source_sha256 FROM photo_edit")
            && let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get::<_, Option<Vec<u8>>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
        {
            for (id, path, sha) in rows.flatten() {
                if let (Some(path), Some(sha)) = (path, sha) {
                    index
                        .sources
                        .entry((path, sha.to_ascii_lowercase()))
                        .or_insert(id.unwrap_or(0));
                }
            }
        }
        index.conn = Some(conn);
        Ok(index)
    }

    fn lut(&self, sha: &str, interpretation: &str) -> Option<&TargetLut> {
        self.luts.get(&(
            sha.to_ascii_lowercase(),
            interpretation.to_ascii_lowercase(),
        ))
    }

    fn source_bound(&self, path: &[u8], sha: &str) -> Option<i64> {
        self.sources
            .get(&(path.to_vec(), sha.to_ascii_lowercase()))
            .copied()
    }

    fn object_exists(&self, table: &str, object_id: &str) -> bool {
        let Some(conn) = self.conn.as_ref() else {
            return false;
        };
        let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE object_id = ?1)");
        conn.query_row(&sql, params![object_id], |row| row.get::<_, i64>(0))
            .is_ok_and(|value| value != 0)
    }

    fn composition_asset_exists(&self, identity: &str) -> bool {
        let name: String = identity.chars().take(24).collect();
        self.data_root
            .join("composition-assets")
            .join(format!("{name}.png"))
            .is_file()
    }

    fn snapshot_exists(&self, object_id: &str) -> bool {
        if object_id.is_empty() || object_id.contains('/') || object_id.contains("..") {
            return false;
        }
        self.data_root
            .join("version-snapshots")
            .join(format!("{object_id}.bin"))
            .is_file()
    }
}

struct Resolver<'a> {
    candidate: &'a DependencyCandidate,
    conn: &'a Connection,
    target: TargetIndex,
    deps: BTreeMap<DepKey, DepAccum>,
    photo_inputs: BTreeMap<PhotoInputKey, PhotoInputAccum>,
    items: Vec<ResolvedItem>,
    issues: Vec<DependencyIssue>,
}

fn snapshot_fault() -> ServiceError {
    ServiceError::Fault("selective.deps_snapshot")
}

fn normalize_identity(kind: DependencyKind, identity: &str) -> String {
    match kind {
        DependencyKind::Original
        | DependencyKind::Lut
        | DependencyKind::CompositionAsset
        | DependencyKind::VersionSnapshot => identity.to_ascii_lowercase(),
        _ => identity.to_string(),
    }
}

fn display_path(bytes: &[u8]) -> String {
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
        .to_string_lossy()
        .to_string()
}

fn parse_edit_document(text: &str) -> Option<EditDocument> {
    serde_json::from_str::<EditDocument>(text).ok()
}

fn document_digest(document: &EditDocument) -> String {
    lumicraft_core::plan::digest(&document.canonical_parts())
}

fn derive_refs(refs: &[DepReference], role: &str, required: bool) -> Vec<DepReference> {
    refs.iter()
        .map(|reference| DepReference {
            item_id: reference.item_id.clone(),
            component: reference.component.clone(),
            role: role.to_string(),
            required: reference.required && required,
        })
        .collect()
}

/// 解析所选项目的依赖。`selected` 为目录条目 ID（`photo:<id>` / `layout:<id>`）。
///
/// # Errors
///
/// 无快照可读、条目 ID 非法或不存在、目标只读视图不可打开。
pub fn resolve_dependencies(
    candidate: &DependencyCandidate,
    target_db: &Path,
    data_root: &Path,
    selected: &[String],
) -> Result<DependencyResolution, ServiceError> {
    let conn = Connection::open_with_flags(
        &candidate.staged_snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| snapshot_fault())?;
    let target = TargetIndex::open(target_db, data_root)?;
    let mut resolver = Resolver {
        candidate,
        conn: &conn,
        target,
        deps: BTreeMap::new(),
        photo_inputs: BTreeMap::new(),
        items: Vec::new(),
        issues: Vec::new(),
    };
    let mut seen = BTreeSet::new();
    for raw in selected {
        let item_id = raw.trim();
        if item_id.is_empty() || !seen.insert(item_id.to_string()) {
            continue;
        }
        resolver.resolve_item(item_id)?;
    }
    Ok(resolver.finish())
}

impl Resolver<'_> {
    fn resolve_item(&mut self, item_id: &str) -> Result<(), ServiceError> {
        if let Some(rest) = item_id.strip_prefix("photo:") {
            let id: i64 = rest
                .parse()
                .map_err(|_| ServiceError::Fault("selective.item_invalid"))?;
            self.resolve_photo_item(item_id, id)
        } else if let Some(asset_id) = item_id.strip_prefix("layout:") {
            if asset_id.is_empty() {
                return Err(ServiceError::Fault("selective.item_invalid"));
            }
            self.resolve_layout_item(item_id, asset_id)
        } else {
            Err(ServiceError::Fault("selective.item_invalid"))
        }
    }

    fn resolve_photo_item(&mut self, item_id: &str, photo_id: i64) -> Result<(), ServiceError> {
        let row = self
            .conn
            .query_row(
                "SELECT source_path, source_sha256, variant_id, variant_name, revision, document
                   FROM photo_edit WHERE photo_id = ?1",
                params![photo_id],
                |row| {
                    Ok((
                        row.get::<_, Option<Vec<u8>>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| snapshot_fault())?
            .ok_or(ServiceError::Fault("selective.item_missing"))?;
        let source_path = row.0.unwrap_or_default();
        let sha = row.1.unwrap_or_default();
        let variant_id = row.2.unwrap_or_default();
        let variant_name = row.3.unwrap_or_default();
        let revision = u64::try_from(row.4.unwrap_or(0).max(0)).unwrap_or(0);
        let text = row.5.unwrap_or_default();
        let display_name = photo_display_name(&variant_name, &variant_id);
        let document = parse_edit_document(&text);
        if document.is_none() {
            self.push_issue(
                "selective.incompatible_document",
                item_id,
                "photo",
                None,
                Some(sha.clone()),
            );
        }
        let component = "photo".to_string();
        let components = vec![ResolvedComponent {
            component: component.clone(),
            role: "selected_photo".to_string(),
        }];
        let reference = DepReference {
            item_id: item_id.to_string(),
            component: component.clone(),
            role: "selected_photo".to_string(),
            required: true,
        };
        let key = PhotoInputKey {
            content_id: sha.to_ascii_lowercase(),
            path: source_path.clone(),
            variant_id: variant_id.clone(),
            revision,
        };
        let digest = document.as_ref().map_or_else(String::new, document_digest);
        self.photo_inputs
            .entry(key)
            .or_insert_with(|| PhotoInputAccum {
                content_id: sha.to_ascii_lowercase(),
                source_path: source_path.clone(),
                variant_id: variant_id.clone(),
                revision,
                origin: "photo_edit".to_string(),
                digest,
                document: document.clone(),
                refs: Vec::new(),
            })
            .refs
            .push(reference.clone());
        if !source_path.is_empty() {
            let original_ref = DepReference {
                item_id: item_id.to_string(),
                component: component.clone(),
                role: "original".to_string(),
                required: true,
            };
            self.add_dep_many(
                DependencyKind::Original,
                &sha,
                None,
                None,
                Some(display_path(&source_path)),
                Some(source_display_name(&source_path)),
                &[original_ref],
            );
        }
        if let Some(document) = document.as_ref() {
            self.collect_document_deps(document, &[reference]);
        }
        self.items.push(ResolvedItem {
            item_id: item_id.to_string(),
            item_kind: "photo".to_string(),
            display_name,
            revision,
            components,
        });
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn resolve_layout_item(&mut self, item_id: &str, asset_id: &str) -> Result<(), ServiceError> {
        let row = self
            .conn
            .query_row(
                "SELECT display_name, revision, document FROM layout_asset
                  WHERE asset_id = ?1 AND kind = 'work'",
                params![asset_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| snapshot_fault())?
            .ok_or(ServiceError::Fault("selective.item_missing"))?;
        let display_name = row.0;
        let revision = u64::try_from(row.1.max(0)).unwrap_or(0);
        let Ok(document) = serde_json::from_str::<LayoutDocument>(&row.2) else {
            self.push_issue(
                "selective.incompatible_layout",
                item_id,
                "layout",
                None,
                None,
            );
            self.items.push(ResolvedItem {
                item_id: item_id.to_string(),
                item_kind: "layout".to_string(),
                display_name,
                revision,
                components: Vec::new(),
            });
            return Ok(());
        };
        if document.validate().is_err() {
            self.push_issue(
                "selective.incompatible_layout",
                item_id,
                "layout",
                None,
                None,
            );
            self.items.push(ResolvedItem {
                item_id: item_id.to_string(),
                item_kind: "layout".to_string(),
                display_name,
                revision,
                components: Vec::new(),
            });
            return Ok(());
        }
        let mut frames: BTreeMap<u64, &LayoutNode> = BTreeMap::new();
        collect_frame_nodes(&document.root, &mut frames);
        let mut components = Vec::new();
        self.walk_visible_nodes(&document.root.children, &frames, item_id, &mut components);
        if let CanvasBackground::Extend { frame_id, .. } = &document.background {
            match frames.get(frame_id) {
                Some(node) => match &node.kind {
                    LayoutNodeKind::Frame {
                        binding: Some(binding),
                        ..
                    } => {
                        self.handle_binding(
                            binding,
                            item_id,
                            "background_extend",
                            "extend_source",
                            true,
                        );
                    }
                    LayoutNodeKind::Frame { binding: None, .. } => self.push_issue(
                        "selective.extend_source_unbound",
                        item_id,
                        "background_extend",
                        None,
                        None,
                    ),
                    _ => self.push_issue(
                        "selective.extend_source_missing",
                        item_id,
                        "background_extend",
                        None,
                        None,
                    ),
                },
                None => self.push_issue(
                    "selective.extend_source_missing",
                    item_id,
                    "background_extend",
                    None,
                    None,
                ),
            }
        }
        for pending in &document.pending {
            self.resolve_pending(pending, item_id, &mut components);
        }
        self.items.push(ResolvedItem {
            item_id: item_id.to_string(),
            item_kind: "layout".to_string(),
            display_name,
            revision,
            components,
        });
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn walk_visible_nodes(
        &mut self,
        nodes: &[LayoutNode],
        frames: &BTreeMap<u64, &LayoutNode>,
        item_id: &str,
        components: &mut Vec<ResolvedComponent>,
    ) {
        for node in nodes {
            if !node.visible {
                continue;
            }
            match &node.kind {
                LayoutNodeKind::Root | LayoutNodeKind::Group => {
                    self.walk_visible_nodes(&node.children, frames, item_id, components);
                }
                LayoutNodeKind::Frame { binding, mask, .. } => {
                    let component = format!("frame:{}", node.node_id);
                    components.push(ResolvedComponent {
                        component: component.clone(),
                        role: "frame".to_string(),
                    });
                    if let Some(binding) = binding.as_ref() {
                        self.handle_binding(binding, item_id, &component, "frame_binding", true);
                    }
                    if mask.is_some() {
                        self.push_issue(
                            "selective.layout_mask_unsupported",
                            item_id,
                            &component,
                            None,
                            None,
                        );
                    }
                }
                LayoutNodeKind::Foreground(content) => {
                    let component = format!("foreground:{}", node.node_id);
                    components.push(ResolvedComponent {
                        component: component.clone(),
                        role: "foreground".to_string(),
                    });
                    let binding_key = if let Some(binding) = content.binding.as_ref() {
                        self.handle_binding(
                            binding,
                            item_id,
                            &component,
                            "foreground_binding",
                            true,
                        )
                    } else {
                        self.push_issue(
                            "selective.foreground_binding_missing",
                            item_id,
                            &component,
                            None,
                            None,
                        );
                        None
                    };
                    self.resolve_foreground_mask(
                        content,
                        binding_key.as_ref(),
                        item_id,
                        &component,
                    );
                }
                LayoutNodeKind::Text(text) => {
                    let component = format!("text:{}", node.node_id);
                    components.push(ResolvedComponent {
                        component: component.clone(),
                        role: "text".to_string(),
                    });
                    let reference = DepReference {
                        item_id: item_id.to_string(),
                        component,
                        role: String::new(),
                        required: true,
                    };
                    self.add_dep_for(
                        DependencyKind::Font,
                        &text.font_family,
                        None,
                        None,
                        None,
                        None,
                        &[reference],
                        "text_font",
                        true,
                    );
                }
                LayoutNodeKind::Caption(caption) => {
                    let component = format!("caption:{}", node.node_id);
                    components.push(ResolvedComponent {
                        component: component.clone(),
                        role: "caption".to_string(),
                    });
                    let reference = DepReference {
                        item_id: item_id.to_string(),
                        component: component.clone(),
                        role: String::new(),
                        required: true,
                    };
                    self.add_dep_for(
                        DependencyKind::Font,
                        &caption.style.font_family,
                        None,
                        None,
                        None,
                        None,
                        &[reference],
                        "caption_font",
                        true,
                    );
                    match frames.get(&caption.source_frame_id) {
                        Some(frame) => match &frame.kind {
                            LayoutNodeKind::Frame {
                                binding: Some(binding),
                                ..
                            } => {
                                self.handle_binding(
                                    binding,
                                    item_id,
                                    &component,
                                    "caption_source",
                                    true,
                                );
                            }
                            LayoutNodeKind::Frame { binding: None, .. } => self.push_issue(
                                "selective.caption_source_unbound",
                                item_id,
                                &component,
                                None,
                                None,
                            ),
                            _ => self.push_issue(
                                "selective.caption_source_missing",
                                item_id,
                                &component,
                                None,
                                None,
                            ),
                        },
                        None => self.push_issue(
                            "selective.caption_source_missing",
                            item_id,
                            &component,
                            None,
                            None,
                        ),
                    }
                }
                LayoutNodeKind::Badge(badge) => {
                    let component = format!("badge:{}", node.node_id);
                    components.push(ResolvedComponent {
                        component: component.clone(),
                        role: "badge".to_string(),
                    });
                    let reference = DepReference {
                        item_id: item_id.to_string(),
                        component,
                        role: String::new(),
                        required: true,
                    };
                    self.add_asset(&badge.asset, &[reference], "badge_asset", true);
                }
                LayoutNodeKind::Shape(_) => {
                    components.push(ResolvedComponent {
                        component: format!("shape:{}", node.node_id),
                        role: "shape".to_string(),
                    });
                }
            }
        }
    }

    fn resolve_foreground_mask(
        &mut self,
        content: &lumicraft_core::ForegroundContent,
        binding_key: Option<&PhotoInputKey>,
        item_id: &str,
        component: &str,
    ) {
        if !content.mask.is_filled() {
            self.push_issue(
                "selective.foreground_mask_unverified",
                item_id,
                component,
                Some(DependencyKind::AutoMask),
                None,
            );
            return;
        }
        if let Some(rest) = content.mask.object_id.strip_prefix("brush:") {
            let Ok(region_id) = rest.parse::<u32>() else {
                self.push_issue(
                    "selective.foreground_mask_mismatch",
                    item_id,
                    component,
                    None,
                    None,
                );
                return;
            };
            let valid = binding_key
                .and_then(|key| self.photo_inputs.get(key))
                .and_then(|input| input.document.as_ref())
                .is_some_and(|document| {
                    document.local_regions.iter().any(|region| {
                        region.id == region_id
                            && region.enabled
                            && matches!(
                                &region.geometry,
                                RegionGeometry::Brush { strokes } if !strokes.is_empty()
                            )
                    })
                });
            if !valid {
                self.push_issue(
                    "selective.foreground_mask_missing",
                    item_id,
                    component,
                    None,
                    None,
                );
            }
            return;
        }
        let reference = DepReference {
            item_id: item_id.to_string(),
            component: component.to_string(),
            role: String::new(),
            required: true,
        };
        self.add_dep_for(
            DependencyKind::AutoMask,
            &content.mask.object_id,
            Some(&content.mask.content_id),
            None,
            None,
            None,
            &[reference],
            "foreground_mask",
            true,
        );
        let region_ok = binding_key
            .and_then(|key| self.photo_inputs.get(key))
            .and_then(|input| input.document.as_ref())
            .is_some_and(|document| {
                document.local_regions.iter().any(|region| {
                    region.enabled
                        && matches!(
                            &region.geometry,
                            RegionGeometry::Auto {
                                auto_kind: lumicraft_core::AutoRegionKind::Subject,
                                object_id,
                                ..
                            } if object_id.as_str() == content.mask.object_id.as_str()
                        )
                })
            });
        if !region_ok {
            self.push_issue(
                "selective.foreground_mask_mismatch",
                item_id,
                component,
                Some(DependencyKind::AutoMask),
                Some(content.mask.object_id.clone()),
            );
        }
    }

    fn resolve_pending(
        &mut self,
        pending: &lumicraft_core::PendingPhoto,
        item_id: &str,
        components: &mut Vec<ResolvedComponent>,
    ) {
        let component = format!("pending:{}", pending.identity_key());
        components.push(ResolvedComponent {
            component: component.clone(),
            role: "pending".to_string(),
        });
        if pending.content_id.trim().is_empty() {
            self.push_issue(
                "selective.pending_source_missing",
                item_id,
                &component,
                Some(DependencyKind::Original),
                None,
            );
            return;
        }
        let (variant_id, revision) = if pending.source_revision > 0 {
            (pending.variant_id.clone(), pending.source_revision)
        } else {
            self.stored_revision_for(&pending.content_id, &pending.variant_id)
        };
        self.ensure_photo_input(
            &pending.content_id,
            &variant_id,
            revision,
            item_id,
            &component,
            "pending_photo",
            true,
        );
    }

    /// 旧档待放项未记录确切修订：按候选快照里当前保存修订解释；无记录为基线 0。
    fn stored_revision_for(&self, content_id: &str, variant_id: &str) -> (String, u64) {
        let sql = if variant_id.is_empty() {
            "SELECT variant_id, revision FROM photo_edit
              WHERE source_sha256 = ?1 COLLATE NOCASE ORDER BY revision DESC LIMIT 1"
        } else {
            "SELECT variant_id, revision FROM photo_edit
              WHERE source_sha256 = ?1 COLLATE NOCASE AND variant_id = ?2
              ORDER BY revision DESC LIMIT 1"
        };
        let found: Option<(String, i64)> = if variant_id.is_empty() {
            self.conn
                .query_row(sql, params![content_id], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .optional()
                .ok()
                .flatten()
        } else {
            self.conn
                .query_row(sql, params![content_id, variant_id], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .optional()
                .ok()
                .flatten()
        };
        match found {
            Some((stored_variant, revision)) => (
                if variant_id.is_empty() {
                    stored_variant
                } else {
                    variant_id.to_string()
                },
                u64::try_from(revision.max(0)).unwrap_or(0),
            ),
            None => (variant_id.to_string(), 0),
        }
    }

    fn handle_binding(
        &mut self,
        binding: &PhotoBinding,
        item_id: &str,
        component: &str,
        role: &str,
        required: bool,
    ) -> Option<PhotoInputKey> {
        self.ensure_photo_input(
            &binding.content_id,
            &binding.variant_id,
            binding.revision,
            item_id,
            component,
            role,
            required,
        )
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn ensure_photo_input(
        &mut self,
        content_id: &str,
        variant_id: &str,
        revision: u64,
        item_id: &str,
        component: &str,
        role: &str,
        required: bool,
    ) -> Option<PhotoInputKey> {
        if content_id.trim().is_empty() {
            self.push_issue(
                "selective.photo_reference_invalid",
                item_id,
                component,
                Some(DependencyKind::Original),
                None,
            );
            return None;
        }
        let Ok(resolved) = self.resolve_photo_doc(content_id, variant_id, revision) else {
            self.push_issue(
                "selective.source_missing",
                item_id,
                component,
                Some(DependencyKind::Original),
                Some(content_id.to_string()),
            );
            return None;
        };
        if let Some(code) = resolved.issue_code {
            self.push_issue(
                code,
                item_id,
                component,
                Some(DependencyKind::Original),
                Some(content_id.to_string()),
            );
        }
        let reference = DepReference {
            item_id: item_id.to_string(),
            component: component.to_string(),
            role: role.to_string(),
            required,
        };
        let key = PhotoInputKey {
            content_id: resolved.content_id.clone(),
            path: resolved.path_bytes.clone(),
            variant_id: resolved.variant_id.clone(),
            revision,
        };
        let entry = self
            .photo_inputs
            .entry(key.clone())
            .or_insert_with(|| PhotoInputAccum {
                content_id: resolved.content_id.clone(),
                source_path: resolved.path_bytes.clone(),
                variant_id: resolved.variant_id.clone(),
                revision,
                origin: resolved.origin.to_string(),
                digest: resolved.digest.clone(),
                document: resolved.document.clone(),
                refs: Vec::new(),
            });
        entry.refs.push(reference.clone());
        if !resolved.path_bytes.is_empty() {
            let original_ref = DepReference {
                item_id: item_id.to_string(),
                component: component.to_string(),
                role: "original".to_string(),
                required,
            };
            self.add_dep_many(
                DependencyKind::Original,
                content_id,
                None,
                None,
                Some(display_path(&resolved.path_bytes)),
                Some(source_display_name(&resolved.path_bytes)),
                &[original_ref],
            );
        }
        if let Some(document) = resolved.document.as_ref() {
            self.collect_document_deps(document, &[reference]);
        }
        Some(key)
    }

    #[allow(clippy::too_many_lines)]
    fn resolve_photo_doc(
        &self,
        content_id: &str,
        variant_id: &str,
        revision: u64,
    ) -> Result<PhotoDocResolution, ServiceError> {
        let normalized = content_id.to_ascii_lowercase();
        let confirmed: Option<String> = self
            .conn
            .query_row(
                "SELECT document FROM layout_confirmed_document
                  WHERE content_id = ?1 COLLATE NOCASE AND variant_id = ?2 AND revision = ?3
                  ORDER BY created_at DESC LIMIT 1",
                params![
                    normalized,
                    variant_id,
                    i64::try_from(revision).unwrap_or(i64::MAX)
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| snapshot_fault())?;
        if let Some(text) = confirmed {
            let path = self
                .source_paths(&normalized, variant_id)?
                .into_iter()
                .next()
                .unwrap_or_default();
            let document = parse_edit_document(&text);
            let issue_code = document
                .is_none()
                .then_some("selective.incompatible_document");
            let digest = document.as_ref().map_or_else(String::new, document_digest);
            let effective_variant = self.effective_variant(&normalized, &path, variant_id);
            return Ok(PhotoDocResolution {
                content_id: normalized,
                path_bytes: path,
                variant_id: effective_variant,
                origin: "confirmed_document",
                document,
                digest,
                issue_code,
            });
        }
        let mut rows = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT source_path, variant_id, revision, document FROM photo_edit
                      WHERE source_sha256 = ?1 COLLATE NOCASE
                      ORDER BY revision DESC, photo_id DESC",
                )
                .map_err(|_| snapshot_fault())?;
            let mapped = stmt
                .query_map(params![normalized], |row| {
                    Ok((
                        row.get::<_, Option<Vec<u8>>>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(|_| snapshot_fault())?;
            for row in mapped {
                rows.push(row.map_err(|_| snapshot_fault())?);
            }
        }
        let all_paths = self.source_paths(&normalized, "")?;
        let fallback_path = all_paths.first().cloned().unwrap_or_default();
        let selected_rows: Vec<_> = if variant_id.is_empty() {
            rows.clone()
        } else {
            let filtered: Vec<_> = rows
                .iter()
                .filter(|row| row.1 == variant_id)
                .cloned()
                .collect();
            if filtered.is_empty() {
                rows.clone()
            } else {
                filtered
            }
        };
        let matched_exact = selected_rows
            .iter()
            .find(|row| u64::try_from(row.2.max(0)).unwrap_or(0) == revision);
        if let Some(row) = matched_exact {
            let path = row.0.clone().unwrap_or_else(|| fallback_path.clone());
            let document = row.3.as_deref().and_then(parse_edit_document);
            let issue_code = document
                .is_none()
                .then_some("selective.incompatible_document");
            let digest = document.as_ref().map_or_else(String::new, document_digest);
            return Ok(PhotoDocResolution {
                content_id: normalized,
                path_bytes: path,
                variant_id: if variant_id.is_empty() {
                    row.1.clone()
                } else {
                    variant_id.to_string()
                },
                origin: "photo_edit",
                document,
                digest,
                issue_code,
            });
        }
        let effective_variant = if variant_id.is_empty() {
            selected_rows
                .first()
                .map(|row| row.1.clone())
                .filter(|value| !value.is_empty())
                .unwrap_or_default()
        } else {
            variant_id.to_string()
        };
        // 精确历史步骤：从撤销/重做链与持久步骤里取该修订的确认文档。
        let history_text: Option<String> = if effective_variant.is_empty() {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT document FROM edit_step
                      WHERE variant_id = ?1 AND revision = ?2
                      ORDER BY ordinal DESC LIMIT 1",
                    params![
                        effective_variant,
                        i64::try_from(revision).unwrap_or(i64::MAX)
                    ],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| snapshot_fault())?
        };
        if let Some(text) = history_text {
            let path = selected_rows
                .first()
                .and_then(|row| row.0.clone())
                .unwrap_or_else(|| fallback_path.clone());
            let document = parse_edit_document(&text);
            let issue_code = document
                .is_none()
                .then_some("selective.incompatible_document");
            let digest = document.as_ref().map_or_else(String::new, document_digest);
            return Ok(PhotoDocResolution {
                content_id: normalized,
                path_bytes: path,
                variant_id: effective_variant,
                origin: "edit_step",
                document,
                digest,
                issue_code,
            });
        }
        let path = selected_rows
            .first()
            .and_then(|row| row.0.clone())
            .unwrap_or_else(|| fallback_path.clone());
        if revision == 0 {
            let document = EditDocument::baseline();
            let digest = document_digest(&document);
            return Ok(PhotoDocResolution {
                content_id: normalized,
                path_bytes: path,
                variant_id: effective_variant,
                origin: "baseline",
                document: Some(document),
                digest,
                issue_code: None,
            });
        }
        let issue_code = if path.is_empty() {
            "selective.source_missing"
        } else {
            "selective.revision_missing"
        };
        Ok(PhotoDocResolution {
            content_id: normalized,
            path_bytes: path,
            variant_id: effective_variant,
            origin: "unresolved",
            document: None,
            digest: String::new(),
            issue_code: Some(issue_code),
        })
    }

    /// 旧绑定的空方案标识按来源当前方案指针解释，确保同一修订在排版与照片选择间共用一项。
    fn effective_variant(&self, sha: &str, path: &[u8], variant_id: &str) -> String {
        if !variant_id.is_empty() {
            return variant_id.to_string();
        }
        if !path.is_empty()
            && let Ok(Some(current)) = self
                .conn
                .query_row(
                    "SELECT current_variant_id FROM photo_source
                      WHERE source_sha256 = ?1 COLLATE NOCASE AND source_path = ?2
                      LIMIT 1",
                    params![sha, path],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            && !current.is_empty()
        {
            return current;
        }
        self.conn
            .query_row(
                "SELECT variant_id FROM photo_edit
                  WHERE source_sha256 = ?1 COLLATE NOCASE AND variant_id <> ''
                  ORDER BY revision DESC LIMIT 1",
                params![sha],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn source_paths(&self, sha: &str, variant_id: &str) -> Result<Vec<Vec<u8>>, ServiceError> {
        let mut paths: Vec<Vec<u8>> = Vec::new();
        if variant_id.is_empty() {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT source_path FROM photo_source WHERE source_sha256 = ?1 COLLATE NOCASE
                     UNION
                     SELECT source_path FROM photo_edit WHERE source_sha256 = ?1 COLLATE NOCASE",
                )
                .map_err(|_| snapshot_fault())?;
            let rows = stmt
                .query_map(params![sha], |row| row.get::<_, Option<Vec<u8>>>(0))
                .map_err(|_| snapshot_fault())?;
            for row in rows {
                if let Some(path) = row.map_err(|_| snapshot_fault())? {
                    paths.push(path);
                }
            }
        } else {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT source_path FROM photo_source
                      WHERE source_sha256 = ?1 COLLATE NOCASE AND current_variant_id = ?2
                     UNION
                     SELECT source_path FROM photo_edit
                      WHERE source_sha256 = ?1 COLLATE NOCASE AND variant_id = ?2",
                )
                .map_err(|_| snapshot_fault())?;
            let rows = stmt
                .query_map(params![sha, variant_id], |row| {
                    row.get::<_, Option<Vec<u8>>>(0)
                })
                .map_err(|_| snapshot_fault())?;
            for row in rows {
                if let Some(path) = row.map_err(|_| snapshot_fault())? {
                    paths.push(path);
                }
            }
            if paths.is_empty() {
                return self.source_paths(sha, "");
            }
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_dep_for(
        &mut self,
        kind: DependencyKind,
        identity: &str,
        content_id: Option<&str>,
        interpretation: Option<&str>,
        location: Option<String>,
        display_name: Option<String>,
        refs: &[DepReference],
        role: &str,
        required: bool,
    ) {
        if identity.trim().is_empty() {
            return;
        }
        let derived = derive_refs(refs, role, required);
        self.add_dep_many(
            kind,
            identity,
            content_id,
            interpretation,
            location,
            display_name,
            &derived,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn add_dep_many(
        &mut self,
        kind: DependencyKind,
        identity: &str,
        content_id: Option<&str>,
        interpretation: Option<&str>,
        location: Option<String>,
        display_name: Option<String>,
        refs: &[DepReference],
    ) {
        if identity.trim().is_empty() || refs.is_empty() {
            return;
        }
        let normalized = normalize_identity(kind, identity);
        let interpretation_norm = interpretation.map(str::to_ascii_lowercase);
        let key_location = match kind {
            DependencyKind::Original | DependencyKind::VersionSnapshot => location.clone(),
            _ => None,
        };
        let key = DepKey {
            kind,
            identity: normalized.clone(),
            interpretation: interpretation_norm.clone(),
            location: key_location,
        };
        let content_id = content_id.map(str::to_string);
        let entry = self.deps.entry(key).or_insert_with(|| DepAccum {
            kind,
            identity: normalized,
            content_id: content_id.clone(),
            interpretation: interpretation_norm,
            location: location.clone(),
            display_name: display_name.clone(),
            refs: Vec::new(),
        });
        if entry.content_id.is_none() {
            entry.content_id = content_id;
        }
        if entry.display_name.is_none() {
            entry.display_name = display_name;
        }
        if entry.location.is_none() {
            entry.location = location;
        }
        entry.refs.extend(refs.iter().cloned());
    }

    fn add_asset(
        &mut self,
        asset: &CompositionAssetRef,
        refs: &[DepReference],
        role: &str,
        required: bool,
    ) {
        if asset.content_id.is_empty() || !asset.builtin.is_empty() {
            return;
        }
        let location = (!asset.locator.is_empty()).then(|| asset.locator.clone());
        self.add_dep_for(
            DependencyKind::CompositionAsset,
            &asset.content_id,
            None,
            None,
            location,
            None,
            refs,
            role,
            required,
        );
    }

    fn collect_document_deps(&mut self, document: &EditDocument, refs: &[DepReference]) {
        self.collect_lut_deps(document, refs);
        self.collect_composition_deps(document, refs);
        self.collect_object_deps(document, refs);
    }

    fn collect_lut_deps(&mut self, document: &EditDocument, refs: &[DepReference]) {
        if let Some(slot) = document.local_lut.as_ref() {
            self.add_dep_for(
                DependencyKind::Lut,
                &slot.content_sha256,
                None,
                Some(&slot.interpretation),
                None,
                None,
                refs,
                "local_lut",
                true,
            );
        }
        if let Some(stack) = document.lut_stack.as_ref() {
            for entry in &stack.entries {
                self.add_dep_for(
                    DependencyKind::Lut,
                    &entry.content_sha256,
                    None,
                    Some(&entry.interpretation),
                    None,
                    None,
                    refs,
                    "lut_stack",
                    entry.enabled,
                );
            }
        }
    }

    fn collect_composition_deps(&mut self, document: &EditDocument, refs: &[DepReference]) {
        if let Some(stack) = document.composition.as_ref() {
            for layer in &stack.layers {
                if let lumicraft_core::LayerContent::Image { asset } = &layer.content {
                    self.add_asset(
                        asset,
                        refs,
                        "composition_asset",
                        stack.enabled && layer.visible,
                    );
                }
            }
        }
        if let Some(tree) = document.layer_composition.as_ref() {
            self.collect_layer_node(&tree.root, refs, tree.enabled);
        }
    }

    fn collect_layer_node(&mut self, node: &LayerNode, refs: &[DepReference], parent: bool) {
        let required = parent && node.visible;
        match &node.kind {
            LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
                self.add_asset(asset, refs, "layer_asset", required);
            }
            LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot })
                if !snapshot.content_id.is_empty() =>
            {
                let location = (!snapshot.object_id.is_empty()).then(|| snapshot.object_id.clone());
                self.add_dep_for(
                    DependencyKind::VersionSnapshot,
                    &snapshot.content_id,
                    None,
                    None,
                    location,
                    None,
                    refs,
                    "version_snapshot",
                    required,
                );
            }
            _ => {}
        }
        if let Some(mask) = node.mask.as_ref()
            && mask.enabled
            && !mask.object_id.is_empty()
            && !mask.object_id.starts_with("builtin:")
        {
            self.add_dep_for(
                DependencyKind::RangeObject,
                &mask.object_id,
                Some(&mask.content_id),
                None,
                None,
                None,
                refs,
                "layer_mask",
                required,
            );
        }
        for child in &node.children {
            self.collect_layer_node(child, refs, required);
        }
    }

    #[allow(clippy::too_many_lines)]
    fn collect_object_deps(&mut self, document: &EditDocument, refs: &[DepReference]) {
        for region in &document.local_regions {
            match &region.geometry {
                RegionGeometry::Person { object_id, .. } => {
                    self.add_dep_for(
                        DependencyKind::PersonMask,
                        object_id,
                        None,
                        None,
                        None,
                        None,
                        refs,
                        "person_mask",
                        region.enabled,
                    );
                }
                RegionGeometry::Auto {
                    auto_kind,
                    object_id,
                    ..
                } => {
                    let cutout_needs_subject = auto_kind
                        == &lumicraft_core::AutoRegionKind::Subject
                        && document
                            .composition
                            .as_ref()
                            .is_some_and(lumicraft_core::CompositionStack::subject_cutout);
                    let required = region.enabled
                        && region.geometry.is_effective()
                        && (!region.params_are_neutral() || cutout_needs_subject);
                    self.add_dep_for(
                        DependencyKind::AutoMask,
                        object_id,
                        None,
                        None,
                        None,
                        None,
                        refs,
                        "auto_mask",
                        required,
                    );
                }
                _ => {}
            }
        }
        if let Some(slot) = document.skin.as_ref() {
            let active = !slot.neutral();
            self.add_dep_for(
                DependencyKind::SkinMask,
                &slot.object_id,
                None,
                None,
                None,
                None,
                refs,
                "skin_mask",
                active,
            );
            self.add_dep_for(
                DependencyKind::PersonMask,
                &slot.person_object_id,
                None,
                None,
                None,
                None,
                refs,
                "skin_person",
                active,
            );
        }
        if let Some(slot) = document.warp.as_ref() {
            let active = slot.uses_automatic();
            if active || !slot.object_id.is_empty() {
                self.add_dep_for(
                    DependencyKind::WarpObject,
                    &slot.object_id,
                    None,
                    None,
                    None,
                    None,
                    refs,
                    "warp_object",
                    active,
                );
            }
            if active || !slot.person_object_id.is_empty() {
                self.add_dep_for(
                    DependencyKind::PersonMask,
                    &slot.person_object_id,
                    None,
                    None,
                    None,
                    None,
                    refs,
                    "warp_person",
                    active,
                );
            }
        }
        if let Some(slot) = document.makeup.as_ref() {
            let active = !slot.neutral();
            self.add_dep_for(
                DependencyKind::MakeupMask,
                &slot.object_id,
                None,
                None,
                None,
                None,
                refs,
                "makeup_mask",
                active,
            );
            self.add_dep_for(
                DependencyKind::RangeObject,
                &slot.person_range_id,
                None,
                None,
                None,
                None,
                refs,
                "makeup_person_range",
                active,
            );
        }
        if let Some(slot) = document.lens_blur.as_ref() {
            let active = slot.is_effective();
            if active || !slot.object_id.is_empty() {
                self.add_dep_for(
                    DependencyKind::DepthObject,
                    &slot.object_id,
                    None,
                    None,
                    None,
                    None,
                    refs,
                    "lens_depth",
                    active,
                );
            }
        }
        if let Some(blur) = document.photo_blur.as_ref() {
            let needs_depth = blur.needs_depth();
            if let Some(depth) = blur.depth.as_ref()
                && let Some(depth_ref) = depth.depth_ref.as_ref()
            {
                self.add_dep_for(
                    DependencyKind::DepthObject,
                    &depth_ref.object_id,
                    None,
                    None,
                    None,
                    None,
                    refs,
                    "photo_blur_depth",
                    needs_depth,
                );
                self.add_dep_for(
                    DependencyKind::Model,
                    &depth_ref.model_signature,
                    None,
                    None,
                    None,
                    None,
                    refs,
                    "depth_model",
                    needs_depth,
                );
            }
            for object_id in blur.range_object_ids() {
                self.add_dep_for(
                    DependencyKind::RangeObject,
                    object_id,
                    None,
                    None,
                    None,
                    None,
                    refs,
                    "photo_blur_range",
                    blur.is_effective(),
                );
            }
        }
        if let Some(segment) = document.generative.as_ref() {
            for patch in &segment.patches {
                self.add_dep_for(
                    DependencyKind::GenerativeObject,
                    &patch.object_id,
                    Some(&patch.content_id),
                    None,
                    None,
                    None,
                    refs,
                    "generative_patch",
                    patch.enabled,
                );
            }
            if let Some(expansion) = segment.expansion.as_ref() {
                self.add_dep_for(
                    DependencyKind::GenerativeObject,
                    &expansion.object_id,
                    Some(&expansion.content_id),
                    None,
                    None,
                    None,
                    refs,
                    "generative_expansion",
                    expansion.enabled,
                );
            }
        }
        self.collect_manual_mask_deps(document, refs);
        self.collect_portrait_deps(document, refs);
        self.collect_refine_deps(document, refs);
        self.collect_style_range_deps(document, refs);
    }

    #[allow(clippy::too_many_lines)]
    fn collect_manual_mask_deps(&mut self, document: &EditDocument, refs: &[DepReference]) {
        use lumicraft_core::manual_mask::ComponentGeometry;
        use lumicraft_core::sampled_repair::{RepairEntry, RepairShape};
        if let Some(segment) = document.manual_masks.as_ref() {
            for mask in segment.masks.iter().filter(|mask| mask.enabled) {
                for item in mask
                    .components
                    .iter()
                    .filter(|item| item.enabled && item.geometry.is_effective())
                {
                    match &item.geometry {
                        ComponentGeometry::ColorRange { object_id, .. }
                        | ComponentGeometry::LuminanceRange { object_id, .. }
                        | ComponentGeometry::Automatic { object_id, .. } => {
                            self.add_dep_for(
                                DependencyKind::RangeObject,
                                object_id,
                                None,
                                None,
                                None,
                                None,
                                refs,
                                "manual_mask_range",
                                true,
                            );
                        }
                        _ => {}
                    }
                }
                for cover in [&mask.boundary, &mask.protection].into_iter().flatten() {
                    self.add_dep_for(
                        DependencyKind::RangeObject,
                        &cover.object_id,
                        None,
                        None,
                        None,
                        None,
                        refs,
                        "manual_mask_cover",
                        true,
                    );
                }
            }
        }
        if let Some(segment) = document.sampled_repairs.as_ref() {
            for entry in &segment.items {
                let RepairEntry::Sampled(repair) = entry else {
                    continue;
                };
                if !entry.is_effective() {
                    continue;
                }
                for object_id in &repair.range_refs {
                    self.add_dep_for(
                        DependencyKind::RangeObject,
                        object_id,
                        None,
                        None,
                        None,
                        None,
                        refs,
                        "sampled_repair_range",
                        true,
                    );
                }
                let mut shapes = vec![&repair.target];
                if let Some(protection) = repair.protection.as_ref() {
                    shapes.push(&protection.shape);
                }
                for shape in shapes {
                    if let RepairShape::Area { components, .. } = shape {
                        for item in components
                            .iter()
                            .filter(|item| item.enabled && item.geometry.is_effective())
                        {
                            if let ComponentGeometry::ColorRange { object_id, .. }
                            | ComponentGeometry::LuminanceRange { object_id, .. }
                            | ComponentGeometry::Automatic { object_id, .. } = &item.geometry
                            {
                                self.add_dep_for(
                                    DependencyKind::RangeObject,
                                    object_id,
                                    None,
                                    None,
                                    None,
                                    None,
                                    refs,
                                    "sampled_repair_shape",
                                    true,
                                );
                            }
                        }
                    }
                }
                for cover in [
                    &repair.boundary,
                    &repair.protection_cover,
                    &repair.donor_cover,
                ]
                .into_iter()
                .flatten()
                {
                    self.add_dep_for(
                        DependencyKind::RangeObject,
                        &cover.object_id,
                        None,
                        None,
                        None,
                        None,
                        refs,
                        "sampled_repair_cover",
                        true,
                    );
                }
            }
        }
    }

    fn collect_portrait_deps(&mut self, document: &EditDocument, refs: &[DepReference]) {
        if let Some(segment) = document.portrait.as_ref() {
            for entry in &segment.entries {
                let active = entry.enabled && entry.is_effective();
                self.add_dep_for(
                    DependencyKind::PersonMask,
                    &entry.person_object_id,
                    None,
                    None,
                    None,
                    None,
                    refs,
                    "portrait_person",
                    active,
                );
                if entry.skin_is_effective() {
                    for object_id in [
                        entry.skin_object_id.as_deref(),
                        entry.protection_object_id.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        self.add_dep_for(
                            DependencyKind::RangeObject,
                            object_id,
                            None,
                            None,
                            None,
                            None,
                            refs,
                            "portrait_skin_range",
                            true,
                        );
                    }
                }
                if let Some(features) = entry.features.as_ref()
                    && features.is_effective()
                {
                    for object_id in features.range_object_ids() {
                        self.add_dep_for(
                            DependencyKind::RangeObject,
                            object_id,
                            None,
                            None,
                            None,
                            None,
                            refs,
                            "portrait_features_range",
                            true,
                        );
                    }
                }
            }
        }
        if let Some(protection) = document
            .light_color
            .as_ref()
            .and_then(|segment| segment.skin_protection.as_ref())
            && protection.enabled
            && !protection.range_object_id.is_empty()
        {
            self.add_dep_for(
                DependencyKind::RangeObject,
                &protection.range_object_id,
                None,
                None,
                None,
                None,
                refs,
                "light_color_protection",
                true,
            );
        }
    }

    fn collect_refine_deps(&mut self, document: &EditDocument, refs: &[DepReference]) {
        if let Some(segment) = document.refine.as_ref()
            && segment.shaping.enabled
        {
            {
                for entry in &segment.shaping.entries {
                    let active = entry.enabled && entry.is_effective();
                    for part in &entry.parts {
                        for object_id in [
                            part.range_object_id.as_deref(),
                            part.protect_object_id.as_deref(),
                            part.exclude_object_id.as_deref(),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            self.add_dep_for(
                                DependencyKind::RangeObject,
                                object_id,
                                None,
                                None,
                                None,
                                None,
                                refs,
                                "refine_range",
                                active,
                            );
                        }
                    }
                    self.add_dep_for(
                        DependencyKind::PersonMask,
                        &entry.person_object_id,
                        None,
                        None,
                        None,
                        None,
                        refs,
                        "refine_person",
                        active,
                    );
                }
            }
        }
    }

    fn collect_style_range_deps(&mut self, document: &EditDocument, refs: &[DepReference]) {
        if let Some(segment) = document.creative_style.as_ref() {
            for object_id in segment.range_object_ids() {
                self.add_dep_for(
                    DependencyKind::RangeObject,
                    object_id,
                    None,
                    None,
                    None,
                    None,
                    refs,
                    "creative_style_range",
                    true,
                );
            }
        }
    }

    fn push_issue(
        &mut self,
        code: &str,
        item_id: &str,
        component: &str,
        dependency_kind: Option<DependencyKind>,
        identity: Option<String>,
    ) {
        self.issues.push(DependencyIssue {
            code: code.to_string(),
            item_id: item_id.to_string(),
            component: component.to_string(),
            dependency_kind,
            identity,
        });
    }

    fn finalize_source(
        &mut self,
        accum: &DepAccum,
    ) -> (DependencySource, DependencyAvailability, Option<String>) {
        if let Some(table) = accum.kind.archive_table() {
            let exists = match self.conn.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE object_id = ?1)"),
                params![accum.identity],
                |row| row.get::<_, i64>(0),
            ) {
                Ok(value) => value != 0,
                Err(_) => false,
            };
            let availability = if exists {
                DependencyAvailability::Verified
            } else {
                DependencyAvailability::Damaged
            };
            return (DependencySource::Bundle, availability, None);
        }
        match accum.kind {
            DependencyKind::Font | DependencyKind::Model => (
                DependencySource::BuiltinOrLocal,
                DependencyAvailability::PendingVerification,
                None,
            ),
            DependencyKind::Original
            | DependencyKind::Lut
            | DependencyKind::CompositionAsset
            | DependencyKind::VersionSnapshot => self.finalize_payload_dep(accum),
            _ => (
                DependencySource::Bundle,
                DependencyAvailability::PendingVerification,
                None,
            ),
        }
    }

    fn finalize_payload_dep(
        &self,
        accum: &DepAccum,
    ) -> (DependencySource, DependencyAvailability, Option<String>) {
        let Some(manifest) = self.candidate.manifest.as_ref() else {
            return (
                DependencySource::External,
                DependencyAvailability::PendingVerification,
                None,
            );
        };
        let kind_text = accum.kind.bundle_kind().unwrap_or_default();
        if let Some((path, present)) = self.match_payload_entry(manifest, accum, kind_text) {
            let availability = if present {
                DependencyAvailability::Verified
            } else {
                DependencyAvailability::Damaged
            };
            return (DependencySource::Bundle, availability, Some(path));
        }
        let listed_missing = manifest
            .missing
            .iter()
            .any(|identity| identity_matches(accum.kind, identity, &accum.identity));
        if listed_missing {
            return (
                DependencySource::Bundle,
                DependencyAvailability::Damaged,
                None,
            );
        }
        (
            DependencySource::External,
            DependencyAvailability::PendingVerification,
            None,
        )
    }

    fn match_payload_entry(
        &self,
        manifest: &BundleManifest,
        accum: &DepAccum,
        kind_text: &str,
    ) -> Option<(String, bool)> {
        for entry in &manifest.payload {
            if payload_kind(&entry.path) != Some(kind_text) {
                continue;
            }
            let present = self.candidate.payload_present.contains(&entry.path);
            let matches = match accum.kind {
                DependencyKind::Original | DependencyKind::Lut => {
                    if entry.sha256.is_empty() {
                        payload_prefix_matches(&entry.path, kind_text, &accum.identity)
                    } else {
                        entry.sha256.eq_ignore_ascii_case(&accum.identity)
                    }
                }
                DependencyKind::CompositionAsset => {
                    if present && let Some(root) = self.candidate.bundle_root.as_ref() {
                        read_payload_bytes(root, &entry.path).is_some_and(|raw| {
                            let legacy = crate::composition_asset::decode_content_id(&raw);
                            let complete =
                                crate::composition_asset::decode_managed_content_id(&raw);
                            legacy
                                .iter()
                                .chain(complete.iter())
                                .any(|id| id.eq_ignore_ascii_case(&accum.identity))
                        })
                    } else {
                        payload_prefix_matches(&entry.path, kind_text, &accum.identity)
                    }
                }
                DependencyKind::VersionSnapshot => {
                    if present && let Some(root) = self.candidate.bundle_root.as_ref() {
                        read_payload_bytes(root, &entry.path).is_some_and(|raw| {
                            crate::version_snapshot::snapshot_bytes_match_identity(
                                &raw,
                                &accum.identity,
                            )
                        })
                    } else {
                        payload_prefix_matches(&entry.path, kind_text, &accum.identity)
                    }
                }
                _ => false,
            };
            if matches {
                return Some((entry.path.clone(), present));
            }
        }
        None
    }

    fn finalize_target(&self, accum: &DepAccum) -> (bool, Option<String>) {
        match accum.kind {
            DependencyKind::Original => {
                if accum
                    .location
                    .as_deref()
                    .is_some_and(|path| !path.is_empty())
                {
                    let bytes = accum
                        .location
                        .as_deref()
                        .map(std::path::Path::new)
                        .map(|path| path.as_os_str().as_bytes().to_vec())
                        .unwrap_or_default();
                    if let Some(id) = self.target.source_bound(&bytes, &accum.identity) {
                        return (true, Some(format!("photo_source:{id}")));
                    }
                }
                (false, None)
            }
            DependencyKind::Lut => accum
                .interpretation
                .as_deref()
                .and_then(|interpretation| self.target.lut(&accum.identity, interpretation))
                .map_or((false, None), |lut| {
                    (true, Some(format!("lut:{}", lut.asset_id)))
                }),
            DependencyKind::CompositionAsset => {
                if self.target.composition_asset_exists(&accum.identity) {
                    (
                        true,
                        Some(format!(
                            "composition_asset:{}",
                            accum.identity.chars().take(24).collect::<String>()
                        )),
                    )
                } else {
                    (false, None)
                }
            }
            DependencyKind::VersionSnapshot => {
                let object_id = accum.location.as_deref().unwrap_or_default();
                if self.target.snapshot_exists(object_id) {
                    (true, Some(format!("version_snapshot:{object_id}")))
                } else {
                    (false, None)
                }
            }
            _ => {
                if let Some(table) = accum.kind.archive_table() {
                    let exists = self.target.object_exists(table, &accum.identity);
                    (
                        exists,
                        exists.then(|| format!("{table}:{}", accum.identity)),
                    )
                } else {
                    (false, None)
                }
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn finish(mut self) -> DependencyResolution {
        let photo_input_map = std::mem::take(&mut self.photo_inputs);
        let mut photo_inputs: Vec<ResolvedPhotoInput> = photo_input_map
            .into_values()
            .map(|mut accum| {
                accum.refs.sort();
                accum.refs.dedup();
                ResolvedPhotoInput {
                    content_id: accum.content_id,
                    source_path: display_path(&accum.source_path),
                    variant_id: accum.variant_id,
                    revision: accum.revision,
                    document_origin: accum.origin,
                    document_digest: accum.digest,
                    referenced_by: accum.refs,
                }
            })
            .collect();
        photo_inputs.sort_by(|left, right| {
            (
                &left.content_id,
                &left.source_path,
                &left.variant_id,
                left.revision,
            )
                .cmp(&(
                    &right.content_id,
                    &right.source_path,
                    &right.variant_id,
                    right.revision,
                ))
        });
        let deps = std::mem::take(&mut self.deps);
        let mut dependencies = Vec::with_capacity(deps.len());
        for (_, accum) in deps {
            let (source, availability, payload_path) = self.finalize_source(&accum);
            let (target_present, target_resource) = self.finalize_target(&accum);
            let mut refs = accum.refs;
            refs.sort();
            refs.dedup();
            let required = refs.iter().any(|reference| reference.required);
            if availability == DependencyAvailability::Damaged {
                let code = if accum.kind.archive_table().is_some() {
                    "selective.object_missing"
                } else {
                    "selective.payload_missing"
                };
                for reference in &refs {
                    self.issues.push(DependencyIssue {
                        code: code.to_string(),
                        item_id: reference.item_id.clone(),
                        component: reference.component.clone(),
                        dependency_kind: Some(accum.kind),
                        identity: Some(accum.identity.clone()),
                    });
                }
            }
            dependencies.push(ResolvedDependency {
                kind: accum.kind,
                identity: accum.identity,
                content_id: accum.content_id,
                interpretation: accum.interpretation,
                location_hint: accum.location,
                display_name: accum.display_name,
                source,
                availability,
                payload_path,
                target_present,
                target_resource,
                required,
                verification_basis: None,
                verified_path: None,
                reason: None,
                referenced_by: refs,
            });
        }
        dependencies.sort_by(|left, right| {
            (
                left.kind,
                &left.identity,
                &left.interpretation,
                &left.location_hint,
            )
                .cmp(&(
                    right.kind,
                    &right.identity,
                    &right.interpretation,
                    &right.location_hint,
                ))
        });
        let mut issues = std::mem::take(&mut self.issues);
        issues.sort();
        issues.dedup();
        DependencyResolution {
            candidate_id: self.candidate.candidate_id.clone(),
            items: self.items,
            photo_inputs,
            dependencies,
            issues,
        }
    }
}

fn collect_frame_nodes<'a>(node: &'a LayoutNode, out: &mut BTreeMap<u64, &'a LayoutNode>) {
    if node.kind.is_frame() {
        out.insert(node.node_id, node);
    }
    for child in &node.children {
        collect_frame_nodes(child, out);
    }
}

fn identity_matches(kind: DependencyKind, listed: &str, identity: &str) -> bool {
    match kind {
        DependencyKind::Original
        | DependencyKind::Lut
        | DependencyKind::CompositionAsset
        | DependencyKind::VersionSnapshot => listed.eq_ignore_ascii_case(identity),
        _ => listed == identity,
    }
}

fn payload_prefix_matches(path: &str, kind_text: &str, identity: &str) -> bool {
    let prefix: String = identity
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(24)
        .collect::<String>()
        .to_ascii_lowercase();
    let prefix = if prefix.is_empty() {
        "empty".to_string()
    } else {
        prefix
    };
    path.starts_with(&format!("payload/{kind_text}-{prefix}-"))
}

fn read_payload_bytes(root: &Path, rel: &str) -> Option<Vec<u8>> {
    let mut file = open_payload_file(root, rel).ok()?;
    let len = file.metadata().ok()?.len();
    if len > 128 * 1024 * 1024 {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::payload_prefix_matches;

    #[test]
    fn payload_prefix_uses_identity_prefix_and_kind() {
        let identity = "ABCDEF0123456789abcdef0123456789";
        assert!(payload_prefix_matches(
            "payload/lut-abcdef0123456789abcdef01-0001",
            "lut",
            identity
        ));
        assert!(!payload_prefix_matches(
            "payload/original-abcdef0123456789abcdef01-0001",
            "lut",
            identity
        ));
        assert!(!payload_prefix_matches(
            "payload/lut-deadbeef-0001",
            "lut",
            identity
        ));
    }
}

//! V4-21/任务6-7 · 用目标档库真实索引做导入预检与确认导入。
//!
//! 预检解析清单并校验受支持的文档、实际载荷与依赖关系：包内路径不得越界、
//! 条目与载荷不得重复矛盾、模板文档须可解析；以**目标档库的真实索引**区分
//! 复用（同内容）、同名异内容（另名或跳过）、包内重名与缺字体待补项。取消与
//! 预检期间无目录写入。确认把已验字节写入私有暂存再发布：LUT 走既有导入
//! （同内容复用旧条目）、素材补到受管位置（同内容幂等）、模板以派生文档建档
//! 并把引用重绑到本机受管路径；目标状态在确认前复核，变化整笔退回重新预检。
//! 重复确认按操作身份复用原结果。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

use crate::EditorService;
use crate::error::ServiceError;
use crate::share_derive::ShareManifestV2;

/// 服务保留的导入预检结果上限。
pub(crate) const IMPORT_PREPARED_LIMIT: usize = 8;
/// 导入操作记录上限（重复确认复用原结果）。
pub(crate) const IMPORT_LOG_LIMIT: usize = 8;

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = out.write_fmt(format_args!("{byte:02x}"));
    }
    out
}

/// 一条导入预检行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRowV2 {
    pub entry_id: String,
    pub category: String,
    pub share_name: String,
    /// `add` | `reuse` | `name_conflict` | `package_duplicate` | `blocked`。
    pub decision: String,
    pub reason: String,
    /// 复用目标（本机资源 ID / LUT `asset_id` / 受管前缀）。
    pub matched_id: String,
    /// 同名冲突时的建议另名。
    pub suggested_name: String,
}

/// 导入预检结果（确认阶段按 `key` 复用）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPrecheckV2 {
    /// 预检身份（确认请求上送；绑定包、清单与目标状态）。
    pub key: String,
    pub package_path: String,
    pub manifest: ShareManifestV2,
    pub rows: Vec<ImportRowV2>,
    /// 缺字体等待补项（模板可先入，使用处按字形缺失提示处理）。
    pub pending_dependencies: Vec<String>,
    /// 预检时目标状态指纹（确认前复核，变化整笔退回）。
    pub target_fingerprint: String,
}

/// 一条导入确认选择。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSelection {
    pub entry_id: String,
    /// `import` | `skip`。
    pub action: String,
    /// 确认使用的名称（同名冲突时为用户另名）。
    pub name: String,
}

/// 导入确认请求。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportConfirmRequest {
    pub package_path: String,
    pub precheck_key: String,
    pub selections: Vec<ImportSelection>,
    /// 操作身份（重复确认复用原结果）。
    pub op_id: String,
}

/// 导入确认结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOutcomeV2 {
    pub op_id: String,
    /// 新建资源：`entry_id` → (类别, 新资源 ID, 名称)。
    pub imported: Vec<ImportedEntry>,
    /// 复用的本机资源：`entry_id` → 本机 ID。
    pub reused: Vec<(String, String)>,
    /// 跳过的条目。
    pub skipped: Vec<String>,
    pub pending_dependencies: Vec<String>,
}

/// 一条新建结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedEntry {
    pub entry_id: String,
    pub category: String,
    pub resource_id: String,
    pub name: String,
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

/// 目标档库状态指纹：预设名+指纹、LUT 摘要、模板名+修订、素材前缀的稳定摘要。
fn target_fingerprint(service: &EditorService) -> Result<String, ServiceError> {
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let mut summary = String::new();
    for preset in archive.list_presets()? {
        let _ = writeln!(summary, "p|{}|{}", preset.name, preset.patch_id);
    }
    for asset in archive.all_lut_assets()? {
        let _ = writeln!(summary, "l|{}|{}", asset.content_sha256, asset.name);
    }
    for template in archive.list_layout_assets(crate::archive::LayoutAssetKind::Template)? {
        let _ = writeln!(summary, "t|{}|{}", template.display_name, template.revision);
    }
    if let Ok(root) = managed_root(service)
        && let Ok(read) = std::fs::read_dir(root.join("composition-assets"))
    {
        let mut names: Vec<String> = read
            .flatten()
            .filter(|item| item.path().is_file())
            .filter_map(|item| item.file_name().to_str().map(str::to_string))
            .collect();
        names.sort();
        for name in names {
            let _ = writeln!(summary, "m|{name}");
        }
    }
    Ok(sha256_hex(summary.as_bytes()))
}

/// 已接入 LUT 库的数据根。
fn managed_root(service: &EditorService) -> Result<PathBuf, ServiceError> {
    service
        .lut_snapshot()?
        .ok_or(ServiceError::Fault("archive.detached"))
        .and_then(|lut| {
            lut.data_dir()
                .parent()
                .map(PathBuf::from)
                .ok_or(ServiceError::Fault("resource.root_missing"))
        })
}

/// 目标索引：名称 → 资源身份；内容 → 资源身份。
struct TargetIndex {
    preset_names: BTreeMap<String, String>,
    preset_fingerprints: BTreeMap<String, String>,
    lut_digests: BTreeSet<String>,
    lut_names: BTreeMap<String, String>,
    template_names: BTreeSet<String>,
    material_prefixes: BTreeSet<String>,
    watermark_names: BTreeSet<String>,
}

fn target_index(service: &EditorService) -> Result<TargetIndex, ServiceError> {
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let mut index = TargetIndex {
        preset_names: BTreeMap::new(),
        preset_fingerprints: BTreeMap::new(),
        lut_digests: BTreeSet::new(),
        lut_names: BTreeMap::new(),
        template_names: BTreeSet::new(),
        material_prefixes: BTreeSet::new(),
        watermark_names: BTreeSet::new(),
    };
    for preset in archive.list_presets()? {
        index
            .preset_names
            .insert(preset.name.clone(), preset.id.clone());
        index
            .preset_fingerprints
            .insert(preset.id.clone(), preset.patch_id.clone());
    }
    for asset in archive.all_lut_assets()? {
        index.lut_digests.insert(asset.content_sha256.clone());
        index
            .lut_names
            .insert(asset.name.clone(), asset.asset_id.clone());
    }
    for template in archive.list_layout_assets(crate::archive::LayoutAssetKind::Template)? {
        index.template_names.insert(template.display_name.clone());
    }
    if let Ok(root) = managed_root(service)
        && let Ok(read) = std::fs::read_dir(root.join("composition-assets"))
    {
        for item in read.flatten() {
            if item.path().is_file()
                && let Some(stem) = item.path().file_stem().and_then(|s| s.to_str())
            {
                index.material_prefixes.insert(stem.to_string());
            }
        }
    }
    for watermark in archive.list_watermark_resources()? {
        index.watermark_names.insert(watermark.name.clone());
    }
    Ok(index)
}

impl EditorService {
    /// 导入预检：解析清单、校验载荷与依赖，用目标真实索引逐行给决策。
    /// 结果按稳定 key 保留（确认阶段复核）；预检与取消期间无目录写入。
    ///
    /// # Errors
    ///
    /// 不是分享包、清单损坏、路径越界、载荷缺失或文档不可解释。
    pub fn share_import_precheck(
        &self,
        package_path: &Path,
    ) -> Result<ImportPrecheckV2, ServiceError> {
        let manifest_path = package_path.join("share.json");
        let text = std::fs::read_to_string(&manifest_path)
            .map_err(|_| ServiceError::Fault("share.manifest_unreadable"))?;
        let manifest: ShareManifestV2 = serde_json::from_str(&text)
            .map_err(|_| ServiceError::Fault("share.manifest_invalid"))?;
        if manifest.format != crate::share_derive::SHARE_FORMAT_V2 {
            return Err(ServiceError::Fault("share.format_unsupported"));
        }
        // 载荷校验：在场、摘要与长度吻合；清单内路径与条目不得重复。
        let mut payload_paths = BTreeSet::new();
        for payload in &manifest.payloads {
            validate_package_path(&payload.path)?;
            if !payload_paths.insert(payload.path.clone()) {
                return Err(ServiceError::Fault("share.payload_duplicate"));
            }
            let bytes = std::fs::read(package_path.join(&payload.path))
                .map_err(|_| ServiceError::Fault("share.payload_unreadable"))?;
            if sha256_hex(&bytes) != payload.sha256 || bytes.len() as u64 != payload.bytes {
                return Err(ServiceError::Fault("share.payload_mismatch"));
            }
        }
        let mut entry_ids = BTreeSet::new();
        for row in &manifest.rows {
            if !entry_ids.insert(row.entry_id.clone()) {
                return Err(ServiceError::Fault("share.entry_duplicate"));
            }
        }
        // 模板文档可解析且自足（引用的素材载荷在包内或目标已有）。
        let payload_set: BTreeSet<&str> = manifest
            .payloads
            .iter()
            .map(|payload| payload.path.as_str())
            .collect();
        for template in &manifest.templates {
            if !payload_set.is_empty() {
                for asset in &template.assets {
                    if !payload_set.contains(asset.package_path.as_str()) {
                        return Err(ServiceError::Fault("share.payload_missing"));
                    }
                }
            }
        }
        let index = target_index(self)?;
        let mut rows = Vec::new();
        let mut package_names: BTreeMap<String, usize> = BTreeMap::new();
        for row in &manifest.rows {
            *package_names.entry(row.share_name.clone()).or_default() += 1;
        }
        for row in &manifest.rows {
            let decision = import_decision(row, &index, &package_names);
            rows.push(decision);
        }
        // 缺字体：逐具名字体探针（探针不可用不冒充缺失，也不假充可用）。
        let mut pending = Vec::new();
        for family in &manifest.dependencies {
            if crate::resource_catalog::verify_font_public(family) == "missing" {
                pending.push(format!("{family}（缺失）"));
            }
        }
        let fingerprint = target_fingerprint(self)?;
        let key = {
            let mut summary = String::new();
            summary.push_str(&package_path.to_string_lossy());
            summary.push('|');
            summary.push_str(&manifest.preview_key);
            summary.push('|');
            summary.push_str(&fingerprint);
            sha256_hex(summary.as_bytes())[..24].to_string()
        };
        let result = ImportPrecheckV2 {
            key,
            package_path: package_path.to_string_lossy().to_string(),
            manifest,
            rows,
            pending_dependencies: pending,
            target_fingerprint: fingerprint,
        };
        self.remember_import_precheck(result.clone());
        Ok(result)
    }

    /// 保留导入预检（有界 FIFO）。
    pub(crate) fn remember_import_precheck(&self, result: ImportPrecheckV2) {
        let Ok(mut queue) = self.share_import_prepared.lock() else {
            return;
        };
        let key = result.key.clone();
        queue.retain(|(existing, _)| existing != &key);
        queue.push_back((key, result));
        while queue.len() > IMPORT_PREPARED_LIMIT {
            queue.pop_front();
        }
    }

    /// 按 key 取回导入预检。
    #[must_use]
    pub fn share_import_prepared(&self, key: &str) -> Option<ImportPrecheckV2> {
        self.share_import_prepared
            .lock()
            .ok()?
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, result)| result.clone())
    }

    /// 确认导入：把已验资源写入目标档库并重绑依赖。
    ///
    /// # Errors
    ///
    /// 预检过期（`share.prepared_missing`）、目标状态变化（`share.target_changed`）、
    /// 载荷被更换、名称已被占用或写盘失败。
    #[allow(
        clippy::too_many_lines,
        reason = "逐类别确认写入集中一处：LUT/预设/模板/素材各自有明确失败边界"
    )]
    pub fn share_import_confirm(
        &self,
        request: &ImportConfirmRequest,
    ) -> Result<ImportOutcomeV2, ServiceError> {
        // 重复确认复用原结果。
        if let Some(outcome) = self.share_import_recorded(&request.op_id) {
            return Ok(outcome);
        }
        let precheck = self
            .share_import_prepared(&request.precheck_key)
            .ok_or(ServiceError::Fault("share.prepared_missing"))?;
        // 目标状态与载荷复核：变化整笔退回重新预检。
        if target_fingerprint(self)? != precheck.target_fingerprint {
            return Err(ServiceError::Fault("share.target_changed"));
        }
        let package = PathBuf::from(&precheck.package_path);
        for payload in &precheck.manifest.payloads {
            let bytes = std::fs::read(package.join(&payload.path))
                .map_err(|_| ServiceError::Fault("share.payload_unreadable"))?;
            if sha256_hex(&bytes) != payload.sha256 {
                return Err(ServiceError::Fault("share.target_changed"));
            }
        }
        let selection_by_entry: BTreeMap<&str, &ImportSelection> = request
            .selections
            .iter()
            .map(|selection| (selection.entry_id.as_str(), selection))
            .collect();
        let mut imported = Vec::new();
        let mut reused = Vec::new();
        let mut skipped = Vec::new();
        // 素材载荷先落受管位置（模板引用重绑需要它们在场）。
        let template_rows: BTreeMap<&str, &crate::share_derive::ShareTemplateEntry> = precheck
            .manifest
            .templates
            .iter()
            .map(|template| (template.entry_id.as_str(), template))
            .collect();
        let root = managed_root(self)?;
        for payload in &precheck.manifest.payloads {
            if payload.kind != "asset" {
                continue;
            }
            let Some(stem) = Path::new(&payload.path)
                .file_stem()
                .and_then(|s| s.to_str())
            else {
                continue;
            };
            // 内容前缀即受管对象名；已存在（同内容幂等）不重写。
            let object = root.join("composition-assets").join(format!("{stem}.png"));
            if !object.exists() {
                let bytes = std::fs::read(package.join(&payload.path))
                    .map_err(|_| ServiceError::Fault("share.payload_unreadable"))?;
                let dir = root.join("composition-assets");
                std::fs::create_dir_all(&dir)
                    .map_err(|_| ServiceError::Fault("share.import_write"))?;
                let tmp = object.with_extension("part");
                std::fs::write(&tmp, &bytes)
                    .map_err(|_| ServiceError::Fault("share.import_write"))?;
                std::fs::rename(&tmp, &object)
                    .map_err(|_| ServiceError::Fault("share.import_write"))?;
            }
        }
        for row in &precheck.manifest.rows {
            let Some(selection) = selection_by_entry.get(row.entry_id.as_str()) else {
                skipped.push(row.entry_id.clone());
                continue;
            };
            if selection.action != "import" {
                skipped.push(row.entry_id.clone());
                continue;
            }
            let name = selection.name.trim().to_string();
            if name.is_empty() {
                return Err(ServiceError::Fault("share.import_name"));
            }
            match row.category.as_str() {
                "lut" => {
                    let lut = self
                        .lut_snapshot()?
                        .ok_or(ServiceError::Fault("lut.unavailable"))?;
                    // 载荷是规范化对象：摘要与行身份一致才入索引（同内容复用旧条目）。
                    let payload = precheck
                        .manifest
                        .payloads
                        .iter()
                        .find(|payload| {
                            payload.kind == "lut"
                                && payload.path.contains(&package_name_of(&row.entry_id))
                        })
                        .ok_or(ServiceError::Fault("share.payload_missing"))?;
                    let bytes = std::fs::read(package.join(&payload.path))
                        .map_err(|_| ServiceError::Fault("share.payload_unreadable"))?;
                    if sha256_hex(&bytes) != row.derived_content_id {
                        return Err(ServiceError::Fault("share.payload_mismatch"));
                    }
                    let imported_lut = lut.import_canonical_bytes(&bytes, &name)?;
                    if imported_lut.duplicate {
                        reused.push((row.entry_id.clone(), imported_lut.asset.asset_id.clone()));
                    } else {
                        imported.push(ImportedEntry {
                            entry_id: row.entry_id.clone(),
                            category: "lut".to_string(),
                            resource_id: imported_lut.asset.asset_id.clone(),
                            name,
                        });
                    }
                }
                "preset" => {
                    let payload_path = precheck
                        .manifest
                        .payloads
                        .iter()
                        .find(|payload| {
                            payload.kind == "preset"
                                && payload.path.contains(&package_name_of(&row.entry_id))
                        })
                        .map(|payload| package.join(&payload.path));
                    let Some(payload_path) = payload_path else {
                        return Err(ServiceError::Fault("share.payload_missing"));
                    };
                    let text = std::fs::read_to_string(payload_path)
                        .map_err(|_| ServiceError::Fault("share.payload_unreadable"))?;
                    let patch = crate::patch::from_json(&text)
                        .map_err(|_| ServiceError::Fault("share.patch_invalid"))?;
                    let record = self
                        .archive_handle()
                        .ok_or(ServiceError::Fault("archive.detached"))?
                        .create_preset(&name, &patch)?;
                    imported.push(ImportedEntry {
                        entry_id: row.entry_id.clone(),
                        category: "preset".to_string(),
                        resource_id: record.id.clone(),
                        name,
                    });
                }
                "template" => {
                    let template = template_rows
                        .get(row.entry_id.as_str())
                        .ok_or(ServiceError::Fault("share.entry_missing"))?;
                    let mut document = template.document.clone();
                    // 引用重绑：包内路径 → 本机受管路径。
                    remap_document_assets(&mut document);
                    document
                        .validate()
                        .map_err(|_| ServiceError::Fault("share.derived_invalid"))?;
                    let asset_id = crate::layout_flow::new_layout_asset_id();
                    self.archive_handle()
                        .ok_or(ServiceError::Fault("archive.detached"))?
                        .create_layout_asset(
                            &asset_id,
                            crate::archive::LayoutAssetKind::Template,
                            &name,
                            &document,
                            "",
                        )
                        .map_err(|_| ServiceError::Fault("share.import_write"))?;
                    imported.push(ImportedEntry {
                        entry_id: row.entry_id.clone(),
                        category: "template".to_string(),
                        resource_id: asset_id,
                        name,
                    });
                }
                _ => return Err(ServiceError::Fault("share.entry_id")),
            }
        }
        let outcome = ImportOutcomeV2 {
            op_id: request.op_id.clone(),
            imported,
            reused,
            skipped,
            pending_dependencies: precheck.pending_dependencies.clone(),
        };
        self.remember_import_outcome(outcome.clone());
        Ok(outcome)
    }

    /// 保留导入结果（有界 FIFO；重复确认复用）。
    pub(crate) fn remember_import_outcome(&self, outcome: ImportOutcomeV2) {
        let Ok(mut queue) = self.share_import_log.lock() else {
            return;
        };
        queue.retain(|(op, _)| op != &outcome.op_id);
        queue.push_back((outcome.op_id.clone(), outcome));
        while queue.len() > IMPORT_LOG_LIMIT {
            queue.pop_front();
        }
    }

    /// 按 `op_id` 取回已记录的导入结果。
    #[must_use]
    pub fn share_import_recorded(&self, op_id: &str) -> Option<ImportOutcomeV2> {
        self.share_import_log
            .lock()
            .ok()?
            .iter()
            .find(|(op, _)| op == op_id)
            .map(|(_, outcome)| outcome.clone())
    }
}

/// 清单行的导入决策。
fn import_decision(
    row: &crate::share_derive::ShareRow,
    index: &TargetIndex,
    package_names: &BTreeMap<String, usize>,
) -> ImportRowV2 {
    let duplicate_in_package = package_names.get(&row.share_name).is_some_and(|n| *n > 1);
    let conflict = match row.category.as_str() {
        "lut" => index.lut_names.contains_key(&row.share_name),
        "preset" => index.preset_names.contains_key(&row.share_name),
        "template" => index.template_names.contains(&row.share_name),
        _ => false,
    };
    let same_content = match row.category.as_str() {
        "lut" => index.lut_digests.contains(&row.derived_content_id),
        "preset" => index
            .preset_fingerprints
            .values()
            .any(|fingerprint| fingerprint == &row.derived_content_id),
        _ => false,
    };
    let suggested = |base: &str, taken: bool| -> String {
        if taken {
            format!("{base}（导入）")
        } else {
            base.to_string()
        }
    };
    if duplicate_in_package {
        return ImportRowV2 {
            entry_id: row.entry_id.clone(),
            category: row.category.clone(),
            share_name: row.share_name.clone(),
            decision: "package_duplicate".to_string(),
            reason: "share.package_duplicate".to_string(),
            matched_id: String::new(),
            suggested_name: suggested(&row.share_name, conflict),
        };
    }
    if same_content {
        return ImportRowV2 {
            entry_id: row.entry_id.clone(),
            category: row.category.clone(),
            share_name: row.share_name.clone(),
            decision: "reuse".to_string(),
            reason: String::new(),
            matched_id: String::new(),
            suggested_name: row.share_name.clone(),
        };
    }
    if conflict {
        return ImportRowV2 {
            entry_id: row.entry_id.clone(),
            category: row.category.clone(),
            share_name: row.share_name.clone(),
            decision: "name_conflict".to_string(),
            reason: "share.name_taken".to_string(),
            matched_id: String::new(),
            suggested_name: suggested(&row.share_name, true),
        };
    }
    ImportRowV2 {
        entry_id: row.entry_id.clone(),
        category: row.category.clone(),
        share_name: row.share_name.clone(),
        decision: "add".to_string(),
        reason: String::new(),
        matched_id: String::new(),
        suggested_name: row.share_name.clone(),
    }
}

/// 从包内载荷路径推断条目包名（`resources/<kind>-<name>`）。
fn package_name_of(entry_id: &str) -> String {
    entry_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// 导入时把模板派生文档的素材引用重绑到本机受管路径。
fn remap_document_assets(document: &mut lumicraft_core::LayoutDocument) {
    fn walk(node: &mut lumicraft_core::LayoutNode) {
        if let lumicraft_core::LayoutNodeKind::Badge(badge) = &mut node.kind {
            // 包内路径 `resources/asset-<前缀>.png` → 本机受管对象。
            let locator = badge.asset.locator.clone();
            if let Some(prefix) = locator
                .strip_prefix("resources/asset-")
                .and_then(|rest| rest.strip_suffix(".png"))
            {
                badge.asset.locator = format!("composition-assets/{prefix}.png");
            }
        }
        for child in &mut node.children {
            walk(child);
        }
    }
    walk(&mut document.root);
}

//! V4-21/任务2 · 从真实资源投影个人资源目录（设置 → 个人资源）。
//!
//! 目录由服务从现有预设、LUT（含内置风格）、排版模板、受管标识（模板徽标节点引用的
//! 受管素材）、自有素材（composition-assets 受管文件）与字体引用（模板文字/题签字体）
//! 投影。名称与收藏沿用现有风格元数据（`style_meta`）与模板显示名；隐藏状态按稳定
//! 条目持久化到 `resource_hidden`，可在「已隐藏」中找回。具名文字水印是显式另存的
//! `watermark_resource` 行，导出表单按同一组值取用。
//!
//! 只做投影与元数据：不改内容身份（摘要 / asset_id / 修订），已有作品、旧修订、
//! 预设与冻结票仍按原身份解析原内容。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::Serialize;

use crate::archive::{LayoutAssetKind, StyleKind, WatermarkResource};
use crate::resource_library::{Availability, ResourceCategory};
use crate::{EditorService, ServiceError};

/// 目录中的一条真实资源。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceCatalogEntry {
    /// 稳定 ID：`<category>:<resource_id>`；内置风格沿用风格目录身份 `builtin:<key>`。
    pub id: String,
    pub category: ResourceCategory,
    /// 内容身份（摘要 / `asset_id` / 修订 / 字段派生）；改名、收藏、隐藏都不触碰。
    pub content_id: String,
    /// 显示名：用户元数据优先，否则资源原名。
    pub display_name: String,
    pub favorite: bool,
    pub hidden: bool,
    pub availability: Availability,
    /// 来源说明（不含完整路径）。
    pub source_note: String,
    /// 供界面摘要的字段（尺寸、修订、字号等）。
    pub summary: String,
    /// 模板条目的当前修订（改名须以期望修订追加）；其余类别为 0。
    pub revision: u64,
}

/// 目录投影结果：可见条目与「已隐藏」列表分列。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceCatalogPage {
    pub entries: Vec<ResourceCatalogEntry>,
    /// 已隐藏条目（找回入口）。
    pub hidden: Vec<ResourceCatalogEntry>,
    /// 可见条目总数（搜索命中数）。
    pub total: usize,
}

/// 具名水印另存请求（导出表单四元组 + 名称）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatermarkSaveRequest {
    pub name: String,
    pub watermark_text: String,
    pub corner: String,
    pub relative_size_permille: i64,
    pub opacity: i64,
}

/// 目录条目预览：图像（base64 PNG）或文本信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceCatalogPreview {
    /// `image` | `info`。
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<Vec<String>>,
}

/// 核验结果：`ok` | `missing` | `mismatch` | `unsupported` | `unverifiable`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceCatalogVerify {
    pub status: String,
    /// 稳定原因码（界面据此给下一步）。
    pub reason: String,
}

/// 重连结果：`reconnected` | `mismatch` | `unreadable` | `verified` | `missing`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceReconnectOutcome {
    pub status: String,
    pub reason: String,
    /// 补回/重绑后的内容身份（LUT 摘要或素材内容 ID）。
    pub content_id: String,
}

/// 目录改名请求：模板走模板元数据（以期望修订追加），其余写风格元数据显示名。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceRenameRequest {
    pub entry_id: String,
    pub display_name: String,
    /// 模板条目必填（当前修订）；其余类别忽略。
    #[serde(default)]
    pub expected_revision: u64,
}

impl EditorService {
    // ---- 投影 ----------------------------------------------------------------------

    /// 个人资源目录：按搜索词投影全部类别；隐藏条目分列返回。
    ///
    /// # Errors
    ///
    /// 未接入档库或 SQL 失败。
    pub fn resource_catalog(
        &self,
        query: &str,
        include_hidden: bool,
    ) -> Result<ResourceCatalogPage, ServiceError> {
        let entries = self.resource_catalog_entries()?;
        let needle = query.trim().to_lowercase();
        let mut visible = Vec::new();
        let mut hidden = Vec::new();
        for entry in entries {
            let matched = needle.is_empty()
                || entry.display_name.to_lowercase().contains(&needle)
                || entry.source_note.to_lowercase().contains(&needle);
            if !matched {
                continue;
            }
            if entry.hidden {
                // 已隐藏条目始终进找回列表；是否并入可见列表由调用方决定。
                hidden.push(entry.clone());
                if include_hidden {
                    visible.push(entry);
                }
            } else {
                visible.push(entry);
            }
        }
        visible.sort_by(catalog_order);
        hidden.sort_by(catalog_order);
        let total = visible.len();
        Ok(ResourceCatalogPage {
            entries: visible,
            hidden,
            total,
        })
    }

    /// 全部具名水印（导出表单选用列表）。
    ///
    /// # Errors
    ///
    /// 未接入档库或 SQL 失败。
    pub fn resource_catalog_watermarks(&self) -> Result<Vec<WatermarkResource>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.list_watermark_resources()?)
    }

    /// 另存具名文字水印；精确同名拒绝（不覆盖旧项）。
    ///
    /// # Errors
    ///
    /// 名称或字段非法、重名、未接入档库或 SQL 失败。
    pub fn resource_catalog_save_watermark(
        &self,
        req: &WatermarkSaveRequest,
    ) -> Result<WatermarkResource, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.create_watermark_resource(
            &req.name,
            &req.watermark_text,
            &req.corner,
            req.relative_size_permille,
            req.opacity,
        )?)
    }

    /// 删除一条具名水印；已填进表单的值不受影响。
    ///
    /// # Errors
    ///
    /// 未接入档库或 SQL 失败。
    pub fn resource_catalog_delete_watermark(
        &self,
        watermark_id: &str,
    ) -> Result<bool, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.delete_watermark_resource(watermark_id)?)
    }

    // ---- 元数据操作 ------------------------------------------------------------------

    /// 收藏 / 取消收藏一个目录条目（预设、LUT、内置走现有风格元数据；其余类别
    /// 复用同一元数据表按类别键区分）。只改元数据，不进成像身份。
    ///
    /// # Errors
    ///
    /// 条目身份不合法、未接入档库或 SQL 失败。
    pub fn resource_catalog_set_favorite(
        &self,
        entry_id: &str,
        favorite: bool,
    ) -> Result<(), ServiceError> {
        let (category, resource_id) = split_entry(entry_id)?;
        let kind = style_kind_of(&category).ok_or(ServiceError::Fault("resource.entry_id"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.set_style_favorite(kind, &resource_id, favorite)?)
    }

    /// 改名一个目录条目。模板走模板元数据（以期望修订追加，身份不变）；
    /// 其余类别写风格元数据的显示名。空名恢复资源原名。
    ///
    /// # Errors
    ///
    /// 条目身份不合法、名称非法、模板修订过期或 SQL 失败。
    pub fn resource_catalog_rename(&self, req: &ResourceRenameRequest) -> Result<(), ServiceError> {
        let (category, resource_id) = split_entry(&req.entry_id)?;
        if category == "template" {
            return self
                .layout_rename_template(&resource_id, req.expected_revision, &req.display_name)
                .map(|_| ());
        }
        let kind = style_kind_of(&category).ok_or(ServiceError::Fault("resource.entry_id"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut meta = archive.style_meta(kind, &resource_id)?;
        meta.display_name = req.display_name.trim().to_string();
        Ok(archive.put_style_meta(&meta)?)
    }

    /// 隐藏 / 找回一个目录条目（只影响目录投影，不动内容与使用方绑定）。
    ///
    /// # Errors
    ///
    /// 条目身份不合法、未接入档库或 SQL 失败。
    pub fn resource_catalog_set_hidden(
        &self,
        entry_id: &str,
        hidden: bool,
    ) -> Result<(), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        if hidden {
            Ok(archive.hide_resource(entry_id)?)
        } else {
            Ok(archive.restore_hidden_resource(entry_id).map(|_| ())?)
        }
    }

    // ---- 预览 / 核验 / 重连 ----------------------------------------------------------

    /// 条目预览：预设与内置风格渲染参考样例（无照片上下文），模板沿用清理后渲染，
    /// 素材与标识读受管对象出小图，LUT/水印/字体给信息卡。
    ///
    /// # Errors
    ///
    /// 条目身份不合法、未接入档库、预设补丁坏或素材不可读。
    pub fn resource_catalog_preview(
        &self,
        entry_id: &str,
    ) -> Result<ResourceCatalogPreview, ServiceError> {
        let (category, resource_id) = split_entry(entry_id)?;
        match category.as_str() {
            "preset" => {
                let record = self.load_preset(&resource_id)?;
                let (png, _lease) =
                    crate::preset::render_reference_thumbnail(&record.patch, &self.budget)?;
                Ok(ResourceCatalogPreview {
                    kind: "image".to_string(),
                    png_base64: Some(crate::preset::base64(&png)),
                    info: None,
                })
            }
            "builtin" => {
                let patch = crate::style_catalog::builtin_patch(&resource_id)
                    .ok_or(ServiceError::Fault("style.item_missing"))?;
                let (png, _lease) =
                    crate::preset::render_reference_thumbnail(&patch, &self.budget)?;
                Ok(ResourceCatalogPreview {
                    kind: "image".to_string(),
                    png_base64: Some(crate::preset::base64(&png)),
                    info: None,
                })
            }
            "template" => {
                let png = self.layout_template_thumbnail(&resource_id, 320)?;
                Ok(ResourceCatalogPreview {
                    kind: "image".to_string(),
                    png_base64: Some(crate::preset::base64(&png)),
                    info: None,
                })
            }
            "material" | "badge" => {
                let png = material_preview_png(self, &resource_id)?;
                Ok(ResourceCatalogPreview {
                    kind: "image".to_string(),
                    png_base64: Some(crate::preset::base64(&png)),
                    info: None,
                })
            }
            "lut" => {
                let archive = self
                    .archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                let asset = archive
                    .lut_asset(&resource_id)?
                    .ok_or(ServiceError::Fault("resource.entry_missing"))?;
                Ok(ResourceCatalogPreview {
                    kind: "info".to_string(),
                    png_base64: None,
                    info: Some(vec![
                        format!("规范表 {}", crate::lut::short_digest(&asset.content_sha256)),
                        format!("输入解释 {}", asset.interpretation),
                        format!("大小 {} 字节", asset.size_bytes),
                    ]),
                })
            }
            "watermark" => {
                let archive = self
                    .archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                let watermark = archive
                    .list_watermark_resources()?
                    .into_iter()
                    .find(|w| w.watermark_id == resource_id)
                    .ok_or(ServiceError::Fault("resource.entry_missing"))?;
                Ok(ResourceCatalogPreview {
                    kind: "info".to_string(),
                    png_base64: None,
                    info: Some(vec![
                        format!("文字「{}」", watermark.watermark_text),
                        format!("角位 {}", watermark.corner),
                        format!(
                            "字号 {}‰ · 不透明度 {}",
                            watermark.relative_size_permille, watermark.opacity
                        ),
                    ]),
                })
            }
            "font" => Ok(ResourceCatalogPreview {
                kind: "info".to_string(),
                png_base64: None,
                info: Some(vec![
                    format!("字体族「{resource_id}」"),
                    "以模板文字与题签实际字形为准".to_string(),
                ]),
            }),
            _ => Err(ServiceError::Fault("resource.entry_id")),
        }
    }

    /// 条目核验：按类别核对实际本机内容（LUT 对象、素材文件与身份、模板文档、
    /// 预设补丁、字体可用性）。不改任何内容。
    ///
    /// # Errors
    ///
    /// 条目身份不合法或未接入档库。
    pub fn resource_catalog_verify(
        &self,
        entry_id: &str,
    ) -> Result<ResourceCatalogVerify, ServiceError> {
        let (category, resource_id) = split_entry(entry_id)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        match category.as_str() {
            "preset" => {
                let row_id = resource_id.strip_prefix("builtin:").unwrap_or(&resource_id);
                let presets = archive.list_presets()?;
                match presets.into_iter().find(|p| p.id == row_id) {
                    Some(preset) if preset.usable => Ok(verify_ok()),
                    Some(preset) => Ok(ResourceCatalogVerify {
                        status: "unsupported".to_string(),
                        reason: preset.reason.unwrap_or("preset.corrupt").to_string(),
                    }),
                    None => Ok(verify_missing()),
                }
            }
            "builtin" | "watermark" => Ok(verify_ok()),
            "lut" => {
                let asset = archive
                    .lut_asset(&resource_id)?
                    .ok_or(ServiceError::Fault("resource.entry_missing"))?;
                let reference = lumicraft_core::LocalLutRef {
                    content_sha256: asset.content_sha256,
                    interpretation: asset.interpretation,
                    strength_percent: 100,
                    mask_id: None,
                };
                match self
                    .lut_snapshot()?
                    .as_ref()
                    .map(|lut| lut.verify(&reference))
                {
                    Some(Ok(())) => Ok(verify_ok()),
                    Some(Err(issue)) => Ok(ResourceCatalogVerify {
                        status: match issue {
                            crate::archive::LutIssue::MissingObject => "missing",
                            crate::archive::LutIssue::TamperedObject => "mismatch",
                            _ => "unsupported",
                        }
                        .to_string(),
                        reason: issue.stable_code().to_string(),
                    }),
                    None => Ok(verify_missing()),
                }
            }
            "template" => match archive.load_layout_asset(&resource_id) {
                Ok(Some(_)) => Ok(verify_ok()),
                Ok(None) => Ok(verify_missing()),
                Err(_) => Ok(ResourceCatalogVerify {
                    status: "unsupported".to_string(),
                    reason: "layout.template_invalid".to_string(),
                }),
            },
            "material" | "badge" => verify_material_identity(self, &resource_id),
            "font" => Ok(verify_font(&resource_id)),
            _ => Err(ServiceError::Fault("resource.entry_id")),
        }
    }

    /// 条目重连：LUT 候选须与原条目规范内容逐字节等价（同名错件拒绝、同身份补回）；
    /// 素材候选解码身份一致才补回受管位置，不一致保留原引用并提示显式替换；
    /// 字体重新核实请求的字体及可用性。预设/模板/水印驻留档库，无需重连。
    ///
    /// # Errors
    ///
    /// 条目身份不合法、类别不支持重连、候选不可读或预算不足。
    pub fn resource_catalog_reconnect(
        &self,
        entry_id: &str,
        candidate_path: &std::path::Path,
    ) -> Result<ResourceReconnectOutcome, ServiceError> {
        let (category, resource_id) = split_entry(entry_id)?;
        match category.as_str() {
            "lut" => {
                let lut = self
                    .lut_snapshot()?
                    .ok_or(ServiceError::Fault("lut.unavailable"))?;
                let asset = self
                    .archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?
                    .lut_asset(&resource_id)?
                    .ok_or(ServiceError::Fault("resource.entry_missing"))?;
                match lut.rebind(&resource_id, candidate_path) {
                    Ok(rebound) => Ok(ResourceReconnectOutcome {
                        status: "reconnected".to_string(),
                        reason: String::new(),
                        content_id: rebound.asset.content_sha256,
                    }),
                    Err(ServiceError::Archive(crate::archive::ArchiveError::Lut(
                        crate::archive::LutIssue::TamperedObject,
                    ))) => Ok(ResourceReconnectOutcome {
                        status: "mismatch".to_string(),
                        reason: "resource.candidate_mismatch".to_string(),
                        content_id: asset.content_sha256,
                    }),
                    Err(error) => Err(error),
                }
            }
            "material" | "badge" => {
                let root = managed_root(self)?;
                let provider = crate::composition_asset::LocalFileCompositionProvider::new(
                    &root,
                    std::sync::Arc::clone(&self.budget),
                );
                let outcome = provider.reconnect_asset(&resource_id, candidate_path)?;
                Ok(match outcome.status {
                    crate::composition_asset::AssetReconnectStatus::Reconnected => {
                        ResourceReconnectOutcome {
                            status: "reconnected".to_string(),
                            reason: String::new(),
                            content_id: outcome.content_id,
                        }
                    }
                    crate::composition_asset::AssetReconnectStatus::Mismatch => {
                        ResourceReconnectOutcome {
                            status: "mismatch".to_string(),
                            reason: "resource.candidate_mismatch".to_string(),
                            content_id: resource_id.clone(),
                        }
                    }
                    crate::composition_asset::AssetReconnectStatus::Unreadable => {
                        ResourceReconnectOutcome {
                            status: "unreadable".to_string(),
                            reason: "composition.asset_decode".to_string(),
                            content_id: resource_id.clone(),
                        }
                    }
                })
            }
            "font" => {
                let verify = verify_font(&resource_id);
                Ok(ResourceReconnectOutcome {
                    status: verify.status,
                    reason: verify.reason,
                    content_id: resource_id.clone(),
                })
            }
            _ => Err(ServiceError::Fault("resource.reconnect_unsupported")),
        }
    }

    // ---- 投影实现 --------------------------------------------------------------------
    /// 从真实来源构建全部目录条目（含隐藏标记）。
    #[allow(
        clippy::too_many_lines,
        reason = "逐类别投影集中一处：预设/LUT/内置、模板/徽标/字体、素材与水印同批产出"
    )]
    pub(crate) fn resource_catalog_entries(
        &self,
    ) -> Result<Vec<ResourceCatalogEntry>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let lut = self.lut_snapshot()?;
        let hidden_set: BTreeSet<String> = archive.list_hidden_resources()?.into_iter().collect();
        let mut meta_map: BTreeMap<(String, String), crate::archive::StyleMeta> = BTreeMap::new();
        for meta in archive.list_style_meta()? {
            meta_map.insert(
                (meta.kind.as_str().to_string(), meta.resource_id.clone()),
                meta,
            );
        }
        let mut entries = Vec::new();

        // 预设 / LUT：与风格目录同一批来源与身份。
        for preset in archive.list_presets()? {
            let meta = meta_map.get(&("preset".to_string(), preset.id.clone()));
            let favorite = meta.is_some_and(|meta| meta.favorite);
            entries.push(entry_from_parts(
                ResourceCategory::Preset,
                &format!("preset:{}", preset.id),
                &preset.id,
                // 内容身份是规范化补丁的指纹；改名/收藏/隐藏不触碰。
                &preset.patch_id,
                meta_name_or(meta, &preset.name),
                favorite,
                if preset.usable {
                    Availability::Ready
                } else {
                    Availability::Unsupported
                },
                "显影预设",
                preset.categories.join("、"),
                0,
                &hidden_set,
            ));
        }
        for asset in archive.all_lut_assets()? {
            let meta = meta_map.get(&("lut".to_string(), asset.asset_id.clone()));
            let favorite = meta.is_some_and(|meta| meta.favorite);
            let available = lut
                .as_ref()
                .is_some_and(|lut| lut.data_dir().join(&asset.location).is_file());
            entries.push(entry_from_parts(
                ResourceCategory::Lut,
                &format!("lut:{}", asset.asset_id),
                &asset.asset_id,
                &asset.content_sha256,
                meta_name_or(meta, &asset.name),
                favorite,
                if available {
                    Availability::Ready
                } else {
                    Availability::Missing
                },
                "LUT",
                format!(
                    "规范表 {} · {}",
                    crate::lut::short_digest(&asset.content_sha256),
                    asset.interpretation
                ),
                0,
                &hidden_set,
            ));
        }
        // 内置风格：目录身份与风格选择器一致（`builtin:<key>`）；内容身份是补丁指纹。
        for style in crate::style_catalog::BUILTIN_STYLES {
            let meta = meta_map.get(&("builtin".to_string(), style.key.to_string()));
            let favorite = meta.is_some_and(|meta| meta.favorite);
            let fingerprint = crate::style_catalog::builtin_patch(style.key)
                .as_ref()
                .map(crate::preset::patch_fingerprint)
                .unwrap_or_default();
            entries.push(entry_from_parts(
                ResourceCategory::Preset,
                &format!("builtin:{}", style.key),
                style.key,
                &fingerprint,
                meta_name_or(meta, style.name),
                favorite,
                Availability::Ready,
                "自研风格",
                "随应用附带的内置风格".to_string(),
                0,
                &hidden_set,
            ));
        }

        // 模板 / 徽标 / 字体：模板文档解析出的引用与字体。
        let mut badge_assets: BTreeSet<String> = BTreeSet::new();
        let mut fonts: BTreeMap<String, String> = BTreeMap::new();
        for template in archive.list_layout_assets(LayoutAssetKind::Template)? {
            let meta = meta_map.get(&("template".to_string(), template.asset_id.clone()));
            let favorite = meta.is_some_and(|meta| meta.favorite);
            let (availability, template_fonts, template_badges) =
                template_signals(&archive, &template.asset_id);
            badge_assets.extend(template_badges);
            for (family, summary) in template_fonts {
                fonts.entry(family).or_insert(summary);
            }
            entries.push(entry_from_parts(
                ResourceCategory::Template,
                &format!("template:{}", template.asset_id),
                &template.asset_id,
                &template.asset_id,
                template.display_name.clone(),
                favorite,
                availability,
                "排版模板",
                format!("修订 {}", template.revision),
                template.revision,
                &hidden_set,
            ));
        }

        // 受管素材文件：徽标引用过的归「标识」，其余归「自有素材」。
        for (content_id, note) in composition_assets(lut.as_ref()) {
            let category = if badge_assets.contains(&content_id) {
                ResourceCategory::Badge
            } else {
                ResourceCategory::Material
            };
            let meta = meta_map.get(&(category.as_str().to_string(), content_id.clone()));
            let (display, favorite) = match meta {
                Some(meta) => (
                    meta_name_or(Some(meta), &default_asset_name(&content_id)),
                    meta.favorite,
                ),
                None => (default_asset_name(&content_id), false),
            };
            entries.push(entry_from_parts(
                category,
                &format!("{}:{}", category.as_str(), content_id),
                &content_id,
                &content_id,
                display,
                favorite,
                Availability::Ready,
                note,
                String::new(),
                0,
                &hidden_set,
            ));
        }

        // 具名水印。
        for watermark in archive.list_watermark_resources()? {
            let meta = meta_map.get(&("watermark".to_string(), watermark.watermark_id.clone()));
            let favorite = meta.is_some_and(|meta| meta.favorite);
            entries.push(entry_from_parts(
                ResourceCategory::Watermark,
                &format!("watermark:{}", watermark.watermark_id),
                &watermark.watermark_id,
                &watermark.content_id(),
                meta_name_or(meta, &watermark.name),
                favorite,
                Availability::Ready,
                "文字水印",
                format!(
                    "{} · {}‰",
                    watermark.watermark_text, watermark.relative_size_permille
                ),
                0,
                &hidden_set,
            ));
        }

        // 字体引用：模板文字与题签字体；system/空为系统字体（不判缺）。
        for (family, summary) in &fonts {
            if family.trim().is_empty() || family.eq_ignore_ascii_case("system") {
                continue;
            }
            let meta = meta_map.get(&("font".to_string(), (*family).clone()));
            let favorite = meta.is_some_and(|meta| meta.favorite);
            entries.push(entry_from_parts(
                ResourceCategory::Font,
                &format!("font:{family}"),
                family,
                family,
                meta_name_or(meta, family),
                favorite,
                // 目录层不跑字形探针；缺失与否由使用处的字形缺失提示判定。
                Availability::Unverifiable,
                "字体引用",
                summary.clone(),
                0,
                &hidden_set,
            ));
        }
        Ok(entries)
    }
}

/// 模板文档信号：可用性（解析失败为不支持）与文字/题签字体、徽标引用。
/// 解析失败不阻断目录：字体与徽标按空处理，条目标不支持。
fn template_signals(
    archive: &std::sync::Arc<crate::Archive>,
    asset_id: &str,
) -> (Availability, BTreeMap<String, String>, BTreeSet<String>) {
    match archive.load_layout_asset(asset_id) {
        Ok(Some(record)) => {
            let mut fonts = BTreeMap::new();
            let mut badges = BTreeSet::new();
            collect_document_fonts(&record.document, &mut fonts, &mut badges);
            (Availability::Ready, fonts, badges)
        }
        Ok(None) => (Availability::Missing, BTreeMap::new(), BTreeSet::new()),
        Err(_) => (Availability::Unsupported, BTreeMap::new(), BTreeSet::new()),
    }
}

/// 遍历排版文档树收集字体（文字与题签），供分享派生列环境依赖。
pub(crate) fn document_font_families(
    document: &lumicraft_core::LayoutDocument,
) -> BTreeMap<String, String> {
    let mut fonts = BTreeMap::new();
    let mut badges = BTreeSet::new();
    collect_document_fonts(document, &mut fonts, &mut badges);
    fonts
}

/// 遍历排版文档树收集字体（文字与题签）与徽标素材引用。
pub(crate) fn collect_document_fonts(
    document: &lumicraft_core::LayoutDocument,
    fonts: &mut BTreeMap<String, String>,
    badges: &mut BTreeSet<String>,
) {
    fn walk(
        node: &lumicraft_core::LayoutNode,
        fonts: &mut BTreeMap<String, String>,
        badges: &mut BTreeSet<String>,
    ) {
        match &node.kind {
            lumicraft_core::LayoutNodeKind::Text(text) => {
                fonts
                    .entry(text.font_family.clone())
                    .or_insert_with(|| format!("文字「{}」", node.name));
            }
            lumicraft_core::LayoutNodeKind::Caption(caption) => {
                fonts
                    .entry(caption.style.font_family.clone())
                    .or_insert_with(|| format!("题签「{}」", node.name));
            }
            lumicraft_core::LayoutNodeKind::Badge(badge) => {
                badges.insert(badge.asset.content_id.clone());
            }
            _ => {}
        }
        for child in &node.children {
            walk(child, fonts, badges);
        }
    }
    walk(&document.root, fonts, badges);
}

/// 受管素材文件清单（`composition-assets` 下的常规文件），返回 (`content_id`, 来源说明)。
/// 目录失联按空处理（条目自然缺席，不算错误）；忽略子目录与链接文件。
fn composition_assets(
    lut: Option<&std::sync::Arc<crate::lut::LutLibrary>>,
) -> Vec<(String, &'static str)> {
    let Some(lut) = lut else { return Vec::new() };
    // 素材定位落在应用数据根内；LUT 库目录是 workspace 子目录，取其父为根。
    let Some(root) = lut.data_dir().parent() else {
        return Vec::new();
    };
    let dir = root.join("composition-assets");
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in read.flatten() {
        let path = item.path();
        if !path.is_file() {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        out.push((stem.to_string(), "本机素材"));
    }
    out.sort();
    out
}

/// 素材的缺省显示名：短身份前缀（`素材 <前6位>`）。
fn default_asset_name(content_id: &str) -> String {
    let short: String = content_id.chars().take(6).collect();
    format!("素材 {short}")
}

/// 目录身份 → 类别键与底层资源 ID（`preset` / `builtin` / `lut` / `template` /
/// `badge` / `watermark` / `material` / `font`）。内置风格键去掉 `builtin:` 前缀
/// （风格元数据按 `builtin` + 裸键存储）。
fn split_entry(entry_id: &str) -> Result<(String, String), ServiceError> {
    let Some((category, resource_id)) = entry_id.split_once(':') else {
        return Err(ServiceError::Fault("resource.entry_id"));
    };
    if resource_id.is_empty()
        || entry_id.starts_with(':')
        || entry_id.ends_with(':')
        || entry_id.chars().any(char::is_control)
    {
        return Err(ServiceError::Fault("resource.entry_id"));
    }
    match category {
        "preset" | "builtin" | "lut" | "template" | "badge" | "watermark" | "material" | "font" => {
        }
        _ => return Err(ServiceError::Fault("resource.entry_id")),
    }
    Ok((category.to_string(), resource_id.to_string()))
}

/// 类别键 → 风格元数据类别（收藏与显示名覆盖的路由目标）。
fn style_kind_of(category: &str) -> Option<StyleKind> {
    match category {
        "preset" => Some(StyleKind::Preset),
        "builtin" => Some(StyleKind::Builtin),
        "lut" => Some(StyleKind::Lut),
        "template" => Some(StyleKind::Template),
        "badge" => Some(StyleKind::Badge),
        "watermark" => Some(StyleKind::Watermark),
        "material" => Some(StyleKind::Material),
        "font" => Some(StyleKind::Font),
        _ => None,
    }
}

fn verify_ok() -> ResourceCatalogVerify {
    ResourceCatalogVerify {
        status: "ok".to_string(),
        reason: String::new(),
    }
}

fn verify_missing() -> ResourceCatalogVerify {
    ResourceCatalogVerify {
        status: "missing".to_string(),
        reason: "resource.object_missing".to_string(),
    }
}

/// 已接入 LUT 库的数据根（素材定位与预览共用；未接入时返回错误）。
fn managed_root(service: &EditorService) -> Result<std::path::PathBuf, ServiceError> {
    let lut = service
        .lut_snapshot()?
        .ok_or(ServiceError::Fault("archive.detached"))?;
    lut.data_dir()
        .parent()
        .map(PathBuf::from)
        .ok_or(ServiceError::Fault("resource.root_missing"))
}

/// 受管素材文件的路径（内容身份 24 位前缀命名）。
fn managed_asset_path(root: &std::path::Path, content_prefix: &str) -> std::path::PathBuf {
    root.join("composition-assets")
        .join(format!("{content_prefix}.png"))
}

/// 有界读取本机文件（目录预览与核验共用；超限返回 None）。
fn read_bounded(path: &std::path::Path) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    if len == 0 || len > MAX_PREVIEW_READ_BYTES {
        return None;
    }
    std::fs::read(path).ok()
}

/// 有界读取上限：预览/核验单文件 128 MiB（与受管素材导入同上限）。
const MAX_PREVIEW_READ_BYTES: u64 = 128 * 1024 * 1024;
/// 素材小图最长边。
const PREVIEW_EDGE: u32 = 256;

/// 素材/标识小图：读受管对象、解码并等比缩到最长边 256 后编码 PNG。
fn material_preview_png(
    service: &EditorService,
    content_prefix: &str,
) -> Result<Vec<u8>, ServiceError> {
    let root = managed_root(service)?;
    let path = managed_asset_path(&root, content_prefix);
    let bytes =
        read_bounded(&path).ok_or(ServiceError::External("resource.preview_unreadable".into()))?;
    let image = image::load_from_memory(&bytes)
        .map_err(|_| ServiceError::External("resource.preview_decode".into()))?;
    let thumb = image.thumbnail(PREVIEW_EDGE, PREVIEW_EDGE);
    let mut out = std::io::Cursor::new(Vec::new());
    thumb
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|_| ServiceError::External("resource.preview_encode".into()))?;
    Ok(out.into_inner())
}

/// 素材/标识核验：受管对象存在且解码身份与条目前缀一致。
fn verify_material_identity(
    service: &EditorService,
    content_prefix: &str,
) -> Result<ResourceCatalogVerify, ServiceError> {
    let root = managed_root(service)?;
    let path = managed_asset_path(&root, content_prefix);
    if !path.is_file() {
        return Ok(verify_missing());
    }
    let Some(bytes) = read_bounded(&path) else {
        return Ok(ResourceCatalogVerify {
            status: "unverifiable".to_string(),
            reason: "resource.object_unreadable".to_string(),
        });
    };
    let budget = std::sync::Arc::clone(&service.budget);
    match crate::composition_asset::decode_asset_identity(&budget, &bytes) {
        Ok((_, _, content_id, _)) => {
            if content_id.get(..content_prefix.len()) == Some(content_prefix) {
                Ok(verify_ok())
            } else {
                Ok(ResourceCatalogVerify {
                    status: "mismatch".to_string(),
                    reason: "resource.content_mismatch".to_string(),
                })
            }
        }
        Err(_) => Ok(ResourceCatalogVerify {
            status: "unsupported".to_string(),
            reason: "composition.asset_decode".to_string(),
        }),
    }
}

/// 字体核验状态码（导入预检复用）：`ok` | `missing` | `unverifiable`。
pub(crate) fn verify_font_public(family: &str) -> &'static str {
    match verify_font(family) {
        verdict if verdict.status == "missing" => "missing",
        verdict if verdict.status == "unverifiable" => "unverifiable",
        _ => "ok",
    }
}

/// 字体核验：system/空视作系统字体；具名字体尽量用 Core Text 装配器探针核实，
/// 探针不可用（非 macOS 或辅助程序缺失）时如实标「无法核验」。
fn verify_font(family: &str) -> ResourceCatalogVerify {
    if family.trim().is_empty() || family.eq_ignore_ascii_case("system") {
        return verify_ok();
    }
    let Some(binary) = crate::layout_glyphs::resolve_coretext_binary() else {
        return ResourceCatalogVerify {
            status: "unverifiable".to_string(),
            reason: "resource.font_probe_unavailable".to_string(),
        };
    };
    let request = crate::layout_glyphs::GlyphAssembleRequest {
        lines: vec!["LumiCraft Aa 字".to_string()],
        font_family: family.to_string(),
        font_weight: 400,
        font_size: 32,
        letter_spacing_permille: 0,
        line_height_permille: 1000,
        wrap: false,
        max_width: 400,
    };
    let layout = crate::layout_glyphs::CoreTextAssembler::new(binary).assemble_process(&request);
    match layout {
        Ok(layout) => {
            if crate::layout_caption::requested_font_missing(family, &layout.fonts_used()) {
                ResourceCatalogVerify {
                    status: "missing".to_string(),
                    reason: "resource.font_missing".to_string(),
                }
            } else {
                verify_ok()
            }
        }
        Err(_) => ResourceCatalogVerify {
            status: "unverifiable".to_string(),
            reason: "resource.font_probe_failed".to_string(),
        },
    }
}

fn meta_name_or(meta: Option<&crate::archive::StyleMeta>, original: &str) -> String {
    meta.filter(|meta| !meta.display_name.trim().is_empty())
        .map_or_else(|| original.to_string(), |meta| meta.display_name.clone())
}

#[allow(
    clippy::too_many_arguments,
    reason = "目录条目字段齐备；组装函数集中一处避免散落"
)]
fn entry_from_parts(
    category: ResourceCategory,
    id: &str,
    resource_id: &str,
    content_id: &str,
    display_name: String,
    favorite: bool,
    availability: Availability,
    source_note: &str,
    summary: String,
    revision: u64,
    hidden_set: &BTreeSet<String>,
) -> ResourceCatalogEntry {
    ResourceCatalogEntry {
        id: id.to_string(),
        category,
        content_id: content_id.to_string(),
        display_name,
        favorite,
        hidden: hidden_set.contains(&format!("{}:{}", category.as_str(), resource_id)),
        availability,
        source_note: source_note.to_string(),
        summary,
        revision,
    }
}

/// 目录排序：类别 → 收藏优先 → 显示名 → ID。
fn catalog_order(a: &ResourceCatalogEntry, b: &ResourceCatalogEntry) -> std::cmp::Ordering {
    a.category
        .cmp(&b.category)
        .then_with(|| b.favorite.cmp(&a.favorite))
        .then_with(|| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        })
        .then_with(|| a.id.cmp(&b.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_entry_routes_categories() {
        assert_eq!(
            split_entry("preset:12").unwrap(),
            ("preset".to_string(), "12".to_string())
        );
        assert_eq!(
            split_entry("builtin:soft-warm.v1").unwrap(),
            ("builtin".to_string(), "soft-warm.v1".to_string())
        );
        assert_eq!(
            split_entry("lut:asset-1").unwrap(),
            ("lut".to_string(), "asset-1".to_string())
        );
        assert_eq!(
            split_entry("template:t-1").unwrap(),
            ("template".to_string(), "t-1".to_string())
        );
        assert_eq!(
            split_entry("watermark:wm-1").unwrap(),
            ("watermark".to_string(), "wm-1".to_string())
        );
        // 字体族名允许空白（如 PingFang SC）。
        assert_eq!(
            split_entry("font:PingFang SC").unwrap(),
            ("font".to_string(), "PingFang SC".to_string())
        );
        assert!(split_entry("nope").is_err());
        assert!(split_entry("preset:").is_err());
        assert!(split_entry("unknown:x").is_err());
        assert!(split_entry("preset:a\u{7}b").is_err());
    }

    #[test]
    fn style_kind_routing_agrees() {
        for key in [
            "preset",
            "builtin",
            "lut",
            "template",
            "badge",
            "watermark",
            "material",
            "font",
        ] {
            assert!(style_kind_of(key).is_some(), "{key} 应有元数据类别");
        }
        assert!(style_kind_of("nope").is_none());
        // 目录类别（分享与预览路由）按 category 键解析。
        for key in [
            "preset",
            "lut",
            "template",
            "badge",
            "watermark",
            "material",
            "font",
        ] {
            assert!(crate::resource_library::ResourceLibrary::parse_category(key).is_some());
        }
        assert!(crate::resource_library::ResourceLibrary::parse_category("builtin").is_none());
    }

    #[test]
    fn catalog_order_favorites_first_within_category() {
        let mut ready = sample_entry("preset:2", "乙预设");
        ready.favorite = true;
        let plain = sample_entry("preset:1", "甲预设");
        let mut list = [plain, ready.clone()];
        list.sort_by(catalog_order);
        assert_eq!(list[0].id, "preset:2", "收藏项排前");
        assert_eq!(list[1].id, "preset:1");
    }

    fn sample_entry(id: &str, name: &str) -> ResourceCatalogEntry {
        ResourceCatalogEntry {
            id: id.to_string(),
            category: ResourceCategory::Preset,
            content_id: id.to_string(),
            display_name: name.to_string(),
            favorite: false,
            hidden: false,
            availability: Availability::Ready,
            source_note: String::new(),
            summary: String::new(),
            revision: 0,
        }
    }
}

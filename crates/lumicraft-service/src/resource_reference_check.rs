//! V4-21/任务10 · 资源移除前的引用核对扫描（真实档库与备份位置）。
//!
//! 每类来源单独给出「已核清 / 未核清」与引用记录：当前确认文档、历史步骤
//! （含保存点指向的步骤）、个人预设（可只存依赖引用）、冻结票（照片与排版
//! 队列）、日常副本目录与可定位的旧档备份。核对基于 SQL 子串扫描（损坏的
//! 历史 JSON 仍能命中子串，不因损坏漏检）；备份目录只核到目录层——不可读
//! 标「未核清」，可读但非空保守视为可能引用。核对结果供移除决策与界面
//! 逐类原因展示；隐藏（目录元数据）不受核对结果限制。

use serde::Serialize;

use crate::EditorService;
use crate::error::ServiceError;
use crate::resource_removal::ReferenceSource;

/// 一类来源的核对结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceScanView {
    /// 稳定来源键（`current` / `preset` / `history` / `save_point` /
    /// `frozen_ticket` / `active_backup` / `legacy_backup`）。
    pub source: String,
    /// 已核清（含「无引用」）为 true；离线/不可读为 false。
    pub checked: bool,
    /// 未核清的稳定原因（离线、损坏等）；核清且无引用为空。
    pub reason: String,
    /// 引用该实体的记录标识（保守场景可能是目录摘要）。
    pub hits: Vec<String>,
}

/// 单份备份对目标实体内容身份的核对结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackupDependency {
    /// 已证实内含自足载荷，或快照未引用该身份。
    SelfContained,
    /// 快照已取但依赖未随包复制（或旧封装只留引用），须保留源对象。
    ReferenceOnly,
    /// 清单/封装损坏、未知格式或不可读，保留为未核清。
    Unverified,
}

/// 有界扫描文件字节是否含目标身份（SQLite 文本以 UTF-8 原样落盘）。
fn file_contains_needle(path: &std::path::Path, needle: &str) -> Option<bool> {
    const SCAN_LIMIT: u64 = 64 * 1024 * 1024;
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    if size > SCAN_LIMIT {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(usize::MAX));
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
}

/// 逐份核对备份对实体身份的依赖形态。
fn backup_dependency_verdict(path: &std::path::Path, needle: &str) -> BackupDependency {
    if needle.is_empty() {
        return BackupDependency::SelfContained;
    }
    if path.is_dir() {
        use crate::backup::bundle::package::{BundleManifest, MANIFEST_FILE, SNAPSHOT_FILE};
        let Ok(text) = std::fs::read_to_string(path.join(MANIFEST_FILE)) else {
            return BackupDependency::Unverified;
        };
        let Ok(manifest) = BundleManifest::from_json(&text) else {
            return BackupDependency::Unverified;
        };
        if manifest
            .external
            .iter()
            .chain(manifest.missing.iter())
            .any(|id| id.contains(needle))
        {
            return BackupDependency::ReferenceOnly;
        }
        if manifest
            .payload
            .iter()
            .any(|entry| entry.sha256.eq_ignore_ascii_case(needle) || entry.path.contains(needle))
        {
            return BackupDependency::SelfContained;
        }
        // 清单未列该依赖：若快照正文仍含身份且无载荷证实自足则保守保留。
        match file_contains_needle(&path.join(SNAPSHOT_FILE), needle) {
            Some(true) => BackupDependency::ReferenceOnly,
            Some(false) => BackupDependency::SelfContained,
            None => BackupDependency::Unverified,
        }
    } else {
        // `.lcbackup` v1 单文件封装只含一致快照，不含受管载荷。
        match file_contains_needle(path, needle) {
            Some(true) => BackupDependency::ReferenceOnly,
            Some(false) => BackupDependency::SelfContained,
            None => BackupDependency::Unverified,
        }
    }
}

/// 引用核对结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceReferenceCheck {
    pub entry_id: String,
    /// 全部来源都核清为 true；任一未核清保守保留。
    pub scan_complete: bool,
    /// 同实体多目录项（如同一受管素材同时出现在「标识」与「素材」）。
    pub catalog_keys: Vec<String>,
    pub sources: Vec<SourceScanView>,
}

impl EditorService {
    /// 引用核对：按类别扫描真实记录与备份位置。
    ///
    /// # Errors
    ///
    /// 条目身份不合法或未接入档库。
    #[allow(
        clippy::too_many_lines,
        reason = "逐来源扫描集中一处：文档/预设/冻结票 SQL 子串 + 备份目录层核对"
    )]
    pub fn resource_references(
        &self,
        entry_id: &str,
    ) -> Result<ResourceReferenceCheck, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let conn = archive.connection()?;
        // 依赖指纹：LUT 摘要 / 受管素材前缀 / 模板 asset_id。
        let Some((category, resource_id)) = entry_id.split_once(':') else {
            return Err(ServiceError::Fault("resource.entry_id"));
        };
        let needle = match category {
            "lut" => conn
                .query_row(
                    "SELECT content_sha256 FROM local_lut WHERE asset_id = ?1",
                    [resource_id],
                    |row| row.get::<_, String>(0),
                )
                .map_err(|_| ServiceError::Fault("resource.entry_missing"))?,
            "material" | "badge" | "template" => resource_id.to_string(),
            "preset" | "builtin" | "watermark" | "font" => String::new(),
            _ => return Err(ServiceError::Fault("resource.entry_id")),
        };
        let mut sources = Vec::new();
        let mut complete = true;
        let like = format!("%{needle}%");

        let mut like_scan = |sql: &str, source: &str, param: Option<&String>| -> SourceScanView {
            let Ok(mut stmt) = conn.prepare(sql) else {
                complete = false;
                return SourceScanView {
                    source: source.to_string(),
                    checked: false,
                    reason: "resource.scan_unavailable".to_string(),
                    hits: Vec::new(),
                };
            };
            let run = |stmt: &mut rusqlite::Statement<'_>| -> Result<Vec<String>, String> {
                let map = |row: &rusqlite::Row| -> Result<String, rusqlite::Error> { row.get(0) };
                let rows = (if let Some(param) = param {
                    stmt.query_map(rusqlite::params![like, param], map)
                } else {
                    stmt.query_map(rusqlite::params![like], map)
                })
                .map_err(|error| error.to_string())?;
                let mut hits: Vec<String> = Vec::new();
                for row in rows {
                    hits.push(row.map_err(|error| error.to_string())?);
                }
                Ok(hits)
            };
            match run(&mut stmt) {
                Ok(mut hits) => {
                    hits.sort();
                    hits.dedup();
                    SourceScanView {
                        source: source.to_string(),
                        checked: true,
                        reason: String::new(),
                        hits,
                    }
                }
                Err(message) => SourceScanView {
                    source: source.to_string(),
                    checked: false,
                    reason: format!("resource.scan_unavailable: {message}"),
                    hits: Vec::new(),
                },
            }
        };

        if needle.is_empty() {
            // 无内容指纹的类别（预设/水印/字体）：预设/模板/水印/字体是目录级
            // 资源，本身不被其他档库记录引用；备份来源仍保守核对。
            sources.push(SourceScanView {
                source: ReferenceSource::Current.as_str().to_string(),
                checked: true,
                reason: String::new(),
                hits: Vec::new(),
            });
        } else {
            sources.push(like_scan(
                "SELECT variant_id || ':' || revision FROM photo_edit WHERE document LIKE ?1",
                ReferenceSource::Current.as_str(),
                None,
            ));
            sources.push(like_scan(
                "SELECT variant_id || ':' || step_id FROM edit_step WHERE document LIKE ?1",
                ReferenceSource::History.as_str(),
                None,
            ));
            sources.push(like_scan(
                "SELECT save_point.variant_id || ':' || save_point.point_id
                   FROM save_point
                   JOIN edit_step ON edit_step.variant_id = save_point.variant_id
                                  AND edit_step.step_id = save_point.step_id
                  WHERE edit_step.document LIKE ?1",
                "save_point",
                None,
            ));
            sources.push(like_scan(
                "SELECT preset_id || ':' || name FROM preset WHERE patch LIKE ?1",
                ReferenceSource::Preset.as_str(),
                None,
            ));
            // 冻结票 = 照片队列与排版草稿合并成一个来源视图（逐类原因聚合）。
            let photo_tickets = like_scan(
                "SELECT batch_id FROM export_queue WHERE payload LIKE ?1",
                ReferenceSource::FrozenTicket.as_str(),
                None,
            );
            let layout_tickets = like_scan(
                "SELECT draft_id || ':' || template_id FROM layout_batch_draft
                  WHERE payload LIKE ?1 OR template_id LIKE ?1",
                ReferenceSource::FrozenTicket.as_str(),
                None,
            );
            let (checked, reason, mut ticket_hits) = if !photo_tickets.checked {
                (false, photo_tickets.reason.clone(), Vec::new())
            } else if !layout_tickets.checked {
                (false, layout_tickets.reason.clone(), Vec::new())
            } else {
                (true, String::new(), Vec::new())
            };
            ticket_hits.extend(photo_tickets.hits);
            ticket_hits.extend(layout_tickets.hits);
            ticket_hits.sort();
            ticket_hits.dedup();
            sources.push(SourceScanView {
                source: ReferenceSource::FrozenTicket.as_str().to_string(),
                checked,
                reason,
                hits: ticket_hits,
            });
        }

        // 活动占用保护：快照/导入/恢复装配期间按身份登记的持有者。
        let protected: Vec<String> = self
            .active_resource_protections()
            .into_iter()
            .filter(|lease| {
                lease
                    .identities
                    .iter()
                    .any(|id| !needle.is_empty() && id.contains(&needle))
                    || lease.identities.iter().any(|id| id == entry_id)
                    || lease.identities.iter().any(|id| id == resource_id)
            })
            .map(|lease| format!("{}:{}", lease.source, lease.op_id))
            .collect();
        sources.push(SourceScanView {
            source: ReferenceSource::ActiveProtection.as_str().to_string(),
            checked: true,
            reason: String::new(),
            hits: protected,
        });

        // 备份来源：逐份核对清单与快照——已证实携带自足载荷的标明依赖已自带，
        // 只留引用（快照已取未复制）或格式未知/离线一律保守保留。
        for (source, dir, legacy_only) in [
            (
                ReferenceSource::ActiveBackup.as_str(),
                crate::backup::rotation::auto_backup_dir(
                    &self.storage_data_root().unwrap_or_default(),
                ),
                false,
            ),
            (
                ReferenceSource::LegacyBackup.as_str(),
                self.storage_data_root().unwrap_or_default(),
                true,
            ),
        ] {
            let readable = std::fs::read_dir(&dir).is_ok();
            if !readable && dir.exists() {
                complete = false;
                sources.push(SourceScanView {
                    source: source.to_string(),
                    checked: false,
                    reason: "resource.backup_offline".to_string(),
                    hits: Vec::new(),
                });
                continue;
            }
            let mut hits = Vec::new();
            let mut self_contained = 0usize;
            let mut unverified = false;
            if let Ok(read) = std::fs::read_dir(&dir) {
                for item in read.flatten() {
                    let path = item.path();
                    let is_legacy = path
                        .extension()
                        .is_some_and(|ext| ext == crate::backup::format::BACKUP_EXTENSION);
                    if legacy_only && !is_legacy {
                        continue;
                    }
                    if !legacy_only && path.is_file() && !is_legacy {
                        continue;
                    }
                    match backup_dependency_verdict(&path, &needle) {
                        BackupDependency::SelfContained => self_contained += 1,
                        BackupDependency::ReferenceOnly => hits.push(format!(
                            "{source}: {}（依赖未自带，保留源对象）",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        )),
                        BackupDependency::Unverified => {
                            unverified = true;
                            hits.push(format!(
                                "{source}: {}（格式未知或不可读，未核清）",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            ));
                        }
                    }
                }
            }
            hits.sort();
            hits.dedup();
            if unverified {
                complete = false;
            }
            sources.push(SourceScanView {
                source: source.to_string(),
                checked: !unverified,
                reason: if unverified {
                    "resource.backup_unverified".to_string()
                } else if !hits.is_empty() {
                    "resource.backup_reference_only".to_string()
                } else if self_contained > 0 && !needle.is_empty() {
                    "resource.backup_self_contained".to_string()
                } else {
                    String::new()
                },
                hits,
            });
        }

        // 同实体多目录项：素材前缀同时出现在「标识」与「素材」目录。
        let mut catalog_keys = vec![entry_id.to_string()];
        if category == "material" || category == "badge" {
            let other = if category == "material" {
                "badge"
            } else {
                "material"
            };
            catalog_keys.push(format!("{other}:{resource_id}"));
        }
        Ok(ResourceReferenceCheck {
            entry_id: entry_id.to_string(),
            scan_complete: complete,
            catalog_keys,
            sources,
        })
    }
}

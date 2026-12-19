//! V3-16 · 五官细节、头发与妆容的服务入口。
//!
//! 文档段的事务写入沿用 V3-15 的 `EditPatch::Portrait`（整段提交），因此参数、历史、
//! 备份恢复、同源副本与撤销重做天然贯通。这里新增的是本次特有的入口：手绘人物首部位
//! 建档、按部位绑定范围对象、部位覆盖预览，以及区分待设置/预览旁路/成片受阻的诊断。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "显示用网格取样：源尺寸/网格比例有界，权重钳到 0..1，cast 安全"
)]

use lumicraft_core::{EditDocument, PortraitEntry, PortraitSegment};

use crate::mask_overlay::{MaskOverlay, coverage_overlay};
use crate::{EditorService, ServiceError};

/// 一处部位依赖诊断。前端据此区分待设置、预览旁路（可继续编辑）与成片受阻（整行不可采用）。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct FeatureDependencyWire {
    pub entry_id: String,
    /// 部位标签：`left_eye`/`right_eye`/`lips`/`teeth`/`hair`/`brow`/`eyeshadow`/`blush`/`lipstick`。
    pub label: String,
    /// 状态：pending（待设置，正常旁路）/ ok / missing（已确认但对象缺失，成片受阻）。
    pub status: String,
    /// 缺失的对象 ID（status=missing 时给出，供恢复）。
    #[serde(default)]
    pub object_id: String,
}

/// 建档回执：稳定条目 ID + 本次提交。首部位可为任意五官/头发/妆容，无需先确认皮肤。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureBindWire {
    pub entry_id: String,
    pub revision: u64,
    pub changed: bool,
}

/// 部位族标签常量。
pub mod labels {
    pub const LEFT_EYE: &str = "left_eye";
    pub const RIGHT_EYE: &str = "right_eye";
    pub const LIPS: &str = "lips";
    pub const TEETH: &str = "teeth";
    pub const HAIR: &str = "hair";
    pub const BROW: &str = "brow";
    pub const EYESHADOW: &str = "eyeshadow";
    pub const BLUSH: &str = "blush";
    pub const LIPSTICK: &str = "lipstick";
}

impl EditorService {
    /// 从草稿文档与源身份取当前按人段与源信息。
    fn features_doc_and_source(&self) -> Result<(EditDocument, String, (u32, u32)), ServiceError> {
        let state = crate::lock(&self.state)?;
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let doc = state
            .ledger
            .as_ref()
            .and_then(|ledger| ledger.draft())
            .or_else(|| {
                state
                    .ledger
                    .as_ref()
                    .map(crate::gesture::EditLedger::confirmed)
            })
            .cloned()
            .ok_or(ServiceError::NoSession)?;
        Ok((
            doc,
            session.source.identity.as_hex(),
            session.source.effective_size,
        ))
    }

    /// 核对范围对象与当前源一致，返回覆盖与显影前缀。
    fn load_feature_cover(
        &self,
        object_id: &str,
        source_hex: &str,
        source_size: (u32, u32),
    ) -> Result<(lumicraft_core::CoverageMap, String), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let stored = archive
            .load_range_object(object_id)?
            .ok_or(ServiceError::Fault("features.range_missing"))?;
        let binding = stored
            .binding()
            .map_err(|_| ServiceError::Fault("features.range_coverage"))?;
        if binding.reference().source_size != source_size
            || binding.reference().source_hex != source_hex
        {
            return Err(ServiceError::Fault("features.range_source"));
        }
        let develop_prefix = binding.coverage().request().develop_key.clone();
        Ok((binding.coverage().clone(), develop_prefix))
    }

    /// 1.1 / 1.4：手绘人物与首个部位建档，或把范围绑定到已有条目的指定部位。
    ///
    /// `entry_id` 为空时按 `person_object_id` 新建条目并把 `label` 作为首部位建档；
    /// 否则更新该条目指定部位的 `range_object_id`（或 `protection` 时写保护）。
    /// 首部位可以是任意五官/头发/妆容，无需先确认皮肤（设计 §2、审阅 R1）。
    ///
    /// # Errors
    /// 部位标签非法、对象缺失/损坏/来源不符、条目不存在或档库冻结。
    pub fn bind_feature_range(
        &self,
        entry_id: &str,
        person_object_id: &str,
        label: &str,
        object_id: &str,
        protection: bool,
    ) -> Result<FeatureBindWire, ServiceError> {
        let (doc, source_hex, source_size) = self.features_doc_and_source()?;
        self.load_feature_cover(object_id, &source_hex, source_size)?;

        let mut segment = doc
            .portrait
            .clone()
            .unwrap_or_else(PortraitSegment::default);
        let resolved_id = if entry_id.is_empty() {
            if person_object_id.is_empty() {
                return Err(ServiceError::Fault("features.person_required"));
            }
            let id = crate::archive::new_id("portrait-");
            let mut entry = PortraitEntry::new(id.clone(), person_object_id.to_string());
            create_item(&mut entry, label, object_id, protection)?;
            segment.entries.push(entry);
            id
        } else {
            let entry = segment
                .find_mut(entry_id)
                .ok_or(ServiceError::Fault("features.entry_missing"))?;
            if !person_object_id.is_empty() && entry.person_object_id != person_object_id {
                return Err(ServiceError::Fault("features.person_binding"));
            }
            set_item_range(entry, label, object_id, protection)?;
            entry_id.to_string()
        };
        segment
            .validate()
            .map_err(|_| ServiceError::Fault("features.invalid"))?;
        let outcome = self.apply_portrait(Some(segment))?;
        Ok(FeatureBindWire {
            entry_id: resolved_id,
            revision: outcome.revision(),
            changed: outcome.changed(),
        })
    }

    /// 1.4：渲染某条某部位的覆盖（灰度=权重，color=青色叠加）。未绑定返回透明图。
    ///
    /// # Errors
    /// 条目不存在、部位标签非法、对象缺失/损坏或来源不符。
    pub fn feature_overlay(
        &self,
        entry_id: &str,
        label: &str,
        mode: &str,
    ) -> Result<MaskOverlay, ServiceError> {
        let (doc, source_hex, source_size) = self.features_doc_and_source()?;
        let object_id = doc
            .portrait
            .as_ref()
            .and_then(|seg| seg.find(entry_id))
            .and_then(|entry| item_range(entry, label, false))
            .map(str::to_string);
        let Some(object_id) = object_id else {
            return Ok(crate::mask_overlay::transparent_overlay());
        };
        let (coverage, _) = self.load_feature_cover(&object_id, &source_hex, source_size)?;
        Ok(coverage_overlay(source_size, mode, |x, y| {
            coverage.weight_at(x, y)
        }))
    }

    /// 3.1 / 3.3：诊断当前所有生效部位的依赖状态。
    ///
    /// - `pending`：参数生效但范围引用为空（待设置，正常旁路，可继续编辑）。
    /// - `missing`：范围引用存在但对象缺失/损坏（成片受阻，交互旁路并标出）。
    /// - `ok`：对象存在且与源一致。
    ///
    /// # Errors
    /// 无会话或档库不可用。
    pub fn feature_diagnostics(&self) -> Result<Vec<FeatureDependencyWire>, ServiceError> {
        let (doc, source_hex, source_size) = self.features_doc_and_source()?;
        let mut out = Vec::new();
        let Some(segment) = doc.portrait.as_ref() else {
            return Ok(out);
        };
        for entry in &segment.entries {
            let Some(features) = &entry.features else {
                continue;
            };
            if !features.is_effective() {
                continue;
            }
            let effective_items = features_effective_parts(features);
            for label in effective_items {
                let range = item_range(entry, &label, false);
                let protection = item_range(entry, &label, true);
                let mut status = "ok".to_string();
                let mut missing_id = String::new();
                // 待设置：参数生效但范围引用为空 → 正常旁路。
                if range.is_none() {
                    status = "pending".to_string();
                } else {
                    // 已确认的范围/保护对象缺失或损坏 → 整项受阻（成片不可采用）。
                    for id in [range, protection].into_iter().flatten() {
                        if self
                            .load_feature_cover(id, &source_hex, source_size)
                            .is_err()
                        {
                            status = "missing".to_string();
                            missing_id = id.to_string();
                            break;
                        }
                    }
                }
                out.push(FeatureDependencyWire {
                    entry_id: entry.entry_id.clone(),
                    label,
                    status,
                    object_id: missing_id,
                });
            }
        }
        Ok(out)
    }
}

/// 建条目时创建首部位项（中性参数、启用），写入范围引用。
fn create_item(
    entry: &mut PortraitEntry,
    label: &str,
    object_id: &str,
    protection: bool,
) -> Result<(), ServiceError> {
    let features = entry
        .features
        .get_or_insert_with(lumicraft_core::PortraitFeatures::default);
    let id = format!("{}-{}", entry.entry_id, label);
    // 首部位：按标签建中性项；参数保持默认（中性），范围已核对。
    ensure_item(features, label, &id)?;
    set_item_range_by_label(features, label, object_id, protection)
}

/// 更新已有条目的部位范围。
fn set_item_range(
    entry: &mut PortraitEntry,
    label: &str,
    object_id: &str,
    protection: bool,
) -> Result<(), ServiceError> {
    let features = entry
        .features
        .as_mut()
        .ok_or(ServiceError::Fault("features.entry_missing"))?;
    set_item_range_by_label(features, label, object_id, protection)
}

fn set_item_range_by_label(
    features: &mut lumicraft_core::PortraitFeatures,
    label: &str,
    object_id: &str,
    protection: bool,
) -> Result<(), ServiceError> {
    macro_rules! set {
        ($item:expr) => {{
            let item = $item
                .as_mut()
                .ok_or(ServiceError::Fault("features.part_missing"))?;
            if protection {
                item.protection_object_id = Some(object_id.to_string());
            } else {
                item.range_object_id = Some(object_id.to_string());
            }
        }};
    }
    match label {
        labels::LEFT_EYE => set!(features.facial.left_eye),
        labels::RIGHT_EYE => set!(features.facial.right_eye),
        labels::LIPS => set!(features.facial.lips),
        labels::TEETH => set!(features.facial.teeth),
        labels::HAIR => set!(features.hair.hair),
        labels::BROW => set!(features.cosmetic.brow),
        labels::EYESHADOW => set!(features.cosmetic.eyeshadow),
        labels::BLUSH => set!(features.cosmetic.blush),
        labels::LIPSTICK => set!(features.cosmetic.lipstick),
        _ => return Err(ServiceError::Fault("features.part_invalid")),
    }
    Ok(())
}

/// 按标签确保部位项存在（中性），返回是否新建。
fn ensure_item(
    features: &mut lumicraft_core::PortraitFeatures,
    label: &str,
    id: &str,
) -> Result<bool, ServiceError> {
    use lumicraft_core::{CosmeticParams, CosmeticPart, FeatureItem};
    let exists = match label {
        labels::LEFT_EYE => features.facial.left_eye.is_some(),
        labels::RIGHT_EYE => features.facial.right_eye.is_some(),
        labels::LIPS => features.facial.lips.is_some(),
        labels::TEETH => features.facial.teeth.is_some(),
        labels::HAIR => features.hair.hair.is_some(),
        labels::BROW => features.cosmetic.brow.is_some(),
        labels::EYESHADOW => features.cosmetic.eyeshadow.is_some(),
        labels::BLUSH => features.cosmetic.blush.is_some(),
        labels::LIPSTICK => features.cosmetic.lipstick.is_some(),
        _ => return Err(ServiceError::Fault("features.part_invalid")),
    };
    if !exists {
        match label {
            labels::LEFT_EYE => {
                features.facial.left_eye = Some(FeatureItem::new(id.to_string()));
            }
            labels::RIGHT_EYE => {
                features.facial.right_eye = Some(FeatureItem::new(id.to_string()));
            }
            labels::LIPS => features.facial.lips = Some(FeatureItem::new(id.to_string())),
            labels::TEETH => features.facial.teeth = Some(FeatureItem::new(id.to_string())),
            labels::HAIR => features.hair.hair = Some(FeatureItem::new(id.to_string())),
            labels::BROW | labels::EYESHADOW | labels::BLUSH | labels::LIPSTICK => {
                let part = match label {
                    labels::BROW => CosmeticPart::Brow,
                    labels::EYESHADOW => CosmeticPart::EyeShadow,
                    labels::BLUSH => CosmeticPart::Blush,
                    _ => CosmeticPart::Lipstick,
                };
                *features.cosmetic.get_mut(part) =
                    Some(FeatureItem::<CosmeticParams>::new(id.to_string()));
            }
            _ => {}
        }
    }
    Ok(!exists)
}

/// 取部位项的范围或保护对象 ID。
fn pick_range<'a>(
    range: Option<&'a String>,
    protection: Option<&'a String>,
    want_protection: bool,
) -> Option<&'a str> {
    if want_protection {
        protection.map(String::as_str)
    } else {
        range.map(String::as_str)
    }
}

fn item_range<'a>(entry: &'a PortraitEntry, label: &str, protection: bool) -> Option<&'a str> {
    use lumicraft_core::CosmeticPart;
    let features = entry.features.as_ref()?;
    match label {
        labels::LEFT_EYE => features.facial.left_eye.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::RIGHT_EYE => features.facial.right_eye.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::LIPS => features.facial.lips.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::TEETH => features.facial.teeth.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::HAIR => features.hair.hair.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::BROW | labels::EYESHADOW | labels::BLUSH | labels::LIPSTICK => {
            let part = match label {
                labels::BROW => CosmeticPart::Brow,
                labels::EYESHADOW => CosmeticPart::EyeShadow,
                labels::BLUSH => CosmeticPart::Blush,
                _ => CosmeticPart::Lipstick,
            };
            features.cosmetic.get(part).and_then(|i| {
                pick_range(
                    i.range_object_id.as_ref(),
                    i.protection_object_id.as_ref(),
                    protection,
                )
            })
        }
        _ => None,
    }
}

/// 列出当前生效的部位标签（参数非中性且组/项开关开）。
#[allow(
    clippy::collapsible_if,
    reason = "按部位族逐项列出，展开更易与绑定顺序对照"
)]
fn features_effective_parts(features: &lumicraft_core::PortraitFeatures) -> Vec<String> {
    let mut out = Vec::new();
    let eff = |enabled: bool, neutral: bool| enabled && !neutral;
    if features.facial_enabled {
        if let Some(i) = &features.facial.left_eye {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::LEFT_EYE.to_string());
            }
        }
        if let Some(i) = &features.facial.right_eye {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::RIGHT_EYE.to_string());
            }
        }
        if let Some(i) = &features.facial.lips {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::LIPS.to_string());
            }
        }
        if let Some(i) = &features.facial.teeth {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::TEETH.to_string());
            }
        }
    }
    if features.hair_enabled {
        if let Some(i) = &features.hair.hair {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::HAIR.to_string());
            }
        }
    }
    if features.cosmetic_enabled {
        for part in lumicraft_core::CosmeticPart::all() {
            if let Some(i) = features.cosmetic.get(part) {
                if eff(i.enabled, i.params.is_neutral()) {
                    out.push(part.label().to_string());
                }
            }
        }
    }
    out
}

//! V4-17/4 · 人像临时范围、显式采用与手工建人。
//!
//! 检测、换人与覆盖预览只改变会话目标：本人边界、部位与保护先按有界内存暂存，
//! 不写档库、不改当前修订。用户显式「采用范围」时，才把新增对象、中性人物条目
//! （或已有条目更新）、版本头与历史在同一次确认事务里落定；任一对象、修订或
//! 历史失败整批回滚。回执丢失可按原请求身份查回同一结算。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "手绘覆盖按有界源网格取样：源尺寸与网格比例有界，权重钳到 0..1"
)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AutoSelectKind, BrushStroke, EditDocument, PortraitEntry,
    RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef,
};
use serde::{Deserialize, Serialize};

use crate::archive::{HistoryPosition, HistoryStepRecord, StoredRangeObject};
use crate::mask_overlay::{MaskOverlay, coverage_overlay};
use crate::{EditorService, ServiceError};

/// 暂存候选上限（有界，不随切人/换目标无限增长）。
pub(crate) const MAX_PORTRAIT_STAGES: usize = 8;
/// 采用结算记录上限（回执丢失时按原请求身份核对）。
pub(crate) const MAX_PORTRAIT_SETTLEMENTS: usize = 16;

static PORTRAIT_OBJECT_SEQ: AtomicU64 = AtomicU64::new(1);

/// 暂存对象的一行读数（尚未落档的临时对象 ID）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortraitStageObjectWire {
    /// 角色：`person`（本人边界）、`skin`、`part`、`protection`。
    pub role: String,
    pub object_id: String,
    pub content_id: String,
    pub develop_prefix: String,
    pub width: u32,
    pub height: u32,
}

/// 暂存候选回执：绑定激活、基线修订、目标与候选代次。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortraitStageWire {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub generation: u64,
    pub person_object_id: String,
    pub entry_id: String,
    pub part: String,
    pub objects: Vec<PortraitStageObjectWire>,
}

/// 显式采用回执：落成的条目、人物与持久对象 ID。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortraitAdoptWire {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub entry_id: String,
    pub person_object_id: String,
    pub part: String,
    pub object_ids: Vec<String>,
    pub created_entry: bool,
}

/// 采用结算记录：回执丢失时按原请求身份查回同一结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortraitAdoptSettlement {
    pub wire: PortraitAdoptWire,
    pub activation: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct StagedPortraitObject {
    pub role: String,
    pub stored: StoredRangeObject,
    pub develop_prefix: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PortraitStage {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub generation: u64,
    pub source_hex: String,
    pub source_size: (u32, u32),
    pub entry_id: String,
    pub person_object_id: String,
    pub new_person: bool,
    pub part: String,
    /// V4-17/5：重识别本人边界后的重算采用（随边界更新关联引用）。
    pub recompute: bool,
    pub old_person_object_id: String,
    /// V4-17/15：显式切换旧单槽肤质：采用时同一步撤下旧槽并建立中性逐人条目。
    pub clear_legacy_skin: bool,
    pub objects: Vec<StagedPortraitObject>,
}

/// 有界暂存槽与采用结算日志。
#[derive(Debug, Default)]
pub(crate) struct PortraitStageState {
    pub(crate) stages: VecDeque<PortraitStage>,
    pub(crate) generation: u64,
    pub(crate) adopt_log: VecDeque<PortraitAdoptSettlement>,
}

impl PortraitStageState {
    /// 供皮肤候选按暂存本人覆盖求值（未采用也能核对范围）。
    pub(crate) fn find_person_object(&self, object_id: &str) -> Option<StoredRangeObject> {
        self.stages.iter().rev().find_map(|stage| {
            stage
                .objects
                .iter()
                .find(|object| {
                    object.role == "person" && object.stored.reference.object_id == object_id
                })
                .map(|object| object.stored.clone())
        })
    }
}

pub(crate) struct StageTarget<'a> {
    pub request_id: &'a str,
    pub activation: u64,
    pub revision: u64,
    pub entry_id: &'a str,
    pub person_object_id: &'a str,
    pub part: &'a str,
}

fn stage_target_key(stage: &PortraitStage) -> (u64, u64, String, String, String) {
    let person = if stage.new_person {
        "*new*".to_string()
    } else {
        stage.person_object_id.clone()
    };
    (
        stage.activation,
        stage.revision,
        stage.entry_id.clone(),
        person,
        stage.part.clone(),
    )
}

fn stage_wire(stage: &PortraitStage) -> PortraitStageWire {
    PortraitStageWire {
        request_id: stage.request_id.clone(),
        activation: stage.activation,
        revision: stage.revision,
        generation: stage.generation,
        person_object_id: stage.person_object_id.clone(),
        entry_id: stage.entry_id.clone(),
        part: stage.part.clone(),
        objects: stage
            .objects
            .iter()
            .map(|object| PortraitStageObjectWire {
                role: object.role.clone(),
                object_id: object.stored.reference.object_id.clone(),
                content_id: object.stored.reference.content_id.clone(),
                develop_prefix: object.develop_prefix.clone(),
                width: object.stored.reference.width,
                height: object.stored.reference.height,
            })
            .collect(),
    }
}

pub(crate) fn temp_object_id(role: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "stage-{role}-{nanos:016x}-{}",
        PORTRAIT_OBJECT_SEQ.fetch_add(1, Ordering::SeqCst)
    )
}

fn final_object_id(role: &str, kind: RangeKind) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let prefix = match (role, kind) {
        ("person", _) => "auto-person",
        ("skin", _) => "portrait-skin",
        ("protection", _) => "portrait-protect",
        _ => "portrait-part",
    };
    format!(
        "{prefix}-{nanos:016x}-{}",
        PORTRAIT_OBJECT_SEQ.fetch_add(1, Ordering::SeqCst)
    )
}

/// 按源比例采样笔迹为有界覆盖栅格（与 `paint_portrait_cover` 同口径）。
fn paint_samples(strokes: &[BrushStroke], source_size: (u32, u32)) -> (Vec<f32>, u32, u32) {
    let (sw, sh) = source_size;
    let scale = (1024.0 / sw.max(sh) as f32).min(1.0);
    let width = ((sw as f32 * scale).round().max(1.0)) as u32;
    let height = ((sh as f32 * scale).round().max(1.0)) as u32;
    let mut samples = Vec::with_capacity((width * height) as usize);
    for gy in 0..height {
        for gx in 0..width {
            let x = (gx as f32 + 0.5) / width as f32 * sw as f32;
            let y = (gy as f32 + 0.5) / height as f32 * sh as f32;
            let mut weight = 0.0_f32;
            for stroke in strokes {
                weight = lumicraft_core::local::compose_strokes_from(
                    weight,
                    std::slice::from_ref(stroke),
                    x,
                    y,
                );
            }
            samples.push(weight.clamp(0.0, 1.0));
        }
    }
    (samples, width, height)
}

fn build_history(
    export: &crate::gesture::HistoryExport,
    previous: &crate::gesture::RevisionRecord,
    confirmed: &EditDocument,
    save_versions: &lumicraft_core::ImageVersions,
    revision: u64,
) -> (Vec<HistoryStepRecord>, HistoryPosition) {
    let new_step_id = format!("s{}", export.next_step);
    let mut steps: Vec<HistoryStepRecord> = vec![HistoryStepRecord {
        step_id: new_step_id.clone(),
        revision: revision + 1,
        document: confirmed.clone(),
        versions: save_versions.clone(),
        content_key: confirmed.content_key(),
    }];
    let mut seen = std::collections::BTreeSet::new();
    seen.insert(new_step_id.clone());
    let mut push_step = |record: &crate::gesture::RevisionRecord| {
        if seen.insert(record.step_id.clone()) {
            steps.push(HistoryStepRecord {
                step_id: record.step_id.clone(),
                revision: record.revision,
                document: record.document.clone(),
                versions: record.versions.clone(),
                content_key: record.content_key.clone(),
            });
        }
    };
    push_step(previous);
    for record in &export.undo {
        push_step(record);
    }
    let mut undo: Vec<String> = export
        .undo
        .iter()
        .map(|record| record.step_id.clone())
        .collect();
    undo.push(export.current_step_id.clone());
    let overflow = undo.len().saturating_sub(crate::gesture::MAX_UNDO_HISTORY);
    undo.drain(..overflow);
    let position = HistoryPosition {
        current_step_id: new_step_id,
        undo,
        redo: Vec::new(),
        next_step: export.next_step.saturating_add(1),
    };
    (steps, position)
}

impl EditorService {
    pub(crate) fn verify_stage_context(
        &self,
        activation: u64,
        revision: u64,
    ) -> Result<(String, (u32, u32)), ServiceError> {
        let state = crate::lock(&self.state)?;
        if state.activation_id != activation {
            return Err(ServiceError::Stale("portrait.stage_activation"));
        }
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if ledger.revision() != revision {
            return Err(ServiceError::Stale("portrait.stage_revision"));
        }
        if ledger.is_frozen() {
            return Err(ServiceError::Stale("frozen"));
        }
        Ok((
            session.source.identity.as_hex(),
            session.source.effective_size,
        ))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "暂存写入必须一次带齐请求身份、目标与暂存对象"
    )]
    pub(crate) fn put_stage_object(
        &self,
        target: &StageTarget<'_>,
        role: &str,
        stored: StoredRangeObject,
        develop_prefix: String,
    ) -> Result<PortraitStageWire, ServiceError> {
        let (source_hex, source_size) =
            self.verify_stage_context(target.activation, target.revision)?;
        let mut slot = crate::lock(&self.portrait_stage)?;
        let existing = slot.stages.iter().position(|stage| {
            stage.request_id == target.request_id
                && stage.activation == target.activation
                && stage.revision == target.revision
        });
        let mut stage = match existing {
            Some(index) => slot
                .stages
                .remove(index)
                .ok_or(ServiceError::Fault("portrait.stage"))?,
            None => PortraitStage {
                request_id: target.request_id.to_string(),
                activation: target.activation,
                revision: target.revision,
                generation: 0,
                source_hex,
                source_size,
                entry_id: target.entry_id.to_string(),
                person_object_id: target.person_object_id.to_string(),
                new_person: false,
                part: target.part.to_string(),
                recompute: false,
                old_person_object_id: String::new(),
                clear_legacy_skin: false,
                objects: Vec::new(),
            },
        };
        if !target.entry_id.is_empty() {
            target.entry_id.clone_into(&mut stage.entry_id);
        }
        if !target.person_object_id.is_empty() && role != "person" {
            target
                .person_object_id
                .clone_into(&mut stage.person_object_id);
        }
        if !target.part.is_empty() {
            target.part.clone_into(&mut stage.part);
        }
        if role == "person" {
            stage.new_person = true;
            stage
                .person_object_id
                .clone_from(&stored.reference.object_id);
        }
        stage.objects.retain(|object| object.role != role);
        stage.objects.push(StagedPortraitObject {
            role: role.to_string(),
            stored,
            develop_prefix,
        });
        slot.generation = slot.generation.saturating_add(1);
        stage.generation = slot.generation;
        // 同一目标的新候选作废旧候选：迟到采用按 stale 拒绝。
        let key = stage_target_key(&stage);
        slot.stages
            .retain(|other| other.request_id == stage.request_id || stage_target_key(other) != key);
        if slot.stages.len() >= MAX_PORTRAIT_STAGES {
            slot.stages.pop_front();
        }
        let wire = stage_wire(&stage);
        slot.stages.push_back(stage);
        Ok(wire)
    }

    /// V4-17/4：把本机人物候选暂存为本人边界（不写档库、不改当前修订）。
    ///
    /// # Errors
    ///
    /// 激活/基线修订不符、候选代次失效、候选越界或暂存槽不可用。
    pub fn stage_portrait_person_candidate(
        &self,
        request_id: &str,
        activation: u64,
        revision: u64,
        entry_id: &str,
        handle: &str,
        seen: Option<&str>,
    ) -> Result<PortraitStageWire, ServiceError> {
        if request_id.is_empty() {
            return Err(ServiceError::Fault("portrait.request_id"));
        }
        let (source_hex, source_size) = self.verify_stage_context(activation, revision)?;
        let index = handle
            .strip_prefix("person-")
            .and_then(|text| text.parse::<usize>().ok())
            .ok_or(ServiceError::Fault("person.handle"))?
            .checked_sub(1)
            .ok_or(ServiceError::Fault("person.handle"))?;
        let (coverage, key) = {
            let state = crate::lock(&self.state)?;
            let slot = crate::lock(&self.person_slot)?;
            let set = slot
                .candidates
                .as_ref()
                .filter(|set| {
                    set.ticket.generation == state.analysis.generation
                        && set.ticket.activation == state.activation_id
                        && seen.is_none_or(|seen| seen == set.key.identity())
                })
                .ok_or(ServiceError::Stale("person.candidates"))?;
            let candidate = set
                .candidates
                .get(index)
                .ok_or(ServiceError::Stale("person.candidate"))?;
            (candidate.coverage.clone(), set.key.clone())
        };
        let rect = coverage.rect();
        if rect.x1 > source_size.0 || rect.y1 > source_size.1 || key.source_hex != source_hex {
            return Err(ServiceError::Fault("person_range.outside_source"));
        }
        let object_id = temp_object_id("person");
        let mut reference = RangeObjectRef {
            object_id,
            kind: RangeKind::Auto(AutoSelectKind::Person),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: key.source_hex.clone(),
            source_size,
            rect,
            width: coverage.width(),
            height: coverage.height(),
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let built = lumicraft_core::build_range_coverage(
            &reference,
            coverage.width(),
            coverage.height(),
            coverage.samples().into(),
        )
        .map_err(|_| ServiceError::Fault("person_range.coverage"))?;
        reference.content_id = built.content_id().to_string();
        let stored = StoredRangeObject {
            reference,
            samples: coverage.samples().into(),
        };
        let target = StageTarget {
            request_id,
            activation,
            revision,
            entry_id,
            person_object_id: "",
            part: "",
        };
        self.put_stage_object(&target, "person", stored, String::new())
    }

    /// V4-17/4：按当前人物候选派生头发/身体/面部覆盖并暂存（不写档库）。
    ///
    /// # Errors
    ///
    /// 部位不受支持、候选失效、显影变化、预算不足或暂存槽不可用。
    #[allow(
        clippy::too_many_arguments,
        reason = "暂存请求需带齐请求身份、目标、部位与候选代次"
    )]
    pub fn stage_portrait_part_candidate(
        &self,
        request_id: &str,
        activation: u64,
        revision: u64,
        entry_id: &str,
        person_object_id: &str,
        part: &str,
        person_index: usize,
        seen: Option<&str>,
    ) -> Result<PortraitStageWire, ServiceError> {
        if request_id.is_empty() {
            return Err(ServiceError::Fault("portrait.request_id"));
        }
        let kind = match part {
            "face" => AutoSelectKind::Face,
            "hair" => AutoSelectKind::Hair,
            "body" => AutoSelectKind::Body,
            _ => return Err(ServiceError::Fault("person_part.unsupported")),
        };
        let (stored, develop_prefix) =
            self.compute_person_part_stored(kind, person_index, seen, temp_object_id("part"))?;
        let target_part = match part {
            "face" | "body" => "skin",
            other => other,
        };
        let target = StageTarget {
            request_id,
            activation,
            revision,
            entry_id,
            person_object_id,
            part: target_part,
        };
        self.put_stage_object(&target, "part", stored, develop_prefix)
    }

    /// V4-17/4：把当前皮肤候选暂存为条目皮肤范围（不写档库）。
    ///
    /// # Errors
    ///
    /// 皮肤候选失效、激活/基线不符、覆盖非法或暂存槽不可用。
    pub fn stage_portrait_skin_candidate(
        &self,
        request_id: &str,
        activation: u64,
        revision: u64,
        entry_id: &str,
        person_object_id: &str,
        seen: Option<&str>,
    ) -> Result<PortraitStageWire, ServiceError> {
        if request_id.is_empty() {
            return Err(ServiceError::Fault("portrait.request_id"));
        }
        let (source_hex, source_size) = self.verify_stage_context(activation, revision)?;
        let (raw, key, develop_prefix) = {
            let state = crate::lock(&self.state)?;
            let slot = crate::lock(&self.skin_slot)?;
            let set = slot
                .candidate
                .as_ref()
                .filter(|set| {
                    set.ticket.generation == state.analysis.generation
                        && set.ticket.activation == state.activation_id
                        && seen.is_none_or(|key| key == set.key.identity())
                })
                .ok_or(ServiceError::Stale("skin.candidates"))?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (set.raw.clone(), set.key.clone(), snapshot.develop_key())
        };
        if key.source_hex != source_hex || key.source_size != source_size {
            return Err(ServiceError::Fault("skin_range.outside_source"));
        }
        let rect = raw.rect;
        if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
            return Err(ServiceError::Fault("skin_range.outside_source"));
        }
        let mut reference = RangeObjectRef {
            object_id: temp_object_id("skin"),
            kind: RangeKind::Auto(AutoSelectKind::Skin),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: key.source_hex.clone(),
            source_size,
            rect,
            width: raw.width,
            height: raw.height,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let coverage = lumicraft_core::build_range_coverage(
            &reference,
            raw.width,
            raw.height,
            raw.samples.clone().into(),
        )
        .map_err(|_| ServiceError::Fault("skin_range.coverage"))?;
        reference.content_id = coverage.content_id().to_string();
        let stored = StoredRangeObject {
            reference,
            samples: raw.samples.into(),
        };
        let target = StageTarget {
            request_id,
            activation,
            revision,
            entry_id,
            person_object_id,
            part: "skin",
        };
        self.put_stage_object(&target, "skin", stored, develop_prefix)
    }

    /// V4-17/15：显式切换旧单槽肤质：按旧槽人物重新派生皮肤范围并暂存，
    /// 采用时同一步撤下旧槽并建立中性逐人条目（可撤销恢复旧效果）。
    ///
    /// # Errors
    ///
    /// 没有旧肤质槽、皮肤候选失效、激活/基线不符、覆盖非法或暂存槽不可用。
    pub fn stage_portrait_legacy_skin_candidate(
        &self,
        request_id: &str,
        activation: u64,
        revision: u64,
        seen: Option<&str>,
    ) -> Result<PortraitStageWire, ServiceError> {
        let person_object_id = {
            let state = crate::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            ledger
                .confirmed()
                .skin
                .as_ref()
                .map(|slot| slot.person_object_id.clone())
                .ok_or(ServiceError::Fault("portrait.legacy_missing"))?
        };
        let wire = self.stage_portrait_skin_candidate(
            request_id,
            activation,
            revision,
            "",
            &person_object_id,
            seen,
        )?;
        {
            let mut slot = crate::lock(&self.portrait_stage)?;
            if let Some(stage) = slot
                .stages
                .iter_mut()
                .rev()
                .find(|stage| stage.request_id == request_id && stage.activation == activation)
            {
                stage.clear_legacy_skin = true;
            }
        }
        Ok(wire)
    }

    /// V4-17/4：把笔迹采样的覆盖暂存为本人边界、皮肤/部位或保护（不写档库）。
    ///
    /// `part`：`person`（本人边界）、`skin`、`protection`、`protection:<label>`（部位保护）
    /// 或五官/头发/妆容部位标签（`left_eye`/`hair`/`lipstick` 等）。
    ///
    /// # Errors
    ///
    /// 笔迹非法、激活/基线不符、无会话或暂存槽不可用。
    #[allow(
        clippy::too_many_arguments,
        reason = "手绘暂存需带请求身份、目标与笔迹"
    )]
    pub fn stage_portrait_painted(
        &self,
        request_id: &str,
        activation: u64,
        revision: u64,
        entry_id: &str,
        person_object_id: &str,
        part: &str,
        strokes: &[BrushStroke],
    ) -> Result<PortraitStageWire, ServiceError> {
        if request_id.is_empty() {
            return Err(ServiceError::Fault("portrait.request_id"));
        }
        if part.is_empty() {
            return Err(ServiceError::Fault("portrait.part_invalid"));
        }
        for stroke in strokes {
            stroke
                .validate()
                .map_err(|_| ServiceError::Fault("portrait.stroke"))?;
        }
        if strokes.is_empty() {
            return Err(ServiceError::Fault("portrait.stroke_empty"));
        }
        let (source_hex, source_size) = self.verify_stage_context(activation, revision)?;
        let (samples, width, height) = paint_samples(strokes, source_size);
        let (role, kind, object_version) = if part == "person" {
            (
                "person",
                RangeKind::Auto(AutoSelectKind::Person),
                AUTO_REGION_RULE_VERSION,
            )
        } else if part == "skin" {
            (
                "skin",
                RangeKind::Auto(AutoSelectKind::Skin),
                AUTO_REGION_RULE_VERSION,
            )
        } else if part == "protection" {
            (
                "protection",
                RangeKind::Luminance,
                lumicraft_core::LUMINANCE_RANGE_RULE_VERSION,
            )
        } else {
            (
                "part",
                RangeKind::Luminance,
                lumicraft_core::LUMINANCE_RANGE_RULE_VERSION,
            )
        };
        let mut reference = RangeObjectRef {
            object_id: temp_object_id(role),
            kind,
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex,
            source_size,
            rect: lumicraft_core::CoverageRect {
                x0: 0,
                y0: 0,
                x1: source_size.0,
                y1: source_size.1,
            },
            width,
            height,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version,
        };
        let samples: Arc<[f32]> = samples.into();
        let coverage =
            lumicraft_core::build_range_coverage(&reference, width, height, Arc::clone(&samples))
                .map_err(|_| ServiceError::Fault("portrait.coverage"))?;
        reference.content_id = coverage.content_id().to_string();
        let stored = StoredRangeObject { reference, samples };
        let target_part = if role == "person" { "" } else { part };
        let target = StageTarget {
            request_id,
            activation,
            revision,
            entry_id,
            person_object_id,
            part: target_part,
        };
        self.put_stage_object(&target, role, stored, String::new())
    }

    /// V4-17/4：当前激活/修订下暂存的人像范围对象（供预览配方按需装入）。
    pub(crate) fn staged_portrait_objects(
        &self,
        activation: u64,
        revision: u64,
    ) -> Vec<StoredRangeObject> {
        let Ok(slot) = crate::lock(&self.portrait_stage) else {
            return Vec::new();
        };
        slot.stages
            .iter()
            .filter(|stage| stage.activation == activation && stage.revision == revision)
            .flat_map(|stage| stage.objects.iter().map(|object| object.stored.clone()))
            .collect()
    }

    /// V4-17/4：按原请求身份查回已接纳的人像范围采用结算。
    #[must_use]
    pub fn query_portrait_adopt(
        &self,
        request_id: &str,
        activation: Option<u64>,
    ) -> Option<PortraitAdoptWire> {
        self.find_portrait_adopt(request_id, activation)
    }

    fn find_portrait_adopt(
        &self,
        request_id: &str,
        activation: Option<u64>,
    ) -> Option<PortraitAdoptWire> {
        let active = self.activation_id();
        let wanted = activation.unwrap_or(active);
        if wanted != active {
            return None;
        }
        let slot = crate::lock(&self.portrait_stage).ok()?;
        slot.adopt_log
            .iter()
            .rev()
            .find(|entry| entry.wire.request_id == request_id && entry.activation == active)
            .map(|entry| entry.wire.clone())
    }

    /// V4-17/4：取消未采用的暂存候选（按请求或激活过滤）；不写历史。
    ///
    /// # Errors
    ///
    /// 暂存槽不可用。
    pub fn cancel_portrait_stage(
        &self,
        request_id: Option<&str>,
        activation: Option<u64>,
    ) -> Result<bool, ServiceError> {
        let mut slot = crate::lock(&self.portrait_stage)?;
        let before = slot.stages.len();
        slot.stages.retain(|stage| {
            let same_id = request_id.is_none_or(|id| stage.request_id == id);
            let same_activation = activation.is_none_or(|value| stage.activation == value);
            !(same_id && same_activation)
        });
        Ok(slot.stages.len() != before)
    }

    /// V4-17/4：查看暂存候选的有效覆盖（灰度=权重，color=青色叠加）；不改照片。
    ///
    /// # Errors
    ///
    /// 暂存候选不存在、激活不符或覆盖非法。
    pub fn portrait_stage_overlay(
        &self,
        request_id: &str,
        activation: u64,
        mode: &str,
    ) -> Result<MaskOverlay, ServiceError> {
        let (stored, source_size) = {
            let slot = crate::lock(&self.portrait_stage)?;
            let stage = slot
                .stages
                .iter()
                .rev()
                .find(|stage| stage.request_id == request_id && stage.activation == activation)
                .ok_or(ServiceError::Stale("portrait.stage"))?;
            let object = stage
                .objects
                .iter()
                .find(|object| object.role == "skin" || object.role == "part")
                .or_else(|| stage.objects.last())
                .ok_or(ServiceError::Stale("portrait.stage"))?;
            (object.stored.clone(), stage.source_size)
        };
        let binding = stored
            .binding()
            .map_err(|_| ServiceError::Fault("portrait.range_coverage"))?;
        Ok(coverage_overlay(source_size, mode, |x, y| {
            binding.coverage().weight_at(x, y)
        }))
    }

    /// V4-17/4：显式采用暂存候选：新增对象、中性条目/更新、版本头与历史一次落定。
    ///
    /// 失败保留上一完整修订且不留半途对象；回执丢失时按原请求身份查回同一结算。
    ///
    /// # Errors
    ///
    /// 无暂存候选、激活/基线/来源不符、账本冻结、存档写失败或预算忙碌。
    #[allow(
        clippy::too_many_lines,
        clippy::similar_names,
        reason = "采用需在同一处核对身份、组装条目、写多对象与历史；拆开易漏任一步"
    )]
    pub fn adopt_portrait_stage(
        &self,
        request_id: &str,
        activation: u64,
        revision: u64,
    ) -> Result<PortraitAdoptWire, ServiceError> {
        if let Some(wire) = self.find_portrait_adopt(request_id, Some(activation)) {
            return Ok(wire);
        }
        let (
            stage,
            source,
            binding,
            archive,
            variant_id,
            expected_token,
            previous,
            export,
            document,
            versions,
        ) = {
            let state = crate::lock(&self.state)?;
            if state.activation_id != activation {
                return Err(ServiceError::Stale("portrait.stage_activation"));
            }
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != revision
                || ledger.gesture_owned()
                || ledger.has_draft()
            {
                return Err(ServiceError::Stale("portrait.adopt_revision"));
            }
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            if !self.queue.settle(std::time::Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(ServiceError::Busy("portrait.adopt_save"));
            }
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let expected_token = archive.variant_revision_token(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
            )?;
            let source_hex = session.source.identity.as_hex();
            let source_size = session.source.effective_size;
            let stage = {
                let slot = crate::lock(&self.portrait_stage)?;
                slot.stages
                    .iter()
                    .rev()
                    .find(|stage| {
                        stage.request_id == request_id
                            && stage.activation == activation
                            && stage.revision == revision
                            && stage.source_hex == source_hex
                            && stage.source_size == source_size
                    })
                    .cloned()
                    .ok_or(ServiceError::Stale("portrait.stage"))?
            };
            let previous = ledger.confirmed_record().clone();
            let export = ledger.history_export();
            let document = ledger.confirmed().clone();
            let versions = ledger.confirmed_record().versions.clone();
            (
                stage,
                session.source().clone(),
                binding,
                archive,
                variant_id,
                expected_token,
                previous,
                export,
                document,
                versions,
            )
        };

        // V4-17/5：重算采用前复核同人归属与受影响依赖；不满足时保留旧编辑。
        let recompute = if stage.recompute {
            let wire = self.build_portrait_recompute_wire(&stage, &document)?;
            if !wire.same_person {
                return Err(ServiceError::Fault("portrait.recompute_ambiguous"));
            }
            if !wire.can_adopt {
                return Err(ServiceError::Fault("portrait.recompute_blocked"));
            }
            Some(wire)
        } else {
            None
        };

        // 避免重复建人：同一本人覆盖内容已有条目时复用它，各段保留原 ID。
        let mut reuse_entry: Option<(String, String)> = None;
        if stage.entry_id.is_empty()
            && stage.new_person
            && let Some(person_object) = stage.objects.iter().find(|o| o.role == "person")
        {
            let content_id = person_object.stored.reference.content_id.clone();
            if let Some(segment) = document.portrait.as_ref() {
                for entry in &segment.entries {
                    if entry.person_object_id.is_empty() {
                        continue;
                    }
                    let same = archive
                        .load_range_object(&entry.person_object_id)
                        .ok()
                        .flatten()
                        .is_some_and(|existing| existing.reference.content_id == content_id);
                    if same {
                        reuse_entry =
                            Some((entry.entry_id.clone(), entry.person_object_id.clone()));
                        break;
                    }
                }
            }
        }

        // 为暂存对象生成持久 ID；内容摘要不含对象 ID，可原样沿用。
        let mut final_objects: Vec<StoredRangeObject> = Vec::with_capacity(stage.objects.len());
        let mut final_ids: BTreeMap<String, String> = BTreeMap::new();
        for object in &stage.objects {
            if reuse_entry.is_some() && object.role == "person" {
                continue;
            }
            let final_id = final_object_id(&object.role, object.stored.reference.kind);
            let mut reference = object.stored.reference.clone();
            reference.object_id.clone_from(&final_id);
            let stored = StoredRangeObject {
                reference,
                samples: Arc::clone(&object.stored.samples),
            };
            stored
                .binding()
                .map_err(|_| ServiceError::Fault("portrait.range_coverage"))?;
            final_ids.insert(object.role.clone(), final_id);
            final_objects.push(stored);
        }
        if final_objects.is_empty() {
            return Err(ServiceError::Stale("portrait.stage"));
        }

        let mut confirmed = document.clone();
        let (entry_id, created_entry, person_object_id, part) = {
            let mut segment = confirmed.portrait.clone().unwrap_or_default();
            let (entry_id, created_entry, person_object_id) =
                if let Some((reuse_id, existing_person)) = reuse_entry {
                    (reuse_id, false, existing_person)
                } else if stage.entry_id.is_empty() {
                    let person_object_id = if stage.new_person {
                        final_ids
                            .get("person")
                            .cloned()
                            .ok_or(ServiceError::Fault("portrait.person_missing"))?
                    } else {
                        stage.person_object_id.clone()
                    };
                    if person_object_id.is_empty() {
                        return Err(ServiceError::Fault("portrait.person_required"));
                    }
                    let id = crate::archive::new_id("portrait-");
                    segment
                        .entries
                        .push(PortraitEntry::new(id.clone(), person_object_id.clone()));
                    (id, true, person_object_id)
                } else if recompute.is_some() {
                    let new_person = final_ids
                        .get("person")
                        .cloned()
                        .ok_or(ServiceError::Fault("portrait.person_missing"))?;
                    let entry = segment
                        .find(&stage.entry_id)
                        .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
                    if !stage.old_person_object_id.is_empty()
                        && entry.person_object_id != stage.old_person_object_id
                    {
                        return Err(ServiceError::Fault("portrait.person_binding"));
                    }
                    (stage.entry_id.clone(), false, new_person)
                } else {
                    if stage.new_person {
                        return Err(ServiceError::Fault("portrait.person_binding"));
                    }
                    let entry = segment
                        .find(&stage.entry_id)
                        .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
                    if !stage.person_object_id.is_empty()
                        && entry.person_object_id != stage.person_object_id
                    {
                        return Err(ServiceError::Fault("portrait.person_binding"));
                    }
                    (
                        stage.entry_id.clone(),
                        false,
                        stage.person_object_id.clone(),
                    )
                };
            let entry = segment
                .find_mut(&entry_id)
                .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
            let part = stage.part.clone();
            for (role, final_id) in &final_ids {
                match role.as_str() {
                    "person" => {}
                    "skin" => entry.skin_object_id = Some(final_id.clone()),
                    "protection" => entry.protection_object_id = Some(final_id.clone()),
                    "part" => {
                        let (label, protection) = part
                            .strip_prefix("protection:")
                            .map_or((part.as_str(), false), |label| (label, true));
                        if label == "skin" || label == "face" || label == "body" {
                            if protection {
                                entry.protection_object_id = Some(final_id.clone());
                            } else {
                                entry.skin_object_id = Some(final_id.clone());
                            }
                        } else {
                            crate::portrait_features::create_item(
                                entry, label, final_id, protection,
                            )?;
                        }
                    }
                    _ => return Err(ServiceError::Fault("portrait.stage_role")),
                }
            }
            if recompute.is_some() {
                let new_person = final_ids
                    .get("person")
                    .cloned()
                    .ok_or(ServiceError::Fault("portrait.person_missing"))?;
                entry.person_object_id.clone_from(&new_person);
                let old_person = stage.old_person_object_id.as_str();
                for item in &mut segment.entries {
                    if item.person_object_id == old_person {
                        item.person_object_id.clone_from(&new_person);
                    }
                }
            }
            segment
                .validate()
                .map_err(|_| ServiceError::Fault("portrait.segment_invalid"))?;
            if segment.is_empty() {
                confirmed.portrait = None;
            } else {
                confirmed.portrait = Some(segment);
            }
            (entry_id, created_entry, person_object_id, part)
        };
        // V4-17/5：同一人的形变与旧边界引用随新边界一起更新；其余依赖保持原样。
        if recompute.is_some()
            && let Some(new_person) = final_ids.get("person")
        {
            let old_person = stage.old_person_object_id.as_str();
            if let Some(refine) = confirmed.refine.as_mut() {
                for entry in &mut refine.shaping.entries {
                    if entry.person_object_id == old_person {
                        entry.person_object_id.clone_from(new_person);
                    }
                }
            }
            if let Some(repairs) = confirmed.sampled_repairs.as_mut() {
                for item in &mut repairs.items {
                    if let lumicraft_core::RepairEntry::Sampled(repair) = item
                        && let Some(boundary) = repair.boundary.as_mut()
                        && boundary.object_id == old_person
                    {
                        boundary.object_id.clone_from(new_person);
                    }
                }
            }
        }
        // V4-17/15：显式切换旧单槽肤质：同一步撤下旧槽并保留新中性条目（可撤销恢复）。
        if stage.clear_legacy_skin {
            let legacy = confirmed
                .skin
                .as_ref()
                .ok_or(ServiceError::Fault("portrait.legacy_missing"))?;
            if legacy.person_object_id != person_object_id {
                return Err(ServiceError::Fault("portrait.legacy_person"));
            }
            confirmed.skin = None;
        }
        confirmed.schema = confirmed.effective_schema();
        let source_kind = source.source_kind();
        confirmed.validate(stage.source_size, source_kind)?;
        let save_versions = versions.for_document(&confirmed);
        let (steps, position) =
            build_history(&export, &previous, &confirmed, &save_versions, revision);

        let saved = {
            let mut state = crate::lock(&self.state)?;
            if state.activation_id != activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
            {
                return Err(ServiceError::Stale("portrait.adopt_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != revision
                || ledger.gesture_owned()
                || ledger.has_draft()
                || ledger.confirmed() != &document
            {
                return Err(ServiceError::Stale("portrait.adopt_revision"));
            }
            if !self.queue.settle(std::time::Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(ServiceError::Busy("portrait.adopt_save"));
            }
            let saved = archive
                .save_range_adopt_confirmation_many(
                    &binding,
                    (!variant_id.is_empty()).then_some(variant_id.as_str()),
                    expected_token.as_ref().map(|_| revision),
                    revision + 1,
                    &confirmed,
                    &save_versions,
                    &final_objects,
                    Some((&steps, &position)),
                )
                .map_err(ServiceError::from)?;
            let snapshot =
                lumicraft_io::snapshot_with_document(&source, &confirmed, saved.revision);
            snapshot.validate_params()?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            ledger.set_versions(save_versions);
            ledger.publish_exact(confirmed, saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            state.committed = Some(snapshot);
            self.queue.attach(binding, Some(saved.revision), variant_id);
            saved
        };

        let wire = PortraitAdoptWire {
            request_id: request_id.to_string(),
            activation,
            revision: saved.revision,
            entry_id,
            person_object_id,
            part,
            object_ids: final_objects
                .iter()
                .map(|object| object.reference.object_id.clone())
                .collect(),
            created_entry,
        };
        if let Ok(mut slot) = crate::lock(&self.portrait_stage) {
            slot.stages.retain(|stage| stage.request_id != request_id);
            if slot.adopt_log.len() >= MAX_PORTRAIT_SETTLEMENTS {
                slot.adopt_log.pop_front();
            }
            slot.adopt_log.push_back(PortraitAdoptSettlement {
                wire: wire.clone(),
                activation,
            });
        }
        self.sync_preview_generations();
        Ok(wire)
    }
}

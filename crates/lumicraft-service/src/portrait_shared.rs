//! V4-17/12 · 多人共同调整肤质、肤色与光影标量。
//!
//! 服务复核点击时的目标集合与共同基线（确认修订）：只对明确选中且已确认
//! 皮肤范围、对应组启用的人以同一绝对值写该字段，其余字段各自保留；任一目标
//! 缺范围或已停用时整批不写，返回逐人原因供界面就地显示与重试。整次共同调整
//! 走同一手势账本，只记一步历史，可一步撤销。

use lumicraft_core::{PortraitEntry, PortraitSegment};
use serde::{Deserialize, Serialize};

use crate::{EditorService, ServiceError};

/// 共同调整返回的逐人核对结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SharedPortraitTargetWire {
    pub entry_id: String,
    pub eligible: bool,
    /// 空串=可用；否则为 `missing_entry` / `entry_disabled` / `group_disabled` / `missing_range`。
    pub reason: String,
    /// 写入前该字段的当前值（失败时用于保留原值核对）。
    pub value: f64,
}

/// 共同调整结果：失败时 `ok=false` 且不写文档、保留原有值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SharedPortraitAdjustWire {
    pub ok: bool,
    pub reason: String,
    pub hint: String,
    pub revision: u64,
    pub changed: bool,
    pub group: String,
    pub field: String,
    pub value: f64,
    pub targets: Vec<SharedPortraitTargetWire>,
}

struct ScalarField {
    min: f64,
    max: f64,
}

fn resolve_scalar_field(group: &str, field: &str) -> Result<ScalarField, ServiceError> {
    let (min, max) = match (group, field) {
        ("tone", "cool_warm") => (-1.0, 1.0),
        ("texture", "smooth")
        | ("tone", "even" | "reduce_red" | "neck")
        | ("light", "under_eye" | "shine" | "fine_light") => (0.0, 1.0),
        _ => return Err(ServiceError::Fault("portrait.shared_field")),
    };
    Ok(ScalarField { min, max })
}

fn read_scalar(entry: &PortraitEntry, group: &str, field: &str) -> f64 {
    match (group, field) {
        ("texture", "smooth") => f64::from(entry.texture.smooth),
        ("tone", "even") => f64::from(entry.tone.even),
        ("tone", "reduce_red") => f64::from(entry.tone.reduce_red),
        ("tone", "cool_warm") => f64::from(entry.tone.cool_warm),
        ("tone", "neck") => f64::from(entry.tone.neck),
        ("light", "under_eye") => f64::from(entry.light.under_eye),
        ("light", "shine") => f64::from(entry.light.shine),
        ("light", "fine_light") => f64::from(entry.light.fine_light),
        _ => 0.0,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "标量取值已按参数范围校验，写入核心 f32 参数"
)]
fn write_scalar(entry: &mut PortraitEntry, group: &str, field: &str, value: f64) {
    let value = value as f32;
    match (group, field) {
        ("texture", "smooth") => entry.texture.smooth = value,
        ("tone", "even") => entry.tone.even = value,
        ("tone", "reduce_red") => entry.tone.reduce_red = value,
        ("tone", "cool_warm") => entry.tone.cool_warm = value,
        ("tone", "neck") => entry.tone.neck = value,
        ("light", "under_eye") => entry.light.under_eye = value,
        ("light", "shine") => entry.light.shine = value,
        ("light", "fine_light") => entry.light.fine_light = value,
        _ => {}
    }
}

fn group_enabled(entry: &PortraitEntry, group: &str) -> bool {
    match group {
        "texture" => entry.texture_enabled,
        "tone" => entry.tone_enabled,
        "light" => entry.light_enabled,
        _ => false,
    }
}

impl EditorService {
    fn shared_targets(
        &self,
        segment: &PortraitSegment,
        entry_ids: &[String],
        group: &str,
        field: &str,
        source_hex: &str,
        source_size: (u32, u32),
    ) -> Result<Vec<SharedPortraitTargetWire>, ServiceError> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::with_capacity(entry_ids.len());
        let archive = self.archive_handle();
        for id in entry_ids {
            if id.is_empty() || !seen.insert(id.as_str()) {
                return Err(ServiceError::Fault("portrait.shared_targets"));
            }
            let Some(entry) = segment.find(id) else {
                out.push(SharedPortraitTargetWire {
                    entry_id: id.clone(),
                    eligible: false,
                    reason: "missing_entry".to_string(),
                    value: 0.0,
                });
                continue;
            };
            let value = read_scalar(entry, group, field);
            let reason = if !entry.enabled {
                "entry_disabled"
            } else if !group_enabled(entry, group) {
                "group_disabled"
            } else if entry.skin_object_id.as_deref().is_none_or(str::is_empty) {
                "missing_range"
            } else {
                let range_id = entry.skin_object_id.as_deref().unwrap_or_default();
                let range_ok = archive.as_ref().is_some_and(|archive| {
                    archive
                        .load_range_object(range_id)
                        .ok()
                        .flatten()
                        .and_then(|stored| stored.binding().ok())
                        .is_some_and(|binding| {
                            binding.reference().source_hex == source_hex
                                && binding.reference().source_size == source_size
                        })
                });
                if range_ok { "" } else { "missing_range" }
            };
            out.push(SharedPortraitTargetWire {
                entry_id: id.clone(),
                eligible: reason.is_empty(),
                reason: reason.to_string(),
                value,
            });
        }
        Ok(out)
    }

    /// V4-17/12：共同调整所选人物的一个肤质/肤色/光影标量。
    ///
    /// 先核对目标集合、逐人资格与共同基线（确认修订）；任一目标缺范围或组已停用
    /// 时返回 `ok=false` 与逐人原因且不写文档。全部可用时以同一绝对值写该字段，
    /// 其余字段各自保留，整批一次手势提交（一步历史，可撤销）。
    ///
    /// # Errors
    /// 无会话、字段或数值非法、目标集合为空/重复、修订冲突、段非法或档库冻结。
    #[allow(
        clippy::too_many_lines,
        reason = "共同调整需在同一处复核字段范围、目标资格、共同基线与整批提交"
    )]
    pub fn adjust_shared_portrait_scalar(
        &self,
        expected_revision: u64,
        entry_ids: &[String],
        group: &str,
        field: &str,
        value: f64,
    ) -> Result<SharedPortraitAdjustWire, ServiceError> {
        let spec = resolve_scalar_field(group, field)?;
        if !value.is_finite() || !(spec.min..=spec.max).contains(&value) {
            return Err(ServiceError::Fault("portrait.shared_value"));
        }
        if entry_ids.is_empty() {
            return Err(ServiceError::Fault("portrait.shared_targets"));
        }
        let (doc, source_hex, source_size, revision) = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.revision() != expected_revision {
                return Err(ServiceError::Stale("portrait.shared_revision"));
            }
            (
                ledger.confirmed().clone(),
                session.source.identity.as_hex(),
                session.source.effective_size,
                ledger.revision(),
            )
        };
        let segment = doc.portrait.clone().unwrap_or_default();
        let targets =
            self.shared_targets(&segment, entry_ids, group, field, &source_hex, source_size)?;
        if targets.iter().any(|target| !target.eligible) {
            return Ok(SharedPortraitAdjustWire {
                ok: false,
                reason: "ineligible".to_string(),
                hint: "部分目标缺皮肤范围或对应组已停用；请调整选择或先补齐条件，未写入任何人物"
                    .to_string(),
                revision,
                changed: false,
                group: group.to_string(),
                field: field.to_string(),
                value,
                targets,
            });
        }
        let mut next = segment;
        for id in entry_ids {
            if let Some(entry) = next.find_mut(id) {
                write_scalar(entry, group, field, value);
            }
        }
        next.validate()
            .map_err(|_| ServiceError::Fault("portrait.shared_invalid"))?;
        let token = self.begin_gesture()?;
        let baseline_ok = {
            let state = crate::lock(&self.state)?;
            state
                .ledger
                .as_ref()
                .is_some_and(|ledger| ledger.revision() == expected_revision)
        };
        if !baseline_ok {
            let _ = self.draft_cancel(token);
            return Err(ServiceError::Stale("portrait.shared_revision"));
        }
        if let Err(error) =
            self.draft_apply(token, &[crate::gesture::EditPatch::Portrait(Some(next))])
        {
            let _ = self.draft_cancel(token);
            return Err(error);
        }
        let outcome = self.draft_commit(token)?;
        Ok(SharedPortraitAdjustWire {
            ok: true,
            reason: String::new(),
            hint: format!("已共同调整 {} 人；可整步撤销", entry_ids.len()),
            revision: outcome.revision(),
            changed: outcome.changed(),
            group: group.to_string(),
            field: field.to_string(),
            value,
            targets,
        })
    }
}

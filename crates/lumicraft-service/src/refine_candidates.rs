//! V3-17 · 脸形与身形的本机候选与部位模板（任务 2.3/2.4/2.5）。
//!
//! 复用 V3-16 的多脸语义地标与人物归属：归属可信才派生部位轴初值；多脸歧义、
//! 地标不足或缺少关节时该部位标不可靠，交手绘补足。所有候选只提示，不写编辑；
//! 绑定条目、源、修订与激活，切人/切图/改基础后前端据此丢弃迟到候选。
//!
//! 肩髋沿用形变观测的粗锚；这里导出部位的稳定模板与几何派生纯函数，服务方法在
//! 确切方案上派生候选，几何全部落在源网格 S。

use lumicraft_core::{BodyPartKind, BodySide, PartGeometry, PartParams, Point, RefineSegment};

use crate::EditorService;
use crate::ServiceError;
use crate::portrait_features::{LandmarkPoint, derive_part_rect, proxy_rect_to_source};
use crate::skin::LandmarkPart;

/// 一个可微调部位候选：稳定标签、部位类型、侧别、源矩形与可靠度。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct ShapingCandidateWire {
    pub label: String,
    pub kind: String,
    pub side: String,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub reliability: f32,
    pub reason: String,
}

/// 候选结果：绑定条目、源、修订与激活；迟到响应据此丢弃。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct ShapingSuggestWire {
    pub entry_id: String,
    pub person_object_id: String,
    pub source_hex: String,
    pub revision: u64,
    pub activation: u64,
    pub candidates: Vec<ShapingCandidateWire>,
}

/// 部位模板定义：稳定标签、类型、侧别与所需地标（缺则手绘）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PartTemplate {
    pub label: &'static str,
    pub kind: BodyPartKind,
    pub side: BodySide,
    pub landmark: Option<LandmarkPart>,
}

pub(crate) fn kind_str(kind: BodyPartKind) -> &'static str {
    match kind {
        BodyPartKind::FaceContour => "face_contour",
        BodyPartKind::Jaw => "jaw",
        BodyPartKind::Eye => "eye",
        BodyPartKind::Brow => "brow",
        BodyPartKind::Nose => "nose",
        BodyPartKind::Mouth => "mouth",
        BodyPartKind::Shoulder => "shoulder",
        BodyPartKind::Neck => "neck",
        BodyPartKind::Waist => "waist",
        BodyPartKind::UpperLimb => "upper_limb",
        BodyPartKind::LowerLimb => "lower_limb",
    }
}

pub(crate) fn side_str(side: BodySide) -> &'static str {
    match side {
        BodySide::Center => "center",
        BodySide::Left => "left",
        BodySide::Right => "right",
    }
}

/// 按稳定标签取部位模板（标定/手工补设时用于确定部位类型与侧别）。
#[must_use]
pub(crate) fn template_for(label: &str) -> Option<PartTemplate> {
    part_templates()
        .into_iter()
        .find(|item| item.label == label)
}

/// 全部可微调部位模板。五官双侧用人物自身侧别；身形项多用中线或成侧肢段。
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "部位模板集中一处，逐项列出稳定标签与侧别"
)]
pub(crate) fn part_templates() -> Vec<PartTemplate> {
    vec![
        PartTemplate {
            label: "face_left",
            kind: BodyPartKind::FaceContour,
            side: BodySide::Left,
            landmark: Some(LandmarkPart::LeftEye),
        },
        PartTemplate {
            label: "face_right",
            kind: BodyPartKind::FaceContour,
            side: BodySide::Right,
            landmark: Some(LandmarkPart::RightEye),
        },
        PartTemplate {
            label: "jaw",
            kind: BodyPartKind::Jaw,
            side: BodySide::Center,
            landmark: Some(LandmarkPart::OuterLips),
        },
        PartTemplate {
            label: "eye_left",
            kind: BodyPartKind::Eye,
            side: BodySide::Left,
            landmark: Some(LandmarkPart::LeftEye),
        },
        PartTemplate {
            label: "eye_right",
            kind: BodyPartKind::Eye,
            side: BodySide::Right,
            landmark: Some(LandmarkPart::RightEye),
        },
        PartTemplate {
            label: "brow_left",
            kind: BodyPartKind::Brow,
            side: BodySide::Left,
            landmark: Some(LandmarkPart::LeftEyebrow),
        },
        PartTemplate {
            label: "brow_right",
            kind: BodyPartKind::Brow,
            side: BodySide::Right,
            landmark: Some(LandmarkPart::RightEyebrow),
        },
        PartTemplate {
            label: "nose",
            kind: BodyPartKind::Nose,
            side: BodySide::Center,
            landmark: Some(LandmarkPart::Nose),
        },
        PartTemplate {
            label: "mouth",
            kind: BodyPartKind::Mouth,
            side: BodySide::Center,
            landmark: Some(LandmarkPart::OuterLips),
        },
        // 肩颈腰身与四肢由形变观测粗锚派生，缺锚点标不可靠、交手绘。
        PartTemplate {
            label: "shoulder_left",
            kind: BodyPartKind::Shoulder,
            side: BodySide::Left,
            landmark: None,
        },
        PartTemplate {
            label: "shoulder_right",
            kind: BodyPartKind::Shoulder,
            side: BodySide::Right,
            landmark: None,
        },
        PartTemplate {
            label: "neck",
            kind: BodyPartKind::Neck,
            side: BodySide::Center,
            landmark: None,
        },
        PartTemplate {
            label: "waist",
            kind: BodyPartKind::Waist,
            side: BodySide::Center,
            landmark: None,
        },
        PartTemplate {
            label: "arm_left",
            kind: BodyPartKind::UpperLimb,
            side: BodySide::Left,
            landmark: None,
        },
        PartTemplate {
            label: "arm_right",
            kind: BodyPartKind::UpperLimb,
            side: BodySide::Right,
            landmark: None,
        },
        PartTemplate {
            label: "leg_left",
            kind: BodyPartKind::LowerLimb,
            side: BodySide::Left,
            landmark: None,
        },
        PartTemplate {
            label: "leg_right",
            kind: BodyPartKind::LowerLimb,
            side: BodySide::Right,
            landmark: None,
        },
    ]
}

/// 源矩形 → 部位标定几何：横轴两端为矩形左右中点，中心为矩形中心，边界为半宽。
/// 只有可靠候选才调用；退化矩形返回 `None`。
#[must_use]
pub(crate) fn rect_to_geometry(rect: (u32, u32, u32, u32)) -> Option<PartGeometry> {
    let (x0, y0, x1, y1) = rect;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let cy = f64::from(y0 + y1) * 0.5;
    let half = f64::from(x1 - x0) * 0.5;
    Some(PartGeometry {
        start: Point::new(f64::from(x0), cy),
        end: Point::new(f64::from(x1), cy),
        center: Point::new(f64::from(x0 + x1) * 0.5, cy),
        boundary: half.max(1.0),
    })
}

/// 从候选几何产生初始部位参数：轴向取横轴，内外半径由边界派生，位移量从零开始。
#[must_use]
pub(crate) fn part_from_candidate(
    label: &str,
    template: &PartTemplate,
    geometry: PartGeometry,
) -> lumicraft_core::BodyPart {
    let boundary = geometry.boundary;
    lumicraft_core::BodyPart {
        part_id: label.to_string(),
        kind: template.kind,
        side: template.side,
        enabled: true,
        geometry: Some(geometry),
        params: PartParams {
            amount: 0.0,
            axis: [1.0, 0.0],
            inner: (boundary * 0.5).max(1.0),
            outer: (boundary * 2.0).max(2.0),
        },
        range_object_id: None,
        protect_object_id: None,
        exclude_object_id: None,
        restore: 0.0,
    }
}

impl EditorService {
    /// 从草稿文档与源身份取当前形变段与源信息。
    pub(crate) fn refine_doc_and_source(
        &self,
    ) -> Result<(lumicraft_core::EditDocument, String, (u32, u32)), ServiceError> {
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

    /// 按当前条目派生脸形与五官候选（只提示不落档）。复用多脸语义地标与人物归属，
    /// 归属明确且地标可信才给初值；肩颈腰身与四肢缺可靠观测点时标不可靠，交手绘。
    ///
    /// # Errors
    /// 条目不存在、无会话、观察器不可用或解码失败。
    #[allow(
        clippy::too_many_lines,
        clippy::cast_precision_loss,
        reason = "按固定顺序观察多脸、逐部位派生候选，拆开反而丢失归属与修订配对"
    )]
    pub fn suggest_shaping_candidates(
        &self,
        entry_id: &str,
    ) -> Result<ShapingSuggestWire, ServiceError> {
        let (doc, source_hex, source_size) = self.refine_doc_and_source()?;
        let (revision, activation) = {
            let state = crate::lock(&self.state)?;
            (
                state
                    .ledger
                    .as_ref()
                    .map_or(0, crate::gesture::EditLedger::revision),
                state.activation_id,
            )
        };
        // 共用人物选择下尚未建立形变条目时，按同一人物的精修条目或本人对象核对候选；
        // 采用/标定时再由服务补建形变条目，避免仅查看候选就自动增编辑。
        let (resolved_entry_id, person_object_id) = if let Some(entry) = doc
            .refine
            .as_ref()
            .and_then(|seg| seg.shaping.entries.iter().find(|e| e.entry_id == entry_id))
        {
            (entry.entry_id.clone(), entry.person_object_id.clone())
        } else if let Some(portrait) = doc.portrait.as_ref().and_then(|seg| seg.find(entry_id)) {
            (String::new(), portrait.person_object_id.clone())
        } else {
            return Err(ServiceError::Fault("refine.entry_missing"));
        };

        let session = {
            let state = crate::lock(&self.state)?;
            std::sync::Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?)
        };
        let snapshot = lumicraft_io::snapshot_with_document(&session.source, &doc, revision);
        let plan = lumicraft_core::RenderPlan::compile(
            &snapshot.upstream_only(),
            lumicraft_core::RenderTarget::Full,
        )?;
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        let all = crate::skin::observe_all_faces(&proxy).ok();

        // 人物归属：单人直接用；多人按人物覆盖归属，歧义则不猜。
        let face = all.as_ref().and_then(|all| {
            let archive = self.archive_handle();
            let person_coverage = archive.as_ref().and_then(|archive| {
                if let Some(stored) = archive.load_range_object(&person_object_id).ok()? {
                    let bound = stored.binding().ok()?;
                    let reference = bound.reference();
                    return (reference.source_hex == source_hex
                        && reference.source_size == source_size)
                        .then(|| bound.coverage().clone());
                }
                let stored = archive.load_person_mask(&person_object_id).ok()??;
                let key = lumicraft_core::AnalysisRequestKey {
                    source_hex: stored.reference.source_hex.clone(),
                    develop_key: stored.reference.develop_key.clone(),
                    source_size: stored.reference.source_size,
                    result_type: lumicraft_core::PERSON_COVERAGE_RESULT_TYPE.to_string(),
                    provider_version: stored.reference.provider_version.clone(),
                    spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
                };
                lumicraft_core::CoverageMap::new(
                    key,
                    stored.reference.width,
                    stored.reference.height,
                    stored.reference.rect,
                    stored.samples.clone(),
                )
                .ok()
            });
            let weight = |x: f32, y: f32| -> f32 {
                person_coverage.as_ref().map_or(0.0, |coverage| {
                    coverage.weight_at(x * source_size.0 as f32, y * source_size.1 as f32)
                })
            };
            if person_coverage.is_none() && all.faces.len() == 1 {
                Some(&all.faces[0])
            } else if all.truncated {
                None
            } else {
                crate::skin::skin_face_for_person(&all.faces, weight)
            }
        });

        let proxy_size = (proxy.width, proxy.height);
        let mut candidates = Vec::new();
        if let Some(face) = face {
            let rect_face = (face.rect.x, face.rect.y, face.rect.width, face.rect.height);
            for template in part_templates() {
                let Some(part) = template.landmark else {
                    candidates.push(ShapingCandidateWire {
                        label: template.label.to_string(),
                        kind: kind_str(template.kind).to_string(),
                        side: side_str(template.side).to_string(),
                        x0: 0,
                        y0: 0,
                        x1: 0,
                        y1: 0,
                        reliability: 0.0,
                        reason: "需要手绘标定（缺可靠关节观测）".to_string(),
                    });
                    continue;
                };
                let pts: Vec<LandmarkPoint> = face
                    .points
                    .iter()
                    .filter(|p| p.part == part)
                    .map(|p| LandmarkPoint { x: p.x, y: p.y })
                    .collect();
                if pts.len() < 2 {
                    candidates.push(ShapingCandidateWire {
                        label: template.label.to_string(),
                        kind: kind_str(template.kind).to_string(),
                        side: side_str(template.side).to_string(),
                        x0: 0,
                        y0: 0,
                        x1: 0,
                        y1: 0,
                        reliability: 0.0,
                        reason: "地标点不足，需手绘".to_string(),
                    });
                    continue;
                }
                let reliability = if all.as_ref().is_some_and(|all| all.overflow) {
                    0.4
                } else {
                    0.9
                };
                let rect = derive_part_rect(rect_face, &pts, proxy_size, 0.25)
                    .map(|r| proxy_rect_to_source(r, proxy_size, source_size));
                if let Some((x0, y0, x1, y1)) = rect {
                    candidates.push(ShapingCandidateWire {
                        label: template.label.to_string(),
                        kind: kind_str(template.kind).to_string(),
                        side: side_str(template.side).to_string(),
                        x0,
                        y0,
                        x1,
                        y1,
                        reliability,
                        reason: String::new(),
                    });
                }
            }
        } else {
            // 归属不明：全部标手绘，不猜。
            for template in part_templates() {
                candidates.push(ShapingCandidateWire {
                    label: template.label.to_string(),
                    kind: kind_str(template.kind).to_string(),
                    side: side_str(template.side).to_string(),
                    x0: 0,
                    y0: 0,
                    x1: 0,
                    y1: 0,
                    reliability: 0.0,
                    reason: "人物归属不明，需手绘".to_string(),
                });
            }
        }

        Ok(ShapingSuggestWire {
            entry_id: resolved_entry_id,
            person_object_id,
            source_hex,
            revision,
            activation,
            candidates,
        })
    }
}

/// 采用候选为部位：调用方先核对条目/源/修订/激活一致，再按可靠候选建部位。
/// 缺可靠候选（reliability=0）时不建，保留待手绘。
#[must_use]
pub fn adopt_candidate(
    segment: &RefineSegment,
    entry_id: &str,
    candidate: &ShapingCandidateWire,
) -> Option<RefineSegment> {
    if candidate.reliability <= 0.0 || candidate.x1 <= candidate.x0 || candidate.y1 <= candidate.y0
    {
        return None;
    }
    let templates = part_templates();
    let template = templates.iter().find(|t| t.label == candidate.label)?;
    let geometry = rect_to_geometry((candidate.x0, candidate.y0, candidate.x1, candidate.y1))?;
    let mut next = segment.clone();
    let entry = next
        .shaping
        .entries
        .iter_mut()
        .find(|e| e.entry_id == entry_id)?;
    if entry.parts.iter().any(|p| p.part_id == candidate.label) {
        return Some(next);
    }
    entry
        .parts
        .push(part_from_candidate(&candidate.label, template, geometry));
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_cover_face_and_body_with_sides() {
        let t = part_templates();
        assert!(t.len() >= 16);
        assert!(
            t.iter()
                .any(|p| p.kind == BodyPartKind::FaceContour && p.side == BodySide::Left)
        );
        assert!(
            t.iter()
                .any(|p| p.kind == BodyPartKind::LowerLimb && p.side == BodySide::Right)
        );
        assert!(
            t.iter()
                .any(|p| p.kind == BodyPartKind::Neck && p.side == BodySide::Center)
        );
    }

    #[test]
    fn geometry_rejects_degenerate_rect() {
        assert!(rect_to_geometry((2, 2, 2, 8)).is_none());
        assert!(rect_to_geometry((2, 2, 10, 8)).is_some());
    }

    #[test]
    fn adopt_candidate_builds_part_from_reliable_rect() {
        let mut seg = RefineSegment::default();
        seg.shaping.entries.push(lumicraft_core::ShapingEntry {
            entry_id: "e1".to_string(),
            person_object_id: "person-1".to_string(),
            enabled: true,
            parts: Vec::new(),
        });
        let candidate = ShapingCandidateWire {
            label: "jaw".to_string(),
            kind: "jaw".to_string(),
            side: "center".to_string(),
            x0: 10,
            y0: 20,
            x1: 30,
            y1: 40,
            reliability: 0.9,
            reason: String::new(),
        };
        let out = adopt_candidate(&seg, "e1", &candidate).unwrap();
        assert_eq!(out.shaping.entries[0].parts.len(), 1);
        assert_eq!(out.shaping.entries[0].parts[0].part_id, "jaw");
        // 再次采用同一部位不重复建。
        let again = adopt_candidate(&out, "e1", &candidate).unwrap();
        assert_eq!(again.shaping.entries[0].parts.len(), 1);
    }

    #[test]
    fn unreliable_candidate_is_not_adopted() {
        let mut seg = RefineSegment::default();
        seg.shaping.entries.push(lumicraft_core::ShapingEntry {
            entry_id: "e1".to_string(),
            person_object_id: "person-1".to_string(),
            enabled: true,
            parts: Vec::new(),
        });
        let candidate = ShapingCandidateWire {
            label: "eye_left".to_string(),
            kind: "eye".to_string(),
            side: "left".to_string(),
            x0: 0,
            y0: 0,
            x1: 0,
            y1: 0,
            reliability: 0.0,
            reason: "归属不明".to_string(),
        };
        assert!(adopt_candidate(&seg, "e1", &candidate).is_none());
    }
}

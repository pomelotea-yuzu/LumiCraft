//! Source-coordinate selection on a sync target, isolated from the editor candidate slots.

use lumicraft_core::{
    AutoSelectKind, CoverageMap, CoverageRect, DepthBandRule, RenderPlan, RenderTarget,
};
use serde::{Deserialize, Serialize};

use super::PreparedSyncTarget;
use crate::budget::{BudgetKind, BudgetLease};
use crate::{EditorService, ServiceError, TaskClass, TaskPriority};
use lumicraft_core::AnalysisRequestKey;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct TargetPick {
    component: usize,
    points: Vec<[f32; 2]>,
}

impl TargetPick {
    pub(super) fn matches(&self, need: &SelectionNeed) -> bool {
        self.component == need.component
            && self.points.len() == need.points
            && self
                .points
                .iter()
                .flatten()
                .all(|value| (0.0..1.0).contains(value))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SelectionNeed {
    component: usize,
    selection: AutoSelectKind,
    points: usize,
}

impl SelectionNeed {
    pub(super) fn new(component: usize, selection: AutoSelectKind) -> Option<Self> {
        let points = match selection {
            AutoSelectKind::Person
            | AutoSelectKind::Face
            | AutoSelectKind::Hair
            | AutoSelectKind::Body
            | AutoSelectKind::Skin
            | AutoSelectKind::Object => 1,
            AutoSelectKind::Depth => 2,
            _ => return None,
        };
        Some(Self {
            component,
            selection,
            points,
        })
    }
}

pub(super) struct PickedCoverage {
    pub(super) rect: CoverageRect,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) samples: std::sync::Arc<[f32]>,
    pub(super) person_id: String,
}

impl EditorService {
    pub(super) fn sync_target_proxy(
        &self,
        prepared: &PreparedSyncTarget,
    ) -> Result<(crate::person::ProxyImage, BudgetLease), ServiceError> {
        let source = &prepared.session.source;
        let snapshot =
            lumicraft_io::snapshot_with_document(source, &prepared.document, prepared.revision);
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        let working = self.working_for(source, &prepared.session.verified()?, &plan)?;
        let (w, h) = source.effective_size;
        let (pw, ph) = crate::person::proxy_extent((w, h));
        let lease = self.budget.try_acquire(
            BudgetKind::External,
            (u64::from(w) * u64::from(h) + u64::from(pw) * u64::from(ph)) * 4,
        )?;
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        Ok((crate::person::downscale(&srgb), lease))
    }

    pub(super) fn sync_target_pick(
        &self,
        prepared: &PreparedSyncTarget,
        key: &AnalysisRequestKey,
        need: &SelectionNeed,
        pick: &TargetPick,
    ) -> Result<PickedCoverage, ServiceError> {
        if !pick.matches(need) {
            return Err(ServiceError::Fault("sync.mask_pick_shape"));
        }
        let _permit = self.admit_task(
            TaskClass::Analysis,
            format!("sync-pick:{}", key.identity()),
            Vec::new(),
            TaskPriority::Normal,
            std::time::Duration::from_secs(2),
        )?;
        let (proxy, _lease) = self.sync_target_proxy(prepared)?;
        let [x, y] = pick.points[0];
        let (sw, sh) = key.source_size;
        #[allow(clippy::cast_precision_loss, reason = "源坐标与覆盖求值精度一致")]
        let point = (x * sw as f32, y * sh as f32);
        match need.selection {
            AutoSelectKind::Person
            | AutoSelectKind::Face
            | AutoSelectKind::Hair
            | AutoSelectKind::Body
            | AutoSelectKind::Skin => {
                let person = Self::sync_picked_person(self, &proxy, key, point)?;
                let id = format!("person-sync-{}", person.content_id());
                match need.selection {
                    AutoSelectKind::Person => Ok(coverage(&person, id)),
                    AutoSelectKind::Skin => {
                        let raw = self.analyze_skin_proxy(&proxy, &person)?;
                        let rect = crate::person::map_rect(
                            raw.rect,
                            (proxy.width, proxy.height),
                            key.source_size,
                        );
                        Ok(PickedCoverage {
                            rect,
                            width: raw.width,
                            height: raw.height,
                            samples: raw.samples.into(),
                            person_id: id,
                        })
                    }
                    part => {
                        let (samples, rect, width, height) =
                            crate::person_parts::person_part_coverage(&proxy, &person, part)?;
                        Ok(PickedCoverage {
                            rect,
                            width,
                            height,
                            samples: samples.into(),
                            person_id: id,
                        })
                    }
                }
            }
            AutoSelectKind::Object => {
                use crate::object_select::{
                    hit_instance, map_object_instances, request_foreground_instances,
                };
                let raw = request_foreground_instances(&proxy)?;
                let instances =
                    map_object_instances(&raw, (proxy.width, proxy.height), key.source_size, key);
                let hit = hit_instance(&instances, point.0, point.1, None)
                    .ok_or(ServiceError::Fault("sync.mask_pick_background"))?;
                Ok(coverage(&instances[hit].coverage, String::new()))
            }
            AutoSelectKind::Depth => {
                let raw = self.estimate_depth_proxy(&proxy)?;
                let [far_x, far_y] = pick.points[1];
                let a = crate::depth::sample_focus_depth(&raw, x, y)?;
                let b = crate::depth::sample_focus_depth(&raw, far_x, far_y)?;
                let (width, height, samples) = crate::depth::depth_band_samples(
                    &raw,
                    DepthBandRule {
                        low: a.min(b),
                        high: a.max(b),
                        soft_low: 0.05,
                        soft_high: 0.05,
                    },
                )?;
                Ok(PickedCoverage {
                    rect: CoverageRect {
                        x0: 0,
                        y0: 0,
                        x1: sw,
                        y1: sh,
                    },
                    width,
                    height,
                    samples: samples.into(),
                    person_id: String::new(),
                })
            }
            _ => Err(ServiceError::Fault("sync.mask_needs_target_selection")),
        }
    }

    fn sync_picked_person(
        &self,
        proxy: &crate::person::ProxyImage,
        key: &AnalysisRequestKey,
        (x, y): (f32, f32),
    ) -> Result<CoverageMap, ServiceError> {
        let mut selected = None;
        for candidate in crate::person::segment(self, proxy)? {
            let rect = crate::person::map_rect(
                candidate.rect,
                (candidate.width, candidate.height),
                key.source_size,
            );
            let Ok(map) = CoverageMap::new(
                key.clone(),
                candidate.width,
                candidate.height,
                rect,
                candidate.samples.into(),
            ) else {
                continue;
            };
            if map.weight_at(x, y) >= 0.5 {
                if selected.is_some() {
                    return Err(ServiceError::Fault("sync.mask_pick_ambiguous"));
                }
                selected = Some(map);
            }
        }
        selected.ok_or(ServiceError::Fault("sync.mask_pick_background"))
    }
}

fn coverage(map: &CoverageMap, person_id: String) -> PickedCoverage {
    PickedCoverage {
        rect: map.rect(),
        width: map.width(),
        height: map.height(),
        samples: map.samples().into(),
        person_id,
    }
}

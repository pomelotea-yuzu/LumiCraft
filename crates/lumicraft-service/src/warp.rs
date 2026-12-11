//! C16 · 形变附件解析（服务层）。
//!
//! 对象几何本体在有版本档库，可编辑值（开关、五值、笔迹）随确切方案存在文档槽。
//! 本模块按槽引用解析已确认对象，与槽编辑值合成执行用绑定；缺件／错绑一律
//! fail closed。真正的分析供应者（人脸／人体关键点）由调用方按 D1 提供规范锚点，
//! 这里只消费已核对的几何，不推理、不读像素。

use lumicraft_core::{WarpBinding, WarpSlot};

use crate::archive;
use crate::lock;

/// 供服务复用的已核对形变附件。几何本体小且受硬容量约束，无需驻留租约。
#[derive(Debug, Clone)]
pub struct WarpAttachment {
    pub(crate) binding: WarpBinding,
}

impl PartialEq for WarpAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.binding == other.binding
    }
}

/// 从当前方案槽解析确认形变对象；缺件或上游人物不符一律报错。
///
/// 禁用或全中性槽返回 `None`：此时成像不读无关形变对象，身份不追加形变。
///
/// # Errors
/// 档库不可用、对象缺失损坏、上游人物对象不符或源／显影不匹配。
pub(crate) fn resolve_warp_attachment(
    service: &crate::EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    slot: Option<&WarpSlot>,
    person: Option<&crate::person::PersonAttachment>,
) -> Result<Option<WarpAttachment>, crate::ServiceError> {
    let Some(slot) = slot else { return Ok(None) };
    if slot.neutral() {
        return Ok(None);
    }
    if !slot.uses_automatic() {
        let manual = WarpSlot::manual(slot.strokes.clone());
        let mut object = lumicraft_core::WarpObject::neutral();
        object.interpretation = slot.interpretation;
        object.strokes.clone_from(&manual.strokes);
        object
            .compile()
            .map_err(|_| crate::ServiceError::Fault("warp.object"))?;
        return Ok(Some(WarpAttachment {
            binding: WarpBinding::new(
                object,
                manual.expected_ref(snapshot.source.as_hex(), &snapshot.develop_key()),
            ),
        }));
    }
    let person = person.ok_or(crate::ServiceError::Fault("warp.person_missing"))?;
    if slot.person_object_id != person.binding.reference().object_id {
        return Err(crate::ServiceError::Fault("warp.person_binding"));
    }
    let archive = service
        .archive_handle()
        .ok_or(crate::ServiceError::Fault("archive.detached"))?;
    let expected = archive::WarpExpectedRef {
        object_id: slot.object_id.clone(),
        interpretation: slot.interpretation,
        source_hex: snapshot.source.as_hex().to_string(),
        develop_key: snapshot.develop_key(),
        person_object_id: slot.person_object_id.clone(),
        person_content_id: person.binding.reference().content_id.clone(),
    };
    let stored = archive.resolve_warp_binding(&slot.object_id, &expected)?;
    let binding = archive::assemble_warp_binding(
        &stored,
        slot,
        snapshot.source.as_hex(),
        &snapshot.develop_key(),
    );
    // 合成后再核一次：编辑值不得把已确认几何带成非法或不可逆场。
    binding
        .object()
        .compile()
        .map_err(|_| crate::ServiceError::Fault("warp.object"))?;
    Ok(Some(WarpAttachment { binding }))
}

impl crate::EditorService {
    /// 确认后编辑形变槽：走现有手势事务，撤销／重开与其他编辑同源。
    ///
    /// # Errors
    /// 令牌过期、槽内容非法或档库冻结。
    pub fn apply_warp_slot(
        &self,
        slot: WarpSlot,
    ) -> Result<crate::CommitOutcome, crate::ServiceError> {
        let token = self.begin_gesture()?;
        if let Err(error) = self.draft_apply(token, &[crate::EditPatch::Warp(Some(slot))]) {
            let _ = self.draft_cancel(token);
            return Err(error);
        }
        self.draft_commit(token)
    }

    /// 只停用自动形变；保留确切对象引用、参数和手推笔迹。
    ///
    /// # Errors
    /// 令牌过期或档库冻结。
    pub fn disable_warp(&self) -> Result<crate::CommitOutcome, crate::ServiceError> {
        let token = self.begin_gesture()?;
        let slot = self
            .document()
            .and_then(|document| document.warp)
            .map(|mut slot| {
                slot.enabled = false;
                slot
            });
        if let Err(error) = self.draft_apply(token, &[crate::EditPatch::Warp(slot)]) {
            let _ = self.draft_cancel(token);
            return Err(error);
        }
        self.draft_commit(token)
    }
}

/// 有界地沿输入路径累计弧长，取间距一致的采样点并保留末点。
/// 额度内缩所请求的新增笔力，不改变以往已确认的任何笔迹。
pub(crate) fn prepare_manual_stroke(
    raw: &lumicraft_core::LiquifyStroke,
    slot: &WarpSlot,
    extent: (u32, u32),
) -> Result<Option<lumicraft_core::LiquifyStroke>, lumicraft_core::DocumentError> {
    use lumicraft_core::{DocumentError, LiquifyStroke, Point, WARP_MAX_STROKE_POINTS, WarpError};
    raw.validate().map_err(DocumentError::Warp)?;
    let inside = |p: &Point| {
        (0.0..f64::from(extent.0)).contains(&p.x) && (0.0..f64::from(extent.1)).contains(&p.y)
    };
    if raw.radius > 256.0 || !raw.points.iter().all(inside) {
        return Err(DocumentError::Warp(WarpError::InvalidValue));
    }
    let first = raw.points[0];
    if raw.strength == 0.0 || raw.points.iter().all(|point| *point == first) {
        return Ok(None);
    }
    let mut points = vec![first];
    let spacing = (raw.radius * 0.5).max(1.0);
    let mut next_distance = spacing;
    for pair in raw.points.windows(2) {
        let (dx, dy) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);
        let length = dx.hypot(dy);
        while next_distance <= length {
            if points.len() == WARP_MAX_STROKE_POINTS {
                return Err(DocumentError::Warp(WarpError::Capacity));
            }
            let t = next_distance / length;
            points.push(Point::new(pair[0].x + dx * t, pair[0].y + dy * t));
            next_distance += spacing;
        }
        next_distance -= length;
    }
    let last = raw.points[raw.points.len() - 1];
    if points.last() != Some(&last) {
        if points.len() == WARP_MAX_STROKE_POINTS {
            return Err(DocumentError::Warp(WarpError::Capacity));
        }
        points.push(last);
    }
    let used: f64 = slot
        .strokes
        .iter()
        .map(LiquifyStroke::lipschitz_bound)
        .sum();
    let mut stroke = LiquifyStroke {
        radius: raw.radius,
        strength: 1.0,
        points,
    };
    let bound = stroke.lipschitz_bound();
    if bound == 0.0 {
        return Ok(None);
    }
    // 给自动叠加和正向求解留余量。自动是否可再叠加仍由组合场校验。
    let available = 0.6 - used;
    if available <= 1e-6 {
        return Err(DocumentError::Warp(WarpError::NotInvertible));
    }
    stroke.strength = raw.strength.min(available.min(0.23) / bound);
    Ok(Some(stroke))
}

// ---- 分析候选与确认事务（D1 归属门 + 分项验收） ----

use crate::analysis::AnalysisTicket as SlotTicket;
use crate::analysis::{self, AnalysisDecision};
use crate::budget::{BudgetKind, BudgetLease};
use crate::warp_analysis::{SharedWarpProvider, VisionWarpProvider, WarpProvider};

/// 当前代次的形变候选；确认提交成功后才转成档库对象。
#[derive(Debug, Default)]
pub struct WarpSlotState {
    pub(crate) candidate: Option<WarpCandidateSet>,
}

#[derive(Debug, Clone)]
pub(crate) struct WarpCandidateSet {
    pub(crate) ticket: SlotTicket,
    pub(crate) key: lumicraft_core::AnalysisRequestKey,
    pub(crate) object: lumicraft_core::WarpObject,
    pub(crate) _leases: Vec<std::sync::Arc<BudgetLease>>,
}

/// 供 UI 展示的形变几何候选摘要；`handle` 只在本代候选内有效。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpCandidateWire {
    pub handle: String,
    pub anchors: Vec<WarpAnchorWire>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpAnchorWire {
    pub feature: String,
    pub x: f64,
    pub y: f64,
    pub inner: f64,
    pub outer: f64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpDetectionWire {
    pub candidates: Vec<WarpCandidateWire>,
    pub reason: String,
    pub provider: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpConfirmWire {
    pub object_id: String,
    pub revision: u64,
    pub document: lumicraft_core::EditDocument,
}

impl crate::EditorService {
    /// 供隔离测试注入合成形变供应者；产品路径没有安装者。
    #[doc(hidden)]
    pub fn set_warp_provider_for_test(&self, provider: SharedWarpProvider) {
        if let Ok(mut slot) = self.warp_provider.lock() {
            *slot = Some(provider);
        }
    }

    fn warp_provider(&self) -> Option<SharedWarpProvider> {
        self.warp_provider.lock().ok().and_then(|slot| slot.clone())
    }

    /// 请求形变几何候选：单人归属门 + 代次门，命中即复用，不重复分析。
    ///
    /// # Errors
    /// 无会话、无确认人物、分析忙或平台不可用。
    #[allow(
        clippy::too_many_lines,
        reason = "候选临界区按代次、门控、落事务三段展开"
    )]
    pub fn request_warp_candidates(&self) -> Result<WarpDetectionWire, crate::ServiceError> {
        let (person_id, person) = self.confirmed_person_object_for_warp()?;
        let base_version = self
            .warp_provider()
            .map_or_else(crate::warp_analysis::vision_version, |provider| {
                provider.version()
            });
        let provider_version = format!(
            "{base_version}|source-coords.2|person={}|content={}",
            person_id,
            person.binding.reference().content_id
        );
        let (key, decision, session) = {
            let version = provider_version.clone();
            let mut state = lock(&self.state)?;
            let session = state
                .session
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?
                .clone();
            let ledger = state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            let upstream = snapshot.upstream_only();
            upstream.validate_params()?;
            let mut key = analysis::canonical_request(
                upstream.source.as_hex(),
                &upstream.develop_key(),
                session.source.effective_size,
                &version,
            );
            key.result_type = "warp.geometry.v1".to_string();
            let activation = state.activation_id;
            let decision = state.analysis.request(key.clone(), activation);
            (key, decision, session)
        };
        let ticket = match decision {
            AnalysisDecision::Ready(ticket) => {
                let slot = lock(&self.warp_slot)?;
                let set = slot
                    .candidate
                    .as_ref()
                    .filter(|set| set.ticket == ticket)
                    .ok_or(crate::ServiceError::Stale("warp.candidates"))?;
                return Ok(candidate_wire(set, &key));
            }
            AnalysisDecision::BusyTicket(_) | AnalysisDecision::Busy(_) => {
                return Err(crate::ServiceError::Busy("warp.analysis"));
            }
            AnalysisDecision::Start(ticket) => ticket,
        };
        let admit_key = format!("warp:{}", key.identity());
        let _permit = match self.admit_task(
            crate::TaskClass::Analysis,
            admit_key,
            Vec::new(),
            crate::TaskPriority::Normal,
            std::time::Duration::from_secs(2),
        ) {
            Ok(permit) => permit,
            Err(error) => {
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(error.stable_code()));
                return Err(error);
            }
        };
        let outcome = self.prepare_warp_work(&session, &ticket);
        match outcome {
            Ok((object, leases)) => {
                let accepted = {
                    let mut state = lock(&self.state)?;
                    let accepted = state.analysis.finish(&ticket, Ok(()));
                    if accepted {
                        lock(&self.warp_slot)?.candidate = Some(WarpCandidateSet {
                            ticket: ticket.clone(),
                            key: key.clone(),
                            object,
                            _leases: leases,
                        });
                    }
                    accepted
                };
                if !accepted {
                    return Err(crate::ServiceError::Stale("warp.generation"));
                }
                Ok(candidate_wire(
                    &lock(&self.warp_slot)?
                        .candidate
                        .clone()
                        .ok_or(crate::ServiceError::Stale("warp.candidates"))?,
                    &key,
                ))
            }
            Err(error) => {
                let reason = error.stable_code();
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(reason.clone()));
                Ok(WarpDetectionWire {
                    candidates: Vec::new(),
                    reason,
                    provider: provider_version,
                    key: key.identity(),
                })
            }
        }
    }

    fn prepare_warp_work(
        &self,
        session: &crate::Session,
        ticket: &SlotTicket,
    ) -> Result<(lumicraft_core::WarpObject, Vec<std::sync::Arc<BudgetLease>>), crate::ServiceError>
    {
        let snapshot = {
            let state = lock(&self.state)?;
            let ledger = state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            )
        };
        let plan = lumicraft_core::RenderPlan::compile(
            &snapshot.upstream_only(),
            lumicraft_core::RenderTarget::Full,
        )?;
        if plan.develop_key() != ticket.key.develop_key {
            return Err(crate::ServiceError::Stale("warp.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != ticket.key.source_size {
            return Err(crate::ServiceError::Stale("warp.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(crate::ServiceError::Budget("warp_proxy_overflow"))?;
        let proxy_lease =
            std::sync::Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        let observations = match self.warp_provider() {
            Some(provider) => provider.observe(&proxy)?,
            None => VisionWarpProvider.observe(&proxy)?,
        };
        // 桥输出的是全代理归一化观测，不是代理像素。按真实源宽高分别回投，
        // 不能把小代理上的锚点直接当 S；尤其 Fit 取整后两轴比例不一定相同。
        let object = crate::warp_analysis::derive_anchors(&observations, size)
            .map_err(|failure| crate::ServiceError::Fault(failure.0))?;
        Ok((object, vec![proxy_lease]))
    }

    /// 确认形变槽：候选几何 + 编辑值 + 期望引用在同一条件事务落定。
    ///
    /// # Errors
    /// 候选失效、代次/激活不匹配、槽非法或档库写失败。
    #[allow(clippy::too_many_lines, reason = "确认临界区按读、事务、发布三段展开")]
    pub fn confirm_warp(
        &self,
        enabled: bool,
        controls: [f64; lumicraft_core::WARP_FEATURE_COUNT],
        strokes: Vec<lumicraft_core::LiquifyStroke>,
    ) -> Result<WarpConfirmWire, crate::ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};
        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        // variant_info / resolve_person_attachment 内部会再取 state 锁，必须在持有 state 之前调用。
        let variant_id = self
            .variant_info()
            .map(|variant| variant.variant_id)
            .unwrap_or_default();

        // 读候选与全部权威状态，随后释放锁再落事务。
        let (
            candidate,
            binding,
            revision,
            variant_id,
            document,
            versions,
            archive,
            expected,
            person_id,
        ) = {
            let state = lock(&self.state)?;
            let ledger = state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(crate::ServiceError::Stale("frozen"));
            }
            let slot = lock(&self.warp_slot)?;
            let candidate = slot
                .candidate
                .as_ref()
                .filter(|set| {
                    set.ticket.generation == state.analysis.generation
                        && set.ticket.activation == state.activation_id
                        && set.key.identity()
                            == state.analysis.key.as_ref().map_or_else(
                                String::new,
                                lumicraft_core::AnalysisRequestKey::identity,
                            )
                })
                .cloned()
                .ok_or(crate::ServiceError::Stale("warp.candidates"))?;
            let session_source = state
                .session
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?
                .source
                .clone();
            let document = ledger.confirmed().clone();
            let mut ids =
                document
                    .local_regions
                    .iter()
                    .filter_map(|region| match &region.geometry {
                        lumicraft_core::RegionGeometry::Person { object_id, .. }
                            if region.enabled =>
                        {
                            Some(object_id.clone())
                        }
                        _ => None,
                    });
            let person_id = ids
                .next()
                .ok_or(crate::ServiceError::Fault("warp.person_missing"))?;
            if ids.next().is_some() {
                return Err(crate::ServiceError::Fault("warp.person_multiple"));
            }
            let archive = self
                .archive_handle()
                .ok_or(crate::ServiceError::Fault("archive.detached"))?;
            let binding = state
                .binding
                .clone()
                .ok_or(crate::ServiceError::Fault("archive.detached"))?;
            let archived = archive
                .variant_revision_token(
                    &binding,
                    (!variant_id.is_empty()).then_some(variant_id.as_str()),
                )
                .map_err(crate::ServiceError::from)?;
            let expected = archived.map(|_| ledger.revision());
            let snapshot =
                lumicraft_io::snapshot_with_document(&session_source, &document, ledger.revision());
            let person_content_id = crate::person::resolve_person_attachment(self, &snapshot)?
                .map(|attachment| attachment.binding.reference().content_id.clone())
                .ok_or(crate::ServiceError::Fault("warp.person_missing"))?;
            (
                candidate,
                binding,
                ledger.revision(),
                variant_id,
                document,
                snapshot.versions.clone(),
                archive,
                expected,
                (person_id, person_content_id),
            )
        };

        let object_id = format!(
            "warp-{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let stored = crate::archive::StoredWarpObject::new(
            &object_id,
            &candidate.object,
            &candidate.key.source_hex,
            &candidate.key.develop_key,
            candidate.key.source_size,
            &person_id.0,
            &person_id.1,
        );
        stored
            .object
            .compile()
            .map_err(|_| crate::ServiceError::Fault("warp.object"))?;

        let slot = WarpSlot {
            object_id: object_id.clone(),
            interpretation: stored.object.interpretation,
            person_object_id: person_id.0.clone(),
            enabled,
            controls,
            strokes,
        };
        let mut confirmed_doc = document.clone();
        confirmed_doc.warp = Some(slot.clone());
        confirmed_doc.schema = confirmed_doc.effective_schema();
        confirmed_doc.validate(
            candidate.key.source_size,
            lumicraft_core::SourceKind::Ordinary,
        )?;

        let save_versions = versions.for_document(&confirmed_doc);
        let saved = archive.save_warp_confirmation(
            &binding,
            (!variant_id.is_empty()).then_some(variant_id.as_str()),
            expected,
            revision + 1,
            &confirmed_doc,
            &save_versions,
            &stored,
        )?;

        // 与皮肤确认同源：档库条件写成功后由账本直接发布同一修订，
        // 不能再用 apply_warp_slot 走一遍手势，否则会双重提交、身份也不更新。
        {
            let mut state = lock(&self.state)?;
            let ledger = state
                .ledger
                .as_mut()
                .ok_or(crate::ServiceError::NoSession)?;
            ledger.publish_exact(confirmed_doc.clone(), saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            self.analysis_invalidate_locked(&mut state);
        }
        let snapshot = self.snapshot_of_confirmed()?;
        lock(&self.state)?.committed = Some(snapshot);
        lock(&self.warp_slot)?.candidate = None;
        self.sync_preview_generations();
        Ok(WarpConfirmWire {
            object_id,
            revision: saved.revision,
            document: confirmed_doc,
        })
    }

    fn confirmed_person_object_for_warp(
        &self,
    ) -> Result<(String, crate::person::PersonAttachment), crate::ServiceError> {
        let state = lock(&self.state)?;
        let session_source = state
            .session
            .as_ref()
            .ok_or(crate::ServiceError::NoSession)?
            .source
            .clone();
        let document = state
            .ledger
            .as_ref()
            .ok_or(crate::ServiceError::NoSession)?
            .confirmed();
        let mut ids = document
            .local_regions
            .iter()
            .filter_map(|region| match &region.geometry {
                lumicraft_core::RegionGeometry::Person { object_id, .. } if region.enabled => {
                    Some(object_id.clone())
                }
                _ => None,
            });
        let Some(id) = ids.next() else {
            return Err(crate::ServiceError::Fault("warp.person_missing"));
        };
        if ids.next().is_some() {
            return Err(crate::ServiceError::Fault("warp.person_multiple"));
        }
        let snapshot = lumicraft_io::snapshot_with_document(
            &session_source,
            document,
            state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?
                .revision(),
        );
        let person = crate::person::resolve_person_attachment(self, &snapshot)?
            .ok_or(crate::ServiceError::Fault("warp.person_missing"))?;
        Ok((id, person))
    }
}

fn candidate_wire(
    set: &WarpCandidateSet,
    key: &lumicraft_core::AnalysisRequestKey,
) -> WarpDetectionWire {
    use lumicraft_core::WarpFeature;
    let name = |feature: WarpFeature| -> String {
        match feature {
            WarpFeature::EyeSize => "eyeSize".to_string(),
            WarpFeature::NoseWidth => "noseWidth".to_string(),
            WarpFeature::MouthWidth => "mouthWidth".to_string(),
            WarpFeature::JawWidth => "jawWidth".to_string(),
            WarpFeature::WaistWidth => "waistWidth".to_string(),
        }
    };
    let anchors = set
        .object
        .anchors
        .iter()
        .map(|anchor| WarpAnchorWire {
            feature: name(anchor.feature),
            x: anchor.center.x,
            y: anchor.center.y,
            inner: anchor.inner,
            outer: anchor.outer,
        })
        .collect();
    WarpDetectionWire {
        candidates: vec![WarpCandidateWire {
            handle: key.identity(),
            anchors,
        }],
        reason: String::new(),
        provider: key.provider_version.clone(),
        key: key.identity(),
    }
}

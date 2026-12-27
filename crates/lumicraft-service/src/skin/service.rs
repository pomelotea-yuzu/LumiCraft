//! 服务仲裁：候选请求、确认事务、槽位应用。
use super::{
    ANALYSIS_SPEC_VERSION, AnalysisRequestKey, Arc, BudgetKind, BudgetLease, CoverageMap,
    EditorService, RawSkin, RenderPlan, RenderTarget, SKIN_COVERAGE_RESULT_TYPE, ServiceError,
    SkinBinding, SkinCandidateSet, SkinCandidateWire, SkinConfirmWire, SkinDetectionWire, SkinMask,
    SkinMaskRef, SkinParams, SkinProvider, SkinSlot, SkinSpot, SkinStroke, SlotTicket, TaskClass,
    TaskPriority, VisionSkinProvider, lock, result_version, skin_request_key,
};
use crate::archive::StoredRangeObject;
use crate::manual_mask_range::RangeConfirmWire;
use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AutoSelectKind, RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION,
    RangeKind, RangeObjectRef,
};

impl EditorService {
    /// 供隔离测试注入合成皮肤供应者；产品路径没有安装者。
    #[doc(hidden)]
    pub fn set_skin_provider_for_test(
        &self,
        provider: Arc<dyn SkinProvider>,
    ) -> Result<(), ServiceError> {
        *lock(&self.skin_provider)? = Some(provider);
        Ok(())
    }

    fn skin_provider(&self) -> Option<Arc<dyn SkinProvider>> {
        self.skin_provider.lock().ok().and_then(|slot| slot.clone())
    }

    /// 当前方案唯一已确认、启用且几何有效的人物对象；局部效果为零也可以用。
    fn confirmed_person_object(
        &self,
    ) -> Result<(String, crate::person::PersonAttachment), ServiceError> {
        let state = lock(&self.state)?;
        let document = state
            .ledger
            .as_ref()
            .ok_or(ServiceError::NoSession)?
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
            return Err(ServiceError::Fault("skin.person_missing"));
        };
        if ids.next().is_some() {
            return Err(ServiceError::Fault("skin.person_multiple"));
        }
        let snapshot = lumicraft_io::snapshot_with_document(
            &state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source,
            document,
            state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .revision(),
        );
        drop(state);
        let attachment = crate::person::resolve_person_attachment(self, &snapshot)?
            .ok_or(ServiceError::Fault("skin.person_missing"))?;
        Ok((id, attachment))
    }

    /// 按需为当前方案求一个皮肤候选。只走 C32 分析工作位，不提交编辑。
    ///
    /// # Errors
    ///
    /// 没有确认人物、平台不可用、多脸／归属失败、保护不足、预算或代次失效。
    pub fn request_skin_candidates(&self) -> Result<SkinDetectionWire, ServiceError> {
        let (person_id, person) = self.confirmed_person_object()?;
        self.request_skin_candidates_with(
            &person_id,
            person.binding.reference().content_id.as_str(),
            person.binding.coverage(),
        )
    }

    /// V3-14/2.6：为指定人物对象求皮肤候选，供合照中逐人分区使用。
    /// `person_id` 须是当前快照里已确认、启用的人物区对象 ID。
    ///
    /// # Errors
    /// 指定人物不存在/身份不符、平台不可用、归属失败、预算或代次失效。
    pub fn request_skin_candidates_for(
        &self,
        person_id: &str,
    ) -> Result<SkinDetectionWire, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        if let Some(stored) = archive.load_range_object(person_id)? {
            if stored.reference.kind != RangeKind::Auto(AutoSelectKind::Person) {
                return Err(ServiceError::Fault("skin.person_missing"));
            }
            let lease = self.budget.try_acquire(
                BudgetKind::External,
                (stored.samples.len() as u64).saturating_mul(4),
            )?;
            let binding = stored
                .binding()
                .map_err(|_| ServiceError::Fault("skin.person_missing"))?;
            let result = self.request_skin_candidates_with(
                person_id,
                &stored.reference.content_id,
                binding.coverage(),
            );
            drop(lease);
            return result;
        }
        // V4-17/4：本人边界可先暂存在内存中（未采用）；皮肤候选按同一覆盖求值。
        if let Some(stored) = crate::lock(&self.portrait_stage)?.find_person_object(person_id) {
            let lease = self.budget.try_acquire(
                BudgetKind::External,
                (stored.samples.len() as u64).saturating_mul(4),
            )?;
            let binding = stored
                .binding()
                .map_err(|_| ServiceError::Fault("skin.person_missing"))?;
            let result = self.request_skin_candidates_with(
                person_id,
                &stored.reference.content_id,
                binding.coverage(),
            );
            drop(lease);
            return result;
        }
        let snapshot = {
            let state = lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let document = ledger.confirmed();
            if !document.local_regions.iter().any(|region| region.enabled
                && matches!(&region.geometry, lumicraft_core::RegionGeometry::Person { object_id, .. }
                    if object_id == person_id))
            {
                return Err(ServiceError::Fault("skin.person_missing"));
            }
            lumicraft_io::snapshot_with_document(&session.source, document, ledger.revision())
        };
        let person = crate::person::resolve_person_attachment_by_id(self, &snapshot, person_id)?;
        self.request_skin_candidates_with(
            person_id,
            &person.binding.reference().content_id,
            person.binding.coverage(),
        )
    }

    fn request_skin_candidates_with(
        &self,
        person_id: &str,
        content_id: &str,
        person: &CoverageMap,
    ) -> Result<SkinDetectionWire, ServiceError> {
        let base_version = self
            .skin_provider()
            .map_or_else(VisionSkinProvider::version, |provider| provider.version());
        let provider_version = format!("{base_version}|person={person_id}|content={content_id}");
        let (key, decision, session) = {
            let version = provider_version.clone();
            let mut state = lock(&self.state)?;
            let session = state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .clone();
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            let upstream = snapshot.upstream_only();
            upstream.validate_params()?;
            if person.request().source_hex != upstream.source.as_hex()
                || person.request().source_size != session.source.effective_size
            {
                return Err(ServiceError::Stale("skin.person_source"));
            }
            let mut key = crate::analysis::canonical_request(
                upstream.source.as_hex(),
                &upstream.develop_key(),
                session.source.effective_size,
                &version,
            );
            key.result_type = SKIN_COVERAGE_RESULT_TYPE.to_string();
            let activation = state.activation_id;
            let decision = state.analysis.request(key.clone(), activation);
            (key, decision, session)
        };
        let ticket = match decision {
            crate::analysis::AnalysisDecision::Ready(ticket) => {
                let slot = lock(&self.skin_slot)?;
                let set = slot
                    .candidate
                    .as_ref()
                    .filter(|set| set.ticket == ticket)
                    .ok_or(ServiceError::Stale("skin.candidates"))?;
                return Ok(candidate_wire(set, &key));
            }
            crate::analysis::AnalysisDecision::BusyTicket(_)
            | crate::analysis::AnalysisDecision::Busy(_) => {
                return Err(ServiceError::Busy("skin.analysis"));
            }
            crate::analysis::AnalysisDecision::Start(ticket) => ticket,
        };
        let admit_key = format!("skin:{}", key.identity());
        let _permit = match self.admit_task(
            TaskClass::Analysis,
            admit_key,
            Vec::new(),
            TaskPriority::Normal,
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
        let outcome = self.prepare_skin_work(&session, &ticket, person);
        match outcome {
            Ok((raw, leases)) => {
                let accepted = {
                    let mut state = lock(&self.state)?;
                    let accepted = state.analysis.finish(&ticket, Ok(()));
                    if accepted {
                        lock(&self.skin_slot)?.candidate = Some(SkinCandidateSet {
                            ticket: ticket.clone(),
                            key: key.clone(),
                            raw,
                            _leases: leases,
                        });
                    }
                    accepted
                };
                if !accepted {
                    return Err(ServiceError::Stale("skin.generation"));
                }
                Ok(candidate_wire(
                    &lock(&self.skin_slot)?
                        .candidate
                        .clone()
                        .ok_or(ServiceError::Stale("skin.candidates"))?,
                    &key,
                ))
            }
            Err(error) => {
                let reason = error.stable_code();
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(reason.clone()));
                Ok(SkinDetectionWire {
                    candidates: Vec::new(),
                    reason,
                    provider: provider_version,
                    key: key.identity(),
                })
            }
        }
    }

    /// V3-14/2.6：把当前所见皮肤候选确认成 `auto_skin` 范围对象（挂命名蒙版，逐人独立）。
    ///
    /// 与旧 `confirm_skin`（单槽 `SkinSlot`）不同，这里写不可变范围对象，供同一个
    /// 合照里的多个人各建一张蒙版；`person` 由调用方挂蒙版时写入 `person_id`，不进覆盖本体。
    ///
    /// # Errors
    /// 无候选、代次失效、无会话/档库或写失败。
    pub fn confirm_skin_range(
        &self,
        person: Option<usize>,
    ) -> Result<RangeConfirmWire, ServiceError> {
        self.confirm_skin_range_seen(person, None)
    }

    /// Confirm the skin range seen by the caller in the current analysis.
    ///
    /// # Errors
    /// The candidate is stale, the coverage is invalid, or the archive write failed.
    pub fn confirm_skin_range_seen(
        &self,
        person: Option<usize>,
        seen: Option<&str>,
    ) -> Result<RangeConfirmWire, ServiceError> {
        use std::sync::atomic::Ordering;
        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        let (raw, key, develop_prefix) = {
            let state = lock(&self.state)?;
            let slot = lock(&self.skin_slot)?;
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
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                state
                    .ledger
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .confirmed(),
                state
                    .ledger
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .revision(),
            );
            (set.raw.clone(), set.key.clone(), snapshot.develop_key())
        };
        let source_size = key.source_size;
        let rect = raw.rect;
        if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
            return Err(ServiceError::Fault("skin_range.outside_source"));
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "auto-skin-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, Ordering::SeqCst)
        );
        let mut reference = RangeObjectRef {
            object_id,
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
            reference: reference.clone(),
            samples: raw.samples.into(),
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive
            .put_range_object(&stored)
            .map_err(|_| ServiceError::Fault("skin_range.persist"))?;
        let _ = person; // 归属写进命名蒙版的 person_id，不进覆盖本体。
        Ok(RangeConfirmWire {
            object_id: reference.object_id,
            develop_prefix,
            content_id: reference.content_id,
        })
    }

    pub(crate) fn analyze_skin_proxy(
        &self,
        proxy: &crate::person::ProxyImage,
        person: &CoverageMap,
    ) -> Result<RawSkin, ServiceError> {
        match self.skin_provider() {
            Some(provider) => provider.analyze(proxy, person),
            None => VisionSkinProvider.analyze(proxy, person),
        }
    }

    fn prepare_skin_work(
        &self,
        session: &Arc<crate::Session>,
        ticket: &SlotTicket,
        person: &CoverageMap,
    ) -> Result<(RawSkin, Vec<Arc<BudgetLease>>), ServiceError> {
        let snapshot = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            )
        };
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        if plan.develop_key() != ticket.key.develop_key {
            return Err(ServiceError::Stale("skin.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != ticket.key.source_size {
            return Err(ServiceError::Stale("skin.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("skin_proxy_overflow"))?;
        let proxy_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        // FIX07 D2：局部边缘后处理的连通域统计与筛选表按代理尺寸列上界
        // （≤ 1 字节/代理像素），在供应者分配前预付，且与候选同寿。
        let post_bytes = (proxy_bytes / 4).max(64);
        let post_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, post_bytes)?);
        let raw = self.analyze_skin_proxy(&proxy, person)?;
        let rect = crate::person::map_rect(raw.rect, (proxy.width, proxy.height), size);
        if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
            drop(proxy_lease);
            return Err(ServiceError::Fault("skin.invalid_rect"));
        }
        let bytes = u64::from(raw.width)
            .checked_mul(u64::from(raw.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("skin_result_overflow"))?;
        let result_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, bytes)?);
        Ok((
            RawSkin {
                width: raw.width,
                height: raw.height,
                rect,
                samples: raw.samples,
                exclusion: raw.exclusion,
                fraction: raw.fraction,
            },
            vec![proxy_lease, post_lease, result_lease],
        ))
    }

    /// 显式确认当前皮肤候选：对象、引用与方案修订在同一条件事务落定。
    ///
    /// # Errors
    ///
    /// 候选代次失效、方案并发更新、参数／点非法或档库写失败。
    #[allow(clippy::too_many_lines, reason = "确认临界区按读、事务、发布三段展开")]
    pub fn confirm_skin(
        &self,
        params: SkinParams,
        strokes: Vec<SkinStroke>,
        spots: Vec<SkinSpot>,
    ) -> Result<SkinConfirmWire, ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};

        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        params
            .validate()
            .map_err(|_| ServiceError::Fault("skin.params"))?;
        let variant_id = self
            .variant_info()
            .map(|variant| variant.variant_id)
            .unwrap_or_default();
        let (candidate, key, binding, revision, document, versions, archive, expected, person_id) =
            {
                let state = lock(&self.state)?;
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                if ledger.is_frozen() {
                    return Err(ServiceError::Stale("frozen"));
                }
                let slot = lock(&self.skin_slot)?;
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
                    .ok_or(ServiceError::Stale("skin.candidates"))?;
                let person_id =
                    {
                        let document = ledger.confirmed();
                        let mut ids =
                            document.local_regions.iter().filter_map(|region| {
                                match &region.geometry {
                                    lumicraft_core::RegionGeometry::Person {
                                        object_id, ..
                                    } if region.enabled => Some(object_id.clone()),
                                    _ => None,
                                }
                            });
                        let id = ids
                            .next()
                            .ok_or(ServiceError::Fault("skin.person_missing"))?;
                        if ids.next().is_some() {
                            return Err(ServiceError::Fault("skin.person_multiple"));
                        }
                        id
                    };
                let archive = self
                    .archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                let binding = state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                let archived = archive
                    .variant_revision_token(
                        &binding,
                        (!variant_id.is_empty()).then_some(variant_id.as_str()),
                    )
                    .map_err(ServiceError::from)?;
                let expected = archived.map(|_| ledger.revision());
                let snapshot = lumicraft_io::snapshot_with_document(
                    &state
                        .session
                        .as_ref()
                        .ok_or(ServiceError::NoSession)?
                        .source,
                    ledger.confirmed(),
                    ledger.revision(),
                );
                (
                    candidate,
                    slot.candidate
                        .as_ref()
                        .map_or_else(key_placeholder, |s| s.key.clone()),
                    binding,
                    ledger.revision(),
                    ledger.confirmed().clone(),
                    snapshot.versions.clone(),
                    archive,
                    expected,
                    person_id,
                )
            };
        let _ = key;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let serial = OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let object_id = format!("skin-{nanos:016x}-{serial:x}");
        let mut document = document;
        document.skin = Some(SkinSlot {
            object_id: object_id.clone(),
            provider_version: candidate.key.provider_version.clone(),
            person_object_id: person_id.clone(),
            enabled: true,
            params,
            strokes,
            spots,
        });
        document.schema = document.effective_schema();
        let versions = versions.for_document(&document);
        let coverage = CoverageMap::new(
            candidate.key.clone(),
            candidate.raw.width,
            candidate.raw.height,
            candidate.raw.rect,
            candidate.raw.samples.clone().into(),
        )
        .map_err(|_| ServiceError::Fault("skin.invalid_result"))?;
        let reference = SkinMaskRef {
            object_id: object_id.clone(),
            schema: lumicraft_core::SKIN_MASK_SCHEMA_VERSION,
            source_hex: candidate.key.source_hex.clone(),
            develop_key: candidate.key.develop_key.clone(),
            source_size: candidate.key.source_size,
            rect: candidate.raw.rect,
            width: candidate.raw.width,
            height: candidate.raw.height,
            content_id: coverage.content_id().to_string(),
            mapping_version: lumicraft_core::SKIN_MAPPING_VERSION,
            result_version: result_version(),
            provider_version: candidate.key.provider_version.clone(),
            os_version: VisionSkinProvider::version(),
            person_object_id: person_id,
            person_content_id: candidate
                .key
                .provider_version
                .rsplit_once("content=")
                .map_or_else(String::new, |(_, value)| value.to_string()),
        };
        let stored =
            crate::archive::StoredSkinMask::new(reference, &coverage, &candidate.raw.exclusion);
        let saved = archive
            .save_skin_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected,
                revision + 1,
                &document,
                &versions,
                &stored,
            )
            .map_err(ServiceError::from)?;
        {
            let mut state = lock(&self.state)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            ledger.publish_exact(document.clone(), saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            self.analysis_invalidate_locked(&mut state);
        }
        let snapshot = self.snapshot_of_confirmed()?;
        lock(&self.state)?.committed = Some(snapshot);
        lock(&self.skin_slot)?.candidate = None;
        self.sync_preview_generations();
        Ok(SkinConfirmWire {
            object_id,
            revision: saved.revision,
            document,
        })
    }
}

fn key_placeholder() -> AnalysisRequestKey {
    skin_request_key(
        &AnalysisRequestKey {
            source_hex: String::new(),
            develop_key: String::new(),
            source_size: (1, 1),
            result_type: SKIN_COVERAGE_RESULT_TYPE.to_string(),
            provider_version: String::new(),
            spec_version: ANALYSIS_SPEC_VERSION,
        },
        "",
    )
}

fn candidate_wire(set: &SkinCandidateSet, key: &AnalysisRequestKey) -> SkinDetectionWire {
    let excluded = set.raw.exclusion.iter().filter(|v| **v != 0).count();
    SkinDetectionWire {
        candidates: vec![SkinCandidateWire {
            handle: "skin-1".to_string(),
            x0: set.raw.rect.x0,
            y0: set.raw.rect.y0,
            x1: set.raw.rect.x1,
            y1: set.raw.rect.y1,
            coverage: set.raw.fraction,
            excluded_fraction: excluded as f32 / set.raw.exclusion.len().max(1) as f32,
        }],
        reason: String::new(),
        provider: key.provider_version.clone(),
        key: key.identity(),
    }
}

/// 按确切方案解析确认皮肤对象；缺附件或不匹配一律 fail closed。
///
/// # Errors
///
/// 档库不可用、对象缺失损坏、上游人物不符、点非法或预算不足。
pub(crate) fn resolve_skin_attachment(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    slot: Option<&SkinSlot>,
    person: Option<&crate::person::PersonAttachment>,
) -> Result<Option<crate::archive::SkinAttachment>, ServiceError> {
    let Some(slot) = slot else { return Ok(None) };
    if slot.neutral() {
        return Ok(None);
    }
    slot.params
        .validate()
        .map_err(|_| ServiceError::Fault("skin.params"))?;
    let person = person.ok_or(ServiceError::Fault("skin.person_missing"))?;
    if slot.person_object_id != person.binding.reference().object_id {
        return Err(ServiceError::Fault("skin.person_binding"));
    }
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let expected = skin_request_key(person.binding.coverage().request(), &slot.provider_version);
    if expected.source_hex != snapshot.source.as_hex()
        || expected.develop_key != snapshot.develop_key()
    {
        return Err(ServiceError::Fault("skin.develop"));
    }
    let (mask, stored) = archive.resolve_skin_binding(&slot.object_id, &expected)?;
    if mask.reference().person_content_id != person.binding.reference().content_id {
        return Err(ServiceError::Fault("skin.person_content"));
    }
    // 编辑后的笔迹只用于派生执行视图，不改档库中的确认对象本体。
    let baked = lumicraft_core::bake_strokes(mask.coverage(), mask.exclusion(), &slot.strokes);
    let coverage = CoverageMap::new(
        mask.coverage().request().clone(),
        mask.coverage().width(),
        mask.coverage().height(),
        mask.coverage().rect(),
        baked,
    )
    .map_err(|_| ServiceError::Fault("skin.strokes"))?;
    let edited = SkinMask::new(mask.reference().clone(), coverage, mask.exclusion().into())
        .map_err(|_| ServiceError::Fault("skin.mask"))?;
    let binding = SkinBinding::new(
        edited,
        slot.params,
        slot.strokes.clone(),
        slot.spots.clone(),
    );
    for spot in &slot.spots {
        spot.validate(person.binding.reference().source_size)
            .map_err(|_| ServiceError::Fault("skin.spot_invalid"))?;
        let (dx, dy) = spot
            .donor
            .ok_or(ServiceError::Fault("skin.donor_missing"))?;
        // 与执行器共用 S 像素中心采样（含确认修边与保护）。不能把 S 坐标
        // 直接当成代理栅格索引，否则缩放代理上的有效点会采到别处。
        if lumicraft_core::skin::weight_at_pixel(&binding, spot.x as u32, spot.y as u32) <= 0.0
            || lumicraft_core::skin::weight_at_pixel(&binding, dx as u32, dy as u32) <= 0.0
        {
            return Err(ServiceError::Fault("skin.spot_outside_skin"));
        }
    }
    let lease = Arc::new(archive.skin_binding_lease(&stored, &service.budget)?);
    Ok(Some(crate::archive::SkinAttachment { binding, lease }))
}

impl EditorService {
    /// 确认后编辑精修槽：走现有手势事务，撤销／重开与其他编辑同源。
    ///
    /// # Errors
    /// 令牌过期、槽内容非法或档库冻结。
    pub fn apply_skin_slot(&self, slot: SkinSlot) -> Result<crate::CommitOutcome, ServiceError> {
        // 禁止让无法成像的点先进入已确认文档和自动保存队列。
        if !slot.spots.is_empty() {
            let snapshot = self.committed().ok_or(ServiceError::NotCommitted)?;
            let person = crate::person::resolve_person_attachment(self, &snapshot)?;
            resolve_skin_attachment(self, &snapshot, Some(&slot), person.as_ref())?;
        }
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::Skin(Some(slot))])?;
        self.draft_commit(token)
    }

    /// 停用精修：只移除当前方案槽，档库对象不删除，便于重开恢复。
    ///
    /// # Errors
    /// 冻结或令牌失效。
    pub fn disable_skin(&self) -> Result<crate::CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::Skin(None)])?;
        self.draft_commit(token)
    }
}

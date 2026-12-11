//! 服务仲裁：候选请求、确认事务、手势与槽位应用。
use super::{
    AnalysisRequestKey, Arc, BudgetKind, BudgetLease, CoverageMap, EditorService, MakeupBinding,
    MakeupCandidateSet, MakeupConfirmWire, MakeupDetectionWire, MakeupMaskRef, MakeupParams,
    MakeupPart, MakeupProvider, MakeupSlot, RawMakeup, RenderPlan, RenderTarget, ServiceError,
    SlotTicket, TaskClass, TaskPriority, VisionMakeupProvider, candidate_wire, lock,
    makeup_request_key, result_version,
};

impl EditorService {
    /// 隔离测试注入合成美妆供应者；产品路径没有安装者。
    #[doc(hidden)]
    pub fn set_makeup_provider_for_test(
        &self,
        provider: Arc<dyn MakeupProvider>,
    ) -> Result<(), ServiceError> {
        *lock(&self.makeup_provider)? = Some(provider);
        Ok(())
    }

    fn makeup_provider(&self) -> Option<Arc<dyn MakeupProvider>> {
        self.makeup_provider
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }

    pub(crate) fn drop_stale_makeup_candidate(&self, state: &crate::ServiceState) {
        if let Ok(mut slot) = self.makeup_slot.lock()
            && slot.candidate.as_ref().is_some_and(|candidate| {
                candidate.ticket.activation != state.activation_id
                    || candidate.ticket.generation != state.analysis.generation
            })
        {
            slot.candidate = None;
        }
    }

    fn confirmed_person_for_makeup(
        &self,
    ) -> Result<(String, String, crate::person::PersonAttachment, u64), ServiceError> {
        let state = lock(&self.state)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let confirmed_revision = ledger.revision();
        let document = ledger.confirmed();
        let mut regions = document.local_regions.iter().filter(|region| {
            region.enabled
                && matches!(
                    region.geometry,
                    lumicraft_core::RegionGeometry::Person { .. }
                )
        });
        let region = regions
            .next()
            .ok_or(ServiceError::Fault("makeup.person_missing"))?
            .clone();
        if regions.next().is_some() {
            return Err(ServiceError::Fault("makeup.person_multiple"));
        }
        drop(regions);
        let object_id = match &region.geometry {
            lumicraft_core::RegionGeometry::Person { object_id, .. } => object_id.clone(),
            _ => return Err(ServiceError::Fault("makeup.person_missing")),
        };
        let snapshot = lumicraft_io::snapshot_with_document(
            &state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source,
            document,
            confirmed_revision,
        );
        drop(state);
        let person = crate::person::resolve_person_attachment(self, &snapshot)?
            .ok_or(ServiceError::Fault("makeup.person_missing"))?;
        let mut clean = region;
        clean.params = lumicraft_core::ParamSet::default();
        let canonical =
            lumicraft_core::local::canonical_regions(std::slice::from_ref(&clean), false, false);
        let trim = lumicraft_core::digest(std::slice::from_ref(&canonical));
        let range_id = lumicraft_core::digest(&[
            object_id.clone(),
            person.binding.reference().content_id.clone(),
            trim,
        ]);
        Ok((object_id, range_id, person, confirmed_revision))
    }

    fn live_makeup_key(&self, provider_version: &str) -> Result<AnalysisRequestKey, ServiceError> {
        let state = lock(&self.state)?;
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let upstream = lumicraft_io::snapshot_with_document(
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
        )
        .upstream_only();
        upstream.validate_params()?;
        Ok(makeup_request_key(
            &crate::analysis::canonical_request(
                upstream.source.as_hex(),
                &upstream.develop_key(),
                session.source.effective_size,
                provider_version,
            ),
            provider_version,
            "",
        ))
    }

    /// 按需为当前方案求一组唇／颊候选，只走 C32 分析工作位。
    ///
    /// # Errors
    /// 没有确认人物、平台不可用、代次失效或预算不足。
    pub fn request_makeup_candidates(&self) -> Result<MakeupDetectionWire, ServiceError> {
        let (person_id, range_id, person, _) = self.confirmed_person_for_makeup()?;
        let base_version = self
            .makeup_provider()
            .map_or_else(VisionMakeupProvider::version, |provider| provider.version());
        let provider_version = format!(
            "{base_version}|person={}|content={}|range={}",
            person_id,
            person.binding.reference().content_id,
            range_id
        );
        let key = self.live_makeup_key(&provider_version)?;
        let (decision, activation) = {
            let mut state = lock(&self.state)?;
            let activation = state.activation_id;
            let decision = state.analysis.request(key.clone(), activation);
            (decision, activation)
        };
        let ticket = match decision {
            crate::analysis::AnalysisDecision::Ready(ticket) => {
                let slot = lock(&self.makeup_slot)?;
                let set = slot.candidate.as_ref().filter(|set| set.ticket == ticket);
                return set
                    .map(candidate_wire)
                    .ok_or(ServiceError::Stale("makeup.candidates"));
            }
            crate::analysis::AnalysisDecision::BusyTicket(_)
            | crate::analysis::AnalysisDecision::Busy(_) => {
                return Err(ServiceError::Busy("makeup.analysis"));
            }
            crate::analysis::AnalysisDecision::Start(ticket) => ticket,
        };
        let admit_key = format!("makeup:{}", key.identity());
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
        let outcome = self.prepare_makeup_work(&ticket, &person, &key);
        match outcome {
            Ok((raw, leases)) => {
                let accepted = {
                    let mut state = lock(&self.state)?;
                    let accepted = state.analysis.finish(&ticket, Ok(()));
                    if accepted {
                        lock(&self.makeup_slot)?.candidate = Some(MakeupCandidateSet {
                            ticket: ticket.clone(),
                            key: key.clone(),
                            raw,
                            range_id: range_id.clone(),
                            person_id: person_id.clone(),
                            person_content_id: person.binding.reference().content_id.clone(),
                            _leases: leases,
                        });
                    }
                    accepted
                };
                if !accepted {
                    return Err(ServiceError::Stale("makeup.generation"));
                }
                let _ = activation;
                Ok(candidate_wire(
                    &lock(&self.makeup_slot)?
                        .candidate
                        .clone()
                        .ok_or(ServiceError::Stale("makeup.candidates"))?,
                ))
            }
            Err(error) => {
                let reason = error.stable_code();
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(reason.clone()));
                Ok(MakeupDetectionWire {
                    candidates: Vec::new(),
                    reason,
                    provider: key.provider_version.clone(),
                    key: key.identity(),
                })
            }
        }
    }

    fn prepare_makeup_work(
        &self,
        ticket: &SlotTicket,
        person: &crate::person::PersonAttachment,
        key: &AnalysisRequestKey,
    ) -> Result<(RawMakeup, Vec<Arc<BudgetLease>>), ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        if plan.develop_key() != key.develop_key {
            return Err(ServiceError::Stale("makeup.develop"));
        }
        let session = lock(&self.state)?
            .session
            .clone()
            .ok_or(ServiceError::NoSession)?;
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != key.source_size {
            return Err(ServiceError::Stale("makeup.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("makeup_proxy_overflow"))?;
        let proxy_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        let raw = match self.makeup_provider() {
            Some(provider) => provider.analyze(&proxy, person.binding.coverage())?,
            None => VisionMakeupProvider.analyze(&proxy, person.binding.coverage())?,
        };
        let raw_bytes = ((raw.lip.as_ref().map_or(0, Vec::len)
            + raw.blush.as_ref().map_or(0, Vec::len)) as u64)
            .checked_mul(4)
            .and_then(|n| n.checked_add(raw.lip_exclusion.len() as u64))
            .and_then(|n| n.checked_add(raw.blush_exclusion.len() as u64))
            .ok_or(ServiceError::Budget("makeup_result_overflow"))?;
        let result_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, raw_bytes)?);
        let _ = ticket;
        Ok((raw, vec![proxy_lease, result_lease]))
    }

    /// 显式确认当前候选：对象、引用与方案修订在同一条件事务落定。
    ///
    /// # Errors
    /// 候选代次失效、方案并发更新、手势／普通保存未结算、写失败。
    #[allow(
        clippy::too_many_lines,
        reason = "权威段按初验、构造、锁内复核三段展开"
    )]
    pub fn confirm_makeup(&self, params: MakeupParams) -> Result<MakeupConfirmWire, ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};

        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        params
            .validate()
            .map_err(|_| ServiceError::Fault("makeup.params"))?;
        let _ = self.variant_info();
        let (candidate, provider_version, person_id, range_id, person_content_id) = {
            let state = lock(&self.state)?;
            let slot = lock(&self.makeup_slot)?;
            let set = slot
                .candidate
                .as_ref()
                .filter(|set| {
                    set.ticket.activation == state.activation_id
                        && set.ticket.generation == state.analysis.generation
                        && state.analysis.key.as_ref() == Some(&set.key)
                })
                .cloned()
                .ok_or(ServiceError::Stale("makeup.candidates"))?;
            (
                set.clone(),
                set.key.provider_version.clone(),
                set.person_id.clone(),
                set.range_id.clone(),
                set.person_content_id.clone(),
            )
        };
        let live = self.live_makeup_key(&provider_version)?;
        if candidate.key != live {
            return Err(ServiceError::Stale("makeup.input"));
        }
        let (revision, variant_id, document, source_kind, versions, archive, expected, binding) = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archived = archive
                .variant_revision_token(
                    &binding,
                    (!variant_id.is_empty()).then_some(variant_id.as_str()),
                )
                .map_err(ServiceError::from)?;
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
                ledger.revision(),
                variant_id,
                ledger.confirmed().clone(),
                state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source
                    .source_kind(),
                snapshot.versions.clone(),
                archive,
                archived.map(|_| ledger.revision()),
                binding,
            )
        };
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "makeup-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let mut confirmed = document.clone();
        confirmed.makeup = Some(MakeupSlot {
            object_id: object_id.clone(),
            provider_version: candidate.key.provider_version.clone(),
            person_range_id: range_id.clone(),
            interpretation: 1,
            lip_available: candidate.raw.lip_available,
            blush_available: candidate.raw.blush_available,
            params,
        });
        confirmed.schema = confirmed.effective_schema();
        confirmed
            .validate(candidate.key.source_size, source_kind)
            .map_err(|_| ServiceError::Fault("makeup.document"))?;
        let save_versions = versions.for_document(&confirmed);
        let reference = MakeupMaskRef {
            object_id: object_id.clone(),
            schema: lumicraft_core::MAKEUP_MASK_SCHEMA_VERSION,
            source_hex: candidate.key.source_hex.clone(),
            develop_key: candidate.key.develop_key.clone(),
            source_size: candidate.key.source_size,
            rect: candidate.raw.rect,
            width: candidate.raw.width,
            height: candidate.raw.height,
            lip_content_id: candidate.raw.lip.as_ref().map_or_else(String::new, |_| {
                lumicraft_core::digest(&[format!("lip:{object_id}")])
            }),
            blush_content_id: candidate.raw.blush.as_ref().map_or_else(String::new, |_| {
                lumicraft_core::digest(&[format!("blush:{object_id}")])
            }),
            mapping_version: lumicraft_core::MAKEUP_MAPPING_VERSION,
            result_version: result_version(),
            provider_version: candidate.key.provider_version.clone(),
            os_version: VisionMakeupProvider::version(),
            person_object_id: person_id,
            person_content_id,
            person_range_id: range_id.clone(),
            interpretation: 1,
        };
        let lip_map = candidate
            .raw
            .lip
            .as_ref()
            .map(|samples| {
                CoverageMap::new(
                    candidate.key.clone(),
                    candidate.raw.width,
                    candidate.raw.height,
                    candidate.raw.rect,
                    Arc::from(samples.as_slice()),
                )
            })
            .transpose()
            .map_err(|_| ServiceError::Fault("makeup.lip_result"))?;
        let blush_map = candidate
            .raw
            .blush
            .as_ref()
            .map(|samples| {
                CoverageMap::new(
                    candidate.key.clone(),
                    candidate.raw.width,
                    candidate.raw.height,
                    candidate.raw.rect,
                    Arc::from(samples.as_slice()),
                )
            })
            .transpose()
            .map_err(|_| ServiceError::Fault("makeup.blush_result"))?;
        let lip_content = lip_map
            .as_ref()
            .map_or_else(String::new, |map| map.content_id().to_string());
        let blush_content = blush_map
            .as_ref()
            .map_or_else(String::new, |map| map.content_id().to_string());
        let reference = MakeupMaskRef {
            lip_content_id: lip_content,
            blush_content_id: blush_content,
            ..reference
        };
        let stored = crate::archive::StoredMakeupMask::new(
            reference,
            lip_map
                .as_ref()
                .map(|map| (map, candidate.raw.lip_exclusion.as_slice())),
            blush_map
                .as_ref()
                .map(|map| (map, candidate.raw.blush_exclusion.as_slice())),
        );
        // 与 C16 同一权威边界：候选票、范围身份、激活、账本头、手势与普通保存都在此复核。
        let saved = {
            let mut state = lock(&self.state)?;
            let mut slot = lock(&self.makeup_slot)?;
            if state.activation_id != candidate.ticket.activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
                || slot
                    .candidate
                    .as_ref()
                    .is_none_or(|active| active.ticket != candidate.ticket)
                || live != candidate.key
            {
                return Err(ServiceError::Stale("makeup.confirm_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() || ledger.revision() != revision || ledger.gesture_owned() {
                return Err(ServiceError::Stale("makeup.confirm_revision"));
            }
            if !self.queue.settle(std::time::Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(ServiceError::Busy("makeup.confirm_save"));
            }
            let source = state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source
                .clone();
            let snapshot = lumicraft_io::snapshot_with_document(&source, &confirmed, revision + 1);
            snapshot.validate_params()?;
            let saved = archive.save_makeup_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected,
                revision + 1,
                &confirmed,
                &save_versions,
                &stored,
            )?;
            state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .publish_exact(confirmed.clone(), saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            slot.candidate = None;
            drop(slot);
            state.committed = Some(snapshot);
            self.queue
                .attach(binding.clone(), Some(saved.revision), variant_id.clone());
            self.analysis_invalidate_locked(&mut state);
            saved
        };
        self.sync_preview_generations();
        Ok(MakeupConfirmWire {
            object_id,
            revision: saved.revision,
            document: confirmed,
        })
    }

    /// 确认后改两项强度：走既有手势事务，与撤销／重开同源。
    ///
    /// # Errors
    /// 槽非法、冻结或令牌失效。
    pub fn apply_makeup_slot(
        &self,
        slot: MakeupSlot,
    ) -> Result<crate::CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::Makeup(Some(slot))])?;
        self.draft_commit(token)
    }

    /// 开一次美妆强度手势；拖动中只更新草稿，松手才推进一个修订。
    ///
    /// # Errors
    /// 无会话或冻结。
    pub fn begin_makeup_gesture(&self) -> Result<crate::GestureToken, ServiceError> {
        self.begin_gesture()
    }

    /// 把一次拖动中的强度写进草稿，不改变确认修订。
    ///
    /// # Errors
    /// 令牌失效或槽非法。
    pub fn draft_makeup(
        &self,
        token: crate::GestureToken,
        slot: MakeupSlot,
    ) -> Result<(), ServiceError> {
        self.draft_apply(token, &[crate::EditPatch::Makeup(Some(slot))])?;
        Ok(())
    }

    /// 松手提交本次手势；同值不改变修订。
    ///
    /// # Errors
    /// 令牌失效或保存失败。
    pub fn commit_makeup_gesture(
        &self,
        token: crate::GestureToken,
    ) -> Result<crate::CommitOutcome, ServiceError> {
        self.draft_commit(token)
    }

    /// 取消未提交的手势：离开工具／迟到回执都不写修订。
    ///
    /// # Errors
    /// 令牌不属于当前会话或账本已冻结。
    pub fn cancel_makeup_gesture(&self, token: crate::GestureToken) -> Result<(), ServiceError> {
        self.draft_cancel(token)?;
        Ok(())
    }

    /// 显式移除美妆槽；档库对象保留，便于重开恢复。
    ///
    /// # Errors
    /// 冻结或令牌失效。
    pub fn disable_makeup(&self) -> Result<crate::CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::Makeup(None)])?;
        self.draft_commit(token)
    }
}

/// 按确切方案解析确认美妆对象；缺附件、版本或有效范围不符一律 fail closed。
///
/// # Errors
/// 档库不可用、对象缺失损坏、上游人物不符或预算不足。
pub(crate) fn resolve_makeup_attachment(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    slot: Option<&MakeupSlot>,
    person: Option<&crate::person::PersonAttachment>,
) -> Result<Option<crate::archive::MakeupAttachment>, ServiceError> {
    let Some(slot) = slot else { return Ok(None) };
    if slot.neutral() {
        return Ok(None);
    }
    slot.params
        .validate()
        .map_err(|_| ServiceError::Fault("makeup.params"))?;
    let person = person.ok_or(ServiceError::Fault("makeup.person_missing"))?;
    if slot.person_range_id.is_empty() || slot.interpretation == 0 {
        return Err(ServiceError::Fault("makeup.slot"));
    }
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let expected = makeup_request_key(
        person.binding.coverage().request(),
        &slot.provider_version,
        &slot.person_range_id,
    );
    if expected.source_hex != snapshot.source.as_hex()
        || expected.develop_key != snapshot.develop_key()
    {
        return Err(ServiceError::Fault("makeup.develop"));
    }
    let (mask, stored) = archive.resolve_makeup_binding(&slot.object_id, &expected)?;
    if mask.reference().person_content_id != person.binding.reference().content_id
        || mask.reference().person_range_id != slot.person_range_id
    {
        return Err(ServiceError::Fault("makeup.person_range"));
    }
    let active = |part| slot.params.strength(part) > 0.0 && slot.available(part);
    if active(MakeupPart::Lip) && mask.coverage(MakeupPart::Lip).is_none() {
        return Err(ServiceError::Fault("makeup.lip_missing"));
    }
    if active(MakeupPart::Blush) && mask.coverage(MakeupPart::Blush).is_none() {
        return Err(ServiceError::Fault("makeup.blush_missing"));
    }
    let lease = Arc::new(archive.makeup_binding_lease(&stored, &service.budget)?);
    Ok(Some(crate::archive::MakeupAttachment {
        binding: MakeupBinding::new(mask, slot.params),
        lease,
    }))
}

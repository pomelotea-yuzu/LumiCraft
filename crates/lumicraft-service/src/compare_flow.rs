//! C26 D5 · 同图方案并排的只读渲染会话。
//!
//! 两侧各自持有确认快照与侧别意图号；比较期间不改账本、历史或当前方案指针。
//! 帧、IPC 与临时额度都按侧别独立接纳，退出时由最后一个持有者归还。

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::too_many_lines
)]

use std::sync::Arc;

use super::{
    BudgetKind, EditorService, Lookup, RenderPlan, RenderTarget, ServiceError, Session, SourceKind,
    VariantEntry, lock,
};
use lumicraft_core::ImagingSnapshot;
use lumicraft_io::{AlphaHandling, encode_png, to_srgb8};

/// 比较会话中的一侧：身份与不可变快照在开场时冻结。
#[derive(Debug, Clone)]
pub struct CompareView {
    pub info: VariantEntry,
    pub snapshot: ImagingSnapshot,
    pub inputs: Vec<Arc<lumicraft_core::BoundInput>>,
    /// 本侧已接纳的最大意图；对侧推进不影响这里。
    pub intent_high: u64,
}

#[derive(Debug)]
pub struct CompareState {
    pub id: u64,
    pub session: Arc<Session>,
    pub views: [CompareView; 2],
}

/// 开场回执。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareOpen {
    pub session_id: u64,
    pub left: CompareViewInfo,
    pub right: CompareViewInfo,
    pub activation_id: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareViewInfo {
    pub variant_id: String,
    pub name: String,
    pub revision: u64,
}

impl EditorService {
    /// 开场：两套已存方案必须属于当前同一原片；读档失败时旧会话不变。
    pub fn compare_open(&self, left_id: &str, right_id: &str) -> Result<CompareOpen, ServiceError> {
        if left_id == right_id {
            return Err(ServiceError::Fault("compare.same_variant"));
        }
        let (binding, session, archive, activation) = {
            let state = lock(&self.state)?;
            (
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?),
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state.activation_id,
            )
        };
        let kind: SourceKind = session.source.source_kind();
        let extent = session.source.effective_size;
        let mut views = Vec::with_capacity(2);
        for id in [left_id, right_id] {
            let Lookup::Matched(record) =
                archive.lookup_variant(&binding, Some(id), kind, extent, true)?
            else {
                return Err(ServiceError::Fault("compare.variant_missing"));
            };
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                &record.document,
                record.revision,
            );
            snapshot.validate_params()?;
            let info = VariantEntry {
                variant_id: record.variant_id,
                name: record.variant_name,
                revision: record.revision,
                revision_token: record.revision_token,
                current: false,
            };
            views.push(CompareView {
                info,
                snapshot: self.capture_external(&snapshot),
                inputs: Vec::new(),
                intent_high: 0,
            });
        }
        let mut prepared = Vec::new();
        for view in &views {
            prepared.push(self.prepare_external(&view.snapshot.external_refs)?);
        }
        for (view, inputs) in views.iter_mut().zip(prepared) {
            view.inputs = inputs;
        }
        let id = self
            .activation_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (left, right) = {
            let mut iter = views.into_iter();
            (iter.next().expect("两侧"), iter.next().expect("两侧"))
        };
        let open = CompareOpen {
            session_id: id,
            left: CompareViewInfo {
                variant_id: left.info.variant_id.clone(),
                name: left.info.name.clone(),
                revision: left.info.revision,
            },
            right: CompareViewInfo {
                variant_id: right.info.variant_id.clone(),
                name: right.info.name.clone(),
                revision: right.info.revision,
            },
            activation_id: activation,
        };
        *lock(&self.compare)? = Some(CompareState {
            id,
            session,
            views: [left, right],
        });
        Ok(open)
    }

    /// 单侧取片：只有本侧更新的意图能替换本侧上一帧；另一侧不受影响。
    pub fn compare_frame(
        &self,
        session_id: u64,
        side: usize,
        intent: u64,
        target: RenderTarget,
    ) -> Result<Vec<u8>, ServiceError> {
        if side > 1 {
            return Err(ServiceError::Fault("compare.side"));
        }
        let (session, view) = {
            let slot = lock(&self.compare)?;
            let state = slot
                .as_ref()
                .filter(|state| state.id == session_id)
                .ok_or(ServiceError::Stale("compare_session"))?;
            if intent <= state.views[side].intent_high {
                return Err(ServiceError::Stale("compare_intent"));
            }
            (Arc::clone(&state.session), state.views[side].clone())
        };
        let bytes = session.verified()?;
        let plan = RenderPlan::compile_with_inputs(&view.snapshot, target, &view.inputs)?;
        let delivered = self.render(
            &session.source,
            &bytes,
            &view.snapshot,
            target,
            &plan.plan_id,
            &view.inputs,
            None,
            None,
        )?;
        let pixels = to_srgb8(&delivered, AlphaHandling::Keep);
        let expected = u64::from(pixels.width)
            .checked_mul(u64::from(pixels.height))
            .and_then(|value| value.checked_mul(4))
            .ok_or(ServiceError::Fault("frame_size_overflow"))?;
        let _lease = self.budget.try_acquire(BudgetKind::IpcCopy, expected)?;
        let png = encode_png(&pixels).map_err(|_| ServiceError::Fault("frame_encode"))?;
        let mut slot = lock(&self.compare)?;
        let state = slot
            .as_mut()
            .filter(|state| state.id == session_id)
            .ok_or(ServiceError::Stale("compare_session"))?;
        state.views[side].intent_high = intent;
        Ok(png)
    }

    /// 退出：丢弃临时快照与输入租约；暖缓存不动。
    pub fn compare_close(&self, session_id: u64) {
        if let Ok(mut slot) = lock(&self.compare)
            && slot.as_ref().is_some_and(|state| state.id == session_id)
        {
            *slot = None;
        }
    }

    /// 会话是否仍在；切图、换方案或退出后旧请求一律拒绝。
    pub fn compare_active(&self, session_id: u64) -> bool {
        lock(&self.compare).is_ok_and(|slot| slot.as_ref().is_some_and(|s| s.id == session_id))
    }

    /// 比较会话里某一侧的方案身份，供「续修」决定切换目标。
    pub fn compare_variant_id(&self, session_id: u64, side: usize) -> Option<String> {
        lock(&self.compare)
            .ok()?
            .as_ref()
            .filter(|state| state.id == session_id)?
            .views
            .get(side)
            .map(|view| view.info.variant_id.clone())
    }
}

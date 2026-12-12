// 源码模块边界整理 · 服务批：批导驱动与结果。
use super::{
    Arc, BatchItemState, EditorService, ExportBatch, Ordering, ServiceError, VecDeque, lock,
    retryable,
};
#[cfg(test)]
use crate::export_probe::ExportProbePoint;

impl EditorService {
    /// 在后台工作位串行跑完一批；同一时刻只有一批。
    ///
    /// # Errors
    ///
    /// 批次号不存在或与当前不符。
    pub fn export_start(self: &Arc<Self>, id: u64) -> Result<(), ServiceError> {
        let service = Arc::clone(self);
        std::thread::Builder::new()
            .name(format!("lumicraft-export-{id}"))
            .spawn(move || {
                let _ = service.export_drive(id);
            })
            .map_err(|_| ServiceError::Busy("batch.thread"))?;
        Ok(())
    }

    /// 串行执行一批；测试可直接驱动，桌面走 [`Self::export_start`]。
    ///
    /// # Errors
    ///
    /// 批次号不存在或与当前不符。
    pub fn export_drive(&self, id: u64) -> Result<ExportBatch, ServiceError> {
        let mut queue: VecDeque<String> = {
            let slot = lock(&self.batch)?;
            let active = slot
                .as_ref()
                .filter(|a| a.id == id)
                .ok_or(ServiceError::Stale("batch"))?;
            active
                .batch
                .items
                .iter()
                .filter(|item| matches!(item.state, BatchItemState::Pending))
                .map(|item| item.photo_id.clone())
                .collect()
        };
        while let Some(photo_id) = queue.pop_front() {
            // 停止、领取与尝试号在同一锁边界仲裁：停止先落就不再派工。
            let claim = {
                let mut slot = lock(&self.batch)?;
                let active = slot
                    .as_mut()
                    .filter(|a| a.id == id)
                    .ok_or(ServiceError::Stale("batch"))?;
                let Some(item) = active
                    .batch
                    .items
                    .iter_mut()
                    .find(|item| item.photo_id == photo_id)
                else {
                    continue;
                };
                if !matches!(item.state, BatchItemState::Pending) {
                    continue;
                }
                let Some(ticket) = active
                    .tickets
                    .iter()
                    .find(|ticket| ticket.photo_id == photo_id && ticket.prepare_failure.is_none())
                    .cloned()
                else {
                    item.state = BatchItemState::Failed {
                        reason: "batch.no_ticket".to_string(),
                        retryable: false,
                        attempt: 0,
                    };
                    continue;
                };
                if active.stop.load(Ordering::SeqCst) {
                    item.state = BatchItemState::NotRun;
                    active.batch.stopped = true;
                    continue;
                }
                let attempt = active.attempts.entry(photo_id.clone()).or_insert(0);
                *attempt += 1;
                let attempt = *attempt;
                item.state = BatchItemState::Running;
                (ticket, Arc::clone(&active.current_cancel), attempt)
            };
            let (ticket, cancel, attempt) = claim;
            cancel.store(false, Ordering::SeqCst);
            let result = self.execute_ticket(&ticket, &cancel);
            let (state, release) = match result {
                Ok(report) => (
                    BatchItemState::Published {
                        file_name: ticket.file_name.clone(),
                        bytes: report.bytes,
                    },
                    true,
                ),
                Err(ServiceError::Cancelled(_)) => (BatchItemState::Cancelled { attempt }, true),
                Err(error) => {
                    let retry = retryable(&error);
                    (
                        BatchItemState::Failed {
                            reason: error.stable_code(),
                            retryable: retry,
                            attempt,
                        },
                        !retry,
                    )
                }
            };
            // 迟到回包按尝试号拒绝，不覆盖更新的重试结果。
            self.export_mark_attempt(id, &photo_id, attempt, state);
            if release {
                self.release_ticket_inputs(id, &photo_id);
            }
            // 在办重试必须由同一驱动重新领取；只在这一轮队列里插队。
            #[cfg(test)]
            self.probe_wait(ExportProbePoint::RetryBeforeTake);
            let next = {
                let mut slot = lock(&self.batch)?;
                let active = slot.as_mut().filter(|a| a.id == id);
                active
                    .filter(|a| !a.stop.load(Ordering::SeqCst))
                    .and_then(|a| a.retry.take())
            };
            if let Some(next) = next {
                queue.push_front(next);
            }
        }
        self.export_finish(id)
    }

    /// 本机取证：在派工前从已经接纳的单张原票读取实际冻结规格与成像身份。
    #[doc(hidden)]
    #[must_use]
    pub fn export_identity_for_evidence(&self, id: u64) -> Option<serde_json::Value> {
        let guard = self.batch.lock().ok()?;
        let active = guard.as_ref().filter(|batch| batch.id == id)?;
        let [ticket] = &active.tickets[..] else {
            return None;
        };
        if ticket.prepare_failure.is_some() {
            return None;
        }
        let plan = crate::person::compile_plan_with_deps(
            &ticket.snapshot,
            ticket.size.render_target(),
            &ticket.inputs,
            ticket.local_lut.as_ref(),
            ticket.person.as_ref(),
            ticket.skin.as_ref().map(|attachment| &attachment.binding),
            ticket.warp.as_ref().map(|attachment| &attachment.binding),
            ticket.makeup.as_ref().map(|attachment| &attachment.binding),
            ticket.auto.as_ref(),
            ticket.composition.as_ref().map(|a| &a.binding),
            ticket.lens.as_ref().map(|a| &a.ops),
        )
        .ok()?;
        (plan.plan_id == ticket.plan_id).then(|| {
            serde_json::json!({
                "batchId": id,
                "photoId": ticket.photo_id,
                "variantId": ticket.variant_id,
                "revision": ticket.snapshot.revision,
                "revisionToken": ticket.revision_token,
                "imagingId": plan.imaging_id,
                "format": ticket.format.as_str(),
                "size": ticket.size.as_str(),
            })
        })
    }

    /// 查询当前或最近一批，切图／换组不影响。
    #[must_use]
    pub fn export_status(&self, id: u64) -> Option<ExportBatch> {
        if let Ok(slot) = self.batch.lock()
            && let Some(active) = slot.as_ref().filter(|a| a.id == id)
        {
            return Some(active.batch.clone());
        }
        self.last_batch
            .lock()
            .ok()
            .and_then(|last| last.as_ref().filter(|b| b.id == id).cloned())
    }

    /// 最近一批（前端不按 ID 查询时的入口）。
    #[must_use]
    pub fn export_last(&self) -> Option<ExportBatch> {
        if let Ok(slot) = self.batch.lock()
            && let Some(active) = slot.as_ref()
        {
            return Some(active.batch.clone());
        }
        self.last_batch.lock().ok().and_then(|last| last.clone())
    }

    /// 请求停止：不冒充当前项已取消，未派发项由驱动循环标未运行。
    pub fn export_stop(&self, id: u64) -> bool {
        if let Ok(mut slot) = self.batch.lock()
            && let Some(active) = slot.as_mut().filter(|a| a.id == id)
        {
            active.stop.store(true, Ordering::SeqCst);
            active.current_cancel.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }
}

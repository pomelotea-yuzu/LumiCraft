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
    #[allow(
        clippy::too_many_lines,
        reason = "串行驱动按领取/执行/落定/重试四段展开"
    )]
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
                .map(|item| item.identity().to_string())
                .collect()
        };
        let mut claim_ordinal = 0_u32;
        while let Some(key) = queue.pop_front() {
            claim_ordinal += 1;
            // C22 D4/R06：默认关闭的领取前接缝；只调整真实工作者的时序，不持批锁、
            // 不模拟回执、超时自动放行。用于 T12 稳定取得受控退出时点。
            crate::export_gate::ExportClaimGate::wait_if_armed(id, claim_ordinal);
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
                    .find(|item| item.identity() == key)
                else {
                    continue;
                };
                if !matches!(item.state, BatchItemState::Pending) {
                    continue;
                }
                let Some(ticket) = active
                    .tickets
                    .iter()
                    .find(|ticket| ticket.identity() == key && ticket.prepare_failure.is_none())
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
                // D4/R05/R19：领取、初始化本尝试取消位与停止在同一临界区仲裁。
                // 若停止已先赢，绝不领此项、更不在锁外清掉已收到的停止。
                if active.stop.load(Ordering::SeqCst) {
                    item.state = BatchItemState::NotRun;
                    active.batch.stopped = true;
                    continue;
                }
                let attempt = active.attempts.entry(key.clone()).or_insert(0);
                *attempt += 1;
                let attempt = *attempt;
                item.state = BatchItemState::Running;
                // 仅在本尝试尚未被停止时清零上一项遗留的取消位；清零在锁内完成，
                // 之后到达的 stop 只置真、绝不被这里覆盖。
                active.current_cancel.store(false, Ordering::SeqCst);
                (
                    ticket,
                    Arc::clone(&active.current_cancel),
                    attempt,
                    active.queue_id.clone(),
                    active.migration_generation,
                )
            };
            let (mut ticket, cancel, attempt, queue_id, migration_generation) = claim;
            // C23 D3：逐项绝对时钟——领取/尝试已定，记一项 claim；同一 Rust 单调钟，
            // 与发布、终态按 batch/item/attempt/冻结修订配对，供首发布与项间间隔复算。
            self.observe_log().emit(
                "export.claim",
                id,
                ticket.identity(),
                attempt,
                ticket.snapshot.revision,
            );
            // C22 D4/R05：领取后、开工前的定点；此时 stop 必须已被本尝试绑定，
            // 执行前再核一次停止，已领取项也不得越过发布门。
            #[cfg(test)]
            self.probe_wait(ExportProbePoint::TicketClaimedBeforeExecute);
            if cancel.load(Ordering::SeqCst) {
                self.export_mark_attempt(id, &key, attempt, BatchItemState::Cancelled { attempt });
                self.release_ticket_inputs(id, &key);
                continue;
            }
            let result = queue_id
                .as_deref()
                .map_or(Ok(()), |queue_id| {
                    self.persist_export_attempt(queue_id, &mut ticket, migration_generation)
                })
                .and_then(|()| self.execute_ticket(id, &ticket, attempt, &cancel));
            // C23 D3：实际发布/失败时刻（同一 Rust 单调钟），绑定批次/项/尝试/冻结修订；
            // `export_batch.done` 是整批终态，不能替代逐项实际发布。
            let observe_event = if result.is_ok() {
                "export.published"
            } else {
                "export.failed"
            };
            self.observe_log().emit(
                observe_event,
                id,
                ticket.identity(),
                attempt,
                ticket.snapshot.revision,
            );
            let (state, release) = match result {
                Ok(report) => (
                    if report.receipt_pending {
                        BatchItemState::ReceiptPending {
                            file_name: ticket.file_name.clone(),
                            bytes: report.bytes,
                        }
                    } else {
                        BatchItemState::Published {
                            file_name: ticket.file_name.clone(),
                            bytes: report.bytes,
                        }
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
            self.export_mark_attempt(id, &key, attempt, state);
            if release {
                self.release_ticket_inputs(id, &key);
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
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &ticket.snapshot,
            ticket.source.effective_size,
        )
        .ok()?;
        let plan = crate::person::compile_plan_with_deps(
            &ticket.snapshot,
            ticket
                .size
                .resolve(&ticket.snapshot, &ticket.source, ticket.format)
                .ok()?
                .0,
            &ticket.inputs,
            Some(ticket.local_lut.as_slice()),
            ticket.person.as_ref(),
            ticket.skin.as_ref().map(|attachment| &attachment.binding),
            ticket.warp.as_ref().map(|attachment| &attachment.binding),
            ticket.makeup.as_ref().map(|attachment| &attachment.binding),
            ticket.auto.as_ref(),
            ticket.composition.as_ref().map(|a| &a.binding),
            ticket.lens.as_ref().map(|a| &a.ops),
            &ranges,
            ticket.frozen_document.as_ref(),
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

    /// C22 D4：当前有在办（已接纳未终态）批次 ID，供退出任务门判定。
    #[must_use]
    pub fn exit_active_batch_id(&self) -> Option<u64> {
        // 最后一项变终态不等于批位已经归还：票据与资源还可能在收尾。
        lock(&self.batch).ok()?.as_ref().map(|active| active.id)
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

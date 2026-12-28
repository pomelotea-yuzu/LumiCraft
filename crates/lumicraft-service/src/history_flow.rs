// V3-02 · 版本内历史与命名保存点的服务编排。
//
// 只暴露只读投影与少量受归属核对的变更入口；文档、成像与导出语义仍由账本与快照层决定。
// 每一步都从当前会话的账本读回，迟到请求靠激活代次与方案身份挡在门外。

use std::time::{Duration, Instant};

use super::{
    EditorService, RevisionRecord, ServiceError,
    archive::{HistoryStepLookup, SavePointRecord, SourceBinding},
    lock,
};
use lumicraft_core::EditDocument;

/// 历史列表里的一步（只带展示所需字段，不含完整文档）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub step_id: String,
    pub revision: u64,
    pub content_key: String,
    pub current: bool,
    /// V3-03/1.4：从相邻文档推断的可辨认动作名（如「光色 · 整张照片」「构图 · 当前版本」）。
    /// 无法可靠识别时为 `None`，界面回退到步骤与版本，绝不补造。
    pub action_label: Option<String>,
    /// V4-08/4.1：起点按真实来源显示「打开时的原图」或「版本起点」。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_label: Option<String>,
}

/// 历史与保存点的完整只读投影。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryView {
    pub current: Option<HistoryEntry>,
    /// 按从旧到新排列，撤销栈顶在最后。
    pub undo: Vec<HistoryEntry>,
    /// 按可重做顺序排列，重做栈顶在最后。
    pub redo: Vec<HistoryEntry>,
    pub save_points: Vec<SavePointRecord>,
    pub activation_id: u64,
    /// 本次投影绑定的版本与原片摘要（同一次绑定读投影，便于迟到回包核对）。
    pub variant_id: String,
    pub binding_sha256: String,
    /// `empty`（真实为空）｜`ready`｜`pending`（等待保存落定）｜`unavailable`（读取失败）。
    pub save_points_state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_points_reason: Option<String>,
}

/// 一次历史操作固定的会话身份、原片、版本与基线修订。
#[derive(Debug, Clone)]
struct HistoryScope {
    activation: u64,
    binding: SourceBinding,
    variant_id: String,
    revision: u64,
    step_id: String,
}

fn entry(record: &RevisionRecord, prev: Option<&EditDocument>) -> HistoryEntry {
    let origin_label = if prev.is_none() && record.revision == 0 {
        Some(
            if record.document == EditDocument::baseline() {
                "打开时的原图"
            } else {
                "版本起点"
            }
            .to_string(),
        )
    } else {
        None
    };
    HistoryEntry {
        step_id: record.step_id.clone(),
        revision: record.revision,
        content_key: record.content_key.clone(),
        current: false,
        action_label: prev.and_then(|p| describe_change(p, &record.document)),
        origin_label,
    }
}

/// 从相邻两份文档推断这一步做了什么（V3-03/1.4）。
///
/// 只认能可靠判断的类别；类别唯一时给出「动作 · 对象」，多个或无变化时返回 `None`
/// 让界面回退到「步骤 · 版本」，不补造历史名。
fn describe_change(prev: &EditDocument, next: &EditDocument) -> Option<String> {
    let mut labels: Vec<String> = Vec::new();
    if prev.global != next.global {
        labels.push("光色 · 整张照片".to_string());
    }
    if prev.crop != next.crop
        || prev.framing != next.framing
        || prev.frame_extras != next.frame_extras
    {
        labels.push("构图 · 当前版本".to_string());
    }
    if prev.curves != next.curves {
        let mut channels = Vec::new();
        for (channel, name) in [
            (lumicraft_core::CurveChannel::Rgb, "总通道"),
            (lumicraft_core::CurveChannel::Red, "红"),
            (lumicraft_core::CurveChannel::Green, "绿"),
            (lumicraft_core::CurveChannel::Blue, "蓝"),
        ] {
            if prev.curves.get(channel) != next.curves.get(channel) {
                channels.push(name);
            }
        }
        let object = match channels.len() {
            0 => "通道".to_string(),
            1 => channels[0].to_string(),
            _ => "多个通道".to_string(),
        };
        labels.push(format!("曲线 · {object}"));
    }
    if prev.color_mix != next.color_mix {
        labels.push("颜色混合 · 整张照片".to_string());
    }
    if prev.light_color != next.light_color {
        labels.push("曲线与分级 · 整张照片".to_string());
    }
    if prev.local_regions != next.local_regions || prev.manual_masks != next.manual_masks {
        labels.push("局部 · 选区".to_string());
    }
    if prev.repair_spots != next.repair_spots || prev.sampled_repairs != next.sampled_repairs {
        labels.push("修复 · 修补点".to_string());
    }
    if prev.local_lut != next.local_lut || prev.film_style != next.film_style {
        labels.push("风格 · 当前版本".to_string());
    }
    if prev.creative_style != next.creative_style {
        labels.push("创意风格 · 当前版本".to_string());
    }
    if prev.skin != next.skin {
        labels.push("人像 · 当前人物".to_string());
    }
    if prev.portrait != next.portrait {
        labels.push("人像精修 · 当前人物".to_string());
    }
    if prev.warp != next.warp || prev.refine != next.refine {
        labels.push("形变 · 当前人物".to_string());
    }
    if prev.makeup != next.makeup {
        labels.push("妆容 · 当前人物".to_string());
    }
    if prev.composition != next.composition || prev.layer_composition != next.layer_composition {
        labels.push("图层 · 当前合成".to_string());
    }
    if prev.input_profile != next.input_profile {
        labels.push("光色 · 输入配置".to_string());
    }
    if prev.raw_develop != next.raw_develop {
        labels.push("显影 · 当前版本".to_string());
    }
    if prev.hdr != next.hdr {
        labels.push("HDR 高光 · 当前版本".to_string());
    }
    if prev.photo_blur != next.photo_blur {
        labels.push("景深与模糊 · 当前版本".to_string());
    }
    if prev.generative != next.generative {
        labels.push("生成式处理 · 当前图层".to_string());
    }
    match labels.len() {
        0 => None,
        1 => Some(labels.remove(0)),
        _ => Some("多项调整".to_string()),
    }
}

impl EditorService {
    fn effective_variant_locked(
        &self,
        state: &super::ServiceState,
        binding: &SourceBinding,
    ) -> String {
        let variant_id = state
            .variant
            .as_ref()
            .map_or_else(String::new, |v| v.variant_id.clone());
        if variant_id.is_empty() {
            self.queue.current_variant_for(binding).unwrap_or_default()
        } else {
            variant_id
        }
    }

    /// 固定当前会话的激活、原片绑定、版本、基线与当前步骤。
    fn history_scope(&self) -> Result<HistoryScope, ServiceError> {
        // 首存后身份可能尚未回填；variant_info 会从档库补齐权威 ID。
        let _ = self.variant_info();
        let state = lock(&self.state)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let binding = state
            .binding
            .clone()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let variant_id = self.effective_variant_locked(&state, &binding);
        Ok(HistoryScope {
            activation: state.activation_id,
            binding,
            variant_id,
            revision: ledger.revision(),
            step_id: ledger.confirmed_record().step_id.clone(),
        })
    }

    fn history_step_document_in(
        &self,
        scope: &HistoryScope,
        step_id: &str,
    ) -> Result<EditDocument, ServiceError> {
        if scope.variant_id.is_empty() {
            return Err(ServiceError::Stale("history.step"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        match archive
            .reachable_step(&scope.binding, &scope.variant_id, step_id)
            .map_err(ServiceError::from)?
        {
            HistoryStepLookup::Found(step) => Ok(step.document.clone()),
            HistoryStepLookup::Unreachable => Err(ServiceError::Stale("history.step")),
            HistoryStepLookup::Unreadable(reason) => Err(ServiceError::History(reason)),
        }
    }

    /// 解析一个历史步骤的完整文档：绑定当前原片与版本，只接受两栈或保存点可达步骤。
    /// 只读，不改会话历史位置；不可达与记录损坏分别报告，不套用残缺文档。
    pub(crate) fn history_step_document(
        &self,
        step_id: &str,
    ) -> Result<EditDocument, ServiceError> {
        let scope = self.history_scope()?;
        self.history_step_document_in(&scope, step_id)
    }

    /// 预览某一步的画面文档：只读，不移动历史位置、不改导出目标。
    /// 供「临时查看某步的前后画面」使用；调用方需用激活代次隔离迟到结果。
    ///
    /// # Errors
    ///
    /// 无档、步骤不可达或文档无法解释时返回错误。
    pub fn history_preview_step(&self, step_id: &str) -> Result<serde_json::Value, ServiceError> {
        let document = self.history_step_document(step_id)?;
        serde_json::to_value(document).map_err(|_| ServiceError::Fault("history.preview_encode"))
    }

    /// 当前版本的历史与保存点投影。只读、不改会话。
    ///
    /// 对同一次（会话、绑定、版本）快照读取保存点：真实为空、等待保存落定与读取失败
    /// 各自有独立状态，不再把读错吞成空列表。
    ///
    /// # Errors
    ///
    /// 无会话或会话锁失败时返回错误；无档时保存点状态标为不可用。
    #[allow(
        clippy::too_many_lines,
        reason = "投影需在同一会话快照内组装步骤、保存点状态与绑定身份"
    )]
    pub fn history_view(&self) -> Result<HistoryView, ServiceError> {
        // 首存后身份可能尚未回填；variant_info 会从档库补齐权威 ID。
        let _ = self.variant_info();
        let (
            activation,
            variant_id,
            binding_sha256,
            binding,
            revision,
            current,
            undo_entries,
            redo_entries,
        ) = {
            let state = lock(&self.state)?;
            let activation = state.activation_id;
            let binding = state.binding.clone();
            let variant_id = binding.as_ref().map_or_else(String::new, |binding| {
                self.effective_variant_locked(&state, binding)
            });
            let binding_sha256 = binding
                .as_ref()
                .map_or_else(String::new, |binding| binding.sha256.clone());
            let Some(ledger) = state.ledger.as_ref() else {
                return Ok(HistoryView {
                    current: None,
                    undo: Vec::new(),
                    redo: Vec::new(),
                    save_points: Vec::new(),
                    activation_id: activation,
                    variant_id,
                    binding_sha256,
                    save_points_state: "empty".to_string(),
                    save_points_reason: None,
                });
            };
            let export = ledger.history_export();
            let current_record = RevisionRecord {
                revision: ledger.revision(),
                document: ledger.confirmed().clone(),
                content_key: ledger.confirmed_record().content_key.clone(),
                step_id: export.current_step_id.clone(),
                versions: ledger.versions().clone(),
            };
            let mut undo_entries = Vec::with_capacity(export.undo.len());
            let mut prev: Option<&EditDocument> = None;
            for rec in &export.undo {
                undo_entries.push(entry(rec, prev));
                prev = Some(&rec.document);
            }
            let current_entry = entry(&current_record, prev);
            let mut redo_entries = Vec::with_capacity(export.redo.len());
            let mut prev_redo: Option<&EditDocument> = Some(&current_record.document);
            for rec in &export.redo {
                redo_entries.push(entry(rec, prev_redo));
                prev_redo = Some(&rec.document);
            }
            (
                activation,
                variant_id,
                binding_sha256,
                binding,
                ledger.revision(),
                current_entry,
                undo_entries,
                redo_entries,
            )
        };
        let Some(binding) = binding else {
            return Ok(HistoryView {
                current: Some(current),
                undo: undo_entries,
                redo: redo_entries,
                save_points: Vec::new(),
                activation_id: activation,
                variant_id,
                binding_sha256,
                save_points_state: "empty".to_string(),
                save_points_reason: None,
            });
        };
        let failed = revision > 0 && self.queue.failed_for_binding(&binding, revision).is_some();
        let waiting = revision > 0 && (failed || self.queue.dirty_for(&binding, &variant_id));
        let (save_points, save_points_state, save_points_reason) =
            if let Some(archive) = self.archive_handle() {
                match archive.list_save_points_for_variant(&binding, &variant_id) {
                    Ok(points) => {
                        if waiting {
                            (
                                points,
                                "pending".to_string(),
                                Some(
                                    if failed {
                                        "history.save_failed"
                                    } else {
                                        "history.waiting_save"
                                    }
                                    .to_string(),
                                ),
                            )
                        } else if points.is_empty() {
                            (points, "empty".to_string(), None)
                        } else {
                            (points, "ready".to_string(), None)
                        }
                    }
                    Err(error) => (
                        Vec::new(),
                        "unavailable".to_string(),
                        Some(error.stable_code().to_string()),
                    ),
                }
            } else {
                (
                    Vec::new(),
                    "unavailable".to_string(),
                    Some("archive.detached".to_string()),
                )
            };
        Ok(HistoryView {
            current: Some(current),
            undo: undo_entries,
            redo: redo_entries,
            save_points,
            activation_id: activation,
            variant_id,
            binding_sha256,
            save_points_state,
            save_points_reason,
        })
    }

    /// 在当前步骤建立命名保存点：固定原会话、绑定、版本与步骤；若该步仍在保存，
    /// 先等权威确认头落定，再核对同一身份并建立。读取失败或上下文切换拒绝且不改库。
    ///
    /// # Errors
    ///
    /// 无档、保存失败/等待超时、切图切版、步骤不可用、名称非法或重名时返回错误。
    pub fn save_point_create(&self, name: &str) -> Result<SavePointRecord, ServiceError> {
        let initial = self.history_scope()?;
        if initial.revision > 0 {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut target_revision = initial.revision;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero()
                    || !self.queue.wait_for_revision(target_revision, left)
                    || !self
                        .queue
                        .settle(deadline.saturating_duration_since(Instant::now()))
                {
                    return Err(ServiceError::History("waiting_save"));
                }
                let state = lock(&self.state)?;
                if state.activation_id != initial.activation {
                    return Err(ServiceError::Stale("activation"));
                }
                if state.binding.as_ref() != Some(&initial.binding) {
                    return Err(ServiceError::Stale("binding"));
                }
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                let latest = ledger.revision();
                if latest == target_revision {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(ServiceError::History("waiting_save"));
                }
                target_revision = latest;
            }
        }
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            super::backup::BackupError::Unsettled("maintenance"),
        ))?;
        let result = {
            let state = lock(&self.state)?;
            if state.activation_id != initial.activation {
                return Err(ServiceError::Stale("activation"));
            }
            if state.binding.as_ref() != Some(&initial.binding) {
                return Err(ServiceError::Stale("binding"));
            }
            let effective = self.effective_variant_locked(&state, &initial.binding);
            if !initial.variant_id.is_empty() && effective != initial.variant_id {
                return Err(ServiceError::Stale("variant"));
            }
            if effective.is_empty() && initial.revision > 0 {
                return Err(ServiceError::History("save_failed"));
            }
            if initial.revision > 0
                && self
                    .queue
                    .failed_for_binding(&initial.binding, initial.revision)
                    .is_some()
            {
                return Err(ServiceError::History("save_failed"));
            }
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            archive.create_save_point(&initial.binding, &effective, name, &initial.step_id)
        };
        match &result {
            Ok(_) => permit.settle(true),
            Err(_) => drop(permit),
        }
        result.map_err(|error| match error {
            crate::archive::ArchiveError::Rejected => ServiceError::History("step_unavailable"),
            other => ServiceError::from(other),
        })
    }

    /// 删除命名保存点：绑定当前会话原片与版本，快照/切换竞争时拒绝而不删错版本。
    ///
    /// # Errors
    ///
    /// 无档、切图切版或归属不符时返回错误；目标不存在按成功处理。
    pub fn save_point_delete(&self, point_id: &str) -> Result<(), ServiceError> {
        let scope = self.history_scope()?;
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            super::backup::BackupError::Unsettled("maintenance"),
        ))?;
        let result = (|| -> Result<(), ServiceError> {
            let state = lock(&self.state)?;
            if state.activation_id != scope.activation {
                return Err(ServiceError::Stale("activation"));
            }
            if state.binding.as_ref() != Some(&scope.binding) {
                return Err(ServiceError::Stale("binding"));
            }
            let effective = self.effective_variant_locked(&state, &scope.binding);
            if !scope.variant_id.is_empty() && effective != scope.variant_id {
                return Err(ServiceError::Stale("variant"));
            }
            if effective.is_empty() {
                return Ok(());
            }
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            archive
                .delete_save_point(&scope.binding, &effective, point_id)
                .map_err(ServiceError::from)
        })();
        match &result {
            Ok(()) => permit.settle(true),
            Err(_) => drop(permit),
        }
        result
    }

    /// 回收当前版本里不再被引用的历史步骤（孤立的重做分支等）。
    /// 当前步、两栈和命名保存点引用的步骤都会保留。
    ///
    /// # Errors
    ///
    /// 无档、切图切版、归属不符或存档事务失败时返回错误。
    pub fn history_gc(&self) -> Result<usize, ServiceError> {
        let scope = self.history_scope()?;
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            super::backup::BackupError::Unsettled("maintenance"),
        ))?;
        let result = (|| -> Result<usize, ServiceError> {
            let state = lock(&self.state)?;
            if state.activation_id != scope.activation {
                return Err(ServiceError::Stale("activation"));
            }
            if state.binding.as_ref() != Some(&scope.binding) {
                return Err(ServiceError::Stale("binding"));
            }
            let effective = self.effective_variant_locked(&state, &scope.binding);
            if !scope.variant_id.is_empty() && effective != scope.variant_id {
                return Err(ServiceError::Stale("variant"));
            }
            if effective.is_empty() {
                return Ok(0);
            }
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            archive
                .gc_history(&scope.binding, &effective)
                .map_err(ServiceError::from)
        })();
        match &result {
            Ok(_) => permit.settle(true),
            Err(_) => drop(permit),
        }
        result
    }

    /// 回到指定历史步骤或保存点目标。先固定原会话、照片、版本与基线，读盘后在
    /// 写入位置复核；跨图、跨版或基线变化一律留下原状态。
    ///
    /// # Errors
    ///
    /// 无档、目标步骤不可达/损坏、冻结中、有在途手势或读取后基线变化时返回错误。
    pub fn history_goto_step(&self, step_id: &str) -> Result<RevisionRecord, ServiceError> {
        self.invalidate_trial();
        let mut scope = self.history_scope()?;
        if scope.revision > 0 {
            let deadline = Instant::now() + Duration::from_secs(5);
            if !self.queue.wait_for_revision(
                scope.revision,
                deadline.saturating_duration_since(Instant::now()),
            ) {
                return Err(ServiceError::History("waiting_save"));
            }
        }
        {
            let state = lock(&self.state)?;
            if state.activation_id != scope.activation {
                return Err(ServiceError::Stale("activation"));
            }
            if state.binding.as_ref() != Some(&scope.binding) {
                return Err(ServiceError::Stale("binding"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.revision() != scope.revision {
                return Err(ServiceError::Stale("revision"));
            }
            let effective = self.effective_variant_locked(&state, &scope.binding);
            if !scope.variant_id.is_empty() && effective != scope.variant_id {
                return Err(ServiceError::Stale("variant"));
            }
            if scope.variant_id.is_empty() && !effective.is_empty() {
                scope.variant_id = effective;
            }
            if self
                .queue
                .failed_for_binding(&scope.binding, scope.revision)
                .is_some()
            {
                return Err(ServiceError::History("save_failed"));
            }
        }
        if let Some(hook) = self
            .history_read_hook
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
        {
            (hook.0)();
        }
        // 锁外按固定身份读取目标步骤，避免持有会话锁做 IO。
        let target = self.history_step_document_in(&scope, step_id)?;
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            super::backup::BackupError::Unsettled("maintenance"),
        ))?;
        let result = (|| -> Result<RevisionRecord, ServiceError> {
            let record = {
                let mut state = lock(&self.state)?;
                if state.activation_id != scope.activation {
                    return Err(ServiceError::Stale("activation"));
                }
                if state.binding.as_ref() != Some(&scope.binding) {
                    return Err(ServiceError::Stale("binding"));
                }
                let effective = self.effective_variant_locked(&state, &scope.binding);
                if effective != scope.variant_id {
                    return Err(ServiceError::Stale("variant"));
                }
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                if ledger.revision() != scope.revision {
                    return Err(ServiceError::Stale("revision"));
                }
                let (record, revision, draft) = {
                    let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
                    let record = ledger.goto_step(target, step_id)?;
                    let revision = ledger.revision();
                    let draft = ledger.confirmed().global.clone();
                    (record, revision, draft)
                };
                state.revision = revision;
                state.draft = draft;
                self.analysis_invalidate_locked(&mut state);
                record
            };
            self.sync_preview_generations();
            match self.publish_committed_with_ticket() {
                Ok(_) => Ok(record),
                Err(error) => Err(error),
            }
        })();
        match &result {
            Ok(_) => permit.settle(true),
            Err(_) => drop(permit),
        }
        result
    }
}

#[cfg(test)]
mod v303_tests {
    use super::*;
    use lumicraft_core::{CropRect, Framing};

    #[test]
    fn v303_describe_change_names_single_category_only() {
        let base = EditDocument::baseline();

        // 单一类别变化：给出可辨认名
        let mut crop = base.clone();
        crop.crop = Some(CropRect {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        });
        assert_eq!(
            describe_change(&base, &crop).as_deref(),
            Some("构图 · 当前版本")
        );

        let mut framing = base.clone();
        framing.framing = Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        };
        assert_eq!(
            describe_change(&base, &framing).as_deref(),
            Some("构图 · 当前版本")
        );

        // 无变化：不补造名称
        assert_eq!(describe_change(&base, &base), None);

        // 裁剪与旋转同属构图动作：仍然只报一个对象
        let mut both = crop.clone();
        both.framing = Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        };
        assert_eq!(
            describe_change(&base, &both).as_deref(),
            Some("构图 · 当前版本")
        );
        // 跨类别同时变化：明确标为多项调整而非臆测主次
        both.input_profile = Some(lumicraft_core::InputProfile::Srgb);
        assert_eq!(describe_change(&base, &both).as_deref(), Some("多项调整"));
    }
}

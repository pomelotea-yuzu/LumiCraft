// V3-02 · 版本内历史与命名保存点的服务编排。
//
// 只暴露只读投影与少量受归属核对的变更入口；文档、成像与导出语义仍由账本与快照层决定。
// 每一步都从当前会话的账本读回，迟到请求靠激活代次与方案身份挡在门外。

use super::{EditorService, RevisionRecord, ServiceError, archive::SavePointRecord, lock};
use lumicraft_core::EditDocument;

/// 历史列表里的一步（只带展示所需字段，不含完整文档）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub step_id: String,
    pub revision: u64,
    pub content_key: String,
    pub current: bool,
    /// V3-03/1.4：从相邻文档推断的可辨认动作名（如「曝光 · 全局」「裁剪」）。
    /// 无法可靠识别时为 `None`，界面回退到步骤与版本，绝不补造。
    pub action_label: Option<String>,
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
}

fn entry(record: &RevisionRecord, prev: Option<&EditDocument>) -> HistoryEntry {
    HistoryEntry {
        step_id: record.step_id.clone(),
        revision: record.revision,
        content_key: record.content_key.clone(),
        current: false,
        action_label: prev.and_then(|p| describe_change(p, &record.document)),
    }
}

/// 从相邻两份文档推断这一步做了什么（V3-03/1.4）。
///
/// 只认能可靠判断的类别；类别唯一时给出「动作 · 对象」，多个或无变化时返回 `None`
/// 让界面回退到「步骤 · 版本」，不补造历史名。
fn describe_change(prev: &EditDocument, next: &EditDocument) -> Option<String> {
    let mut labels: Vec<&str> = Vec::new();
    if prev.global != next.global {
        labels.push("全局调整");
    }
    if prev.crop != next.crop {
        labels.push("裁剪");
    }
    if prev.framing != next.framing {
        labels.push("构图旋转");
    }
    if prev.curves != next.curves {
        labels.push("曲线");
    }
    if prev.color_mix != next.color_mix {
        labels.push("颜色混合");
    }
    if prev.local_regions.len() != next.local_regions.len()
        || prev.local_regions != next.local_regions
    {
        labels.push("局部选区");
    }
    if prev.repair_spots != next.repair_spots {
        labels.push("修补点");
    }
    if prev.local_lut != next.local_lut {
        labels.push("本地 LUT");
    }
    if prev.skin != next.skin {
        labels.push("人像精修");
    }
    if prev.warp != next.warp {
        labels.push("形变");
    }
    if prev.makeup != next.makeup {
        labels.push("美妆");
    }
    if prev.composition != next.composition {
        labels.push("合成层");
    }
    if prev.input_profile != next.input_profile {
        labels.push("输入配置");
    }
    match labels.len() {
        1 => Some(labels[0].to_string()),
        _ => None, // 无变化或多类同时变化：界面回退到步骤与版本，不臆测主次
    }
}

impl EditorService {
    /// 解析一个历史步骤的完整文档：先查当前步与两栈，再查仍被保存点引用的步骤。
    /// 只读，不改会话历史位置；解析失败时返回 `Stale` 而不是套用残缺文档。
    pub(crate) fn history_step_document(
        &self,
        step_id: &str,
    ) -> Result<EditDocument, ServiceError> {
        let variant_id = self
            .variant_info()
            .map(|v| v.variant_id)
            .unwrap_or_default();
        let (archive, binding) = {
            let state = lock(&self.state)?;
            (
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
            )
        };
        let snapshot = archive
            .load_history(&binding, &variant_id)
            .map_err(ServiceError::from)?;
        if let Some(snap) = snapshot
            && let Some(step) = snap
                .undo
                .iter()
                .chain(snap.redo.iter())
                .chain(std::iter::once(&snap.current))
                .find(|step| step.step_id == step_id)
        {
            return Ok(step.document.clone());
        }
        let is_save_point = archive
            .list_save_points(&variant_id)
            .map_err(ServiceError::from)?
            .iter()
            .any(|point| point.step_id == step_id);
        if !is_save_point {
            return Err(ServiceError::Stale("history.step"));
        }
        archive
            .load_step(&binding, &variant_id, step_id)
            .map_err(ServiceError::from)?
            .ok_or(ServiceError::Stale("history.step"))
            .map(|step| step.document)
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
    /// # Errors
    ///
    /// 无会话或存档锁失败时返回错误；无档返回空投影。
    pub fn history_view(&self) -> Result<HistoryView, ServiceError> {
        // 首存后身份可能尚未回填；variant_info 会从档库补齐权威 ID。
        let variant_id = self
            .variant_info()
            .map(|v| v.variant_id)
            .unwrap_or_default();
        let state = lock(&self.state)?;
        let save_points = self
            .archive_handle()
            .map(|archive| archive.list_save_points(&variant_id).unwrap_or_default())
            .unwrap_or_default();
        let Some(ledger) = state.ledger.as_ref() else {
            return Ok(HistoryView {
                current: None,
                undo: Vec::new(),
                redo: Vec::new(),
                save_points,
                activation_id: state.activation_id,
            });
        };
        let export = ledger.history_export();
        let current = RevisionRecord {
            revision: ledger.revision(),
            document: ledger.confirmed().clone(),
            content_key: ledger.confirmed_record().content_key.clone(),
            step_id: export.current_step_id.clone(),
            versions: ledger.versions().clone(),
        };
        // 动作名由相邻文档推断：undo 从旧到新，current 接其后，redo 最后（V3-03/1.4）。
        let mut undo_entries = Vec::with_capacity(export.undo.len());
        let mut prev: Option<&EditDocument> = None;
        for rec in &export.undo {
            undo_entries.push(entry(rec, prev));
            prev = Some(&rec.document);
        }
        let current_entry = entry(&current, prev);
        let mut redo_entries = Vec::with_capacity(export.redo.len());
        let mut prev_redo: Option<&EditDocument> = Some(&current.document);
        for rec in &export.redo {
            redo_entries.push(entry(rec, prev_redo));
            prev_redo = Some(&rec.document);
        }
        Ok(HistoryView {
            current: Some(current_entry),
            undo: undo_entries,
            redo: redo_entries,
            save_points,
            activation_id: state.activation_id,
        })
    }

    /// 在当前步骤建立命名保存点。归属由存档在同一绑定内核对。
    ///
    /// # Errors
    ///
    /// 无档、历史步骤不可读、名称非法或重名时返回错误。
    pub fn save_point_create(&self, name: &str) -> Result<SavePointRecord, ServiceError> {
        let variant_id = self
            .variant_info()
            .map(|v| v.variant_id)
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let (archive, binding, step_id) = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                ledger.confirmed_record().step_id.clone(),
            )
        };
        archive
            .create_save_point(&binding, &variant_id, name, &step_id)
            .map_err(Into::into)
    }

    /// 删除命名保存点。
    ///
    /// # Errors
    ///
    /// 无档或归属不符时返回错误；目标不存在按成功处理。
    pub fn save_point_delete(&self, point_id: &str) -> Result<(), ServiceError> {
        let variant_id = self
            .variant_info()
            .map(|v| v.variant_id)
            .unwrap_or_default();
        let (archive, binding) = {
            let state = lock(&self.state)?;
            (
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
            )
        };
        archive
            .delete_save_point(&binding, &variant_id, point_id)
            .map_err(Into::into)
    }

    /// 回收当前版本里不再被引用的历史步骤（孤立的重做分支等）。
    /// 当前步、两栈和命名保存点引用的步骤都会保留。
    ///
    /// # Errors
    ///
    /// 无档、归属不符或存档事务失败时返回错误。
    pub fn history_gc(&self) -> Result<usize, ServiceError> {
        let variant_id = self
            .variant_info()
            .map(|v| v.variant_id)
            .unwrap_or_default();
        let (archive, binding) = {
            let state = lock(&self.state)?;
            (
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
            )
        };
        archive
            .gc_history(&binding, &variant_id)
            .map_err(Into::into)
    }

    /// 回到指定历史步骤或保存点目标。目标文档必须先从存档读回并确认可达，
    /// 再作为一次新的调整发布：撤销一次回到恢复前，并排入保存。
    ///
    /// # Errors
    ///
    /// 无档、目标步骤不可达、冻结中或有在途手势时返回错误。
    pub fn history_goto_step(&self, step_id: &str) -> Result<RevisionRecord, ServiceError> {
        self.invalidate_trial();
        // 在锁外先从档库读目标，避免与会话锁重入；只接受两栈或保存点可达的步骤。
        let target = self.history_step_document(step_id)?;
        let record = {
            let mut state = lock(&self.state)?;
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
        self.publish_committed()?;
        Ok(record)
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
        assert_eq!(describe_change(&base, &crop).as_deref(), Some("裁剪"));

        let mut framing = base.clone();
        framing.framing = Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        };
        assert_eq!(
            describe_change(&base, &framing).as_deref(),
            Some("构图旋转")
        );

        // 无变化：不补造名称
        assert_eq!(describe_change(&base, &base), None);

        // 多类同时变化：不臆测主次，回退到步骤与版本
        let mut both = crop.clone();
        both.framing = Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        };
        assert_eq!(describe_change(&base, &both), None);
    }
}

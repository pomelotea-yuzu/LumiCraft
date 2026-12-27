//! V3-20 · 创意风格的会话编辑入口。
//!
//! 整段走与 C20 胶片相同的草稿／确认／撤销链：强度手势松手才推进修订，
//! 开关、换序、复位、采用匹配各是一次独立确认。草稿不进快照、不进出片；
//! 迟到回执按令牌隔离。这里只改文档设置，不烘焙像素、不读写任何资源。

use lumicraft_core::CreativeStyleSegment;
use serde::Serialize;

use crate::{CommitOutcome, EditorService, GestureToken, ServiceError};

/// V4-14/5：当前源已确认的固定范围对象，供调色/褪色/匹配选择作用范围与保护对象。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreativeRangeOption {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub usable: bool,
    pub reason: Option<&'static str>,
}

impl EditorService {
    /// 列出当前源的范围对象，逐条按固定附件核验；坏对象标明原因，不静默扩大到全图。
    ///
    /// # Errors
    ///
    /// 档库不可用或查询失败。
    pub fn creative_range_options(&self) -> Result<Vec<CreativeRangeOption>, ServiceError> {
        let Some(snapshot) = self.committed() else {
            return Ok(Vec::new());
        };
        let Some(archive) = self.archive_handle() else {
            return Err(ServiceError::Fault("archive.detached"));
        };
        let source_size = self.open_info().map_or((0, 0), |i| i.effective_size);
        let ids = archive
            .list_range_object_ids(snapshot.source.as_hex())
            .map_err(|_| ServiceError::Fault("range_object.list"))?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let short = if id.len() > 16 {
                &id[id.len() - 12..]
            } else {
                id.as_str()
            };
            let (kind, usable, reason) = match archive.load_range_object(&id) {
                Ok(Some(stored)) => {
                    let kind = stored.reference.kind.as_str();
                    let size_ok =
                        source_size == (0, 0) || stored.reference.source_size == source_size;
                    if size_ok {
                        match stored.binding() {
                            Ok(_) => (kind, true, None),
                            Err(_) => (kind, false, Some("range.mask_mismatch")),
                        }
                    } else {
                        (kind, false, Some("range.mask_binding"))
                    }
                }
                Ok(None) => ("", false, Some("range.mask_missing")),
                Err(_) => ("", false, Some("range.mask_corrupt")),
            };
            let label = if kind.is_empty() {
                format!("范围 {short}（不可用）")
            } else {
                format!("{kind} · {short}")
            };
            out.push(CreativeRangeOption {
                id,
                label,
                kind: kind.to_string(),
                usable,
                reason,
            });
        }
        Ok(out)
    }
}

impl EditorService {
    /// 读取当前确认方案已提交的创意风格段；无段返回 `None`。
    #[must_use]
    pub fn creative_style(&self) -> Option<CreativeStyleSegment> {
        self.document()
            .and_then(|document| document.creative_style.clone())
    }

    /// 开一次创意风格强度手势；拖动中只更新草稿，松手才推进一个修订。
    ///
    /// # Errors
    /// 无会话或冻结。
    pub fn begin_creative_style_gesture(&self) -> Result<GestureToken, ServiceError> {
        self.begin_gesture()
    }

    /// 把一次拖动中的完整创意风格段写进草稿，不改变确认修订。
    ///
    /// # Errors
    /// 令牌失效、段版本未知、顺序非法或参数越界。
    pub fn draft_creative_style(
        &self,
        token: GestureToken,
        segment: Option<CreativeStyleSegment>,
    ) -> Result<(), ServiceError> {
        self.draft_apply(
            token,
            &[crate::EditPatch::CreativeStyle(segment.map(Box::new))],
        )?;
        Ok(())
    }

    /// 松手提交本次创意风格手势；同值不改变修订。
    ///
    /// # Errors
    /// 令牌失效或保存失败。
    pub fn commit_creative_style_gesture(
        &self,
        token: GestureToken,
    ) -> Result<CommitOutcome, ServiceError> {
        self.draft_commit(token)
    }

    /// 取消未提交的手势：迟到回执与切方案都不写修订。
    ///
    /// # Errors
    /// 令牌不属于当前会话或账本已冻结。
    pub fn cancel_creative_style_gesture(&self, token: GestureToken) -> Result<(), ServiceError> {
        self.draft_cancel(token)?;
        Ok(())
    }

    /// 一次性确认整段创意风格设置（开关、换序、复位、采用各走这里一次）。
    ///
    /// 严格校验在归一之前：坏段即使全关也拒绝，不产生修订。
    ///
    /// # Errors
    /// 冻结、令牌失效或段非法。
    pub fn set_creative_style(
        &self,
        segment: Option<CreativeStyleSegment>,
    ) -> Result<CommitOutcome, ServiceError> {
        if let Some(segment) = segment.as_ref() {
            segment
                .validate()
                .map_err(|_| ServiceError::Fault("creativeStyle.segment"))?;
        }
        let token = self.begin_gesture()?;
        self.draft_apply(
            token,
            &[crate::EditPatch::CreativeStyle(segment.map(Box::new))],
        )?;
        self.draft_commit(token)
    }
}

//! V3-20 · 创意风格的会话编辑入口。
//!
//! 整段走与 C20 胶片相同的草稿／确认／撤销链：强度手势松手才推进修订，
//! 开关、换序、复位、采用匹配各是一次独立确认。草稿不进快照、不进出片；
//! 迟到回执按令牌隔离。这里只改文档设置，不烘焙像素、不读写任何资源。

use lumicraft_core::CreativeStyleSegment;

use crate::{CommitOutcome, EditorService, GestureToken, ServiceError};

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

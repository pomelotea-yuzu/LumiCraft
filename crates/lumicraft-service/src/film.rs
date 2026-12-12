//! C20 · 胶片效果的会话编辑入口。
//!
//! 三项设置走与 C17 美妆相同的草稿／确认／撤销链：强度手势松手才推进修订，
//! 开关与单项复位各是一次独立确认。草稿不进快照、不进出片；迟到回执按令牌隔离。
//! 这里只改文档设置，不烘焙像素、不读写任何资源。

use lumicraft_core::{FilmComponent, FilmPatchParts, FilmStyle};

use crate::{CommitOutcome, EditorService, GestureToken, ServiceError};

impl EditorService {
    /// 读取当前确认方案已提交的胶片段；无段返回初值（三项关 + 建议强度）。
    #[must_use]
    pub fn film_style(&self) -> Option<FilmStyle> {
        self.document().and_then(|document| document.film_style)
    }

    /// 开一次胶片强度手势；拖动中只更新草稿，松手才推进一个修订。
    ///
    /// # Errors
    /// 无会话或冻结。
    pub fn begin_film_gesture(&self) -> Result<GestureToken, ServiceError> {
        self.begin_gesture()
    }

    /// 把一次拖动中的完整胶片段写进草稿，不改变确认修订。
    ///
    /// # Errors
    /// 令牌失效、段版本未知或强度越界。
    pub fn draft_film(&self, token: GestureToken, style: FilmStyle) -> Result<(), ServiceError> {
        self.draft_apply(token, &[crate::EditPatch::Film(all_parts(style))])?;
        Ok(())
    }

    /// 松手提交本次胶片手势；同值不改变修订。
    ///
    /// # Errors
    /// 令牌失效或保存失败。
    pub fn commit_film_gesture(&self, token: GestureToken) -> Result<CommitOutcome, ServiceError> {
        self.draft_commit(token)
    }

    /// 取消未提交的手势：迟到回执与切方案都不写修订。
    ///
    /// # Errors
    /// 令牌不属于当前会话或账本已冻结。
    pub fn cancel_film_gesture(&self, token: GestureToken) -> Result<(), ServiceError> {
        self.draft_cancel(token)?;
        Ok(())
    }

    /// 一次性确认整段胶片设置（开关、复位各走这里一次）。
    ///
    /// 严格校验在归一之前：坏段即使全关也拒绝，不产生修订。
    ///
    /// # Errors
    /// 冻结、令牌失效或段非法。
    pub fn set_film_style(&self, style: Option<FilmStyle>) -> Result<CommitOutcome, ServiceError> {
        if let Some(style) = style.as_ref() {
            style
                .validate()
                .map_err(|_| ServiceError::Fault("film.segment"))?;
        }
        let token = self.begin_gesture()?;
        let parts = match style {
            Some(style) => all_parts(style),
            None => FilmPatchParts {
                texture: Some(FilmComponent {
                    enabled: false,
                    strength_percent: lumicraft_core::DEFAULT_TEXTURE_PERCENT,
                }),
                grain: Some(FilmComponent {
                    enabled: false,
                    strength_percent: lumicraft_core::DEFAULT_GRAIN_PERCENT,
                }),
                glow: Some(FilmComponent {
                    enabled: false,
                    strength_percent: lumicraft_core::DEFAULT_GLOW_PERCENT,
                }),
            },
        };
        self.draft_apply(token, &[crate::EditPatch::Film(parts)])?;
        self.draft_commit(token)
    }
}

fn all_parts(style: FilmStyle) -> FilmPatchParts {
    FilmPatchParts {
        texture: Some(style.texture),
        grain: Some(style.grain),
        glow: Some(style.glow),
    }
}

/// 按选择键改一个分量的开关与强度，常用于开关 / 复位单次的交互构造。
#[must_use]
pub const fn component(enabled: bool, strength_percent: u8) -> FilmComponent {
    FilmComponent {
        enabled,
        strength_percent,
    }
}

//! C28 D2 · 只读源票三分支与绑定身份（纯逻辑部分）。
//!
//! 分析读的是**未编辑原片**，不接纳会话、不查档、不写项目。源票按成员来源分三类：
//! 项目成员必须有可信项目预期绑定，否则标「未核验」、不建立 C28 基准；临时已验成员
//! 严格核对既有绑定位与摘要；只有临时未验成员可用本轮实读建立临时基准。目录项目
//! 成员有相对绑定时额外核规范根，保留 C27 的逐张定位例外。C28 不写任何绑定。
//!
//! 真正的字节读取走 [`crate::verify::verify_source`] 的同一单句柄、限长、取消接缝；
//! 这里只负责在读取**之前**决定该成员属于哪一类、能采纳什么结果。

#![allow(clippy::cast_possible_truncation, reason = "源票逻辑的文档与换算")]
#![allow(clippy::cast_sign_loss, reason = "源票逻辑的文档与换算")]
#![allow(clippy::cast_precision_loss, reason = "源票逻辑的文档与换算")]
#![allow(clippy::cast_possible_wrap, reason = "源票逻辑的文档与换算")]
#![allow(clippy::cast_lossless, reason = "源票逻辑的文档与换算")]
#![allow(clippy::doc_markdown, reason = "源票逻辑的文档与换算")]
use serde::{Deserialize, Serialize};

use crate::archive::SourceBinding;
use crate::workspace::WorkspaceEntry;

/// 一个成员在 C28 里的源票类别（读取前冻结）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTicket {
    /// 项目成员且有可信预期绑定：必须严格核对，不符即失效，不降级首读。
    ProjectExpected,
    /// 项目成员但没有可信预期绑定：未核验，不建立 C28 基准。
    ProjectUnverified,
    /// 临时组里已有正式验源绑定：严格核对既有定位与摘要。
    TemporaryVerified,
    /// 临时组里尚无绑定：允许以本轮实读建立临时基准。
    TemporaryUnverified,
}

impl SourceTicket {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProjectExpected => "project_expected",
            Self::ProjectUnverified => "project_unverified",
            Self::TemporaryVerified => "temporary_verified",
            Self::TemporaryUnverified => "temporary_unverified",
        }
    }

    /// 是否允许把本轮实读的摘要采纳为 C28 基准。只有临时未验成员允许。
    #[must_use]
    pub const fn may_establish_baseline(self) -> bool {
        matches!(self, Self::TemporaryUnverified)
    }

    /// 是否必须已有预期绑定才能通过（项目成员、临时已验）。
    #[must_use]
    pub const fn requires_expected(self) -> bool {
        matches!(self, Self::ProjectExpected | Self::TemporaryVerified)
    }
}

/// 从工作区成员冻结一张源票。
///
/// 判定只看成员身份字段，不读字节、不改绑定（`member_id` 非空 ⇒ 项目成员）。
#[must_use]
pub fn classify_ticket(entry: &WorkspaceEntry) -> SourceTicket {
    let project_member = entry.member_id.is_some();
    let has_expected = entry
        .expected_binding
        .as_ref()
        .or(entry.verified_binding.as_ref())
        .is_some();
    match (project_member, has_expected) {
        (true, true) => SourceTicket::ProjectExpected,
        (true, false) => SourceTicket::ProjectUnverified,
        (false, true) => SourceTicket::TemporaryVerified,
        (false, false) => SourceTicket::TemporaryUnverified,
    }
}

/// 核验结论如何落到 C28 基准。结合源票与底层 `Verification` 的分类。
#[derive(Debug, Clone, PartialEq)]
pub enum SourceVerification {
    /// 建立了可发布的基准：带本轮实际消费的绑定（不写回成员）。
    Established(SourceBinding),
    /// 该项未核验：即使尚无失败标记，也不建立 C28 基准。
    Unverified,
    /// 源不符／缺失／不可核验：成员失效，撤它及所有以它为对端的建议。
    Invalidated(&'static str),
    /// 瞬时忙／取消／旧组错：不当作错件，交调用方按可重试处理。
    Retryable(&'static str),
}

/// 把底层核验分类收敛到源票允许的结论。
///
/// `verified` 传 `Some(binding)` 表示本轮读取已核对到该绑定；`expected` 是该成员
/// 冻结时的预期（临时未验成员为 `None`）。
#[must_use]
pub fn resolve_verification(
    ticket: SourceTicket,
    verified: Option<SourceBinding>,
    expected: Option<&SourceBinding>,
    reason: &'static str,
    retryable: bool,
) -> SourceVerification {
    if retryable {
        return SourceVerification::Retryable(reason);
    }
    match verified {
        None => match ticket {
            // 项目未核验占位：不建立基准，也不当成错件；只是"未核验"。
            SourceTicket::ProjectUnverified => SourceVerification::Unverified,
            // 本该有绑定却核验失败（缺失/不符）：成员失效。
            SourceTicket::ProjectExpected | SourceTicket::TemporaryVerified => {
                SourceVerification::Invalidated(reason)
            }
            // 临时未验成员读失败：这次不建立基准，按失败处理但不污染他人。
            SourceTicket::TemporaryUnverified => SourceVerification::Invalidated(reason),
        },
        Some(binding) => {
            if ticket.may_establish_baseline() {
                return SourceVerification::Established(binding);
            }
            // 有预期的成员：必须严格核对规范定位与完整摘要，二者任一不符即失效。
            match expected {
                Some(exp)
                    if exp.canonical_path == binding.canonical_path
                        && exp.sha256 == binding.sha256 =>
                {
                    SourceVerification::Established(binding)
                }
                Some(_) => SourceVerification::Invalidated("source.mismatch"),
                None => SourceVerification::Invalidated("source.no_expected_binding"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn entry(project: bool, expected: bool, verified: bool) -> WorkspaceEntry {
        let binding = SourceBinding::new(PathBuf::from("/photos/a.jpg"), "ab".repeat(32));
        WorkspaceEntry {
            photo_id: "p1".to_string(),
            path: PathBuf::from("/photos/a.jpg"),
            name: "a.jpg".to_string(),
            failure: None,
            verified_binding: verified.then(|| binding.clone()),
            expected_binding: expected.then_some(binding),
            member_id: project.then(|| "m1".to_string()),
            rel_path: None,
        }
    }

    #[test]
    fn ticket_classification_covers_three_branches() {
        assert_eq!(
            classify_ticket(&entry(true, true, false)),
            SourceTicket::ProjectExpected
        );
        assert_eq!(
            classify_ticket(&entry(true, false, false)),
            SourceTicket::ProjectUnverified
        );
        assert_eq!(
            classify_ticket(&entry(false, false, true)),
            SourceTicket::TemporaryVerified
        );
        assert_eq!(
            classify_ticket(&entry(false, false, false)),
            SourceTicket::TemporaryUnverified
        );
    }

    #[test]
    fn project_unverified_never_establishes_baseline() {
        let r = resolve_verification(
            SourceTicket::ProjectUnverified,
            Some(SourceBinding::new(
                PathBuf::from("/photos/a.jpg"),
                "cd".repeat(32),
            )),
            None,
            "ok",
            false,
        );
        // 即使本次实读成功，项目未核验占位也不能建立 C28 基准。
        assert_eq!(
            r,
            SourceVerification::Invalidated("source.no_expected_binding")
        );
        let r2 = resolve_verification(
            SourceTicket::ProjectUnverified,
            None,
            None,
            "source.unverified",
            false,
        );
        assert_eq!(r2, SourceVerification::Unverified);
    }

    #[test]
    fn expected_member_requires_exact_path_and_digest() {
        let exp = SourceBinding::new(PathBuf::from("/photos/a.jpg"), "ab".repeat(32));
        let ok = SourceBinding::new(PathBuf::from("/photos/a.jpg"), "ab".repeat(32));
        assert_eq!(
            resolve_verification(
                SourceTicket::ProjectExpected,
                Some(ok),
                Some(&exp),
                "ok",
                false
            ),
            SourceVerification::Established(exp.clone())
        );
        let changed = SourceBinding::new(PathBuf::from("/photos/a.jpg"), "ef".repeat(32));
        assert_eq!(
            resolve_verification(
                SourceTicket::ProjectExpected,
                Some(changed),
                Some(&exp),
                "ok",
                false
            ),
            SourceVerification::Invalidated("source.mismatch")
        );
        let moved = SourceBinding::new(PathBuf::from("/photos/b.jpg"), "ab".repeat(32));
        assert_eq!(
            resolve_verification(
                SourceTicket::TemporaryVerified,
                Some(moved),
                Some(&exp),
                "ok",
                false
            ),
            SourceVerification::Invalidated("source.mismatch")
        );
    }

    #[test]
    fn temporary_unverified_may_establish_and_retry_is_not_invalidation() {
        let b = SourceBinding::new(PathBuf::from("/photos/a.jpg"), "ab".repeat(32));
        assert_eq!(
            resolve_verification(
                SourceTicket::TemporaryUnverified,
                Some(b.clone()),
                None,
                "ok",
                false
            ),
            SourceVerification::Established(b)
        );
        assert_eq!(
            resolve_verification(
                SourceTicket::ProjectExpected,
                None,
                None,
                "verify.intent",
                true
            ),
            SourceVerification::Retryable("verify.intent")
        );
    }
}

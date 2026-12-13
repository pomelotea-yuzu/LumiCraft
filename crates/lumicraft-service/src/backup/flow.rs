//! C29 · 备份／恢复的请求、回执与一次性票的纯数据结构。
//!
//! 票只在服务侧存在：绑定已校验的私有暂存、摘要与本次界面操作。确认只消费票指向的
//! 暂存，不重读用户选择路径；取消／换选／过期使旧票失效。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::BackupError;
use super::inspect::Inspection;

/// 备份成功的回执。只含时间戳、路径与摘要，不含文档或路径清单。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub created_at: i64,
    pub path: String,
    pub digest: String,
    pub db_version: u32,
}

/// 候选预检通过后的展示摘要。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateSummary {
    pub ticket: String,
    pub created_at: i64,
    pub project_count: u64,
    pub variant_count: u64,
    pub source_count: u64,
    pub digest: String,
    /// 固定影响说明；界面必须逐字展示，不把内部回退说成一键撤销。
    pub impact_notice: &'static str,
}

pub const IMPACT_NOTICE: &str = "替换全部本机已保存的编辑（含项目外编辑），不合并；备份之后的编辑不会出现在恢复结果中；不包含原片与私有素材本体；完成后应用退出，需重新打开。";

/// 一次性恢复票。私有暂存与摘要绑定，确认阶段只认这张票。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreTicket {
    pub id: String,
    pub created_at: i64,
    pub digest: String,
    /// 已经过封装／结构／内容预检、位于服务私有目录下的暂存快照。
    pub staged_snapshot: PathBuf,
    pub inspection: Inspection,
    pub issued_at_ms: u128,
}

/// 票有效期：超时后确认必须拒绝，用户需重新选择。
pub const TICKET_TTL: std::time::Duration = std::time::Duration::from_secs(180);

impl RestoreTicket {
    #[must_use]
    pub fn is_expired(&self) -> bool {
        now_ms().saturating_sub(self.issued_at_ms) > TICKET_TTL.as_millis()
    }

    /// 展示用的候选摘要。
    #[must_use]
    pub fn summary(&self) -> CandidateSummary {
        CandidateSummary {
            ticket: self.id.clone(),
            created_at: self.created_at,
            project_count: self.inspection.project_count,
            variant_count: self.inspection.variant_count,
            source_count: self.inspection.source_count,
            digest: self.digest.clone(),
            impact_notice: IMPACT_NOTICE,
        }
    }
}

#[must_use]
pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

#[must_use]
pub fn now_secs() -> i64 {
    i64::try_from(now_ms() / 1000).unwrap_or(i64::MAX)
}

/// 生成不可复用的票号／操作号（时间纳秒 + 序号）。
#[must_use]
pub fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    format!("{prefix}{nanos:016x}{seq:08x}")
}

/// 消费票时的身份核对。返回票副本；ID 不符、过期或摘要不符都拒绝。
///
/// # Errors
///
/// 票不存在、过期或摘要不符时返回 [`BackupError::Stale`]。
pub fn consume(
    ticket: Option<&RestoreTicket>,
    id: &str,
    digest: &str,
) -> Result<RestoreTicket, BackupError> {
    let ticket = ticket.ok_or(BackupError::Stale("no_ticket"))?;
    if ticket.id != id {
        return Err(BackupError::Stale("ticket_id"));
    }
    if ticket.is_expired() {
        return Err(BackupError::Stale("ticket_expired"));
    }
    if !ticket.digest.eq_ignore_ascii_case(digest) {
        return Err(BackupError::Stale("ticket_digest"));
    }
    Ok(ticket.clone())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn ticket(age_ms: u128) -> RestoreTicket {
        RestoreTicket {
            id: "t1".into(),
            created_at: 100,
            digest: "abc".into(),
            staged_snapshot: PathBuf::from("/tmp/x"),
            inspection: Inspection {
                project_count: 2,
                variant_count: 3,
                source_count: 4,
            },
            issued_at_ms: now_ms().saturating_sub(age_ms),
        }
    }

    #[test]
    fn consumes_matching_ticket_and_rejects_mismatch() {
        let t = ticket(0);
        assert_eq!(consume(Some(&t), "t1", "ABC").unwrap(), t);
        assert!(consume(Some(&t), "other", "abc").is_err());
        assert!(consume(Some(&t), "t1", "zzz").is_err());
        assert!(consume(None, "t1", "abc").is_err());
    }

    #[test]
    fn expired_ticket_is_rejected() {
        let t = ticket(TICKET_TTL.as_millis() + 1000);
        assert_eq!(
            consume(Some(&t), "t1", "abc").unwrap_err(),
            BackupError::Stale("ticket_expired")
        );
    }

    #[test]
    fn summary_carries_fixed_impact_notice() {
        let s = ticket(0).summary();
        assert_eq!(s.project_count, 2);
        assert_eq!(s.variant_count, 3);
        assert!(s.impact_notice.contains("不合并"));
        assert!(s.impact_notice.contains("需重新打开"));
    }
}

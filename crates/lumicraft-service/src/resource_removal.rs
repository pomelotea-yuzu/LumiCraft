//! V3-26/3.5 · 资源移除的影响预览与保留决策。
//!
//! 移除受管素材前，先说明仍依赖它的作品、历史、备份或待续任务。引用未核清的对象继续保留。
//! 检查范围：当前记录、历史/保存点、冻结工作票、进行中的备份与恢复、可识别的旧档备份。
//! 目录移除可只隐藏条目并保留原内容；有引用、检查不全或旧备份仍可能依赖的已发布对象保留，
//! 并显示保留原因；已证实无引用的受管对象和有归属的遗留暂存可回收。

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::backup::bundle::BundleError;

/// 引用来源类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReferenceSource {
    /// 当前作品/方案的确认文档。
    Current,
    /// 个人预设（补丁携带 LUT 引用等依赖）。
    Preset,
    /// 历史步骤或保存点。
    History,
    /// 冻结的出片工作票（照片或排版）。
    FrozenTicket,
    /// 进行中的完整备份归集（快照所需对象）。
    ActiveBackup,
    /// 可识别的旧档备份（`.lcbackup` 轮换件）。
    LegacyBackup,
    /// 进行中的恢复候选。
    ActiveRestore,
    /// 正在装配依赖的活动占用（备份/出片/导入/恢复保护）。
    ActiveProtection,
}

impl ReferenceSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Preset => "preset",
            Self::History => "history",
            Self::FrozenTicket => "frozen_ticket",
            Self::ActiveBackup => "active_backup",
            Self::LegacyBackup => "legacy_backup",
            Self::ActiveRestore => "active_restore",
            Self::ActiveProtection => "active_protection",
        }
    }

    /// 该来源是否阻止实体删除（旧备份与进行中操作都必须保留）。
    #[must_use]
    pub const fn blocks_removal(self) -> bool {
        true
    }
}

/// 一条引用记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceHit {
    pub source: ReferenceSource,
    /// 引用它的记录标识（作品/步骤/票/操作 ID）。
    pub record: String,
}

/// 移除决策。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemovalDecision {
    /// 可安全回收实体。
    Reclaim,
    /// 保留实体（有引用/检查不全/旧备份依赖），但可从目录隐藏条目。
    Keep {
        reasons: Vec<ReferenceSource>,
        hide_from_catalog: bool,
    },
}

/// 一次移除检查的输入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalCheck {
    pub resource_id: String,
    /// 已核清的引用（调用方从各表/备份清单汇总）。
    pub hits: Vec<ReferenceHit>,
    /// 引用检查是否完整（任一来源未核清则为 false）。
    pub scan_complete: bool,
    /// 是否为受管对象（有明确归属、可回收）；非受管对象只读引用，不回收。
    pub managed: bool,
    /// 是否为私有暂存遗留（本次操作拥有、可回收）。
    pub private_staging: bool,
}

/// 计算移除决策。
///
/// 顺序：非受管对象只隐藏不回收；引用未核清一律保留；任一阻断来源命中则保留；
/// 只有完全核清、无引用、且是受管对象或私有暂存时才允许回收。
#[must_use]
pub fn decide(check: &RemovalCheck) -> RemovalDecision {
    let mut reasons: BTreeSet<ReferenceSource> = check
        .hits
        .iter()
        .filter(|h| h.source.blocks_removal())
        .map(|h| h.source)
        .collect();
    if !check.scan_complete {
        reasons.insert(ReferenceSource::ActiveBackup); // 未知来源按最保守处理
    }
    if !check.managed && !check.private_staging {
        // 非受管对象（如字体、外部文件）只从目录隐藏，不碰实体。
        return RemovalDecision::Keep {
            reasons: reasons.into_iter().collect(),
            hide_from_catalog: true,
        };
    }
    if reasons.is_empty() {
        return RemovalDecision::Reclaim;
    }
    RemovalDecision::Keep {
        reasons: reasons.into_iter().collect(),
        hide_from_catalog: true,
    }
}

/// 稳定序列化决策，供界面展示保留原因。
///
/// # Errors
///
/// 序列化失败（当前定义下不会发生）。
pub fn decision_to_json(
    resource_id: &str,
    decision: &RemovalDecision,
) -> Result<String, BundleError> {
    match decision {
        RemovalDecision::Reclaim => Ok(format!(
            "{{\"resourceId\":\"{}\",\"action\":\"reclaim\"}}",
            esc(resource_id)
        )),
        RemovalDecision::Keep {
            reasons,
            hide_from_catalog,
        } => {
            let list: Vec<String> = reasons
                .iter()
                .map(|r| format!("\"{}\"", r.as_str()))
                .collect();
            Ok(format!(
                "{{\"resourceId\":\"{}\",\"action\":\"keep\",\"hideFromCatalog\":{},\"reasons\":[{}]}}",
                esc(resource_id),
                hide_from_catalog,
                list.join(",")
            ))
        }
    }
}

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn check(id: &str) -> RemovalCheck {
        RemovalCheck {
            resource_id: id.to_string(),
            hits: vec![],
            scan_complete: true,
            managed: true,
            private_staging: false,
        }
    }

    #[test]
    fn no_references_allows_reclaim() {
        assert_eq!(decide(&check("r1")), RemovalDecision::Reclaim);
    }

    #[test]
    fn save_point_reference_keeps_entity() {
        let mut c = check("bg-old");
        c.hits.push(ReferenceHit {
            source: ReferenceSource::History,
            record: "save:p1".to_string(),
        });
        let d = decide(&c);
        assert!(matches!(
            d,
            RemovalDecision::Keep {
                hide_from_catalog: true,
                ..
            }
        ));
    }

    #[test]
    fn frozen_ticket_and_active_backup_keep_entity() {
        let mut c = check("asset");
        c.hits.push(ReferenceHit {
            source: ReferenceSource::FrozenTicket,
            record: "ticket:b1".to_string(),
        });
        c.hits.push(ReferenceHit {
            source: ReferenceSource::ActiveBackup,
            record: "op-1".to_string(),
        });
        match decide(&c) {
            RemovalDecision::Keep { reasons, .. } => {
                assert!(reasons.contains(&ReferenceSource::FrozenTicket));
                assert!(reasons.contains(&ReferenceSource::ActiveBackup));
            }
            RemovalDecision::Reclaim => panic!("有冻结票与备份引用必须保留"),
        }
    }

    #[test]
    fn incomplete_scan_is_conservative() {
        let mut c = check("r");
        c.scan_complete = false;
        match decide(&c) {
            RemovalDecision::Keep { reasons, .. } => {
                assert!(reasons.contains(&ReferenceSource::ActiveBackup));
            }
            RemovalDecision::Reclaim => panic!("检查不全不能回收"),
        }
    }

    #[test]
    fn non_managed_only_hides() {
        let mut c = check("font");
        c.managed = false;
        assert!(matches!(
            decide(&c),
            RemovalDecision::Keep {
                hide_from_catalog: true,
                ..
            }
        ));
    }

    #[test]
    fn private_staging_is_reclaimable() {
        let mut c = check("tmp");
        c.managed = false;
        c.private_staging = true;
        assert_eq!(decide(&c), RemovalDecision::Reclaim);
    }

    #[test]
    fn decision_json_is_stable() {
        let mut c = check("bg");
        c.hits.push(ReferenceHit {
            source: ReferenceSource::Current,
            record: "v1".to_string(),
        });
        let json = decision_to_json(&c.resource_id, &decide(&c)).unwrap();
        assert!(json.contains("\"action\":\"keep\""));
        assert!(json.contains("\"current\""));
    }
}

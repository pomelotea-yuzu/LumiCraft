//! V4-03 · 发布写出与只读核对分离后的核对职责。
//!
//! 写出只在 `export_exec` 的发布阶段进行；本模块只从既有发布账本只读核对成片证据，
//! 在可证且无冲突时补持久回执。区分空账本、部分坏记录与整体读取失败，不重新渲染、
//! 不修改目标、不启动旧任务。

use lumicraft_io::publish_journal::{PublishJournal, PublishSettlement};

use crate::PublishView;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishReconcileReport {
    pub views: Vec<PublishView>,
    /// 单条损坏的意图或终态；健康项仍照常核对。
    pub damaged: Vec<String>,
    /// 整个账本目录不可读时的原因；空账本为 `None`。
    pub read_error: Option<String>,
}

/// 对账本中未闭环的尝试做只读核对；幂等，重复核对只结算一次。
#[must_use]
pub fn reconcile(journal: &PublishJournal) -> PublishReconcileReport {
    let scan = journal.scan();
    let mut report = PublishReconcileReport {
        views: Vec::new(),
        damaged: scan.damaged,
        read_error: scan.read_error,
    };
    for item in scan.unsettled {
        let mut view = PublishView::from(item.clone(), "needs_review");
        if item.in_flight {
            view.status = "settling";
            report.views.push(view);
            continue;
        }
        if journal.verify_target(&item.intent) {
            let settled = journal.settle(&item.intent.key, &PublishSettlement::Published);
            let already = journal.terminal(&item.intent.key) == Some(PublishSettlement::Published);
            if settled.is_ok() || already {
                view.status = "published";
                view.published_at = journal.settled_at(&item.intent.key);
                view.path = Some(item.intent.target.to_string_lossy().to_string());
                view.reason = None;
            } else {
                view.reason = Some("成片证据吻合，但发布回执未能持久写入，请重新核对".into());
            }
        }
        report.views.push(view);
    }
    report
}

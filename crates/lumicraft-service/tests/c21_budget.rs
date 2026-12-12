//! C21-02/03 · External 额度契约：默认额度容纳 C21 深度工作集，低额度明确拒绝。

#![allow(clippy::unwrap_used)]

use lumicraft_service::budget::{BudgetConfig, BudgetKind, ResourceBudget};

/// T01 实测的框架 RSS 增量上界（M5 Pro，F16 Core ML，见 T01-conclusion.md）。
const C21_FRAMEWORK_BYTES: u64 = 200 * 1024 * 1024;

#[test]
fn default_external_covers_c21_framework_workingset() {
    let config = BudgetConfig::default();
    assert!(
        config.max_external_bytes >= C21_FRAMEWORK_BYTES,
        "默认 External 额度应容纳 C21 深度模型实测工作集: {} vs {}",
        config.max_external_bytes,
        C21_FRAMEWORK_BYTES
    );
    // 保守预留 + 代理字节能在默认额度下共存。
    let budget = ResourceBudget::new(config);
    let framework = budget
        .try_acquire(BudgetKind::External, C21_FRAMEWORK_BYTES)
        .unwrap();
    let proxy = budget
        .try_acquire(BudgetKind::External, 518 * 392 * 4)
        .unwrap();
    // 峰值按高水位记账，两项同时持有不串账。
    drop(framework);
    drop(proxy);
}

#[test]
fn tight_external_rejects_framework_reserve() {
    // 旧 64 MiB 额度装不下：先租后加载前就拒绝，不留下已占额度。
    let budget = ResourceBudget::new(BudgetConfig {
        max_external_bytes: 64 * 1024 * 1024,
        ..BudgetConfig::default()
    });
    assert!(
        budget
            .try_acquire(BudgetKind::External, C21_FRAMEWORK_BYTES)
            .is_err()
    );
    // 拒绝后额度完好，小额仍可租（无泄漏、无提前占用）。
    assert!(budget.try_acquire(BudgetKind::External, 1024).is_ok());
}

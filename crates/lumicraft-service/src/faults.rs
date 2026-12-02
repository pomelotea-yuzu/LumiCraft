//! 可控注入点：延迟、版本切换、预算与文件故障（任务 5.6）。
//!
//! 默认是 `FaultInjector::none()`——产品正常路径一个都不开。测试与诊断构建显式构造
//! 注入器再交给服务，不靠反复点击碰运气；注入失败与实际失败分别记在报告里（7.3）。

use std::thread::sleep;
use std::time::Duration;

use lumicraft_io::Faults;

use crate::budget::BudgetConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultPoint {
    /// 导出重验之前（切图、源变化的窗口）。
    BeforeVerify,
    /// 预览／导出执行之前。
    BeforeExecute,
    /// 暂存成片、发布之前。
    BeforePublish,
    /// 发布完成、终态记录之后。
    AfterPublish,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaultInjector {
    pub delay_at: Option<FaultPoint>,
    pub delay: Duration,
    /// 交付给 io 发布链的文件故障；`None` 时产品路径传 `Faults::None`。
    pub file_fault: Option<Faults>,
    /// 把源解释版本临时切到这个值，用于验证缓存／计划身份失效。
    pub version_override: Option<&'static str>,
    /// 用更紧的预算重建服务；只在诊断构建里设置。
    pub budget_override: Option<BudgetConfig>,
}

impl Default for FaultInjector {
    fn default() -> Self {
        Self::none()
    }
}

impl FaultInjector {
    #[must_use]
    pub const fn none() -> Self {
        Self {
            delay_at: None,
            delay: Duration::ZERO,
            file_fault: None,
            version_override: None,
            budget_override: None,
        }
    }

    #[must_use]
    pub const fn with_delay(mut self, at: FaultPoint, delay: Duration) -> Self {
        self.delay_at = Some(at);
        self.delay = delay;
        self
    }

    #[must_use]
    pub const fn with_file_fault(mut self, fault: Faults) -> Self {
        self.file_fault = Some(fault);
        self
    }

    #[must_use]
    pub const fn with_version_override(mut self, version: &'static str) -> Self {
        self.version_override = Some(version);
        self
    }

    #[must_use]
    pub const fn with_budget_override(mut self, budget: BudgetConfig) -> Self {
        self.budget_override = Some(budget);
        self
    }

    pub fn pause(&self, at: FaultPoint) {
        if self.delay_at == Some(at) && !self.delay.is_zero() {
            sleep(self.delay);
        }
    }

    #[must_use]
    pub const fn file_fault(&self) -> Faults {
        match self.file_fault {
            Some(f) => f,
            None => Faults::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_injector_is_inert() {
        let f = FaultInjector::default();
        assert_eq!(f.delay_at, None);
        assert_eq!(f.file_fault(), Faults::None);
        assert_eq!(f.version_override, None);
        assert_eq!(f.budget_override, None);
        f.pause(FaultPoint::BeforeVerify);
    }

    #[test]
    fn delay_only_fires_at_the_named_point() {
        let f = FaultInjector::none().with_delay(FaultPoint::BeforePublish, Duration::ZERO);
        assert_eq!(f.delay_at, Some(FaultPoint::BeforePublish));
        f.pause(FaultPoint::BeforeVerify);
        f.pause(FaultPoint::BeforePublish);
    }
}

//! V4-12/9 · 原生呈现层所有权与显示代次栅栏。
//!
//! 新所有者 claim 时递增/替换并先撤下旧层；呈现要求所有权匹配且代次不小于当前；
//! 隐藏只有当前所有者且代次不旧才生效，避免晚到提交盖上旧画面或撤下新层。

#[derive(Debug, Clone, Default)]
pub(crate) struct NativeLease {
    owner: String,
    generation: u64,
}

impl NativeLease {
    pub(crate) fn claim(&mut self, owner: &str, display_generation: u64) -> bool {
        if owner.is_empty() {
            return false;
        }
        self.owner = owner.to_string();
        self.generation = display_generation;
        true
    }

    pub(crate) fn allows_present(&mut self, owner: &str, display_generation: u64) -> bool {
        if owner.is_empty() || self.owner != owner || display_generation < self.generation {
            return false;
        }
        self.generation = display_generation;
        true
    }

    pub(crate) fn allows_hide(&self, owner: &str, display_generation: u64) -> bool {
        !owner.is_empty() && self.owner == owner && display_generation >= self.generation
    }

    #[cfg(test)]
    pub(crate) fn owner(&self) -> &str {
        &self.owner
    }

    #[cfg(test)]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

#[cfg(test)]
mod tests {
    use super::NativeLease;

    #[test]
    fn claim_replaces_owner_and_late_owner_cannot_present_or_hide() {
        let mut lease = NativeLease::default();
        assert!(!lease.allows_present("editor", 0), "未 claim 不接纳呈现");
        assert!(lease.claim("editor", 1));
        assert!(lease.allows_present("editor", 1));
        assert!(lease.claim("export:1", 1), "新面板可接管并撤下旧层");
        assert_eq!(lease.owner(), "export:1");
        assert!(!lease.allows_present("editor", 2), "旧所有者晚到呈现被拒");
        assert!(
            !lease.allows_hide("editor", 9),
            "旧所有者晚到隐藏不得撤下新层"
        );
        assert!(lease.allows_hide("export:1", 1));
        assert!(!lease.claim("", 1));
    }

    #[test]
    fn display_generation_advance_rejects_stale_present_and_hide() {
        let mut lease = NativeLease::default();
        assert!(lease.claim("editor", 3));
        assert!(lease.allows_present("editor", 4), "同所有者新代次可推进");
        assert_eq!(lease.generation(), 4);
        assert!(!lease.allows_present("editor", 3), "旧代次呈现被拒");
        assert!(!lease.allows_hide("editor", 3), "旧代次隐藏不得撤下当前层");
        assert!(lease.allows_hide("editor", 4));
        assert!(!lease.allows_present("other", 9));
    }
}

//! V3-13/R4 · 资源生效代次与候选身份绑定（纯逻辑，可单测）。
//!
//! 用户看着一个"尚未应用"的天空候选准备点确认时，模型可能换版。这里把候选身份绑到
//! 三个维度：资源生效代次、照片激活代次、本次识别序号。换版/移除推进生效代次，使相关
//! 未确认候选失效；确认请求必须带回展示时的候选身份，迟到提交被拒。已确认的选区与
//! 手工修边不在这里改动，换版不影响它们。

#![allow(clippy::doc_markdown, reason = "协议字段是稳定串")]
use std::collections::HashMap;

/// 一个资源的生效记录：版本 + 递增代次。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveResource {
    pub version: String,
    pub generation: u64,
}

/// 一张照片上展示但尚未应用的候选身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCandidate {
    pub candidate_id: String,
    pub photo_id: String,
    /// 展示该候选时看到的资源生效代次。
    pub resource_generation: u64,
    /// 展示该候选时的照片激活代次。
    pub activation_generation: u64,
    /// 本次识别序号（同照片重识别递增）。
    pub recognize_seq: u64,
}

/// 候选确认请求（带回所见身份）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateConfirm {
    pub photo_id: String,
    pub candidate_id: String,
    pub resource_generation: u64,
    pub activation_generation: u64,
    pub recognize_seq: u64,
}

#[derive(Debug, Default)]
pub struct ModelState {
    active: HashMap<String, ActiveResource>,
    next_generation: u64,
    pending: HashMap<String, PendingCandidate>,
    next_recognize: u64,
}

impl ModelState {
    /// 发布一个已核验版本为生效版本，返回新的生效代次。换版会推进代次并使所有
    /// 未确认候选失效（候选不绑定具体资源，任何生效资源变化都要求重新识别）。
    pub fn activate(&mut self, resource_id: &str, version: &str) -> u64 {
        let generation = self.next_generation;
        self.next_generation = generation.saturating_add(1);
        self.active.insert(
            resource_id.to_string(),
            ActiveResource {
                version: version.to_string(),
                generation,
            },
        );
        self.pending.clear();
        generation
    }

    /// 当前生效版本与代次。
    #[must_use]
    pub fn active(&self, resource_id: &str) -> Option<&ActiveResource> {
        self.active.get(resource_id)
    }

    /// 记录一个展示中的候选，返回其身份。同照片重识别递增序号。
    pub fn present(&mut self, photo_id: &str, activation_generation: u64) -> PendingCandidate {
        let resource_generation = self
            .active
            .values()
            .map(|a| a.generation)
            .max()
            .unwrap_or(0);
        let seq = self.next_recognize;
        self.next_recognize = seq.saturating_add(1);
        let candidate = PendingCandidate {
            candidate_id: format!("cand-{photo_id}-{resource_generation}-{seq}"),
            photo_id: photo_id.to_string(),
            resource_generation,
            activation_generation,
            recognize_seq: seq,
        };
        self.pending.insert(photo_id.to_string(), candidate.clone());
        candidate
    }

    /// 换版/移除：失效所有未确认候选，要求重新识别。返回失效数量。
    pub fn invalidate_pending_for_generation(&mut self, generation: u64) -> usize {
        let before = self.pending.len();
        self.pending
            .retain(|_, c| c.resource_generation != generation);
        before - self.pending.len()
    }

    /// 核对确认请求：只有所见候选身份与当前展示一致、资源生效代次未变、照片激活代次
    /// 未变才允许应用。迟到/换版后的旧请求被拒。
    #[must_use]
    pub fn confirm(&self, req: &CandidateConfirm) -> bool {
        let Some(pending) = self.pending.get(&req.photo_id) else {
            return false;
        };
        pending.candidate_id == req.candidate_id
            && pending.resource_generation == req.resource_generation
            && pending.activation_generation == req.activation_generation
            && pending.recognize_seq == req.recognize_seq
            && self
                .active
                .values()
                .any(|a| a.generation == req.resource_generation)
    }

    /// 应用成功后清除待确认候选。
    pub fn consume(&mut self, photo_id: &str) {
        self.pending.remove(photo_id);
    }

    /// 当前未确认候选数。
    #[must_use]
    pub fn present_count(&self) -> usize {
        self.pending.len()
    }

    /// 清空全部未确认候选（移除资源后要求全部重新识别）。
    pub fn clear_pending(&mut self) {
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_switch_invalidates_pending_and_rejects_late_confirm() {
        let mut st = ModelState::default();
        let g1 = st.activate("sky", "v1");
        let cand = st.present("p1", 7);
        let confirm = CandidateConfirm {
            photo_id: "p1".into(),
            candidate_id: cand.candidate_id.clone(),
            resource_generation: cand.resource_generation,
            activation_generation: cand.activation_generation,
            recognize_seq: cand.recognize_seq,
        };
        assert!(st.confirm(&confirm), "换版前旧候选可确认");

        // 换版推进代次，旧候选失效。
        let g2 = st.activate("sky", "v2");
        assert!(g2 > g1);
        assert!(!st.confirm(&confirm), "换版后旧确认请求被拒");
        let fresh = st.present("p1", 7);
        assert_eq!(fresh.resource_generation, g2);
        let fresh_confirm = CandidateConfirm {
            photo_id: "p1".into(),
            candidate_id: fresh.candidate_id.clone(),
            resource_generation: fresh.resource_generation,
            activation_generation: fresh.activation_generation,
            recognize_seq: fresh.recognize_seq,
        };
        assert!(st.confirm(&fresh_confirm), "新展示的候选可确认");
        st.consume("p1");
        assert!(!st.confirm(&fresh_confirm), "应用后不再待确认");
    }

    #[test]
    fn activation_change_rejects_old_candidate() {
        let mut st = ModelState::default();
        st.activate("sky", "v1");
        let cand = st.present("p1", 3);
        let wrong = CandidateConfirm {
            photo_id: "p1".into(),
            candidate_id: cand.candidate_id.clone(),
            resource_generation: cand.resource_generation,
            activation_generation: 99, // 照片激活代次已变
            recognize_seq: cand.recognize_seq,
        };
        assert!(!st.confirm(&wrong));
    }

    #[test]
    fn recognize_seq_is_monotonic_per_present() {
        let mut st = ModelState::default();
        st.activate("sky", "v1");
        let a = st.present("p1", 1);
        let b = st.present("p1", 1);
        assert!(b.recognize_seq > a.recognize_seq);
        assert!(
            !st.confirm(&CandidateConfirm {
                photo_id: "p1".into(),
                candidate_id: a.candidate_id,
                resource_generation: a.resource_generation,
                activation_generation: a.activation_generation,
                recognize_seq: a.recognize_seq,
            }),
            "重识别后旧候选不再可确认"
        );
    }
}

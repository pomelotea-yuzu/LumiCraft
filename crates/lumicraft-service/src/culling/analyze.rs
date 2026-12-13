//! C28 D3/D4 · 一次组图检查的分析驱动（纯编排，可注入眼部供应者）。
//!
//! 输入是长边受限、方向已校正的 SDR 代理；三类轻量规则与闭眼观测按成员逐项执行，
//! 输出逐照片的建议与状态。相似项在组内一次两两配对，只存每张的最佳对端。
//! 这里不读文件、不进档库、不看编辑方案，因此可在无平台环境用真解码图测试。

#![allow(
    clippy::cast_possible_truncation,
    reason = "分析编排的计数换算在范围内"
)]
#![allow(clippy::cast_sign_loss, reason = "分析编排的计数换算在范围内")]
#![allow(clippy::cast_precision_loss, reason = "分析编排的计数换算在范围内")]
#![allow(clippy::cast_possible_wrap, reason = "分析编排的计数换算在范围内")]
#![allow(clippy::cast_lossless, reason = "分析编排的计数换算在范围内")]
#![allow(clippy::doc_markdown, reason = "分析编排的计数换算在范围内")]
use super::rules::{
    BlurConfig, EyeObservation, ItemState, OverexposureConfig, Proxy, SimilarityConfig,
    SimilarityFeature, Suggestion, judge_blur, judge_closed_eyes, judge_overexposure,
    judge_similarities, similarity_feature,
};
use super::state::{ItemWire, item_wire};

/// 一名成员的分析输入：稳定 photo_id + 已解码的方向校正代理。
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisMember {
    pub photo_id: String,
    /// RGBA 代理（长边 <= 1536）。
    pub proxy: Proxy,
}

/// 逐项规则配置（冻结后可整体随规则版本登记）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RuleSet {
    pub blur: BlurConfig,
    pub overexposure: OverexposureConfig,
    pub similarity: SimilarityConfig,
    /// 闭眼轴尺度下限（脸框相对量）。
    pub eye_axis_min: f64,
    /// 闭眼开合比阈值。
    pub eye_close_ratio: f64,
}

impl Default for RuleSet {
    fn default() -> Self {
        Self {
            blur: BlurConfig::default(),
            overexposure: OverexposureConfig::default(),
            similarity: SimilarityConfig::default(),
            eye_axis_min: 0.004,
            eye_close_ratio: 0.20,
        }
    }
}

/// 一个成员的眼部观测（由供应者跨 FFI 取得后，转换成规则可用的类型）。
#[derive(Debug, Clone, PartialEq)]
pub struct MemberEyes {
    pub raw_face_count: u32,
    pub face_confidence: f64,
    pub left: Option<EyeObservation>,
    pub right: Option<EyeObservation>,
    /// 闭眼能力不可用原因码（供应者不可用/平台失败）。
    pub unavailable: Option<&'static str>,
}

/// 分析一组照片，返回与输入同序的逐照片投影。
///
/// `eyes` 与 `members` 一一对应；闭眼能力整体不可用时，所有成员的闭眼项标
/// `unavailable`，其他三类照常。`cancel` 在每个成员开始前查一次。
#[must_use]
pub fn analyze_group(
    members: &[AnalysisMember],
    eyes: &[MemberEyes],
    rules: RuleSet,
    cancel: &impl Fn() -> bool,
) -> Vec<ItemWire> {
    // 相似项先一次配对算好（不传递闭包、不选优），后面按索引挂到每个成员。
    let feats: Vec<SimilarityFeature> = members
        .iter()
        .map(|m| similarity_feature(&m.photo_id, &m.proxy))
        .collect();
    let sims = judge_similarities(&feats, rules.similarity);

    let mut out: Vec<ItemWire> = Vec::with_capacity(members.len());
    for (i, member) in members.iter().enumerate() {
        if cancel() {
            // 已停止：这一项及之后都标 cancelled，不产生新建议。
            out.push(item_wire(
                member.photo_id.clone(),
                Vec::new(),
                vec![
                    (ItemState::Cancelled, "blur"),
                    (ItemState::Cancelled, "overexposure"),
                    (ItemState::Cancelled, "similar"),
                    (ItemState::Cancelled, "closed_eyes"),
                ],
            ));
            continue;
        }

        let mut suggestions: Vec<Suggestion> = Vec::new();
        let mut states: Vec<(ItemState, &'static str)> = Vec::new();

        // 模糊：低纹理为不可判，不把空白背景当拍糊。
        match judge_blur(&member.proxy, rules.blur) {
            Ok(Some(s)) => suggestions.push(s),
            Ok(None) => {}
            Err(st) => states.push((st, "blur")),
        }
        states.push((ItemState::Completed, "blur"));

        // 过曝：证据不足为不可判。
        match judge_overexposure(&member.proxy, rules.overexposure) {
            Ok(Some(s)) => suggestions.push(s),
            Ok(None) => {}
            Err(st) => states.push((st, "overexposure")),
        }
        states.push((ItemState::Completed, "overexposure"));

        // 相似：只挂本成员的最佳对端（可能在取消时被清空）。
        if let Some(s) = sims.get(i).and_then(Option::as_ref) {
            suggestions.push(s.clone());
        }
        states.push((ItemState::Completed, "similar"));

        // 闭眼：单人门与眼部可判在 judge 内完成；不可用/不可判落到对应成员。
        match eyes.get(i) {
            None => states.push((ItemState::Unavailable, "closed_eyes")),
            Some(e) if e.unavailable.is_some() => {
                states.push((ItemState::Unavailable, "closed_eyes"));
            }
            Some(e) => {
                match judge_closed_eyes(
                    e.raw_face_count as usize,
                    e.left.as_ref(),
                    e.right.as_ref(),
                    e.face_confidence,
                    rules.eye_axis_min,
                    rules.eye_close_ratio,
                ) {
                    Ok(Some(s)) => suggestions.push(s),
                    Ok(None) => {}
                    Err(st) => states.push((st, "closed_eyes")),
                }
                states.push((ItemState::Completed, "closed_eyes"));
            }
        }

        out.push(item_wire(member.photo_id.clone(), suggestions, states));
    }
    out
}

/// 供供应者观测转换为规则眼部类型的小工具（集中映射，避免 FFI 类型外泄）。
#[must_use]
pub fn member_eyes_from_vision(v: super::eyes::EyeVision) -> MemberEyes {
    MemberEyes {
        raw_face_count: v.raw_face_count,
        face_confidence: v.face_confidence,
        left: v.left,
        right: v.right,
        unavailable: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: &str, w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> AnalysisMember {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&f(x, y));
            }
        }
        AnalysisMember {
            photo_id: id.into(),
            proxy: Proxy {
                width: w,
                height: h,
                rgba,
            },
        }
    }

    fn no_eyes(n: usize) -> Vec<MemberEyes> {
        (0..n)
            .map(|_| MemberEyes {
                raw_face_count: 0,
                face_confidence: 0.0,
                left: None,
                right: None,
                unavailable: Some("culling.eye.unavailable"),
            })
            .collect()
    }

    #[test]
    fn group_analysis_is_ordered_and_closed_eye_unavailable_is_local() {
        let members = vec![
            member("a", 16, 16, |x, _y| {
                let v = if x < 8 { 30 } else { 210 };
                [v, v, v, 255]
            }),
            member("b", 16, 16, |x, _y| {
                let v = if x < 8 { 36 } else { 204 };
                [v, v, v, 255]
            }),
        ];
        let wires = analyze_group(&members, &no_eyes(2), RuleSet::default(), &|| false);
        assert_eq!(wires.len(), 2);
        assert_eq!(wires[0].photo_id, "a");
        assert_eq!(wires[1].photo_id, "b");
        // 闭眼不可用只在自己的状态里，不影响模糊/过曝/相似的完成项。
        assert!(
            wires[0]
                .states
                .iter()
                .any(|(c, s)| c == "closed_eyes" && s == "unavailable")
        );
        assert!(
            wires[0]
                .states
                .iter()
                .any(|(c, s)| c == "blur" && s == "completed")
        );
        // 相似命中实际对端。
        assert!(
            wires[0]
                .suggestions
                .iter()
                .any(|s| s.counterpart.as_deref() == Some("b"))
        );
    }

    #[test]
    fn cancel_marks_all_cancelled_without_suggestions() {
        let members = vec![member("a", 8, 8, |_, _| [120, 120, 120, 255])];
        let wires = analyze_group(&members, &no_eyes(1), RuleSet::default(), &|| true);
        assert_eq!(wires.len(), 1);
        assert_eq!(wires[0].suggestions.len(), 0);
        assert!(wires[0].states.iter().all(|(_, s)| s == "cancelled"));
    }
}

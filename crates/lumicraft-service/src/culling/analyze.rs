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
use super::eyes::FaceEyes;
use super::rules::{
    BlurConfig, CheckOptions, EyeObservation, ItemState, OverexposureConfig, Proxy,
    SimilarityConfig, SimilarityFeature, Suggestion, judge_blur, judge_closed_eyes,
    judge_closed_eyes_faces, judge_overexposure, similarity_feature_with_meta,
};
use super::state::{ItemWire, item_wire};

/// 一名成员的分析输入：稳定 photo_id + 已解码的方向校正代理 + 可选拍摄元数据。
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisMember {
    pub photo_id: String,
    /// RGBA 代理（长边 <= 1536）。
    pub proxy: Proxy,
    /// V3-13/2.3：从同一份验源字节的 EXIF 读取，缺则为 `None`。
    pub capture_time: Option<String>,
    pub device: Option<String>,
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
    /// V3-13/2.5：逐脸观测（合照多人），空表示旧桥/未提供，走单脸门。
    pub faces: Vec<FaceEyes>,
    /// 闭眼能力不可用原因码（供应者不可用/平台失败）。
    pub unavailable: Option<&'static str>,
}

/// V3-13/3.1：分析单张（不含相似匹配），供逐张读取后立即发布 blur/overexposure/闭眼结果。
/// 相似项待特征齐全后由匹配步骤补齐。
#[must_use]
pub fn analyze_member(
    member: &AnalysisMember,
    eyes: &MemberEyes,
    rules: RuleSet,
    options: CheckOptions,
) -> ItemWire {
    let member = std::slice::from_ref(member);
    let eyes = std::slice::from_ref(eyes);
    let mut item = analyze_group_with(
        member,
        eyes,
        rules,
        CheckOptions {
            similar: false,
            ..options
        },
        &|| false,
    )
    .pop()
    .unwrap_or_else(|| item_wire(member[0].photo_id.clone(), Vec::new(), Vec::new()));
    if options.similar {
        item.states
            .push(("similar".into(), ItemState::Pending.as_str().into()));
    }
    item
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
    analyze_group_with(members, eyes, rules, CheckOptions::default(), cancel)
}

/// V3-13/3.4：按项目开关逐项分析。未启用的类别不跑规则、不进状态/建议。
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "四类规则的开关门控与终态集中在一处保持语义一致"
)]
pub fn analyze_group_with(
    members: &[AnalysisMember],
    eyes: &[MemberEyes],
    rules: RuleSet,
    options: CheckOptions,
    cancel: &impl Fn() -> bool,
) -> Vec<ItemWire> {
    // 相似项先逐对核实算好（不传递闭包），未启用相似时跳过，不产生特征与 Vision 无关开销。
    let (sims, informative) = if options.similar {
        let feats: Vec<SimilarityFeature> = members
            .iter()
            .map(|m| {
                similarity_feature_with_meta(
                    &m.photo_id,
                    &m.proxy,
                    m.capture_time.clone(),
                    m.device.clone(),
                )
            })
            .collect();
        let informative = feats
            .iter()
            .map(|feature| feature.informative)
            .collect::<Vec<_>>();
        (
            super::rules::match_similarities(&feats, rules.similarity, &|_, _| false, cancel),
            informative,
        )
    } else {
        (Vec::new(), Vec::new())
    };

    let mut out: Vec<ItemWire> = Vec::with_capacity(members.len());
    for (i, member) in members.iter().enumerate() {
        if cancel() {
            // 已停止：只对启用项标 cancelled，不产生新建议。
            let mut states = Vec::new();
            if options.blur {
                states.push((ItemState::Cancelled, "blur"));
            }
            if options.overexposure {
                states.push((ItemState::Cancelled, "overexposure"));
            }
            if options.similar {
                states.push((ItemState::Cancelled, "similar"));
            }
            if options.closed_eyes {
                states.push((ItemState::Cancelled, "closed_eyes"));
            }
            out.push(item_wire(member.photo_id.clone(), Vec::new(), states));
            continue;
        }

        let mut suggestions: Vec<Suggestion> = Vec::new();
        let mut states: Vec<(ItemState, &'static str)> = Vec::new();

        // 每项恰好一个终态；未启用的类别完全不出现。
        if options.blur {
            match judge_blur(&member.proxy, rules.blur) {
                Ok(Some(s)) => {
                    suggestions.push(s);
                    states.push((ItemState::Completed, "blur"));
                }
                Ok(None) => states.push((ItemState::Completed, "blur")),
                Err(st) => states.push((st, "blur")),
            }
        }

        if options.overexposure {
            match judge_overexposure(&member.proxy, rules.overexposure) {
                Ok(Some(s)) => {
                    suggestions.push(s);
                    states.push((ItemState::Completed, "overexposure"));
                }
                Ok(None) => states.push((ItemState::Completed, "overexposure")),
                Err(st) => states.push((st, "overexposure")),
            }
        }

        if options.similar {
            if let Some(candidates) = sims.get(i) {
                suggestions.extend(candidates.iter().cloned());
            }
            let state = if informative[i] {
                ItemState::Completed
            } else {
                ItemState::Undecidable
            };
            states.push((state, "similar"));
        }

        if options.closed_eyes {
            // 闭眼：只有启用该项才在此判定（未启用时服务侧也不请求 Vision）。
            match eyes.get(i) {
                None => states.push((ItemState::Unavailable, "closed_eyes")),
                Some(e) if e.unavailable.is_some() => {
                    states.push((ItemState::Unavailable, "closed_eyes"));
                }
                Some(e) if !e.faces.is_empty() => {
                    let (hits, undecidable) = judge_closed_eyes_faces(
                        &e.faces,
                        rules.eye_axis_min,
                        rules.eye_close_ratio,
                    );
                    for hit in hits {
                        suggestions.push(Suggestion {
                            kind: super::rules::SuggestionKind::MaybeEyesClosed,
                            reason: hit.reason,
                            counterpart: None,
                            face_box: Some(hit.box_rect),
                        });
                    }
                    states.push((
                        if undecidable > 0 || e.raw_face_count as usize > e.faces.len() {
                            ItemState::Undecidable
                        } else {
                            ItemState::Completed
                        },
                        "closed_eyes",
                    ));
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
                        Ok(Some(s)) => {
                            suggestions.push(s);
                            states.push((ItemState::Completed, "closed_eyes"));
                        }
                        Ok(None) => states.push((ItemState::Completed, "closed_eyes")),
                        Err(st) => states.push((st, "closed_eyes")),
                    }
                }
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
        faces: v.faces,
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
            capture_time: None,
            device: None,
        }
    }

    fn no_eyes(n: usize) -> Vec<MemberEyes> {
        (0..n)
            .map(|_| MemberEyes {
                raw_face_count: 0,
                face_confidence: 0.0,
                left: None,
                right: None,
                faces: Vec::new(),
                unavailable: Some("culling.eye.unavailable"),
            })
            .collect()
    }

    #[test]
    fn group_analysis_is_ordered_and_closed_eye_unavailable_is_local() {
        // 用 64×64 高频纹理图，保证 16×16 分块数 >= min_textured_blocks，blur 可判完成。
        // 两张仅亮度整体偏移，梯度指纹一致，仍互为相似对端。
        let textured = |shift: u8| {
            move |x: u32, y: u32| {
                let v = ((x * 37 + y * 91) % 200) as u8;
                [
                    v.wrapping_add(shift),
                    v.wrapping_add(shift),
                    v.wrapping_add(shift),
                    255,
                ]
            }
        };
        let members = vec![
            member("a", 64, 64, textured(0)),
            member("b", 64, 64, textured(6)),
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
    fn disabled_checks_are_not_run_or_reported() {
        // V3-13/3.4：关闭的类别既不跑规则也不进状态/建议。
        let members = vec![member("a", 64, 64, |x, y| {
            let v = ((x * 37 + y * 91) % 200) as u8;
            [v, v, v, 255]
        })];
        let opts = CheckOptions {
            blur: true,
            overexposure: false,
            similar: false,
            closed_eyes: false,
        };
        let wires = analyze_group_with(&members, &no_eyes(1), RuleSet::default(), opts, &|| false);
        let cats: Vec<&str> = wires[0].states.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(cats, vec!["blur"], "只报告启用的 blur");
        assert!(
            wires[0]
                .suggestions
                .iter()
                .all(|s| s.kind.as_str() == "maybe_blurry")
        );
    }

    #[test]
    fn undecidable_items_have_exactly_one_terminal_state() {
        // V3-13/2.4：低纹理/纯色项只应有一个"证据不足"状态，不能被再追加上 completed。
        let flat = vec![member("a", 16, 16, |_, _| [128, 128, 128, 255])];
        let wires = analyze_group(&flat, &no_eyes(1), RuleSet::default(), &|| false);
        let blur_states: Vec<&str> = wires[0]
            .states
            .iter()
            .filter(|(c, _)| c == "blur")
            .map(|(_, s)| s.as_str())
            .collect();
        assert_eq!(blur_states, vec!["undecidable"], "纯色只判一次且为不可判");
        let over_states: Vec<&str> = wires[0]
            .states
            .iter()
            .filter(|(c, _)| c == "overexposure")
            .map(|(_, s)| s.as_str())
            .collect();
        assert_eq!(over_states, vec!["completed"], "无白区应判完成且无建议");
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

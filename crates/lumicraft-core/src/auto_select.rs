//! V3-14 · 自动选区的纯函数规则（深度区间、背景软补集、天空软过渡）。
//!
//! 识别器只在 S 网格上产出规范样点；本模块把"用户选择意图"（远近区间、软过渡、
//! 主体补集、天空阈值）转成 [0,1] 覆盖范围。全部是确定性纯函数，不访问平台对象、
//! 不读屏幕、不写全局状态；预览与导出共用同一套求值。
//!
//! 深度是**相对逆深度**：[0,1] 中 1 表示本图最近、0 表示本图最远，不代表米数，
//! 也不写镜头虚化设置（设计 §2）。区间两端可交换，始终按低端到高端解释。

// 数学模块：clamp 与有界插值、字面量 cast 都是有意的确定性设计。
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::must_use_candidate,
    clippy::suboptimal_flops,
    clippy::doc_markdown
)]

use serde::{Deserialize, Serialize};

/// 深度区间规则的解释版本；改变区间或软过渡语义必须递增。
pub const DEPTH_BAND_RULE_VERSION: u32 = 1;
/// 判定深度近乎常量（不可用）的最小跨度。归一化 [0,1] 上小于此值视为无效。
pub const DEPTH_MIN_SPREAD: f32 = 0.02;

/// 相对深度区间规则。
///
/// `low` / `high` 是相对逆深度端点（0=远、1=近），内部按大小排序后解释；
/// `soft_low` / `soft_high` 是两端过渡宽度（相对逆深度）。区间内为满权重，
/// 两端向外按 soft 平滑衰减，与颜色／亮度范围的软过渡语义一致。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthBandRule {
    pub low: f32,
    pub high: f32,
    pub soft_low: f32,
    pub soft_high: f32,
}

impl DepthBandRule {
    /// 规则是否可用于生成覆盖范围：端点有限、位于 [0,1]、跨度足够、软过渡非负。
    #[must_use]
    pub fn is_usable(&self) -> bool {
        if !self.low.is_finite()
            || !self.high.is_finite()
            || !self.soft_low.is_finite()
            || !self.soft_high.is_finite()
        {
            return false;
        }
        if !(0.0..=1.0).contains(&self.low) || !(0.0..=1.0).contains(&self.high) {
            return false;
        }
        if self.soft_low < 0.0 || self.soft_high < 0.0 {
            return false;
        }
        (self.high - self.low).abs() >= DEPTH_MIN_SPREAD
    }

    /// 单格相对逆深度的区间权重。无效规则恒返回 0（调用方应先查 `is_usable`）。
    #[must_use]
    pub fn weight(&self, depth: f32) -> f32 {
        if !self.is_usable() || !depth.is_finite() {
            return 0.0;
        }
        let (lo, hi) = if self.low <= self.high {
            (self.low, self.high)
        } else {
            (self.high, self.low)
        };
        let rise = smoothstep((depth - lo) / self.soft_low.max(f32::EPSILON) + 0.5);
        let fall = 1.0 - smoothstep((depth - hi) / self.soft_high.max(f32::EPSILON) + 0.5);
        (rise * fall).clamp(0.0, 1.0)
    }
}

/// 平滑权重曲线：t 在 0..1 上单调，两端导数为 0。
fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 背景软补集：有效画面内主体的软补集，整图反选仍是独立操作。
/// 全透明像素与有效域外不产生背景（返回 0）；主体权重须在 [0,1]。
#[must_use]
pub fn background_weight(subject: f32, valid: bool) -> f32 {
    if !valid || !subject.is_finite() {
        return 0.0;
    }
    (1.0 - subject.clamp(0.0, 1.0)).clamp(0.0, 1.0)
}

/// 天空软过渡：把推理置信度按固定阈值映射到 [0,1]，与 C18 天空解释同语义。
/// 阈值变化属于规则语义变化，须递增版本；此处只做确定性的分段线性软化。
#[must_use]
pub fn sky_soft_transition(value: f32, soft_low: f32, soft_high: f32) -> f32 {
    if !value.is_finite() || soft_high < soft_low {
        return 0.0;
    }
    if value <= soft_low {
        0.0
    } else if value >= soft_high {
        1.0
    } else {
        ((value - soft_low) / (soft_high - soft_low).max(f32::EPSILON)).clamp(0.0, 1.0)
    }
}

/// 点选物体命中阈值：覆盖权重低于此值视为未命中（只点到背景）。
const OBJECT_HIT_MIN: f32 = 0.5;

/// 点选物体：在落点处按覆盖权重命中实例。
///
/// `weights` 是按实例序号给出的落点覆盖权重；返回命中实例序号。重叠时按权重降序、
/// 同权重按序号升序排列候选；`current` 为当前已选实例时，再次点同一处会循环到下一个
/// 候选（改选），到末位后回到首位。只命中背景（全部低于阈值）返回 `None`——不取最近的
/// 框、不套全部前景。纯函数，不读平台对象。
#[must_use]
pub fn hit_test_object(weights: &[f32], current: Option<usize>) -> Option<usize> {
    let mut hits: Vec<usize> = weights
        .iter()
        .enumerate()
        .filter(|(_, weight)| weight.is_finite() && **weight >= OBJECT_HIT_MIN)
        .map(|(index, _)| index)
        .collect();
    if hits.is_empty() {
        return None;
    }
    // 按权重降序、序号升序（稳定候选次序，不按画面左右猜）。
    hits.sort_by(|&a, &b| weights[b].total_cmp(&weights[a]).then_with(|| a.cmp(&b)));
    match current.and_then(|current| hits.iter().position(|&id| id == current)) {
        None => Some(hits[0]),
        Some(position) => Some(hits[(position + 1) % hits.len()]),
    }
}

/// 一张脸在 S 网格上的定位框（像素中心口径，左上原点）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl FaceBox {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.x0.is_finite()
            && self.y0.is_finite()
            && self.x1.is_finite()
            && self.y1.is_finite()
            && self.x1 > self.x0
            && self.y1 > self.y0
    }
}

/// 面部范围掩模：按脸框生成椭圆软覆盖（面廓内为 1，边缘按 feather 平滑衰减）。
/// 返回 `width*height` 个 [0,1] 样点，行序 y 外层 x 内层；脸框无效或尺寸为零返回空。
///
/// 这是**候选基础形状**，不是整人/肤色阈值/脸框矩形冒充部位：只覆盖脸框内的椭圆，
/// 发丝/眼镜等需在此基础上手工补擦或由其它识别器提供（设计 §3）。
#[must_use]
pub fn face_oval_samples(face: &FaceBox, width: u32, height: u32, feather: f32) -> Vec<f32> {
    if !face.is_valid() || width == 0 || height == 0 {
        return Vec::new();
    }
    let cx = face.x0.midpoint(face.x1);
    let cy = face.y0.midpoint(face.y1);
    let rx = (face.x1 - face.x0) * 0.5;
    let ry = (face.y1 - face.y0) * 0.5;
    if rx <= 0.0 || ry <= 0.0 {
        return Vec::new();
    }
    let feather = feather.max(0.0);
    let mut out = Vec::with_capacity((width * height) as usize);
    for gy in 0..height {
        for gx in 0..width {
            let x = (gx as f32 + 0.5) * (face.x1 - face.x0) / width as f32 + face.x0;
            let y = (gy as f32 + 0.5) * (face.y1 - face.y0) / height as f32 + face.y0;
            let r = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
            // r<=1 内满，r>1 到 1+feather 线性/平滑衰减到 0。
            let weight = if r <= 1.0 {
                1.0
            } else if feather <= 0.0 || r >= 1.0 + feather {
                0.0
            } else {
                let t = (r - 1.0) / feather;
                1.0 - t * t * (3.0 - 2.0 * t)
            };
            out.push(weight.clamp(0.0, 1.0));
        }
    }
    out
}

/// 脸↔人归属结果：唯一归属、待确认（重叠/关键点指向不一致）或没有可用人物。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceAttribution {
    /// 轮廓重叠与关键点比例都指向同一人，索引为人物覆盖在传入列表中的序号。
    Unique(usize),
    /// 两者指向不同人，或多人并列，需用户点选，不能按画面次序猜。
    Ambiguous,
    /// 没有关键点或没有可承载的人物覆盖。
    Unresolved,
}

/// 脸归属阈值：脸框内平均人物覆盖下限、关键点落在同一人内的比例下限。
/// 两者都满足且指向同一人时才自动关联（设计 §3）。
const FACE_OVERLAP_MIN: f32 = 0.5;
const LANDMARK_INSIDE_MIN: f32 = 0.6;

/// 把一张脸归属到唯一人物。
///
/// `weight(person, x, y)` 返回该人物在 S 坐标的覆盖权重 [0,1]，`people` 顺序即序号。
/// `landmarks` 是脸框内的关键点（S 坐标）。判定：脸框网格采样的平均覆盖最高者
/// 与关键点多数落入者须为同一人，且分别超过 `FACE_OVERLAP_MIN`/`LANDMARK_INSIDE_MIN`；
/// 否则返回 `Ambiguous`（交叠处/多脸/关键点偏出）留给手工确认。无脸框/无关键点/
/// 无人物返回 `Unresolved`。纯函数，不读平台对象、不分配栅格。
#[must_use]
pub fn attribute_face_to_person<F>(
    face: &FaceBox,
    landmarks: &[(f32, f32)],
    people: usize,
    weight: F,
) -> FaceAttribution
where
    F: Fn(usize, f32, f32) -> f32,
{
    if !face.is_valid() || landmarks.is_empty() || people == 0 {
        return FaceAttribution::Unresolved;
    }
    let grid = 4u32;
    let mut overlap = vec![0.0f32; people];
    let mut samples = 0u32;
    for gy in 0..grid {
        for gx in 0..grid {
            let x = face.x0 + (gx as f32 + 0.5) * (face.x1 - face.x0) / grid as f32;
            let y = face.y0 + (gy as f32 + 0.5) * (face.y1 - face.y0) / grid as f32;
            for (index, value) in overlap.iter_mut().enumerate() {
                *value += weight(index, x, y).clamp(0.0, 1.0);
            }
            samples += 1;
        }
    }
    let overlap: Vec<f32> = overlap.iter().map(|sum| *sum / samples as f32).collect();
    let best_overlap = overlap
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map_or(0, |(index, _)| index);
    if overlap[best_overlap] < FACE_OVERLAP_MIN {
        return FaceAttribution::Unresolved;
    }
    // 关键点多数落入者：对每个关键点取权重最高的人，统计票数。
    let mut votes = vec![0usize; people];
    for &(x, y) in landmarks {
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let best = (0..people)
            .max_by(|&a, &b| weight(a, x, y).total_cmp(&weight(b, x, y)))
            .unwrap_or(0);
        if weight(best, x, y) >= FACE_OVERLAP_MIN {
            votes[best] += 1;
        }
    }
    let best_vote = votes
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.cmp(b))
        .map_or(0, |(index, _)| index);
    let top_votes = votes[best_vote];
    let total: usize = votes.iter().sum();
    if best_vote != best_overlap
        || total == 0
        || (top_votes as f32) / (total as f32) < LANDMARK_INSIDE_MIN
    {
        return FaceAttribution::Ambiguous;
    }
    FaceAttribution::Unique(best_overlap)
}

/// 判定一组深度样点是否可区分远近（有效样点的 P02/P98 跨度）。
/// 近乎常量时不能应用深度范围，原蒙版仍可编辑。
#[must_use]
pub fn depth_is_distinguishable(samples: &[f32]) -> bool {
    let mut valid: Vec<f32> = samples
        .iter()
        .copied()
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
        .collect();
    if valid.len() < 2 {
        return false;
    }
    valid.sort_by(f32::total_cmp);
    let lo = valid[((valid.len() - 1) as f32 * 0.02).round() as usize];
    let hi = valid[((valid.len() - 1) as f32 * 0.98).round() as usize];
    (hi - lo).abs() >= DEPTH_MIN_SPREAD
}

#[cfg(test)]
mod tests {
    #![allow(clippy::float_cmp, clippy::assert_is_empty)]

    use super::*;

    fn rule(low: f32, high: f32, soft: f32) -> DepthBandRule {
        DepthBandRule {
            low,
            high,
            soft_low: soft,
            soft_high: soft,
        }
    }

    #[test]
    fn depth_band_full_inside_fades_outside() {
        let r = rule(0.3, 0.7, 0.1);
        assert!(r.is_usable());
        assert_eq!(r.weight(0.5), 1.0, "区间内满权重");
        assert_eq!(r.weight(0.05), 0.0, "区间外为零");
        assert_eq!(r.weight(0.95), 0.0);
        let mid = r.weight(0.275);
        assert!(mid > 0.0 && mid < 1.0, "软过渡内为部分权重");
    }

    #[test]
    fn depth_band_endpoints_are_order_independent() {
        let a = rule(0.3, 0.7, 0.1);
        let b = rule(0.7, 0.3, 0.1);
        for d in [0.1, 0.3, 0.5, 0.7, 0.9] {
            assert_eq!(a.weight(d), b.weight(d), "端点交换不改变区间");
        }
    }

    #[test]
    fn near_constant_depth_is_unusable() {
        let r = rule(0.50, 0.51, 0.01);
        assert!(!r.is_usable(), "跨度不足视为不可用");
        assert_eq!(r.weight(0.505), 0.0);
        assert!(!depth_is_distinguishable(&[0.5, 0.501, 0.499, 0.5]));
        assert!(depth_is_distinguishable(&[0.05, 0.2, 0.8, 0.95]));
    }

    #[test]
    fn invalid_depth_inputs_rejected() {
        let r = rule(0.3, 0.7, 0.1);
        assert_eq!(r.weight(f32::NAN), 0.0);
        let bad = DepthBandRule {
            low: -0.1,
            high: 0.7,
            soft_low: 0.1,
            soft_high: 0.1,
        };
        assert!(!bad.is_usable());
        let bad_soft = DepthBandRule {
            low: 0.3,
            high: 0.7,
            soft_low: -0.1,
            soft_high: 0.1,
        };
        assert!(!bad_soft.is_usable());
    }

    #[test]
    fn background_is_soft_complement_within_valid_domain() {
        assert_eq!(background_weight(0.25, true), 0.75);
        assert_eq!(background_weight(0.0, true), 1.0);
        assert_eq!(background_weight(1.0, true), 0.0);
        assert_eq!(background_weight(0.25, false), 0.0, "无效域无背景");
        assert_eq!(background_weight(f32::NAN, true), 0.0);
    }

    #[test]
    fn sky_soft_transition_is_deterministic() {
        assert_eq!(sky_soft_transition(0.1, 0.2, 0.8), 0.0);
        assert_eq!(sky_soft_transition(0.9, 0.2, 0.8), 1.0);
        assert_eq!(sky_soft_transition(0.5, 0.2, 0.8), 0.5);
        assert_eq!(sky_soft_transition(f32::NAN, 0.2, 0.8), 0.0);
        assert_eq!(sky_soft_transition(0.5, 0.8, 0.2), 0.0, "阈值倒置拒绝");
    }

    #[test]
    fn object_hit_test_cycles_overlaps_and_rejects_background() {
        // 两实例在落点都命中：按权重降序，重复点循环改选。
        let weights = [0.6, 0.9, 0.1];
        assert_eq!(super::hit_test_object(&weights, None), Some(1));
        assert_eq!(super::hit_test_object(&weights, Some(1)), Some(0));
        assert_eq!(
            super::hit_test_object(&weights, Some(0)),
            Some(1),
            "循环回首位"
        );
        // 同权重按序号升序。
        let tie = [0.8, 0.8];
        assert_eq!(super::hit_test_object(&tie, None), Some(0));
        assert_eq!(super::hit_test_object(&tie, Some(0)), Some(1));
        // 只命中背景 / 无实例 / 非有限值 → None。
        assert_eq!(super::hit_test_object(&[0.1, 0.0], None), None);
        assert_eq!(super::hit_test_object(&[], None), None);
        assert_eq!(super::hit_test_object(&[f32::NAN, 0.8], Some(1)), Some(1));
        // 当前实例已不在命中集 → 从头选。
        assert_eq!(super::hit_test_object(&weights, Some(2)), Some(1));
    }

    #[test]
    fn face_oval_is_full_inside_soft_at_edge_and_zero_outside() {
        use super::face_oval_samples;
        let face = FaceBox {
            x0: 0.0,
            y0: 0.0,
            x1: 100.0,
            y1: 100.0,
        };
        let samples = face_oval_samples(&face, 10, 10, 0.2);
        assert_eq!(samples.len(), 100);
        assert_eq!(samples[55], 1.0, "椭圆中心满覆盖");
        assert_eq!(samples[0], 0.0, "角点在椭圆外为零");
        assert!(
            samples.iter().any(|&v| v > 0.0 && v < 1.0),
            "边缘应有软过渡"
        );
        assert!(samples.iter().all(|&v| (0.0..=1.0).contains(&v)));
        // 无效脸框与零尺寸不生成样点。
        assert!(
            face_oval_samples(
                &FaceBox {
                    x0: 10.0,
                    y0: 10.0,
                    x1: 0.0,
                    y1: 0.0
                },
                10,
                10,
                0.2
            )
            .is_empty()
        );
        assert!(face_oval_samples(&face, 0, 10, 0.2).is_empty());
    }

    #[test]
    fn face_attributes_to_unique_person_when_both_signals_agree() {
        // 两人各占左右半幅；脸框与关键点都在左半。
        let face = FaceBox {
            x0: 10.0,
            y0: 10.0,
            x1: 30.0,
            y1: 34.0,
        };
        let landmarks = [(12.0, 15.0), (20.0, 20.0), (28.0, 25.0), (18.0, 30.0)];
        let weight = |person: usize, x: f32, _y: f32| -> f32 {
            match (person, x < 50.0) {
                (0, true) | (1, false) => 1.0,
                _ => 0.0,
            }
        };
        assert_eq!(
            attribute_face_to_person(&face, &landmarks, 2, weight),
            FaceAttribution::Unique(0)
        );
    }

    #[test]
    fn face_overlapping_boundary_is_ambiguous_not_guessed() {
        // 脸框跨中线：轮廓均分、关键点也各半 → 不能按画面次序猜。
        let face = FaceBox {
            x0: 30.0,
            y0: 10.0,
            x1: 70.0,
            y1: 34.0,
        };
        let landmarks = [(40.0, 15.0), (60.0, 20.0), (45.0, 25.0), (65.0, 30.0)];
        let weight = |person: usize, x: f32, _y: f32| -> f32 {
            match (person, x < 50.0) {
                (0, true) | (1, false) => 1.0,
                _ => 0.0,
            }
        };
        assert_eq!(
            attribute_face_to_person(&face, &landmarks, 2, weight),
            FaceAttribution::Ambiguous
        );
    }

    #[test]
    fn face_signals_conflict_is_ambiguous_and_empty_inputs_unresolved() {
        // 轮廓在人物 0，关键点多数在人物 1 → 两信号冲突，待确认。
        let face = FaceBox {
            x0: 10.0,
            y0: 10.0,
            x1: 30.0,
            y1: 34.0,
        };
        let landmarks = [(70.0, 15.0), (72.0, 20.0), (74.0, 25.0), (76.0, 30.0)];
        let weight = |person: usize, x: f32, _y: f32| -> f32 {
            match (person, x < 50.0) {
                (0, true) | (1, false) => 1.0,
                _ => 0.0,
            }
        };
        assert_eq!(
            attribute_face_to_person(&face, &landmarks, 2, weight),
            FaceAttribution::Ambiguous
        );
        assert_eq!(
            attribute_face_to_person(&face, &[], 2, weight),
            FaceAttribution::Unresolved
        );
        assert_eq!(
            attribute_face_to_person(&face, &landmarks, 0, weight),
            FaceAttribution::Unresolved
        );
        let bad_box = FaceBox {
            x0: 20.0,
            y0: 20.0,
            x1: 10.0,
            y1: 30.0,
        };
        assert_eq!(
            attribute_face_to_person(&bad_box, &landmarks, 2, weight),
            FaceAttribution::Unresolved
        );
    }
}

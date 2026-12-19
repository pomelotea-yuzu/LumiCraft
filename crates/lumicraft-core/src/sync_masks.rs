//! V3-14/4.1–4.3 · 逐张同步自动蒙版的纯逻辑。
//!
//! 从参考版本提取「可同步意图」：只含自动组成区种类、规则解释版本、组合顺序、
//! 边缘设置、反选与六项局部光色。**不传**覆盖轮廓、`object_id`、`person_id`、落点、
//! 深度区间规则串或任何人工笔迹——目标照片必须按自己的显影/取景重新建立范围。
//! 混合手绘、渐变、颜色/亮度范围的蒙版整体标为不适用，不能只挑主体传过去。

use crate::manual_mask::{ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment};
use crate::manual_mask_range::AutoSelectKind;
use crate::param::ParamSet;
use serde::Serialize;

/// 一个自动组成区的可同步意图：只有种类和规则解释版本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomaticIntent {
    pub selection: AutoSelectKind,
    pub rule_version: u32,
    pub blend: crate::manual_mask::BlendOp,
    pub inverted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ComponentIntent {
    /// 自动组成区：目标上按种类重新识别。
    Automatic(AutomaticIntent),
    /// 手绘/渐变/颜色或亮度范围：整张蒙版不适用，不能部分同步。
    Incompatible { reason: &'static str },
}

/// 一张蒙版的可同步意图。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskIntent {
    pub name: String,
    pub enabled: bool,
    pub components: Vec<ComponentIntent>,
    pub edge: EdgeAdjust,
    pub inverted: bool,
    pub params: ParamSet,
    /// 参考有人工补擦/边界修正/保护：目标需明确重新修边，默认跳过。
    pub needs_refine: bool,
}

impl MaskIntent {
    /// 整张蒙版是否可同步：所有启用组件都是自动组成区才可。
    #[must_use]
    pub fn applicable(&self) -> bool {
        !self.components.is_empty()
            && self
                .components
                .iter()
                .all(|c| matches!(c, ComponentIntent::Automatic(_)))
    }
}

/// 从参考蒙版提取可同步意图，明确丢掉所有轮廓/坐标/人物编号/笔迹。
#[must_use]
pub fn extract_mask_intent(mask: &ManualMask) -> MaskIntent {
    let components = mask
        .components
        .iter()
        .filter(|c| c.enabled)
        .map(|c| match &c.geometry {
            ComponentGeometry::Automatic {
                selection,
                rule_version,
                ..
            } => ComponentIntent::Automatic(AutomaticIntent {
                selection: *selection,
                rule_version: *rule_version,
                blend: c.blend,
                inverted: c.inverted,
            }),
            ComponentGeometry::Linear { .. } => ComponentIntent::Incompatible { reason: "linear" },
            ComponentGeometry::Radial { .. } => ComponentIntent::Incompatible { reason: "radial" },
            ComponentGeometry::Lasso { .. } => ComponentIntent::Incompatible { reason: "lasso" },
            ComponentGeometry::Brush { .. } => ComponentIntent::Incompatible { reason: "brush" },
            ComponentGeometry::ColorRange { .. } => ComponentIntent::Incompatible {
                reason: "color_range",
            },
            ComponentGeometry::LuminanceRange { .. } => ComponentIntent::Incompatible {
                reason: "luminance_range",
            },
        })
        .collect();
    MaskIntent {
        name: mask.name.clone(),
        enabled: mask.enabled,
        components,
        edge: mask.edge,
        inverted: mask.inverted,
        params: mask.params.clone(),
        needs_refine: !mask.refine.is_empty()
            || mask.boundary.is_some()
            || mask.protection.is_some(),
    }
}

/// 把参考意图的参数/边缘/反选套用到目标段里**同种类**的自动蒙版。
///
/// 只写 `params`/`edge`/`inverted`——目标蒙版的 ID、名称、组件 `object_id`、
/// `refine`、`boundary`、`protection` 全部保留（审阅 R3：不覆盖目标自己的修边与保护）。
/// 找不到同类自动组件时返回 `false`（目标须先在本片建立该范围，不能凭空造空蒙版）。
#[must_use]
pub fn apply_mask_params_to_segment(segment: &mut ManualMaskSegment, intent: &MaskIntent) -> bool {
    let selection = intent.components.iter().find_map(|c| match c {
        ComponentIntent::Automatic(ai) => Some(ai.selection),
        ComponentIntent::Incompatible { .. } => None,
    });
    let Some(selection) = selection else {
        return false;
    };
    // FIX09 T06：先按稳定 ID 收集同类目标蒙版（设计 §4.4）。恰好一张才套参数；
    // 两张以上属冲突，默认跳过一张都不改——修复前会盲目把所有同类都覆盖成参考值。
    let matching: Vec<u32> = segment
        .masks
        .iter()
        .filter(|mask| {
            mask.enabled
                && mask.components.iter().any(|c| {
                    c.enabled
                        && matches!(
                            &c.geometry,
                            ComponentGeometry::Automatic { selection: s, .. } if *s == selection
                        )
                })
        })
        .map(|mask| mask.id)
        .collect();
    if matching.len() != 1 {
        return false;
    }
    let target_id = matching[0];
    let mut applied = false;
    for mask in &mut segment.masks {
        if mask.id != target_id {
            continue;
        }
        mask.params = intent.params.clone();
        mask.edge = intent.edge;
        mask.inverted = intent.inverted;
        applied = true;
    }
    applied
}

/// 从参考段提取所有启用的自动蒙版意图（停用的不参与同步）。
#[must_use]
pub fn extract_segment_intents(segment: Option<&ManualMaskSegment>) -> Vec<MaskIntent> {
    segment
        .into_iter()
        .flat_map(|s| {
            s.masks
                .iter()
                .filter(|m| m.enabled)
                .map(extract_mask_intent)
        })
        // 无有效自动组件的蒙版没有可在目标重建的范围，跳过。
        .filter(|intent| !intent.components.is_empty())
        .collect()
}

/// 只提取参考段中指定 ID 的蒙版意图（ID 是参考版本内的稳定蒙版号）。
#[must_use]
pub fn extract_selected_intents(
    segment: Option<&ManualMaskSegment>,
    ids: &[u32],
) -> Vec<MaskIntent> {
    let wanted: std::collections::HashSet<u32> = ids.iter().copied().collect();
    segment
        .into_iter()
        .flat_map(|s| {
            s.masks
                .iter()
                .filter(|m| m.enabled && wanted.contains(&m.id))
                .map(extract_mask_intent)
        })
        .filter(|intent| !intent.components.is_empty())
        .collect()
}

/// 目标决策。默认跳过冲突；只有明确选中替换/另建版本才改变。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "decision", content = "detail")]
pub enum MaskDecision {
    /// 目标无同类蒙版：新增。
    Add,
    /// 目标已有同类蒙版：默认跳过，不自动替换。
    SkipConflict,
    /// 用户明确选择替换（保留目标 ID/修边/保护/引用）。
    Replace,
    /// 用户明确选择另建版本。
    NewVersion,
    /// 参考含混合手绘/需重新修边且未确认：整张跳过。
    Inapplicable(&'static str),
}

/// 逐张决策：参考意图 + 目标是否已有同类自动蒙版 + 用户明确选择。
#[must_use]
pub fn plan_mask_sync(
    intent: &MaskIntent,
    target_has_same_kind: bool,
    explicit_replace: bool,
    explicit_new_version: bool,
) -> MaskDecision {
    if !intent.applicable() {
        return MaskDecision::Inapplicable("mixed_components");
    }
    if intent.needs_refine {
        return MaskDecision::Inapplicable("needs_refine");
    }
    if explicit_new_version {
        return MaskDecision::NewVersion;
    }
    if explicit_replace {
        return MaskDecision::Replace;
    }
    if target_has_same_kind {
        MaskDecision::SkipConflict
    } else {
        MaskDecision::Add
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manual_mask::{EdgeAdjust, MaskComponent};
    use crate::param::{ParamValue, SourceKind, spec_for_str};

    fn auto_mask(id: u32, selection: AutoSelectKind) -> ManualMask {
        let spec = spec_for_str("exposure.ev").unwrap();
        let mut params = ParamSet::new();
        let _ = params.insert(&spec.key, ParamValue::F32(0.5), SourceKind::Ordinary);
        ManualMask {
            id,
            name: format!("蒙版 {id}"),
            enabled: true,
            components: vec![MaskComponent {
                id: 1,
                enabled: true,
                blend: crate::manual_mask::BlendOp::Add,
                inverted: false,
                geometry: ComponentGeometry::Automatic {
                    object_id: "auto-secret-object".to_string(),
                    develop_prefix: "dev".to_string(),
                    selection,
                    person_id: "person-secret".to_string(),
                    rule: "point:123,456".to_string(),
                    rule_version: 3,
                },
            }],
            edge: EdgeAdjust {
                inset: 0,
                smooth: 0,
                feather: 0,
            },
            refine: Vec::new(),
            inverted: false,
            params,
            boundary: None,
            protection: None,
        }
    }

    #[test]
    fn extract_drops_object_person_rule_and_point() {
        let mask = auto_mask(1, AutoSelectKind::Sky);
        let intent = extract_mask_intent(&mask);
        assert!(intent.applicable());
        let ser = serde_json::to_string(&intent).unwrap();
        assert!(!ser.contains("auto-secret-object"), "不传 object_id");
        assert!(!ser.contains("person-secret"), "不传人物编号");
        assert!(!ser.contains("point:123"), "不传落点/规则串");
        assert!(ser.contains("sky"), "只传种类");
        assert!(ser.contains("\"ruleVersion\":3"), "传规则解释版本");
        // 六项局部光色随意图走。
        assert!(ser.contains("exposure.ev"));
    }

    #[test]
    fn mixed_and_refine_masks_are_inapplicable_and_default_skips_conflict() {
        let mut mixed = auto_mask(1, AutoSelectKind::Subject);
        mixed.components.push(MaskComponent {
            id: 2,
            enabled: true,
            blend: crate::manual_mask::BlendOp::Subtract,
            inverted: false,
            geometry: ComponentGeometry::Lasso {
                points: vec![],
                feather: 0.5,
            },
        });
        let intent = extract_mask_intent(&mixed);
        assert!(!intent.applicable());
        assert_eq!(
            plan_mask_sync(&intent, false, false, false),
            MaskDecision::Inapplicable("mixed_components")
        );

        let mut refined = auto_mask(1, AutoSelectKind::Face);
        refined.boundary = Some(crate::manual_mask::AutoCoverRef {
            object_id: "bd".to_string(),
            develop_prefix: "dev".to_string(),
        });
        let intent = extract_mask_intent(&refined);
        assert!(intent.needs_refine);
        assert_eq!(
            plan_mask_sync(&intent, false, false, false),
            MaskDecision::Inapplicable("needs_refine")
        );

        let clean = extract_mask_intent(&auto_mask(1, AutoSelectKind::Background));
        assert_eq!(
            plan_mask_sync(&clean, false, false, false),
            MaskDecision::Add
        );
        assert_eq!(
            plan_mask_sync(&clean, true, false, false),
            MaskDecision::SkipConflict
        );
        assert_eq!(
            plan_mask_sync(&clean, true, true, false),
            MaskDecision::Replace
        );
        assert_eq!(
            plan_mask_sync(&clean, true, false, true),
            MaskDecision::NewVersion
        );
    }

    #[test]
    fn apply_mask_params_keeps_target_object_refine_and_protection() {
        let mut target = auto_mask(9, AutoSelectKind::Sky);
        // 目标自己的对象/修边/保护必须保留。
        if let ComponentGeometry::Automatic { object_id, .. } = &mut target.components[0].geometry {
            *object_id = "target-sky-object".to_string();
        }
        target.refine.push(crate::BrushStroke {
            erase: false,
            radius: 4.0,
            feather: 0.1,
            paths: vec![vec![crate::GradientEnd { x: 1.0, y: 1.0 }]],
        });
        target.protection = Some(crate::manual_mask::AutoCoverRef {
            object_id: "target-protect".to_string(),
            develop_prefix: "dev".to_string(),
        });
        let intent = extract_mask_intent(&auto_mask(1, AutoSelectKind::Sky));
        let mut seg = ManualMaskSegment {
            version: crate::manual_mask::MANUAL_MASK_SEGMENT_VERSION,
            masks: vec![target],
        };
        assert!(apply_mask_params_to_segment(&mut seg, &intent));
        let kept = &seg.masks[0];
        assert_eq!(kept.id, 9, "目标蒙版 ID 保留");
        assert_eq!(kept.refine.len(), 1, "目标修边保留");
        assert_eq!(
            kept.protection.as_ref().unwrap().object_id,
            "target-protect",
            "目标保护保留"
        );
        assert!(
            matches!(
                &kept.components[0].geometry,
                ComponentGeometry::Automatic { object_id, .. } if object_id == "target-sky-object"
            ),
            "目标范围对象引用保留"
        );
        // 无同类自动组件时不改段。
        let foreign = extract_mask_intent(&auto_mask(2, AutoSelectKind::Body));
        assert!(!apply_mask_params_to_segment(&mut seg, &foreign));
    }

    #[test]
    fn conflicting_duplicate_masks_are_left_untouched_by_default() {
        // FIX09 T06：目标有两张同类（sky）自动蒙版 = 冲突。默认跳过，一张都不改；
        // 不能像修复前那样把两张的参数都覆盖成参考值。
        let mut first = auto_mask(9, AutoSelectKind::Sky);
        let mut second = auto_mask(10, AutoSelectKind::Sky);
        // 目标各自保留不同的原参数。
        let spec = spec_for_str("exposure.ev").unwrap();
        first.params = ParamSet::new();
        let _ = first
            .params
            .insert(&spec.key, ParamValue::F32(-1.0), SourceKind::Ordinary);
        second.params = ParamSet::new();
        let _ = second
            .params
            .insert(&spec.key, ParamValue::F32(0.25), SourceKind::Ordinary);

        let intent = extract_mask_intent(&auto_mask(1, AutoSelectKind::Sky));
        let mut seg = ManualMaskSegment {
            version: crate::manual_mask::MANUAL_MASK_SEGMENT_VERSION,
            masks: vec![first, second],
        };
        let applied = apply_mask_params_to_segment(&mut seg, &intent);
        assert!(!applied, "同类蒙版冲突应默认跳过，不写入");
        assert_eq!(seg.masks[0].param("exposure.ev"), -1.0, "第一张保持原参数");
        assert_eq!(seg.masks[1].param("exposure.ev"), 0.25, "第二张保持原参数");
    }

    #[test]
    fn single_same_kind_mask_still_receives_params() {
        // 无冲突（只有一张同类）时仍套参数，保持既有行为。
        let mut target = auto_mask(9, AutoSelectKind::Sky);
        target.params = ParamSet::new();
        let intent = extract_mask_intent(&auto_mask(1, AutoSelectKind::Sky));
        let mut seg = ManualMaskSegment {
            version: crate::manual_mask::MANUAL_MASK_SEGMENT_VERSION,
            masks: vec![target],
        };
        assert!(apply_mask_params_to_segment(&mut seg, &intent));
        assert_eq!(seg.masks[0].param("exposure.ev"), 0.5, "单张同类应套参数");
    }

    #[test]
    fn disabled_components_and_masks_are_not_synced() {
        let mut mask = auto_mask(1, AutoSelectKind::Object);
        mask.components[0].enabled = false;
        assert_eq!(
            extract_mask_intent(&mask).components,
            Vec::<ComponentIntent>::new()
        );
        let seg = ManualMaskSegment {
            version: crate::manual_mask::MANUAL_MASK_SEGMENT_VERSION,
            masks: vec![mask],
        };
        assert_eq!(
            extract_segment_intents(Some(&seg)),
            Vec::<MaskIntent>::new()
        );
    }
}

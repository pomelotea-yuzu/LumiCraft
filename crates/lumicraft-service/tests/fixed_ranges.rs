//! V3-11 / V4-16 · 固定颜色／亮度范围：真实取色、规则校验、候选身份与事务化采用。
//!
//! 锁定：取色读显影底图线性工作 RGB 并判定近灰；候选绑定源、激活、基线修订、目标
//! 组成区与请求代次；采用在同一事务写入对象、修订与历史，失败保留上一完整修订，
//! 重开可撤销；大图按可存上限缩格并回报精度。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::assert_is_empty,
    clippy::implicit_clone,
    clippy::semicolon_if_nothing_returned,
    clippy::too_many_lines,
    reason = "服务集成测试，panic 即取证失败；合成夹具坐标乘积已落在 u8 范围内"
)]

use std::path::PathBuf;

use image::{DynamicImage, ImageBuffer, Rgba};
use lumicraft_core::{
    BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
};
use lumicraft_service::manual_mask_range::{
    RangeCandidateRequest, RangeConfirmRequest, RangeRuleWire,
};
use lumicraft_service::{ConfirmContext, EditorService, ParamValue, ServiceError};

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(std::time::Duration::from_secs(5)));
    assert!(
        !service.has_unsaved_edits(),
        "基线修订应在采用前完成保存，避免采用与后台保存竞态"
    );
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v311-range-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(path: &std::path::Path) {
    let raw = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(16, 16, |x, y| {
        Rgba([(x * 16) as u8, (y * 16) as u8, 128, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

/// 30×10：左红、中蓝、右灰三段色块，用于真实取样与覆盖对比。
fn color_png(path: &std::path::Path) {
    let raw = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(30, 10, |x, _| {
        if x < 10 {
            Rgba([220, 30, 30, 255])
        } else if x < 20 {
            Rgba([30, 60, 220, 255])
        } else {
            Rgba([128, 128, 128, 255])
        }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn empty_mask_segment() -> ManualMaskSegment {
    ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "取样天空".to_string(),
        enabled: true,
        components: Vec::new(),
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }])
}

fn mask_with_two_ranges() -> ManualMaskSegment {
    let component = |id: u32, object: &str| MaskComponent {
        id,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::ColorRange {
            object_id: object.to_string(),
            develop_prefix: "dev".to_string(),
            recipe: None,
        },
    };
    ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "两段范围".to_string(),
        enabled: true,
        components: vec![component(1, "legacy-a"), component(2, "legacy-b")],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }])
}

fn color_rule() -> RangeRuleWire {
    RangeRuleWire::Color {
        sample_rgb: [0.1, 0.2, 0.9],
        hue_width: 30.0,
        softness: 10.0,
        chroma_gate: true,
    }
}

fn luma_rule() -> RangeRuleWire {
    RangeRuleWire::Luminance {
        low: 0.2,
        high: 0.8,
        soft_low: 0.1,
        soft_high: 0.1,
    }
}

#[test]
fn sample_color_reads_linear_rgb_and_flags_near_gray() {
    let dir = temp_dir("sample");
    let src = dir.join("photo.png");
    color_png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);

    let red = service.sample_range_color_at(4, 4).unwrap();
    let blue = service.sample_range_color_at(14, 4).unwrap();
    let gray = service.sample_range_color_at(24, 4).unwrap();
    assert!(!red.near_gray && !blue.near_gray, "红蓝样本不应判近灰");
    assert!(gray.near_gray, "灰色样本应判近灰并提示换点或亮度");
    assert!(red.sample_rgb[0] > red.sample_rgb[2], "红区线性样本应偏红");
    assert!(
        blue.sample_rgb[2] > blue.sample_rgb[0],
        "蓝区线性样本应偏蓝"
    );
    let diff = (red.sample_rgb[0] - blue.sample_rgb[0]).abs();
    assert!(diff > 0.2, "红蓝样本应有明显差异: {diff}");
    assert_eq!(red.source_size, (30, 10));
    // 显示色样与线性样本同源。
    assert!(red.display_rgb[0] > red.display_rgb[2]);
    assert_eq!(gray.display_rgb[0], gray.display_rgb[1]);

    assert!(
        matches!(
            service.sample_range_color_at(99, 0),
            Err(ServiceError::Fault("range.sample_outside"))
        ),
        "越界点不可取样"
    );
}

#[test]
fn ordinary_range_base_ignores_exposure_change() {
    let dir = temp_dir("ev-base");
    let src = dir.join("photo.png");
    color_png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    let before = service.sample_range_color_at(4, 4).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.5))
        .unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    let after = service.sample_range_color_at(4, 4).unwrap();
    assert_eq!(
        before.sample_rgb, after.sample_rgb,
        "普通图取样固定走 0 EV 显影底图，不随曝光变化"
    );
}

#[test]
fn candidate_rejects_invalid_rules_and_bad_targets() {
    let dir = temp_dir("invalid");
    let src = dir.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);

    let activation = service.activation_id();
    let revision = service.committed().unwrap().revision;
    let request = |rule| RangeCandidateRequest {
        request_id: "req-1".to_string(),
        activation,
        revision,
        mask_id: 1,
        component_id: None,
        rule,
        sample: Some([3.0, 3.0]),
    };
    assert!(matches!(
        service.request_range_candidate(request(RangeRuleWire::Luminance {
            low: 0.8,
            high: 0.2,
            soft_low: 0.1,
            soft_high: 0.1,
        })),
        Err(ServiceError::Fault("range.rule_range"))
    ));
    assert!(matches!(
        service.request_range_candidate(request(RangeRuleWire::Luminance {
            low: 0.1,
            high: 0.5,
            soft_low: -0.1,
            soft_high: 0.1,
        })),
        Err(ServiceError::Fault("range.rule_range"))
    ));
    assert!(matches!(
        service.request_range_candidate(request(RangeRuleWire::Color {
            sample_rgb: [0.5, 0.5, 0.5],
            hue_width: 181.0,
            softness: 0.0,
            chroma_gate: true,
        })),
        Err(ServiceError::Fault("range.rule_range"))
    ));
    // 目标蒙版不存在：拒绝。
    assert!(matches!(
        service.request_range_candidate(request(luma_rule())),
        Err(ServiceError::Fault("range.target_missing"))
    ));

    service
        .set_manual_masks(Some(empty_mask_segment()))
        .unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    let revision = service.committed().unwrap().revision;
    // 目标组成区不存在：拒绝。
    assert!(matches!(
        service.request_range_candidate(RangeCandidateRequest {
            request_id: "req-2".to_string(),
            activation,
            revision,
            mask_id: 1,
            component_id: Some(9),
            rule: luma_rule(),
            sample: None,
        })
    .map_err(|e| e.stable_code()),
    Err(code) if code.contains("target_missing")));
    // 颜色规则缺取样点：拒绝。
    assert!(matches!(
        service.request_range_candidate(RangeCandidateRequest {
            request_id: "req-3".to_string(),
            activation,
            revision,
            mask_id: 1,
            component_id: None,
            rule: color_rule(),
            sample: None,
        }),
        Err(ServiceError::Fault("range.sample_missing"))
    ));
}

#[test]
fn checked_confirm_validates_context_before_adopting_range() {
    let dir = temp_dir("checked-context");
    let src = dir.join("photo.png");
    color_png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    let _ = service.commit().unwrap();
    settle_saves(&service);
    service
        .set_manual_masks(Some(empty_mask_segment()))
        .unwrap();
    let base = service.commit().unwrap();
    settle_saves(&service);
    let activation = service.activation_id();
    let candidate = service
        .request_range_candidate(RangeCandidateRequest {
            request_id: "ctx-1".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: None,
            rule: color_rule(),
            sample: Some([4.0, 4.0]),
        })
        .unwrap();
    assert_eq!(candidate.mask_id, 1);
    let variant = service.variant_info().expect("保存后应有版本身份");
    let ctx = ConfirmContext {
        activation: Some(activation),
        revision: Some(base.revision),
        variant_id: Some(variant.variant_id.clone()),
        revision_token: Some(variant.revision_token.clone()),
        ..ConfirmContext::default()
    };
    let request = RangeConfirmRequest {
        request_id: "ctx-1".to_string(),
        activation,
        revision: base.revision,
        mask_id: 1,
        component_id: None,
    };

    let mut wrong = ctx.clone();
    wrong.revision_token = Some("stale-token".into());
    let refused = service
        .confirm_range_candidate_checked(request.clone(), &wrong)
        .unwrap_err();
    assert_eq!(refused.stable_code(), "service.stale.revision_token");
    assert_eq!(service.revision(), Some(base.revision), "拒绝不得改确认头");

    let mut wrong = ctx.clone();
    wrong.activation = Some(activation + 1);
    let refused = service
        .confirm_range_candidate_checked(request.clone(), &wrong)
        .unwrap_err();
    assert_eq!(refused.stable_code(), "service.stale.activation");

    let adopted = service
        .confirm_range_candidate_checked(request.clone(), &ctx)
        .unwrap();
    assert_eq!(adopted.revision, base.revision + 1);
    assert_eq!(adopted.content_id, candidate.content_id);
    let replay = service
        .confirm_range_candidate_checked(request.clone(), &ctx)
        .unwrap();
    assert_eq!(replay, adopted, "重复确认按原请求回放同一结算");
    assert_eq!(
        service.undo_depth(),
        2,
        "原基线一步加采用一步，重复不回放历史"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn fixed_range_adopt_writes_object_revision_history_and_reopens() {
    let dir = temp_dir("adopt");
    let src = dir.join("photo.png");
    color_png(&src);
    let ws = dir.join("workspace");

    let (stored_object_id, imaging_with_range) = {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        let before = service.commit().unwrap();
        settle_saves(&service);
        service
            .set_manual_masks(Some(empty_mask_segment()))
            .unwrap();
        let base = service.commit().unwrap();
        settle_saves(&service);
        assert_eq!(base.revision, 1);
        let activation = service.activation_id();
        let undo_before = service.undo_depth();

        let candidate = service
            .request_range_candidate(RangeCandidateRequest {
                request_id: "adopt-1".to_string(),
                activation,
                revision: base.revision,
                mask_id: 1,
                component_id: None,
                rule: color_rule(),
                sample: Some([4.0, 4.0]),
            })
            .unwrap();
        assert!(!candidate.content_id.is_empty());
        assert_eq!(candidate.mask_id, 1);
        assert_eq!(candidate.component_id, None);

        // 一次事务采用：对象、新修订与历史同步落库。
        let confirm = service
            .confirm_range_candidate(RangeConfirmRequest {
                request_id: "adopt-1".to_string(),
                activation,
                revision: base.revision,
                mask_id: 1,
                component_id: None,
            })
            .unwrap();
        assert!(confirm.object_id.starts_with("range-"));
        assert_eq!(confirm.content_id, candidate.content_id);
        assert_eq!(confirm.revision, 2);
        assert_eq!(confirm.component_id, 1);
        // 丢回执按原请求查询返回同一结算。
        let queried = service
            .query_range_adopt("adopt-1", Some(activation))
            .expect("可按原请求查回");
        assert_eq!(queried, confirm);

        let snap = service.committed().unwrap();
        assert_eq!(snap.revision, 2);
        assert_eq!(
            service.undo_depth(),
            undo_before + 1,
            "采用只写一步且可撤销"
        );
        assert_ne!(snap.imaging_id(), before.imaging_id(), "范围应进入成像身份");
        let doc = service.document().unwrap();
        let geometry = &doc.manual_masks.as_ref().unwrap().masks[0].components[0].geometry;
        match geometry {
            ComponentGeometry::ColorRange {
                object_id,
                recipe: Some(recipe),
                ..
            } => {
                assert_eq!(object_id, &confirm.object_id);
                assert_eq!(
                    recipe.rule_version(),
                    lumicraft_core::COLOR_RANGE_RULE_VERSION
                );
            }
            other => panic!("应写入带规则的固定颜色范围: {other:?}"),
        }
        let result = (confirm.object_id, snap.imaging_id().to_string());
        service.close_archive().unwrap();
        result
    };

    // 重开：范围引用、规则与历史仍在；改显影后范围引用仍可用；撤销可回上一步。
    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        let doc = service.document().unwrap();
        let geometry = &doc.manual_masks.as_ref().unwrap().masks[0].components[0].geometry;
        match geometry {
            ComponentGeometry::ColorRange {
                object_id,
                recipe: Some(_),
                ..
            } => assert_eq!(object_id, &stored_object_id, "重开后范围引用与规则应保持"),
            other => panic!("重开后组件应仍是带规则的固定范围: {other:?}"),
        }
        assert!(service.undo_depth() >= 1, "重开后历史仍可撤销");
        service.undo().unwrap();
        let after_undo = service.document().unwrap();
        assert!(
            after_undo.manual_masks.as_ref().unwrap().masks[0]
                .components
                .is_empty(),
            "撤销应恢复旧覆盖（无该组件）"
        );
        service.redo().unwrap();
        // 改曝光后范围引用与成像变化仍正常。
        service
            .set_param("exposure.ev", ParamValue::F32(0.5))
            .unwrap();
        let snap = service.commit().unwrap();
        settle_saves(&service);
        assert_ne!(
            snap.imaging_id(),
            imaging_with_range,
            "改显影应改变成像身份"
        );
        let doc2 = service.document().unwrap();
        let geometry2 = &doc2.manual_masks.as_ref().unwrap().masks[0].components[0].geometry;
        match geometry2 {
            ComponentGeometry::ColorRange { object_id, .. } => {
                assert_eq!(object_id, &stored_object_id, "改显影后范围引用仍在")
            }
            _ => panic!("范围组件类型应保持颜色范围"),
        }
        service.close_archive().unwrap();
    }
}

#[test]
fn confirm_without_candidate_or_stale_baseline_is_rejected() {
    let dir = temp_dir("no-candidate");
    let src = dir.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    service
        .set_manual_masks(Some(empty_mask_segment()))
        .unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    let activation = service.activation_id();
    let revision = service.committed().unwrap().revision;
    let result = service.confirm_range_candidate(RangeConfirmRequest {
        request_id: "missing".to_string(),
        activation,
        revision,
        mask_id: 1,
        component_id: None,
    });
    assert!(
        matches!(result, Err(ServiceError::Stale(_))),
        "无候选时确认应受阻: {result:?}"
    );

    // 基线变化使候选失效：请求后提交其它编辑再采用被拒，旧修订保留。
    service
        .request_range_candidate(RangeCandidateRequest {
            request_id: "stale-1".to_string(),
            activation,
            revision,
            mask_id: 1,
            component_id: None,
            rule: luma_rule(),
            sample: None,
        })
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.25))
        .unwrap();
    let next = service.commit().unwrap();
    settle_saves(&service);
    let refused = service.confirm_range_candidate(RangeConfirmRequest {
        request_id: "stale-1".to_string(),
        activation,
        revision,
        mask_id: 1,
        component_id: None,
    });
    assert!(
        matches!(refused, Err(ServiceError::Stale(_))),
        "基线变化须拒收: {refused:?}"
    );
    assert_eq!(service.committed().unwrap().revision, next.revision);
    assert!(
        service
            .document()
            .unwrap()
            .manual_masks
            .as_ref()
            .unwrap()
            .masks[0]
            .components
            .is_empty(),
        "失败采用不得写入组件"
    );
}

#[test]
fn wrong_order_requests_only_replace_targeted_component() {
    let dir = temp_dir("out-of-order");
    let src = dir.join("photo.png");
    color_png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    service
        .set_manual_masks(Some(mask_with_two_ranges()))
        .unwrap();
    let base = service.commit().unwrap();
    settle_saves(&service);
    let activation = service.activation_id();

    // 两个候选错序发出（目标都是第二个组成区）：只保留最新一份，旧代次取消精确作废。
    let first = service
        .request_range_candidate(RangeCandidateRequest {
            request_id: "o-1".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: Some(2),
            rule: RangeRuleWire::Color {
                sample_rgb: [0.9, 0.1, 0.1],
                hue_width: 25.0,
                softness: 5.0,
                chroma_gate: true,
            },
            sample: Some([4.0, 4.0]),
        })
        .unwrap();
    assert_eq!(first.component_id, Some(2));
    let second = service
        .request_range_candidate(RangeCandidateRequest {
            request_id: "o-2".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: Some(2),
            rule: color_rule(),
            sample: Some([14.0, 4.0]),
        })
        .unwrap();
    assert_eq!(second.width, 30);
    // 旧请求号的取消不影响新候选。
    assert!(!service.cancel_range_candidate(Some("o-1"), None).unwrap());
    assert!(service.range_candidate_preview(Some("o-2")).is_some());
    assert!(
        service.range_candidate_preview(Some("o-1")).is_none(),
        "旧代次不得读新候选预览"
    );
    // 用旧请求号确认被拒。
    assert!(matches!(
        service.confirm_range_candidate(RangeConfirmRequest {
            request_id: "o-1".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: Some(2),
        }),
        Err(ServiceError::Stale(_))
    ));
    let confirmed = service
        .confirm_range_candidate(RangeConfirmRequest {
            request_id: "o-2".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: Some(2),
        })
        .unwrap();
    assert_eq!(confirmed.component_id, 2);
    let doc = service.document().unwrap();
    let components = &doc.manual_masks.as_ref().unwrap().masks[0].components;
    assert_eq!(components.len(), 2, "只替换目标组成区，不新增");
    assert_eq!(components[0].id, 1);
    match &components[0].geometry {
        ComponentGeometry::ColorRange { object_id, .. } => {
            assert_eq!(object_id, "legacy-a", "另一组成区保持原样")
        }
        other => panic!("第一组成区应保持不变: {other:?}"),
    }
    assert_eq!(components[1].id, 2);
    assert!(matches!(
        &components[1].geometry,
        ComponentGeometry::ColorRange {
            recipe: Some(_),
            ..
        }
    ));
}

#[test]
fn candidate_preview_readable_then_cleared_and_cancel_clears() {
    let dir = temp_dir("preview");
    let src = dir.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    service
        .set_manual_masks(Some(empty_mask_segment()))
        .unwrap();
    let base = service.commit().unwrap();
    settle_saves(&service);
    let activation = service.activation_id();

    assert!(
        service.range_candidate_preview(None).is_none(),
        "无候选时无预览"
    );
    service
        .request_range_candidate(RangeCandidateRequest {
            request_id: "prev-1".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: None,
            rule: color_rule(),
            sample: Some([2.0, 2.0]),
        })
        .unwrap();
    let preview = service
        .range_candidate_preview(Some("prev-1"))
        .expect("候选应有预览");
    assert_eq!(preview.request_id, "prev-1");
    assert!(preview.width > 0 && preview.height > 0);
    assert_eq!(
        preview.rgba.len(),
        (preview.width * preview.height) as usize * 4
    );
    assert!(preview.rect_x1 > preview.rect_x0 && preview.rect_y1 > preview.rect_y0);

    assert!(
        service
            .cancel_range_candidate(Some("prev-1"), None)
            .unwrap()
    );
    assert!(
        service.range_candidate_preview(None).is_none(),
        "取消后候选与预览清空"
    );

    service
        .request_range_candidate(RangeCandidateRequest {
            request_id: "prev-2".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: None,
            rule: luma_rule(),
            sample: None,
        })
        .unwrap();
    service
        .confirm_range_candidate(RangeConfirmRequest {
            request_id: "prev-2".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: None,
        })
        .unwrap();
    assert!(
        service.range_candidate_preview(None).is_none(),
        "确认后候选槽清空，预览也应清空"
    );
}

#[test]
fn large_image_candidate_uses_bounded_grid_and_reports_precision() {
    let dir = temp_dir("large");
    let src = dir.join("photo.png");
    // 1900×1200 = 2,280,000 > 2,097,152 上限，触发按源比例缩格。
    let raw = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(1900, 1200, |x, y| {
        let v = if x < 950 { 40u8 } else { 200u8 };
        let _ = y;
        Rgba([v, v, v, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&src, out.into_inner()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    service
        .set_manual_masks(Some(empty_mask_segment()))
        .unwrap();
    let base = service.commit().unwrap();
    settle_saves(&service);
    let activation = service.activation_id();

    let candidate = service
        .request_range_candidate(RangeCandidateRequest {
            request_id: "large-1".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: None,
            rule: luma_rule(),
            sample: None,
        })
        .unwrap();
    assert!(candidate.reduced, "超上限大图应标明使用有界覆盖格");
    assert_eq!(candidate.source_size, (1900, 1200));
    assert!(
        u64::from(candidate.width) * u64::from(candidate.height)
            <= lumicraft_core::RANGE_MAX_SAMPLES,
        "覆盖格不得超过可存上限"
    );
    let confirmed = service
        .confirm_range_candidate(RangeConfirmRequest {
            request_id: "large-1".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: None,
        })
        .unwrap();
    assert_eq!(confirmed.revision, base.revision + 1);
    let doc = service.document().unwrap();
    let geometry = &doc.manual_masks.as_ref().unwrap().masks[0].components[0].geometry;
    assert!(matches!(
        geometry,
        ComponentGeometry::LuminanceRange {
            recipe: Some(_),
            ..
        }
    ));
}

//! V4-16 · 局部选择与修复服务回归：旧圆点原位转换、有界找源、保护迁移、
//! 呈现帧对齐覆盖视图与文档版本接入。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::implicit_clone,
    clippy::semicolon_if_nothing_returned,
    clippy::too_many_lines,
    reason = "服务集成测试，panic 即取证失败；合成夹具坐标在 u8 范围内"
)]

use std::path::PathBuf;

use image::{DynamicImage, ImageBuffer, Rgba};
use lumicraft_core::{
    BlendOp, ComponentGeometry, CoverageRefine, EdgeAdjust, GradientEnd, ManualMask,
    ManualMaskSegment, MaskComponent, ParamSet, RepairEntry, RepairKind, RepairShape, RepairSpot,
    SampledRepair, SourceMode,
};
use lumicraft_service::EditPatch;
use lumicraft_service::mask_overlay::MaskOverlayViewSpec;
use lumicraft_service::sampled_repair::{
    LegacyRepairConvertRequest, RepairProtectionBakeRequest, RepairSourceRequest,
};
use lumicraft_service::{EditorService, ServiceError};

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
    let dir = std::env::temp_dir().join(format!("lc-v416-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_png(
    path: &std::path::Path,
    width: u32,
    height: u32,
    pixel: impl Fn(u32, u32) -> Rgba<u8>,
) {
    let raw = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(width, height, pixel);
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn textured_png(path: &std::path::Path) {
    write_png(path, 64, 48, |x, y| {
        let v = (x * 4 + y * 3) as u8;
        Rgba([v.wrapping_add(40), v.wrapping_mul(2), 255 - v, 255])
    });
}

fn test_mask_segment() -> ManualMaskSegment {
    ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "左半".to_string(),
        enabled: true,
        components: vec![MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Linear {
                start: GradientEnd { x: 0.0, y: 10.0 },
                end: GradientEnd { x: 40.0, y: 10.0 },
            },
        }],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }])
}

fn commit_patches(service: &EditorService, patches: &[EditPatch]) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, patches).unwrap();
    service.draft_commit(token).unwrap();
}

#[test]
fn legacy_repair_source_conversion_is_in_place_and_undoable() {
    let dir = temp_dir("legacy");
    let src = dir.join("photo.png");
    textured_png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    let spot_a = RepairSpot {
        id: 1,
        center: GradientEnd { x: 10.5, y: 10.5 },
        radius: 6,
    };
    let spot_b = RepairSpot {
        id: 2,
        center: GradientEnd { x: 30.5, y: 20.5 },
        radius: 8,
    };
    commit_patches(
        &service,
        &[EditPatch::RepairSpot(spot_a), EditPatch::RepairSpot(spot_b)],
    );
    let base = service.committed().unwrap();
    let activation = service.activation_id();
    assert_eq!(service.document().unwrap().repair_spots.len(), 2);
    let undo_before = service.undo_depth();

    // 旧数组形态：只原位转换第一项，其余圆点保持旧顺序兼容项。
    let wire = service
        .convert_legacy_repair_source(&LegacyRepairConvertRequest {
            spot_id: 1,
            source_anchor: [20.0, 12.0],
            activation,
            revision: base.revision,
        })
        .unwrap();
    assert_eq!(wire.repair_id, 1);
    assert_eq!(wire.revision, base.revision + 1);
    let doc = service.document().unwrap();
    assert!(
        doc.repair_spots.is_empty(),
        "旧数组应在同次确认迁入取样修复段"
    );
    assert_eq!(
        doc.schema,
        lumicraft_core::LOCAL_REPAIR_DOCUMENT_SCHEMA_VERSION
    );
    let snap = service.committed().unwrap();
    assert_eq!(
        snap.versions.engine,
        lumicraft_core::LOCAL_REPAIR_ENGINE_VERSION
    );
    let seg = doc.sampled_repairs.as_ref().unwrap();
    assert_eq!(seg.items.len(), 2);
    match &seg.items[0] {
        RepairEntry::Sampled(item) => {
            assert_eq!(item.id, 1);
            assert_eq!(item.kind, RepairKind::Point);
            assert_eq!(item.algorithm_version, 2);
            assert_eq!(item.source_mode, SourceMode::Manual);
            assert_eq!(item.source_anchor, GradientEnd { x: 20.0, y: 12.0 });
            match &item.target {
                RepairShape::Circle {
                    center,
                    radius,
                    feather,
                } => {
                    assert_eq!(*center, spot_a.center);
                    assert_eq!(*radius, 6.0);
                    assert!((*feather - 0.4).abs() < 1e-6);
                }
                other => panic!("转换目标应为圆形: {other:?}"),
            }
        }
        RepairEntry::Legacy(_) => panic!("第一项应原位转为取样修复"),
    }
    assert!(matches!(&seg.items[1], RepairEntry::Legacy(spot) if spot.id == 2));
    assert_eq!(service.undo_depth(), undo_before + 1, "原位转换只写一步");

    // 段内兼容圆点形态：原位替换且不重复追加。
    let rev = service.committed().unwrap().revision;
    service
        .convert_legacy_repair_source(&LegacyRepairConvertRequest {
            spot_id: 2,
            source_anchor: [8.0, 8.0],
            activation,
            revision: rev,
        })
        .unwrap();
    let doc = service.document().unwrap();
    let seg = doc.sampled_repairs.as_ref().unwrap();
    assert_eq!(seg.items.len(), 2, "不得重复追加同一个旧圆点");
    assert_eq!(seg.items[0].id(), 1);
    assert_eq!(seg.items[1].id(), 2);
    assert!(
        matches!(&seg.items[1], RepairEntry::Sampled(item) if item.id == 2 && item.source_mode == SourceMode::Manual)
    );

    // 撤销恢复上一完整修订；重做回到转换后（撤销/重做按持久历史前进新修订号）。
    service.undo().unwrap();
    let undone = service.document().unwrap();
    let seg = undone.sampled_repairs.as_ref().unwrap();
    assert!(matches!(&seg.items[1], RepairEntry::Legacy(spot) if spot.id == 2));
    service.redo().unwrap();
    let redone = service.document().unwrap();
    let seg = redone.sampled_repairs.as_ref().unwrap();
    assert!(matches!(&seg.items[1], RepairEntry::Sampled(item) if item.id == 2));

    // 越界源点拒绝且不改文档。
    let rev = service.committed().unwrap().revision;
    assert!(matches!(
        service.convert_legacy_repair_source(&LegacyRepairConvertRequest {
            spot_id: 1,
            source_anchor: [999.0, 5.0],
            activation,
            revision: rev,
        }),
        Err(ServiceError::Fault("repair.source_outside"))
    ));
    assert_eq!(service.committed().unwrap().revision, rev);
}

#[test]
fn find_repair_source_returns_bounded_suggestion_and_rejects_transparent() {
    let dir = temp_dir("source");
    let src = dir.join("photo.png");
    textured_png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    let base = service.commit().unwrap();
    settle_saves(&service);
    let activation = service.activation_id();
    let item = SampledRepair {
        id: 1,
        kind: RepairKind::Point,
        enabled: true,
        strength: 1.0,
        algorithm_version: 2,
        target: RepairShape::Circle {
            center: GradientEnd { x: 20.5, y: 20.5 },
            radius: 4.0,
            feather: 0.4,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: None,
        protection_cover: None,
        donor_cover: None,
        target_anchor: GradientEnd { x: 20.5, y: 20.5 },
        source_anchor: GradientEnd { x: 20.5, y: 20.5 },
        source_mode: SourceMode::Auto,
        range_refs: Vec::new(),
    };
    let suggestion = service
        .find_repair_source(&RepairSourceRequest {
            item: item.clone(),
            activation,
            revision: base.revision,
            request_id: "find-1".to_string(),
        })
        .unwrap();
    assert_eq!(suggestion.request_id, "find-1");
    let [sx, sy] = suggestion.source_anchor;
    assert!((0.0..64.0).contains(&sx) && (0.0..48.0).contains(&sy));
    let dist = ((sx - item.target_anchor.x).powi(2) + (sy - item.target_anchor.y).powi(2)).sqrt();
    assert!(dist >= 4.0, "来源须离开目标足迹: {dist}");
    assert!(!suggestion.same_as_current);

    // 全透明画面：没有可用供体，返回 no_source。
    let clear = dir.join("clear.png");
    write_png(&clear, 32, 32, |_, _| Rgba([0, 0, 0, 0]));
    let service2 = EditorService::new();
    service2.attach_archive(&dir.join("ws2")).unwrap();
    service2.open(&clear).unwrap();
    let base2 = service2.commit().unwrap();
    settle_saves(&service2);
    let mut transparent_item = item;
    transparent_item.source_anchor = GradientEnd { x: 16.5, y: 16.5 };
    transparent_item.target_anchor = GradientEnd { x: 16.5, y: 16.5 };
    transparent_item.target = RepairShape::Circle {
        center: GradientEnd { x: 16.5, y: 16.5 },
        radius: 3.0,
        feather: 0.4,
    };
    assert!(matches!(
        service2.find_repair_source(&RepairSourceRequest {
            item: transparent_item,
            activation: service2.activation_id(),
            revision: base2.revision,
            request_id: "find-clear".to_string(),
        }),
        Err(ServiceError::Fault("repair.no_source"))
    ));
}

#[test]
fn bake_old_double_protection_freezes_base_cover() {
    let dir = temp_dir("bake");
    let src = dir.join("photo.png");
    textured_png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    // 建立命名蒙版并冻结为保护覆盖对象。
    service.set_manual_masks(Some(test_mask_segment())).unwrap();
    let base = service.commit().unwrap();
    settle_saves(&service);
    let cover = service.freeze_mask_for_repair(1).unwrap();
    let activation = service.activation_id();
    let old_item = SampledRepair {
        id: 3,
        kind: RepairKind::Point,
        enabled: true,
        strength: 1.0,
        algorithm_version: 1,
        target: RepairShape::Circle {
            center: GradientEnd { x: 10.5, y: 10.5 },
            radius: 4.0,
            feather: 0.4,
        },
        target_refine: CoverageRefine::default(),
        protection: Some(lumicraft_core::sampled_repair::Protection {
            shape: RepairShape::Area {
                components: vec![MaskComponent {
                    id: 1,
                    enabled: true,
                    blend: BlendOp::Add,
                    inverted: false,
                    geometry: ComponentGeometry::Linear {
                        start: GradientEnd { x: 0.0, y: 10.0 },
                        end: GradientEnd { x: 40.0, y: 10.0 },
                    },
                }],
                inverted: false,
            },
            refine: CoverageRefine::default(),
        }),
        boundary: None,
        protection_cover: Some(lumicraft_core::AutoCoverRef {
            object_id: cover.object_id.clone(),
            develop_prefix: cover.develop_prefix.clone(),
        }),
        donor_cover: None,
        target_anchor: GradientEnd { x: 10.5, y: 10.5 },
        source_anchor: GradientEnd { x: 30.5, y: 10.5 },
        source_mode: SourceMode::Manual,
        range_refs: Vec::new(),
    };
    let baked = service
        .bake_repair_protection(&RepairProtectionBakeRequest {
            item: old_item.clone(),
            activation,
            revision: base.revision,
        })
        .unwrap();
    assert!(baked.object_id.starts_with("repair-protect-"));
    assert_ne!(baked.object_id, cover.object_id);
    // 采用事务：确认基线不改写文档或修订。
    assert_eq!(service.committed().unwrap().revision, base.revision);

    // 旧保护为空时拒绝（空形状不产生覆盖对象）。
    let mut empty = old_item;
    empty.protection = None;
    empty.protection_cover = None;
    assert!(matches!(
        service.bake_repair_protection(&RepairProtectionBakeRequest {
            item: empty,
            activation,
            revision: base.revision,
        }),
        Err(ServiceError::Fault("repair.protection_empty"))
    ));
}

#[test]
fn mask_and_candidate_overlay_views_follow_presented_frame_grid() {
    let dir = temp_dir("overlay");
    let src = dir.join("photo.png");
    write_png(&src, 40, 20, |x, y| {
        Rgba([(x * 6) as u8, (y * 12) as u8, 120, 255])
    });
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    service.set_manual_masks(Some(test_mask_segment())).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    let activation = service.activation_id();

    // 裁切 10..30 → 输出 20×20；覆盖视图以 O 网格对齐。
    commit_patches(
        &service,
        &[EditPatch::Crop(Some(lumicraft_core::CropRect {
            x: 10,
            y: 0,
            width: 20,
            height: 20,
        }))],
    );
    let base = service.committed().unwrap();
    let spec =
        |origin_x: u32, origin_y: u32, gw: u32, gh: u32, max_side: u32| MaskOverlayViewSpec {
            view_key: "frame-1".to_string(),
            activation,
            revision: base.revision,
            grid_width: gw,
            grid_height: gh,
            origin_x,
            origin_y,
            crop_view: false,
            max_side: Some(max_side),
            mode: Some("gray".to_string()),
            mask_id: Some(1),
            component_id: None,
        };
    let full = service.mask_overlay_view(&spec(0, 0, 20, 20, 20)).unwrap();
    assert_eq!((full.width, full.height), (20, 20));
    assert_eq!(full.view_key, "frame-1");
    assert_eq!(full.origin_x, 0);
    assert_eq!(full.region_width, 20);
    assert_eq!(full.rgba.len(), 20 * 20 * 4);
    // 线性渐变 start(0,10)→end(40,10)：裁后左列应比右列权重高。
    let gray_at = |view: &lumicraft_service::mask_overlay::MaskOverlayView, x: u32, y: u32| {
        view.rgba[((y * view.width + x) * 4) as usize]
    };
    assert!(
        gray_at(&full, 0, 10) < gray_at(&full, 19, 10),
        "线性渐变由 start 向 end 递增: {} vs {}",
        gray_at(&full, 0, 10),
        gray_at(&full, 19, 10)
    );

    // 缩放区域与整幅一致：区域原点 + 区域网格的取样与整幅对应像素对齐。
    let region = service.mask_overlay_view(&spec(5, 5, 10, 10, 10)).unwrap();
    assert_eq!((region.width, region.height), (10, 10));
    assert_eq!(region.origin_x, 5);
    assert_eq!(region.region_width, 10);
    for y in 0..10 {
        for x in 0..10 {
            assert_eq!(
                gray_at(&region, x, y),
                gray_at(&full, x + 5, y + 5),
                "区域取样应与整幅一致 ({x},{y})"
            );
        }
    }

    // 过期修订或越界网格被拒，不把旧网格贴到新帧。
    let mut stale = spec(0, 0, 20, 20, 20);
    stale.revision = base.revision + 5;
    assert!(matches!(
        service.mask_overlay_view(&stale),
        Err(ServiceError::Stale(_))
    ));
    let mut outside = spec(10, 10, 20, 20, 20);
    outside.origin_x = 10;
    assert!(matches!(
        service.mask_overlay_view(&outside),
        Err(ServiceError::Stale(_))
    ));

    // 裁剪工具视图（G 网格）：可见整幅 40×20（不应用裁框）。
    let mut crop_spec = spec(0, 0, 40, 20, 40);
    crop_spec.crop_view = true;
    let crop_view = service.mask_overlay_view(&crop_spec).unwrap();
    assert_eq!((crop_view.width, crop_view.height), (40, 20));
    assert!(crop_view.rgba.iter().any(|&v| v > 0), "裁剪视图应含覆盖");

    // 颜色范围候选对齐视图：带请求代次回显与错序拒收。
    let candidate = service
        .request_range_candidate(
            lumicraft_service::manual_mask_range::RangeCandidateRequest {
                request_id: "ov-1".to_string(),
                activation,
                revision: base.revision,
                mask_id: 1,
                component_id: None,
                rule: lumicraft_service::manual_mask_range::RangeRuleWire::Luminance {
                    low: 0.1,
                    high: 0.9,
                    soft_low: 0.0,
                    soft_high: 0.0,
                },
                sample: None,
            },
        )
        .unwrap();
    let mut cand_spec = spec(0, 0, 20, 20, 20);
    cand_spec.mask_id = None;
    cand_spec.mode = Some("color".to_string());
    let cand_view = service
        .range_candidate_view_overlay(&candidate.request_id, &cand_spec)
        .unwrap();
    assert_eq!(cand_view.request_id, "ov-1");
    assert_eq!((cand_view.width, cand_view.height), (20, 20));
    assert_eq!(cand_view.rgba.len(), 20 * 20 * 4);
    assert!(matches!(
        service.range_candidate_view_overlay("wrong-id", &cand_spec),
        Err(ServiceError::Stale(_))
    ));
}

#[test]
fn low_budget_keeps_old_coverage_and_can_retry_later() {
    use lumicraft_service::budget::BudgetConfig;
    let dir = temp_dir("budget");
    let src = dir.join("photo.png");
    textured_png(&src);
    let tight = BudgetConfig {
        max_external_bytes: 1024,
        ..BudgetConfig::default()
    };
    let service =
        EditorService::with_config(tight, lumicraft_service::faults::FaultInjector::none());
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    settle_saves(&service);
    service.set_manual_masks(Some(test_mask_segment())).unwrap();
    let base = service.commit().unwrap();
    settle_saves(&service);
    let activation = service.activation_id();

    // 预算不足：候选不生成、原覆盖与修订保持不变，可稍后重试。
    let result = service.request_range_candidate(
        lumicraft_service::manual_mask_range::RangeCandidateRequest {
            request_id: "budget-1".to_string(),
            activation,
            revision: base.revision,
            mask_id: 1,
            component_id: None,
            rule: lumicraft_service::manual_mask_range::RangeRuleWire::Luminance {
                low: 0.2,
                high: 0.8,
                soft_low: 0.0,
                soft_high: 0.0,
            },
            sample: None,
        },
    );
    assert!(
        matches!(
            result,
            Err(ServiceError::BudgetOverLimit("external") | ServiceError::Budget("external"))
        ),
        "预算不足应明确报告: {result:?}"
    );
    assert!(service.range_candidate_preview(None).is_none());
    assert_eq!(service.committed().unwrap().revision, base.revision);
    assert!(
        !service
            .document()
            .unwrap()
            .manual_masks
            .as_ref()
            .unwrap()
            .masks[0]
            .components
            .iter()
            .any(|c| matches!(c.geometry, ComponentGeometry::LuminanceRange { .. }))
    );

    // 覆盖视图同样按预算先租后算，预算不足不发布。
    let spec = MaskOverlayViewSpec {
        view_key: "budget-view".to_string(),
        activation,
        revision: base.revision,
        grid_width: 40,
        grid_height: 20,
        origin_x: 0,
        origin_y: 0,
        crop_view: false,
        max_side: Some(64),
        mode: Some("gray".to_string()),
        mask_id: Some(1),
        component_id: None,
    };
    assert!(matches!(
        service.mask_overlay_view(&spec),
        Err(ServiceError::BudgetOverLimit("external") | ServiceError::Budget("external"))
    ));
}

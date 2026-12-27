#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::similar_names,
    clippy::default_trait_access
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BrushFootprint, BrushStroke, CosmeticFeatures, CosmeticParams, EyeParams, FacialFeatures,
    FeatureItem, FrameExtras, GradientEnd, HairFeatures, HairParams, LightParams, LipParams,
    LiquifyKind, LiquifyStroke as OldLiquifyStroke, Point, PortraitFeatures, RefineStroke,
    RenderTarget, RepairEntry, RepairSpot, SampledRepairSegment, TeethParams, TextureParams,
    ToneParams, WarpSlot,
};
use lumicraft_service::shaping_support::{ShapingCalibrateRequest, ShapingPartAdjust};
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, PreviewTask,
    ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);
static REQ_SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-compare-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 48, |x, y| {
        let checker = if (x + y) % 2 == 0 { 16_i32 } else { -16_i32 };
        let (r, g, b) = if x < 32 {
            (200_i32, 150, 130)
        } else {
            (150, 160, 210)
        };
        image::Rgba([
            (r + checker).clamp(0, 255) as u8,
            (g + checker).clamp(0, 255) as u8,
            (b + checker).clamp(0, 255) as u8,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn dab(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 240,
        height: 200,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn next_seq() -> u64 {
    REQ_SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

fn request_task(service: &EditorService, observation: Observation) -> PreviewTask {
    let decision = service
        .request_preview_observed(next_seq(), viewport(), RenderTarget::Full, observation)
        .expect("观察请求应被接纳");
    match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    }
}

/// 只读检查投影快照后立即释放票槽，避免占住后续渲染请求。
fn inspect_task(service: &EditorService, observation: Observation) -> PreviewTask {
    let task = request_task(service, observation);
    let _ = service.complete_preview(task.token, Err(ServiceError::Stale("inspect")));
    task
}

fn render_frame(service: &EditorService, observation: Observation) -> Vec<u8> {
    let task = request_task(service, observation);
    let frame = service.execute_preview(&task).unwrap();
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "frame not accepted: seq={} token={} events={:?}",
        task.seq,
        task.token,
        completion.events
    );
    frame.pixels.rgba
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * 64 + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

fn region_diff(a: &[u8], b: &[u8], x0: u32, x1: u32) -> usize {
    let mut count = 0;
    for y in 0..48 {
        for x in x0..x1 {
            if pixel(a, x, y) != pixel(b, x, y) {
                count += 1;
            }
        }
    }
    count
}

fn commit_patches(service: &EditorService, patches: &[EditPatch]) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, patches).unwrap();
    let _ = service.draft_commit(token).unwrap();
}

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(Duration::from_secs(5)));
    assert!(!service.has_unsaved_edits());
}

struct Setup {
    service: EditorService,
    entry1: String,
    entry2: String,
    shape1: String,
    shape2: String,
}

fn feature_item<T: Copy + Default>(id: &str, range: &str, params: T) -> FeatureItem<T> {
    FeatureItem {
        item_id: id.to_string(),
        enabled: true,
        range_object_id: Some(range.to_string()),
        protection_object_id: None,
        params,
    }
}

fn setup(root: &Path) -> Setup {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();

    let person1 = service
        .paint_portrait_cover(&[dab(16.0, 24.0, 14.0)], false)
        .unwrap();
    let skin1 = service
        .paint_portrait_cover(&[dab(16.0, 24.0, 12.0)], false)
        .unwrap();
    let person2 = service
        .paint_portrait_cover(&[dab(48.0, 24.0, 14.0)], false)
        .unwrap();
    let skin2 = service
        .paint_portrait_cover(&[dab(48.0, 24.0, 12.0)], false)
        .unwrap();
    let (entry1, _) = service
        .bind_portrait_range("", &person1.object_id, &skin1.object_id, false)
        .unwrap();
    let (entry2, _) = service
        .bind_portrait_range("", &person2.object_id, &skin2.object_id, false)
        .unwrap();

    // 各侧五官几何各自独立（左右眼不同范围对象），便于核对侧别与几何不串。
    let eye1_left = service
        .paint_portrait_cover(&[dab(11.0, 24.0, 4.0)], false)
        .unwrap();
    let eye1_right = service
        .paint_portrait_cover(&[dab(21.0, 24.0, 4.0)], false)
        .unwrap();
    let lips1 = service
        .paint_portrait_cover(&[dab(16.0, 18.0, 4.0)], false)
        .unwrap();
    let teeth1 = service
        .paint_portrait_cover(&[dab(16.0, 30.0, 4.0)], false)
        .unwrap();
    let eye2_left = service
        .paint_portrait_cover(&[dab(43.0, 24.0, 4.0)], false)
        .unwrap();
    let eye2_right = service
        .paint_portrait_cover(&[dab(53.0, 24.0, 4.0)], false)
        .unwrap();
    let lips2 = service
        .paint_portrait_cover(&[dab(48.0, 18.0, 4.0)], false)
        .unwrap();
    let teeth2 = service
        .paint_portrait_cover(&[dab(48.0, 30.0, 4.0)], false)
        .unwrap();

    let features1 = PortraitFeatures {
        version: 1,
        facial_enabled: true,
        hair_enabled: true,
        cosmetic_enabled: true,
        facial: FacialFeatures {
            left_eye: Some(feature_item(
                "left_eye",
                &eye1_left.object_id,
                EyeParams {
                    whiten: 0.8,
                    reduce_cast: 0.6,
                    iris_detail: 0.5,
                    sparkle: 0.4,
                },
            )),
            right_eye: Some(feature_item(
                "right_eye",
                &eye1_right.object_id,
                EyeParams {
                    whiten: 0.7,
                    reduce_cast: 0.5,
                    iris_detail: 0.4,
                    sparkle: 0.3,
                },
            )),
            lips: Some(feature_item(
                "lips",
                &lips1.object_id,
                LipParams {
                    hue: 0.5,
                    saturation: 0.4,
                    wrinkle: 0.3,
                },
            )),
            teeth: Some(feature_item(
                "teeth",
                &teeth1.object_id,
                TeethParams {
                    reduce_cast: 0.6,
                    whiten: 0.8,
                },
            )),
        },
        hair: HairFeatures {
            hair: Some(feature_item(
                "hair",
                &skin1.object_id,
                HairParams {
                    tint: 0.6,
                    gloss: 0.7,
                },
            )),
        },
        cosmetic: CosmeticFeatures {
            brow: None,
            eyeshadow: None,
            blush: None,
            lipstick: Some(feature_item(
                "lipstick",
                &lips1.object_id,
                CosmeticParams {
                    color: [0.8, 0.2, 0.2],
                    opacity: 0.6,
                },
            )),
        },
    };
    let features2 = PortraitFeatures {
        version: 1,
        facial_enabled: true,
        hair_enabled: true,
        cosmetic_enabled: true,
        facial: FacialFeatures {
            left_eye: Some(feature_item(
                "left_eye",
                &eye2_left.object_id,
                EyeParams {
                    whiten: 0.5,
                    reduce_cast: 0.4,
                    iris_detail: 0.3,
                    sparkle: 0.2,
                },
            )),
            right_eye: Some(feature_item(
                "right_eye",
                &eye2_right.object_id,
                EyeParams {
                    whiten: 0.4,
                    reduce_cast: 0.3,
                    iris_detail: 0.2,
                    sparkle: 0.1,
                },
            )),
            lips: Some(feature_item(
                "lips",
                &lips2.object_id,
                LipParams {
                    hue: -0.4,
                    saturation: 0.2,
                    wrinkle: 0.1,
                },
            )),
            teeth: Some(feature_item(
                "teeth",
                &teeth2.object_id,
                TeethParams {
                    reduce_cast: 0.2,
                    whiten: 0.3,
                },
            )),
        },
        hair: HairFeatures {
            hair: Some(feature_item(
                "hair",
                &skin2.object_id,
                HairParams {
                    tint: 0.2,
                    gloss: 0.3,
                },
            )),
        },
        cosmetic: CosmeticFeatures {
            brow: None,
            eyeshadow: None,
            blush: None,
            lipstick: None,
        },
    };

    let mut segment = service.document().unwrap().portrait.unwrap();
    for entry in &mut segment.entries {
        if entry.entry_id == entry1 {
            entry.texture = TextureParams { smooth: 0.7 };
            entry.tone = ToneParams {
                even: 0.6,
                reduce_red: 0.5,
                cool_warm: 0.8,
                neck: 0.4,
            };
            entry.light = LightParams {
                under_eye: 0.5,
                shine: 0.5,
                fine_light: 0.4,
            };
            entry.features = Some(features1.clone());
            entry.blemish_repair_ids = vec![7];
        } else if entry.entry_id == entry2 {
            entry.texture = TextureParams { smooth: 0.3 };
            entry.tone = ToneParams {
                even: 0.2,
                reduce_red: 0.1,
                cool_warm: -0.4,
                neck: 0.2,
            };
            entry.light = LightParams {
                under_eye: 0.1,
                shine: 0.9,
                fine_light: 0.2,
            };
            entry.features = Some(features2.clone());
        }
    }
    service.apply_portrait(Some(segment)).unwrap();

    // 两处取样修复：7 归属人物一（本人祛瑕），8 为未归属的普通修复。
    commit_patches(
        &service,
        &[EditPatch::SampledRepairs(Some(SampledRepairSegment {
            version: 1,
            items: vec![
                RepairEntry::Legacy(RepairSpot {
                    id: 7,
                    center: GradientEnd { x: 16.0, y: 24.0 },
                    radius: 4,
                }),
                RepairEntry::Legacy(RepairSpot {
                    id: 8,
                    center: GradientEnd { x: 48.0, y: 24.0 },
                    radius: 4,
                }),
            ],
        }))],
    );

    // 两人各标定一个下颌部位，另给人物一多标一个嘴部以核对只旁路所选部位。
    let shape1 = calibrate(
        &service,
        &person1.object_id,
        "jaw",
        [10.0, 24.0],
        [22.0, 24.0],
    );
    let _ = calibrate(
        &service,
        &person1.object_id,
        "mouth",
        [13.0, 20.0],
        [19.0, 20.0],
    );
    let shape2 = calibrate(
        &service,
        &person2.object_id,
        "jaw",
        [42.0, 24.0],
        [54.0, 24.0],
    );

    // 新段自由液化一笔（与旧槽独立）。
    let mut refine = service.document().unwrap().refine.unwrap();
    refine.liquify.strokes.push(RefineStroke {
        id: "new-s1".to_string(),
        kind: LiquifyKind::Push,
        anchors: vec![Point::new(30.0, 10.0), Point::new(34.0, 10.0)],
        deltas: vec![[0.6, 0.0]],
        brushes: vec![
            BrushFootprint {
                center: Point::new(30.0, 10.0),
                axis_u: [4.0, 0.0],
                axis_v: [0.0, 4.0],
            },
            BrushFootprint {
                center: Point::new(34.0, 10.0),
                axis_u: [4.0, 0.0],
                axis_v: [0.0, 4.0],
            },
        ],
        softness: 0.5,
        strength: 0.4,
        freeze_ref: 0,
        disabled: false,
    });
    service.apply_refine_segment(Some(refine)).unwrap();
    commit_patches(
        &service,
        &[EditPatch::FrameExtras(Some(FrameExtras {
            flip_h: true,
            ..FrameExtras::default()
        }))],
    );
    settle_saves(&service);
    Setup {
        service,
        entry1,
        entry2,
        shape1,
        shape2,
    }
}

fn calibrate(
    service: &EditorService,
    person: &str,
    part: &str,
    start: [f64; 2],
    end: [f64; 2],
) -> String {
    let wire = service
        .calibrate_shaping_part(&ShapingCalibrateRequest {
            entry_id: String::new(),
            person_object_id: person.to_string(),
            part_id: part.to_string(),
            start,
            end,
            boundary: None,
            inner: None,
            outer: None,
        })
        .unwrap();
    assert!(wire.ok, "标定应成功: {wire:?}");
    let entry = wire.entry_id;
    let adjusted = service
        .adjust_shaping_part(
            &entry,
            part,
            &ShapingPartAdjust {
                amount: Some(0.3),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(adjusted.ok);
    entry
}

#[test]
fn field_person_repair_and_part_projections_scope_targets_only() {
    let root = dir("scope");
    let setup = setup(&root);
    let service = &setup.service;
    let doc_before = service.document().unwrap();
    let revision_before = service.revision().unwrap();
    let undo_before = service.undo_depth();

    // 基线 After：两人同名参数、五官、修复、形变与翻转扩展都在。
    let after = inspect_task(service, Observation::After);
    assert_eq!(after.identity.observation, "after");
    let after_portrait = after.snapshot.portrait.clone().unwrap();
    let e1_after = after_portrait.find(&setup.entry1).unwrap();
    let e2_after = after_portrait.find(&setup.entry2).unwrap();
    assert_eq!(e1_after.tone.cool_warm, 0.8);
    assert_eq!(e2_after.tone.cool_warm, -0.4);
    assert_eq!(
        after.snapshot.sampled_repairs.as_ref().unwrap().items.len(),
        2
    );
    assert!(
        after
            .snapshot
            .frame_extras
            .as_ref()
            .is_some_and(|extras| extras.flip_h)
    );
    assert_eq!(
        after
            .snapshot
            .refine
            .as_ref()
            .unwrap()
            .shaping
            .entries
            .len(),
        2
    );

    // 单项字段：只旁路人物一的冷暖，人物二同名参数与人物一其余字段/五官/修复/形变不动。
    let field_obs = Observation::PortraitFieldBefore {
        entry_id: setup.entry1.clone(),
        key: "tone.cool_warm".to_string(),
    };
    let field_task = inspect_task(service, field_obs.clone());
    assert_eq!(field_task.identity.observation, field_obs.identity_key());
    let field_portrait = field_task.snapshot.portrait.clone().unwrap();
    let e1 = field_portrait.find(&setup.entry1).unwrap();
    let e2 = field_portrait.find(&setup.entry2).unwrap();
    assert_eq!(e1.tone.cool_warm, 0.0, "只旁路所选字段");
    assert_eq!(e1.tone.even, 0.6, "同组其他字段保留");
    assert_eq!(e1.light.shine, 0.5, "其他组保留");
    assert_eq!(e1.texture.smooth, 0.7);
    assert_eq!(e2.tone.cool_warm, -0.4, "另一人同名参数保留");
    assert_eq!(
        field_task
            .snapshot
            .sampled_repairs
            .as_ref()
            .unwrap()
            .items
            .len(),
        2
    );
    assert_eq!(
        field_task
            .snapshot
            .refine
            .as_ref()
            .unwrap()
            .shaping
            .entries
            .len(),
        2
    );

    // 单项字段（五官侧别）：只旁路人物一左眼提亮；右眼与另一人左眼保留，左右几何不串。
    let eye_obs = Observation::PortraitFieldBefore {
        entry_id: setup.entry1.clone(),
        key: "facial.left_eye.whiten".to_string(),
    };
    let eye_task = inspect_task(service, eye_obs);
    let eye_portrait = eye_task.snapshot.portrait.clone().unwrap();
    let e1_eye = eye_portrait
        .find(&setup.entry1)
        .unwrap()
        .features
        .as_ref()
        .unwrap();
    let e2_eye = eye_portrait
        .find(&setup.entry2)
        .unwrap()
        .features
        .as_ref()
        .unwrap();
    assert_eq!(e1_eye.facial.left_eye.as_ref().unwrap().params.whiten, 0.0);
    assert_eq!(
        e1_eye.facial.left_eye.as_ref().unwrap().params.reduce_cast,
        0.6
    );
    assert_eq!(e1_eye.facial.right_eye.as_ref().unwrap().params.whiten, 0.7);
    assert_eq!(e2_eye.facial.left_eye.as_ref().unwrap().params.whiten, 0.5);
    assert_ne!(
        e1_eye.facial.left_eye.as_ref().unwrap().range_object_id,
        e1_eye.facial.right_eye.as_ref().unwrap().range_object_id,
        "左右眼各自几何保持独立"
    );

    // 当前人物：旁路人物一精修、五官、关联祛瑕与逐人形变；保留人物二、普通修复、独立液化与扩展。
    let person_obs = Observation::PortraitPersonBefore {
        entry_id: setup.entry1.clone(),
    };
    let person_task = inspect_task(service, person_obs.clone());
    assert_eq!(person_task.identity.observation, person_obs.identity_key());
    let person_portrait = person_task.snapshot.portrait.clone().unwrap();
    let e1 = person_portrait.find(&setup.entry1).unwrap();
    let e2 = person_portrait.find(&setup.entry2).unwrap();
    assert!(!e1.enabled, "人物一精修旁路");
    assert!(e1.features.is_none(), "人物一五官旁路");
    assert!(e2.enabled, "人物二保留");
    assert_eq!(e2.tone.cool_warm, -0.4);
    assert!(e2.features.is_some());
    let repairs = person_task.snapshot.sampled_repairs.as_ref().unwrap();
    assert_eq!(repairs.items.len(), 1, "只移除人物一关联祛瑕");
    assert_eq!(repairs.items[0].id(), 8, "普通修复保留");
    let shaping = &person_task
        .snapshot
        .refine
        .as_ref()
        .unwrap()
        .shaping
        .entries;
    let s1 = shaping
        .iter()
        .find(|entry| entry.entry_id == setup.shape1)
        .unwrap();
    let s2 = shaping
        .iter()
        .find(|entry| entry.entry_id == setup.shape2)
        .unwrap();
    assert!(!s1.enabled, "人物一逐人形变旁路");
    assert!(s2.enabled, "人物二形变保留");
    assert_eq!(s2.parts.len(), 1);
    assert_eq!(
        person_task
            .snapshot
            .refine
            .as_ref()
            .unwrap()
            .liquify
            .strokes
            .len(),
        1,
        "独立液化保留"
    );
    assert!(
        person_task
            .snapshot
            .frame_extras
            .as_ref()
            .is_some_and(|extras| extras.flip_h),
        "构图扩展保留"
    );

    // 修复项对照：按 ID 旁路普通修复或本人祛瑕，其余修复与其他编辑保留。
    let ordinary_obs = Observation::RepairBefore { repair_id: 8 };
    let ordinary_task = inspect_task(service, ordinary_obs);
    let ordinary_repairs = ordinary_task.snapshot.sampled_repairs.as_ref().unwrap();
    assert_eq!(ordinary_repairs.items.len(), 1);
    assert_eq!(ordinary_repairs.items[0].id(), 7);
    assert_eq!(
        ordinary_task
            .snapshot
            .portrait
            .as_ref()
            .unwrap()
            .entries
            .len(),
        2
    );
    let blemish_obs = Observation::RepairBefore { repair_id: 7 };
    let blemish_task = inspect_task(service, blemish_obs);
    let blemish_repairs = blemish_task.snapshot.sampled_repairs.as_ref().unwrap();
    assert_eq!(blemish_repairs.items.len(), 1);
    assert_eq!(blemish_repairs.items[0].id(), 8);
    assert_eq!(
        blemish_task
            .snapshot
            .portrait
            .as_ref()
            .unwrap()
            .entries
            .len(),
        2
    );

    // 部位对照：只旁路所选部位，保留同人其他部位、另一人形变与独立液化。
    let part_obs = Observation::ShapingPartBefore {
        entry_id: setup.shape1.clone(),
        part_id: "jaw".to_string(),
    };
    let part_task = inspect_task(service, part_obs);
    let shaping = &part_task.snapshot.refine.as_ref().unwrap().shaping.entries;
    let s1 = shaping
        .iter()
        .find(|entry| entry.entry_id == setup.shape1)
        .unwrap();
    assert!(s1.enabled);
    assert!(
        !s1.parts
            .iter()
            .find(|part| part.part_id == "jaw")
            .unwrap()
            .enabled
    );
    assert!(
        s1.parts
            .iter()
            .find(|part| part.part_id == "mouth")
            .unwrap()
            .enabled
    );
    let s2 = shaping
        .iter()
        .find(|entry| entry.entry_id == setup.shape2)
        .unwrap();
    assert!(s2.parts.iter().all(|part| part.enabled));
    assert_eq!(
        part_task
            .snapshot
            .refine
            .as_ref()
            .unwrap()
            .liquify
            .strokes
            .len(),
        1
    );
    // 传入人物条目 ID 时同样解析到该人的形变条目。
    let via_person = inspect_task(
        service,
        Observation::ShapingPartBefore {
            entry_id: setup.entry1.clone(),
            part_id: "jaw".to_string(),
        },
    );
    let s1_via = via_person
        .snapshot
        .refine
        .as_ref()
        .unwrap()
        .shaping
        .entries
        .iter()
        .find(|entry| entry.entry_id == setup.shape1)
        .unwrap();
    assert!(
        !s1_via
            .parts
            .iter()
            .find(|part| part.part_id == "jaw")
            .unwrap()
            .enabled
    );
    assert!(
        s1_via
            .parts
            .iter()
            .find(|part| part.part_id == "mouth")
            .unwrap()
            .enabled
    );

    // 观察身份可区分且对照只读：文档、修订与历史均不变。
    assert_ne!(field_obs.identity_key(), person_obs.identity_key());
    assert_eq!(service.document().unwrap(), doc_before);
    assert_eq!(service.revision().unwrap(), revision_before);
    assert_eq!(service.undo_depth(), undo_before);

    // 成片验证：夹具已水平翻转，源左侧人物一呈现在输出右半；
    // 单项字段/当前人物对照只改目标人物区域，另一人区域逐字节不变。
    let after_frame = render_frame(service, Observation::After);
    let field_frame = render_frame(
        service,
        Observation::PortraitFieldBefore {
            entry_id: setup.entry1.clone(),
            key: "tone.cool_warm".to_string(),
        },
    );
    assert!(
        region_diff(&after_frame, &field_frame, 32, 64) > 0,
        "翻转后人物一呈现区域应变化"
    );
    assert_eq!(
        region_diff(&after_frame, &field_frame, 0, 32),
        0,
        "另一人呈现区域应逐字节不变"
    );
    let person_frame = render_frame(
        service,
        Observation::PortraitPersonBefore {
            entry_id: setup.entry1.clone(),
        },
    );
    assert!(region_diff(&after_frame, &person_frame, 32, 64) > 0);
    assert_eq!(region_diff(&after_frame, &person_frame, 0, 32), 0);
}

#[test]
fn compare_uses_confirmed_revision_and_ignores_uncommitted_draft() {
    let root = dir("draft");
    let setup = setup(&root);
    let service = &setup.service;
    let confirmed = service.document().unwrap();
    let confirmed_e1 = confirmed
        .portrait
        .as_ref()
        .unwrap()
        .find(&setup.entry1)
        .unwrap()
        .clone();
    let confirmed_e2 = confirmed
        .portrait
        .as_ref()
        .unwrap()
        .find(&setup.entry2)
        .unwrap()
        .clone();
    let confirmed_repairs = confirmed.sampled_repairs.clone();
    let revision = service.revision().unwrap();

    // 未确认草稿：改动两人肤色与形变参数。
    let mut draft = confirmed.portrait.clone().unwrap();
    if let Some(entry) = draft.find_mut(&setup.entry1) {
        entry.tone.even = 0.99;
    }
    if let Some(entry) = draft.find_mut(&setup.entry2) {
        entry.tone.even = 0.11;
    }
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(token, &[EditPatch::Portrait(Some(draft))])
        .unwrap();

    // 正常 After 仍看草稿。
    let after = inspect_task(service, Observation::After);
    assert_eq!(
        after
            .snapshot
            .portrait
            .as_ref()
            .unwrap()
            .find(&setup.entry1)
            .unwrap()
            .tone
            .even,
        0.99
    );
    assert_eq!(
        after
            .snapshot
            .portrait
            .as_ref()
            .unwrap()
            .find(&setup.entry2)
            .unwrap()
            .tone
            .even,
        0.11
    );

    // 对照使用当前确认修订：不采纳草稿里的 0.99/0.11。
    let field_task = inspect_task(
        service,
        Observation::PortraitFieldBefore {
            entry_id: setup.entry1.clone(),
            key: "tone.even".to_string(),
        },
    );
    let e1 = field_task
        .snapshot
        .portrait
        .as_ref()
        .unwrap()
        .find(&setup.entry1)
        .unwrap();
    let e2 = field_task
        .snapshot
        .portrait
        .as_ref()
        .unwrap()
        .find(&setup.entry2)
        .unwrap();
    assert_eq!(e1.tone.even, 0.0, "所选字段旁路");
    assert_eq!(
        e1.tone.cool_warm, confirmed_e1.tone.cool_warm,
        "其余字段取确认值"
    );
    assert_eq!(
        e2.tone.even, confirmed_e2.tone.even,
        "另一人取确认值而非草稿"
    );
    assert_eq!(field_task.snapshot.sampled_repairs, confirmed_repairs);

    let person_task = inspect_task(
        service,
        Observation::PortraitPersonBefore {
            entry_id: setup.entry1.clone(),
        },
    );
    let e1 = person_task
        .snapshot
        .portrait
        .as_ref()
        .unwrap()
        .find(&setup.entry1)
        .unwrap();
    let e2 = person_task
        .snapshot
        .portrait
        .as_ref()
        .unwrap()
        .find(&setup.entry2)
        .unwrap();
    assert!(!e1.enabled);
    assert_eq!(e2.tone.even, confirmed_e2.tone.even);
    let person_repairs = person_task.snapshot.sampled_repairs.as_ref().unwrap();
    assert_eq!(person_repairs.items.len(), 1);
    assert_eq!(
        person_repairs.items[0].id(),
        8,
        "关联祛瑕 7 旁路，普通修复 8 保留"
    );

    // 取消草稿后文档/修订未被对照改变。
    service.draft_cancel(token).unwrap();
    assert_eq!(service.document().unwrap(), confirmed);
    assert_eq!(service.revision().unwrap(), revision);
}

#[test]
fn waiting_selection_or_revision_change_rejects_stale_observation_frames() {
    let root = dir("stale");
    let setup = setup(&root);
    let service = &setup.service;
    let doc_before = service.document().unwrap();
    let undo_before = service.undo_depth();

    // 等待中改选：旧观察帧被门禁丢弃，新观察帧可接纳。
    let old_task = request_task(
        service,
        Observation::PortraitFieldBefore {
            entry_id: setup.entry1.clone(),
            key: "tone.cool_warm".to_string(),
        },
    );
    let new_task = request_task(
        service,
        Observation::PortraitFieldBefore {
            entry_id: setup.entry2.clone(),
            key: "tone.cool_warm".to_string(),
        },
    );
    assert_ne!(old_task.identity.observation, new_task.identity.observation);
    let old_outcome = service.execute_preview(&old_task);
    let old_completion = service.complete_preview(old_task.token, old_outcome);
    assert!(
        !old_completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "改选后旧观察帧不得被接纳"
    );
    let frame = service.execute_preview(&new_task).unwrap();
    let completion = service.complete_preview(new_task.token, Ok(frame));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
    );
    assert_eq!(
        new_task
            .snapshot
            .portrait
            .as_ref()
            .unwrap()
            .find(&setup.entry2)
            .unwrap()
            .tone
            .cool_warm,
        0.0
    );
    assert_eq!(
        new_task
            .snapshot
            .portrait
            .as_ref()
            .unwrap()
            .find(&setup.entry1)
            .unwrap()
            .tone
            .cool_warm,
        0.8
    );

    // 等待中换版本（提交推进修订）：旧帧同样被拒，不写历史。
    let pending = request_task(
        service,
        Observation::PortraitPersonBefore {
            entry_id: setup.entry1.clone(),
        },
    );
    let mut next = service.document().unwrap().portrait.unwrap();
    if let Some(entry) = next.find_mut(&setup.entry2) {
        entry.light.shine = 0.4;
    }
    service.apply_portrait(Some(next)).unwrap();
    let pending_outcome = service.execute_preview(&pending);
    if let Ok(frame) = &pending_outcome {
        assert_ne!(frame.seq, 0);
    }
    let completion = service.complete_preview(pending.token, pending_outcome);
    assert!(
        !completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "换修订后旧观察帧不得被接纳"
    );
    // 当前修订重新发起对照成功，且不影响文档与历史。
    let revision = service.revision().unwrap();
    let fresh = request_task(
        service,
        Observation::PortraitPersonBefore {
            entry_id: setup.entry1.clone(),
        },
    );
    assert_eq!(fresh.snapshot.revision, revision);
    let frame = service.execute_preview(&fresh).unwrap();
    let completion = service.complete_preview(fresh.token, Ok(frame));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
    );
    assert_eq!(
        service
            .document()
            .unwrap()
            .portrait
            .as_ref()
            .unwrap()
            .find(&setup.entry2)
            .unwrap()
            .light
            .shine,
        0.4
    );
    assert_eq!(
        service.undo_depth(),
        undo_before + 1,
        "仅提交的编辑记一步历史"
    );
    let _ = doc_before;
}

#[test]
fn free_liquify_compare_keeps_old_warp_slot_independent_and_whole_compare_baseline() {
    let root = dir("oldwarp");
    let setup = setup(&root);
    let service = &setup.service;
    // 旧手推一笔（无人物对象的独立槽）与已有新段液化并存。
    let old_stroke = OldLiquifyStroke {
        radius: 8.0,
        strength: 0.6,
        points: vec![Point::new(44.0, 36.0), Point::new(54.0, 36.0)],
    };
    service
        .apply_warp_slot(WarpSlot::manual(vec![old_stroke]))
        .unwrap();
    settle_saves(service);
    let after = render_frame(service, Observation::After);
    let liquify_before = render_frame(service, Observation::RefineLiquifyBefore);
    let before = render_frame(service, Observation::Before);
    // 自由液化对照：保留旧槽手推，只旁路新段液化。
    assert_ne!(liquify_before, before, "自由液化对照应保留旧槽手推");
    assert_ne!(liquify_before, after, "自由液化对照应旁路新段液化");
    assert_ne!(before, after, "整图基线应同时去掉旧槽与新段形变");
    // 独立自由液化对照可被重新查看且不写文档。
    let doc = service.document().unwrap();
    assert_eq!(doc.warp.as_ref().unwrap().strokes.len(), 1);
    assert_eq!(doc.refine.as_ref().unwrap().liquify.strokes.len(), 1);
    let _ = setup.shape1;
    let _ = setup.shape2;
}

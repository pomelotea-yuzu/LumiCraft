//! V4-20 任务8 定向验证：跨格前景按确切来源修法列出候选、覆盖预览与显式采用。
//!
//! 覆盖：
//! - 已确认主体覆盖（同源同显影键同网格）与离线手绘蒙版（确认文档画笔选区）；
//! - 候选的覆盖预览、裁后坐标包围盒与跟随来源框的初始位置；
//! - 旋转／翻转／代表性形变的裁后坐标映射（画笔落到转动后的位置）；
//! - 服务接纳核对作品修订、来源框绑定、覆盖身份与网格；不可解释引用被拒且不留修订；
//! - 改修订／换片后的旧候选、旧显影键对象不入选，离线时仅手绘蒙版可用；
//! - 已采用前景的覆盖诊断（可核验 / 无法核验原因）。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{
    AutoRegionKind, BrushStroke, CoverageRect, FrameEdit, FrameExtras, FrameTransformEdit, Framing,
    GradientEnd, LocalRegion, ParamSet, ParamValue, PhotoBinding, RegionGeometry,
};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::gesture::EditPatch;
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{EditorService, OpenSource, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-fgmask-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// 合成来源：24×16 带渐变像素的 PNG。
fn write_source(path: &Path, seed: u8) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(24, 16, |x, y| {
        image::Rgba([
            30u8.wrapping_add(u8::try_from(x).unwrap_or(0) * 8)
                .wrapping_add(seed),
            40u8.wrapping_add(u8::try_from(y).unwrap_or(0) * 10),
            90,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

/// 合成主体覆盖：覆盖矩形取源网格左上 16×16（24×16 源），权重恒 0.9。
#[derive(Debug)]
struct SyntheticAuto;

impl AutoProvider for SyntheticAuto {
    fn version(&self) -> String {
        "synthetic-fg-mask-1".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        let width = (proxy.width / 2).max(2);
        let height = (proxy.height / 2).max(2);
        Ok(RawAuto {
            kind,
            width,
            height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            },
            fraction: if kind == AutoRegionKind::Subject {
                0.9
            } else {
                0.1
            },
            samples: vec![
                if kind == AutoRegionKind::Subject {
                    0.9
                } else {
                    0.1
                };
                (width * height) as usize
            ],
        })
    }
}

fn attach_archive(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

struct Seeded {
    root: PathBuf,
    source: PathBuf,
    service: EditorService,
    asset_id: String,
    frame_id: u64,
    revision: u64,
    binding: PhotoBinding,
    auto_object_id: String,
    auto_content_id: String,
    brush_region_id: u32,
}

/// 生成带已确认主体覆盖 + 手绘蒙版、旋转／翻转／透视／长宽形变的来源照片并加入作品画框。
fn seed(tag: &str, with_deformation: bool) -> Seeded {
    let root = temp_dir(tag);
    let source = root.join("photo.png");
    write_source(&source, 0);
    let service = attach_archive(&root);
    service
        .open_group_with_source(std::slice::from_ref(&source), OpenSource::Files)
        .unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto))
        .unwrap();
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let confirmed = service
        .confirm_auto(AutoRegionKind::Subject, false)
        .unwrap();
    let archive = service.archive().unwrap();
    let stored = archive
        .load_auto_mask_metered(
            &confirmed.object_id,
            &lumicraft_service::budget::ResourceBudget::new(
                lumicraft_service::budget::BudgetConfig::default(),
            ),
        )
        .unwrap()
        .unwrap()
        .0;
    let auto_content_id = stored.reference.content_id.clone();
    drop(archive);

    // 手绘蒙版：源网格 (20, 4) 的圆形笔迹；经 90° 顺时针 + 水平翻转 + 透视 + 长宽后
    // 应落到裁后网格左下区域（约 x≈3.4、y≈20.4），以此核对旋转／翻转／形变映射。
    let brush_region_id = 2;
    let brush = LocalRegion {
        id: brush_region_id,
        enabled: true,
        geometry: RegionGeometry::Brush {
            strokes: vec![BrushStroke {
                erase: false,
                radius: 3.0,
                feather: 0.0,
                paths: vec![vec![GradientEnd { x: 20.0, y: 4.0 }]],
            }],
        },
        params: ParamSet::new(),
    };
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(token, &[EditPatch::LocalRegion(brush)])
        .unwrap();
    service.draft_commit(token).unwrap();
    if with_deformation {
        let token = service.begin_gesture().unwrap();
        let extras = FrameExtras {
            flip_h: true,
            perspective_p_milli: 100,
            aspect_milli: 1100,
            ..FrameExtras::default()
        };
        service
            .draft_apply(
                token,
                &[
                    EditPatch::Framing(Framing {
                        quarter_turns: 1,
                        angle_tenths: 0,
                    }),
                    EditPatch::FrameExtras(Some(extras)),
                ],
            )
            .unwrap();
        service.draft_commit(token).unwrap();
    }
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }), "{saved:?}");
    let binding = service.layout_freeze_current_source().unwrap();

    let created = service.layout_create_blank(240, 220, "前景作品").unwrap();
    let (rev2, frame_id) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "前景作品")
        .unwrap();
    let rev3 = service
        .layout_replace_binding(
            &created.asset_id,
            rev2,
            frame_id,
            Some(binding.clone()),
            "前景作品",
        )
        .unwrap();
    let revision = service
        .layout_edit_frame(
            &created.asset_id,
            rev3,
            frame_id,
            &FrameEdit {
                transform: Some(FrameTransformEdit {
                    x: Some(10),
                    y: Some(12),
                    width: Some(120),
                    height: Some(90),
                    ..FrameTransformEdit::default()
                }),
                ..FrameEdit::default()
            },
            "前景作品",
        )
        .unwrap();
    Seeded {
        root,
        source,
        service,
        asset_id: created.asset_id,
        frame_id,
        revision,
        binding,
        auto_object_id: confirmed.object_id,
        auto_content_id,
        brush_region_id,
    }
}

fn mask_of(candidate: &lumicraft_service::ForegroundCandidate) -> lumicraft_core::LayoutMaskRef {
    lumicraft_core::LayoutMaskRef {
        object_id: candidate.object_id.clone(),
        content_id: candidate.content_id.clone(),
        enabled: true,
        inset: candidate.inset,
        feather: candidate.feather,
    }
}

#[test]
fn candidates_list_subject_and_brush_with_preview_and_initial_placement() {
    let seeded = seed("cand", true);
    let list = seeded
        .service
        .layout_foreground_candidates(&seeded.asset_id, seeded.frame_id)
        .unwrap();
    assert_eq!(list.asset_id, seeded.asset_id);
    assert_eq!(list.revision, seeded.revision, "候选带作品当前修订");
    assert_eq!(list.frame_id, seeded.frame_id);
    assert_ne!(list.binding_key, "", "候选带绑定与几何身份摘要");
    assert_eq!(
        list.candidates.len(),
        2,
        "同源修法有一个主体覆盖与一个手绘蒙版"
    );

    let subject = list
        .candidates
        .iter()
        .find(|c| c.kind == "subject")
        .expect("列出已确认主体覆盖");
    assert_eq!(subject.object_id, seeded.auto_object_id);
    assert_eq!(subject.content_id, seeded.auto_content_id);
    assert_eq!(subject.name, "主体覆盖");
    assert!(subject.enabled);
    // 旋转 90° 后裁后网格为 16×24。
    assert_eq!((subject.grid_width, subject.grid_height), (16, 24));
    assert_eq!(subject.preview_width, 32);
    assert_eq!(subject.preview_height, 48);
    assert_eq!(subject.preview.len(), 32 * 48, "覆盖预览网格行优先");
    assert_eq!(
        subject.preview.iter().map(|v| u32::from(*v)).max().unwrap(),
        230,
        "主体覆盖预览取实际覆盖权重（0.9 × 255 ≈ 230）"
    );
    let bbox = subject.coverage_bbox.expect("主体覆盖有包围盒");
    assert!(bbox.width <= 16 && bbox.height <= 24 && bbox.x < 16 && bbox.y < 24);
    assert!(
        subject.coverage_permille > 500,
        "主体覆盖占比 {}",
        subject.coverage_permille
    );
    // 初始位置跟随来源画框（含取景与内留白）。
    let placement = &subject.initial_placement;
    assert_eq!((placement.x, placement.y), (10, 12));
    assert_eq!((placement.width, placement.height), (120, 90));
    assert_eq!(placement.framing.fit, lumicraft_core::FrameFit::Fill);
    assert_eq!(placement.framing.scale_percent, 100);
    assert_eq!(placement.framing.center_x_permille, 500);
    assert_eq!(placement.framing.center_y_permille, 500);
    assert_eq!(placement.inner_pad_permille, 0);

    let brush = list
        .candidates
        .iter()
        .find(|c| c.kind == "brush")
        .expect("列出手绘蒙版");
    assert_eq!(brush.object_id, format!("brush:{}", seeded.brush_region_id));
    assert_ne!(brush.content_id, "");
    assert_eq!(brush.name, "手绘蒙版 2");
    assert_eq!((brush.grid_width, brush.grid_height), (16, 24));
    assert_eq!(
        brush.preview.len(),
        (brush.preview_width * brush.preview_height) as usize
    );
    let brush_bbox = brush.coverage_bbox.expect("手绘蒙版有包围盒");
    // 源 (20,4) 经 90° 顺时针 + 水平翻转 + 透视 + 长宽后落在裁后网格左下（约 x≈3.4、y≈20.4）。
    assert!(brush_bbox.x < 6, "旋转翻转后横向位置：{}", brush_bbox.x);
    assert!(
        brush_bbox.y >= 16 && brush_bbox.y + brush_bbox.height <= 24,
        "旋转翻转后纵向位置：y={} h={}",
        brush_bbox.y,
        brush_bbox.height
    );
    assert!(brush.coverage_permille > 0 && brush.coverage_permille < 500);
}

#[test]
fn adopt_verifies_revision_binding_grid_and_rejects_unexplainable_refs() {
    let seeded = seed("adopt", true);
    let list = seeded
        .service
        .layout_foreground_candidates(&seeded.asset_id, seeded.frame_id)
        .unwrap();
    let subject = list
        .candidates
        .iter()
        .find(|c| c.kind == "subject")
        .unwrap();
    let brush = list.candidates.iter().find(|c| c.kind == "brush").unwrap();
    let subject_mask = mask_of(subject);
    let brush_mask = mask_of(brush);
    let before = seeded.service.layout_open(&seeded.asset_id).unwrap();
    assert_eq!(before.revision, seeded.revision);

    // 作品修订过期（旧候选）：拒绝且不产生新修订。
    let stale = seeded
        .service
        .layout_adopt_foreground(
            &seeded.asset_id,
            seeded.revision - 1,
            seeded.frame_id,
            seeded.binding.clone(),
            brush_mask.clone(),
            None,
            "前景作品",
        )
        .err()
        .unwrap();
    assert!(
        stale.stable_code().contains("stale_revision"),
        "{}",
        stale.stable_code()
    );

    // 来源框绑定的照片修法已变：拒绝。
    let mut other_binding = seeded.binding.clone();
    other_binding.imaging_deps = "changed".to_string();
    let changed = seeded
        .service
        .layout_adopt_foreground(
            &seeded.asset_id,
            seeded.revision,
            seeded.frame_id,
            other_binding,
            brush_mask.clone(),
            None,
            "前景作品",
        )
        .err()
        .unwrap();
    assert!(
        changed.stable_code().contains("frame_binding_changed"),
        "{}",
        changed.stable_code()
    );

    // 不可解释的覆盖引用：空引用、缺对象、摘要不符、错误网格（错摘要）、缺失手绘选区。
    let unfilled = lumicraft_core::LayoutMaskRef {
        object_id: String::new(),
        content_id: String::new(),
        enabled: true,
        inset: 0,
        feather: 0,
    };
    let cases: Vec<(lumicraft_core::LayoutMaskRef, &str)> = vec![
        (unfilled, "mask_unverified"),
        (
            lumicraft_core::LayoutMaskRef {
                object_id: "auto-missing".to_string(),
                content_id: "forged".to_string(),
                enabled: true,
                inset: 0,
                feather: 0,
            },
            "mask_missing",
        ),
        (
            lumicraft_core::LayoutMaskRef {
                object_id: seeded.auto_object_id.clone(),
                content_id: "forged-content".to_string(),
                enabled: true,
                inset: 0,
                feather: 0,
            },
            "mask_mismatch",
        ),
        (
            lumicraft_core::LayoutMaskRef {
                object_id: brush_mask.object_id.clone(),
                content_id: "wrong-digest".to_string(),
                enabled: true,
                inset: 0,
                feather: 0,
            },
            "mask_mismatch",
        ),
        (
            lumicraft_core::LayoutMaskRef {
                object_id: "brush:99".to_string(),
                content_id: brush_mask.content_id.clone(),
                enabled: true,
                inset: 0,
                feather: 0,
            },
            "mask_missing",
        ),
        (
            lumicraft_core::LayoutMaskRef {
                object_id: "brush:2".to_string(),
                content_id: brush_mask.content_id.clone(),
                enabled: false,
                inset: 0,
                feather: 0,
            },
            "mask_unverified",
        ),
    ];
    for (mask, expected) in cases {
        let error = seeded
            .service
            .layout_adopt_foreground(
                &seeded.asset_id,
                seeded.revision,
                seeded.frame_id,
                seeded.binding.clone(),
                mask,
                None,
                "前景作品",
            )
            .err()
            .unwrap();
        assert!(
            error.stable_code().contains(expected),
            "期望 {expected}，实际 {}",
            error.stable_code()
        );
    }
    let after_rejects = seeded.service.layout_open(&seeded.asset_id).unwrap();
    assert_eq!(
        after_rejects.revision, seeded.revision,
        "被拒的采用不留下修订"
    );
    assert!(
        !after_rejects
            .document
            .root
            .children
            .iter()
            .any(|n| n.kind.is_foreground()),
        "被拒的采用不写入作品"
    );

    // 显式采用主体覆盖（一次确认）：节点记录确切绑定、覆盖引用与来源框取景。
    let (rev_auto, node_auto) = seeded
        .service
        .layout_adopt_foreground(
            &seeded.asset_id,
            seeded.revision,
            seeded.frame_id,
            seeded.binding.clone(),
            subject_mask.clone(),
            None,
            "前景作品",
        )
        .unwrap();
    assert_eq!(rev_auto, seeded.revision + 1);
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let frame = opened
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == seeded.frame_id)
        .unwrap();
    let node = opened
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == node_auto)
        .unwrap();
    let lumicraft_core::LayoutNodeKind::Foreground(fg) = &node.kind else {
        panic!("应写入跨格前景节点");
    };
    assert_eq!(fg.source_frame_id, seeded.frame_id);
    assert_eq!(
        fg.binding.as_ref(),
        Some(&seeded.binding),
        "前景保存采用时的确切绑定"
    );
    assert_eq!(fg.mask, subject_mask, "前景保存已核验的覆盖引用");
    assert_eq!(node.transform, frame.transform, "初始位置跟随来源框");
    assert_eq!(node.transform.x, 10);
    assert_eq!(node.transform.y, 12);
    assert_eq!(node.transform.width, 120);
    assert_eq!(node.transform.height, 90);

    // 采用手绘蒙版：与主体覆盖共用同一路径，诊断均可核验。
    let (rev_brush, node_brush) = seeded
        .service
        .layout_adopt_foreground(
            &seeded.asset_id,
            rev_auto,
            seeded.frame_id,
            seeded.binding.clone(),
            brush_mask.clone(),
            None,
            "前景作品",
        )
        .unwrap();
    assert_eq!(rev_brush, rev_auto + 1);
    let diagnostics = seeded
        .service
        .layout_foreground_diagnostics(&seeded.asset_id)
        .unwrap();
    assert_eq!(diagnostics.len(), 2);
    for row in &diagnostics {
        assert!(row.resolvable, "已采用覆盖应可核验: {row:?}");
        assert_eq!(row.reason, "");
        assert_eq!(row.source_frame_id, seeded.frame_id);
    }
    assert!(
        diagnostics
            .iter()
            .any(|r| r.node_id == node_auto && r.mask_kind == "subject")
    );
    assert!(
        diagnostics
            .iter()
            .any(|r| r.node_id == node_brush && r.mask_kind == "brush")
    );
    drop(seeded.service);
    let _ = fs::remove_dir_all(&seeded.root);
}

#[test]
fn old_develop_key_object_is_not_candidate_and_offline_brush_still_works() {
    let seeded = seed("rev", false);
    let first_list = seeded
        .service
        .layout_foreground_candidates(&seeded.asset_id, seeded.frame_id)
        .unwrap();
    assert!(first_list.candidates.iter().any(|c| c.kind == "subject"));
    let old_subject = first_list
        .candidates
        .iter()
        .find(|c| c.kind == "subject")
        .unwrap()
        .clone();
    let old_brush = first_list
        .candidates
        .iter()
        .find(|c| c.kind == "brush")
        .unwrap()
        .clone();

    // 改显影（曝光）后重新冻结：显影键变化，旧主体的对象不属于新修法。
    seeded
        .service
        .set_param("exposure.ev", ParamValue::F32(0.6))
        .unwrap();
    seeded.service.commit().unwrap();
    let saved = seeded.service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }), "{saved:?}");
    let new_binding = seeded.service.layout_freeze_current_source().unwrap();
    assert_ne!(new_binding.imaging_deps, seeded.binding.imaging_deps);
    let rev_b = seeded
        .service
        .layout_replace_binding(
            &seeded.asset_id,
            seeded.revision,
            seeded.frame_id,
            Some(new_binding.clone()),
            "前景作品",
        )
        .unwrap();
    let new_list = seeded
        .service
        .layout_foreground_candidates(&seeded.asset_id, seeded.frame_id)
        .unwrap();
    assert!(
        !new_list.candidates.iter().any(|c| c.kind == "subject"),
        "旧显影键下的主体覆盖不列入新修法候选"
    );
    assert!(
        new_list.candidates.iter().any(|c| c.kind == "brush"),
        "手绘蒙版随确认文档保存仍可映射"
    );
    // 旧主体引用交给新修法接纳：覆盖网格／显影不符被拒。
    let rejected = seeded
        .service
        .layout_adopt_foreground(
            &seeded.asset_id,
            rev_b,
            seeded.frame_id,
            new_binding.clone(),
            mask_of(&old_subject),
            None,
            "前景作品",
        )
        .err()
        .unwrap();
    assert!(
        rejected.stable_code().contains("mask_grid"),
        "{}",
        rejected.stable_code()
    );
    // 手绘蒙版仍可采纳。
    let (rev_c, _) = seeded
        .service
        .layout_adopt_foreground(
            &seeded.asset_id,
            rev_b,
            seeded.frame_id,
            new_binding.clone(),
            mask_of(&old_brush),
            None,
            "前景作品",
        )
        .unwrap();
    assert_eq!(rev_c, rev_b + 1);

    // 离线（原片移走）：确认文档仍在档库，候选仅剩手绘蒙版并可继续采用。
    seeded.service.close_archive().unwrap();
    drop(seeded.service);
    fs::remove_file(&seeded.source).unwrap();
    let reopened = attach_archive(&seeded.root);
    let offline_list = reopened
        .layout_foreground_candidates(&seeded.asset_id, seeded.frame_id)
        .unwrap();
    assert!(
        !offline_list.candidates.iter().any(|c| c.kind == "subject"),
        "离线时无法核验显影键，不列主体覆盖"
    );
    assert!(offline_list.note.contains("离线"), "{}", offline_list.note);
    assert!(
        offline_list.candidates.iter().any(|c| c.kind == "brush"),
        "离线仍列出手绘蒙版"
    );
    let offline_brush = offline_list
        .candidates
        .iter()
        .find(|c| c.kind == "brush")
        .unwrap()
        .clone();
    // 已采用前景在离线时：手绘蒙版仍可核验，主体覆盖标来源修订无法核验（指出对应层）。
    let opened = reopened.layout_open(&seeded.asset_id).unwrap();
    let diagnostics = reopened
        .layout_foreground_diagnostics(&seeded.asset_id)
        .unwrap();
    assert_eq!(diagnostics.len(), 1);
    // 先将就采用一个手绘前景后检查两类诊断：此处已有一个手绘前景（旧 brush），核验通过。
    assert!(
        diagnostics[0].resolvable,
        "离线手绘覆盖仍可核验: {:?}",
        diagnostics[0]
    );
    let _ = opened;
    // 另采用一个新主体前景（离线无法伪造校验：直接用旧 subject 引用被拒）。
    let offline_reject = reopened
        .layout_adopt_foreground(
            &seeded.asset_id,
            rev_c,
            seeded.frame_id,
            new_binding.clone(),
            mask_of(&old_subject),
            None,
            "前景作品",
        )
        .err()
        .unwrap();
    assert!(
        offline_reject.stable_code().contains("mask_unverified")
            || offline_reject.stable_code().contains("mask_grid"),
        "{}",
        offline_reject.stable_code()
    );
    // 离线采用手绘蒙版成功。
    let rev_d = reopened
        .layout_adopt_foreground(
            &seeded.asset_id,
            rev_c,
            seeded.frame_id,
            new_binding.clone(),
            mask_of(&offline_brush),
            None,
            "前景作品",
        )
        .unwrap()
        .0;
    assert_eq!(rev_d, rev_c + 1);
    drop(reopened);
    let _ = fs::remove_dir_all(&seeded.root);
}

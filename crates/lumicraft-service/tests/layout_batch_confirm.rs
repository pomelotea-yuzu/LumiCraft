//! V4-20 任务7 定向验证：事务化生成作品、行→作品映射、重复确认查回、单行生成与整批撤回。
//!
//! 覆盖：暂缓无效/排除行并保留原因、生成独立作品带入单行取景与绑定、丢回执重试查回原作品、
//! 修复后单行生成、已有独立编辑时列出受影响作品并保留整次创建、撤回移回可再确认草稿状态、
//! 已接纳出片任务在撤回后仍可按冻结场景执行。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::{FrameFraming, FrameTransform, PendingPhoto};
use lumicraft_service::{BatchRowEdit, EditorService, OpenSource, RowState, SaveState};
use sha2::{Digest, Sha256};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-bconf-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(48, 64, |x, y| {
        image::Rgb([
            seed.wrapping_mul(u8::try_from(x).unwrap_or(u8::MAX)),
            seed.wrapping_mul(u8::try_from(y).unwrap_or(u8::MAX)),
            seed,
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn new_service(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

fn seed_photo(service: &EditorService, path: &Path, ev: f32) -> lumicraft_core::PhotoBinding {
    let paths = [path.to_path_buf()];
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    service
        .set_param("exposure.ev", lumicraft_core::ParamValue::F32(ev))
        .unwrap();
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }), "{saved:?}");
    let _ = service.variant_info();
    service.layout_freeze_current_source().unwrap()
}

fn pending(binding: &lumicraft_core::PhotoBinding, item_id: &str, name: &str) -> PendingPhoto {
    PendingPhoto {
        content_id: binding.content_id.clone(),
        variant_id: binding.variant_id.clone(),
        revision: binding.revision,
        display_name: name.to_string(),
        item_id: item_id.to_string(),
        source_photo_id: format!("photo-{item_id}"),
        source_revision: binding.revision,
        verified: true,
        unavailable_reason: String::new(),
    }
}

/// 40×20 单框模板：唯一画框铺满画布（无题签/文字，预览与出片不依赖字形装配器）。
fn seed_template(service: &EditorService) -> String {
    let work = service.layout_create_blank(40, 20, "确认模板").unwrap();
    let (rev2, frame_id) = service
        .layout_add_empty_frame(&work.asset_id, work.revision, "确认模板")
        .unwrap();
    let opened = service.layout_open(&work.asset_id).unwrap();
    let mut document = opened.document;
    for node in &mut document.root.children {
        if node.node_id == frame_id {
            node.transform = FrameTransform {
                x: 0,
                y: 0,
                width: 40,
                height: 20,
                ..FrameTransform::default()
            };
        }
    }
    let rev3 = service
        .layout_commit_step(&work.asset_id, rev2, "确认模板", &document, "")
        .unwrap();
    let (tpl_id, _) = service
        .layout_save_as_template(
            &work.asset_id,
            rev3,
            "",
            0,
            "确认模板",
            &lumicraft_core::TemplateSaveOptions::default(),
        )
        .unwrap();
    tpl_id
}

#[test]
fn confirm_creates_works_skips_invalid_and_supports_retry_single_and_withdraw() {
    let root = temp_dir("confirm");
    let src = root.join("src.png");
    std::fs::write(&src, png(3)).unwrap();
    let service = new_service(&root);
    let binding = seed_photo(&service, &src, 0.2);
    let tpl_id = seed_template(&service);

    // 一份稍后才放进来的照片：行先不可用，重连后可单独生成。
    let late_bytes = png(9);
    let digest = Sha256::digest(&late_bytes);
    let mut late_sha = String::new();
    for byte in &digest {
        use std::fmt::Write as _;
        let _ = write!(late_sha, "{byte:02x}");
    }
    let photos = vec![
        pending(&binding, "row-0", "横图.png"),
        pending(&binding, "row-1", "竖图.png"),
        PendingPhoto {
            content_id: "lost-content".to_string(),
            variant_id: String::new(),
            revision: 0,
            display_name: "失联.png".to_string(),
            item_id: "row-2".to_string(),
            source_photo_id: "photo-2".to_string(),
            source_revision: 0,
            verified: false,
            unavailable_reason: "source.missing".to_string(),
        },
        PendingPhoto {
            content_id: late_sha.clone(),
            variant_id: String::new(),
            revision: 0,
            display_name: "迟到.png".to_string(),
            item_id: "row-3".to_string(),
            source_photo_id: "photo-3".to_string(),
            source_revision: 0,
            verified: true,
            unavailable_reason: String::new(),
        },
    ];
    let draft = service
        .layout_batch_create(&tpl_id, 1, "curation", &photos)
        .unwrap();
    let row_ids: Vec<String> = draft.rows.iter().map(|row| row.row_id.clone()).collect();
    assert_eq!(row_ids.len(), 4);
    assert!(draft.rows[0].usable && draft.rows[1].usable);
    assert!(!draft.rows[2].usable && !draft.rows[3].usable);

    // 给第一行加取景微调，排除第二行。
    let draft = service
        .layout_batch_edit_row(
            &draft.draft_id,
            1,
            &row_ids[0],
            &BatchRowEdit {
                framing: Some(FrameFraming {
                    fit: lumicraft_core::FrameFit::Fill,
                    scale_percent: 150,
                    center_x_permille: 700,
                    center_y_permille: 500,
                }),
                ..BatchRowEdit::default()
            },
        )
        .unwrap();
    let draft = service
        .layout_batch_edit_row(
            &draft.draft_id,
            2,
            &row_ids[1],
            &BatchRowEdit {
                excluded: Some(true),
                ..BatchRowEdit::default()
            },
        )
        .unwrap();
    let base_revision = draft.revision;
    let works_before = service
        .layout_list(lumicraft_service::LayoutAssetKind::Work)
        .unwrap()
        .len();

    // 生成作品：仅有效且纳入的第一行实际创建；排除/失联/缺件行暂缓并保留原因。
    let report = service
        .layout_batch_confirm(&draft.draft_id, base_revision, &row_ids, "套版")
        .unwrap();
    assert!(!report.duplicate);
    assert_ne!(report.creation_id, "");
    assert_eq!(report.created.len(), 1, "仅第一行有效纳入");
    let work0 = report.created[0].work_asset_id.clone();
    assert_eq!(report.created[0].row_id, row_ids[0]);
    assert_eq!(report.created[0].display_name, "套版 · 横图.png");
    assert_eq!(report.skipped.len(), 3);
    let skipped_reason = |row_id: &str| {
        report
            .skipped
            .iter()
            .find(|item| item.row_id == row_id)
            .map(|item| item.reason.clone())
            .unwrap()
    };
    assert_eq!(skipped_reason(&row_ids[1]), "layout_batch.excluded");
    assert_eq!(skipped_reason(&row_ids[2]), "source.missing");
    assert_ne!(skipped_reason(&row_ids[3]), "");
    // 草稿回填行→作品映射与创建记录，修订推进。
    assert_eq!(report.draft.revision, base_revision + 1);
    assert_eq!(report.draft.rows[0].work_asset_id, work0);
    assert_eq!(report.draft.rows[1].work_asset_id, "");
    assert_eq!(report.draft.creations.len(), 1);
    assert_eq!(report.draft.creations[0].creation_id, report.creation_id);
    assert_eq!(report.draft.creations[0].draft_revision, base_revision);
    assert_eq!(report.draft.creations[0].rows.len(), 1);
    service
        .layout_batch_open(&draft.draft_id)
        .unwrap()
        .creations
        .first()
        .unwrap();
    // 独立作品带入该行绑定与取景微调，成为可独立续编的作品。
    let work_record = service.layout_open(&work0).unwrap();
    assert_eq!(work_record.display_name, "套版 · 横图.png");
    assert_eq!(work_record.revision, 1);
    let frame = &work_record.document.root.children[0];
    match &frame.kind {
        lumicraft_core::LayoutNodeKind::Frame {
            framing,
            binding: b,
            ..
        } => {
            assert_eq!(
                *framing,
                FrameFraming {
                    fit: lumicraft_core::FrameFit::Fill,
                    scale_percent: 150,
                    center_x_permille: 700,
                    center_y_permille: 500,
                }
            );
            assert_eq!(b.as_ref().unwrap().content_id, binding.content_id);
        }
        _ => panic!("应为画框"),
    }
    let works_after = service
        .layout_list(lumicraft_service::LayoutAssetKind::Work)
        .unwrap();
    assert_eq!(works_after.len(), works_before + 1);

    // 丢回执重试：同一草稿修订与同一纳入行集合 → 查回原作品，不重复创建。
    let retried = service
        .layout_batch_confirm(&draft.draft_id, base_revision, &row_ids, "套版")
        .unwrap();
    assert!(retried.duplicate);
    assert_eq!(retried.creation_id, report.creation_id);
    assert_eq!(retried.created.len(), 1);
    assert_eq!(retried.created[0].work_asset_id, work0);
    assert_eq!(
        service
            .layout_list(lumicraft_service::LayoutAssetKind::Work)
            .unwrap()
            .len(),
        works_before + 1,
        "重复确认不重复创建"
    );
    // 不同纳入行或过期修订：按草稿修订拒绝。
    let stale = service
        .layout_batch_confirm(&draft.draft_id, base_revision, &row_ids[..1], "套版")
        .err()
        .unwrap();
    assert!(stale.stable_code().contains("layout_batch.stale"));
    // 重开草稿可见行→作品映射（丢回执可查回原作品）。
    let reopened = service.layout_batch_open(&draft.draft_id).unwrap();
    assert_eq!(reopened.rows[0].work_asset_id, work0);
    assert_eq!(reopened.creations[0].rows[0].work_asset_id, work0);
    // 已生成行再次提交 → 暂缓 already_created。
    let again = service
        .layout_batch_confirm(
            &draft.draft_id,
            reopened.revision,
            &[row_ids[0].clone()],
            "套版",
        )
        .unwrap();
    assert_eq!(
        again.created,
        Vec::<lumicraft_service::BatchConfirmCreated>::new()
    );
    assert_eq!(again.skipped[0].reason, "layout_batch.already_created");

    // 修复失联行（重连原片）后单独生成该行。
    let late_path = root.join("late").join("late.png");
    std::fs::create_dir_all(late_path.parent().unwrap()).unwrap();
    std::fs::write(&late_path, &late_bytes).unwrap();
    let fixed = service
        .layout_batch_relink_row(&draft.draft_id, reopened.revision, &row_ids[3], &late_path)
        .unwrap();
    assert!(fixed.rows[3].usable, "重连后第 4 行恢复可用");
    let single = service
        .layout_batch_confirm(
            &fixed.draft_id,
            fixed.revision,
            &[row_ids[3].clone()],
            "套版",
        )
        .unwrap();
    assert_eq!(single.created.len(), 1);
    let work3 = single.created[0].work_asset_id.clone();
    assert_ne!(work3, work0);
    assert_eq!(single.skipped.len(), 0);
    assert_eq!(single.draft.creations.len(), 2);
    assert_eq!(single.draft.rows[3].work_asset_id, work3);

    // 已有独立编辑时撤回：列出受影响作品并保留整次创建结果。
    let edited_work = service
        .layout_edit_frame(
            &work0,
            1,
            work0_frame_id(&service, &work0),
            &lumicraft_core::FrameEdit {
                border: Some(lumicraft_core::FrameBorderEdit {
                    radius_permille: Some(120),
                    ..lumicraft_core::FrameBorderEdit::default()
                }),
                ..lumicraft_core::FrameEdit::default()
            },
            "套版 · 横图.png",
        )
        .unwrap();
    assert_eq!(edited_work, 2);
    let blocked = service
        .layout_batch_withdraw(
            &single.draft.draft_id,
            single.draft.revision,
            &report.creation_id,
        )
        .unwrap();
    assert!(!blocked.withdrawn, "有独立编辑的作品阻止整批撤回");
    assert_eq!(blocked.edited.len(), 1);
    assert_eq!(blocked.edited[0].work_asset_id, work0);
    assert_eq!(blocked.edited[0].display_name, "套版 · 横图.png");
    assert_eq!(blocked.edited[0].revision, 2);
    assert_eq!(blocked.removed_works, Vec::<String>::new());
    assert_eq!(blocked.draft.creations.len(), 2, "整次创建结果保留");
    assert!(service.layout_open(&work0).is_ok());
    assert_eq!(
        service
            .layout_batch_open(&single.draft.draft_id)
            .unwrap()
            .revision,
        single.draft.revision
    );

    // 对无独立编辑的第二次创建：先冻结已接纳出片任务，再整批撤回。
    let out_dir = root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let ticket = service
        .layout_export_freeze(&work3, &out_dir, 40, "png", "撤回仍出片")
        .unwrap();
    let withdrawn = service
        .layout_batch_withdraw(
            &single.draft.draft_id,
            single.draft.revision,
            &single.creation_id,
        )
        .unwrap();
    assert!(withdrawn.withdrawn);
    assert_eq!(withdrawn.removed_works, vec![work3.clone()]);
    let draft_after = withdrawn.draft;
    assert_eq!(draft_after.revision, single.draft.revision + 1);
    assert_eq!(draft_after.creations.len(), 1, "只移除该次创建记录");
    assert!(
        draft_after.rows[3].work_asset_id.is_empty(),
        "移回可再确认状态"
    );
    assert!(draft_after.rows[3].usable, "行仍可用于再次确认");
    assert!(service.layout_open(&work3).is_err(), "创建的作品记录已移除");
    assert!(service.layout_open(&work0).is_ok(), "其他创建记录保留");
    // 已接纳的出片任务仍按冻结场景执行，已发布文件照常可查。
    let run = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        run.rows[0].state,
        RowState::Published,
        "原因: {:?}",
        run.rows[0].reason
    );
    let published = out_dir.join(&run.rows[0].file_name);
    assert!(published.is_file());
    let image = image::load_from_memory(&std::fs::read(&published).unwrap())
        .unwrap()
        .to_rgba8();
    assert_eq!(image.dimensions(), (40, 20));
    // 原片与照片修法照常可查（绑定仍在档库可解析）。
    let reseed = service.layout_open(&work0).unwrap();
    assert!(reseed.document.validate().is_ok());
    // 撤回后可重新确认该行（新创建记录、新作品）。
    let reconfirm = service
        .layout_batch_confirm(
            &draft_after.draft_id,
            draft_after.revision,
            &[row_ids[3].clone()],
            "套版",
        )
        .unwrap();
    assert_eq!(reconfirm.created.len(), 1);
    assert_ne!(reconfirm.creation_id, single.creation_id);
    assert_ne!(reconfirm.created[0].work_asset_id, work3);
    drop(service);
    std::fs::remove_dir_all(&root).ok();
}

fn work0_frame_id(service: &EditorService, work_id: &str) -> u64 {
    service.layout_open(work_id).unwrap().document.frame_ids()[0]
}

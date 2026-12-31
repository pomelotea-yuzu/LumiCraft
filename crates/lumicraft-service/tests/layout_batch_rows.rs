//! V4-20 任务6 定向验证：套版草稿清单与单行设置、实际版式预览、来源处理。
//!
//! 覆盖：按行显示文件/修法/状态/取景、所选行实际版式预览（与整幅出片同求值）、
//! 单行取景微调与题签覆盖、排除与恢复保留原设置、重开后单行设置持久且他行不受影响、
//! 缺件行重试/重连原片后恢复可用。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::PendingPhoto;
use lumicraft_service::{EditorService, OpenSource, SaveState};
use sha2::{Digest, Sha256};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-brows-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_service(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

/// 假 Core Text 装配器：装配返回固定布局，光栅返回固定 8×4 全白覆盖率。
fn fake_glyphs(dir: &Path) -> PathBuf {
    let path = dir.join("fake-glyphs.sh");
    std::fs::write(
        &path,
        "#!/bin/sh\nraster=\"\"\ntext=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  if [ \"$1\" = \"--text\" ]; then shift; text=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  if [ -n \"$text\" ]; then\n    head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\n  else\n    head -c 32 /dev/zero >> \"$raster\"\n  fi\nelse\n  printf '%s' '{\"text\":\"caption\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{\"glyphs\":[{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}]}]}'\nfi\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// 16×8 二分色图：左半纯红，右半纯蓝（便于核对取景位移）。
fn two_tone_png() -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(16, 8, |x, _y| {
        if x < 8 {
            image::Rgb([255, 0, 0])
        } else {
            image::Rgb([0, 0, 255])
        }
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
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

/// 建一个 40×20 单框模板：框铺满画布 + 一个题签（默认字段，白色 24px）。
fn seed_template(service: &EditorService, root: &Path) -> String {
    let work = service.layout_create_blank(40, 20, "行预览模板").unwrap();
    let (rev2, frame_id) = service
        .layout_add_empty_frame(&work.asset_id, work.revision, "行预览模板")
        .unwrap();
    let opened = service.layout_open(&work.asset_id).unwrap();
    let mut document = opened.document;
    // 把唯一画框调整为铺满画布（模板默认取景：Fill/100%/中心 500,500）。
    for node in &mut document.root.children {
        if node.node_id == frame_id {
            node.transform = lumicraft_core::FrameTransform {
                x: 0,
                y: 0,
                width: 40,
                height: 20,
                ..lumicraft_core::FrameTransform::default()
            };
        }
    }
    document.root.children.push(lumicraft_core::LayoutNode {
        node_id: frame_id + 1,
        name: "题签".to_string(),
        kind: lumicraft_core::LayoutNodeKind::Caption(lumicraft_core::Caption {
            source_frame_id: frame_id,
            fields: vec![
                lumicraft_core::CaptionField {
                    kind: lumicraft_core::ExifFieldKind::Iso,
                    format: String::new(),
                    value: lumicraft_core::CaptionFieldValue::Auto,
                },
                lumicraft_core::CaptionField {
                    kind: lumicraft_core::ExifFieldKind::Date,
                    format: String::new(),
                    value: lumicraft_core::CaptionFieldValue::Auto,
                },
            ],
            style: lumicraft_core::CaptionStyle::default(),
            missing: lumicraft_core::CaptionMissingPolicy::default(),
        }),
        transform: lumicraft_core::FrameTransform {
            x: 0,
            y: 12,
            width: 40,
            height: 8,
            ..lumicraft_core::FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let rev3 = service
        .layout_commit_step(&work.asset_id, rev2, "行预览模板", &document, "")
        .unwrap();
    service.set_coretext_binary(Some(fake_glyphs(root)));
    let (tpl_id, _) = service
        .layout_save_as_template(
            &work.asset_id,
            rev3,
            "",
            0,
            "行预览模板",
            &lumicraft_core::TemplateSaveOptions::default(),
        )
        .unwrap();
    tpl_id
}

fn pixel(image: &image::RgbaImage, x: u32, y: u32) -> [u8; 4] {
    image.get_pixel(x, y).0
}

#[test]
fn row_framing_caption_override_exclude_restore_and_reopen() {
    let root = temp_dir("rows");
    let src = root.join("tone.png");
    std::fs::write(&src, two_tone_png()).unwrap();
    let service = new_service(&root);
    let binding = seed_photo(&service, &src, 0.0);
    let tpl_id = seed_template(&service, &root);
    let photos = vec![
        pending(&binding, "row-a", "横图.png"),
        pending(&binding, "row-b", "竖图.png"),
    ];
    let draft = service
        .layout_batch_create(&tpl_id, 1, "curation", &photos)
        .unwrap();
    let row_ids: Vec<String> = draft.rows.iter().map(|row| row.row_id.clone()).collect();
    assert_eq!(row_ids.len(), 2);
    let row_a = row_ids[0].clone();
    let row_b = row_ids[1].clone();

    // 默认取景：预览 40×20，左半画布取到照片左半（红），题签无文字（PNG 无 EXIF 且省略策略）。
    let preview = service
        .layout_batch_row_preview(&draft.draft_id, &row_a, 40)
        .unwrap();
    let image = image::load_from_memory(&preview).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (40, 20));
    let left = pixel(&image, 8, 4);
    assert_eq!(left[3], 255);
    assert!(
        left[0] > 200 && left[2] < 60,
        "默认取景取到左半红色: {left:?}"
    );
    let no_text = pixel(&image, 8, 15);
    assert!(
        no_text[3] == 255 && !(no_text[0] > 200 && no_text[1] > 200),
        "题签无内容时不绘制文字: {no_text:?}"
    );

    // 单行取景微调：中心移到 900（看右半蓝），只影响该行。
    let edited = service
        .layout_batch_edit_row(
            &draft.draft_id,
            1,
            &row_a,
            &lumicraft_service::BatchRowEdit {
                framing: Some(lumicraft_core::FrameFraming {
                    fit: lumicraft_core::FrameFit::Fill,
                    scale_percent: 200,
                    center_x_permille: 900,
                    center_y_permille: 500,
                }),
                ..lumicraft_service::BatchRowEdit::default()
            },
        )
        .unwrap();
    assert_eq!(edited.revision, 2);
    assert_eq!(
        edited
            .row(&row_a)
            .unwrap()
            .framing
            .as_ref()
            .unwrap()
            .center_x_permille,
        900
    );
    assert!(
        edited.row(&row_b).unwrap().framing.is_none(),
        "其他行未受影响"
    );
    let preview = service
        .layout_batch_row_preview(&draft.draft_id, &row_a, 40)
        .unwrap();
    let image = image::load_from_memory(&preview).unwrap().to_rgba8();
    let shifted = pixel(&image, 8, 4);
    assert_eq!(shifted[3], 255);
    assert!(
        shifted[2] > 200 && shifted[0] < 60,
        "取景中心右移取到蓝色: {shifted:?}"
    );

    // 单行题签覆盖（含留空）：iso 覆盖为 HELLO → 题签框出现字形像素；日期留空不占位。
    let edited = service
        .layout_batch_edit_row(
            &draft.draft_id,
            2,
            &row_a,
            &lumicraft_service::BatchRowEdit {
                caption_override: Some(lumicraft_service::BatchCaptionOverride {
                    kind: "iso".to_string(),
                    text: "HELLO".to_string(),
                }),
                ..lumicraft_service::BatchRowEdit::default()
            },
        )
        .unwrap();
    assert_eq!(edited.revision, 3);
    let edited = service
        .layout_batch_edit_row(
            &draft.draft_id,
            3,
            &row_a,
            &lumicraft_service::BatchRowEdit {
                caption_override: Some(lumicraft_service::BatchCaptionOverride {
                    kind: "date".to_string(),
                    text: String::new(),
                }),
                ..lumicraft_service::BatchRowEdit::default()
            },
        )
        .unwrap();
    assert_eq!(
        edited.row(&row_a).unwrap().caption_overrides,
        vec![
            ("iso".to_string(), "HELLO".to_string()),
            ("date".to_string(), String::new()),
        ]
    );
    let preview = service
        .layout_batch_row_preview(&draft.draft_id, &row_a, 40)
        .unwrap();
    let image = image::load_from_memory(&preview).unwrap().to_rgba8();
    let text_pixel = pixel(&image, 8, 15);
    assert_eq!(text_pixel[3], 255, "题签覆盖后按实际字形排版显示");
    assert!(
        text_pixel[0] > 200 && text_pixel[1] > 200 && text_pixel[2] > 200,
        "题签字色默认白: {text_pixel:?}"
    );
    // 第二行保持无覆盖（不受第一行题签调整影响）。
    let preview_b = service
        .layout_batch_row_preview(&draft.draft_id, &row_b, 40)
        .unwrap();
    let image_b = image::load_from_memory(&preview_b).unwrap().to_rgba8();
    let row_b_text = pixel(&image_b, 8, 15);
    assert!(
        row_b_text[3] == 255
            && !(row_b_text[0] > 200 && row_b_text[1] > 200 && row_b_text[2] > 200),
        "其他行题签不受影响: {row_b_text:?}"
    );
    let left_b = pixel(&image_b, 8, 4);
    assert!(left_b[0] > 200 && left_b[2] < 60, "其他行取景保持模板默认");

    // 排除与恢复保留当行原有设置。
    let edited = service
        .layout_batch_edit_row(
            &draft.draft_id,
            4,
            &row_a,
            &lumicraft_service::BatchRowEdit {
                excluded: Some(true),
                ..lumicraft_service::BatchRowEdit::default()
            },
        )
        .unwrap();
    assert_eq!(edited.revision, 5);
    assert_eq!(edited.excluded, vec![row_a.clone()]);
    let excluded_row = edited.row(&row_a).unwrap().clone();
    assert!(excluded_row.framing.is_some(), "排除保留取景设置");
    assert_eq!(excluded_row.caption_overrides.len(), 2, "排除保留题签覆盖");
    let restored = service
        .layout_batch_edit_row(
            &draft.draft_id,
            5,
            &row_a,
            &lumicraft_service::BatchRowEdit {
                excluded: Some(false),
                ..lumicraft_service::BatchRowEdit::default()
            },
        )
        .unwrap();
    assert_eq!(restored.excluded, Vec::<String>::new());
    assert_eq!(restored.row(&row_a).unwrap().framing, excluded_row.framing);
    assert_eq!(
        restored.row(&row_a).unwrap().caption_overrides,
        excluded_row.caption_overrides
    );
    // 清除某字段覆盖与恢复模板取景。
    let cleared = service
        .layout_batch_edit_row(
            &draft.draft_id,
            6,
            &row_a,
            &lumicraft_service::BatchRowEdit {
                clear_caption_kind: Some("iso".to_string()),
                clear_framing: true,
                ..lumicraft_service::BatchRowEdit::default()
            },
        )
        .unwrap();
    let row = cleared.row(&row_a).unwrap();
    assert!(row.framing.is_none());
    assert_eq!(
        row.caption_overrides,
        vec![("date".to_string(), String::new())]
    );
    // 非法取景与未知题意字段被拒，草稿不变。
    let bad_framing = service
        .layout_batch_edit_row(
            &draft.draft_id,
            7,
            &row_a,
            &lumicraft_service::BatchRowEdit {
                framing: Some(lumicraft_core::FrameFraming {
                    scale_percent: 999,
                    ..lumicraft_core::FrameFraming::default()
                }),
                ..lumicraft_service::BatchRowEdit::default()
            },
        )
        .err()
        .unwrap();
    assert!(bad_framing.stable_code().contains("framing"));
    let bad_kind = service
        .layout_batch_edit_row(
            &draft.draft_id,
            7,
            &row_a,
            &lumicraft_service::BatchRowEdit {
                caption_override: Some(lumicraft_service::BatchCaptionOverride {
                    kind: "nope".to_string(),
                    text: "x".to_string(),
                }),
                ..lumicraft_service::BatchRowEdit::default()
            },
        )
        .err()
        .unwrap();
    assert!(bad_kind.stable_code().contains("caption_kind"));
    let stale = service
        .layout_batch_edit_row(
            &draft.draft_id,
            1,
            &row_a,
            &lumicraft_service::BatchRowEdit::default(),
        )
        .err()
        .unwrap();
    assert!(stale.stable_code().contains("layout_batch.stale"));

    // 全新服务实例重开：单行设置持久，其他行未受影响。
    drop(service);
    let service = new_service(&root);
    service.set_coretext_binary(Some(fake_glyphs(&root)));
    let reopened = service.layout_batch_open(&draft.draft_id).unwrap();
    assert_eq!(reopened.revision, 7);
    assert!(reopened.row(&row_a).unwrap().framing.is_none());
    assert_eq!(
        reopened.row(&row_a).unwrap().caption_overrides,
        vec![("date".to_string(), String::new())]
    );
    assert!(reopened.row(&row_b).unwrap().framing.is_none());
    assert_eq!(
        reopened.row(&row_b).unwrap().caption_overrides,
        Vec::<(String, String)>::new()
    );
    assert_eq!(reopened.excluded, Vec::<String>::new());
    // 恢复可用预览：row_b 默认、row_a 日期留空不显示文字。
    let preview = service
        .layout_batch_row_preview(&reopened.draft_id, &row_b, 40)
        .unwrap();
    assert_eq!(
        image::load_from_memory(&preview)
            .unwrap()
            .to_rgba8()
            .dimensions(),
        (40, 20)
    );
    drop(service);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn unavailable_row_retry_and_relink_restore_preview() {
    let root = temp_dir("row-src");
    let service = new_service(&root);
    let tpl_id = seed_template(&service, &root);
    // 准备一份尚未登记来源的照片字节：行先失联，再把文件放回并重连。
    let relinked_bytes = two_tone_png();
    let digest = Sha256::digest(&relinked_bytes);
    let mut sha_hex = String::new();
    for byte in &digest {
        use std::fmt::Write as _;
        let _ = write!(sha_hex, "{byte:02x}");
    }
    let missing = PendingPhoto {
        content_id: sha_hex.clone(),
        variant_id: String::new(),
        revision: 0,
        display_name: "移位.png".to_string(),
        item_id: "row-r".to_string(),
        source_photo_id: "photo-r".to_string(),
        source_revision: 0,
        verified: true,
        unavailable_reason: String::new(),
    };
    let draft = service
        .layout_batch_create(&tpl_id, 1, "curation", &[missing])
        .unwrap();
    let row_id = draft.rows[0].row_id.clone();
    assert!(!draft.rows[0].usable, "来源未登记时该行不可用");
    let reason = draft.rows[0].reason.clone().unwrap_or_default();
    assert_ne!(reason, "");
    // 不可用行拒绝预览。
    let error = service
        .layout_batch_row_preview(&draft.draft_id, &row_id, 40)
        .err()
        .unwrap();
    assert!(error.stable_code().contains("row_unavailable"));
    // 重试仍不可用，保留原因，草稿推进修订。
    let retried = service
        .layout_batch_retry_row(&draft.draft_id, 1, &row_id)
        .unwrap();
    assert_eq!(retried.revision, 2);
    assert!(!retried.rows[0].usable);
    assert!(retried.rows[0].reason.is_some());
    // 把同一份字节放到新位置：错误字节重连被拒；同字节重连后恢复同一内容身份。
    let wrong = root.join("wrong.png");
    let mut other = two_tone_png();
    other.push(0);
    std::fs::write(&wrong, other).unwrap();
    let mismatch = service
        .layout_batch_relink_row(&draft.draft_id, 2, &row_id, &wrong)
        .err()
        .unwrap();
    assert!(mismatch.stable_code().contains("relink_mismatch"));
    let restored_path = root.join("moved").join("tone.png");
    std::fs::create_dir_all(restored_path.parent().unwrap()).unwrap();
    std::fs::write(&restored_path, &relinked_bytes).unwrap();
    let relinked = service
        .layout_batch_relink_row(&draft.draft_id, 2, &row_id, &restored_path)
        .unwrap();
    assert_eq!(relinked.revision, 3);
    let row = &relinked.rows[0];
    assert!(row.usable, "同字节重连后该行恢复可用: {:?}", row.reason);
    assert!(row.reason.is_none());
    assert_eq!(row.binding.as_ref().unwrap().content_id, sha_hex);
    // 恢复后可按实际版式预览。
    let preview = service
        .layout_batch_row_preview(&relinked.draft_id, &row_id, 40)
        .unwrap();
    let image = image::load_from_memory(&preview).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (40, 20));
    let left = pixel(&image, 8, 4);
    assert!(left[3] == 255 && left[0] > 200 && left[2] < 60, "{left:?}");
    // 重开草稿保留恢复后的绑定与可用状态。
    let reopened = service.layout_batch_open(&relinked.draft_id).unwrap();
    assert_eq!(reopened, relinked);
    drop(service);
    std::fs::remove_dir_all(&root).ok();
}

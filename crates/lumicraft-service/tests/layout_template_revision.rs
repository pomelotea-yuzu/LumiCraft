//! V4-20 任务3 定向验证：模板派生修正、按修订保存/更新、延展空槽底色与本机标识。
//!
//! 覆盖：默认留用与逐项留用（文字/标识/题签手动覆盖按题签节点识别）、前景清理、
//! 延展背景槽与空槽底色保存重开、旧模板清理、同名模板按身份区分、save 前修订变化、
//! 标识导入/核验/导出/失联与同对象恢复、从模板建作独立作品。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BadgeEdit, CanvasBackground, Caption, CaptionField, CaptionFieldValue, CaptionMissingPolicy,
    CaptionStyle, ExifFieldKind, ForegroundContent, FrameTransform, FrameTransformEdit,
    LayoutDocument, LayoutMaskRef, LayoutNode, LayoutNodeKind, LinearRgb, PendingPhoto,
    PhotoBinding, ShapeContent, SliceSettings, TemplateSaveOptions, TextContent,
};
use lumicraft_service::{EditorService, RowState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-tpl-{tag}-{nanos}-{}",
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

fn sample_binding(cid: &str) -> PhotoBinding {
    PhotoBinding {
        content_id: cid.to_string(),
        variant_id: String::new(),
        revision: 1,
        crop_width: 64,
        crop_height: 48,
        input_interpretation: "64:48".to_string(),
        imaging_deps: "dep".to_string(),
    }
}

/// 透明标识：左半全透明，右半不透明纯红（32×16）。
fn write_badge_png(path: &Path) {
    let mut image = RgbaImage::from_pixel(32, 16, image::Rgba([0, 0, 0, 0]));
    for y in 0..16 {
        for x in 16..32 {
            image.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

struct Seeded {
    service: EditorService,
    asset_id: String,
    frame_id: u64,
    text_id: u64,
    caption_id: u64,
    foreground_id: u64,
    revision: u64,
}

fn seed_work(root: &Path, tag: &str) -> Seeded {
    let service = new_service(root);
    let created = service.layout_create_blank(200, 160, tag).unwrap();
    let asset_id = created.asset_id.clone();
    let (rev2, frame_id) = service
        .layout_add_empty_frame(&asset_id, created.revision, tag)
        .unwrap();
    let rev3 = service
        .layout_replace_binding(
            &asset_id,
            rev2,
            frame_id,
            Some(sample_binding("photo-1")),
            tag,
        )
        .unwrap();
    let opened = service.layout_open(&asset_id).unwrap();
    let mut document = opened.document;
    let text_id = 3;
    document.root.children.push(LayoutNode {
        node_id: text_id,
        name: "署名".to_string(),
        kind: LayoutNodeKind::Text(TextContent {
            lines: vec!["© LumiCraft".to_string()],
            ..TextContent::default()
        }),
        transform: FrameTransform::default(),
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let caption_id = 4;
    document.root.children.push(LayoutNode {
        node_id: caption_id,
        name: "题签".to_string(),
        kind: LayoutNodeKind::Caption(Caption {
            source_frame_id: frame_id,
            fields: vec![
                CaptionField {
                    kind: ExifFieldKind::Camera,
                    format: String::new(),
                    value: CaptionFieldValue::Auto,
                },
                CaptionField {
                    kind: ExifFieldKind::Lens,
                    format: String::new(),
                    value: CaptionFieldValue::Manual("我的手".to_string()),
                },
            ],
            style: CaptionStyle::default(),
            missing: CaptionMissingPolicy::default(),
        }),
        transform: FrameTransform::default(),
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    document.root.children.push(LayoutNode {
        node_id: 5,
        name: "装饰".to_string(),
        kind: LayoutNodeKind::Shape(ShapeContent::default()),
        transform: FrameTransform::default(),
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let foreground_id = 6;
    document.root.children.push(LayoutNode {
        node_id: foreground_id,
        name: "跨格主体".to_string(),
        kind: LayoutNodeKind::Foreground(ForegroundContent {
            source_frame_id: frame_id,
            binding: None,
            mask: LayoutMaskRef {
                object_id: String::new(),
                content_id: String::new(),
                enabled: true,
                inset: 0,
                feather: 0,
            },
            framing: lumicraft_core::FrameFraming::default(),
            inner_pad_permille: 0,
            shadow: None,
        }),
        transform: FrameTransform::default(),
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    document.background = CanvasBackground::Extend {
        frame_id,
        fit: lumicraft_core::FrameFit::Fill,
        soften_permille: 5,
        empty_color: Some(LinearRgb {
            r: 0.2,
            g: 0.4,
            b: 0.6,
        }),
    };
    let mut slices = SliceSettings::grid(2, 2);
    slices.order = vec![3, 2, 1, 0];
    document.slices = Some(slices);
    document.pending.push(PendingPhoto {
        content_id: "pending-1".to_string(),
        variant_id: String::new(),
        revision: 1,
        display_name: "待放".to_string(),
        ..PendingPhoto::default()
    });
    let revision = service
        .layout_commit_step(&asset_id, rev3, tag, &document, "")
        .unwrap();
    Seeded {
        service,
        asset_id,
        frame_id,
        text_id,
        caption_id,
        foreground_id,
        revision,
    }
}

fn keep_options(seeded: &Seeded, badge_id: u64) -> TemplateSaveOptions {
    TemplateSaveOptions {
        keep_badge_nodes: vec![badge_id],
        keep_nodes: vec![seeded.text_id],
        keep_manual_overrides: vec![(seeded.caption_id, 1)],
        ..TemplateSaveOptions::default()
    }
}

#[test]
fn template_derivation_revisions_and_extend_slot_roundtrip() {
    let root = temp_dir("rev");
    let mut seeded = seed_work(&root, "模板作品");
    let badge_source = root.join("badge.png");
    write_badge_png(&badge_source);
    let (rev, badge_id) = seeded
        .service
        .layout_import_badge(
            &seeded.asset_id,
            seeded.revision,
            &badge_source,
            FrameTransform {
                x: 10,
                y: 10,
                width: 64,
                height: 32,
                ..FrameTransform::default()
            },
            "模板作品",
        )
        .unwrap();
    seeded.revision = rev;
    let imported_asset = match &seeded
        .service
        .layout_open(&seeded.asset_id)
        .unwrap()
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == badge_id)
        .unwrap()
        .kind
    {
        LayoutNodeKind::Badge(content) => content.asset.clone(),
        _ => panic!("应为标识"),
    };
    assert_ne!(imported_asset.content_id, "");

    // 保存前来源作品变化：过期修订拒绝并提示重新确认。
    let options = keep_options(&seeded, badge_id);
    let stale_work = seeded
        .service
        .layout_preview_template(&seeded.asset_id, rev - 1, "", 0, &options)
        .err()
        .unwrap();
    assert!(stale_work.stable_code().contains("template_work_changed"));

    // 预览：逐项留用与清理清单。
    let preview = seeded
        .service
        .layout_preview_template(&seeded.asset_id, seeded.revision, "", 0, &options)
        .unwrap();
    assert_eq!(preview.work_revision, seeded.revision);
    assert_eq!(preview.template_revision, 0);
    let derived = &preview.derivation;
    assert_eq!(derived.emptied_frames, vec![seeded.frame_id]);
    assert_eq!(derived.cleared_foregrounds, 1);
    assert_eq!(derived.cleared_pending, 1);
    assert_eq!(
        derived.cleared_auto_fields, 1,
        "只清自动字段，留用的手动覆盖保留"
    );
    assert_eq!(derived.removed_nodes, vec![seeded.foreground_id]);
    let doc = &derived.document;
    assert!(doc.validate().is_ok());
    let ids: Vec<u64> = doc.root.children.iter().map(|n| n.node_id).collect();
    assert_eq!(
        ids,
        vec![
            seeded.frame_id,
            seeded.text_id,
            seeded.caption_id,
            5,
            badge_id
        ],
        "框/留用文字/题签槽/装饰形状/留用标识按原层序保留，前景移除"
    );
    match &doc.background {
        CanvasBackground::Extend {
            frame_id,
            fit,
            soften_permille,
            empty_color,
        } => {
            assert_eq!(*frame_id, seeded.frame_id, "延展背景来源槽保留");
            assert_eq!(*fit, lumicraft_core::FrameFit::Fill);
            assert_eq!(*soften_permille, 5);
            assert_eq!(
                *empty_color,
                Some(LinearRgb {
                    r: 0.2,
                    g: 0.4,
                    b: 0.6
                })
            );
        }
        other => panic!("期望延展背景: {other:?}"),
    }
    assert_eq!(
        doc.slices,
        seeded
            .service
            .layout_open(&seeded.asset_id)
            .unwrap()
            .document
            .slices
    );
    let caption = doc
        .root
        .children
        .iter()
        .find(|n| n.node_id == seeded.caption_id)
        .unwrap();
    match &caption.kind {
        LayoutNodeKind::Caption(caption) => {
            assert_eq!(
                caption.fields[1].value,
                CaptionFieldValue::Manual("我的手".to_string())
            );
        }
        _ => panic!(),
    }

    // 确认保存为新增模板；随后用全新服务实例重开验证槽与底色、标识引用可读。
    let (tpl_id, _) = seeded
        .service
        .layout_save_as_template(
            &seeded.asset_id,
            seeded.revision,
            "",
            0,
            "我的边框",
            &options,
        )
        .unwrap();
    drop(seeded.service);
    let service = new_service(&root);
    let tpl = service.layout_open(&tpl_id).unwrap();
    assert_eq!(tpl.revision, 1);
    match &tpl.document.background {
        CanvasBackground::Extend {
            frame_id,
            empty_color,
            ..
        } => {
            assert_eq!(*frame_id, seeded.frame_id);
            assert_eq!(
                *empty_color,
                Some(LinearRgb {
                    r: 0.2,
                    g: 0.4,
                    b: 0.6
                })
            );
        }
        other => panic!("重开应保留延展背景: {other:?}"),
    }
    let badge = tpl
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == badge_id)
        .unwrap();
    match &badge.kind {
        LayoutNodeKind::Badge(content) => {
            assert_eq!(content.asset.content_id, imported_asset.content_id);
            assert_eq!(content.asset.locator, imported_asset.locator);
        }
        _ => panic!("模板应保留留用标识"),
    }
    assert!(tpl.document.validate().is_ok());

    // 更新：替换模板前修订变化被拒；按期望修订追加并重命名。
    let stale_tpl = service
        .layout_save_as_template(
            &seeded.asset_id,
            seeded.revision,
            &tpl_id,
            99,
            "改名边框",
            &options,
        )
        .err()
        .unwrap();
    assert!(stale_tpl.stable_code().contains("template_changed"));
    assert_eq!(
        service.layout_open(&tpl_id).unwrap().display_name,
        "我的边框"
    );
    let (updated_id, _) = service
        .layout_save_as_template(
            &seeded.asset_id,
            seeded.revision,
            &tpl_id,
            1,
            "改名边框",
            &options,
        )
        .unwrap();
    assert_eq!(updated_id, tpl_id);
    let updated = service.layout_open(&tpl_id).unwrap();
    assert_eq!(updated.revision, 2);
    assert_eq!(updated.display_name, "改名边框");

    // 同名模板按身份区分。
    let (tpl_second, _) = service
        .layout_save_as_template(
            &seeded.asset_id,
            seeded.revision,
            "",
            0,
            "改名边框",
            &options,
        )
        .unwrap();
    assert_ne!(tpl_second, tpl_id);
    assert_eq!(
        service.layout_open(&tpl_second).unwrap().display_name,
        "改名边框"
    );

    // 从模板建作独立作品：填图后按新片求值；模板后续更新不影响既有作品。
    let work = service
        .layout_create_from_template(&tpl_id, "独立作品")
        .unwrap();
    let work_frame = work.document.frame_ids()[0];
    match &work
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == work_frame)
        .unwrap()
        .kind
    {
        LayoutNodeKind::Frame { binding, .. } => assert!(binding.is_none(), "模板框为空占位"),
        _ => panic!(),
    }
    let rev2 = service
        .layout_replace_binding(
            &work.asset_id,
            work.revision,
            work_frame,
            Some(sample_binding("new-photo")),
            "独立作品",
        )
        .unwrap();
    let work_doc = service.layout_open(&work.asset_id).unwrap().document;
    assert!(work_doc.validate().is_ok());
    // 沿用延展背景槽与底色：填新片后仍引用同一框。
    assert!(matches!(
        work_doc.background,
        CanvasBackground::Extend {
            frame_id,
            empty_color: Some(_),
            ..
        } if frame_id == work_frame
    ));
    // 更新模板为新选留（不含标识），既有作品保持原版式。
    let (_, _) = service
        .layout_save_as_template(
            &seeded.asset_id,
            seeded.revision,
            &tpl_id,
            2,
            "改名边框",
            &TemplateSaveOptions::default(),
        )
        .unwrap();
    assert_eq!(service.layout_open(&tpl_id).unwrap().revision, 3);
    let work_after = service.layout_open(&work.asset_id).unwrap();
    assert_eq!(work_after.revision, rev2);
    assert!(
        work_after
            .document
            .root
            .children
            .iter()
            .any(|n| n.node_id == badge_id)
    );
    // 全部关闭留用项的模板：文字/标识移除、手动覆盖清掉、版式/形状/切片保留。
    let all_off = service
        .layout_preview_template(
            &seeded.asset_id,
            seeded.revision,
            "",
            0,
            &TemplateSaveOptions::default(),
        )
        .unwrap();
    assert_eq!(
        all_off.derivation.cleared_auto_fields, 2,
        "自动 + 未留用的手动覆盖都清"
    );
    assert!(
        all_off.derivation.removed_nodes.contains(&seeded.text_id)
            && all_off.derivation.removed_nodes.contains(&badge_id)
    );
    let kept_ids: Vec<u64> = all_off
        .derivation
        .document
        .root
        .children
        .iter()
        .map(|n| n.node_id)
        .collect();
    assert_eq!(
        kept_ids,
        vec![seeded.frame_id, seeded.caption_id, 5],
        "框/题签槽/装饰形状默认留用"
    );
    // 移除来源作品清理：期望修订与模板期望不符时失败保留原模板（上面断言）。
    drop(service);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn old_template_with_photo_refs_requires_cleanup_before_use() {
    let root = temp_dir("old");
    let seeded = seed_work(&root, "旧模板");
    let service = seeded.service;
    let archive = service.archive().unwrap();
    // 模拟旧模板：直接以仍含照片绑定/待放/前景的作品文档作为 Template 记录。
    let dirty = service.layout_open(&seeded.asset_id).unwrap().document;
    assert!(lumicraft_core::template_has_photo_refs(&dirty));
    archive
        .create_layout_asset(
            "old-tpl",
            lumicraft_service::LayoutAssetKind::Template,
            "旧模板",
            &dirty,
            "",
        )
        .unwrap();
    // 建作前必须先清理。
    let error = service
        .layout_create_from_template("old-tpl", "不能直接建作")
        .err()
        .unwrap();
    assert!(
        error.stable_code().contains("template_needs_cleanup"),
        "{}",
        error.stable_code()
    );
    // 清理预览：清理后的可复用文档与清单（保留文字/题签手动覆盖，清照片引用）。
    let preview = service
        .layout_preview_template_cleanup("old-tpl", 1)
        .unwrap();
    assert!(preview.needs_cleanup);
    assert_eq!(preview.template_revision, 1);
    assert!(!lumicraft_core::template_has_photo_refs(
        &preview.derivation.document
    ));
    assert_eq!(preview.derivation.cleared_foregrounds, 1);
    assert_eq!(preview.derivation.emptied_frames, vec![seeded.frame_id]);
    assert_eq!(preview.derivation.cleared_auto_fields, 1, "只清自动字段");
    let preview_ids: Vec<u64> = preview
        .derivation
        .document
        .root
        .children
        .iter()
        .map(|n| n.node_id)
        .collect();
    assert_eq!(
        preview_ids,
        vec![seeded.frame_id, seeded.text_id, seeded.caption_id, 5],
        "旧模板清理保留版式、文字、题签槽与形状"
    );
    // 确认清理：按期望修订追加一步；之后可从它建作/套版。
    let stale = service
        .layout_clean_template("old-tpl", 9, "")
        .err()
        .unwrap();
    assert!(stale.stable_code().contains("template_changed"));
    let rev = service.layout_clean_template("old-tpl", 1, "").unwrap();
    assert_eq!(rev, 2);
    let cleaned = service.layout_open("old-tpl").unwrap();
    assert!(!lumicraft_core::template_has_photo_refs(&cleaned.document));
    assert_eq!(cleaned.display_name, "旧模板");
    let work = service
        .layout_create_from_template("old-tpl", "清理后建作")
        .unwrap();
    assert_eq!(work.document.frame_ids(), vec![seeded.frame_id]);
    assert!(
        work.document
            .root
            .children
            .iter()
            .any(|n| n.node_id == seeded.text_id)
    );
    drop(service);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn badge_import_export_missing_and_restore_same_object() {
    let root = temp_dir("badge");
    let service = new_service(&root);
    let created = service.layout_create_blank(100, 100, "标识作品").unwrap();
    let asset_id = created.asset_id.clone();
    let badge_source = root.join("badge.png");
    write_badge_png(&badge_source);
    let (rev2, node_id) = service
        .layout_import_badge(
            &asset_id,
            created.revision,
            &badge_source,
            FrameTransform {
                x: 10,
                y: 10,
                width: 64,
                height: 32,
                ..FrameTransform::default()
            },
            "标识作品",
        )
        .unwrap();
    assert_eq!(rev2, created.revision + 1);
    let opened = service.layout_open(&asset_id).unwrap();
    let badge_asset = match &opened
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == node_id)
        .unwrap()
        .kind
    {
        LayoutNodeKind::Badge(content) => content.asset.clone(),
        _ => panic!("应为标识"),
    };
    assert_eq!((badge_asset.width, badge_asset.height), (32, 16));
    assert_ne!(badge_asset.content_id, "");
    assert_ne!(badge_asset.locator, "");
    let resolution = service.layout_badge_resolution(&asset_id).unwrap();
    assert_eq!(resolution.len(), 1);
    assert_eq!(resolution[0]["resolvable"], serde_json::json!(true));

    // 整幅出片：标识按受管素材内容身份装配；透明半区与不透明半区各按原样输出。
    let out_dir = root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let ticket = service
        .layout_export_freeze(&asset_id, &out_dir, 100, "png", "标识")
        .unwrap();
    let run = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        run.rows[0].state,
        RowState::Published,
        "原因: {:?}",
        run.rows[0].reason
    );
    let bytes = std::fs::read(out_dir.join(&run.rows[0].file_name)).unwrap();
    let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (100, 100));
    assert_eq!(image.get_pixel(25, 20).0[3], 0, "标识透明半区保持透明");
    let red = image.get_pixel(60, 20).0;
    assert_eq!(red[3], 255, "标识不透明半区不透明");
    assert!(
        red[0] > 200 && red[1] < 40 && red[2] < 40,
        "颜色来自受管素材: {red:?}"
    );
    assert_eq!(image.get_pixel(90, 90).0[3], 0, "画布其余区域透明");

    // 模板明确留用标识：模板复制引用；建作作品沿用同一对象。
    let (tpl_id, _) = service
        .layout_save_as_template(
            &asset_id,
            rev2,
            "",
            0,
            "带标识模板",
            &TemplateSaveOptions {
                keep_badge_nodes: vec![node_id],
                ..TemplateSaveOptions::default()
            },
        )
        .unwrap();
    let work = service
        .layout_create_from_template(&tpl_id, "标识新作")
        .unwrap();
    match &work
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == node_id)
        .unwrap()
        .kind
    {
        LayoutNodeKind::Badge(content) => {
            assert_eq!(content.asset.content_id, badge_asset.content_id);
        }
        _ => panic!("模板应复制留用标识引用"),
    }

    // 已接纳任务固定该对象：冻结后受管对象失联 → 指出节点；恢复同一对象后继续。
    let ticket2 = service
        .layout_export_freeze(&asset_id, &out_dir, 100, "png", "标识续跑")
        .unwrap();
    let managed = root.join("data").join(&badge_asset.locator);
    assert!(managed.is_file(), "受管对象已发布: {}", managed.display());
    std::fs::remove_file(&managed).unwrap();
    let resolution = service.layout_badge_resolution(&asset_id).unwrap();
    assert_eq!(resolution[0]["resolvable"], serde_json::json!(false));
    assert_eq!(
        resolution[0]["reason"],
        serde_json::json!("layout.badge_missing")
    );
    let plan_error = service
        .layout_export_plan(&asset_id, &out_dir, 100, "png", "标识")
        .err()
        .unwrap();
    assert!(
        plan_error.stable_code().contains("badge_missing"),
        "{}",
        plan_error.stable_code()
    );
    let run = service.layout_export_run(&ticket2.batch_id).unwrap();
    assert_eq!(run.rows[0].state, RowState::Failed);
    assert!(
        run.rows[0]
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("badge_missing"),
        "原因: {:?}",
        run.rows[0].reason
    );
    // 不同内容不算同一对象。
    let wrong = root.join("wrong.png");
    let mut wrong_image = RgbaImage::from_pixel(32, 16, image::Rgba([0, 255, 0, 255]));
    wrong_image.put_pixel(0, 0, image::Rgba([0, 0, 255, 255]));
    let mut wrong_bytes = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(wrong_image)
        .write_to(&mut wrong_bytes, ImageFormat::Png)
        .unwrap();
    std::fs::write(&wrong, wrong_bytes.into_inner()).unwrap();
    let mismatch = service
        .layout_restore_badge(&asset_id, node_id, &wrong)
        .err()
        .unwrap();
    assert!(
        mismatch.stable_code().contains("badge_mismatch"),
        "{}",
        mismatch.stable_code()
    );
    // 用原文件恢复同一对象：受管对象回到原位，核验通过，续跑只补失败行。
    assert!(
        service
            .layout_restore_badge(&asset_id, node_id, &badge_source)
            .unwrap()
    );
    let resolution = service.layout_badge_resolution(&asset_id).unwrap();
    assert_eq!(resolution[0]["resolvable"], serde_json::json!(true));
    let resumed = service.layout_export_run(&ticket2.batch_id).unwrap();
    assert_eq!(
        resumed.rows[0].state,
        RowState::Published,
        "原因: {:?}",
        resumed.rows[0].reason
    );
    let restored =
        image::load_from_memory(&std::fs::read(out_dir.join(&resumed.rows[0].file_name)).unwrap())
            .unwrap()
            .to_rgba8();
    assert_eq!(restored.get_pixel(60, 20).0[3], 255);
    drop(service);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn template_thumbnail_rename_checked_create_and_badge_edit() {
    let root = temp_dir("tpl4");
    let service = new_service(&root);
    let created = service.layout_create_blank(120, 90, "源作品").unwrap();
    let asset_id = created.asset_id.clone();
    let (tpl_id, _) = service
        .layout_save_as_template(
            &asset_id,
            1,
            "",
            0,
            "空模板",
            &TemplateSaveOptions::default(),
        )
        .unwrap();
    // 清理后小图：正常模板按其文档渲染。
    let thumb = service.layout_template_thumbnail(&tpl_id, 120).unwrap();
    let image = image::load_from_memory(&thumb).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (120, 90));

    // 重命名按期望修订追加，身份不变；过期修订拒绝。
    let rev = service
        .layout_rename_template(&tpl_id, 1, "改名模板")
        .unwrap();
    assert_eq!(rev, 2);
    assert_eq!(
        service.layout_open(&tpl_id).unwrap().display_name,
        "改名模板"
    );
    let stale = service
        .layout_rename_template(&tpl_id, 1, "旧修订")
        .err()
        .unwrap();
    assert!(stale.stable_code().contains("template_changed"));

    // 按已确认模板修订建作：旧修订被拒，当前修订成功。
    let stale_create = service
        .layout_create_from_template_checked(&tpl_id, 1, "旧修订建作")
        .err()
        .unwrap();
    assert!(stale_create.stable_code().contains("template_changed"));
    let work = service
        .layout_create_from_template_checked(&tpl_id, 2, "改名建作")
        .unwrap();
    assert_eq!(work.document.frame_ids(), Vec::<u64>::new());

    // 旧模板含失联照片引用：清理后小图照常生成，且不含旧片像素。
    let archive = service.archive().unwrap();
    let mut dirty = LayoutDocument::blank(80, 60);
    dirty.root.children.push(LayoutNode {
        node_id: 2,
        name: "旧框".to_string(),
        kind: LayoutNodeKind::Frame {
            framing: lumicraft_core::FrameFraming::default(),
            border: lumicraft_core::FrameBorder::default(),
            binding: Some(sample_binding("photo-1")),
            mask: None,
        },
        transform: FrameTransform {
            x: 0,
            y: 0,
            width: 80,
            height: 60,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    archive
        .create_layout_asset(
            "old-thumb",
            lumicraft_service::LayoutAssetKind::Template,
            "旧模板",
            &dirty,
            "",
        )
        .unwrap();
    let thumb = service.layout_template_thumbnail("old-thumb", 80).unwrap();
    let image = image::load_from_memory(&thumb).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (80, 60));
    assert!(
        image.pixels().all(|pixel| pixel.0[3] == 0),
        "旧模板小图从清理后场景渲染，不带旧片像素"
    );

    // 本机标识导入后的位置变换与显隐：保存重开可读。
    let badge_source = root.join("badge.png");
    write_badge_png(&badge_source);
    let (rev2, node_id) = service
        .layout_import_badge(
            &work.asset_id,
            work.revision,
            &badge_source,
            FrameTransform {
                x: 10,
                y: 10,
                width: 64,
                height: 32,
                ..FrameTransform::default()
            },
            "改名建作",
        )
        .unwrap();
    let rev3 = service
        .layout_edit_badge(
            &work.asset_id,
            rev2,
            node_id,
            &BadgeEdit {
                transform: Some(FrameTransformEdit {
                    x: Some(50),
                    y: Some(20),
                    width: Some(40),
                    height: Some(20),
                    angle_millideg: Some(90_000),
                    ..FrameTransformEdit::default()
                }),
                ..BadgeEdit::default()
            },
            "改名建作",
        )
        .unwrap();
    let opened = service.layout_open(&work.asset_id).unwrap();
    assert_eq!(opened.revision, rev3);
    let node = opened
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == node_id)
        .unwrap();
    assert_eq!((node.transform.x, node.transform.y), (50, 20));
    assert_eq!((node.transform.width, node.transform.height), (40, 20));
    assert_eq!(node.transform.angle_millideg, 90_000);
    let rev4 = service
        .layout_edit_badge(
            &work.asset_id,
            rev3,
            node_id,
            &BadgeEdit {
                visible: Some(false),
                ..BadgeEdit::default()
            },
            "改名建作",
        )
        .unwrap();
    let hidden = service.layout_open(&work.asset_id).unwrap();
    assert_eq!(hidden.revision, rev4);
    assert!(
        !hidden
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == node_id)
            .unwrap()
            .visible
    );
    // 非标识节点走标识编辑被拒：文档保持原修订。
    let error = service
        .layout_edit_badge(&work.asset_id, rev4, 999, &BadgeEdit::default(), "改名建作")
        .err()
        .unwrap();
    assert!(error.stable_code().contains("badge_edit"));
    assert_eq!(service.layout_open(&work.asset_id).unwrap().revision, rev4);
    drop(service);
    std::fs::remove_dir_all(&root).ok();
}

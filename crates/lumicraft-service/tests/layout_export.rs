//! V3-27 定向验证：从正式排版入口冻结整幅出片、装配真实素材与字形、无覆盖发布、
//! 重开核对冻结行并续跑。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::{
    FrameTransform, LayoutNode, LayoutNodeKind, LinearRgb, ParamValue, TextAlign, TextContent,
};
use lumicraft_service::{
    EditorService, LayoutTicket, OpenSource, RowState, SaveState, plan_layout_export,
    retry_unfinished,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v327-layout-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(64, 48, |x, y| {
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

/// 假 Core Text 装配器：按 --raster 参数写出固定 8×4 全白覆盖率，供无真实辅助程序的环境复现接线。
fn fake_glyphs(dir: &std::path::Path) -> PathBuf {
    let path = dir.join("fake-glyphs.sh");
    std::fs::write(
        &path,
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\nelse\n  printf '%s' '{\"text\":\"caption\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{\"glyphs\":[{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}]}]}'\nfi\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

struct Seeded {
    root: PathBuf,
    service: EditorService,
    asset_id: String,
    frame_id: u64,
    out_dir: PathBuf,
}

fn seed_layout(tag: &str) -> Seeded {
    let root = temp_dir(tag);
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    let source = group.join("A-sample.png");
    std::fs::write(&source, png(7)).unwrap();
    let data = root.join("data");
    let workspace = data.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
        .open_group_with_source(&[source], OpenSource::Files)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(saved, SaveState::Saved { .. }),
        "保存未落定: {saved:?}"
    );
    service.set_coretext_binary(Some(fake_glyphs(&root)));

    let created = service.layout_create_blank(320, 240, "整幅测试").unwrap();
    let binding = service.layout_freeze_current_source().unwrap();
    let (revision, frame_id) = service
        .layout_add_frame(&created.asset_id, 1, binding, "整幅测试")
        .unwrap();
    assert_eq!(revision, 2);

    let mut document = service.layout_open(&created.asset_id).unwrap().document;
    let frame = document
        .root
        .children
        .iter_mut()
        .find(|node| matches!(node.kind, LayoutNodeKind::Frame { .. }))
        .unwrap();
    frame.transform = FrameTransform {
        x: 16,
        y: 16,
        width: 288,
        height: 170,
        ..FrameTransform::default()
    };
    document.root.children.push(LayoutNode {
        node_id: frame_id + 1,
        name: "标题".to_string(),
        kind: LayoutNodeKind::Text(TextContent {
            lines: vec!["Lumi 测试".to_string()],
            font_family: "system".to_string(),
            font_size: 24,
            color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            align: TextAlign::Left,
            ..TextContent::default()
        }),
        transform: FrameTransform {
            x: 24,
            y: 200,
            width: 260,
            height: 32,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let revision = service
        .layout_commit_step(&created.asset_id, 2, "整幅测试", &document, "")
        .unwrap();
    assert_eq!(revision, 3);

    let out_dir = root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    Seeded {
        root,
        service,
        asset_id: created.asset_id,
        frame_id,
        out_dir,
    }
}

fn save_ticket(service: &EditorService, ticket: &LayoutTicket) {
    let archive = service.archive().unwrap();
    archive.put_layout_ticket(ticket, "running").unwrap();
}

#[test]
fn freeze_run_publish_whole_layout_and_read_back_png() {
    let seeded = seed_layout("whole");
    let document = seeded
        .service
        .layout_open(&seeded.asset_id)
        .unwrap()
        .document;
    let plan = plan_layout_export(&document, &seeded.out_dir, 320, "png", "作品").unwrap();
    assert_eq!((plan.width, plan.height), (320, 240));
    assert_eq!(plan.file_name, "作品.png");
    assert!(
        plan.source_refs.iter().any(|r| r.starts_with("source:")),
        "冻结应含来源绑定引用: {:?}",
        plan.source_refs
    );
    assert!(
        plan.glyph_refs.iter().any(|r| r.starts_with("glyph:")),
        "冻结应含节点字形身份: {:?}",
        plan.glyph_refs
    );

    let ticket = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 320, "png", "作品")
        .unwrap();
    assert_eq!(ticket.rows.len(), 1);
    assert_eq!(ticket.rows[0].state, RowState::Pending);
    assert_eq!(ticket.frozen_revision, 3);

    let ticket = seeded.service.layout_export_run(&ticket.batch_id).unwrap();
    let row = &ticket.rows[0];
    assert_eq!(row.state, RowState::Published, "原因: {:?}", row.reason);
    assert_eq!(row.attempt, 1);
    assert!(row.bytes.unwrap_or(0) > 0);
    assert!(row.sha256.is_some());
    assert!(ticket.is_settled());

    let path = seeded.out_dir.join(&row.file_name);
    let bytes = std::fs::read(&path).unwrap();
    let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (320, 240));
    // 画框区域来自真实照片渲染（不透明且有明暗变化），画布外保持透明。
    assert_eq!(image.get_pixel(2, 2)[3], 0, "画布边界外应透明");
    let frame_a = image.get_pixel(40, 40);
    let frame_b = image.get_pixel(260, 150);
    assert_eq!(frame_a[3], 255, "画框应不透明");
    assert_eq!(frame_b[3], 255, "画框应不透明");
    assert_ne!(frame_a.0, frame_b.0, "画框应显示真实照片内容");
    // 文字节点由光栅素材覆盖整个文字框（假装配器输出全白覆盖率）。
    let text = image.get_pixel(120, 214);
    assert_eq!(text.0, [255, 255, 255, 255], "文字区域应有字形覆盖");

    // 重开核对与续跑：发布前中断（文件缺失）→ 重新渲染发布；发布后中断 → 只补结算。
    let mut crashed_before_publish = ticket.clone();
    crashed_before_publish.rows[0].state = RowState::Running;
    crashed_before_publish.rows[0].bytes = None;
    save_ticket(&seeded.service, &crashed_before_publish);
    std::fs::remove_file(&path).unwrap();
    let reconciled = seeded
        .service
        .layout_export_reconcile(&crashed_before_publish.batch_id)
        .unwrap();
    assert_eq!(
        reconciled.rows[0].state,
        RowState::Pending,
        "缺文件应回到可续"
    );
    let resumed = seeded.service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(resumed.rows[0].state, RowState::Published);
    assert_eq!(resumed.rows[0].attempt, 2);
    assert!(path.exists());

    let mut crashed_after_publish = resumed.clone();
    crashed_after_publish.rows[0].state = RowState::Running;
    crashed_after_publish.rows[0].bytes = None;
    crashed_after_publish.rows[0].reason = None;
    save_ticket(&seeded.service, &crashed_after_publish);
    let settled = seeded
        .service
        .layout_export_reconcile(&crashed_after_publish.batch_id)
        .unwrap();
    assert_eq!(
        settled.rows[0].state,
        RowState::Published,
        "已发布摘要吻合应补结算"
    );
    assert_eq!(settled.rows[0].bytes, Some(bytes.len() as u64));
    assert_eq!(settled.rows[0].attempt, 2, "补结算不应产生新尝试");

    // 已发布文件被改动：不覆盖，标待核对。
    let mut changed = settled.clone();
    changed.rows[0].state = RowState::Published;
    save_ticket(&seeded.service, &changed);
    std::fs::write(&path, b"user edited").unwrap();
    let reviewed = seeded
        .service
        .layout_export_reconcile(&changed.batch_id)
        .unwrap();
    assert_eq!(reviewed.rows[0].state, RowState::NeedsReconcile);
    assert_eq!(
        reviewed.rows[0].reason.as_deref(),
        Some("layout_export.file_changed")
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"user edited",
        "不得覆盖用户改动"
    );
    let _ = &seeded.frame_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn freeze_chooses_free_name_and_run_never_overwrites_conflicting_file() {
    let seeded = seed_layout("conflict");
    std::fs::write(seeded.out_dir.join("作品.png"), b"occupied").unwrap();
    let ticket = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 320, "png", "作品")
        .unwrap();
    assert_eq!(ticket.rows[0].file_name, "作品-1.png", "预检应避开既有重名");

    // 冻结后、发布前目标被占用：不覆盖，只标该行原因。
    std::fs::write(seeded.out_dir.join("作品-1.png"), b"late arrival").unwrap();
    let ticket = seeded.service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        ticket.rows[0].state,
        RowState::NeedsReconcile,
        "同名占用保留可核对状态"
    );
    let reason = ticket.rows[0].reason.clone().unwrap_or_default();
    assert!(reason.contains("target_exists"), "原因: {reason}");
    assert_eq!(
        std::fs::read(seeded.out_dir.join("作品-1.png")).unwrap(),
        b"late arrival",
        "冲突文件不得被覆盖"
    );
    assert_eq!(
        std::fs::read(seeded.out_dir.join("作品.png")).unwrap(),
        b"occupied"
    );

    // 用户处理冲突后重试（resume → run）：沿用冻结行身份发布到新文件。
    let mut resumed = ticket.clone();
    retry_unfinished(&mut resumed);
    assert_eq!(resumed.rows[0].state, RowState::Pending);
    save_ticket(&seeded.service, &resumed);
    std::fs::remove_file(seeded.out_dir.join("作品-1.png")).unwrap();
    let finished = seeded.service.layout_export_run(&resumed.batch_id).unwrap();
    assert_eq!(finished.rows[0].state, RowState::Published);
    assert!(seeded.out_dir.join("作品-1.png").exists());
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn visible_foreground_reports_missing_coverage_and_hidden_layer_does_not_block() {
    let seeded = seed_layout("unsupported");
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let mut document = opened.document.clone();
    // 可见前景缺绑定与覆盖：预检/执行要指出受影响层，不得静默丢弃。
    document.root.children.push(LayoutNode {
        node_id: 99,
        name: "跨格主体".to_string(),
        kind: LayoutNodeKind::Foreground(lumicraft_core::ForegroundContent {
            source_frame_id: seeded.frame_id,
            binding: None,
            mask: lumicraft_core::LayoutMaskRef {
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
    let revision = seeded
        .service
        .layout_commit_step(&seeded.asset_id, opened.revision, "含前景", &document, "")
        .unwrap();
    let error = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 320, "png", "含前景")
        .err()
        .unwrap();
    assert!(
        error.stable_code().contains("foreground_binding_missing")
            || error.stable_code().contains("foreground_mask_unverified"),
        "原因: {}",
        error.stable_code()
    );
    // 隐藏该层后按当前画面重新预检与出片成功（隐藏节点退出有效依赖）。
    document.root.children.iter_mut().for_each(|node| {
        if node.node_id == 99 {
            node.visible = false;
        }
    });
    let revision = seeded
        .service
        .layout_commit_step(&seeded.asset_id, revision, "隐藏前景", &document, "")
        .unwrap();
    assert!(revision > opened.revision);
    let ticket = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 320, "png", "隐藏前景")
        .unwrap();
    let ticket = seeded.service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        ticket.rows[0].state,
        RowState::Published,
        "隐藏前景不应阻止出片: {:?}",
        ticket.rows[0].reason
    );
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn freeze_unedited_source_persists_baseline_and_exports() {
    let root = temp_dir("baseline");
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    let source = group.join("A-sample.png");
    std::fs::write(&source, png(5)).unwrap();
    let workspace = root.join("data/workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
        .open_group_with_source(&[source], OpenSource::Files)
        .unwrap();
    // 只打开、未编辑保存：冻结绑定前应先落一份确认基线。
    let binding = service.layout_freeze_current_source().unwrap();
    let created = service.layout_create_blank(160, 120, "基线").unwrap();
    let (revision, frame_id) = service
        .layout_add_frame(&created.asset_id, 1, binding, "基线")
        .unwrap();
    assert_eq!(revision, 2);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let ticket = service
        .layout_export_freeze(&created.asset_id, &out, 160, "png", "基线")
        .unwrap();
    let ticket = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        ticket.rows[0].state,
        RowState::Published,
        "原因: {:?}",
        ticket.rows[0].reason
    );
    let bytes = std::fs::read(out.join(&ticket.rows[0].file_name)).unwrap();
    let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (160, 120));
    assert!(
        image.pixels().any(|p| p[3] == 255),
        "未编辑来源冻结的基线也可渲染成片"
    );
    let _ = frame_id;
    std::fs::remove_dir_all(&root).ok();
}

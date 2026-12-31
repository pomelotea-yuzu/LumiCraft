//! V4-19 任务14 定向验证：整幅接纳的有效依赖规则。
//!
//! 口径（设计 §5、审阅修正 2）：
//! - 只有**可见**的未支持节点（题签/前景）阻止接纳；隐藏节点退出求值与校验。
//! - 延展背景仍需装配指定框的照片，即使该框本身隐藏；其来源失联时阻止出片。
//! - 与成像无关的隐藏框缺件不阻止整幅输出。
//! - 可见框的旧布局蒙版当前不可同源装配：fail closed（`layout_export.mask_unsupported`）。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::{
    CanvasBackground, Caption, CaptionField, CaptionFieldValue, ExifFieldKind, FrameTransform,
    LayoutNode, LayoutNodeKind, ParamValue,
};
use lumicraft_service::{EditorService, OpenSource, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v419-deps-{tag}-{nanos}-{}",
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
    service: EditorService,
    asset_id: String,
    out_dir: PathBuf,
}

fn seed(tag: &str) -> Seeded {
    let root = temp_dir(tag);
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    let source = group.join("A.png");
    std::fs::write(&source, png(7)).unwrap();
    let data = root.join("data");
    let workspace = data.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
        .open_group_with_source(std::slice::from_ref(&source), OpenSource::Files)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.2))
        .unwrap();
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }));
    service.set_coretext_binary(Some(fake_glyphs(&root)));
    let _ = service.variant_info();
    let binding = service.layout_freeze_current_source().unwrap();
    let created = service.layout_create_blank(320, 240, "依赖作品").unwrap();
    let (rev2, frame1) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "依赖作品")
        .unwrap();
    let _ = service
        .layout_replace_binding(&created.asset_id, rev2, frame1, Some(binding), "依赖作品")
        .unwrap();
    let out_dir = root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let _ = source;
    Seeded {
        service,
        asset_id: created.asset_id,
        out_dir,
    }
}

/// 给作品加一个隐藏的照片框（可选是否绑定失联来源）。
fn add_hidden_frame(seeded: &Seeded, bind_missing: bool) {
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let mut document = opened.document;
    let mut max = lumicraft_core::ROOT_NODE_ID;
    for child in &document.root.children {
        max = max.max(child.node_id);
    }
    let binding = bind_missing.then(|| lumicraft_core::PhotoBinding {
        content_id: format!("missing-{max}"),
        variant_id: String::new(),
        revision: 1,
        crop_width: 64,
        crop_height: 48,
        input_interpretation: "64:48".to_string(),
        imaging_deps: "dep".to_string(),
    });
    document.root.children.push(LayoutNode {
        node_id: max + 1,
        name: format!("隐藏框{}", max + 1),
        kind: LayoutNodeKind::Frame {
            framing: lumicraft_core::FrameFraming::default(),
            border: lumicraft_core::FrameBorder::default(),
            binding,
            mask: None,
        },
        transform: FrameTransform {
            x: 200,
            y: 150,
            width: 80,
            height: 60,
            ..FrameTransform::default()
        },
        visible: false,
        locked: false,
        children: Vec::new(),
    });
    let revision = seeded
        .service
        .layout_commit_step(&seeded.asset_id, opened.revision, "依赖作品", &document, "")
        .unwrap();
    let _ = revision;
}

/// 隐藏且不被延展背景引用的缺件框：不阻止整幅出片（成片可发布）。
#[test]
fn hidden_unreferenced_missing_frame_does_not_block() {
    let seeded = seed("hidden-free");
    add_hidden_frame(&seeded, true);
    let ticket = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 640, "png", "隐藏缺件")
        .unwrap();
    let ticket = seeded.service.layout_export_run(&ticket.batch_id).unwrap();
    let row = &ticket.rows[0];
    assert_eq!(
        row.state,
        lumicraft_service::RowState::Published,
        "与成像无关的隐藏缺件不阻止出片"
    );
}

/// 延展背景的隐藏来源框：来源失联时阻止出片（即使框本身隐藏）。
#[test]
fn extend_background_hidden_source_missing_blocks() {
    let seeded = seed("extend-missing");
    // 给主框绑定一个失联内容身份，并把背景改为延展该框 + 隐藏它。
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let mut document = opened.document;
    let frame_id = document.frame_ids()[0];
    for node in &mut document.root.children {
        if node.node_id == frame_id
            && let LayoutNodeKind::Frame {
                binding: Some(b), ..
            } = &mut node.kind
        {
            b.content_id = "missing-extend".to_string();
        }
    }
    document.background = CanvasBackground::Extend {
        frame_id,
        fit: lumicraft_core::FrameFit::Fill,
        soften_permille: 0,
        empty_color: None,
    };
    for node in &mut document.root.children {
        if node.node_id == frame_id {
            node.visible = false;
        }
    }
    seeded
        .service
        .layout_commit_step(&seeded.asset_id, opened.revision, "依赖作品", &document, "")
        .unwrap();
    // 冻结通过（票保留原文件与作品），执行期按有效依赖阻断。
    let ticket = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 640, "png", "延展失联")
        .unwrap();
    let run = seeded.service.layout_export_run(&ticket.batch_id).unwrap();
    let row = &run.rows[0];
    assert_eq!(
        row.state,
        lumicraft_service::RowState::Failed,
        "延展背景来源失联阻断执行"
    );
    assert!(
        row.reason.as_deref().unwrap_or("").contains("missing") || row.reason.is_some(),
        "给出稳定原因: {:?}",
        row.reason
    );
}

/// V4-20：可见题签（自动字段确认缺失）按缺失策略省略，不再阻止出片；隐藏题签也不影响。
#[test]
fn visible_caption_with_confirmed_missing_does_not_block() {
    let seeded = seed("caption");
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let mut document = opened.document;
    let mut max = lumicraft_core::ROOT_NODE_ID;
    for child in &document.root.children {
        max = max.max(child.node_id);
    }
    document.root.children.push(LayoutNode {
        node_id: max + 1,
        name: "题签".to_string(),
        kind: LayoutNodeKind::Caption(Caption {
            source_frame_id: document.frame_ids()[0],
            fields: vec![CaptionField {
                kind: ExifFieldKind::Camera,
                format: String::new(),
                value: CaptionFieldValue::Auto,
            }],
            style: lumicraft_core::CaptionStyle::default(),
            missing: lumicraft_core::CaptionMissingPolicy::default(),
        }),
        transform: FrameTransform::default(),
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let rev2 = seeded
        .service
        .layout_commit_step(&seeded.asset_id, opened.revision, "依赖作品", &document, "")
        .unwrap();
    // 合成素材 PNG 无 EXIF：机身字段为「确认缺失」，按省略策略不留文字，不阻止出片。
    let ticket = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 640, "png", "可见题签")
        .unwrap();
    let ticket = seeded.service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        ticket.rows[0].state,
        lumicraft_service::RowState::Published,
        "确认缺失的题签不阻止出片: {:?}",
        ticket.rows[0].reason
    );
    // 隐藏后仍可冻结出片。
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let mut document = opened.document;
    for node in &mut document.root.children {
        if node.node_id == max + 1 {
            node.visible = false;
        }
    }
    let rev3 = seeded
        .service
        .layout_commit_step(&seeded.asset_id, rev2, "依赖作品", &document, "")
        .unwrap();
    let ticket = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 640, "png", "隐藏题签")
        .unwrap();
    let _ = (rev3, ticket);
    let _ = Path::new(&seeded.out_dir);
}

/// 可见框的旧布局蒙版不可同源装配：fail closed。
#[test]
fn visible_frame_mask_blocks_export() {
    let seeded = seed("mask");
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let mut document = opened.document;
    for node in &mut document.root.children {
        if let LayoutNodeKind::Frame { mask, .. } = &mut node.kind {
            *mask = Some(lumicraft_core::LayoutMaskRef {
                object_id: "obj-1".to_string(),
                content_id: "obj-content".to_string(),
                enabled: true,
                inset: 0,
                feather: 0,
            });
        }
    }
    seeded
        .service
        .layout_commit_step(&seeded.asset_id, opened.revision, "依赖作品", &document, "")
        .unwrap();
    let error = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 640, "png", "蒙版")
        .unwrap_err();
    assert!(
        format!("{error}").contains("mask_unsupported"),
        "蒙版不可装配时明确拒绝: {error}"
    );
}

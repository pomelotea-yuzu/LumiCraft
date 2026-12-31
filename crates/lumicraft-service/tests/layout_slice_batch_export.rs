//! V4-20 任务12 定向验证：切片与套版两类新增任务的冻结与正式写出。
//!
//! 覆盖：
//! - 1600×900 三行三列透明作品：文字、跨格前景与软阴影都跨过切线；右下格排首位；
//!   整幅与九张 PNG 回读 RGBA 逐字节比较、余数列、编号、无辅助线；
//! - 外沿裁切与有留隙设置的取样范围；JPEG 切片尺寸与透明铺底；
//! - 冻结题签/普通文字的实际字形覆盖：字体脚本被替换后仍按原覆盖输出；缺冻结字形显示原因；
//! - 套版按行引用自己的场景、编号空位、单行缺件失败与恢复后只补该行；
//! - 代表批次首片耗时与资源回收记录；预算不足后按原规格重试。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lumicraft_core::{
    BrushStroke, CanvasBackground, ForegroundEdit, FrameEdit, FrameTransform, FrameTransformEdit,
    GradientEnd, LayoutBatchDraft, LayoutBatchRow, LayoutDocument, LayoutNode, LayoutNodeKind,
    LinearRgb, LocalRegion, ParamSet, RegionGeometry, SliceCrop, SliceSettings, TextContent,
};
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{
    EditorService, LayoutPreflightConfirmation, LayoutTicket, OpenSource, RowState, SaveState,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-sliceout-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn attach(root: &Path) -> EditorService {
    attach_with(root, lumicraft_service::budget::BudgetConfig::default())
}

fn attach_with(root: &Path, config: lumicraft_service::budget::BudgetConfig) -> EditorService {
    let workspace = root.join("data").join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::with_config(config, FaultInjector::none());
    service.attach_archive(&workspace).unwrap();
    service
}

fn solid_png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbImage};
    let image = RgbImage::from_fn(width, height, |_, _| image::Rgb(rgb));
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

fn two_tone_png() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbImage};
    let image = RgbImage::from_fn(24, 16, |x, _| {
        if x < 12 {
            image::Rgb([230, 20, 20])
        } else {
            image::Rgb([20, 20, 230])
        }
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

fn fake_glyphs(dir: &Path, name: &str, white: bool) -> PathBuf {
    let path = dir.join(name);
    let raster_body = if white {
        "  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\n"
    } else {
        "  head -c 32 /dev/zero >> \"$raster\"\n"
    };
    let script = format!(
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n{raster_body}else\n  printf '%s' '{{\"text\":\"t\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{{\"glyphs\":[{{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}}]}}]}}'\nfi\n"
    );
    fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn confirmation(
    preflight: &lumicraft_service::LayoutExportPreflight,
) -> LayoutPreflightConfirmation {
    LayoutPreflightConfirmation {
        key: preflight.preflight_key.clone(),
        file_name: preflight.file_name.clone(),
        document_key: preflight.document_key.clone(),
        directory_key: preflight.directory_key.clone(),
        mode: preflight.mode.clone(),
        file_names: preflight
            .rows
            .iter()
            .map(|row| row.file_name.clone())
            .collect(),
        draft_id: preflight.draft_id.clone().unwrap_or_default(),
    }
}

fn px(image: &image::RgbaImage, x: u32, y: u32) -> [u8; 4] {
    image.get_pixel(x, y).0
}

/// 构建 1600×900 三行三列作品：透明底、白色文字、跨格前景（手绘蒙版）与软投影，三者都跨切线。
fn seed_crossing_work(root: &Path) -> (EditorService, String, PathBuf) {
    let src = root.join("source.png");
    fs::write(&src, two_tone_png()).unwrap();
    let service = attach(root);
    service.set_coretext_binary(Some(fake_glyphs(root, "glyphs.sh", true)));
    service
        .open_group_with_source(std::slice::from_ref(&src), OpenSource::Files)
        .unwrap();
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatchAlias::LocalRegion(LocalRegion {
                id: 1,
                enabled: true,
                geometry: RegionGeometry::Brush {
                    strokes: vec![BrushStroke {
                        erase: false,
                        radius: 4.5,
                        feather: 0.2,
                        paths: vec![vec![GradientEnd { x: 6.0, y: 8.0 }]],
                    }],
                },
                params: ParamSet::new(),
            })],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }), "{saved:?}");
    let binding = service.layout_freeze_current_source().unwrap();

    let created = service.layout_create_blank(1600, 900, "跨线作品").unwrap();
    let asset_id = created.asset_id.clone();
    let (rev2, frame_id) = service
        .layout_add_frame(&asset_id, 1, binding.clone(), "跨线作品")
        .unwrap();
    let rev3 = service
        .layout_edit_frame(
            &asset_id,
            rev2,
            frame_id,
            &FrameEdit {
                transform: Some(FrameTransformEdit {
                    x: Some(40),
                    y: Some(40),
                    width: Some(160),
                    height: Some(160),
                    ..FrameTransformEdit::default()
                }),
                visible: Some(false),
                ..FrameEdit::default()
            },
            "跨线作品",
        )
        .unwrap();
    let list = service
        .layout_foreground_candidates(&asset_id, frame_id)
        .unwrap();
    let brush = list
        .candidates
        .iter()
        .find(|candidate| candidate.kind == "brush")
        .expect("手绘蒙版候选");
    let mask = lumicraft_core::LayoutMaskRef {
        object_id: brush.object_id.clone(),
        content_id: brush.content_id.clone(),
        enabled: true,
        inset: 0,
        feather: 0,
    };
    let (rev4, fg_id) = service
        .layout_adopt_foreground(&asset_id, rev3, frame_id, binding, mask, None, "跨线作品")
        .unwrap();
    // 前景：主体圆心约 (470,380)、半径约 112px，跨 x=533 与 y=300 切线；软投影向左下偏移跨线。
    let rev5 = service
        .layout_edit_foreground_node(
            &asset_id,
            rev4,
            fg_id,
            &ForegroundEdit {
                transform: Some(FrameTransformEdit {
                    x: Some(420),
                    y: Some(180),
                    width: Some(400),
                    height: Some(400),
                    ..FrameTransformEdit::default()
                }),
                shadow: Some(lumicraft_core::LayoutShadow {
                    offset_x_permille: 300,
                    offset_y_permille: 300,
                    blur_permille: 200,
                    color: LinearRgb {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                    },
                    density_percent: 50,
                }),
                ..ForegroundEdit::default()
            },
            "跨线作品",
        )
        .unwrap();
    // 白色文字块覆盖 x=480..1080、y=280..410，跨 x=533 / x=1066 / y=300 三条切线。
    let mut document: LayoutDocument = service.layout_open(&asset_id).unwrap().document;
    document.root.children.push(LayoutNode {
        node_id: fg_id + 1,
        name: "跨线文字".to_string(),
        kind: LayoutNodeKind::Text(TextContent {
            lines: vec!["跨线文字".to_string()],
            font_family: "system".to_string(),
            font_size: 24,
            color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            ..TextContent::default()
        }),
        transform: FrameTransform {
            x: 480,
            y: 280,
            width: 600,
            height: 130,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let _ = service
        .layout_commit_step(&asset_id, rev5, "跨线作品", &document, "")
        .unwrap();
    (service, asset_id, root.join("out"))
}

// EditPatch 由服务层导出，避免与核心同名类型混淆。
use lumicraft_service::gesture::EditPatch as EditPatchAlias;

#[test]
fn slice_ticket_shares_scene_reassembles_and_handles_crop_gutter_jpeg() {
    let root = temp_dir("slice");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let (service, asset_id, _) = seed_crossing_work(&root);
    let revision = service.layout_open(&asset_id).unwrap().revision;

    // 整幅参考成片（同场景同规格）。
    let whole_pre = service
        .layout_export_preflight(&asset_id, &out, 1600, "png", "整幅参考", "whole")
        .unwrap();
    let whole_ticket = service
        .layout_export_freeze_preflighted(
            &asset_id,
            &out,
            1600,
            "png",
            "整幅参考",
            &confirmation(&whole_pre),
        )
        .unwrap();
    let whole_ticket = service.layout_export_run(&whole_ticket.batch_id).unwrap();
    assert_eq!(whole_ticket.rows[0].state, RowState::Published);
    let whole_path = out.join(&whole_ticket.rows[0].file_name);
    let whole = image::open(&whole_path).unwrap().to_rgba8();
    assert_eq!(whole.dimensions(), (1600, 900));
    // 三要素都跨过切线：
    // 文字（白）在 x=532/533、y=290 两侧都可见。
    assert!(
        px(&whole, 530, 290).iter().take(3).all(|v| *v > 235),
        "文字跨 x=533"
    );
    assert!(
        px(&whole, 540, 290).iter().take(3).all(|v| *v > 235),
        "文字跨 x=533 右侧"
    );
    assert!(px(&whole, 532, 290).iter().take(3).all(|v| *v > 235));
    assert!(px(&whole, 533, 290).iter().take(3).all(|v| *v > 235));
    // 前景（红）在 x=533 两侧均不透明（y=450 避开文字，仍在主体圆内）。
    let fg_left = px(&whole, 530, 450);
    let fg_right = px(&whole, 540, 450);
    assert!(
        fg_left[0] > 150 && fg_left[3] > 180 && fg_right[0] > 150 && fg_right[3] > 150,
        "前景跨 x=533: {fg_left:?} / {fg_right:?}"
    );
    // 软阴影在 x=533 两侧的透明区（y=500，主体圆外）均可见且为暗色投影。
    let shadow_left = px(&whole, 520, 500);
    let shadow_right = px(&whole, 545, 500);
    assert!(
        shadow_left[3] > 15
            && shadow_left[0] < 140
            && shadow_right[3] > 15
            && shadow_right[0] < 140,
        "软阴影跨 x=533: {shadow_left:?} / {shadow_right:?}"
    );
    assert_eq!(px(&whole, 0, 0)[3], 0, "透明背景");

    // 切片：右下格排首位（反序出片），九片 PNG。
    let reverse: Vec<u32> = (0..9).rev().collect();
    let revision = service
        .layout_set_slice_settings(
            &asset_id,
            revision,
            SliceSettings::grid(3, 3),
            false,
            "跨线作品",
        )
        .unwrap();
    let revision = service
        .layout_set_slice_order(&asset_id, revision, &reverse, "跨线作品")
        .unwrap();
    assert!(revision > 0);
    let slice_pre = service
        .layout_export_preflight(&asset_id, &out, 1600, "png", "拼图", "slice")
        .unwrap();
    assert!(slice_pre.conflict.is_none());
    assert_eq!(slice_pre.rows.len(), 9);
    assert_eq!(slice_pre.rows[0].file_name, "拼图_1.png");
    let slice_ticket = service
        .layout_export_freeze_slices_preflighted(
            &asset_id,
            &out,
            1600,
            "png",
            "拼图",
            &confirmation(&slice_pre),
        )
        .unwrap();
    assert_eq!(slice_ticket.mode, "slice");
    assert_eq!(
        (slice_ticket.scene_width, slice_ticket.scene_height),
        (1600, 900)
    );
    assert_eq!(slice_ticket.rows.len(), 9);
    assert_eq!(
        (slice_ticket.rows[0].index, slice_ticket.rows[0].ordinal),
        (8, 1)
    );
    assert_eq!(
        (
            slice_ticket.rows[0].x,
            slice_ticket.rows[0].y,
            slice_ticket.rows[0].width,
            slice_ticket.rows[0].height
        ),
        (1066, 599, 534, 301)
    );
    assert_eq!(
        slice_ticket
            .rows
            .iter()
            .map(|row| row.width)
            .collect::<Vec<_>>(),
        vec![534, 533, 533, 534, 533, 533, 534, 533, 533],
        "余数列 534 落在每行末列"
    );
    let started = Instant::now();
    let slice_ticket = service.layout_export_run(&slice_ticket.batch_id).unwrap();
    let elapsed = started.elapsed();
    eprintln!("slice batch 9× 1600×900 (shared whole) elapsed={elapsed:?}");
    assert!(
        slice_ticket
            .rows
            .iter()
            .all(|row| row.state == RowState::Published),
        "{:?}",
        slice_ticket
            .rows
            .iter()
            .map(|r| (&r.file_name, &r.state, &r.reason))
            .collect::<Vec<_>>()
    );
    let snapshot = service.budget_snapshot();
    assert_eq!(snapshot.preview_frame, 0, "整幅缓冲预算租约随批次回收");
    assert!(
        snapshot.peak_frame >= 1600 * 900 * 16,
        "代表批次记录整幅缓冲峰值: {}",
        snapshot.peak_frame
    );

    // 按坐标拼回并与整幅 PNG 逐字节比较 RGBA（含透明边、余数列；无辅助线）。
    let mut reassembled = vec![0_u8; 1600 * 900 * 4];
    for row in &slice_ticket.rows {
        let image = image::open(out.join(&row.file_name)).unwrap().to_rgba8();
        assert_eq!(
            image.dimensions(),
            (row.width, row.height),
            "{}",
            row.file_name
        );
        for y in 0..row.height {
            for x in 0..row.width {
                let dst = ((row.y + y) as usize * 1600 + (row.x + x) as usize) * 4;
                reassembled[dst..dst + 4].copy_from_slice(&image.get_pixel(x, y).0);
            }
        }
    }
    assert!(
        reassembled == whole.as_raw().as_slice(),
        "九张切片按坐标拼回应与整幅 PNG 解码 RGBA 完全一致"
    );

    // 外沿裁切 + 有留隙：每片取样范围与整幅对应矩形一致；边界与留隙被扣除。
    let mut cropped = SliceSettings::grid(3, 3);
    cropped.crop = SliceCrop {
        left_permille: 100,
        top_permille: 100,
        right_permille: 900,
        bottom_permille: 900,
    };
    cropped.v_cuts_permille = vec![300, 600];
    cropped.h_cuts_permille = vec![400, 700];
    cropped.v_gutters = vec![20, 30];
    cropped.h_gutters = vec![10, 20];
    cropped.order = (0..9).rev().collect();
    let _ = service
        .layout_set_slice_settings(&asset_id, revision, cropped, false, "跨线作品")
        .unwrap();
    let crop_pre = service
        .layout_export_preflight(&asset_id, &out, 1600, "png", "裁切", "slice")
        .unwrap();
    let crop_ticket = service
        .layout_export_freeze_slices_preflighted(
            &asset_id,
            &out,
            1600,
            "png",
            "裁切",
            &confirmation(&crop_pre),
        )
        .unwrap();
    let crop_ticket = service.layout_export_run(&crop_ticket.batch_id).unwrap();
    assert!(
        crop_ticket
            .rows
            .iter()
            .all(|r| r.state == RowState::Published)
    );
    let mut grid_rects: Vec<(u32, u32, u32, u32)> = Vec::new();
    for row in &crop_ticket.rows {
        assert!(row.x >= 160 && row.y >= 90, "裁切外沿被扣除: {row:?}");
        assert!(
            row.x + row.width <= 1440 && row.y + row.height <= 810,
            "裁切右下被扣除: {row:?}"
        );
        let slice = image::open(out.join(&row.file_name)).unwrap().to_rgba8();
        assert_eq!(slice.dimensions(), (row.width, row.height));
        // 与整幅同矩形取样逐像素一致。
        for y in 0..row.height {
            for x in 0..row.width {
                assert_eq!(
                    slice.get_pixel(x, y).0,
                    px(&whole, row.x + x, row.y + y),
                    "切片 ({},{}) 对应整幅 ({},{}) 取样一致",
                    x,
                    y,
                    row.x + x,
                    row.y + y
                );
            }
        }
        grid_rects.push((row.x, row.y, row.width, row.height));
    }
    // 留隙从两侧各扣一半：相邻列之间存在空隙。
    grid_rects.sort_by_key(|(x, y, _, _)| (*y, *x));
    for row_index in 0..3 {
        let left = grid_rects[row_index * 3];
        let right = grid_rects[row_index * 3 + 1];
        assert!(
            right.0 > left.0 + left.2,
            "竖向留隙扣除出间隔: {left:?} / {right:?}"
        );
    }
    assert!(
        grid_rects[3].1 > grid_rects[0].1 + grid_rects[0].3,
        "横向留隙扣除出间隔"
    );

    // JPEG 切片：尺寸按矩形，透明背景在线性白上铺底。
    let jpeg_pre = service
        .layout_export_preflight(&asset_id, &out, 1600, "jpeg", "切片JPG", "slice")
        .unwrap();
    assert_eq!(jpeg_pre.rows[0].file_name, "切片JPG_1.jpg");
    let jpeg_ticket = service
        .layout_export_freeze_slices_preflighted(
            &asset_id,
            &out,
            1600,
            "jpeg",
            "切片JPG",
            &confirmation(&jpeg_pre),
        )
        .unwrap();
    let jpeg_ticket = service.layout_export_run(&jpeg_ticket.batch_id).unwrap();
    assert!(
        jpeg_ticket
            .rows
            .iter()
            .all(|r| r.state == RowState::Published)
    );
    // 找左上格（index 0）：矩形 x=160..，其左上角是透明背景 → JPEG 白底。
    let top_left = jpeg_ticket
        .rows
        .iter()
        .find(|row| row.index == 0)
        .expect("左上格");
    let jpeg = image::open(out.join(&top_left.file_name))
        .unwrap()
        .to_rgb8();
    assert_eq!(jpeg.dimensions(), (top_left.width, top_left.height));
    let corner = jpeg.get_pixel(2, 2).0;
    assert!(
        corner.iter().all(|v| *v > 235),
        "JPEG 透明区域铺白底: {corner:?}"
    );
    drop(service);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn frozen_text_glyphs_survive_glyph_script_replacement_and_missing_object_is_reported() {
    let root = temp_dir("glyph");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let service = attach(&root);
    let glyph_script = fake_glyphs(&root, "glyphs.sh", true);
    service.set_coretext_binary(Some(glyph_script.clone()));
    let created = service.layout_create_blank(300, 150, "字形作品").unwrap();
    let asset_id = created.asset_id.clone();
    let mut document: LayoutDocument = service.layout_open(&asset_id).unwrap().document;
    document.root.children.push(LayoutNode {
        node_id: 2,
        name: "文字".to_string(),
        kind: LayoutNodeKind::Text(TextContent {
            lines: vec!["冻结文字".to_string()],
            font_family: "system".to_string(),
            font_size: 24,
            color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            ..TextContent::default()
        }),
        transform: FrameTransform {
            x: 60,
            y: 50,
            width: 160,
            height: 50,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let revision = service
        .layout_commit_step(&asset_id, created.revision, "字形作品", &document, "")
        .unwrap();
    assert!(revision >= 2);

    let freeze = |base: &str, service: &EditorService| -> LayoutTicket {
        let pre = service
            .layout_export_preflight(&asset_id, &out, 300, "png", base, "whole")
            .unwrap();
        service
            .layout_export_freeze_preflighted(
                &asset_id,
                &out,
                300,
                "png",
                base,
                &confirmation(&pre),
            )
            .unwrap()
    };
    let ticket_a = freeze("冻结字形A", &service);
    let ticket_b = freeze("冻结字形B", &service);
    let mut ticket_missing = freeze("缺字形", &service);
    // 篡改冻结场景：删掉普通文字的字形覆盖（模拟缺冻结对象）。
    ticket_missing.scene.text_glyphs.clear();
    service
        .archive()
        .unwrap()
        .put_layout_ticket(&ticket_missing, "running")
        .unwrap();

    // 参考：脚本仍为全白覆盖时出片，文字区域为不透明白。
    let ticket_a = service.layout_export_run(&ticket_a.batch_id).unwrap();
    assert_eq!(
        ticket_a.rows[0].state,
        RowState::Published,
        "{:?}",
        ticket_a.rows[0].reason
    );
    let image_a = image::open(out.join(&ticket_a.rows[0].file_name))
        .unwrap()
        .to_rgba8();
    let text_pixel = px(&image_a, 100, 70);
    assert!(
        text_pixel.iter().all(|v| *v > 245),
        "冻结字形覆盖应输出白色文字: {text_pixel:?}"
    );

    // 字体脚本被同名替换为零覆盖（模拟字体被移走/同名更换）：冻结票仍按原覆盖输出。
    fake_glyphs(&root, "glyphs.sh", false);
    let ticket_b = service.layout_export_run(&ticket_b.batch_id).unwrap();
    assert_eq!(
        ticket_b.rows[0].state,
        RowState::Published,
        "{:?}",
        ticket_b.rows[0].reason
    );
    let image_b = image::open(out.join(&ticket_b.rows[0].file_name))
        .unwrap()
        .to_rgba8();
    assert!(
        image_b.as_raw() == image_a.as_raw(),
        "字体脚本被替换后仍按冻结字形覆盖输出（不重排字体重栅格）"
    );
    assert!(px(&image_b, 100, 70).iter().all(|v| *v > 245));

    // 缺冻结对象的行显示稳定原因，不写文件。
    let ticket_missing = service.layout_export_run(&ticket_missing.batch_id).unwrap();
    assert_eq!(ticket_missing.rows[0].state, RowState::Failed);
    let reason = ticket_missing.rows[0].reason.clone().unwrap_or_default();
    assert!(
        reason.contains("glyph_frozen_missing"),
        "缺冻结字形原因: {reason}"
    );
    assert!(!out.join("缺字形.png").exists());
    drop(service);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn batch_ticket_uses_per_row_scenes_keeps_numbering_gaps_and_recovers_missing_row() {
    let root = temp_dir("batchout");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let photo = root.join("photo.png");
    let green = solid_png(24, 16, [30, 210, 50]);
    fs::write(&photo, &green).unwrap();
    let service = attach(&root);

    // 作品一：纯红底；作品二：蓝底 + 一个绑定照片的绿色小框。
    let work1 = service.layout_create_blank(100, 50, "红幅").unwrap();
    let opened = service.layout_open(&work1.asset_id).unwrap();
    let mut red = opened.document;
    red.background = CanvasBackground::Solid(LinearRgb {
        r: 1.0,
        g: 0.0,
        b: 0.0,
    });
    service
        .layout_commit_step(&work1.asset_id, opened.revision, "红幅", &red, "")
        .unwrap();

    let work2 = service.layout_create_blank(50, 100, "蓝图").unwrap();
    let opened = service.layout_open(&work2.asset_id).unwrap();
    let mut blue = opened.document;
    blue.background = CanvasBackground::Solid(LinearRgb {
        r: 0.0,
        g: 0.0,
        b: 1.0,
    });
    let rev2 = service
        .layout_commit_step(&work2.asset_id, opened.revision, "蓝图", &blue, "")
        .unwrap();
    service
        .open_group_with_source(std::slice::from_ref(&photo), OpenSource::Files)
        .unwrap();
    service
        .set_param("exposure.ev", lumicraft_core::ParamValue::F32(0.1))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    let binding = service.layout_freeze_current_source().unwrap();
    let (rev3, frame_id) = service
        .layout_add_frame(&work2.asset_id, rev2, binding, "蓝图")
        .unwrap();
    let _ = service
        .layout_edit_frame(
            &work2.asset_id,
            rev3,
            frame_id,
            &FrameEdit {
                transform: Some(FrameTransformEdit {
                    x: Some(10),
                    y: Some(20),
                    width: Some(20),
                    height: Some(20),
                    ..FrameTransformEdit::default()
                }),
                ..FrameEdit::default()
            },
            "蓝图",
        )
        .unwrap();

    let archive = service.archive().unwrap();
    let mut draft = LayoutBatchDraft::new(
        "lb-out".to_string(),
        "tpl-1".to_string(),
        1,
        "curation".to_string(),
    );
    let row = |id: &str, work: &str| {
        let mut row = LayoutBatchRow::new(
            id.to_string(),
            format!("cid-{id}"),
            String::new(),
            0,
            format!("{id}.png"),
        );
        row.work_asset_id = work.to_string();
        row
    };
    draft.rows = vec![
        row("r1", &work1.asset_id),
        row("r2", ""),
        row("r3", &work2.asset_id),
        row("r4", ""),
    ];
    draft.excluded.push("r4".to_string());
    archive.create_layout_batch_draft(&mut draft).unwrap();

    let pre = service
        .layout_batch_export_preflight("lb-out", &out, 300, "png", "套版")
        .unwrap();
    assert_eq!(pre.rows[0].state, "ready");
    assert_eq!(pre.rows[2].state, "ready");
    let ticket = service
        .layout_export_freeze_batch_preflighted(
            "lb-out",
            &out,
            300,
            "png",
            "套版",
            &confirmation(&pre),
        )
        .unwrap();
    assert_eq!(ticket.mode, "batch");
    assert_eq!(ticket.scenes.len(), 2, "每个就绪行冻结自己的场景");
    assert_eq!(ticket.draft_id, "lb-out");
    assert_eq!(ticket.rows.len(), 2, "受阻行不进票，编号空位保留");
    assert_eq!(
        ticket
            .rows
            .iter()
            .map(|row| row.ordinal)
            .collect::<Vec<_>>(),
        vec![1, 3]
    );
    assert_eq!(
        ticket
            .rows
            .iter()
            .map(|row| row.file_name.as_str())
            .collect::<Vec<_>>(),
        vec!["套版_1.png", "套版_3.png"]
    );
    assert_eq!(
        ticket
            .rows
            .iter()
            .map(|row| row.scene_index)
            .collect::<Vec<_>>(),
        vec![0, 1],
        "行引用各自场景"
    );

    // 冻结后移除作品二的照片来源：行 1 独立写出，行 3 失败并显示原因。
    fs::remove_file(&photo).unwrap();
    let run1 = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        run1.rows[0].state,
        RowState::Published,
        "{:?}",
        run1.rows[0].reason
    );
    assert_eq!(run1.rows[1].state, RowState::Failed);
    let reason = run1.rows[1].reason.clone().unwrap_or_default();
    assert!(
        reason.contains("source_missing") || reason.contains("not_found"),
        "缺冻结对象原因: {reason}"
    );
    assert!(out.join("套版_1.png").exists());
    assert!(!out.join("套版_3.png").exists());
    let image1 = image::open(out.join("套版_1.png")).unwrap().to_rgba8();
    assert_eq!(image1.dimensions(), (300, 150));
    let red_pixel = px(&image1, 10, 10);
    assert!(
        red_pixel[0] > 230 && red_pixel[1] < 30 && red_pixel[2] < 30,
        "行 1 用作品一自己的场景: {red_pixel:?}"
    );

    // 恢复同一照片后只补失败行；已发布行保持发布且文件不变。
    fs::write(&photo, &green).unwrap();
    let run2 = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(run2.rows[0].state, RowState::Published);
    assert_eq!(
        run2.rows[1].state,
        RowState::Published,
        "{:?}",
        run2.rows[1].reason
    );
    let image3 = image::open(out.join("套版_3.png")).unwrap().to_rgba8();
    assert_eq!(image3.dimensions(), (150, 300));
    let blue_corner = px(&image3, 5, 5);
    assert!(
        blue_corner[2] > 230 && blue_corner[0] < 30,
        "行 3 用作品二自己的场景: {blue_corner:?}"
    );
    let photo_pixel = px(&image3, 60, 90);
    assert!(
        photo_pixel[1] > 150 && photo_pixel[0] < 120,
        "作品二的绑定照片进入自己的场景: {photo_pixel:?}"
    );
    drop(archive);
    drop(service);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn slice_budget_shortage_marks_rows_failed_and_retries_same_spec_after_recovery() {
    let root = temp_dir("budget");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let small = attach_with(
        &root,
        lumicraft_service::budget::BudgetConfig {
            max_frame_bytes: 1024,
            ..lumicraft_service::budget::BudgetConfig::default()
        },
    );
    let created = small.layout_create_blank(300, 200, "预算作品").unwrap();
    let asset_id = created.asset_id.clone();
    let revision = small
        .layout_set_slice_settings(&asset_id, 1, SliceSettings::grid(3, 3), false, "预算作品")
        .unwrap();
    assert_eq!(revision, 2);
    let pre = small
        .layout_export_preflight(&asset_id, &out, 300, "png", "预算", "slice")
        .unwrap();
    let ticket = small
        .layout_export_freeze_slices_preflighted(
            &asset_id,
            &out,
            300,
            "png",
            "预算",
            &confirmation(&pre),
        )
        .unwrap();
    let failed = small.layout_export_run(&ticket.batch_id).unwrap();
    assert!(
        failed.rows.iter().all(|row| row.state == RowState::Failed),
        "预算不足时全部行失败但不崩溃: {:?}",
        failed
            .rows
            .iter()
            .map(|r| (&r.state, &r.reason))
            .collect::<Vec<_>>()
    );
    assert!(
        failed.rows[0]
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("budget"),
        "原因带预算稳定码: {:?}",
        failed.rows[0].reason
    );
    assert!(!out.join("预算_1.png").exists());
    assert_eq!(
        small.budget_snapshot().preview_frame,
        0,
        "失败不遗留预算占用"
    );
    small.close_archive().unwrap();
    drop(small);

    // 资源恢复后按原规格重试同一票据：只补未完成行。
    let normal = attach(&root);
    let retried = normal.layout_export_run(&ticket.batch_id).unwrap();
    assert!(
        retried
            .rows
            .iter()
            .all(|row| row.state == RowState::Published),
        "{:?}",
        retried
            .rows
            .iter()
            .map(|r| (&r.state, &r.reason))
            .collect::<Vec<_>>()
    );
    let snapshot = normal.budget_snapshot();
    assert_eq!(snapshot.preview_frame, 0, "重试成功后整幅缓冲租约归还");
    let first = image::open(out.join("预算_1.png")).unwrap().to_rgba8();
    let expected_row = &retried.rows[0];
    assert_eq!(
        first.dimensions(),
        (expected_row.width, expected_row.height)
    );
    drop(normal);
    let _ = fs::remove_dir_all(&root);
}

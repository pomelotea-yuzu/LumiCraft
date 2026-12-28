//! FIX10 · 任务21：排版只读像素检查、整幅出片与重开一致；透明 PNG 与多画幅画框。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "代表性画框的取景、透明边缘与重开一致性按像素逐项断言"
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use lumicraft_core::{
    FrameBorderEdit, FrameEdit, FrameFit, FrameFramingEdit, FrameTransformEdit, LinearRgb,
};
use lumicraft_service::{EditorService, OpenSource, RowState};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-fix10-layout-inspect-{tag}-{nanos}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 80×40 透明 PNG：左半不透明纯红，右半 alpha=0 但带隐藏绿色，供预乘边缘验证。
fn transparent_source(path: &std::path::Path) {
    let img = RgbaImage::from_fn(80, 40, |x, _| {
        if x < 40 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 255, 0, 0])
        }
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn decode_png(bytes: &[u8]) -> RgbaImage {
    image::load_from_memory(bytes).unwrap().to_rgba8()
}

#[test]
fn layout_inspect_matches_export_and_reopen_with_transparent_multiaspect_frames() {
    let root = temp_dir("inspect");
    let source = root.join("alpha.png");
    transparent_source(&source);
    let workspace = root.join("data/workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
        .open_group_with_source(std::slice::from_ref(&source), OpenSource::Files)
        .unwrap();
    let created = service
        .layout_create_blank(160, 90, "透明画框检查")
        .unwrap();
    let binding = service.layout_freeze_current_source().unwrap();
    let (rev2, frame_a) = service
        .layout_add_frame(&created.asset_id, 1, binding.clone(), "透明画框检查")
        .unwrap();
    assert_eq!(rev2, 2);
    // 竖一点画框 + 适应留白 + 白描边圆角：透明 PNG 右半保持透明，隐藏色不渗入。
    let rev3 = service
        .layout_edit_frame(
            &created.asset_id,
            2,
            frame_a,
            &FrameEdit {
                framing: Some(FrameFramingEdit {
                    fit: Some(FrameFit::Adapt),
                    center_x_permille: Some(500),
                    center_y_permille: Some(500),
                    ..FrameFramingEdit::default()
                }),
                border: Some(FrameBorderEdit {
                    radius_permille: Some(300),
                    stroke_permille: Some(100),
                    stroke_color: Some(LinearRgb {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                    }),
                    ..FrameBorderEdit::default()
                }),
                transform: Some(FrameTransformEdit {
                    x: Some(20),
                    y: Some(10),
                    width: Some(80),
                    height: Some(70),
                    ..FrameTransformEdit::default()
                }),
                ..FrameEdit::default()
            },
            "透明画框检查",
        )
        .unwrap();
    assert_eq!(rev3, 3);
    let (rev4, frame_b) = service
        .layout_add_frame(&created.asset_id, 3, binding, "透明画框检查")
        .unwrap();
    assert_eq!(rev4, 4);
    // 旋转 90° + 水平翻转 + 圆角描边：统一采样顺序，四角按圆角裁切。
    let rev5 = service
        .layout_edit_frame(
            &created.asset_id,
            4,
            frame_b,
            &FrameEdit {
                framing: Some(FrameFramingEdit {
                    fit: Some(FrameFit::Fill),
                    center_x_permille: Some(200),
                    center_y_permille: Some(500),
                    scale_percent: Some(100),
                }),
                border: Some(FrameBorderEdit {
                    radius_permille: Some(300),
                    stroke_permille: Some(100),
                    stroke_color: Some(LinearRgb {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                    }),
                    ..FrameBorderEdit::default()
                }),
                transform: Some(FrameTransformEdit {
                    x: Some(100),
                    y: Some(10),
                    width: Some(50),
                    height: Some(70),
                    angle_millideg: Some(90_000),
                    flip_h: Some(true),
                    ..FrameTransformEdit::default()
                }),
                ..FrameEdit::default()
            },
            "透明画框检查",
        )
        .unwrap();
    assert_eq!(rev5, 5);

    // 只读检查：不改修订、不写历史、不产生新票。
    let before = service.layout_open(&created.asset_id).unwrap();
    let tickets_before = service.layout_unfinished_tickets().unwrap().len();
    let inspected = service
        .layout_inspect_frame(&created.asset_id, Some(frame_a), 160)
        .unwrap();
    let after = service.layout_open(&created.asset_id).unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.document, before.document);
    assert_eq!(
        service.layout_unfinished_tickets().unwrap().len(),
        tickets_before
    );
    let inspected_png = decode_png(&inspected);
    assert_eq!(inspected_png.dimensions(), (160, 90));

    // 画框 A（适应、透明源）：照片完整可见居中，竖框上下留透明；右半透明不显示隐藏绿。
    assert_eq!(
        inspected_png.get_pixel(60, 20)[3],
        0,
        "适应框内上方透明留白"
    );
    let red = inspected_png.get_pixel(30, 45);
    assert!(red[0] > 240 && red[3] == 255, "左半不透明红: {red:?}");
    let hidden = inspected_png.get_pixel(85, 45);
    assert_eq!(hidden[3], 0, "右半 alpha=0 保持透明: {hidden:?}");
    assert!(hidden[1] < 8, "隐藏绿色不污染透明区域: {hidden:?}");
    // 画框 B（旋转翻转 + 圆角）：中心显示照片，圆角外尖角透明。
    assert_eq!(inspected_png.get_pixel(91, 21)[3], 0, "旋转翻转框圆角裁角");
    let center = inspected_png.get_pixel(125, 45);
    assert_eq!(center[3], 255, "旋转框中心不透明: {center:?}");
    assert!(center[0] > 200, "旋转框中心为照片红色: {center:?}");

    // 整幅出片：同一作品同尺度 PNG，像素与只读检查逐点一致。
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let ticket = service
        .layout_export_freeze(&created.asset_id, &out, 160, "png", "检查")
        .unwrap();
    let ticket = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        ticket.rows[0].state,
        RowState::Published,
        "{:?}",
        ticket.rows[0].reason
    );
    let exported_bytes = std::fs::read(out.join(&ticket.rows[0].file_name)).unwrap();
    let exported_png = decode_png(&exported_bytes);
    assert_eq!(exported_png.dimensions(), inspected_png.dimensions());
    assert_eq!(
        exported_png.as_raw(),
        inspected_png.as_raw(),
        "只读检查画面与整幅成片像素一致"
    );

    // 重开并从原票恢复：作品像素与成片仍一致，原票保持已发布。
    service.close_archive().unwrap();
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    assert_eq!(reopened.layout_open(&created.asset_id).unwrap().revision, 5);
    let re_inspected = reopened
        .layout_inspect_frame(&created.asset_id, Some(frame_a), 160)
        .unwrap();
    assert_eq!(
        decode_png(&re_inspected).as_raw(),
        exported_png.as_raw(),
        "重开后只读检查与成片一致"
    );
    let resumed = reopened.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(resumed.rows[0].state, RowState::Published);
    assert_eq!(
        std::fs::read(out.join(&resumed.rows[0].file_name)).unwrap(),
        exported_bytes
    );
    let missing = reopened
        .layout_inspect_frame(&created.asset_id, Some(99), 160)
        .unwrap_err();
    assert_eq!(
        missing.stable_code(),
        "service.fault.layout_inspect.frame_missing"
    );
    let _ = reopened.flush_saves(Duration::from_secs(1));
    let _ = reopened.close_archive();
    std::fs::remove_dir_all(root).unwrap();
}

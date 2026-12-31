//! V4-20 任务9 定向验证：跨格前景进入共享场景、画布检查与整幅出片。
//!
//! 覆盖：
//! - 采用手绘蒙版建立前景后独立旋转／缩放，主体实际伸出来源框；
//! - 透明边（柔和覆盖）与框外软投影；投影在主体之后、主体不被压暗；
//! - 与相邻画框和文字节点的层序（前景盖住相邻框、文字盖住前景）；
//! - 重开并换掉来源框照片后，已采用前景仍按自己确认的照片修法与覆盖出片；
//! - 画布检查预览与整幅回读使用同一场景；
//! - 源照片被换／删后前景诊断指出覆盖网格或绑定问题。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{
    BrushStroke, ForegroundEdit, FrameEdit, FrameTransform, FrameTransformEdit, GradientEnd,
    LayoutDocument, LayoutNode, LayoutNodeKind, LinearRgb, LocalRegion, ParamSet, RegionGeometry,
    TextContent,
};
use lumicraft_service::gesture::EditPatch;
use lumicraft_service::{EditorService, OpenSource, RowState, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-fgrender-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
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

/// 24×16 竖向双色：左半红、右半蓝。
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

fn fake_glyphs(dir: &Path) -> PathBuf {
    let path = dir.join("fake-glyphs.sh");
    fs::write(
        &path,
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\nelse\n  printf '%s' '{\"text\":\"caption\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{\"glyphs\":[{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}]}]}'\nfi\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn attach(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

fn freeze_and_run(service: &EditorService, asset_id: &str, out_dir: &Path, base: &str) -> PathBuf {
    let ticket = service
        .layout_export_freeze(asset_id, out_dir, 240, "png", base)
        .unwrap();
    let ticket = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        ticket.rows[0].state,
        RowState::Published,
        "整幅出片应成功: {:?}",
        ticket.rows[0].reason
    );
    out_dir.join(&ticket.rows[0].file_name)
}

fn px(image: &image::RgbaImage, x: u32, y: u32) -> [u8; 4] {
    image.get_pixel(x, y).0
}

#[test]
fn foreground_renders_rotated_soft_edge_shadow_and_layer_order_and_survives_frame_swap() {
    let root = temp_dir("render");
    let src_a = root.join("a.png");
    let src_b = root.join("b.png");
    let src_c = root.join("c.png");
    fs::write(&src_a, two_tone_png()).unwrap();
    fs::write(&src_b, solid_png(16, 16, [20, 220, 40])).unwrap();
    fs::write(&src_c, solid_png(24, 16, [240, 220, 20])).unwrap();
    let service = attach(&root);
    service.set_coretext_binary(Some(fake_glyphs(&root)));

    // 照片 A：确认修法带手绘蒙版（源网格左半 (6,8) 圆形，羽化 0.2）。
    service
        .open_group_with_source(std::slice::from_ref(&src_a), OpenSource::Files)
        .unwrap();
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::LocalRegion(LocalRegion {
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
    let binding_a = service.layout_freeze_current_source().unwrap();

    // 照片 B（相邻框用绿色）与 C（之后替换来源框的黄色）。
    let binding_b = {
        service
            .open_group_with_source(std::slice::from_ref(&src_b), OpenSource::Files)
            .unwrap();
        service
            .set_param("exposure.ev", lumicraft_core::ParamValue::F32(0.2))
            .unwrap();
        service.commit().unwrap();
        let _ = service.flush_saves(Duration::from_secs(5));
        service.layout_freeze_current_source().unwrap()
    };
    let binding_c = {
        service
            .open_group_with_source(std::slice::from_ref(&src_c), OpenSource::Files)
            .unwrap();
        service
            .set_param("exposure.ev", lumicraft_core::ParamValue::F32(0.4))
            .unwrap();
        service.commit().unwrap();
        let _ = service.flush_saves(Duration::from_secs(5));
        service.layout_freeze_current_source().unwrap()
    };

    // 作品：来源框 A 在 (100,60,48,48)，相邻框 B 在 (150,80,36,30)，两者重叠。
    let created = service.layout_create_blank(240, 200, "前景成片").unwrap();
    let asset_id = created.asset_id.clone();
    let (rev2, frame_a) = service
        .layout_add_frame(&asset_id, 1, binding_a.clone(), "前景成片")
        .unwrap();
    let rev3 = service
        .layout_edit_frame(
            &asset_id,
            rev2,
            frame_a,
            &FrameEdit {
                transform: Some(FrameTransformEdit {
                    x: Some(100),
                    y: Some(60),
                    width: Some(48),
                    height: Some(48),
                    ..FrameTransformEdit::default()
                }),
                ..FrameEdit::default()
            },
            "前景成片",
        )
        .unwrap();
    let (rev4, frame_b) = service
        .layout_add_frame(&asset_id, rev3, binding_b.clone(), "前景成片")
        .unwrap();
    assert!(frame_b > frame_a);
    let rev5 = service
        .layout_edit_frame(
            &asset_id,
            rev4,
            frame_b,
            &FrameEdit {
                transform: Some(FrameTransformEdit {
                    x: Some(150),
                    y: Some(80),
                    width: Some(36),
                    height: Some(30),
                    ..FrameTransformEdit::default()
                }),
                ..FrameEdit::default()
            },
            "前景成片",
        )
        .unwrap();

    // 从来源框候选（离线手绘蒙版）显式采用，再独立放大并旋转 90°。
    let list = service
        .layout_foreground_candidates(&asset_id, frame_a)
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
    let (rev6, fg_id) = service
        .layout_adopt_foreground(
            &asset_id,
            rev5,
            frame_a,
            binding_a.clone(),
            mask,
            None,
            "前景成片",
        )
        .unwrap();
    let rev7 = service
        .layout_edit_foreground_node(
            &asset_id,
            rev6,
            fg_id,
            &ForegroundEdit {
                transform: Some(FrameTransformEdit {
                    x: Some(100),
                    y: Some(60),
                    width: Some(96),
                    height: Some(96),
                    angle_millideg: Some(90_000),
                    ..FrameTransformEdit::default()
                }),
                ..ForegroundEdit::default()
            },
            "前景成片",
        )
        .unwrap();

    // 在最上层加一个文字节点（覆盖前景左半一小块）检验层序：框 → 相邻框 → 前景 → 文字。
    let opened = service.layout_open(&asset_id).unwrap();
    let mut document: LayoutDocument = opened.document;
    document.root.children.push(LayoutNode {
        node_id: fg_id + 1,
        name: "文字".to_string(),
        kind: LayoutNodeKind::Text(TextContent {
            lines: vec!["前景文字".to_string()],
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
            x: 142,
            y: 76,
            width: 12,
            height: 18,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let rev8 = service
        .layout_commit_step(&asset_id, rev7, "前景成片", &document, "")
        .unwrap();

    // 主体覆盖叠加预览：按采用时的取景换算到可见内框，带旋转与覆盖占比。
    let overlays = service.layout_foreground_overlays(&asset_id).unwrap();
    assert_eq!(overlays.len(), 1);
    assert_eq!(overlays[0].node_id, fg_id);
    assert_eq!((overlays[0].x, overlays[0].y), (100, 60));
    assert_eq!((overlays[0].width, overlays[0].height), (96, 96));
    assert_eq!(overlays[0].angle_millideg, 90_000);
    assert_eq!(
        overlays[0].preview.len(),
        (overlays[0].preview_width * overlays[0].preview_height) as usize
    );
    assert!(
        overlays[0].preview.iter().any(|value| *value > 100),
        "覆盖预览含主体像素"
    );
    assert!(
        overlays[0].coverage_permille > 0 && overlays[0].coverage_permille < 1000,
        "覆盖占比: {}",
        overlays[0].coverage_permille
    );

    let out_dir = root.join("out");
    fs::create_dir_all(&out_dir).unwrap();
    let first = freeze_and_run(&service, &asset_id, &out_dir, "前景成片");
    let img = image::open(&first).unwrap().to_rgba8();
    assert_eq!(img.dimensions(), (240, 200));
    // 旋转 90° 后主体从来源框内移到右侧，伸出原框（x>148）且盖住相邻框（位于 x≥150 的绿框）。
    let body = px(&img, 158, 84);
    assert!(
        body[0] > 170 && body[1] < 90 && body[2] < 90 && body[3] == 255,
        "旋转后的前景应超出原框并盖住相邻框: {body:?}"
    );
    let extend = px(&img, 160, 70);
    assert!(
        extend[0] > 150 && extend[1] < 110 && extend[3] > 150,
        "主体伸出原来源框且在相邻框之外: {extend:?}"
    );
    // 透明边：圆形覆盖羽化边呈半透明（圆心 (148,72)、半径约 27px），圆外远离前景处透明。
    let edge = px(&img, 173, 72);
    assert!(
        edge[3] > 0 && edge[3] < 200,
        "覆盖羽化边应半透明（位于圆边）: {edge:?}"
    );
    let outside = px(&img, 180, 60);
    assert_eq!(outside[3], 0, "前景与阴影之外保持透明: {outside:?}");
    // 文字在最上层盖住前景：文字矩形内为白色，右侧前景仍为红色。
    let text_pixel = px(&img, 145, 84);
    assert!(
        text_pixel[0] > 220 && text_pixel[1] > 220 && text_pixel[2] > 220,
        "文字按层序盖住前景: {text_pixel:?}"
    );
    // 来源框仍正常显示自己的照片（未被前景覆盖的区域）。
    let frame_pixel = px(&img, 108, 70);
    assert_eq!(frame_pixel[3], 255, "来源框照片正常渲染: {frame_pixel:?}");
    // 画布检查预览与整幅回读同场景：检查画面也能看到伸出的前景与文字。
    let preview = service.layout_inspect_frame(&asset_id, None, 240).unwrap();
    let preview_img = image::load_from_memory(&preview).unwrap().to_rgba8();
    let preview_body = px(&preview_img, 158, 84);
    assert!(
        preview_body[0] > 170 && preview_body[1] < 90 && preview_body[3] == 255,
        "画布检查预览与整幅同场景: {preview_body:?}"
    );

    // 加轮廓投影（偏移向左下、柔化、黑 60%）：框外软投影落在透明画布上。
    let rev9 = service
        .layout_edit_foreground_node(
            &asset_id,
            rev8,
            fg_id,
            &ForegroundEdit {
                shadow: Some(lumicraft_core::LayoutShadow {
                    offset_x_permille: -600,
                    offset_y_permille: 300,
                    blur_permille: 100,
                    color: LinearRgb {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                    },
                    density_percent: 60,
                }),
                ..ForegroundEdit::default()
            },
            "前景成片",
        )
        .unwrap();
    assert!(rev9 > rev8);
    let second = freeze_and_run(&service, &asset_id, &out_dir, "前景成片带投影");
    let img2 = image::open(&second).unwrap().to_rgba8();
    // 框外软投影：主体圆心 (148,72)，左移 58、下移 29 → 阴影中心约 (90,101)（来源框外）。
    let shadow = px(&img2, 90, 101);
    assert!(
        shadow[3] > 20 && shadow[0] < 90 && shadow[1] < 90 && shadow[2] < 90,
        "框外软投影应落在透明画布上: {shadow:?}"
    );
    // 软投影向外衰减并归零。
    let shadow_near = px(&img2, 90, 140);
    let shadow_far = px(&img2, 90, 175);
    assert!(
        shadow_near[3] > 0 && shadow_near[3] <= shadow[3],
        "软投影向外衰减: near={shadow_near:?} core={shadow:?}"
    );
    assert_eq!(shadow_far[3], 0, "投影远端归零: {shadow_far:?}");
    // 主体仍在投影之上且不被压暗。
    let body2 = px(&img2, 158, 84);
    assert!(
        body2[0] > 170 && body2[1] < 90 && body2[3] == 255,
        "主体保持不透明且压住投影: {body2:?}"
    );

    // 重开并换掉来源框照片：前景仍按采用时的照片修法与覆盖出片。
    let rev10 = service
        .layout_replace_binding(
            &asset_id,
            rev9,
            frame_a,
            Some(binding_c.clone()),
            "前景成片",
        )
        .unwrap();
    assert!(rev10 > rev9);
    service.close_archive().unwrap();
    drop(service);
    let reopened = attach(&root);
    reopened.set_coretext_binary(Some(fake_glyphs(&root)));
    let diagnostics = reopened.layout_foreground_diagnostics(&asset_id).unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert!(
        diagnostics[0].resolvable,
        "重开并换来源框照片后已采用前景仍可核验: {:?}",
        diagnostics[0]
    );
    let swapped = freeze_and_run(&reopened, &asset_id, &out_dir, "前景换框");
    let img3 = image::open(&swapped).unwrap().to_rgba8();
    // 来源框换成黄色照片。
    let frame_now = px(&img3, 108, 70);
    assert!(
        frame_now[0] > 200 && frame_now[1] > 180 && frame_now[2] < 100,
        "来源框已换为黄色照片: {frame_now:?}"
    );
    // 前景仍是照片 A 的红色主体且覆盖不变（不随来源框照片改变）。
    let fg_now = px(&img3, 158, 84);
    assert!(
        fg_now[0] > 170 && fg_now[1] < 90 && fg_now[2] < 90,
        "换片后前景继续使用采用时的照片与覆盖: {fg_now:?}"
    );
    // 覆盖位置不变（旋转后的主体与投影仍按原确认修法）。
    let shadow_now = px(&img3, 90, 101);
    assert!(shadow_now[3] > 20, "投影保持: {shadow_now:?}");

    // 清空前景投影并隐藏该层后仍可导出（按当前画面）。
    let rev = reopened.layout_open(&asset_id).unwrap().revision;
    let rev = reopened
        .layout_edit_foreground_node(
            &asset_id,
            rev,
            fg_id,
            &ForegroundEdit {
                clear_shadow: true,
                ..ForegroundEdit::default()
            },
            "前景成片",
        )
        .unwrap();
    reopened
        .layout_edit_foreground_node(
            &asset_id,
            rev,
            fg_id,
            &ForegroundEdit {
                visible: Some(false),
                ..ForegroundEdit::default()
            },
            "前景成片",
        )
        .unwrap();
    let hidden = freeze_and_run(&reopened, &asset_id, &out_dir, "前景隐藏");
    let img4 = image::open(&hidden).unwrap().to_rgba8();
    let hidden_body = px(&img4, 160, 70);
    assert_eq!(hidden_body[3], 0, "隐藏前景不参与输出: {hidden_body:?}");
    let hidden_shadow = px(&img4, 90, 101);
    assert_eq!(hidden_shadow[3], 0, "隐藏前景不留下投影: {hidden_shadow:?}");
    assert!(
        reopened
            .layout_foreground_overlays(&asset_id)
            .unwrap()
            .is_empty(),
        "隐藏前景不参与主体覆盖叠加"
    );
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}

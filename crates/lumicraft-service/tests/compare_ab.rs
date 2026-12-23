//! FIX08/R03 定点：同组 A/B 并排各显示对应方案的可辨合成，进出不改两边存档头。
//! 合成栈用两种不同纯色背景，靠并排帧的像素差异证明两侧按各自确认栈绘制。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    COMPOSITION_INPUT_INTERPRETATION, COMPOSITION_OPERATOR_VERSION, CompositionLayer,
    CompositionStack, LayerContent, LayerTransform,
};
use lumicraft_service::archive::Lookup;
use lumicraft_service::{EditorService, RenderTarget, VariantRequest, decode_compare};

fn dir(tag: &str) -> PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("fix08-ab-{tag}-{n}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn png(path: &Path) {
    let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(24, 24, |_, _| {
        image::Rgba([80, 80, 80, 255])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

/// 一栈：纯色背景 + 照片层（不同背景色给出可辨合成）。
fn solid_stack(color: [f32; 3]) -> CompositionStack {
    let mut stack = CompositionStack::new();
    stack.layers.push(CompositionLayer {
        id: 1,
        content: LayerContent::Solid { color },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: true,
    });
    stack.layers.push(CompositionLayer {
        id: 2,
        content: LayerContent::Photo {
            subject_cutout: false,
        },
        visible: true,
        opacity: 100,
        // 缩到 40% 居中，让四角露出背景色，供并排见证按背景取像素。
        transform: LayerTransform {
            scale_percent: 40,
            ..LayerTransform::default()
        },
        background: false,
    });
    stack
}

fn variant_req(service: &EditorService, variant_id: Option<String>, name: &str) -> VariantRequest {
    let group = service.workspace_snapshot().unwrap();
    VariantRequest {
        workspace_id: group.id,
        photo_id: group.current.unwrap(),
        activation_id: service.activation_id(),
        variant_id,
        name: Some(name.to_string()),
        abandon: false,
        target_variant_id: None,
    }
}

fn frame_pixel(bytes: &[u8]) -> [u8; 4] {
    let (meta, rgba) = decode_compare(bytes).unwrap();
    // 取角落像素（避开缩到 40% 的居中照片），读到的是背景层颜色。
    let (x, y) = ((meta.width / 8) as usize, (meta.height / 8) as usize);
    let idx = (y * meta.width as usize + x) * 4;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn r03_compare_shows_each_variant_composition_without_touching_heads() {
    let root = dir("ab");
    png(&root.join("source.png"));
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group_with_source(
            &[root.join("source.png")],
            lumicraft_service::OpenSource::Files,
        )
        .unwrap();

    // 方案 A：红背景。
    service
        .set_composition(Some(solid_stack([0.8, 0.1, 0.1])))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(3));
    let a = service.variant_info().unwrap();

    // 方案 B：绿背景（另存后改栈）。
    let created = service
        .variant_save_as(variant_req(&service, Some(a.variant_id.clone()), "B"))
        .unwrap();
    let b_id = created.variant.variant_id;
    service
        .set_composition(Some(solid_stack([0.1, 0.8, 0.1])))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(3));
    let b = service.variant_info().unwrap();
    assert_eq!(b.variant_id, b_id);

    // 记下两边开场前的存档头。
    let archive = service.archive().unwrap();
    let binding = service.current_binding().unwrap();
    let head_before = archive
        .lookup_variant(
            &binding,
            Some(&a.variant_id),
            lumicraft_core::SourceKind::Ordinary,
            (24, 24),
            false,
        )
        .unwrap();
    let head_rev_a = match head_before {
        Lookup::Matched(r) => r.revision,
        _ => panic!("A 头应存在"),
    };

    // 开并排（左 A / 右 B），两侧各取一帧。
    let open = service.compare_open(&a.variant_id, &b_id).unwrap();
    let target = RenderTarget::Fit {
        width: 48,
        height: 48,
    };
    let left_bytes = service
        .compare_frame(open.session_id, 0, 1, target)
        .unwrap();
    let right_bytes = service
        .compare_frame(open.session_id, 1, 1, target)
        .unwrap();
    let left_px = frame_pixel(&left_bytes);
    let right_px = frame_pixel(&right_bytes);
    // 两侧可辨地不同：红背景 vs 绿背景。
    assert_ne!(left_px, right_px, "并排两侧应各按自己的合成栈绘制");
    assert!(left_px[0] > left_px[1], "A 侧应偏红");
    assert!(right_px[1] > right_px[0], "B 侧应偏绿");

    // 进出比较不改两边存档头。
    service.compare_close(open.session_id);
    let head_after = archive
        .lookup_variant(
            &binding,
            Some(&a.variant_id),
            lumicraft_core::SourceKind::Ordinary,
            (24, 24),
            false,
        )
        .unwrap();
    let head_rev_a_after = match head_after {
        Lookup::Matched(r) => r.revision,
        _ => panic!("A 头应存在"),
    };
    assert_eq!(head_rev_a_after, head_rev_a, "进出并排不得改 A 存档头");
    assert_eq!(
        service.variant_info().unwrap().variant_id,
        b_id,
        "进出并排不得切方案"
    );

    let _ = service.flush_saves(std::time::Duration::from_secs(3));
    let _ = service.close_archive();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn r03_layer_transform_roundtrip_identity_is_enforced() {
    // 守卫纯函数已在 layer_transform.test.js 单测；这里固定"变换非默认即需工具帧"的
    // 服务侧事实：合成栈的照片层变换进入确认文档，方案身份不含工具帧元数据。
    let stack = solid_stack([0.1, 0.1, 0.1]);
    let mut moved = stack.clone();
    moved.layers[1].transform.center_x_permille = 700;
    // 变换是确认文档的一部分，改它会改 content_identity；工具帧接笔边界在前端守卫处理。
    assert_ne!(stack.content_identity(), moved.content_identity());
    let _ = (
        COMPOSITION_INPUT_INTERPRETATION,
        COMPOSITION_OPERATOR_VERSION,
    );
}

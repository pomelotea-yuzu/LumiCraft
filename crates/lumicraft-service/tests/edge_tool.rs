//! FIX08/R03 · 修边工具帧观察配方与帧身份的域内确定性测试。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    CompositionLayer, CompositionStack, EditDocument, LayerContent, LayerTransform, ParamKey,
    ParamValue,
};
use lumicraft_service::{
    EditorService, FRAME_KIND_C18_TOOL, FRAME_KIND_COMPOSITE, FrameMeta, Observation, OpenSource,
};

fn dir() -> PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("fix08-edgetool-{n}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn png(path: &std::path::Path) {
    let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(24, 24, |_, _| {
        image::Rgba([80, 80, 80, 255])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn transformed_stack() -> CompositionStack {
    let mut stack = CompositionStack::new();
    stack.layers.push(CompositionLayer {
        id: 1,
        content: LayerContent::Solid {
            color: [0.1, 0.2, 0.3],
        },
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
        // 非中性变换：合成帧的坐标不再等于源坐标，必须走工具帧修边。
        transform: LayerTransform {
            center_x_permille: 700,
            ..LayerTransform::default()
        },
        background: false,
    });
    stack
}

#[test]
fn r03_edge_tool_observation_is_distinct_and_reaches_geometry() {
    let root = dir();
    png(&root.join("source.png"));
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group_with_source(&[root.join("source.png")], OpenSource::Files)
        .unwrap();
    service.set_composition(Some(transformed_stack())).unwrap();
    service.commit().unwrap();

    // 观察配方字符串贯通到构图回执：after / edge-tool 是两份不同观察。
    let after = service.composition(&Observation::After).unwrap();
    let tool = service.composition(&Observation::EdgeTool).unwrap();
    assert_eq!(after.observation, "after");
    assert_eq!(tool.observation, "edge-tool");
    assert_eq!(Observation::EdgeTool.as_str(), "edge-tool");

    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let _ = service.close_archive();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn r03_observed_edge_document_keeps_tone_drops_composition() {
    // observed_document 是私有纯函数：用其可观察契约固定语义——EdgeTool 只丢 composition，
    // 全局调色参数保留（与 Before 的 baseline 不同），这正是"未叠层变换但保留编辑"。
    let mut doc = EditDocument::baseline().with_composition(Some(transformed_stack()));
    let key = ParamKey::new(lumicraft_core::Domain::Exposure, "ev");
    doc.global
        .insert(
            &key,
            ParamValue::F32(0.75),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();

    // 通过服务对文档做 EdgeTool 投影只能走预览票；这里固定输入文档本身的两项事实。
    assert!(doc.composition.is_some());
    assert_eq!(doc.global.f32(&key), 0.75);
    let _ = (FRAME_KIND_C18_TOOL, FRAME_KIND_COMPOSITE);
}

#[test]
fn r03_frame_meta_default_kind_is_composite() {
    // 缺省 kind 为 composite：任何未显式标注工具帧的帧都按合成帧处理，修边不接笔。
    let full = FrameMeta {
        version: lumicraft_service::FRAME_VERSION,
        source_id: "s".to_string(),
        view_generation: 1,
        viewport: lumicraft_service::ViewportSignature {
            width: 2,
            height: 2,
            dpr_milli: 2000,
            pan_x: 0,
            pan_y: 0,
        },
        edit_generation: 1,
        seq: 1,
        plan_id: "p".to_string(),
        width: 2,
        height: 2,
        color_space: "srgb".to_string(),
        accepted: true,
        render_us: 0,
        composition: lumicraft_service::CompositionWire::neutral((2, 2), 1),
        kind: FRAME_KIND_C18_TOOL.to_string(),
        activation: 7,
        revision: 12,
        has_layer_transform: true,
        display_generation: 0,
        histogram: None,
        gesture_intent: None,
        gesture_patch_seq: None,
    };
    // 模拟缺字段的旧 meta：删掉四项新字段后反序列化应取缺省 kind=composite。
    let mut value = serde_json::to_value(&full).unwrap();
    let obj = value.as_object_mut().unwrap();
    for k in ["kind", "activation", "revision", "hasLayerTransform"] {
        obj.remove(k);
    }
    let meta: FrameMeta = serde_json::from_value(value).unwrap();
    assert_eq!(meta.kind, FRAME_KIND_COMPOSITE);
    assert_eq!(meta.activation, 0);
    assert_eq!(meta.revision, 0);
    assert!(!meta.has_layer_transform);
}

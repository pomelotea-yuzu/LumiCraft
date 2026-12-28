//! V3-25/2.2 · 替换背景：主体已确认蒙版装配、发丝软边、组变换与失联时保留原合成。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    AutoSelectKind, CoverageRect, LayerBlendMode, LayerComposition, LayerKind, LayerMaskRef,
    LayerNode, NodeTransform, PhotoSource, RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION,
    RangeKind, RangeObjectRef, SolidColor,
};
use lumicraft_service::EditorService;
use lumicraft_service::archive::StoredRangeObject;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-bg-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn encode_png(image: &RgbaImage) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

fn setup(tag: &str) -> (EditorService, PathBuf) {
    let root = dir(tag);
    let src = root.join("photo.png");
    let photo = RgbaImage::from_fn(240, 160, |_, _| image::Rgba([50, 100, 150, 255]));
    std::fs::write(&src, encode_png(&photo)).unwrap();
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&src)).unwrap();
    (service, root)
}

/// 主体覆盖：矩形 x80..160,y40..120 内为 1，向外 8 像素线性衰减到 0（发丝软边）。
fn subject_coverage(width: u32, height: u32) -> Vec<f32> {
    let mut samples = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let dx = (80.0 - f32::from(x as u16))
                .max(f32::from(x as u16) - 159.0)
                .max(0.0);
            let dy = (40.0 - f32::from(y as u16))
                .max(f32::from(y as u16) - 119.0)
                .max(0.0);
            let distance = (dx * dx + dy * dy).sqrt();
            samples.push((1.0 - distance / 8.0).clamp(0.0, 1.0));
        }
    }
    samples
}

fn put_subject_mask(
    service: &EditorService,
    object_id: &str,
    source_hex: &str,
    content_override: Option<&str>,
) -> (String, String) {
    let reference = RangeObjectRef {
        object_id: object_id.to_string(),
        kind: RangeKind::Auto(AutoSelectKind::Subject),
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: source_hex.to_string(),
        source_size: (240, 160),
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: 240,
            y1: 160,
        },
        width: 240,
        height: 160,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: 1,
    };
    let coverage = lumicraft_core::build_range_coverage(
        &reference,
        240,
        160,
        subject_coverage(240, 160).into(),
    )
    .unwrap();
    let content_id =
        content_override.map_or_else(|| coverage.content_id().to_string(), str::to_string);
    let mut stored_ref = reference;
    stored_ref.content_id.clone_from(&content_id);
    let stored = StoredRangeObject::new(stored_ref, &coverage);
    service
        .archive()
        .unwrap()
        .put_range_object(&stored)
        .unwrap();
    (object_id.to_string(), content_id)
}

fn photo_node(id: u64) -> LayerNode {
    LayerNode {
        id,
        name: format!("主体-{id}"),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    }
}

fn solid_node(id: u64, color: [f32; 3]) -> LayerNode {
    LayerNode {
        id,
        name: format!("背景-{id}"),
        kind: LayerKind::Solid(SolidColor {
            color,
            interpretation: 1,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    }
}

fn mask_ref(object_id: &str, content_id: &str, enabled: bool) -> LayerMaskRef {
    LayerMaskRef {
        object_id: object_id.to_string(),
        content_id: content_id.to_string(),
        enabled,
        inset: 0,
        smooth: 0,
        feather: 0,
        defringe: false,
        detached_transform: None,
        relative_transform: None,
    }
}

fn tree_with_background(mask: Option<LayerMaskRef>) -> LayerComposition {
    let mut tree = LayerComposition::new();
    let mut subject = photo_node(2);
    subject.mask = mask;
    let mut background = solid_node(3, [0.0, 0.25, 1.0]);
    background.background_for = Some(2);
    // 背景写在主体之后（上方）：生效时应落到主体正下方。
    tree.root.children = vec![subject, background];
    tree
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        rgba[index],
        rgba[index + 1],
        rgba[index + 2],
        rgba[index + 3],
    ]
}

#[test]
fn background_uses_confirmed_soft_mask_and_preserves_subject_color() {
    let (service, _root) = setup("soft");
    let baseline = service.export_preview(true).unwrap();
    let source_hex = service.current_binding().unwrap().sha256;
    let (object_id, content_id) = put_subject_mask(&service, "mask-subject", &source_hex, None);
    service
        .set_layer_composition(Some(tree_with_background(Some(mask_ref(
            &object_id,
            &content_id,
            true,
        )))))
        .unwrap();
    service.commit().unwrap();
    let preview = service.export_preview(true).unwrap();
    assert_eq!((preview.width, preview.height), (240, 160));

    let base_center = pixel(&baseline.rgba, 240, 120, 80);
    let center = pixel(&preview.rgba, 240, 120, 80);
    assert_eq!(center, base_center, "全覆盖主体保留原色");
    let outside = pixel(&preview.rgba, 240, 20, 20);
    assert_ne!(outside, pixel(&baseline.rgba, 240, 20, 20));
    assert!(
        outside[2] > 200 && outside[0] < 30,
        "主体外应露出蓝色背景：{outside:?}"
    );
    let soft = pixel(&preview.rgba, 240, 76, 80);
    let soft_base = pixel(&baseline.rgba, 240, 76, 80);
    assert_ne!(soft, soft_base, "软边应是部分融合");
    assert_ne!(soft, outside, "软边不应等同于纯背景");
    // 主体内部不受平滑/羽化参数以外的边缘影响，且左上角透明区域仍显示背景。
    assert!(preview.opaque);
}

#[test]
fn background_subject_follows_group_transform() {
    let (service, _root) = setup("transform");
    let source_hex = service.current_binding().unwrap().sha256;
    let (object_id, content_id) = put_subject_mask(&service, "mask-group", &source_hex, None);
    let mut subject = photo_node(2);
    subject.mask = Some(mask_ref(&object_id, &content_id, true));
    let mut background = solid_node(3, [0.0, 0.25, 1.0]);
    background.background_for = Some(2);
    let group = LayerNode {
        id: 4,
        name: "组".to_string(),
        kind: LayerKind::Group,
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform {
            center_x_permille: 300,
            center_y_permille: 500,
            scale_percent: 100,
            angle_millideg: 0,
            flip_h: false,
            flip_v: false,
            mask_linked: true,
        },
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: vec![subject, background],
    };
    let mut tree = LayerComposition::new();
    tree.root.children = vec![group];
    service.set_layer_composition(Some(tree)).unwrap();
    service.commit().unwrap();
    let preview = service.export_preview(true).unwrap();
    // 组整体左移 20%（48 像素）：原主体中心 (120,80) 落到背景上，新中心 (72,80) 仍是主体原色。
    let old_center = pixel(&preview.rgba, 240, 120, 80);
    assert!(
        old_center[2] > 200 && old_center[0] < 30,
        "原主体中心应变为背景：{old_center:?}"
    );
    let new_center = pixel(&preview.rgba, 240, 72, 80);
    assert!(
        new_center[0] > 30 && new_center[1] > 80 && new_center[2] > 120,
        "左移后的主体应保留原色：{new_center:?}"
    );
    // 组左移后右侧超出的窄条超出组画布，不继承旧主体覆盖。
    let right_edge = pixel(&preview.rgba, 240, 230, 80);
    assert_ne!(right_edge, pixel(&preview.rgba, 240, 72, 80));
}

#[test]
fn empty_missing_mismatched_or_disabled_masks_keep_original_composition() {
    let (service, _root) = setup("fallback");
    let baseline = service.export_preview(true).unwrap();
    let source_hex = service.current_binding().unwrap().sha256;
    let (object_id, content_id) = put_subject_mask(&service, "mask-good", &source_hex, None);
    let (wrong_source_id, wrong_source_content) =
        put_subject_mask(&service, "mask-other-source", "f".repeat(64).as_str(), None);

    let fallback_cases: Vec<(&str, Option<LayerMaskRef>)> = vec![
        ("disabled", Some(mask_ref(&object_id, &content_id, false))),
        (
            "empty-mask",
            Some(mask_ref("builtin:black", "builtin:black", true)),
        ),
        ("no-mask", None),
    ];
    for (name, mask) in fallback_cases {
        service
            .set_layer_composition(Some(tree_with_background(mask)))
            .unwrap();
        service.commit().unwrap();
        let preview = service.export_preview(true).unwrap();
        assert_eq!(
            preview.rgba, baseline.rgba,
            "case={name} 应保留原合成而不是把主体切空"
        );
    }
    // 启用且参与输出的蒙版不能核验时，保留确认状态并阻止输出冒充成功成片。
    let blocked_cases: Vec<(&str, LayerMaskRef, &str)> = vec![
        (
            "missing",
            mask_ref("gen-missing", "content-x", true),
            "service.fault.layer_tree.mask_missing",
        ),
        (
            "content-mismatch",
            mask_ref(&object_id, "bad-content", true),
            "service.fault.layer_tree.mask_mismatch",
        ),
        (
            "source-mismatch",
            mask_ref(&wrong_source_id, &wrong_source_content, true),
            "service.fault.layer_tree.mask_mismatch",
        ),
    ];
    for (name, mask, code) in blocked_cases {
        service
            .set_layer_composition(Some(tree_with_background(Some(mask))))
            .unwrap();
        let revision = service.commit().unwrap().revision;
        let error = service.export_preview(true).unwrap_err();
        assert_eq!(error.stable_code(), code, "case={name}");
        assert_eq!(service.revision(), Some(revision), "失败保留已确认修订");
        let diagnostics = service.layer_source_diagnostics().unwrap();
        let node = diagnostics
            .iter()
            .find(|item| item.node_id == 2)
            .expect("主体节点诊断");
        assert!(
            node.status == "mask_missing" || node.status == "mask_mismatch",
            "case={name} 节点诊断应指向缺件或失配: {node:?}"
        );
    }
}

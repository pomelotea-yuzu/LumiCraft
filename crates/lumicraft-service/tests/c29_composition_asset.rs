//! C29/R10 定向：私有图层正式 provider 的按定位读取、错件拒绝与同内容接回。
//! 用一枚生成 PNG：先在 provider 下算规范 `content_id`，再验错件不改档、同内容可接回。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::digest_bytes;
use lumicraft_service::budget::{BudgetConfig, ResourceBudget};
use lumicraft_service::compositing::{CompositionAssetProvider, RawLayerAsset};
use lumicraft_service::composition_asset::LocalFileCompositionProvider;
use lumicraft_service::error::ServiceError;

/// 与 C19 规范一致的规范 RGBA 字节布局（测试侧独立实现，不依赖内部可见性）。
fn canonical_rgba_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(30 + samples.len() * 4);
    out.extend_from_slice(b"lumicraft.composition.rgba.v1");
    out.extend_from_slice(&u32::try_from(samples.len()).unwrap().to_le_bytes());
    for value in samples {
        out.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    out
}

fn dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("c29-layer-{tag}-{n}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn png_pixel(path: &std::path::Path, rgba: [u8; 4]) {
    let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(4, 4, |_, _| image::Rgba(rgba)));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn provider(root: &std::path::Path) -> LocalFileCompositionProvider {
    LocalFileCompositionProvider::new(root, Arc::new(ResourceBudget::new(BudgetConfig::default())))
}

/// 用 provider 的解码口径算一枚 4×4 纯色 PNG 的规范 `content_id`。
fn content_id_of(root: &std::path::Path, name: &str) -> String {
    let raw = provider(root)
        .load(1, "", "private", name)
        .ok()
        .map(|a: RawLayerAsset| digest_bytes(&canonical_rgba_bytes(&a.rgba)))
        .unwrap_or_default();
    assert_ne!(raw, "");
    raw
}

#[test]
fn local_provider_loads_from_locator_and_recomputes_identity() {
    let root = dir("load");
    png_pixel(&root.join("layer.png"), [200, 100, 50, 255]);
    let id = content_id_of(&root, "layer.png");
    let loaded = provider(&root)
        .load(1, &id, "private", "layer.png")
        .unwrap();
    assert_eq!(loaded.width, 4);
    assert_eq!(loaded.height, 4);
    assert_eq!(digest_bytes(&canonical_rgba_bytes(&loaded.rgba)), id);
    assert_eq!(loaded.byte_sha256.len(), 64);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn wrong_content_is_rejected_and_locator_escape_is_blocked() {
    let root = dir("wrong");
    png_pixel(&root.join("a.png"), [10, 20, 30, 255]);
    png_pixel(&root.join("b.png"), [200, 20, 30, 255]);
    let id_a = content_id_of(&root, "a.png");

    // 同名异内容：按 b.png 定位却声称是 a.png 的身份 → 当场拒绝。
    let err = provider(&root)
        .load(1, &id_a, "private", "b.png")
        .unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.external.composition.content_mismatch"
    );

    // 逃出应用数据根被拒。
    let err = provider(&root)
        .load(1, &id_a, "private", "../outside.png")
        .unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.external.composition.locator_escape"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rebind_relink_rejects_wrong_candidate_without_changing_draft() {
    use lumicraft_core::{
        COMPOSITION_OPERATOR_VERSION, CompositionAssetRef, CompositionLayer, LayerContent,
        LayerTransform,
    };
    use lumicraft_service::EditorService;

    let root = dir("relink");
    let image = root.join("sample.png");
    png_pixel(&image, [30, 30, 30, 255]);
    let asset_path = root.join("asset.png");
    png_pixel(&asset_path, [120, 90, 60, 255]);
    let wrong_path = root.join("wrong.png");
    png_pixel(&wrong_path, [1, 2, 3, 255]);

    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group_with_source(&[image], lumicraft_service::OpenSource::Files)
        .unwrap();

    let id = content_id_of(&root, "asset.png");
    let asset = CompositionAssetRef {
        content_id: id.clone(),
        width: 4,
        height: 4,
        interpretation: 1,
        operator_version: COMPOSITION_OPERATOR_VERSION,
        byte_sha256: String::new(),
        locator: "asset.png".to_string(),
        builtin: String::new(),
    };
    let mut stack = lumicraft_core::CompositionStack::new();
    stack.layers.push(CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: false,
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: false,
    });
    stack.layers.push(CompositionLayer {
        id: 2,
        content: LayerContent::Image { asset },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: false,
    });
    service.set_composition(Some(stack)).unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(3));

    let locator_of = |doc: &lumicraft_core::EditDocument| -> String {
        match &doc.composition.as_ref().unwrap().layers[1].content {
            LayerContent::Image { asset } => asset.locator.clone(),
            _ => String::new(),
        }
    };

    // 错件：relink 到 wrong.png 必须在改档前被拒，档内定位不动。
    let before = locator_of(&service.document().unwrap());
    let err = service
        .relink_composition_asset(2, "wrong.png")
        .unwrap_err();
    assert!(matches!(err, ServiceError::External(_)));
    // 错件不改档内定位/追溯。
    assert_eq!(locator_of(&service.document().unwrap()), before);

    // 同内容重绑到新位置（同字节）成功，定位更新。
    let bytes = std::fs::read(&asset_path).unwrap();
    std::fs::write(root.join("new.png"), bytes).unwrap();
    service.relink_composition_asset(2, "new.png").unwrap();
    service.commit().unwrap();
    assert_eq!(locator_of(&service.document().unwrap()), "new.png");

    let _ = &wrong_path;
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

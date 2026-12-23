//! V3-25/2.1 · 服务侧：档库不可变补片对象装配进共享配方，预览按覆盖融合并保留选区外原像素。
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
    GENERATIVE_OBJECT_INTERPRETATION, GENERATIVE_SEGMENT_VERSION, GenerativeOrigin,
    GenerativePatch, GenerativePatchKind, GenerativeRect, GenerativeSegment, PlacementBasis,
    placement_layer_key, placement_mapping_key,
};
use lumicraft_service::{EditorService, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-patch-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn write_png(image: &RgbaImage, path: &std::path::Path) {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    std::fs::write(path, cursor.into_inner()).unwrap();
}

fn setup(tag: &str) -> (EditorService, PathBuf) {
    let root = dir(tag);
    let src = root.join("photo.png");
    let image = RgbaImage::from_fn(240, 160, |_, _| image::Rgba([80, 120, 160, 255]));
    write_png(&image, &src);
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&src)).unwrap();
    (service, root)
}

fn patch_object(
    archive: &lumicraft_service::archive::Archive,
) -> (String, String, u32, u32, u32, u32) {
    let width = 80_u32;
    let height = 60_u32;
    let mut samples = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let coverage = if x >= 10 && x < width - 10 && y >= 10 && y < height - 10 {
                1.0
            } else if x == 9 || x == width - 10 {
                0.25
            } else {
                0.0
            };
            samples.extend_from_slice(&[1.0, 0.0, 0.0, coverage]);
        }
    }
    let meta = archive
        .put_generative_object(
            "patch",
            width,
            height,
            &samples,
            "openai",
            "gpt-image-2.5-sunburst",
            "req-1",
            "test",
        )
        .unwrap();
    (meta.object_id, meta.content_id, width, height, 80, 50)
}

fn valid_basis(service: &EditorService) -> PlacementBasis {
    let document = service.document().unwrap();
    PlacementBasis {
        source_hex: service.current_binding().unwrap().sha256,
        o_width: 240,
        o_height: 160,
        mapping_key: placement_mapping_key(
            document.framing,
            document.crop,
            document.frame_extras.as_ref(),
        ),
        layer_key: placement_layer_key(document.layer_composition.as_ref()),
    }
}

fn patch_segment(
    service: &EditorService,
    object_id: &str,
    content_id: &str,
    enabled: bool,
) -> GenerativeSegment {
    GenerativeSegment {
        version: GENERATIVE_SEGMENT_VERSION,
        patches: vec![GenerativePatch {
            id: "g1".to_string(),
            kind: GenerativePatchKind::Replace,
            enabled,
            object_id: object_id.to_string(),
            content_id: content_id.to_string(),
            interpretation: GENERATIVE_OBJECT_INTERPRETATION,
            rect: GenerativeRect {
                x: 80,
                y: 50,
                width: 80,
                height: 60,
            },
            blend_radius: 8,
            edge_feather: 0,
            basis: valid_basis(service),
            origin: GenerativeOrigin {
                provider: "openai".to_string(),
                model: "gpt-image-2.5-sunburst".to_string(),
                request_id: "req-1".to_string(),
            },
        }],
        expansion: None,
    }
}

#[test]
fn stored_patch_object_blends_in_preview_and_preserves_outside_pixels() {
    let (service, _root) = setup("preview");
    let baseline = service.export_preview(true).unwrap();
    assert_eq!((baseline.width, baseline.height), (240, 160));
    let archive = service.archive().unwrap();
    let (object_id, content_id, ..) = patch_object(&archive);
    let stored = archive.load_generative_object(&object_id).unwrap().unwrap();
    assert_eq!(stored.meta.content_id, content_id);
    assert_eq!((stored.meta.width, stored.meta.height), (80, 60));
    // 全零覆盖块按需省略：读取仍是完整尺寸的零覆盖数据。
    assert_eq!(stored.samples.len(), 80 * 60 * 4);

    service
        .set_generative_segment(Some(patch_segment(&service, &object_id, &content_id, true)))
        .unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(std::time::Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    let patched = service.export_preview(true).unwrap();
    assert_eq!((patched.width, patched.height), (240, 160));

    // 覆盖 1 处变纯红；外部原像素逐字节不变。
    let covered = ((80 * 240) + 120) * 4;
    assert!(
        patched.rgba[covered] > 220,
        "应融合为红色：{:?}",
        &patched.rgba[covered..covered + 4]
    );
    assert!(patched.rgba[covered + 1] < 30);
    assert_eq!(&patched.rgba[..4], &baseline.rgba[..4]);
    let outside = ((10 * 240) + 10) * 4;
    assert_eq!(
        &patched.rgba[outside..outside + 4],
        &baseline.rgba[outside..outside + 4]
    );
    // 软边（coverage=0.25）应介于原色与纯红之间。
    let soft = ((85 * 240) + 89) * 4;
    assert_ne!(
        &patched.rgba[soft..soft + 3],
        &baseline.rgba[soft..soft + 3]
    );
    assert_ne!(&patched.rgba[soft..soft + 3], &[255, 0, 0]);
    assert!(patched.rgba[soft] > baseline.rgba[soft]);
    // 缩小目标同样来自配置了补片的共享配方。
    let fit = service.export_preview(false).unwrap();
    assert_eq!((fit.width, fit.height), (240, 160));

    // 停用后恢复原画面（停用项保留数据与引用，不阻塞预览）。
    service
        .set_generative_segment(Some(patch_segment(
            &service,
            &object_id,
            &content_id,
            false,
        )))
        .unwrap();
    service.commit().unwrap();
    let disabled = service.export_preview(true).unwrap();
    assert_eq!(disabled.rgba, baseline.rgba);

    // 撤销回到启用补片的版本。
    service.undo().unwrap();
    let undone = service.export_preview(true).unwrap();
    assert_eq!(undone.rgba, patched.rgba);
}

#[test]
fn missing_or_mismatched_object_fails_closed_without_silent_skip() {
    let (service, _root) = setup("missing");
    let missing = patch_segment(&service, "gen-nonexistent", "content-x", true);
    service.set_generative_segment(Some(missing)).unwrap();
    service.commit().unwrap();
    let error = service.export_preview(true).unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.object_missing");

    let archive = service.archive().unwrap();
    let (object_id, content_id, ..) = patch_object(&archive);
    // 内容摘要不符同样拒绝。
    service
        .set_generative_segment(Some(patch_segment(&service, &object_id, "deadbeef", true)))
        .unwrap();
    service.commit().unwrap();
    let error = service.export_preview(true).unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.object_mismatch");
    // 停用引用失联对象不阻塞预览。
    service
        .set_generative_segment(Some(patch_segment(&service, "gen-gone", "x", false)))
        .unwrap();
    service.commit().unwrap();
    assert!(service.export_preview(true).is_ok());
    let _ = content_id;
}

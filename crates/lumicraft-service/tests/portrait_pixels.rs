//! V3-15/2.1–2.3 · 逐人肤质/肤色/光影的像素求值、保护与预览语义。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{BrushStroke, GradientEnd, PortraitEntry, TextureParams, ToneParams};
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v315-pixels-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(32, 32, |x, y| {
        image::Rgba([180 + x as u8 / 2, 60 + y as u8 / 2, 40, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn fixture_service(root: &Path) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    (service, source)
}

fn full_stroke() -> BrushStroke {
    BrushStroke {
        erase: false,
        radius: 512.0,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x: 16.0, y: 16.0 }]],
    }
}

fn pixel_diff(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

#[test]
fn portrait_tone_changes_export_preview_and_protection_bypasses_it() {
    let root = dir("tone");
    let (service, _) = fixture_service(&root);

    // 基线：无逐人精修。
    let base = service.export_preview(false).unwrap();
    let base_rgba = base.rgba.clone();

    // 建一条满覆盖皮肤范围 + 强减红，绑定为新条目。
    let skin = service
        .paint_portrait_cover(&[full_stroke()], false)
        .unwrap();
    let mut entry = PortraitEntry::new("e-tone".to_string(), "p-1".to_string());
    entry.tone = ToneParams {
        reduce_red: 1.0,
        ..ToneParams::identity()
    };
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![entry],
    };
    service.apply_portrait(Some(segment)).unwrap();
    service
        .bind_portrait_range("e-tone", "p-1", &skin.object_id, false)
        .unwrap();

    let changed = service.export_preview(false).unwrap();
    let diff = pixel_diff(&base_rgba, &changed.rgba);
    assert!(diff > 0, "减红必须改变导出预览像素（实际差异 {diff}）");

    // 绑定全保护范围后，效果应被旁路，回到基线。
    let protection = service
        .paint_portrait_cover(&[full_stroke()], true)
        .unwrap();
    service
        .bind_portrait_range("e-tone", "p-1", &protection.object_id, true)
        .unwrap();
    let protected = service.export_preview(false).unwrap();
    assert_eq!(
        protected.rgba, base_rgba,
        "全保护位置必须与无精修的基线逐字节一致"
    );
}

#[test]
fn portrait_smooth_changes_pixels_in_full_coverage() {
    let root = dir("smooth");
    let (service, _) = fixture_service(&root);
    let base = service.export_preview(false).unwrap();
    let base_rgba = base.rgba.clone();

    let skin = service
        .paint_portrait_cover(&[full_stroke()], false)
        .unwrap();
    let mut entry = PortraitEntry::new("e-smooth".to_string(), "p-1".to_string());
    entry.texture = TextureParams { smooth: 1.0 };
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![entry],
    };
    service.apply_portrait(Some(segment)).unwrap();
    service
        .bind_portrait_range("e-smooth", "p-1", &skin.object_id, false)
        .unwrap();

    let changed = service.export_preview(false).unwrap();
    assert!(
        pixel_diff(&base_rgba, &changed.rgba) > 0,
        "保纹理平滑必须改变导出预览像素"
    );
}

#[test]
fn missing_range_object_blocks_preview_fail_closed() {
    let root = dir("missing");
    let (service, _) = fixture_service(&root);
    let entry = PortraitEntry::new("e-missing".to_string(), "p-1".to_string());
    // 造一个带生效参数但无皮肤范围的条目：无法解析成像依赖。
    let mut entry = entry;
    entry.tone = ToneParams {
        reduce_red: 1.0,
        ..ToneParams::identity()
    };
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![entry],
    };
    service.apply_portrait(Some(segment)).unwrap();
    // 预览必须因缺范围对象而受阻（fail closed），不能静默跳过精修。
    let preview = service.export_preview(false);
    assert!(preview.is_err(), "生效条目缺范围对象必须 fail closed");
}

#[test]
fn skin_protection_dampens_saturation_in_full_coverage() {
    let root = dir("protect");
    let (service, _) = fixture_service(&root);
    let base = service.export_preview(false).unwrap();
    let base_rgba = base.rgba.clone();

    // 无保护时提高饱和度的效果。
    service
        .set_param("color.saturation", lumicraft_core::ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let saturated = service.export_preview(false).unwrap();
    let sat_diff = pixel_diff(&base_rgba, &saturated.rgba);
    assert!(sat_diff > 0, "提高饱和度必须改变像素");

    // 绑定全幅保护范围并启用：受保护区域应回到接近基线的浓淡。
    let cover = service
        .paint_portrait_cover(&[full_stroke()], true)
        .unwrap();
    service
        .set_skin_protection(true, cover.object_id.clone())
        .unwrap();
    let protected = service.export_preview(false).unwrap();
    let protected_diff = pixel_diff(&base_rgba, &protected.rgba);
    assert!(
        protected_diff < sat_diff,
        "全保护应减弱饱和度变化（无保护差异 {sat_diff}，保护后 {protected_diff}）"
    );

    // 关闭保护后回到未保护的浓淡效果。
    service
        .set_skin_protection(false, cover.object_id.clone())
        .unwrap();
    let restored = service.export_preview(false).unwrap();
    assert_eq!(restored.rgba, saturated.rgba, "关闭保护后恢复原浓淡效果");
}

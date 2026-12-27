//! V4-17/9 · 五官/头发/妆容部位范围：有效裁剪、保护擦除、停用与范围重绑。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::assert_is_empty
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BrushStroke, CosmeticFeatures, CosmeticParams, EyeParams, FEATURES_SEGMENT_VERSION,
    FacialFeatures, FeatureItem, GradientEnd, HairFeatures, HairParams, LipParams,
    PortraitFeatures, TeethParams,
};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-feature-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        // 左半暖肤 + 一颗暗痣 (10,32)；右半灰肤。
        let mole = (x as i32 - 10).pow(2) + (y as i32 - 32).pow(2) <= 4;
        if mole {
            image::Rgba([80, 55, 45, 255])
        } else if x < 42 {
            image::Rgba([200, 140, 120, 255])
        } else {
            image::Rgba([150, 150, 150, 255])
        }
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn stroke(x: f32, y: f32, radius: f32, erase: bool) -> BrushStroke {
    BrushStroke {
        erase,
        radius,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn horizontal_band(y: f32, x0: f32, x1: f32, radius: f32) -> BrushStroke {
    let mut path = Vec::new();
    let mut x = x0;
    while x <= x1 {
        path.push(GradientEnd { x, y });
        x += 2.0;
    }
    BrushStroke {
        erase: false,
        radius,
        feather: 0.0,
        paths: vec![path],
    }
}

fn vertical_band(x: f32, radius: f32) -> BrushStroke {
    let mut path = Vec::new();
    let mut y = 0.0_f32;
    while y <= 64.0 {
        path.push(GradientEnd { x, y });
        y += 2.0;
    }
    BrushStroke {
        erase: false,
        radius,
        feather: 0.0,
        paths: vec![path],
    }
}

fn fixture_service(root: &Path) -> (EditorService, String) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let person = service
        .paint_portrait_cover(&[stroke(20.0, 32.0, 22.0, false)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[stroke(32.0, 32.0, 1024.0, false)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    // 人物保护条带 x≈29..35。
    let protect = service
        .paint_portrait_cover(&[vertical_band(32.0, 3.0)], true)
        .unwrap();
    service
        .bind_portrait_range(&entry_id, &person.object_id, &protect.object_id, true)
        .unwrap();
    (service, entry_id)
}

fn export(service: &EditorService) -> Vec<u8> {
    service.export_preview(false).unwrap().rgba
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * 64 + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

fn weight(service: &EditorService, entry_id: &str, label: &str, x: f32, y: f32) -> f32 {
    service
        .portrait_effective_weight(entry_id, label, x, y)
        .unwrap()
}

#[test]
fn feature_range_clips_boundary_skin_protection_and_erases_protection() {
    let root = dir("clip");
    let (service, entry_id) = fixture_service(&root);
    let baseline = export(&service);

    // 自动候选/手绘范围裁剪到本人边界∩皮肤，扣除人物保护；痣在边界内仍保留。
    let range = service
        .paint_feature_range(&entry_id, "lips", false, &[stroke(20.0, 32.0, 15.0, false)])
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "lips", &range.object_id, false)
        .unwrap();
    assert!(
        weight(&service, &entry_id, "lips", 20.0, 32.0) > 0.2,
        "边界内有效位置应有范围"
    );
    assert!(
        weight(&service, &entry_id, "lips", 10.0, 32.0) > 0.2,
        "含痣位置在边界内应保留在范围内"
    );
    assert_eq!(
        weight(&service, &entry_id, "lips", 50.0, 32.0),
        0.0,
        "本人边界外应裁掉"
    );
    assert_eq!(
        weight(&service, &entry_id, "lips", 32.0, 32.0),
        0.0,
        "人物保护范围内应扣除"
    );

    // 写入嘴唇参数后成片只在范围内变化，保护/边界外不变。
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().features = Some(PortraitFeatures {
        version: FEATURES_SEGMENT_VERSION,
        facial_enabled: true,
        hair_enabled: false,
        cosmetic_enabled: false,
        facial: FacialFeatures {
            lips: Some(FeatureItem {
                item_id: format!("{entry_id}-lips"),
                enabled: true,
                range_object_id: Some(range.object_id.clone()),
                protection_object_id: None,
                params: LipParams {
                    hue: 0.0,
                    saturation: 1.0,
                    wrinkle: 0.0,
                },
            }),
            ..FacialFeatures::default()
        },
        ..PortraitFeatures::default()
    });
    service.apply_portrait(Some(segment)).unwrap();
    let edited = export(&service);
    assert_ne!(
        pixel(&edited, 20, 32),
        pixel(&baseline, 20, 32),
        "范围内应生效"
    );
    assert_eq!(
        pixel(&edited, 32, 32),
        pixel(&baseline, 32, 32),
        "保护内不变"
    );
    assert_eq!(
        pixel(&edited, 50, 32),
        pixel(&baseline, 50, 32),
        "边界外不变"
    );

    // 部位保护覆盖已生效位置：成片恢复基线；再画范围也被部位保护裁掉。
    let protect = service
        .paint_feature_range(&entry_id, "lips", true, &[stroke(20.0, 32.0, 4.0, false)])
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "lips", &protect.object_id, true)
        .unwrap();
    assert_eq!(
        pixel(&export(&service), 20, 32),
        pixel(&baseline, 20, 32),
        "保护后回基线"
    );
    let clipped = service
        .paint_feature_range(&entry_id, "lips", false, &[stroke(20.0, 32.0, 15.0, false)])
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "lips", &clipped.object_id, false)
        .unwrap();
    assert_eq!(
        weight(&service, &entry_id, "lips", 20.0, 32.0),
        0.0,
        "重画范围不得覆盖部位保护区"
    );
    assert_eq!(pixel(&export(&service), 20, 32), pixel(&baseline, 20, 32));

    // 擦除部位保护后可重新纳入范围并恢复成片变化。
    let erased = service
        .paint_feature_range(&entry_id, "lips", true, &[stroke(20.0, 32.0, 4.0, true)])
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "lips", &erased.object_id, true)
        .unwrap();
    let restored = service
        .paint_feature_range(&entry_id, "lips", false, &[stroke(20.0, 32.0, 15.0, false)])
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "lips", &restored.object_id, false)
        .unwrap();
    assert!(
        weight(&service, &entry_id, "lips", 20.0, 32.0) > 0.2,
        "擦除保护后范围恢复"
    );
    let after_erase = export(&service);
    assert_ne!(
        pixel(&after_erase, 20, 32),
        pixel(&baseline, 20, 32),
        "擦除保护后成片重新生效"
    );

    // 停用该部位：成片回基线；重新启用恢复；参数保留。
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment
        .find_mut(&entry_id)
        .unwrap()
        .features
        .as_mut()
        .unwrap()
        .facial
        .lips
        .as_mut()
        .unwrap()
        .enabled = false;
    service.apply_portrait(Some(segment)).unwrap();
    assert_eq!(
        pixel(&export(&service), 20, 32),
        pixel(&baseline, 20, 32),
        "停用回基线"
    );
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment
        .find_mut(&entry_id)
        .unwrap()
        .features
        .as_mut()
        .unwrap()
        .facial
        .lips
        .as_mut()
        .unwrap()
        .enabled = true;
    service.apply_portrait(Some(segment)).unwrap();
    assert_ne!(
        pixel(&export(&service), 20, 32),
        pixel(&baseline, 20, 32),
        "启用恢复"
    );

    // 范围重绑：换到新的小范围后原位置回基线、新位置生效，参数保留。
    let moved = service
        .paint_feature_range(&entry_id, "lips", false, &[stroke(12.0, 32.0, 5.0, false)])
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "lips", &moved.object_id, false)
        .unwrap();
    let rebound = export(&service);
    assert_eq!(
        pixel(&rebound, 20, 32),
        pixel(&baseline, 20, 32),
        "重绑后原位置不再生效"
    );
    assert_ne!(
        pixel(&rebound, 12, 32),
        pixel(&baseline, 12, 32),
        "重绑后新范围生效"
    );
    let entry = service
        .document()
        .unwrap()
        .portrait
        .as_ref()
        .unwrap()
        .find(&entry_id)
        .unwrap()
        .clone();
    let lips = entry.features.unwrap().facial.lips.unwrap();
    assert_eq!(
        lips.range_object_id.as_deref(),
        Some(moved.object_id.as_str())
    );
    assert_eq!(lips.params.saturation, 1.0, "重绑保留参数");
}

#[test]
fn feature_range_empty_when_protected_and_missing_range_is_pending_bypass() {
    let root = dir("empty");
    let (service, entry_id) = fixture_service(&root);
    // 保护覆盖整个候选区域：范围生成明确报缺项。
    let protect = service
        .paint_feature_range(
            &entry_id,
            "left_eye",
            true,
            &[stroke(20.0, 32.0, 20.0, false)],
        )
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "left_eye", &protect.object_id, true)
        .unwrap();
    let error = service
        .paint_feature_range(
            &entry_id,
            "left_eye",
            false,
            &[stroke(20.0, 32.0, 6.0, false)],
        )
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::Fault(code) if code.contains("range_empty")),
        "保护覆盖全部时范围应为空并拒绝: {error}"
    );

    // 无范围但写入参数：诊断标 pending，成片保持基线（不得只调参数生效）。
    let baseline = export(&service);
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().features = Some(PortraitFeatures {
        version: FEATURES_SEGMENT_VERSION,
        facial_enabled: true,
        hair_enabled: false,
        cosmetic_enabled: false,
        facial: FacialFeatures {
            left_eye: Some(FeatureItem {
                item_id: format!("{entry_id}-left_eye"),
                enabled: true,
                range_object_id: None,
                protection_object_id: None,
                params: EyeParams {
                    whiten: 1.0,
                    ..EyeParams::identity()
                },
            }),
            ..FacialFeatures::default()
        },
        ..PortraitFeatures::default()
    });
    service.apply_portrait(Some(segment)).unwrap();
    assert_eq!(export(&service), baseline, "无范围时参数不生效");
    let diagnostics = service.feature_diagnostics().unwrap();
    assert!(
        diagnostics.iter().any(|row| row.entry_id == entry_id
            && row.label == "left_eye"
            && row.status == "pending")
    );
}

fn feature_imaging_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        if y < 16 {
            // 发丝：亮发丝与暗间隙交替。
            if x % 2 == 0 {
                image::Rgba([245, 230, 220, 255])
            } else {
                image::Rgba([70, 55, 45, 255])
            }
        } else if (20..27).contains(&y) {
            // 牙齿：偏黄牙面 + 牙缝暗列 x=32。
            if x == 32 {
                image::Rgba([45, 40, 35, 255])
            } else {
                image::Rgba([230, 220, 160, 255])
            }
        } else if (40..51).contains(&y) {
            // 嘴唇：唇纹暗线 x=32。
            if x == 32 {
                image::Rgba([120, 70, 65, 255])
            } else {
                image::Rgba([190, 110, 100, 255])
            }
        } else {
            image::Rgba([180, 160, 150, 255])
        }
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn luma(px: [u8; 4]) -> f32 {
    0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2])
}

#[test]
fn feature_imaging_differences_on_hair_strands_teeth_gap_lip_wrinkles_and_makeup() {
    let root = dir("imaging");
    let source = root.join("sample.png");
    fs::write(&source, feature_imaging_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let person = service
        .paint_portrait_cover(&[stroke(32.0, 32.0, 1024.0, false)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[stroke(32.0, 32.0, 1024.0, false)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    let baseline = export(&service);

    // 三个范围：发丝带、牙齿带、唇部带。
    let hair_range = service
        .paint_feature_range(
            &entry_id,
            "hair",
            false,
            &[horizontal_band(6.0, 4.0, 60.0, 6.0)],
        )
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "hair", &hair_range.object_id, false)
        .unwrap();
    let teeth_range = service
        .paint_feature_range(
            &entry_id,
            "teeth",
            false,
            &[horizontal_band(23.0, 16.0, 48.0, 4.0)],
        )
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "teeth", &teeth_range.object_id, false)
        .unwrap();
    let lips_range = service
        .paint_feature_range(
            &entry_id,
            "lips",
            false,
            &[horizontal_band(45.0, 16.0, 48.0, 6.0)],
        )
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "lips", &lips_range.object_id, false)
        .unwrap();
    let lipstick_range = service
        .paint_feature_range(
            &entry_id,
            "lipstick",
            false,
            &[horizontal_band(45.0, 16.0, 48.0, 6.0)],
        )
        .unwrap();
    service
        .bind_feature_range(&entry_id, "", "lipstick", &lipstick_range.object_id, false)
        .unwrap();

    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().features = Some(PortraitFeatures {
        version: FEATURES_SEGMENT_VERSION,
        facial_enabled: true,
        hair_enabled: true,
        cosmetic_enabled: true,
        facial: FacialFeatures {
            lips: Some(FeatureItem {
                item_id: format!("{entry_id}-lips"),
                enabled: true,
                range_object_id: Some(lips_range.object_id.clone()),
                protection_object_id: None,
                params: LipParams {
                    hue: 0.0,
                    saturation: 0.0,
                    wrinkle: 1.0,
                },
            }),
            teeth: Some(FeatureItem {
                item_id: format!("{entry_id}-teeth"),
                enabled: true,
                range_object_id: Some(teeth_range.object_id.clone()),
                protection_object_id: None,
                params: TeethParams {
                    reduce_cast: 1.0,
                    whiten: 1.0,
                },
            }),
            ..FacialFeatures::default()
        },
        hair: HairFeatures {
            hair: Some(FeatureItem {
                item_id: format!("{entry_id}-hair"),
                enabled: true,
                range_object_id: Some(hair_range.object_id.clone()),
                protection_object_id: None,
                params: HairParams {
                    tint: 0.0,
                    gloss: 1.0,
                },
            }),
        },
        cosmetic: CosmeticFeatures {
            lipstick: Some(FeatureItem {
                item_id: format!("{entry_id}-lipstick"),
                enabled: true,
                range_object_id: Some(lipstick_range.object_id.clone()),
                protection_object_id: None,
                params: CosmeticParams {
                    color: [0.55, 0.08, 0.08],
                    opacity: 1.0,
                },
            }),
            ..CosmeticFeatures::default()
        },
    });
    service.apply_portrait(Some(segment)).unwrap();
    let edited = export(&service);

    // 发丝：亮发丝被光泽提亮，暗间隙不受影响。
    let strand_before = luma(pixel(&baseline, 10, 5));
    let strand_after = luma(pixel(&edited, 10, 5));
    assert!(
        strand_after > strand_before,
        "亮发丝应被光泽提亮: {strand_before} -> {strand_after}"
    );
    assert_eq!(
        pixel(&edited, 11, 5),
        pixel(&baseline, 11, 5),
        "暗发丝间隙不受光泽影响"
    );

    // 牙齿：减偏降红、提亮，牙缝保持明显更暗（牙缝保留）。
    let teeth_before = pixel(&baseline, 24, 23);
    let teeth_after = pixel(&edited, 24, 23);
    assert!(teeth_after[0] < teeth_before[0], "减偏应降低牙面红通道");
    assert!(luma(teeth_after) > luma(teeth_before), "提亮应抬升牙面亮度");
    let gap_after = pixel(&edited, 32, 23);
    assert!(
        luma(teeth_after) - luma(gap_after) > 30.0,
        "牙缝应保持明显暗于牙面"
    );

    // 唇纹：正唇纹增强暗线残差，暗线更深；唇妆混色改变唇面颜色。
    let wrinkle_before = luma(pixel(&baseline, 32, 45));
    let wrinkle_after = luma(pixel(&edited, 32, 45));
    assert!(
        wrinkle_after < wrinkle_before,
        "正唇纹应加深暗线: {wrinkle_before} -> {wrinkle_after}"
    );
    let lip_before = pixel(&baseline, 24, 45);
    let lip_after = pixel(&edited, 24, 45);
    assert_ne!(lip_after, lip_before, "唇妆应改变唇面颜色");
    assert!(
        (i32::from(lip_after[1]) - i32::from(lip_after[2])).abs()
            < (i32::from(lip_before[1]) - i32::from(lip_before[2])).abs()
            || lip_after[0] != lip_before[0],
        "唇妆应混入目标色"
    );

    // 停用头发：发丝像素回基线，唇/牙不受影响。
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment
        .find_mut(&entry_id)
        .unwrap()
        .features
        .as_mut()
        .unwrap()
        .hair
        .hair
        .as_mut()
        .unwrap()
        .enabled = false;
    service.apply_portrait(Some(segment)).unwrap();
    let after_hair_off = export(&service);
    assert_eq!(pixel(&after_hair_off, 10, 5), pixel(&baseline, 10, 5));
    assert_eq!(pixel(&after_hair_off, 24, 23), teeth_after);
    assert_eq!(pixel(&after_hair_off, 32, 45), pixel(&edited, 32, 45));
}

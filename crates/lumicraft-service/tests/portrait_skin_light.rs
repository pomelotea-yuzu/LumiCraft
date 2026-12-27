//! V4-17/6 · 逐人肤质、肤色与光影参数：恢复、边界、代表像素与多人隔离。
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
use lumicraft_core::{
    BrushStroke, EffectGroup, GradientEnd, LightParams, PortraitEntry, PortraitSegment, SkinStroke,
    TextureParams, ToneParams,
};
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-skin-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

/// 48×48 双人夹具：左半暖肤、右半冷肤，带交替毛孔纹理、上下明暗梯度与一颗痣。
fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(48, 48, |x, y| {
        let (mut r, mut g, mut b) = if x < 24 {
            (200.0_f32, 140.0, 120.0)
        } else {
            (150.0, 170.0, 190.0)
        };
        // 上下明暗梯度：顶部暗（眼下）、底部亮（油光）。
        let gradient = (y as f32 - 24.0) * 2.2;
        r += gradient;
        g += gradient;
        b += gradient;
        // 交替细纹理（毛孔）：相邻像素 ±18。
        let checker = if (x + y) % 2 == 0 { 18.0 } else { -18.0 };
        r += checker;
        g += checker;
        b += checker;
        // 左半一颗暗痣 (5,24)。
        if (x == 5 || x == 6) && (y == 24 || y == 25) {
            r -= 70.0;
            g -= 70.0;
            b -= 70.0;
        }
        image::Rgba([
            r.clamp(0.0, 255.0) as u8,
            g.clamp(0.0, 255.0) as u8,
            b.clamp(0.0, 255.0) as u8,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn fixture_service(root: &Path) -> EditorService {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
}

fn dab(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn luma(px: &[u8]) -> f32 {
    0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2])
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

fn export(service: &EditorService) -> Vec<u8> {
    service.export_preview(false).unwrap().rgba
}

fn two_entries(service: &EditorService) -> (PortraitEntry, PortraitEntry) {
    let skin_a = service
        .paint_portrait_cover(&[dab(10.0, 24.0, 16.0)], false)
        .unwrap();
    let skin_b = service
        .paint_portrait_cover(&[dab(38.0, 24.0, 16.0)], false)
        .unwrap();
    let mut a = PortraitEntry::new("e-a".to_string(), "p-a".to_string());
    a.skin_object_id = Some(skin_a.object_id);
    let mut b = PortraitEntry::new("e-b".to_string(), "p-b".to_string());
    b.skin_object_id = Some(skin_b.object_id);
    (a, b)
}

fn apply(service: &EditorService, entries: Vec<PortraitEntry>) {
    service
        .apply_portrait(Some(PortraitSegment {
            version: 1,
            entries,
        }))
        .unwrap();
}

#[test]
fn texture_smooth_preserves_pores_and_mole_and_respects_restore_and_other_person() {
    let root = dir("texture");
    let service = fixture_service(&root);
    let baseline = export(&service);
    let (a, b) = two_entries(&service);

    // 基线对照：毛孔对比与痣对比。
    let pore_before =
        (luma(&pixel(&baseline, 48, 10, 24)) - luma(&pixel(&baseline, 48, 11, 24))).abs();
    let mole_before = luma(&pixel(&baseline, 48, 12, 20))
        - f32::midpoint(
            luma(&pixel(&baseline, 48, 5, 24)),
            luma(&pixel(&baseline, 48, 6, 25)),
        );

    let mut smoothed = a.clone();
    smoothed.texture = TextureParams { smooth: 1.0 };
    apply(&service, vec![smoothed.clone(), b.clone()]);
    let after = export(&service);

    // 肤质变化落在本人范围；另一人未编辑区域逐字节不变。
    assert_ne!(after, baseline, "柔肤必须改变本人皮肤像素");
    for (x, y) in [(40, 24), (42, 20), (36, 30)] {
        assert_eq!(
            pixel(&after, 48, x, y),
            pixel(&baseline, 48, x, y),
            "另一人未编辑范围 ({x},{y}) 不得变化"
        );
    }
    // 毛孔（相邻像素细纹理）保留：柔肤压低斑驳而不是抹平细节。
    let pore_after = (luma(&pixel(&after, 48, 10, 24)) - luma(&pixel(&after, 48, 11, 24))).abs();
    assert!(
        pore_after > pore_before * 0.7,
        "毛孔细节应保留: before {pore_before} after {pore_after}"
    );
    // 痣的局部明暗对比保留。
    let mole_after = luma(&pixel(&after, 48, 12, 20))
        - f32::midpoint(
            luma(&pixel(&after, 48, 5, 24)),
            luma(&pixel(&after, 48, 6, 25)),
        );
    assert!(
        mole_after > mole_before * 0.7,
        "痣的局部对比应保留: before {mole_before} after {mole_after}"
    );

    // 恢复笔：涂抹处恢复原纹理，其余仍柔肤。
    let mut restored = smoothed.clone();
    restored.restore_strokes = vec![SkinStroke {
        erase: false,
        radius: 3.0,
        points: vec![(10.5, 24.5)],
    }];
    apply(&service, vec![restored, b.clone()]);
    let restored_px = export(&service);
    assert_eq!(
        pixel(&restored_px, 48, 10, 24),
        pixel(&baseline, 48, 10, 24),
        "恢复笔覆盖处应回到原纹理"
    );
    let smoothed_spot = (4..20)
        .flat_map(|x| (10..38).map(move |y| (x, y)))
        .find(|&(x, y)| {
            let dx = x as f32 + 0.5 - 10.5;
            let dy = y as f32 + 0.5 - 24.5;
            dx.hypot(dy) > 4.5 && pixel(&after, 48, x, y) != pixel(&baseline, 48, x, y)
        })
        .expect("柔肤范围内应存在被改变且恢复笔外的像素");
    assert_eq!(
        pixel(&restored_px, 48, smoothed_spot.0, smoothed_spot.1),
        pixel(&after, 48, smoothed_spot.0, smoothed_spot.1),
        "恢复笔之外仍保持柔肤"
    );

    // 边界值与复位：越界被拒绝；单项复位回中性后像素回到基线。
    let mut bad = a.clone();
    bad.texture = TextureParams { smooth: 1.5 };
    assert!(
        service
            .apply_portrait(Some(PortraitSegment {
                version: 1,
                entries: vec![bad, b.clone()],
            }))
            .is_err()
    );
    let mut reset = smoothed.clone();
    reset.reset(EffectGroup::Texture);
    apply(&service, vec![reset, b.clone()]);
    assert_eq!(export(&service), baseline, "复位肤质后应回到基线像素");
}

#[test]
fn tone_fields_change_chroma_and_light_fields_change_shadows_highlights_at_boundaries() {
    let root = dir("tone-light");
    let service = fixture_service(&root);
    let baseline = export(&service);
    let (a, b) = two_entries(&service);
    let probe = (10_u32, 24_u32);
    let base_px = pixel(&baseline, 48, probe.0, probe.1);

    // 减红：红通道下降，蓝通道基本不变；边界值 1.0 生效。
    let mut entry = a.clone();
    entry.tone = ToneParams {
        reduce_red: 1.0,
        ..ToneParams::identity()
    };
    apply(&service, vec![entry, b.clone()]);
    let reduce = pixel(&export(&service), 48, probe.0, probe.1);
    assert!(
        reduce[0] < base_px[0],
        "减红应降低红通道: {base_px:?} -> {reduce:?}"
    );
    assert!(
        (i32::from(reduce[2]) - i32::from(base_px[2])).abs() <= 2,
        "减红不应明显改蓝通道"
    );

    // 均匀：局部色度偏差缩小（红蓝差下降）。
    let mut entry = a.clone();
    entry.tone = ToneParams {
        even: 1.0,
        ..ToneParams::identity()
    };
    apply(&service, vec![entry, b.clone()]);
    let even = pixel(&export(&service), 48, probe.0, probe.1);
    let chroma_before = i32::from(base_px[0]) - i32::from(base_px[2]);
    let chroma_after = i32::from(even[0]) - i32::from(even[2]);
    assert!(
        chroma_after.abs() < chroma_before.abs(),
        "均匀肤色应降低局部色度偏差: {chroma_before} -> {chroma_after}"
    );

    // 冷暖：+1 偏暖（红升蓝降），-1 偏冷（红降蓝升）。
    let mut warm_entry = a.clone();
    warm_entry.tone = ToneParams {
        cool_warm: 1.0,
        ..ToneParams::identity()
    };
    apply(&service, vec![warm_entry, b.clone()]);
    let warm = pixel(&export(&service), 48, probe.0, probe.1);
    assert!(
        warm[0] > base_px[0] && warm[2] < base_px[2],
        "暖调应红升蓝降"
    );
    let mut cool_entry = a.clone();
    cool_entry.tone = ToneParams {
        cool_warm: -1.0,
        ..ToneParams::identity()
    };
    apply(&service, vec![cool_entry, b.clone()]);
    let cool = pixel(&export(&service), 48, probe.0, probe.1);
    assert!(
        cool[0] < base_px[0] && cool[2] > base_px[2],
        "冷调应红降蓝升"
    );

    // 脸颈协调：偏红区域收敛色度；灰色无偏差像素不动。
    let mut neck_entry = a.clone();
    neck_entry.tone = ToneParams {
        neck: 1.0,
        ..ToneParams::identity()
    };
    apply(&service, vec![neck_entry, b.clone()]);
    let neck = pixel(&export(&service), 48, probe.0, probe.1);
    assert!(
        (i32::from(neck[0]) - i32::from(base_px[0])).abs() >= 1,
        "脸颈协调应作用于偏红区域"
    );

    // 光影：顶部暗部提亮（眼下），底部高亮收敛（油光）。
    let mut entry = a.clone();
    entry.light = LightParams {
        under_eye: 1.0,
        ..LightParams::identity()
    };
    apply(&service, vec![entry, b.clone()]);
    let after_under = export(&service);
    let dark_before = luma(&pixel(&baseline, 48, 10, 10));
    let dark_after = luma(&pixel(&after_under, 48, 10, 10));
    assert!(
        dark_after > dark_before,
        "眼下应提亮暗部: {dark_before} -> {dark_after}"
    );
    assert_eq!(
        pixel(&after_under, 48, 10, 38),
        pixel(&baseline, 48, 10, 38),
        "眼下不应改动亮部"
    );

    let mut entry = a.clone();
    entry.light = LightParams {
        shine: 1.0,
        ..LightParams::identity()
    };
    apply(&service, vec![entry, b.clone()]);
    let after_shine = export(&service);
    let bright_before = luma(&pixel(&baseline, 48, 10, 38));
    let bright_after = luma(&pixel(&after_shine, 48, 10, 38));
    assert!(
        bright_after < bright_before,
        "油光应收敛高亮: {bright_before} -> {bright_after}"
    );
    assert_eq!(
        pixel(&after_shine, 48, 10, 10),
        pixel(&baseline, 48, 10, 10),
        "油光不应改动暗部"
    );

    let mut entry = a.clone();
    entry.light = LightParams {
        fine_light: 1.0,
        ..LightParams::identity()
    };
    apply(&service, vec![entry, b.clone()]);
    let after_fine = export(&service);
    assert!(
        luma(&pixel(&after_fine, 48, 10, 38)) < bright_before,
        "细小明暗应收敛高光侧"
    );
    assert!(
        luma(&pixel(&after_fine, 48, 10, 10)) > dark_before,
        "细小明暗应抬升暗部侧"
    );

    // 越界值拒绝。
    let mut bad = a.clone();
    bad.tone = ToneParams {
        cool_warm: 1.2,
        ..ToneParams::identity()
    };
    assert!(
        service
            .apply_portrait(Some(PortraitSegment {
                version: 1,
                entries: vec![bad, b],
            }))
            .is_err()
    );
}

#[test]
fn two_people_different_values_switch_field_disable_reset_and_undo() {
    let root = dir("two-people");
    let service = fixture_service(&root);
    let baseline = export(&service);
    let (mut a, mut b) = two_entries(&service);
    a.tone = ToneParams {
        cool_warm: 0.8,
        ..ToneParams::identity()
    };
    b.tone = ToneParams {
        cool_warm: -0.8,
        ..ToneParams::identity()
    };
    apply(&service, vec![a.clone(), b.clone()]);
    let both = export(&service);
    let base_a = pixel(&baseline, 48, 10, 24);
    let base_b = pixel(&baseline, 48, 40, 24);
    let warm_a = pixel(&both, 48, 10, 24);
    let cool_b = pixel(&both, 48, 40, 24);
    assert!(warm_a[0] > base_a[0] && warm_a[2] < base_a[2], "A 偏暖");
    assert!(cool_b[0] < base_b[0] && cool_b[2] > base_b[2], "B 偏冷");

    // 换到 A 改一个字段：只改 A 的 reduce_red，B 的值与像素不变。
    let mut changed_a = a.clone();
    changed_a.tone.reduce_red = 0.6;
    apply(&service, vec![changed_a.clone(), b.clone()]);
    let after_field = export(&service);
    assert_ne!(
        pixel(&after_field, 48, 10, 24),
        warm_a,
        "改 A 的一个字段应改变 A 的像素"
    );
    assert_eq!(pixel(&after_field, 48, 40, 24), cool_b, "B 的像素保持不变");
    let doc = service.document().unwrap();
    let persisted_b = doc.portrait.as_ref().unwrap().find("e-b").unwrap();
    assert_eq!(persisted_b.tone.cool_warm, -0.8, "B 的值保持不变");

    // 停用 A 的肤色组：A 回到基线像素，参数值保留；B 仍生效。
    let mut disabled_a = changed_a.clone();
    disabled_a.tone_enabled = false;
    apply(&service, vec![disabled_a, b.clone()]);
    let after_disable = export(&service);
    assert_eq!(
        pixel(&after_disable, 48, 10, 24),
        base_a,
        "停用肤色组后 A 回基线"
    );
    assert_eq!(
        pixel(&after_disable, 48, 40, 24),
        cool_b,
        "B 的肤色不受 A 停用影响"
    );
    let doc = service.document().unwrap();
    let entry_a = doc.portrait.as_ref().unwrap().find("e-a").unwrap();
    assert!(!entry_a.tone_enabled);
    assert_eq!(entry_a.tone.reduce_red, 0.6, "停用保留参数值");

    // 复位 A 的肤色组后启用：A 回到基线；撤销恢复停用前的像素。
    let mut reset_a = entry_a.clone();
    reset_a.tone = ToneParams::identity();
    reset_a.tone_enabled = true;
    apply(&service, vec![reset_a, b.clone()]);
    let after_reset = export(&service);
    assert_eq!(
        pixel(&after_reset, 48, 10, 24),
        base_a,
        "复位肤色组后 A 回基线"
    );
    assert_eq!(pixel(&after_reset, 48, 40, 24), cool_b, "B 保持偏冷");

    service.undo().unwrap();
    let undone = export(&service);
    assert_eq!(
        pixel(&undone, 48, 10, 24),
        base_a,
        "撤销回到停用状态（A 仍为基线）"
    );
    let doc = service.document().unwrap();
    let entry_a = doc.portrait.as_ref().unwrap().find("e-a").unwrap();
    assert!(!entry_a.tone_enabled, "撤销恢复停用状态");
    assert_eq!(entry_a.tone.reduce_red, 0.6, "撤销恢复停用前保留的值");
    service.undo().unwrap();
    let before_disable = export(&service);
    assert_ne!(
        pixel(&before_disable, 48, 10, 24),
        base_a,
        "再撤销恢复 A 的修改后效果"
    );
}

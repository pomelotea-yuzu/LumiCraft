//! FIX09 T01/T02 · 自动蒙版与线性渐变的局部曝光必须在适窗、原尺寸、单张导出
//! 三条路径上一致生效；停用后三条路径都不产生像素变化。
//!
//! 修复前：`bindings in ticket=1 in recipe=0`，自动蒙版在配方编译里丢失绑定，
//! 曝光被旁路；线性渐变在 Full/导出走零拷贝快路，只有适窗生效。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    AutoRegionKind, AutoSelectKind, CoverageRect, LOCAL_LUT_INTERPRETATION, LocalLutRef,
    RenderTarget,
};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue, PreviewDecision,
    ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-fix09-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png(path: &Path, base: u8) {
    let img = RgbaImage::from_fn(64, 48, |x, y| {
        image::Rgba([base + x as u8, 50 + y as u8, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SyntheticAuto;

impl AutoProvider for SyntheticAuto {
    fn version(&self) -> String {
        "fix09-synthetic-auto-1".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        let (w, h) = ((proxy.width / 2).max(2), (proxy.height / 2).max(2));
        Ok(RawAuto {
            kind,
            width: w,
            height: h,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: w,
                y1: h,
            },
            fraction: 0.9,
            samples: vec![0.9; (w * h) as usize],
        })
    }
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn ev_param(ev: f32) -> lumicraft_core::ParamSet {
    let key = lumicraft_core::spec_for_str("exposure.ev")
        .unwrap()
        .key
        .clone();
    let mut params = lumicraft_core::ParamSet::new();
    params
        .insert(
            &key,
            ParamValue::F32(ev),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    params
}

/// 自动蒙版：一个 Automatic 组成区 + 曝光参数。
fn auto_mask(service: &EditorService, a: &str, ev: f32) -> lumicraft_core::ManualMaskSegment {
    service.activate_photo(a).unwrap();
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let confirmed = service
        .confirm_auto_range_candidate(AutoSelectKind::Subject, None)
        .unwrap();
    let geometry = lumicraft_core::ComponentGeometry::Automatic {
        object_id: confirmed.object_id.clone(),
        develop_prefix: confirmed.develop_prefix.clone(),
        selection: AutoSelectKind::Subject,
        person_id: String::new(),
        rule: String::new(),
        rule_version: 1,
    };
    let mask = lumicraft_core::ManualMask {
        id: 1,
        name: "fix09-auto".to_string(),
        enabled: true,
        components: vec![lumicraft_core::MaskComponent {
            id: 1,
            enabled: true,
            blend: lumicraft_core::BlendOp::Add,
            inverted: false,
            geometry,
        }],
        edge: lumicraft_core::EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ev_param(ev),
        boundary: None,
        protection: None,
    };
    lumicraft_core::ManualMaskSegment::new(vec![mask])
}

/// 线性渐变蒙版：不需要范围对象，用于暴露 Full/导出的零拷贝快路 bug。
fn linear_mask(ev: f32) -> lumicraft_core::ManualMaskSegment {
    let mask = lumicraft_core::ManualMask {
        id: 1,
        name: "fix09-linear".to_string(),
        enabled: true,
        components: vec![lumicraft_core::MaskComponent {
            id: 1,
            enabled: true,
            blend: lumicraft_core::BlendOp::Add,
            inverted: false,
            geometry: lumicraft_core::ComponentGeometry::Linear {
                start: lumicraft_core::GradientEnd { x: 0., y: 0. },
                end: lumicraft_core::GradientEnd { x: 32., y: 0. },
            },
        }],
        edge: lumicraft_core::EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ev_param(ev),
        boundary: None,
        protection: None,
    };
    lumicraft_core::ManualMaskSegment::new(vec![mask])
}

fn store(service: &EditorService, seg: lumicraft_core::ManualMaskSegment) {
    service.set_manual_masks(Some(seg)).unwrap();
    service.commit().unwrap();
}

fn preview(service: &EditorService, w: u32, h: u32) -> Vec<u8> {
    static SEQ_PREVIEW: AtomicU64 = AtomicU64::new(0);
    let vp = ViewportSignature {
        width: w,
        height: h,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    };
    let req = service
        .request_preview(
            SEQ_PREVIEW.fetch_add(1, Ordering::SeqCst) + 1,
            vp,
            RenderTarget::Fit {
                width: w,
                height: h,
            },
        )
        .unwrap();
    let PreviewDecision::Start(task) = req else {
        panic!("preview should start")
    };
    let frame = service.execute_preview(&task).unwrap();
    let pix = frame.pixels.rgba.clone();
    let _ = service.complete_preview(task.token, Ok(frame));
    pix
}

fn export_png(service: &EditorService, target: &PathBuf) -> Vec<u8> {
    let snapshot = service.committed().expect("committed snapshot");
    let ExportStart::Accepted(task) = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .expect("export should be accepted")
    else {
        panic!("export should be accepted")
    };
    service.run_export(task.id).expect("export should succeed");
    image::open(target).unwrap().into_rgba8().into_raw()
}

fn changed(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a != b)
        .count()
}

fn start() -> (PathBuf, EditorService) {
    let root = dir("imaging");
    png(&root.join("a.png"), 20);
    let s = EditorService::new();
    s.attach_archive(&root.join("workspace")).unwrap();
    s.open_group(&[root.join("a.png")]).unwrap();
    s.set_auto_provider_for_test(Arc::new(SyntheticAuto))
        .unwrap();
    s.commit().unwrap();
    (root, s)
}

#[test]
fn auto_mask_exposure_reaches_fit_full_and_export() {
    let (root, s) = start();
    let a = photo_id(&s, 0);
    let base_fit = preview(&s, 32, 24);
    let base_full = preview(&s, 64, 48);
    let base_png = export_png(&s, &root.join("orig.png"));

    store(&s, auto_mask(&s, &a, 1.0));

    let fit = preview(&s, 32, 24);
    let full = preview(&s, 64, 48);
    let out = export_png(&s, &root.join("auto.png"));
    assert!(
        changed(&base_fit, &fit) > 0,
        "自动蒙版 +1EV 适窗应有像素变化"
    );
    assert!(
        changed(&base_full, &full) > 0,
        "自动蒙版 +1EV 原尺寸应有像素变化"
    );
    assert!(
        changed(&base_png, &out) > 0,
        "自动蒙版 +1EV 单张导出应有像素变化"
    );
}

#[test]
fn linear_mask_exposure_reaches_fit_full_and_export() {
    let (root, s) = start();
    let base_fit = preview(&s, 32, 24);
    let base_full = preview(&s, 64, 48);
    let base_png = export_png(&s, &root.join("orig.png"));

    store(&s, linear_mask(1.0));

    let fit = preview(&s, 32, 24);
    let full = preview(&s, 64, 48);
    let out = export_png(&s, &root.join("linear.png"));
    assert!(
        changed(&base_fit, &fit) > 0,
        "线性渐变 +1EV 适窗应有像素变化"
    );
    assert!(
        changed(&base_full, &full) > 0,
        "线性渐变 +1EV 原尺寸应有像素变化"
    );
    assert!(
        changed(&base_png, &out) > 0,
        "线性渐变 +1EV 单张导出应有像素变化"
    );
}

#[test]
fn mask_exposure_survives_global_contrast() {
    let (root, s) = start();
    // 全局对比度改变点算子路径，手动蒙版曝光必须在同一输出上仍然生效。
    s.set_param("tone.contrast", ParamValue::F32(0.25)).unwrap();
    s.commit().unwrap();
    let plain = export_png(&s, &root.join("plain-contrast.png"));

    store(&s, linear_mask(1.0));
    let active = export_png(&s, &root.join("active-contrast.png"));
    assert!(
        changed(&plain, &active) > 0,
        "全局对比度下线性渐变 +1EV 导出应有像素变化"
    );

    let mut seg = linear_mask(1.0);
    seg.masks[0].enabled = false;
    store(&s, seg);
    let disabled = export_png(&s, &root.join("disabled-contrast.png"));
    assert_eq!(
        changed(&plain, &disabled),
        0,
        "全局对比度下停用蒙版导出不应变化"
    );
}

#[test]
fn draft_auto_mask_overlay_is_not_empty() {
    let (root, s) = start();
    let a = photo_id(&s, 0);
    // 确认自动选区对象落档，但把蒙版段留在草稿态（set 后不 commit）。
    let seg = auto_mask(&s, &a, 1.0);
    // 关键：先提交一个确认基线，再把蒙版段留在草稿态（audit 的复现顺序）。
    s.commit().unwrap();
    s.set_manual_masks(Some(seg)).unwrap();

    let overlay = s.mask_overlay("gray", Some(0)).expect("草稿覆盖应可生成");
    let peak = overlay.rgba.iter().copied().max().unwrap_or(0);
    assert!(
        peak > 0,
        "草稿态自动蒙版覆盖不应为空（确认快照里没有草稿蒙版的对象引用）"
    );
    let _ = &root;
}

#[test]
fn disabled_mask_with_missing_object_does_not_block_preview_or_export() {
    let (root, s) = start();
    let a = photo_id(&s, 0);
    let mut seg = auto_mask(&s, &a, 1.0);
    // 停用蒙版引用一个不存在的对象引用。
    if let lumicraft_core::ComponentGeometry::Automatic { object_id, .. } =
        &mut seg.masks[0].components[0].geometry
    {
        *object_id = "missing-disabled-object".to_string();
    }
    seg.masks[0].enabled = false;
    store(&s, seg);

    // 停用项的损坏引用不应让覆盖预览或出片失败（重新启用时才重新核对）。
    let overlay = s
        .mask_overlay("gray", Some(0))
        .expect("停用蒙版的缺失对象不应阻断覆盖预览");
    // gray 模式每个像素是 [v,v,v,255]，只看灰度通道（跳过 alpha）。
    let gray_peak = overlay
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| &p[..3])
        .copied()
        .max()
        .unwrap_or(0);
    assert_eq!(gray_peak, 0, "停用蒙版不应有可见覆盖");
    let out = export_png(&s, &root.join("disabled-missing.png"));
    let base = export_png(&s, &root.join("orig.png"));
    assert_eq!(changed(&base, &out), 0, "停用蒙版不应改变出片像素");
}

#[test]
fn disabled_mask_leaves_all_targets_untouched() {
    let (root, s) = start();
    let base_fit = preview(&s, 32, 24);
    let base_full = preview(&s, 64, 48);
    let base_png = export_png(&s, &root.join("orig.png"));

    let mut seg = linear_mask(1.0);
    seg.masks[0].enabled = false;
    store(&s, seg);

    assert_eq!(
        changed(&base_fit, &preview(&s, 32, 24)),
        0,
        "停用蒙版适窗不应变化"
    );
    assert_eq!(
        changed(&base_full, &preview(&s, 64, 48)),
        0,
        "停用蒙版原尺寸不应变化"
    );
    assert_eq!(
        changed(&base_png, &export_png(&s, &root.join("disabled.png"))),
        0,
        "停用蒙版导出不应变化"
    );
}

#[test]
fn new_mask_must_be_confirmed_before_param_gesture() {
    let (_root, s) = start();
    // 建一张蒙版但只留草稿（前端 set_manual_masks 后未 commit）。
    s.set_manual_masks(Some(linear_mask(1.0))).unwrap();
    assert!(
        s.begin_gesture_intent(1).is_err(),
        "草稿态下显式手势应被手势账本拒绝"
    );
    // 切工具/失效编辑上下文会丢弃未确认草稿。
    s.invalidate_edit_context().unwrap();
    assert!(
        s.document().unwrap().manual_masks.is_none(),
        "未确认草稿被切工具丢弃"
    );

    // 先提交基线，再拖参数：手势可登记，蒙版不丢。
    s.set_manual_masks(Some(linear_mask(1.0))).unwrap();
    s.commit().unwrap();
    assert!(s.begin_gesture_intent(2).is_ok(), "确认后手势应可登记");
    s.invalidate_edit_context().unwrap();
    assert!(
        s.document()
            .unwrap()
            .manual_masks
            .is_some_and(|seg| !seg.masks.is_empty()),
        "已确认蒙版切工具后应保留"
    );
}

fn cube_text(boost: f32) -> String {
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2usize {
        for g in 0..2usize {
            for r in 0..2usize {
                let _ = writeln!(
                    text,
                    "{:.9} {:.9} {:.9}",
                    r as f32 * boost,
                    g as f32 * (1.0 - boost * 0.1),
                    b as f32
                );
            }
        }
    }
    text
}

fn import_lut(service: &EditorService, root: &Path) -> LocalLutRef {
    let path = root.join("look.cube");
    std::fs::write(&path, cube_text(0.6)).unwrap();
    let imported = service
        .lut_library()
        .unwrap()
        .import(&path, "look")
        .unwrap();
    LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 80).unwrap()
}

#[test]
fn scoped_lut_uses_auto_mask_weight() {
    let (root, s) = start();
    let a = photo_id(&s, 0);
    let seg = auto_mask(&s, &a, 0.0); // 中性参数，只见 LUT
    store(&s, seg.clone());
    let base = export_png(&s, &root.join("lut-base.png"));
    let lut = import_lut(&s, &root);

    // 绑定蒙版 1：LUT 只在自动蒙版覆盖内按权重混合（半幅生效）。
    s.apply_lut_patch(&lut.clone().with_mask(1)).unwrap();
    let scoped = export_png(&s, &root.join("lut-scoped.png"));
    assert!(
        changed(&base, &scoped) > 0,
        "绑定自动蒙版的 LUT 应在覆盖内生效（不是全旁路）"
    );

    // 停用蒙版后绑定同一 LUT：scope 权重为 0，LUT 应完全旁路。
    let mut seg = seg.clone();
    seg.masks[0].enabled = false;
    store(&s, seg);
    s.apply_lut_patch(&lut.clone().with_mask(1)).unwrap();
    let disabled = export_png(&s, &root.join("lut-disabled.png"));
    assert_eq!(
        changed(&base, &disabled),
        0,
        "停用蒙版时绑定它的 LUT 应完全旁路"
    );
}

#[test]
fn only_local_saturation_changes_color_in_covered_pixels() {
    let (root, service) = start();
    let neutral = export_png(&service, &root.join("neutral.png"));
    let mut mask = auto_mask(&service, &photo_id(&service, 0), 0.0);
    let key = &lumicraft_core::spec_for_str("color.saturation")
        .unwrap()
        .key;
    mask.masks[0]
        .params
        .insert(
            key,
            ParamValue::F32(-1.0),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    store(&service, mask);
    let reduced = export_png(&service, &root.join("reduced.png"));
    assert!(changed(&neutral, &reduced) > 0);
    assert!(
        changed(&neutral, &reduced) < 64 * 48,
        "uncovered pixels remain equal"
    );
    drop(service);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn protection_paint_and_frozen_repair_range_follow_final_weights() {
    let (root, service) = start();
    let mut segment = auto_mask(&service, &photo_id(&service, 0), 1.0);
    store(&service, segment.clone());
    let read_weight = |id: &str, x, y| {
        service
            .archive()
            .unwrap()
            .load_range_object(id)
            .unwrap()
            .unwrap()
            .binding()
            .unwrap()
            .coverage()
            .weight_at(x, y)
    };
    let stroke = lumicraft_core::BrushStroke {
        erase: false,
        radius: 4.0,
        feather: 0.0,
        paths: vec![vec![lumicraft_core::GradientEnd { x: 9.5, y: 9.5 }]],
    };
    let protection = service
        .paint_mask_protection(1, &stroke, service.activation_id())
        .unwrap()
        .unwrap();
    assert!(read_weight(&protection.object_id, 9.5, 9.5) > 0.99);
    assert!(read_weight(&protection.object_id, 20.5, 20.5) < 0.01);
    let unprotected = export_png(&service, &root.join("unprotected.png"));
    segment.masks[0].protection = Some(lumicraft_core::AutoCoverRef {
        object_id: protection.object_id.clone(),
        develop_prefix: protection.develop_prefix,
    });
    store(&service, segment.clone());
    let protected = export_png(&service, &root.join("protected.png"));
    let index = (9 * 64 + 9) * 4;
    assert_ne!(&protected[index..index + 3], &unprotected[index..index + 3]);
    let unaffected = (20 * 64 + 20) * 4;
    assert_eq!(
        &protected[unaffected..unaffected + 3],
        &unprotected[unaffected..unaffected + 3]
    );
    let borrowed = service.freeze_mask_for_repair(1).unwrap();
    assert!(read_weight(&borrowed.object_id, 9.5, 9.5) < 0.01);
    assert!(read_weight(&borrowed.object_id, 20.5, 20.5) > 0.5);
    let erased = service
        .paint_mask_protection(
            1,
            &lumicraft_core::BrushStroke {
                erase: true,
                ..stroke
            },
            service.activation_id(),
        )
        .unwrap();
    assert_eq!(erased, None);
    segment.masks[0].protection = None;
    store(&service, segment);
    assert!(
        read_weight(&borrowed.object_id, 9.5, 9.5) < 0.01,
        "borrowed result is independent"
    );
    drop(service);
    std::fs::remove_dir_all(root).ok();
}

#[test]
#[ignore = "requires an authorized local RAW sample and the native decoder"]
fn real_raw_mask_reaches_original_png() {
    let path = PathBuf::from(std::env::var_os("LUMICRAFT_FIX09_RAW_SAMPLE").unwrap());
    let root = dir("real-raw");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let info = service.open(&path).unwrap();
    service.commit().unwrap();
    let before = service.export_preview(true).unwrap();
    let mut segment = linear_mask(1.0);
    let lumicraft_core::ComponentGeometry::Linear { end, .. } =
        &mut segment.masks[0].components[0].geometry
    else {
        panic!("expected a linear gradient")
    };
    end.x = (info.effective_size.0 / 2) as f32;
    store(&service, segment);
    let edited = export_png(&service, &root.join("real-raw.png"));
    assert_eq!(edited.len(), before.rgba.len());
    assert!(changed(&before.rgba, &edited) > 0);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

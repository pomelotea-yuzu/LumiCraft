//! C21-01/02 · 点焦确认事务、强度/启停、撤销与冷开恢复。
//! 合成供应者只在测试里安装；真实供应者与画质由 T03/T12 单独取证。

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{DEPTH_OBJECT_VERSION, LENS_DOCUMENT_SCHEMA_VERSION};
use lumicraft_service::depth::{DEPTH_H, DEPTH_W, DepthProvider, RawDepth};
use lumicraft_service::error::ServiceError;
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{EditorService, ServiceError as SvcError};

static SEQ: AtomicU64 = AtomicU64::new(0);
fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lumicraft-c21-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}
fn source(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    // 高频竖条纹：小图 Rmax=1 时也能让 1 像素散景产生可观测码值差。
    let img = RgbaImage::from_fn(64, 48, |x, _y| {
        let v = if x % 2 == 0 { 230u8 } else { 25u8 };
        image::Rgba([v, v, v, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SyntheticDepth;
impl DepthProvider for SyntheticDepth {
    fn version(&self) -> String {
        "synthetic.depth.confirm.r1".into()
    }
    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, ServiceError> {
        let count = (DEPTH_W * DEPTH_H) as usize;
        // 背景 0.3，中央人形区域 0.8：焦点在人形处取到 0.8，背景 0.3。
        let mut depth = vec![0.3f32; count];
        let rect = lumicraft_core::CoverageRect {
            x0: 0,
            y0: 0,
            x1: DEPTH_W,
            y1: DEPTH_H,
        };
        for y in 100..300usize {
            for x in 160..360usize {
                depth[y * DEPTH_W as usize + x] = 0.8;
            }
        }
        Ok(RawDepth {
            depth,
            valid: vec![true; count],
            width: DEPTH_W,
            height: DEPTH_H,
            rect,
            p02: 0.3,
            p98: 0.8,
        })
    }
}

fn service(root: &Path, with_provider: bool) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&root.join("workspace")).unwrap();
    let img = root.join("sample.png");
    source(&img);
    s.open_group(&[img]).unwrap();
    if with_provider {
        s.set_depth_provider_for_test(Arc::new(SyntheticDepth))
            .unwrap();
    }
    s
}

#[test]
fn confirm_then_settings_and_cold_restore() {
    let root = dir("confirm");
    let s = service(&root, true);
    let req = s.request_depth().unwrap();
    assert_eq!(req.reason, "");
    // 焦点落在中央人形（模型坐标 0.5,0.5 -> 259,196，在人形区内）
    let confirmed = s.confirm_depth(0.5, 0.5, 60, false).unwrap();
    assert!(confirmed.object_id.starts_with("depth-"));
    assert!((confirmed.focus_depth - 0.8).abs() < 1e-5);
    let doc = s.document().unwrap();
    assert_eq!(doc.schema, LENS_DOCUMENT_SCHEMA_VERSION);
    let slot = doc.lens_blur.as_ref().unwrap();
    assert!(slot.enabled);
    assert_eq!(slot.strength_percent, 60);
    assert!((slot.focus_depth - 0.8).abs() < 1e-5);

    // 深度对象已原子落库
    let stored = s
        .archive()
        .unwrap()
        .load_depth_object(&confirmed.object_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.reference.version, DEPTH_OBJECT_VERSION);
    assert_eq!(stored.raster.len(), (DEPTH_W * DEPTH_H * 3) as usize);

    // 只改强度/启停：不重写对象，修订推进
    let rev_before = s.revision().unwrap();
    let v1 = slot.version;
    s.set_depth_settings(false, 35).unwrap();
    let doc2 = s.document().unwrap();
    let slot2 = doc2.lens_blur.as_ref().unwrap();
    assert!(!slot2.enabled);
    assert_eq!(slot2.strength_percent, 35);
    assert_eq!(slot2.object_id, slot.object_id);
    assert_eq!(slot2.focus_depth, slot.focus_depth);
    assert_eq!(slot2.version, v1);
    assert!(s.revision().unwrap() > rev_before);
    // 对象仍是同一份，未被改写
    assert!(
        s.archive()
            .unwrap()
            .load_depth_object(&confirmed.object_id)
            .unwrap()
            .is_some()
    );

    // 冷开：无供应者也能恢复确认段与设置
    s.close_archive().unwrap();
    let reopened = service(&root, false);
    let restored = reopened.document().unwrap();
    let rslot = restored.lens_blur.as_ref().unwrap();
    assert_eq!(rslot.object_id, slot.object_id);
    assert!(!rslot.enabled);
    assert_eq!(rslot.strength_percent, 35);
    // 冷开后仍可续改设置（不重估）
    reopened.set_depth_settings(true, 50).unwrap();
    assert!(
        reopened
            .document()
            .unwrap()
            .lens_blur
            .as_ref()
            .unwrap()
            .enabled
    );
}

#[test]
fn replace_required_and_cancel_candidate() {
    let root = dir("replace");
    let s = service(&root, true);
    s.request_depth().unwrap();
    s.confirm_depth(0.5, 0.5, 50, false).unwrap();
    // 再估一次候选，未声明替换时确认应拒绝
    s.request_depth().unwrap();
    let err = s.confirm_depth(0.5, 0.5, 50, false).unwrap_err();
    assert!(
        matches!(err, SvcError::Stale(_)),
        "replace 必须显式声明: {err:?}"
    );
    // 取消候选后不能确认
    s.cancel_depth_candidate().unwrap();
    let err = s.confirm_depth(0.5, 0.5, 50, true).unwrap_err();
    assert!(matches!(err, SvcError::Stale(_)));
    // 重新估计 + replace=true 可替换
    s.request_depth().unwrap();
    let ok = s.confirm_depth(0.5, 0.5, 55, true).unwrap();
    assert!(ok.object_id.starts_with("depth-"));
}

#[test]
fn focus_outside_valid_domain_rejected() {
    let root = dir("focusbad");
    let s = service(&root, true);
    s.request_depth().unwrap();
    // 合成供应者全域有效，坐标越界先被拒
    assert!(s.confirm_depth(1.5, 0.5, 50, false).is_err());
    // 候选应仍在，合法焦点可确认
    let ok = s.confirm_depth(0.5, 0.5, 50, false).unwrap();
    assert!(ok.focus_depth > 0.0);
}

#[test]
fn undo_restore_switches_lens_reference() {
    let root = dir("undo");
    let s = service(&root, true);
    s.request_depth().unwrap();
    s.confirm_depth(0.5, 0.5, 50, false).unwrap();
    let obj_a = s
        .document()
        .unwrap()
        .lens_blur
        .as_ref()
        .unwrap()
        .object_id
        .clone();
    s.set_depth_settings(false, 40).unwrap();
    // 撤销应回到强度 50、启用
    s.undo().unwrap();
    let doc = s.document().unwrap();
    let slot = doc.lens_blur.as_ref().unwrap();
    assert!(slot.enabled);
    assert_eq!(slot.strength_percent, 50);
    assert_eq!(slot.object_id, obj_a);
    // 重做回到停用 40
    s.redo().unwrap();
    let redo_doc = s.document().unwrap();
    let slot = redo_doc.lens_blur.as_ref().unwrap();
    assert!(!slot.enabled);
    assert_eq!(slot.strength_percent, 40);
}

#[test]
fn confirmed_depth_resolves_to_lens_plan_step() {
    use lumicraft_service::EditorService;
    use lumicraft_service::depth::DEPTH_RESULT_TYPE;

    let root = dir("resolve");
    let s: EditorService = service(&root, true);
    assert!(s.request_depth().unwrap().provider.contains("synthetic"));
    let confirmed = s.confirm_depth(0.5, 0.5, 60, false).unwrap();
    let doc = s.document().unwrap();
    assert!(doc.lens_blur.as_ref().unwrap().is_effective());

    // 快照随确认文档带出 lens_blur 段；resolve 从档库装配 LensOps。
    // 只解析 lens 段，用最小快照（source 细节不影响 lens 解析）。
    let snapshot = lumicraft_core::ImagingSnapshot {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        source: lumicraft_core::SourceIdentity::new("aa"),
        source_kind: lumicraft_core::SourceKind::Ordinary,
        params: lumicraft_core::ParamSet::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
        curves: lumicraft_core::Curves::default(),
        color_mix: lumicraft_core::ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: doc.lens_blur.clone(),
        raw_develop: None,
        versions: lumicraft_core::ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: s.revision().unwrap(),
    };
    let attachment = s.resolve_lens_attachment(&snapshot).unwrap().unwrap();
    assert_eq!(attachment.ops.focus_depth, confirmed.focus_depth);
    assert_eq!(attachment.ops.strength_percent, 60);
    assert!(!attachment.ops.raster.is_empty());

    // 用与预览请求同一入口编译：plan 含 LensBlur 步骤、身份随焦点/强度变化。
    let plan_b = lumicraft_core::RenderPlan::compile_with_lens_blur(
        &snapshot,
        lumicraft_core::RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&attachment.ops),
    )
    .unwrap();
    assert!(plan_b.steps.contains(&lumicraft_core::PlanStep::LensBlur));

    // 强度归零后 resolve 为 None（合法旁路，不解析对象）。
    s.set_depth_settings(false, 0).unwrap();
    let doc0 = s.document().unwrap();
    let mut snap0 = snapshot;
    snap0.lens_blur = doc0.lens_blur.clone();
    assert!(s.resolve_lens_attachment(&snap0).unwrap().is_none());
    let _ = DEPTH_RESULT_TYPE;
}

#[test]
fn confirmed_depth_exports_with_visible_difference_and_cold_reopen() {
    use lumicraft_service::{ExportSpec, ExportStart, OutputFormat};

    let root = dir("export");
    let s = service(&root, true);
    // 无虚化基线出片
    let base_target = root.join("base.png");
    let snap0 = s.committed().unwrap();
    let start = s
        .submit_export(ExportSpec {
            snapshot: snap0,
            format: OutputFormat::Png,
            target: base_target.clone(),
            encode: None,
        })
        .unwrap();
    let ExportStart::Accepted(task0) = start else {
        panic!("busy")
    };
    s.run_export(task0.id).unwrap();

    // 估计+确认后出片
    s.request_depth().unwrap();
    let conf = s.confirm_depth(0.5, 0.5, 90, false).unwrap();
    let _ = s.flush_saves(std::time::Duration::from_secs(3));
    let target = root.join("blur.png");
    let snap = s.committed().unwrap();
    let start = s
        .submit_export(ExportSpec {
            snapshot: snap,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap();
    let ExportStart::Accepted(task) = start else {
        panic!("busy")
    };
    s.run_export(task.id).unwrap();

    let base = image::open(&base_target).unwrap().to_rgba8();
    let blurred = image::open(&target).unwrap().to_rgba8();
    assert_eq!(base.dimensions(), blurred.dimensions());
    // 虚化后与原图有可区分像素（合成供应者全域深度 0.3/0.8，焦点 0.5 处产生离焦）。
    let mut changed = 0usize;
    for (a, b) in base.pixels().zip(blurred.pixels()) {
        if (0..3).any(|c| a[c].abs_diff(b[c]) >= 2) {
            changed += 1;
        }
    }
    assert!(
        changed > 0,
        "确认虚化后出片应与无虚化基线有区分像素（changed={changed}）"
    );

    // 冷开恢复：无供应者也能按档库确认段出片。
    s.close_archive().unwrap();
    let reopened = service(&root, false);
    assert_eq!(
        reopened
            .document()
            .unwrap()
            .lens_blur
            .as_ref()
            .unwrap()
            .object_id,
        conf.object_id
    );
    let target2 = root.join("blur_reopen.png");
    let snap2 = reopened.committed().unwrap();
    let start = reopened
        .submit_export(ExportSpec {
            snapshot: snap2,
            format: OutputFormat::Png,
            target: target2.clone(),
            encode: None,
        })
        .unwrap();
    let ExportStart::Accepted(task2) = start else {
        panic!("busy")
    };
    reopened.run_export(task2.id).unwrap();
    let reopened_img = image::open(&target2).unwrap().to_rgba8();
    // 冷开出片与确认出片一致（同一深度对象，不重估）。
    let mut max_diff = 0u8;
    for (a, b) in blurred.pixels().zip(reopened_img.pixels()) {
        for c in 0..3 {
            max_diff = max_diff.max(a[c].abs_diff(b[c]));
        }
    }
    assert_eq!(
        max_diff, 0,
        "冷开应复现同一确认深度的成片（maxdiff={max_diff}）"
    );
}

/// 竖图铺边候选：有效带只占整格中段（与真实 518×392 代理一致）。
#[derive(Debug)]
struct LetterboxDepth;
impl DepthProvider for LetterboxDepth {
    fn version(&self) -> String {
        "synthetic.depth.letterbox.r1".into()
    }
    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, ServiceError> {
        let rect = lumicraft_core::CoverageRect {
            x0: 160,
            y0: 0,
            x1: 358,
            y1: DEPTH_H,
        };
        let count = (DEPTH_W * DEPTH_H) as usize;
        let mut depth = vec![0.0f32; count];
        let mut valid = vec![false; count];
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let i = (y * DEPTH_W + x) as usize;
                depth[i] = if x < rect.x0 + rect.width() / 2 {
                    0.2
                } else {
                    0.9
                };
                valid[i] = true;
            }
        }
        Ok(RawDepth {
            depth,
            valid,
            width: DEPTH_W,
            height: DEPTH_H,
            rect,
            p02: 0.2,
            p98: 0.9,
        })
    }
}

#[test]
fn focus_depth_samples_through_letterbox_rect() {
    let root = dir("letterbox");
    let s = EditorService::new();
    s.attach_archive(&root.join("workspace")).unwrap();
    let img = root.join("sample.png");
    source(&img);
    s.open_group(&[img]).unwrap();
    s.set_depth_provider_for_test(Arc::new(LetterboxDepth))
        .unwrap();
    let req = s.request_depth().unwrap();
    assert_eq!(req.reason, "");
    // 原图左侧点 (0.2, 0.5)：带内格 x = 160 + 0.2*198 ≈ 200（左半 0.2）。
    // 按整格归一化会落到铺边（x≈104）而被判无效——这是竖图两侧不可点焦的根因。
    let confirmed = s.confirm_depth(0.2, 0.5, 50, false).unwrap();
    assert!(
        (confirmed.focus_depth - 0.2).abs() < 1e-4,
        "focus_depth 应按带内坐标取样: {}",
        confirmed.focus_depth
    );
    // 右侧点 (0.8, 0.5)：带内格 x = 160 + 0.8*198 ≈ 318（右半 0.9）。
    s.set_depth_provider_for_test(Arc::new(LetterboxDepth))
        .unwrap();
    let req2 = s.request_depth().unwrap();
    assert_eq!(req2.reason, "");
    let confirmed2 = s.confirm_depth(0.8, 0.5, 50, true).unwrap();
    assert!(
        (confirmed2.focus_depth - 0.9).abs() < 1e-4,
        "focus_depth 带内右半应为 0.9: {}",
        confirmed2.focus_depth
    );
}

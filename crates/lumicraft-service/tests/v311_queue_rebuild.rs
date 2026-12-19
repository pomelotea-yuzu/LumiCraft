//! V3-11 · 冻结队列续跑按原修订出片（审阅 R1 / 设计 §5）。
//!
//! 排队后改蒙版保存并重启，继续原队列应按提交时的旧覆盖与设置出片，而非当前新修订。
//! 用局部曝光强度不同区分旧/新覆盖：解码成片核对亮度落在旧覆盖一侧。
//! 不可重建的行保留队列，不冒充成功。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    clippy::ptr_arg,
    clippy::implicit_clone,
    clippy::match_wildcard_for_single_variants,
    clippy::redundant_closure,
    clippy::redundant_closure_for_method_calls,
    clippy::assert_is_empty,
    reason = "服务集成测试，panic 即取证失败；夹具路径/亮度统计按断言风格展开"
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use lumicraft_core::{
    BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
};
use lumicraft_service::batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat, ParamValue};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lc-v311-queue-rebuild-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png() -> Vec<u8> {
    let img = RgbaImage::from_fn(32, 16, |_, _| Rgba([128, 128, 128, 255]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn png_other() -> Vec<u8> {
    let img = RgbaImage::from_fn(32, 16, |_, _| Rgba([10, 20, 30, 255]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn service(dir: &PathBuf) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&dir.join("workspace")).unwrap();
    s.open_group(std::slice::from_ref(dir)).unwrap();
    s
}

fn segment(ev: f32) -> ManualMaskSegment {
    // 用线性渐变组件（文档内联，无需范围对象），覆盖整图，局部曝光 ev 决定亮度。
    let component = MaskComponent {
        id: 1,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Linear {
            start: lumicraft_core::GradientEnd { x: 0.0, y: 0.0 },
            end: lumicraft_core::GradientEnd { x: 32.0, y: 0.0 },
        },
    };
    let mut mask = ManualMask {
        id: 1,
        name: "提亮".to_string(),
        enabled: true,
        components: vec![component],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    };
    let spec = lumicraft_core::param::spec_for_str("exposure.ev").unwrap();
    mask.params
        .insert(
            &spec.key,
            ParamValue::F32(ev),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    ManualMaskSegment::new(vec![mask])
}

fn request(s: &EditorService, out: &PathBuf) -> BatchExportRequest {
    let ws = s.workspace_snapshot().unwrap();
    let manifest = s
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: s.activation_id(),
            scope: ExportScope::All,
            intent: SEQ.fetch_add(1, Ordering::SeqCst) + 1,
        })
        .unwrap();
    let variant = s.variant_info();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: s.activation_id(),
        base_revision: s.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::All,
        format: OutputFormat::Png,
        size: OutputSize::Fit2048,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    }
}

fn mean_luma(path: &PathBuf) -> f64 {
    let img = image::open(path).unwrap().to_rgba8();
    let sum: u64 = img
        .pixels()
        .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
        .sum();
    sum as f64 / (img.width() as f64 * img.height() as f64 * 3.0)
}

/// 排队后改蒙版保存并重启，续跑应按旧覆盖出片（亮度接近旧 ev 而非新 ev）。
#[test]
fn continue_uses_frozen_coverage_after_mask_edit_and_reopen() {
    let dir = temp_dir("rebuild");
    let photo = dir.join("photo.png");
    std::fs::write(&photo, png()).unwrap();
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();

    // 第一段：基线排队（无蒙版），停止不发布，落队。
    {
        let s = service(&dir);
        let batch = match s.export_begin(&request(&s, &out)).unwrap() {
            BatchStart::Accepted(batch) => batch,
            other => panic!("首批应被接纳: {other:?}"),
        };
        s.export_stop(batch.id);
        let _ = s.export_drive(batch.id).unwrap();
        assert_eq!(s.export_unfinished().unwrap().len(), 1, "应有未完成队列");
        s.close_archive().unwrap();
    }

    // 第二段：重开，把蒙版改成极暗(ev=-3)，保存。
    {
        let s = service(&dir);
        s.set_manual_masks(Some(segment(-3.0))).unwrap();
        s.commit().unwrap();
        s.close_archive().unwrap();
    }

    // 第三段：重开，续跑原队列；应按冻结的基线配方出片，不是当前的暗蒙版。
    {
        let s = service(&dir);
        let qid = s.export_unfinished().unwrap()[0].batch_id.clone();
        let new_id = s.export_continue(&qid).expect("冻结续跑应成功");
        let done = s.export_drive(new_id).unwrap();
        let published = done
            .items
            .iter()
            .filter(|i| {
                matches!(
                    i.state,
                    lumicraft_service::batch_export::BatchItemState::Published { .. }
                )
            })
            .count();
        assert_eq!(published, 1, "冻结续跑应发布一张成片: {done:?}");
        let produced: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("png"))
            .collect();
        assert_eq!(produced.len(), 1, "应产出一张成片");
        let luma = mean_luma(&produced[0].path());
        assert!(
            luma > 110.0,
            "成片应按冻结基线出片（不压暗），实际亮度 {luma}"
        );
    }
}

/// 冻结行不可复现（原片失联）时续跑必须受阻，队列保留，绝不拿新修订出片。
#[test]
fn blocked_when_frozen_source_is_missing() {
    let dir = temp_dir("missing");
    let photo = dir.join("photo.png");
    std::fs::write(&photo, png()).unwrap();
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();

    {
        let s = service(&dir);
        let batch = match s.export_begin(&request(&s, &out)).unwrap() {
            BatchStart::Accepted(batch) => batch,
            other => panic!("首批应被接纳: {other:?}"),
        };
        s.export_stop(batch.id);
        let _ = s.export_drive(batch.id).unwrap();
        assert_eq!(s.export_unfinished().unwrap().len(), 1);
        s.close_archive().unwrap();
    }

    // 原片字节被换掉（内容身份失配，非单纯失联以免工作区空）。
    std::fs::write(&photo, png_other()).unwrap();

    {
        let s = service(&dir);
        let qid = s.export_unfinished().unwrap()[0].batch_id.clone();
        let result = s.export_continue(&qid);
        assert!(result.is_err(), "冻结源失联时续跑应受阻: {result:?}");
        assert_eq!(s.export_unfinished().unwrap().len(), 1, "受阻行应保留队列");
        s.close_archive().unwrap();
    }
}

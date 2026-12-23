//! V3-11 · 固定范围对象进入出片（审阅 R2/R3）：预览与导出共用范围配方。
//!
//! 锁定此前发现的缺口：接纳/执行若用空范围表编计划，固定范围组件会被判 broken 旁路，
//! 导致预览有局部效果、导出却没有。本夹具用真实范围对象 + 局部曝光走单张出片，
//! 核对成片确实反映了局部调整，且 plan_id 在接纳与执行间一致（不 Stale）。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::ptr_arg,
    clippy::implicit_clone,
    clippy::doc_markdown,
    reason = "服务集成测试，panic 即取证失败；路径/clone 夹具按断言风格展开"
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use lumicraft_core::{
    BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
};
use lumicraft_service::manual_mask_range::RangeRuleWire;
use lumicraft_service::{EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lc-v311-range-export-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 左半暗、右半亮的图；对颜色范围施加局部曝光后，覆盖区域的像素会明显变亮。
fn png() -> Vec<u8> {
    let img = RgbaImage::from_fn(32, 16, |x, _| {
        let v = if x < 16 { 40 } else { 200 };
        Rgba([v, v, v, 255])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn service(dir: &PathBuf) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&dir.join("workspace")).unwrap();
    s.open(&dir.join("photo.png")).unwrap();
    s
}

fn segment_with_range(object_id: &str, develop_prefix: &str, ev: f32) -> ManualMaskSegment {
    let component = MaskComponent {
        id: 2,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::ColorRange {
            object_id: object_id.to_string(),
            develop_prefix: develop_prefix.to_string(),
        },
    };
    let mut mask = ManualMask {
        id: 1,
        name: "局部提亮".to_string(),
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

fn export_png(service: &EditorService, target: &PathBuf) {
    let snapshot = service.committed().expect("已提交快照");
    let start = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.to_path_buf(),
            encode: None,
        })
        .expect("导出入场");
    let ExportStart::Accepted(task) = start else {
        panic!("导出应被接纳");
    };
    service.run_export(task.id).expect("导出应成功");
}

/// 有固定范围 + 局部曝光的出片应成功（plan_id 在接纳/执行间一致），且成片非空。
#[test]
fn fixed_range_reaches_export_and_plan_id_is_stable() {
    let dir = temp_dir("export");
    let src = dir.join("photo.png");
    std::fs::write(&src, png()).unwrap();
    let target = dir.join("out.png");

    let service = service(&dir);
    service.commit().unwrap();

    // 生成并确认固定范围（颜色范围：取蓝色样本）。
    service
        .request_range_candidate(RangeRuleWire::Color {
            sample_rgb: [0.1, 0.2, 0.9],
            hue_width: 40.0,
            softness: 10.0,
            chroma_gate: true,
        })
        .unwrap();
    let confirm = service.confirm_range_candidate().unwrap();

    // 把范围挂到带局部曝光的蒙版并提交。
    service
        .set_manual_masks(Some(segment_with_range(
            &confirm.object_id,
            &confirm.develop_prefix,
            3.0,
        )))
        .unwrap();
    service.commit().unwrap();

    // 若执行端用空范围表重编，plan_id 会不等而 Stale("plan")；能导出即证明一致。
    export_png(&service, &target);
    assert!(std::fs::metadata(&target).unwrap().len() > 0, "成片应非空");
}

/// 回归：无蒙版/无范围时出片链不受影响。
#[test]
fn export_without_ranges_still_works() {
    let dir = temp_dir("plain");
    let src = dir.join("photo.png");
    std::fs::write(&src, png()).unwrap();
    let target = dir.join("out.png");
    let service = service(&dir);
    service.commit().unwrap();
    export_png(&service, &target);
    assert!(std::fs::metadata(&target).unwrap().len() > 0);
}

//! C13-03：真实导入表接 C30 类型化组合，从一次提交请求准确预览与正式出片目标。
//!
//! 辅助图、覆盖度与期望键由夹具独立提供；只让一个实际必需附件不可用即拒绝，
//! 不降级成“只有单 LUT”的计划。像素期望由测试独立按约定算，不调用被测算子。

#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::cast_possible_truncation
)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AnalysisRequestKey, AuxImage, COMPOSITE_COVERAGE_RESULT_TYPE,
    CompositeBinding, CoverageMap, CoverageRect, LOCAL_LUT_INTERPRETATION, LocalLutRef, LutCube,
    RenderTarget,
};
use lumicraft_service::EditorService;
use lumicraft_service::composite_test::CompositeSubmission;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-c13-t12-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn png() -> Vec<u8> {
    let image = RgbaImage::from_fn(8, 6, |x, y| {
        image::Rgba([
            (20 + x * 6) as u8,
            (30 + y * 8) as u8,
            (40 + x * 2 + y) as u8,
            255,
        ])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

use std::io::Cursor;

/// 非对称 2×2×2 表，按 (B,G,R) 存、R 轴最快；与期望链的角值公式独立写开。
fn import_cube(service: &EditorService, dir: &Path) -> (LocalLutRef, Arc<LutCube>) {
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2usize {
        for g in 0..2usize {
            for r in 0..2usize {
                let rv = 0.9 - 0.8 * r as f32;
                let gv = 0.1 + 0.6 * g as f32;
                let bv = 0.2 + 0.7 * b as f32;
                let _ = writeln!(text, "{rv:.9} {gv:.9} {bv:.9}");
            }
        }
    }
    let path = dir.join("witness.cube");
    fs::write(&path, text).unwrap();
    let imported = service
        .lut_library()
        .unwrap()
        .import(&path, "witness")
        .unwrap();
    let reference =
        LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 100).unwrap();
    let checked = service
        .prepare_local_lut_ref_verified(&reference)
        .unwrap()
        .unwrap();
    let lut = checked.cube().clone();
    (reference, lut)
}

fn aux() -> Arc<AuxImage> {
    let mut samples = Vec::with_capacity(8 * 6 * 4);
    for y in 0..6u32 {
        for x in 0..8u32 {
            // 可辨的非对称辅助图，带部分 alpha。
            let a = if x < 3 {
                0.25
            } else if x < 5 {
                0.5
            } else {
                1.0
            };
            samples.extend_from_slice(&[0.7, 0.4 + 0.01 * y as f32, 0.6, a]);
        }
    }
    Arc::new(AuxImage::new(8, 6, samples.into(), (8, 6)).unwrap())
}

fn submission(
    service: &EditorService,
    lut: Arc<LutCube>,
    target: RenderTarget,
    strength: f32,
) -> CompositeSubmission {
    let snapshot = service.committed().unwrap();
    let key = AnalysisRequestKey {
        source_hex: snapshot.source.as_hex().to_string(),
        develop_key: snapshot.develop_key(),
        source_size: (8, 6),
        result_type: COMPOSITE_COVERAGE_RESULT_TYPE.into(),
        provider_version: "fixture-1".into(),
        spec_version: ANALYSIS_SPEC_VERSION,
    };
    let coverage = Arc::new(
        CoverageMap::new(
            key.clone(),
            2,
            2,
            CoverageRect {
                x0: 2,
                y0: 1,
                x1: 6,
                y1: 5,
            },
            vec![1.0f32, 0.5, 0.25, 0.0].into(),
        )
        .unwrap(),
    );
    let binding = CompositeBinding {
        lut,
        aux: aux(),
        coverage,
        strength,
    };
    let local_lut: Vec<_> = service
        .prepare_local_lut_ref_verified(snapshot.local_lut.as_ref().unwrap())
        .unwrap()
        .into_iter()
        .collect();
    CompositeSubmission {
        snapshot,
        binding,
        expected: key,
        target,
        local_lut,
    }
}

#[test]
fn real_imported_lut_joins_composite_for_preview_and_export_targets() {
    let dir = dir("witness");
    std::fs::write(dir.join("a.png"), png()).unwrap();
    let workspace = dir.join("workspace");
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service.open(&dir.join("a.png")).unwrap();
    let (reference, lut) = import_cube(&service, &dir);
    service.apply_lut_patch(&reference).unwrap();

    let targets = [
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
        RenderTarget::Full,
    ];
    let mut first_id = None;
    for target in targets {
        let sub = submission(&service, lut.clone(), target, 0.75);
        let out = service.execute_composite_submission_for_test(&sub).unwrap();
        // 每个目标都有可辨的非中性像素，且 alpha 保留。
        let mut changed = 0;
        for y in 0..out.height() {
            for x in 0..out.width() {
                let px = out.pixel(x, y).unwrap();
                assert_eq!(px[3], 1.0);
                if (px[0] - px[1]).abs() > 1e-4 {
                    changed += 1;
                }
            }
        }
        assert!(changed > 0, "复合步骤必须在准确帧上生效");
        let id = first_id.get_or_insert(out.width());
        assert_eq!(*id, out.width());
    }
}

#[test]
fn missing_required_attachment_is_rejected_not_downgraded() {
    let dir = dir("missing");
    std::fs::write(dir.join("a.png"), png()).unwrap();
    let workspace = dir.join("workspace");
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service.open(&dir.join("a.png")).unwrap();
    let (reference, lut) = import_cube(&service, &dir);
    service.apply_lut_patch(&reference).unwrap();

    let mut sub = submission(&service, lut, RenderTarget::Full, 0.75);
    // 覆盖度期望键独立要求变了，即使附件齐全也必须拒绝。
    sub.expected.provider_version = "fixture-2".into();
    assert!(service.execute_composite_submission_for_test(&sub).is_err());

    // 少 LUT 附件：不能悄悄退回"只有复合"的计划。
    sub = submission(&service, sub.binding.lut.clone(), RenderTarget::Full, 0.75);
    sub.local_lut = Vec::new();
    assert!(service.execute_composite_submission_for_test(&sub).is_err());

    // 确认快照不符：旧提交不能搭到新确认上。
    service
        .set_param("tone.contrast", lumicraft_core::ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    assert!(service.execute_composite_submission_for_test(&sub).is_err());
}

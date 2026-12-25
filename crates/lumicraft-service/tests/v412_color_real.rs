//! V4-12/6 · 真 RAW / 同拍 JPEG 的基础光色、曲线、分色混合与分级实测。
//!
//! 依赖本机样片（`datasets/proto-photos/_DSC3073.*`、`_DSC6640.*`），标 `#[ignore]`：
//! `cargo test -p lumicraft-service --test v412_color_real -- --ignored --nocapture`

#![cfg(target_os = "macos")]
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_range_loop,
    clippy::chunks_exact_to_as_chunks,
    reason = "真实样片核对：区域坐标、代表档位与逐像素比较是判据"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{
    BandAdjust, ColorGrading, CurveChannel, CurveInterpolation, CurvePoint, GradeBand, HueBand,
    LightColorSegment, ParamValue, RenderTarget, ToneCurve,
};
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision,
    PreviewFrame, ServiceError, ViewportSignature,
};

static INTENT: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn sample(name: &str) -> PathBuf {
    repo_root().join("datasets/proto-photos").join(name)
}

fn sample_raw(name: &str) -> PathBuf {
    repo_root().join("datasets/raw-samples").join(name)
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 1600,
        height: 1200,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn run_large(f: fn()) {
    // debug 测试线程默认栈较小，而场景同时持有预览帧与快照；显式栈运行同一套调用。
    std::thread::Builder::new()
        .name("v412-color".to_string())
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

fn tile(service: &EditorService, x: u32, y: u32, width: u32, height: u32) -> PreviewFrame {
    let seq = INTENT.fetch_add(1, Ordering::SeqCst);
    let published = service.publish_viewport(seq, viewport()).unwrap();
    let decision = service
        .request_preview_published(
            seq,
            published,
            RenderTarget::Region(lumicraft_core::PixelRegion {
                x,
                y,
                width,
                height,
            }),
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).unwrap()
}

struct Diff {
    changed: usize,
    max_delta: i32,
    mean_abs: f64,
}

fn diff(a: &PreviewFrame, b: &PreviewFrame) -> Diff {
    assert_eq!(a.pixels.rgba.len(), b.pixels.rgba.len());
    let mut changed = 0usize;
    let mut max_delta = 0i32;
    let mut sum = 0f64;
    for (pa, pb) in a
        .pixels
        .rgba
        .chunks_exact(4)
        .zip(b.pixels.rgba.chunks_exact(4))
    {
        let mut pixel_changed = false;
        for channel in 0..4 {
            let delta = (i32::from(pa[channel]) - i32::from(pb[channel])).abs();
            if delta > 0 {
                pixel_changed = true;
            }
            max_delta = max_delta.max(delta);
            sum += f64::from(delta);
        }
        if pixel_changed {
            changed += 1;
        }
    }
    Diff {
        changed,
        max_delta,
        mean_abs: sum / a.pixels.rgba.len() as f64,
    }
}

fn set_param(service: &EditorService, key: &str, value: f32) {
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Global {
                key: key.into(),
                value: ParamValue::F32(value),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.commit().unwrap();
}

fn apply_patch(service: &EditorService, patch: EditPatch) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, &[patch]).unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.commit().unwrap();
}

fn open(path: &Path) -> EditorService {
    let service = EditorService::new();
    service.open(path).expect("打开样片");
    service.commit().expect("提交基线");
    service
}

/// 十四项中除饱和度/自然饱和度外的代表项（在 `_DSC3073` 对）。
const BASE_KEYS: [(&str, f32, &str); 12] = [
    ("exposure.ev", 0.5, "detail"),
    ("color.temperature", 0.5, "detail"),
    ("color.tint", 0.4, "detail"),
    ("tone.brightness", 0.5, "detail"),
    ("tone.highlights", -0.6, "highlight"),
    ("tone.shadows", 0.6, "dark"),
    ("tone.whites", -0.6, "highlight"),
    ("tone.blacks", 0.6, "dark"),
    ("tone.contrast", 0.5, "detail"),
    ("detail.texture", 0.6, "detail"),
    ("detail.clarity", 0.6, "detail"),
    ("detail.dehaze", 0.5, "highlight"),
];

/// 检查一端（RAW 或同拍 JPEG）：逐项代表值改变目标区域且复位回基线，记录弱变化。
fn check_base_matrix(path: &Path, label: &str) {
    let service = open(path);
    let regions = [
        ("highlight", (2680u32, 520u32, 240u32, 180u32)),
        ("dark", (1200u32, 1900u32, 200u32, 160u32)),
        ("detail", (1700u32, 1200u32, 240u32, 180u32)),
    ];
    let bases: Vec<(&str, PreviewFrame)> = regions
        .iter()
        .map(|(name, r)| (*name, tile(&service, r.0, r.1, r.2, r.3)))
        .collect();
    let find = |name: &str| -> (&PreviewFrame, (u32, u32, u32, u32)) {
        let base = bases.iter().find(|(n, _)| *n == name).unwrap();
        let region = regions.iter().find(|(n, _)| *n == name).unwrap().1;
        (&base.1, region)
    };
    let revision_before = service.revision().unwrap_or(0);

    for (key, value, region_name) in BASE_KEYS {
        let (base, region) = find(region_name);
        let before_rev = service.revision().unwrap_or(0);
        set_param(&service, key, value);
        let revision = service.revision().unwrap_or(0);
        assert!(revision > before_rev, "{label} {key} 确认应推进修订");
        let stored = service
            .document()
            .unwrap()
            .global
            .iter()
            .find(|(name, _)| *name == key)
            .and_then(|(_, value)| value.as_f32())
            .unwrap_or(0.0);
        assert!((stored - value).abs() < 1e-6, "{label} {key} 文档回显");
        let after = tile(&service, region.0, region.1, region.2, region.3);
        let d = diff(base, &after);
        println!(
            "{label} {key}={value} region={region_name}: changed={} max={} mean={:.3}",
            d.changed, d.max_delta, d.mean_abs
        );
        assert!(
            d.changed > 0,
            "{label} {key}={value} 应在 {region_name} 区域产生可见变化（未生效或区域不适用）"
        );
        // 复位中性：画面回到基线。
        set_param(&service, key, 0.0);
        let reset = tile(&service, region.0, region.1, region.2, region.3);
        assert_eq!(
            diff(base, &reset).changed,
            0,
            "{label} {key} 复位中性回到基线"
        );
    }
    assert!(service.revision().unwrap_or(0) > revision_before);

    // 白色色阶：中间档与两端，亮部目标区对比暗部对照区。
    let (highlight_base, highlight) = find("highlight");
    let (dark_base, dark) = find("dark");
    for value in [-0.8_f32, 0.4, 0.8] {
        set_param(&service, "tone.whites", value);
        let h = diff(
            highlight_base,
            &tile(&service, highlight.0, highlight.1, highlight.2, highlight.3),
        );
        let d = diff(dark_base, &tile(&service, dark.0, dark.1, dark.2, dark.3));
        println!(
            "{label} tone.whites={value}: highlight changed={} mean={:.3}; dark changed={} mean={:.3}",
            h.changed, h.mean_abs, d.changed, d.mean_abs
        );
        assert!(h.changed > 0, "{label} 白色色阶 {value} 应影响亮部区域");
        assert!(
            h.mean_abs > d.mean_abs,
            "{label} 白色色阶 {value} 应主要作用于亮部（对比暗部对照区）"
        );
        set_param(&service, "tone.whites", 0.0);
    }

    // 曲线（平滑 RGB）：抬中间调并检查复位；每次换通道/清除都回基线。
    let smooth = ToneCurve {
        interpolation: CurveInterpolation::Smooth,
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2600 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    let (detail_base, detail) = find("detail");
    apply_patch(
        &service,
        EditPatch::Curve {
            channel: CurveChannel::Rgb,
            curve: Some(smooth.clone()),
        },
    );
    let curved = tile(&service, detail.0, detail.1, detail.2, detail.3);
    let curve_diff = diff(detail_base, &curved);
    println!(
        "{label} smooth RGB curve: changed={} max={} mean={:.3}",
        curve_diff.changed, curve_diff.max_delta, curve_diff.mean_abs
    );
    assert!(curve_diff.changed > 0, "{label} 平滑曲线应改变画面");
    apply_patch(
        &service,
        EditPatch::Curve {
            channel: CurveChannel::Rgb,
            curve: None,
        },
    );
    let cleared = tile(&service, detail.0, detail.1, detail.2, detail.3);
    assert_eq!(
        diff(detail_base, &cleared).changed,
        0,
        "{label} 清除曲线回到基线"
    );

    // 分级阴影染色：暗部变化并复位。
    let grading = LightColorSegment {
        grading: Some(ColorGrading {
            shadows: GradeBand {
                hue_shift: 30,
                saturation: 45,
                lightness: 0,
            },
            ..ColorGrading::default()
        }),
        ..LightColorSegment::default()
    };
    apply_patch(&service, EditPatch::LightColor(Some(grading)));
    let graded = tile(&service, dark.0, dark.1, dark.2, dark.3);
    let grading_diff = diff(dark_base, &graded);
    println!(
        "{label} grading shadows: changed={} max={} mean={:.3}",
        grading_diff.changed, grading_diff.max_delta, grading_diff.mean_abs
    );
    assert!(grading_diff.changed > 0, "{label} 分级阴影染色应改变暗部");
    apply_patch(&service, EditPatch::LightColor(None));
    let grading_reset = tile(&service, dark.0, dark.1, dark.2, dark.3);
    assert_eq!(
        diff(dark_base, &grading_reset).changed,
        0,
        "{label} 清除分级回到基线"
    );

    // 迟到请求：提交新参数后带旧编辑代次的预览请求被服务拒绝。
    let current = service.composition(&Observation::After).unwrap();
    let old_composition = current.composition_id.clone();
    let old_edit_generation = current.edit_generation;
    set_param(&service, "exposure.ev", 0.25);
    let published = service
        .publish_viewport(INTENT.fetch_add(1, Ordering::SeqCst), viewport())
        .unwrap();
    let stale = service.request_preview_composed_scoped(
        INTENT.fetch_add(1, Ordering::SeqCst),
        published,
        RenderTarget::Region(lumicraft_core::PixelRegion {
            x: detail.0,
            y: detail.1,
            width: detail.2,
            height: detail.3,
        }),
        Observation::After,
        &old_composition,
        old_edit_generation,
        None,
    );
    match stale {
        Err(ServiceError::Stale("composition")) => {}
        other => panic!("{label} 旧编辑代次应被拒绝，实际 {other:?}"),
    }
}

/// `_DSC6640` 对：自然饱和度与饱和度在红色车身与灰色赛道对照区。
fn check_vibrance_and_saturation(path: &Path, label: &str) {
    let service = open(path);
    let red = (2400u32, 1700u32, 360u32, 220u32);
    let gray = (3100u32, 2300u32, 260u32, 180u32);
    let red_base = tile(&service, red.0, red.1, red.2, red.3);
    let gray_base = tile(&service, gray.0, gray.1, gray.2, gray.3);

    for value in [-0.8_f32, 0.4, 0.8] {
        set_param(&service, "color.vibrance", value);
        let red_diff = diff(&red_base, &tile(&service, red.0, red.1, red.2, red.3));
        let gray_diff = diff(&gray_base, &tile(&service, gray.0, gray.1, gray.2, gray.3));
        println!(
            "{label} color.vibrance={value}: red changed={} mean={:.3}; gray changed={} mean={:.3}",
            red_diff.changed, red_diff.mean_abs, gray_diff.changed, gray_diff.mean_abs
        );
        assert!(
            red_diff.changed > 0,
            "{label} 自然饱和度 {value} 应影响红色车身"
        );
        assert!(
            red_diff.mean_abs > gray_diff.mean_abs,
            "{label} 自然饱和度 {value} 应主要作用于有色区域（灰色对照区变化更小）"
        );
        set_param(&service, "color.vibrance", 0.0);
    }

    set_param(&service, "color.saturation", 0.6);
    let saturated = diff(&red_base, &tile(&service, red.0, red.1, red.2, red.3));
    println!(
        "{label} color.saturation=0.6: red changed={} max={} mean={:.3}",
        saturated.changed, saturated.max_delta, saturated.mean_abs
    );
    assert!(saturated.changed > 0, "{label} 饱和度应影响红色车身");
    set_param(&service, "color.saturation", 0.0);
    assert_eq!(
        diff(&red_base, &tile(&service, red.0, red.1, red.2, red.3)).changed,
        0,
        "{label} 饱和度复位回到基线"
    );

    // 分色混合：红色域加饱和改变红色车身，复位回基线。
    apply_patch(
        &service,
        EditPatch::ColorBand {
            band: HueBand::Red,
            adjust: BandAdjust {
                hue_shift: 0,
                saturation: 60,
                lightness: 0,
            },
        },
    );
    let mixed = diff(&red_base, &tile(&service, red.0, red.1, red.2, red.3));
    println!(
        "{label} color mix red +60 sat: changed={} max={} mean={:.3}",
        mixed.changed, mixed.max_delta, mixed.mean_abs
    );
    assert!(mixed.changed > 0, "{label} 分色混合应作用于红色域");
    apply_patch(
        &service,
        EditPatch::ColorBand {
            band: HueBand::Red,
            adjust: BandAdjust::NEUTRAL,
        },
    );
    assert_eq!(
        diff(&red_base, &tile(&service, red.0, red.1, red.2, red.3)).changed,
        0,
        "{label} 分色归零回到基线"
    );
}

#[test]
#[ignore = "需要本机 RAW 与同拍 JPEG 样片（datasets/proto-photos/_DSC3073.*、_DSC6640.*）"]
fn real_basic_color_matrix_raw_and_jpeg() {
    run_large(real_color_scenario);
}

fn real_color_scenario() {
    check_base_matrix(&sample("_DSC3073.JPG"), "JPEG");
    check_base_matrix(&sample("_DSC3073.NEF"), "RAW");
    check_vibrance_and_saturation(&sample("_DSC6640.JPG"), "JPEG");
    check_vibrance_and_saturation(&sample_raw("_DSC6640.NEF"), "RAW");
}

#[test]
#[ignore = "需要本机 RAW 与同拍 JPEG 样片（datasets/proto-photos/_DSC3073.*）"]
fn real_color_save_reopen_and_export_readback() {
    run_large(reopen_scenario);
}

fn reopen_scenario() {
    let dir = std::env::temp_dir().join(format!("lumicraft-v412-color-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, label) in [("_DSC3073.NEF", "RAW"), ("_DSC3073.JPG", "JPEG")] {
        let path = sample(name);
        let data = dir.join(format!("data-{label}"));
        let region = (2680u32, 520u32, 240u32, 180u32);
        let smooth = ToneCurve {
            interpolation: CurveInterpolation::Smooth,
            points: vec![
                CurvePoint { x: 0, y: 0 },
                CurvePoint { x: 2048, y: 2500 },
                CurvePoint { x: 4096, y: 4096 },
            ],
        };
        let service = EditorService::new();
        service.attach_archive(&data).unwrap();
        service.open(&path).unwrap();
        service.commit().unwrap();
        set_param(&service, "tone.whites", 0.5);
        apply_patch(
            &service,
            EditPatch::Curve {
                channel: CurveChannel::Rgb,
                curve: Some(smooth.clone()),
            },
        );
        set_param(&service, "detail.clarity", 0.4);
        let confirmed = service.committed().unwrap();
        let before_close = tile(&service, region.0, region.1, region.2, region.3);
        let before_revision = service.revision().unwrap();
        let flush = service.flush_saves(Duration::from_secs(5));
        println!("{label} flush={flush:?} revision={before_revision}");
        assert_eq!(
            flush,
            lumicraft_service::SaveState::Saved {
                revision: before_revision
            }
        );
        service.close_archive().unwrap();
        drop(service);

        let reopened = EditorService::new();
        reopened.attach_archive(&data).unwrap();
        reopened.open(&path).unwrap();
        assert_eq!(
            reopened.archive_note(),
            Some(lumicraft_service::ArchiveNote::Restored {
                revision: before_revision
            }),
            "{label} 重开应恢复"
        );
        let after_doc = reopened.document().unwrap();
        assert_eq!(
            after_doc
                .global
                .iter()
                .find(|(k, _)| *k == "tone.whites")
                .and_then(|(_, v)| v.as_f32()),
            Some(0.5),
            "{label} 白色色阶重开保持"
        );
        assert_eq!(
            after_doc.curves.rgb.as_ref().map(|c| &c.points),
            Some(&smooth.points),
            "{label} 曲线重开保持"
        );
        let after_reopen = tile(&reopened, region.0, region.1, region.2, region.3);
        assert_eq!(
            diff(&before_close, &after_reopen).changed,
            0,
            "{label} 重开后同区域画面一致"
        );

        // 文件回读：按确认修订实际导出 PNG，区域像素与 100% 取片逐像素一致。
        let out = dir.join(format!("{label}.png"));
        let task = match reopened
            .submit_export(ExportSpec {
                snapshot: confirmed,
                format: OutputFormat::Png,
                target: out.clone(),
                encode: None,
            })
            .unwrap()
        {
            ExportStart::Accepted(task) => task,
            ExportStart::Busy => panic!("不该忙"),
        };
        reopened.run_export(task.id).expect("导出应成功");
        let decoded = image::open(&out).unwrap().to_rgba8();
        let mut worst = 0i32;
        for py in 0..region.3 {
            for px in 0..region.2 {
                let ti = ((py * region.2 + px) * 4) as usize;
                let src = decoded.get_pixel(region.0 + px, region.1 + py).0;
                for channel in 0..4 {
                    let delta = (i32::from(after_reopen.pixels.rgba[ti + channel])
                        - i32::from(src[channel]))
                    .abs();
                    worst = worst.max(delta);
                }
            }
        }
        println!("{label} export readback worst delta={worst}");
        assert_eq!(worst, 0, "{label} 成片回读应与 100% 取片一致");
        reopened.close_archive().unwrap();
        drop(reopened);
    }
    std::fs::remove_dir_all(&dir).ok();
}

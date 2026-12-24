//! T11：带值计划在服务上的共享目标执行。
//!
//! 两轮证据：
//! 1. 最小检查点：EV＋色温（RAW 另加色调）在普通图／RAW 上，100% 取片、全尺寸帧与
//!    确认导出逐通道相同，供 T20 真 GUI 对接；
//! 2. 点算子完成后：全组点调色、现有裁剪与局部、DPR、Fit 与中性兼容。
//!
//! 比较对象是服务返回的绘制前 `PreviewFrame.pixels` 与独立解码的导出 PNG，不用截图。
//! 真实 RAW 用例默认 `#[ignore]`：样片不入库，本机用 `C05_RAW` 或 datasets 下的原片。

#![allow(clippy::cast_possible_truncation)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    BandAdjust, CropRect, CurveChannel, CurvePoint, Extent, FrameGeometry, Framing, GradientEnd,
    HueBand, LocalRegion, PixelRegion, RenderPlan, RenderTarget, ToneCurve, fit_crop,
};
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue, PreviewDecision,
    PreviewEvent, ViewportSignature,
};

#[path = "support/ramp.rs"]
mod ramp;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// EV＋色温＋色调之外的已实现点调色组（11 项，质感三项待 T13）。
const POINT_GROUP: [(&str, f64); 11] = [
    ("exposure.ev", 0.4),
    ("color.temperature", 0.25),
    ("color.tint", -0.15),
    ("tone.brightness", 0.3),
    ("tone.highlights", -0.2),
    ("tone.shadows", 0.25),
    ("tone.whites", 0.15),
    ("tone.blacks", -0.1),
    ("tone.contrast", 0.35),
    ("color.vibrance", 0.4),
    ("color.saturation", -0.2),
];

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("lumicraft-shared-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport(dpr_milli: u32) -> ViewportSignature {
    ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli,
        pan_x: 0,
        pan_y: 0,
    }
}

fn set_params(service: &EditorService, pairs: &[(&str, f64)]) {
    for (key, value) in pairs {
        service
            .set_param(key, ParamValue::F32(*value as f32))
            .unwrap_or_else(|e| panic!("参数 {key} 应被接纳: {e}"));
    }
}

/// 请求并执行一张预览票，取回绘制前 RGBA8。
fn capture(
    service: &EditorService,
    seq: u64,
    viewport: ViewportSignature,
    target: RenderTarget,
) -> lumicraft_io::Srgb8 {
    let decision = service
        .request_preview(seq, viewport, target)
        .expect("请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("执行应成功");
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "同一上下文的帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels
}

fn export_png(service: &EditorService, target: &Path) -> image::RgbaImage {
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
        panic!("首个导出必须接纳");
    };
    service.run_export(task.id).expect("导出应成功");
    image::open(target).expect("独立解码成片").to_rgba8()
}

/// 全尺寸帧与独立解码的成片必须逐字节相同。
fn assert_full_matches_export(full: &lumicraft_io::Srgb8, decoded: &image::RgbaImage) {
    assert_eq!(
        (decoded.width(), decoded.height()),
        (full.width, full.height),
        "成片尺寸必须等于全尺寸帧"
    );
    assert_eq!(
        decoded.as_raw(),
        &full.rgba,
        "全尺寸预览与确认导出必须逐字节相同"
    );
}

/// 100% 取片必须与全尺寸帧、独立解码成片的同一区域逐通道相同。
fn assert_region_matches(
    full: &lumicraft_io::Srgb8,
    decoded: &image::RgbaImage,
    region: PixelRegion,
    tile: &lumicraft_io::Srgb8,
) {
    assert_eq!((tile.width, tile.height), (region.width, region.height));
    for py in 0..region.height {
        for px in 0..region.width {
            let tile_index = ((py * region.width + px) * 4) as usize;
            let full_index = (((region.y + py) * full.width + region.x + px) * 4) as usize;
            let png = decoded.get_pixel(region.x + px, region.y + py).0;
            for (channel, expected) in png.iter().enumerate() {
                assert_eq!(
                    tile.rgba[tile_index + channel],
                    full.rgba[full_index + channel],
                    "Region vs Full 差在 ({px},{py}) ch{channel}"
                );
                assert_eq!(
                    full.rgba[full_index + channel],
                    *expected,
                    "Full vs 成片差在 ({px},{py}) ch{channel}"
                );
            }
        }
    }
}

fn open_ramp(dir: &Path, width: u32, height: u32) -> EditorService {
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(width, height, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    service
}

#[test]
fn ordinary_ev_and_temperature_match_region_full_and_export() {
    let dir = workdir("ordinary");
    let service = open_ramp(&dir, 64, 48);
    set_params(
        &service,
        &[("exposure.ev", 0.5), ("color.temperature", 0.3)],
    );
    let committed = service.commit().unwrap();

    let full = capture(&service, 1, viewport(2000), RenderTarget::Full);
    assert_eq!((full.width, full.height), (64, 48));
    let decoded = export_png(&service, &dir.join("full.png"));
    assert_full_matches_export(&full, &decoded);

    let region = PixelRegion {
        x: 17,
        y: 11,
        width: 24,
        height: 16,
    };
    let tile = capture(&service, 2, viewport(2000), RenderTarget::Region(region));
    assert_region_matches(&full, &decoded, region, &tile);

    let plan = RenderPlan::compile(&committed, RenderTarget::Full).unwrap();
    println!(
        "T11 checkpoint ordinary revision={} plan={} stages={:?} pixel0={:?}",
        committed.revision,
        plan.plan_id,
        plan.stages(),
        &full.rgba[..4]
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn point_group_matches_region_full_and_export_in_design_order() {
    let dir = workdir("group");
    let service = open_ramp(&dir, 64, 48);
    set_params(&service, &POINT_GROUP);
    let committed = service.commit().unwrap();
    let plan = RenderPlan::compile(&committed, RenderTarget::Full).unwrap();
    assert_eq!(
        plan.stages(),
        vec![
            "io.normalize",
            "working.linear_gain",
            "working.white_balance",
            "working.light",
            "working.contrast",
            "working.vibrance",
            "working.saturation"
        ],
        "计划必须按设计次序携带全部带值步骤"
    );

    let full = capture(&service, 1, viewport(2000), RenderTarget::Full);
    let decoded = export_png(&service, &dir.join("group.png"));
    assert_full_matches_export(&full, &decoded);
    let region = PixelRegion {
        x: 21,
        y: 9,
        width: 27,
        height: 19,
    };
    let tile = capture(&service, 2, viewport(2000), RenderTarget::Region(region));
    assert_region_matches(&full, &decoded, region, &tile);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn crop_and_local_carry_point_group_through_targets() {
    let dir = workdir("crop");
    let service = open_ramp(&dir, 64, 48);
    set_params(
        &service,
        &[
            ("exposure.ev", 0.3),
            ("color.temperature", 0.2),
            ("tone.contrast", 0.3),
            ("color.vibrance", 0.4),
        ],
    );
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                EditPatch::Crop(Some(lumicraft_core::CropRect {
                    x: 9,
                    y: 4,
                    width: 40,
                    height: 28,
                })),
                EditPatch::LocalRegion(LocalRegion::linear(
                    1,
                    lumicraft_core::GradientEnd { x: 2.0, y: 1.0 },
                    lumicraft_core::GradientEnd { x: 34.0, y: 20.0 },
                    -0.8,
                )),
            ],
        )
        .unwrap();
    service.draft_commit(gesture).unwrap();

    let full = capture(&service, 1, viewport(2000), RenderTarget::Full);
    assert_eq!((full.width, full.height), (40, 28), "全尺寸 = 裁后尺寸");
    let decoded = export_png(&service, &dir.join("crop.png"));
    assert_full_matches_export(&full, &decoded);
    let region = PixelRegion {
        x: 8,
        y: 6,
        width: 20,
        height: 14,
    };
    let tile = capture(&service, 2, viewport(2000), RenderTarget::Region(region));
    assert_region_matches(&full, &decoded, region, &tile);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn dpr_is_diagnostic_and_does_not_change_target_pixels() {
    let dir = workdir("dpr");
    let service = open_ramp(&dir, 64, 48);
    set_params(
        &service,
        &[("exposure.ev", 0.4), ("color.temperature", 0.25)],
    );
    service.commit().unwrap();
    let region = PixelRegion {
        x: 8,
        y: 8,
        width: 16,
        height: 12,
    };
    let high = capture(&service, 1, viewport(2000), RenderTarget::Region(region));
    let snapshot = service.committed().unwrap();
    let plan_before = RenderPlan::compile(&snapshot, RenderTarget::Region(region)).unwrap();
    let revision_before = service.revision().unwrap();
    service.bump_view_generation();
    let low = capture(&service, 2, viewport(1000), RenderTarget::Region(region));
    assert_eq!(high, low, "DPR 只是诊断，物理目标相同则像素相同");
    let plan_after =
        RenderPlan::compile(&service.committed().unwrap(), RenderTarget::Region(region)).unwrap();
    assert_eq!(
        plan_before.plan_id, plan_after.plan_id,
        "同目标诊断变化不改计划身份"
    );
    assert_ne!(
        plan_before.plan_id,
        RenderPlan::compile(&snapshot, RenderTarget::Full)
            .unwrap()
            .plan_id,
        "换目标只换 plan_id"
    );
    assert_eq!(
        revision_before,
        service.revision().unwrap(),
        "视口不推进修订"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn fit_and_neutral_stay_compatible_with_the_valued_plan() {
    let dir = workdir("fit");
    let service = open_ramp(&dir, 64, 48);
    let neutral = service.commit().unwrap();
    assert_eq!(
        RenderPlan::compile(&neutral, RenderTarget::Full)
            .unwrap()
            .stages(),
        vec!["io.normalize"],
        "中性不插任何效果步骤"
    );
    let neutral_full = capture(&service, 1, viewport(2000), RenderTarget::Full);
    assert_full_matches_export(
        &neutral_full,
        &export_png(&service, &dir.join("neutral.png")),
    );
    let fit = RenderTarget::Fit {
        width: 32,
        height: 24,
    };
    let neutral_fit = capture(&service, 2, viewport(2000), fit);

    set_params(
        &service,
        &[
            ("exposure.ev", 0.4),
            ("color.temperature", 0.25),
            ("tone.contrast", 0.3),
            ("color.vibrance", 0.3),
        ],
    );
    service.commit().unwrap();
    let valued_fit = capture(&service, 3, viewport(2000), fit);
    assert_eq!((valued_fit.width, valued_fit.height), (32, 24));
    assert_ne!(valued_fit, neutral_fit, "Fit 必须消费带值计划");
    let oversized = RenderTarget::Fit {
        width: 128,
        height: 96,
    };
    let capped = capture(&service, 4, viewport(2000), oversized);
    assert_eq!((capped.width, capped.height), (64, 48), "Fit 只缩不放");
    std::fs::remove_dir_all(&dir).ok();
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn sha256_of(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let bytes = std::fs::read(path).expect("读样片");
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[test]
#[ignore = "真实 RAW：需 C05_RAW 或 datasets/raw-samples/_DSC3073.NEF"]
fn raw_ev_and_temperature_match_region_full_and_export() {
    let source = std::env::var("C05_RAW").map_or_else(
        |_| repo_root().join("datasets/raw-samples/_DSC3073.NEF"),
        PathBuf::from,
    );
    assert!(source.exists(), "缺少 RAW 样片: {}", source.display());
    let dir = workdir("raw");
    let service = EditorService::new();
    service.open(&source).unwrap();
    set_params(
        &service,
        &[
            ("exposure.ev", 0.5),
            ("color.temperature", 0.3),
            ("color.tint", -0.1),
        ],
    );
    let committed = service.commit().unwrap();

    let full = capture(&service, 1, viewport(2000), RenderTarget::Full);
    assert_eq!((full.width, full.height), (5568, 3712));
    let decoded = export_png(&service, &dir.join("raw.png"));
    assert_full_matches_export(&full, &decoded);
    let region = PixelRegion {
        x: 2000,
        y: 1400,
        width: 640,
        height: 480,
    };
    let tile = capture(&service, 2, viewport(2000), RenderTarget::Region(region));
    assert_region_matches(&full, &decoded, region, &tile);

    let plan = RenderPlan::compile(&committed, RenderTarget::Full).unwrap();
    println!(
        "T11 checkpoint raw sha256={} revision={} plan={} stages={:?} pixel0={:?}",
        sha256_of(&source),
        committed.revision,
        plan.plan_id,
        plan.stages(),
        &full.rgba[..4]
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// C06-04：真 RAW 上把构图、曲线与颜色混合放在**同一确认快照、同一执行轮次**里对照。
/// 复用 C05 的 RAW 输入、路径与 capture/export 入口，不为两组颜色另采一轮样片。
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "C06-04 单场景要在同一确认快照里完成真 RAW 的构图、两组颜色与三种目标对照"
)]
#[ignore = "真实 RAW：需 C05_RAW 或 datasets/raw-samples/_DSC3073.NEF"]
fn raw_composition_with_both_color_groups_shares_one_target() {
    let source = std::env::var("C05_RAW").map_or_else(
        |_| repo_root().join("datasets/raw-samples/_DSC3073.NEF"),
        PathBuf::from,
    );
    assert!(source.exists(), "缺少 RAW 样片: {}", source.display());
    let dir = workdir("raw-compose");
    let service = EditorService::new();
    let info = service.open(&source).unwrap();
    set_params(
        &service,
        &[
            ("exposure.ev", 0.5),
            ("color.temperature", 0.3),
            ("color.tint", -0.1),
        ],
    );

    let framing = Framing {
        quarter_turns: 1,
        angle_tenths: 150,
    };
    let viewer = FrameGeometry::grid_of(
        Extent::new(info.effective_size.0, info.effective_size.1),
        framing,
    )
    .unwrap();
    let grid = viewer.grid();
    let crop = fit_crop(&viewer, CropRect::full(grid.width, grid.height), None)
        .expect("细转必须有合法内接框");

    // 曲线与混色同批落地：一次采样同时消费两组颜色，不分成两轮导出。
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                EditPatch::Framing(framing),
                EditPatch::Crop(Some(crop)),
                EditPatch::LocalRegion(LocalRegion::linear(
                    1,
                    GradientEnd {
                        x: 2000.0,
                        y: 1400.0,
                    },
                    GradientEnd {
                        x: 2400.0,
                        y: 1800.0,
                    },
                    -0.6,
                )),
                EditPatch::Curve {
                    channel: CurveChannel::Rgb,
                    curve: Some(ToneCurve {
                        interpolation: lumicraft_core::CurveInterpolation::default(),
                        points: vec![
                            CurvePoint { x: 0, y: 0 },
                            CurvePoint { x: 2048, y: 2600 },
                            CurvePoint { x: 4096, y: 4096 },
                        ],
                    }),
                },
                EditPatch::ColorBand {
                    band: HueBand::Blue,
                    adjust: BandAdjust {
                        hue_shift: -10,
                        saturation: 30,
                        lightness: -5,
                    },
                },
            ],
        )
        .unwrap();
    service.draft_commit(gesture).unwrap();
    let committed = service.commit().unwrap();
    assert_eq!(committed.framing, framing);
    assert_eq!(committed.crop, Some(crop));
    assert_ne!(committed.color_mix.blue.saturation, 0);

    let plan = RenderPlan::compile(&committed, RenderTarget::Full).unwrap();
    let staged = plan.stages();
    for step in ["working.curves", "working.color_mix", "compose.framing"] {
        assert!(staged.contains(&step), "计划缺少 {step}: {staged:?}");
    }

    let full = capture(&service, 1, viewport(2000), RenderTarget::Full);
    assert_eq!((full.width, full.height), (crop.width, crop.height));
    let png = dir.join("raw-compose.png");
    let decoded = export_png(&service, &png);
    assert_full_matches_export(&full, &decoded);
    let bytes = std::fs::read(&png).unwrap();
    assert_eq!(bytes[25], 6, "有构图角时 PNG 必须是 RGBA");

    let region = PixelRegion {
        x: 64,
        y: 64,
        width: 320,
        height: 240,
    };
    let tile = capture(&service, 2, viewport(2000), RenderTarget::Region(region));
    assert_region_matches(&full, &decoded, region, &tile);

    let fit = capture(
        &service,
        3,
        viewport(2000),
        RenderTarget::Fit {
            width: 320,
            height: 480,
        },
    );
    assert!(fit.width <= 320 && fit.height <= 480, "Fit 不得越出请求框");
    let fit_height =
        (f64::from(fit.width) * f64::from(crop.height) / f64::from(crop.width)).round();
    assert!(
        (i64::from(fit.height) - fit_height as i64).abs() <= 1,
        "Fit 须保持裁框比例: {}x{} vs crop {:?}",
        fit.width,
        fit.height,
        crop
    );

    println!(
        "C06-04 checkpoint raw sha256={} revision={} plan={} stages={:?} crop={:?} pixel0={:?}",
        sha256_of(&source),
        committed.revision,
        plan.plan_id,
        staged,
        crop,
        &full.rgba[..4]
    );
    std::fs::remove_dir_all(&dir).ok();
}

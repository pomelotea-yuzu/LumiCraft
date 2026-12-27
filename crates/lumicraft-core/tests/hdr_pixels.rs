//! V3-19/2.1 · HDR 高光经正式配方与执行路径的像素、身份与软肩对照。
//! 合成阶梯夹具锁定：超白段按高光 EV 抬升、工作白以下完全旁路、alpha 直通、
//! 生效高光进成像身份、停用／零值落同一身份、软肩整图与逐点一致。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    clippy::field_reassign_with_default
)]

use lumicraft_core::work::WorkingImage;
use lumicraft_core::{
    ColorMix, Curves, Framing, HDR_ENGINE_VERSION, HdrBranch, HdrSegment, ImageVersions,
    ImagingSnapshot, ParamSet, RenderPlan, RenderTarget, SdrBase, SourceIdentity, SourceKind,
    execute_plan,
};

const W: u32 = 16;
const H: u32 = 8;

fn versions() -> ImageVersions {
    ImageVersions {
        engine: HDR_ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

fn snapshot(hdr: Option<HdrSegment>) -> ImagingSnapshot {
    ImagingSnapshot {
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
        hdr,
        source: SourceIdentity::new("v319-fixture-source-hex-00000000000000000000000000000"),
        source_kind: SourceKind::Ordinary,
        params: ParamSet::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: versions(),
        revision: 1,
    }
}

fn hdr_segment(ev: f32) -> HdrSegment {
    let mut seg = HdrSegment::initial(HdrBranch::PqMaster, SdrBase::Verified);
    seg.highlight_ev = ev;
    seg
}

/// 阶梯图：每行一个亮度档，含普通亮度、工作白、超白阶梯与半透明像素。
fn ramp_image() -> WorkingImage {
    let mut data = vec![0.0f32; W as usize * H as usize * 4];
    let levels = [0.0f32, 0.25, 0.5, 0.9, 1.0, 1.5, 2.0, 4.0];
    for y in 0..H {
        let level = levels[(y as usize) % levels.len()];
        for x in 0..W {
            let i = ((y as usize) * W as usize + x as usize) * 4;
            // 中性灰阶梯：R=G=B=level，alpha 随 x 变化验证直通。
            data[i] = level;
            data[i + 1] = level;
            data[i + 2] = level;
            data[i + 3] = if x < W / 2 { 1.0 } else { 0.6 };
        }
    }
    WorkingImage::from_samples(W, H, W as usize * 4, data).unwrap()
}

fn execute(ev: Option<f32>) -> WorkingImage {
    let seg = ev.map(hdr_segment);
    let plan = RenderPlan::compile(&snapshot(seg), RenderTarget::Full).unwrap();
    execute_plan(&plan, &ramp_image(), u64::MAX).unwrap()
}

#[test]
fn hdr_highlight_is_absent_without_segment_or_at_zero_ev() {
    let base = ramp_image();
    for ev in [None, Some(0.0)] {
        let out = execute(ev);
        for y in 0..H {
            for x in 0..W {
                assert_eq!(out.pixel(x, y).unwrap(), base.pixel(x, y).unwrap());
            }
        }
    }
}

#[test]
fn hdr_highlight_lifts_superwhite_and_preserves_normal_range() {
    let base = ramp_image();
    let out = execute(Some(1.0));
    // 前三档普通亮度与工作白完全旁路
    for y in 0..5 {
        for x in 0..W {
            let a = base.pixel(x, y).unwrap();
            let b = out.pixel(x, y).unwrap();
            assert_eq!(a, b, "工作白以下不得改动: row {y}");
        }
    }
    // 超白三档被抬升，且幅度随亮度递增
    let mut prev_gain = 1.0f32;
    for y in 5..8 {
        let a = base.pixel(0, y).unwrap();
        let b = out.pixel(0, y).unwrap();
        assert!(b[0] > a[0], "超白应被抬升: row {y} {} -> {}", a[0], b[0]);
        let gain = b[0] / a[0];
        assert!(gain >= prev_gain, "亮度越高抬升越多: row {y}");
        prev_gain = gain;
        // 中性灰保持中性
        assert!((b[0] - b[1]).abs() < 1e-4 && (b[1] - b[2]).abs() < 1e-4);
    }
}

#[test]
fn hdr_highlight_preserves_alpha_and_channel_ratios() {
    let base = ramp_image();
    let out = execute(Some(1.5));
    for y in 0..H {
        for x in 0..W {
            assert_eq!(
                out.pixel(x, y).unwrap()[3],
                base.pixel(x, y).unwrap()[3],
                "alpha 直通"
            );
        }
    }
    // 用非中性色另测通道比例（末行所有像素同色，改一个夹具点）
    let mut img = ramp_image();
    img.set_pixel(0, 6, [4.0, 2.0, 1.0, 1.0]);
    let plan = RenderPlan::compile(&snapshot(Some(hdr_segment(1.0))), RenderTarget::Full).unwrap();
    let out = execute_plan(&plan, &img, u64::MAX).unwrap();
    let px = out.pixel(0, 6).unwrap();
    assert!((px[0] / px[1] - 2.0).abs() < 1e-3);
    assert!((px[1] / px[2] - 2.0).abs() < 1e-3);
}

#[test]
fn effective_hdr_highlight_enters_identity_but_off_does_not() {
    let base = RenderPlan::compile(&snapshot(None), RenderTarget::Full).unwrap();
    let zero = RenderPlan::compile(&snapshot(Some(hdr_segment(0.0))), RenderTarget::Full).unwrap();
    let edited =
        RenderPlan::compile(&snapshot(Some(hdr_segment(1.0))), RenderTarget::Full).unwrap();
    let mut off_seg = hdr_segment(1.0);
    off_seg.enabled = false;
    let off = RenderPlan::compile(&snapshot(Some(off_seg)), RenderTarget::Full).unwrap();
    assert_eq!(base.imaging_id, zero.imaging_id, "零高光不制造假修订");
    assert_eq!(base.imaging_id, off.imaging_id, "关闭高光不制造假修订");
    assert_ne!(base.imaging_id, edited.imaging_id, "生效高光进成像身份");
}

#[test]
fn hdr_highlight_step_is_in_shared_plan_at_correct_position() {
    let plan = RenderPlan::compile(&snapshot(Some(hdr_segment(1.5))), RenderTarget::Full).unwrap();
    let names: Vec<&str> = plan.steps.iter().map(|s| s.stage()).collect();
    let pos = names
        .iter()
        .position(|s| *s == "working.hdr_highlight")
        .unwrap();
    // 曝光／白平衡之后、曲线与颜色混合等基础光色之前
    assert_eq!(names[0], "io.normalize", "高光前有输入归一化");
    assert!(!names[..pos].contains(&"working.curves"), "高光在曲线之前");
    assert!(
        !names[..pos].contains(&"working.color_mix"),
        "高光在混色之前"
    );
    assert!(
        !names[..pos].contains(&"working.light"),
        "高光在基础光色之前"
    );
}

#[test]
fn sdr_shoulder_maps_superwhite_distinguishably_and_preserves_work_white() {
    use lumicraft_core::{pq_shoulder, sdr_shoulder};
    assert_eq!(sdr_shoulder(0.5), 0.5, "膝点以下原样");
    // 设计 §3：K=0.75、H=1，工作白 1.0 经肩部为 0.875；
    // 输出白底／白水印在映射后的目标线性空间以参考白 1.0 单独合成（审阅 R3）。
    assert!(
        (sdr_shoulder(1.0) - 0.875).abs() < 1e-4,
        "工作白映射为 0.875"
    );
    let a = sdr_shoulder(1.5);
    let b = sdr_shoulder(2.0);
    assert!(a > sdr_shoulder(1.0) && a < 1.0, "肩部压入且有界: {a}");
    assert!(b > a && b < 1.0, "超白可区分且有界: {b}");
    // PQ 目标峰值更高，同一超白保留更多层次
    assert!(pq_shoulder(2.0) > sdr_shoulder(2.0));
}

#[test]
fn hdr_baseline_binds_interpretation_and_round_trips_schema_v23() {
    use lumicraft_core::{HDR_DOCUMENT_SCHEMA_VERSION, HDR_ENGINE_VERSION};
    let doc =
        lumicraft_core::EditDocument::baseline_for_hdr(HdrBranch::AppleGainMap, SdrBase::Verified);
    assert_eq!(doc.schema, HDR_DOCUMENT_SCHEMA_VERSION);
    assert_eq!(doc.effective_schema(), HDR_DOCUMENT_SCHEMA_VERSION);
    let seg = doc.hdr.as_ref().unwrap();
    assert_eq!(seg.input.branch, HdrBranch::AppleGainMap);
    assert_eq!(seg.input.sdr_base, SdrBase::Verified);
    assert!(seg.validate().is_ok());

    // JSON 存档往返：段与 schema v23 完整保留。
    let json = doc.to_json().unwrap();
    let back: lumicraft_core::EditDocument = serde_json::from_str(&json).unwrap();
    assert_eq!(back, doc);

    // 版本派生：带 HDR 段写 HDR 引擎标签，落回旧 SDR 语义。
    let versions = ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    };
    let derived = versions.for_document(&doc);
    assert_eq!(derived.engine, HDR_ENGINE_VERSION);
    assert!(derived.accepts_document_schema(HDR_DOCUMENT_SCHEMA_VERSION));
}

#[test]
fn extended_superwhite_and_negative_channels_survive_curves_and_light_ops() {
    use lumicraft_core::{CURVE_TICKS, CurveChannel, CurvePoint, ToneCurve};

    // 抬中灰的明度曲线 + RGB 曲线：有界代理上求差回写，扩展值不得被钳平。
    let mut curves = Curves::default();
    let lift = ToneCurve {
        interpolation: lumicraft_core::CurveInterpolation::default(),
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2600 },
            CurvePoint {
                x: CURVE_TICKS,
                y: CURVE_TICKS,
            },
        ],
    };
    curves.set(CurveChannel::Rgb, Some(lift));

    let mut snap = snapshot(Some(hdr_segment(0.0)));
    snap.curves = curves;

    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();

    let mut img = ramp_image();
    // 注入负通道（广色域副产物）与超白。
    img.set_pixel(0, 5, [2.4, 1.8, 1.2, 1.0]);
    img.set_pixel(0, 6, [-0.2, 0.4, 0.8, 1.0]);
    let out = execute_plan(&plan, &img, u64::MAX).unwrap();

    let sw = out.pixel(0, 5).unwrap();
    assert!(sw[0] > 1.0 && sw[1] > 1.0, "超白经曲线仍应 >1: {sw:?}");
    let neg = out.pixel(0, 6).unwrap();
    assert!(neg[0] < 0.0, "负通道经曲线仍应为负: {neg:?}");
}

//! T27：点算子的实测差分（B06）。
//!
//! 三路证据，互不替代：
//! 1. 合成夹具（15 列锚点/守卫/色度块）上，逐项正、负、归零与组合，
//!    全部像素逐通道对照**测试内独立 f64 参考链**（设计 §3 公式独立重写），
//!    误差 ≤ `3e−6 × max(1,|期望|)`；B06 的目标量与守卫按项分开判（入门禁）。
//! 2. 真普通图（`DSC_0055.JPG`）校色：逐项正负的逐像素方向判据、组合单项复位
//!    逐字节等于「不含该项的组合」、全组复位逐字节回基线（`#[ignore]`）。
//! 3. 真 RAW（`_DSC3073.NEF`）三轴正负／复位：同轴方向判据，每次新显影键
//!    恰一次实际显影（miss 计数），复位暖命中逐字节复现（`#[ignore]`）。
//!
//! 参考链严格按 design.md §3「点算子」重写，不改系数、不加钳制。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    clippy::similar_names,
    clippy::too_many_lines,
    // 逐字节相等是本测试的判据（f32 工作值不经过舍入路径），显式豁免 float_cmp。
    clippy::float_cmp
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    Domain, ImageVersions, ImagingSnapshot, ParamKey, ParamSet, ParamValue, PixelRegion,
    RenderPlan, RenderTarget, SourceIdentity, SourceKind, WorkingImage, execute_plan,
};
use lumicraft_io::Srgb8;
use lumicraft_service::{EditorService, PreviewDecision, PreviewEvent, ViewportSignature};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// 合成夹具的 15 列线性色（每列上下两行同色）。
const GRAY_035: usize = 0;
const GRAY_09: usize = 1;
const GRAY_12: usize = 2;
const GRAY_18: usize = 3;
const GRAY_30: usize = 4;
const GRAY_36: usize = 5;
const GRAY_55: usize = 6;
const GRAY_65: usize = 7;
const GRAY_95: usize = 8;
const CHROMA_LOW: usize = 10;
const CHROMA_MID: usize = 11;
const CHROMA_HIGH: usize = 12;
const CHROMA_VIVID: usize = 13;

const COLORS: [[f64; 3]; 15] = [
    [0.035, 0.035, 0.035],
    [0.09, 0.09, 0.09],
    [0.12, 0.12, 0.12],
    [0.18, 0.18, 0.18],
    [0.30, 0.30, 0.30],
    [0.36, 0.36, 0.36],
    [0.55, 0.55, 0.55],
    [0.65, 0.65, 0.65],
    [0.95, 0.95, 0.95],
    [1.40, 1.40, 1.40],
    [0.20, 0.18, 0.16],
    [0.24, 0.18, 0.12],
    [0.28, 0.18, 0.08],
    [0.50, 0.10, 0.10],
    [0.001, 0.001, 0.001],
];

/// 十一个点算子项与 ±0.5 差分值（EV 对普通图是上游线性增益，仍属点算子链首）。
const ITEMS: [&str; 11] = [
    "exposure.ev",
    "color.temperature",
    "color.tint",
    "tone.brightness",
    "tone.highlights",
    "tone.shadows",
    "tone.whites",
    "tone.blacks",
    "tone.contrast",
    "color.vibrance",
    "color.saturation",
];

/// T27 组合配方（正端示例，含负项）。普通图 EV 是解码期线性增益（io 层施加，
/// 不在 `execute_plan`），合成差分只覆盖下游点算子链；EV 方向在真普通图用例验。
const SYNTH_COMBO: [(&str, f64); 10] = [
    ("color.temperature", 0.3),
    ("color.tint", -0.1),
    ("tone.brightness", 0.3),
    ("tone.highlights", -0.2),
    ("tone.shadows", 0.25),
    ("tone.whites", 0.15),
    ("tone.blacks", -0.1),
    ("tone.contrast", 0.35),
    ("color.vibrance", 0.4),
    ("color.saturation", -0.2),
];

/// 服务层组合（真普通图）：含解码期 EV。
const SERVICE_COMBO: [(&str, f64); 11] = [
    ("exposure.ev", 0.4),
    ("color.temperature", 0.3),
    ("color.tint", -0.1),
    ("tone.brightness", 0.3),
    ("tone.highlights", -0.2),
    ("tone.shadows", 0.25),
    ("tone.whites", 0.15),
    ("tone.blacks", -0.1),
    ("tone.contrast", 0.35),
    ("color.vibrance", 0.4),
    ("color.saturation", -0.2),
];

fn y_of(rgb: [f64; 3]) -> f64 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// 夹具列的 f32 舍入基准：流水线样本按 f32 存储，逐字节比较必须用它。
fn color_f32(column: usize) -> [f64; 3] {
    COLORS[column].map(|v| f64::from(v as f32))
}

/// 设计 §3 的 `s(a,b,x)`：clamp 后的三次平滑。
fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 独立 f64 参考链：EV → 白平衡 → 五光调 → 对比度 → 自然饱和度 → 统一饱和度。
#[derive(Debug, Clone, Copy, Default)]
struct Grade {
    ev: f64,
    temperature: f64,
    tint: f64,
    brightness: f64,
    highlights: f64,
    shadows: f64,
    whites: f64,
    blacks: f64,
    contrast: f64,
    vibrance: f64,
    saturation: f64,
}

impl Grade {
    fn from_params(params: &[(&str, f64)]) -> Self {
        let mut grade = Grade::default();
        for (key, value) in params {
            match *key {
                "exposure.ev" => grade.ev = *value,
                "color.temperature" => grade.temperature = *value,
                "color.tint" => grade.tint = *value,
                "tone.brightness" => grade.brightness = *value,
                "tone.highlights" => grade.highlights = *value,
                "tone.shadows" => grade.shadows = *value,
                "tone.whites" => grade.whites = *value,
                "tone.blacks" => grade.blacks = *value,
                "tone.contrast" => grade.contrast = *value,
                "color.vibrance" => grade.vibrance = *value,
                "color.saturation" => grade.saturation = *value,
                other => panic!("unknown key {other}"),
            }
        }
        grade
    }

    fn apply(&self, rgb: [f64; 3]) -> [f64; 3] {
        // EV：线性增益。
        let mut c = rgb.map(|v| v * 2f64.powf(self.ev));
        // 普通图白平衡。
        let (t, m) = (self.temperature, self.tint);
        c[0] *= 2f64.powf(0.24 * t + 0.10 * m);
        c[1] *= 2f64.powf(-0.18 * m);
        c[2] *= 2f64.powf(-0.24 * t + 0.10 * m);
        // 五光调：权重共用步骤入口 Y。
        let y1 = y_of(c);
        let exp = 0.40
            * self.brightness
            * smoothstep(0.015, 0.10, y1)
            * (1.0 - smoothstep(0.40, 0.90, y1))
            + 0.50 * self.highlights * smoothstep(0.45, 0.80, y1)
            + 0.55 * self.shadows * (1.0 - smoothstep(0.08, 0.35, y1))
            + 0.42 * self.whites * smoothstep(0.78, 0.97, y1)
            + 0.45 * self.blacks * (1.0 - smoothstep(0.015, 0.09, y1));
        c = c.map(|v| v * 2f64.powf(exp));
        // 对比度：入口 Y 的中灰锚点。
        let y2 = y_of(c);
        let cexp =
            0.30 * self.contrast * f64::log2(f64::max(y2, 1e-6) / 0.18).clamp(-2.0, 2.0) / 2.0;
        c = c.map(|v| v * 2f64.powf(cexp));
        // 自然饱和度：入口 RGB 的 S，保留入口 Y。
        let y3 = y_of(c);
        let maxc = f64::max(f64::max(c[0], c[1]), c[2]);
        let minc = f64::min(f64::min(c[0], c[1]), c[2]);
        let s = (maxc - minc) / f64::max(maxc, 1e-6);
        let gain = 1.0 + 0.60 * self.vibrance * (1.0 - smoothstep(0.18, 0.70, s));
        c = c.map(|v| y3 + (v - y3) * gain);
        // 统一饱和度：新入口 Y。
        let y4 = y_of(c);
        let gain2 = 1.0 + 0.60 * self.saturation;
        c.map(|v| y4 + (v - y4) * gain2)
    }
}

fn key_of(key: &str) -> ParamKey {
    let (domain, name) = key.split_once('.').expect("domain.name");
    let domain = match domain {
        "exposure" => Domain::Exposure,
        "color" => Domain::Color,
        "tone" => Domain::Tone,
        "detail" => Domain::Detail,
        other => panic!("unknown domain {other}"),
    };
    ParamKey::new(domain, name)
}

fn snapshot(params: &[(&str, f64)]) -> ImagingSnapshot {
    let mut set = ParamSet::new();
    for (key, value) in params {
        set.insert(
            &key_of(key),
            ParamValue::F32(*value as f32),
            SourceKind::Ordinary,
        )
        .expect("param admitted");
    }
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
        hdr: None,
        source: SourceIdentity::new("a".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params: set,
        crop: None,
        local_regions: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
        curves: lumicraft_core::Curves::default(),
        color_mix: lumicraft_core::ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: "0.2.0".into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
        repair_spots: Vec::new(),
    }
}

/// 15×2 合成图：每列一个色块。
fn fixture() -> WorkingImage {
    let (w, h) = (15usize, 2usize);
    let mut data = Vec::with_capacity(w * h * 4);
    for _ in 0..h {
        for column in &COLORS {
            data.push(column[0] as f32);
            data.push(column[1] as f32);
            data.push(column[2] as f32);
            data.push(1.0);
        }
    }
    WorkingImage::from_samples(
        w.try_into().expect("width"),
        h.try_into().expect("height"),
        w * 4,
        data,
    )
    .expect("fixture")
}

fn run(params: &[(&str, f64)], image: &WorkingImage) -> WorkingImage {
    let plan = RenderPlan::compile(&snapshot(params), RenderTarget::Full).expect("compile");
    execute_plan(&plan, image, u64::MAX).expect("execute")
}

fn pixel_at(out: &WorkingImage, column: usize) -> [f64; 3] {
    let px = out
        .pixel(column.try_into().expect("col"), 0)
        .expect("pixel");
    [f64::from(px[0]), f64::from(px[1]), f64::from(px[2])]
}

/// 逐通道差分判据：`3e−6 × max(1,|期望|)`。
fn assert_close(out: &WorkingImage, reference: &Grade, label: &str) {
    for (column, input) in COLORS.iter().enumerate() {
        let expect = reference.apply(*input);
        let actual = pixel_at(out, column);
        for channel in 0..3 {
            let diff = (actual[channel] - expect[channel]).abs();
            assert!(
                diff <= 3e-6 * f64::max(1.0, expect[channel].abs()),
                "{label} col{column} ch{channel}: out={} expect={}",
                actual[channel],
                expect[channel]
            );
        }
        let px = out
            .pixel(column.try_into().expect("col"), 0)
            .expect("pixel");
        assert_eq!(px[3], 1.0, "{label} col{column}: alpha 必须不变");
    }
}

/// 输出相对输入的 ΔY（指定列）。
fn dy(out: &WorkingImage, column: usize) -> f64 {
    y_of(pixel_at(out, column)) - y_of(color_f32(column))
}

fn chroma(rgb: [f64; 3]) -> f64 {
    let max = f64::max(f64::max(rgb[0], rgb[1]), rgb[2]);
    let min = f64::min(f64::min(rgb[0], rgb[1]), rgb[2]);
    max - min
}

#[test]
fn point_ops_match_independent_linear_reference() {
    let image = fixture();
    let neutral = run(&[], &image);

    // 归零基线：中性计划逐字节等于输入（无点算子步骤）。
    for (column, _) in COLORS.iter().enumerate() {
        let actual = pixel_at(&neutral, column);
        let input = color_f32(column);
        for channel in 0..3 {
            assert_eq!(
                actual[channel], input[channel],
                "中性 col{column} ch{channel}"
            );
        }
    }

    // 逐项正、负：独立参考逐像素逐通道 + B06 目标量/守卫分开判（EV 是解码期增益，在服务层验）。
    for item in ITEMS.iter().filter(|key| **key != "exposure.ev") {
        let item = *item;
        for sign in [0.5, -0.5] {
            let params = [(item, sign)];
            let out = run(&params, &image);
            let grade = Grade::from_params(&params);
            assert_close(&out, &grade, &format!("{item} {sign:+.1}"));
            let y = |col: usize| dy(&out, col);
            match item {
                "tone.brightness" => {
                    assert!(y(GRAY_18).abs() >= 0.002 && y(GRAY_30).abs() >= 0.002);
                }
                "tone.highlights" => {
                    assert!(y(GRAY_65).abs() >= 0.002, "高光目标 .65");
                    assert!(y(GRAY_12).abs() <= 1e-9, "高光对侧 .12 守卫");
                }
                "tone.shadows" => {
                    assert!(y(GRAY_12).abs() >= 0.002, "阴影目标 .12");
                    assert!(y(GRAY_65).abs() <= 1e-9, "阴影对侧 .65 守卫");
                }
                "tone.whites" => {
                    assert!(y(GRAY_95).abs() >= 0.002, "白端目标 .95");
                    assert!(y(GRAY_65).abs() <= 1e-9, "白端 .65 守卫");
                }
                "tone.blacks" => {
                    assert!(y(GRAY_035).abs() >= 0.002, "黑端目标 .035");
                    assert!(y(GRAY_12).abs() <= 1e-9, "黑端 .12 守卫");
                }
                "tone.contrast" => {
                    let lo = y(GRAY_09);
                    let hi = y(GRAY_36);
                    assert!(
                        lo.abs() >= 0.002 && hi.abs() >= 0.002,
                        "对比度 .09/.36 响应"
                    );
                    assert_eq!(
                        f64::signum(hi),
                        f64::signum(sign),
                        "正值下 .36 随符号变亮，负值相反"
                    );
                    assert_eq!(
                        f64::signum(lo),
                        -f64::signum(sign),
                        "正值下 .09 随符号反向，负值相反"
                    );
                    assert!(y(GRAY_18).abs() <= 3e-6, "灰点 .18 不动");
                }
                "color.temperature" => {
                    let gray = pixel_at(&out, GRAY_18);
                    let base = color_f32(GRAY_18);
                    let delta_rb = (gray[0] - gray[2]) - (base[0] - base[2]);
                    assert!(
                        delta_rb.abs() >= 0.002 && f64::signum(delta_rb) == f64::signum(sign),
                        "色温灰块 R−B 方向与幅度: {delta_rb}"
                    );
                }
                "color.tint" => {
                    let gray = pixel_at(&out, GRAY_18);
                    let base = color_f32(GRAY_18);
                    let delta_m = (f64::midpoint(gray[0], gray[2]) - gray[1])
                        - (f64::midpoint(base[0], base[2]) - base[1]);
                    assert!(
                        delta_m.abs() >= 0.002 && f64::signum(delta_m) == f64::signum(sign),
                        "色调灰块 (R+B)/2−G 方向与幅度: {delta_m}"
                    );
                }
                "color.vibrance" => {
                    let ratio = |col: usize| chroma(pixel_at(&out, col)) / chroma(color_f32(col));
                    let (low, mid, high) =
                        (ratio(CHROMA_LOW), ratio(CHROMA_MID), ratio(CHROMA_HIGH));
                    if sign > 0.0 {
                        assert!(
                            low > mid && mid > high,
                            "自然饱和度 +.5：低>中>高 ({low},{mid},{high})"
                        );
                        assert!(low > 1.25, "低色度增益约 1.3: {low}");
                    } else {
                        assert!(
                            (1.0 - low).abs() > (1.0 - mid).abs()
                                && (1.0 - mid).abs() > (1.0 - high).abs()
                        );
                        assert!(low < 0.75, "低色度负向约 0.7: {low}");
                    }
                    for col in [CHROMA_HIGH, CHROMA_VIVID] {
                        let actual = pixel_at(&out, col);
                        let input = color_f32(col);
                        for channel in 0..3 {
                            assert_eq!(
                                actual[channel], input[channel],
                                "高色度守卫 S≥.70 col{col} ch{channel} 不动"
                            );
                        }
                    }
                    for col in [GRAY_18, GRAY_55] {
                        assert_eq!(chroma(pixel_at(&out, col)), 0.0, "灰块 col{col} 不染色");
                    }
                }
                "color.saturation" => {
                    let ratio = |col: usize| chroma(pixel_at(&out, col)) / chroma(color_f32(col));
                    let (low, high) = (ratio(CHROMA_LOW), ratio(CHROMA_HIGH));
                    assert!(
                        (low - high).abs() <= 1e-6,
                        "统一饱和度两块比率相同: {low} vs {high}"
                    );
                    if sign > 0.0 {
                        assert!(low > 1.25);
                    } else {
                        assert!(low < 0.75);
                    }
                    for col in [GRAY_18, GRAY_55] {
                        assert_eq!(chroma(pixel_at(&out, col)), 0.0, "灰块 col{col} 不染色");
                    }
                }
                _ => {}
            }
        }
        // 归零：与中性基线逐字节一致。
        let zero = run(&[(item, 0.0)], &image);
        assert!(
            (0..15).all(|col| pixel_at(&zero, col) == pixel_at(&neutral, col)),
            "{item} 归零必须逐字节回中性"
        );
        println!("T27[synthetic] {item} ±0.5/0 参考差分与 B06 判据通过");
    }

    // 组合：全部像素逐通道对照独立参考链。
    let combo_out = run(&SYNTH_COMBO, &image);
    let combo_grade = Grade::from_params(&SYNTH_COMBO);
    assert_close(&combo_out, &combo_grade, "combo");

    // 组合中单项归零：等于「只复位它的参考」，也逐字节等于不含该项的组合。
    for item in ITEMS.iter().filter(|key| **key != "exposure.ev") {
        let item = *item;
        let zeroed: Vec<(&str, f64)> = SYNTH_COMBO
            .iter()
            .map(|(key, value)| {
                if *key == item {
                    (*key, 0.0)
                } else {
                    (*key, *value)
                }
            })
            .collect();
        let without: Vec<(&str, f64)> = SYNTH_COMBO
            .iter()
            .filter(|(key, _)| *key != item)
            .copied()
            .collect();
        let a = run(&zeroed, &image);
        let b = run(&without, &image);
        let grade = Grade::from_params(&zeroed);
        assert_close(&a, &grade, &format!("combo−{item}"));
        assert!(
            (0..15).all(|col| pixel_at(&a, col) == pixel_at(&b, col)),
            "combo−{item} 必须逐字节等于不含该项的组合"
        );
    }
    println!("T27[synthetic] 组合 + 11 项单项复位参考差分通过");

    // 亮度≠EV：亮度 +1 在 .95 权重为零（EV 的等比放大属解码期，T07/T27 真图用例验）。
    let bright = run(&[("tone.brightness", 1.0)], &image);
    assert!(dy(&bright, GRAY_95).abs() <= 1e-9, "亮度对 .95 无作用");
}

// ---------- 真样片（服务层，#[ignore]） ----------

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-t27-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("临时目录");
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn capture(service: &EditorService, seq: u64, target: RenderTarget) -> Srgb8 {
    let decision = service
        .request_preview(seq, viewport(), target)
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

fn set_params(service: &EditorService, pairs: &[(&str, f64)]) {
    for (key, value) in pairs {
        service
            .set_param(key, ParamValue::F32(*value as f32))
            .unwrap_or_else(|e| panic!("参数 {key} 应被接纳: {e}"));
    }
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
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(&bytes) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// 8-bit sRGB 帧的逐像素度量：Y、R−B、(R+B)/2−G、色度 C。
fn metrics(frame: &Srgb8) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
    let mut y = Vec::with_capacity(frame.rgba.len() / 4);
    let mut rb = Vec::with_capacity(frame.rgba.len() / 4);
    let mut mg = Vec::with_capacity(frame.rgba.len() / 4);
    let mut ch = Vec::with_capacity(frame.rgba.len() / 4);
    for px in frame.rgba.as_chunks::<4>().0 {
        let c = [
            f64::from(px[0]) / 255.0,
            f64::from(px[1]) / 255.0,
            f64::from(px[2]) / 255.0,
        ];
        y.push(y_of(c));
        rb.push(c[0] - c[2]);
        mg.push(f64::midpoint(c[0], c[2]) - c[1]);
        ch.push(c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]));
    }
    (y, rb, mg, ch)
}

/// 基准帧里是否存在该影调带内权重非零的像素（开区间）。
fn band_exists(frame: &Srgb8, lo: f64, hi: f64) -> bool {
    metrics(frame).0.iter().any(|&y| y > lo && y < hi)
}

/// 方向判据：`pos − base` 每像素 ≥ −ε 且最大者严格为正（量化容差）；
/// `neg − base` 相反。返回最大正/负增量用于证据记录。
fn assert_directions(base: &[f64], pos: &[f64], neg: &[f64], label: &str) -> (f64, f64) {
    let mut max_pos = f64::MIN;
    let mut min_neg = f64::MAX;
    for i in 0..base.len() {
        let dp = pos[i] - base[i];
        let dn = neg[i] - base[i];
        assert!(dp >= -1e-9, "{label}: 正向出现负增量 {dp} @ {i}");
        assert!(dn <= 1e-9, "{label}: 负向出现正增量 {dn} @ {i}");
        max_pos = f64::max(max_pos, dp);
        min_neg = f64::min(min_neg, dn);
    }
    // 未受权重影响的像素允许不变：正向看最大增量，负向看最小增量。
    assert!(max_pos > 0.0, "{label}: 正向无任何可见变化");
    assert!(min_neg < 0.0, "{label}: 负向无任何可见变化");
    (max_pos, min_neg)
}

/// 双向判据（对比度）：正负都同时存在变亮与变暗的像素，且最大增量随符号反向。
fn assert_two_sided(base: &[f64], pos: &[f64], neg: &[f64], label: &str) {
    let (mut pos_max, mut pos_min, mut neg_max, mut neg_min) =
        (f64::MIN, f64::MAX, f64::MIN, f64::MAX);
    for i in 0..base.len() {
        pos_max = f64::max(pos_max, pos[i] - base[i]);
        pos_min = f64::min(pos_min, pos[i] - base[i]);
        neg_max = f64::max(neg_max, neg[i] - base[i]);
        neg_min = f64::min(neg_min, neg[i] - base[i]);
    }
    assert!(
        pos_max > 0.0 && pos_min < 0.0,
        "{label}: 正向对比度必须双向分离 ({pos_max},{pos_min})"
    );
    assert!(
        neg_max > 0.0 && neg_min < 0.0,
        "{label}: 负向对比度必须双向分离 ({neg_max},{neg_min})"
    );
}

/// 真普通图校色：逐项正负方向、组合单项复位、全组复位回基线。
#[test]
#[ignore = "真实样片：需 datasets/proto-photos/DSC_0055.JPG 或 C05_ORDINARY"]
fn real_ordinary_color_grade_differential() {
    let source = std::env::var("C05_ORDINARY").map_or_else(
        |_| repo_root().join("datasets/proto-photos/DSC_0055.JPG"),
        PathBuf::from,
    );
    assert!(source.exists(), "缺少普通图样片: {}", source.display());
    println!(
        "T27[ordinary] sha256={} path=datasets/proto-photos/DSC_0055.JPG",
        sha256_of(&source)
    );
    let dir = workdir("ordinary");
    let service = EditorService::new();
    service.open(&source).expect("打开真普通图");
    let region = PixelRegion {
        x: 1000,
        y: 800,
        width: 320,
        height: 240,
    };
    let target = RenderTarget::Region(region);
    let mut seq = 1u64;
    let base = capture(&service, seq, target);
    seq += 1;

    // 逐项 ±0.5：逐像素方向判据（每项选各自的度量）。
    // 光调项的权重带依赖影调内容：区域缺该带时回退 Full；Full 也缺则如实记录
    // 「方向判据不适用」（区间响应已由合成差分覆盖），不得假造方向。
    let mut full_base: Option<Srgb8> = None;
    for item in ITEMS {
        let in_band = |frame: &Srgb8| match item {
            "tone.highlights" => band_exists(frame, 0.45, f64::MAX),
            "tone.shadows" => band_exists(frame, f64::MIN, 0.35),
            "tone.whites" => band_exists(frame, 0.78, f64::MAX),
            "tone.blacks" => band_exists(frame, f64::MIN, 0.09),
            "tone.brightness" => band_exists(frame, 0.015, 0.40),
            "tone.contrast" => {
                band_exists(frame, f64::MIN, 0.18) && band_exists(frame, 0.18, f64::MAX)
            }
            _ => true,
        };
        let (item_target, item_base) = if in_band(&base) {
            (target, base.clone())
        } else {
            let full = RenderTarget::Full;
            let fb = if let Some(frame) = &full_base {
                frame.clone()
            } else {
                let frame = capture(&service, seq, full);
                seq += 1;
                full_base = Some(frame.clone());
                frame
            };
            if in_band(&fb) {
                (full, fb)
            } else {
                println!(
                    "T27[ordinary] {item} 影调带在本样片缺失（区域与 Full 均无活跃像素），方向判据不适用"
                );
                continue;
            }
        };
        set_params(&service, &[(item, 0.5)]);
        let _ = service.commit().expect("提交正向");
        let pos = capture(&service, seq, item_target);
        seq += 1;
        set_params(&service, &[(item, -0.5)]);
        let _ = service.commit().expect("提交负向");
        let neg = capture(&service, seq, item_target);
        seq += 1;
        set_params(&service, &[(item, 0.0)]);
        let _ = service.commit().expect("复位");
        let back = capture(&service, seq, item_target);
        seq += 1;
        assert_eq!(back, item_base, "{item} 复位必须逐字节回基线");
        let metric = |frame: &Srgb8| match item {
            "color.temperature" => metrics(frame).1,
            "color.tint" => metrics(frame).2,
            "color.vibrance" | "color.saturation" => metrics(frame).3,
            _ => metrics(frame).0,
        };
        let (b, p, n) = (metric(&item_base), metric(&pos), metric(&neg));
        if item == "tone.contrast" {
            assert_two_sided(&b, &p, &n, item);
            println!("T27[ordinary] {item} ±0.5 双向分离成立");
        } else {
            let (max_pos, max_neg) = assert_directions(&b, &p, &n, item);
            println!("T27[ordinary] {item} +0.5 max=+{max_pos:.4} −0.5 max={max_neg:.4} 方向成立");
        }
    }

    // 组合与单项复位：复位项的组合逐字节等于不含该项的组合。
    set_params(&service, &SERVICE_COMBO);
    let _ = service.commit().expect("提交组合");
    let combo = capture(&service, seq, target);
    seq += 1;
    assert_ne!(combo, base, "组合校色必须实际可见");
    for item in ITEMS {
        let zeroed: Vec<(&str, f64)> = SERVICE_COMBO
            .iter()
            .map(|(key, value)| {
                if *key == item {
                    (*key, 0.0)
                } else {
                    (*key, *value)
                }
            })
            .collect();
        let without: Vec<(&str, f64)> = SERVICE_COMBO
            .iter()
            .filter(|(key, _)| *key != item)
            .copied()
            .collect();
        set_params(&service, &zeroed);
        let _ = service.commit().expect("提交复位组合");
        let a = capture(&service, seq, target);
        seq += 1;
        set_params(&service, &without);
        let _ = service.commit().expect("提交不含项组合");
        let b = capture(&service, seq, target);
        seq += 1;
        assert_eq!(a, b, "combo−{item} 必须逐字节等于不含该项的组合");
        println!("T27[ordinary] combo−{item} 逐字节相等");
    }

    // 全组复位：逐字节回基线。
    set_params(
        &service,
        &ITEMS.iter().map(|key| (*key, 0.0)).collect::<Vec<_>>(),
    );
    let _ = service.commit().expect("全组复位");
    let reset = capture(&service, seq, target);
    assert_eq!(reset, base, "全组复位必须逐字节回基线");
    println!("T27[ordinary] 全组复位逐字节回基线");
    std::fs::remove_dir_all(&dir).ok();
}

/// 真 RAW 三轴正负／复位：同轴方向判据；每次新显影键恰一次实际显影。
#[test]
#[ignore = "真实 RAW：需 datasets/raw-samples/_DSC3073.NEF 或 C05_RAW"]
fn real_raw_axes_positive_negative_reset() {
    let source = std::env::var("C05_RAW").map_or_else(
        |_| repo_root().join("datasets/raw-samples/_DSC3073.NEF"),
        PathBuf::from,
    );
    assert!(source.exists(), "缺少 RAW 样片: {}", source.display());
    println!(
        "T27[raw] sha256={} path=datasets/raw-samples/_DSC3073.NEF",
        sha256_of(&source)
    );
    let dir = workdir("raw");
    let service = EditorService::new();
    service.open(&source).expect("打开真 RAW");
    let region = PixelRegion {
        x: 2000,
        y: 1400,
        width: 640,
        height: 480,
    };
    let target = RenderTarget::Region(region);
    let mut seq = 1u64;
    let base = capture(&service, seq, target);
    seq += 1;
    let develops_neutral = service.cache_stats().misses;
    assert_eq!(develops_neutral, 1, "中性恰好一次实际显影");

    let axes = ["exposure.ev", "color.temperature", "color.tint"];
    let mut develops = develops_neutral;
    for axis in axes {
        set_params(&service, &[(axis, 0.5)]);
        let _ = service.commit().expect("提交正向");
        let pos = capture(&service, seq, target);
        seq += 1;
        develops += 1;
        set_params(&service, &[(axis, -0.5)]);
        let _ = service.commit().expect("提交负向");
        let neg = capture(&service, seq, target);
        seq += 1;
        develops += 1;
        set_params(&service, &[(axis, 0.0)]);
        let _ = service.commit().expect("复位");
        let back = capture(&service, seq, target);
        seq += 1;
        assert_eq!(back, base, "{axis} 复位必须逐字节回中性显影");
        assert_eq!(
            service.cache_stats().misses,
            develops,
            "{axis} 复位必须命中中性显影缓存，不重复显影"
        );
        let which = match axis {
            "color.temperature" => 1,
            "color.tint" => 2,
            _ => 0,
        };
        let pick = |frame: &Srgb8| match which {
            1 => metrics(frame).1,
            2 => metrics(frame).2,
            _ => metrics(frame).0,
        };
        let (b, p, n) = (pick(&base), pick(&pos), pick(&neg));
        let (max_pos, max_neg) = assert_directions(&b, &p, &n, axis);
        println!(
            "T27[raw] {axis} +0.5 max=+{max_pos:.4} −0.5 max={max_neg:.4} 方向成立；显影 {develops} 次"
        );
    }
    assert_eq!(
        service.cache_stats().misses,
        7,
        "三轴各正负一次：恰 7 次实际显影"
    );
    std::fs::remove_dir_all(&dir).ok();
}

//! T28：三个质感的量化区别（B07）。
//!
//! 三路证据，互不替代：
//! 1. **引擎级（入门禁）**：窗口、振幅、雾幕与 alpha 条带全部取自 T01 冻结
//!    `c05_fixture_manifest.json`，在工作值精度上复算 ΔPV、尺度比（≥2×）、
//!    区间守卫（黑 .01／白 .99／平坦窗 ≤1e−6）与 alpha（0、1/65535、0.5、1）；
//!    另以 Region⊂Full 跨 256 源块界逐字节核对。
//! 2. **服务级（#[ignore]）**：同一批冻结夹具经真实管线（16-bit 解码→执行→sRGB8
//!    量化→输出）后，8-bit 精度可测的量如实取证：主导响应反号、比值序关系、
//!    雾幕均值 ≥.02、守卫窗逐字节不动、alpha 逐字节保持。
//! 3. **真图（#[ignore]）**：两张真片（普通图＋真 RAW）三质感 ±0.5 的 Region
//!    截图落盘 `artifacts/c05-verification/t28-shots/`，只补充体验，不替代定量断言。
//!
//! 8-bit 输出量化约 1 LSB ≈ .0045 线性（中间调），故小响应（纹理@32 ≈ .005）
//! 只在工作值精度断言比值；服务级不冒充 16-bit 判据。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    // 逐字节相等是本测试的判据（量化后码值比较），显式豁免 float_cmp。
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

fn manifest() -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/expected/c05_fixture_manifest.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("read manifest")).expect("parse")
}

/// manifest 的 `[x,y,w,h]` 窗口。
fn window_of(value: &serde_json::Value) -> (u32, u32, u32, u32) {
    let v = value.as_array().expect("window array");
    (
        v[0].as_u64().expect("x") as u32,
        v[1].as_u64().expect("y") as u32,
        v[2].as_u64().expect("w") as u32,
        v[3].as_u64().expect("h") as u32,
    )
}

fn y_of(rgb: [f64; 3]) -> f64 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// `decode_contract`：`RGB` 线性值 = `sRGB EOTF(归一化码值)`；`alpha` 线性 = `code/65535`。
fn srgb_eotf(code: f64) -> f64 {
    if code <= 0.04045 {
        code / 12.92
    } else {
        ((code + 0.055) / 1.055).powf(2.4)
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

fn run(params: &[(&str, f64)], image: &WorkingImage) -> WorkingImage {
    let plan = RenderPlan::compile(&snapshot(params), RenderTarget::Full).expect("compile");
    execute_plan(&plan, image, u64::MAX).expect("execute")
}

fn run_region(params: &[(&str, f64)], image: &WorkingImage, region: PixelRegion) -> WorkingImage {
    let plan =
        RenderPlan::compile(&snapshot(params), RenderTarget::Region(region)).expect("compile");
    execute_plan(&plan, image, u64::MAX).expect("execute")
}

/// 按 manifest 的波形描述构造横向余弦灰纹（线性工作值，x=0 相位 0）。
fn wave_image(width: u32, height: u32, period: f64, amplitude: f64, offset: f64) -> WorkingImage {
    let (w, h) = (width as usize, height as usize);
    let mut data = Vec::with_capacity(w * h * 4);
    for _ in 0..h {
        for x in 0..w {
            let v = offset + amplitude * (2.0 * std::f64::consts::PI * x as f64 / period).cos();
            data.extend_from_slice(&[v as f32, v as f32, v as f32, 1.0]);
        }
    }
    WorkingImage::from_samples(width, height, w * 4, data).expect("wave")
}

/// 纯色（线性值）图。
fn flat_image(width: u32, height: u32, value: f64) -> WorkingImage {
    let (w, h) = (width as usize, height as usize);
    let mut data = Vec::with_capacity(w * h * 4);
    for _ in 0..w * h {
        data.extend_from_slice(&[value as f32, value as f32, value as f32, 1.0]);
    }
    WorkingImage::from_samples(width, height, w * 4, data).expect("flat")
}

/// 按 manifest 的 alpha 条带构造 96×64 RGBA16 夹具（贴源边：宽 96 < 源块 256）。
fn alpha_edge_image(strips: &serde_json::Value, width: u32, height: u32) -> WorkingImage {
    let (w, h) = (width as usize, height as usize);
    let mut data = vec![0f32; w * h * 4];
    for strip in strips.as_array().expect("strips") {
        let x0 = strip["x"].as_u64().expect("x") as usize;
        let sw = strip["w"].as_u64().expect("w") as usize;
        let rgba = strip["rgba16"].as_array().expect("rgba16");
        let rgb: [f32; 3] = [
            srgb_eotf(rgba[0].as_f64().expect("r") / 65535.0) as f32,
            srgb_eotf(rgba[1].as_f64().expect("g") / 65535.0) as f32,
            srgb_eotf(rgba[2].as_f64().expect("b") / 65535.0) as f32,
        ];
        let alpha = (rgba[3].as_f64().expect("a") / 65535.0) as f32;
        for y in 0..h {
            for x in x0..x0 + sw {
                let i = (y * w + x) * 4;
                data[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], alpha]);
            }
        }
    }
    WorkingImage::from_samples(width, height, w * 4, data).expect("alpha_edge")
}

/// 窗口内 Y 的峰谷差。
fn pv(out: &WorkingImage, win: (u32, u32, u32, u32)) -> f64 {
    let (x0, y0, w, h) = win;
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let px = out.pixel(x, y).expect("pixel");
            let y_ = y_of([f64::from(px[0]), f64::from(px[1]), f64::from(px[2])]);
            lo = lo.min(y_);
            hi = hi.max(y_);
        }
    }
    hi - lo
}

/// 窗口内 Y 均值。
fn mean_y(out: &WorkingImage, win: (u32, u32, u32, u32)) -> f64 {
    let (x0, y0, w, h) = win;
    let mut sum = 0f64;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let px = out.pixel(x, y).expect("pixel");
            sum += y_of([f64::from(px[0]), f64::from(px[1]), f64::from(px[2])]);
        }
    }
    sum / f64::from(w * h)
}

/// 窗口内两幅输出逐像素 |ΔY| 最大值（守卫判据）。
fn max_dy(a: &WorkingImage, b: &WorkingImage, win: (u32, u32, u32, u32)) -> f64 {
    let (x0, y0, w, h) = win;
    let mut worst = 0f64;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let pa = a.pixel(x, y).expect("pixel");
            let pb = b.pixel(x, y).expect("pixel");
            let dy = (y_of([f64::from(pa[0]), f64::from(pa[1]), f64::from(pa[2])])
                - y_of([f64::from(pb[0]), f64::from(pb[1]), f64::from(pb[2])]))
            .abs();
            worst = worst.max(dy);
        }
    }
    worst
}

#[test]
fn b07_quantities_recompute_from_frozen_windows() {
    let m = manifest();
    let fixtures = &m["fixtures"];
    let wave4 = &fixtures["wave_p4"];
    let wave32 = &fixtures["wave_p32"];
    let fog = &fixtures["fog"];
    let alpha = &fixtures["alpha_edge"];

    let win4 = window_of(&wave4["window"]);
    let win32 = window_of(&wave32["window"]);
    let (p4, a4, o4) = (
        wave4["period_px"].as_f64().expect("period"),
        wave4["wave"]["amplitude"].as_f64().expect("amp"),
        wave4["wave"]["offset"].as_f64().expect("offset"),
    );
    let img4 = wave_image(
        wave4["size"][0].as_u64().expect("w") as u32,
        wave4["size"][1].as_u64().expect("h") as u32,
        p4,
        a4,
        o4,
    );
    let img32 = wave_image(
        wave32["size"][0].as_u64().expect("w") as u32,
        wave32["size"][1].as_u64().expect("h") as u32,
        wave32["period_px"].as_f64().expect("period"),
        wave32["wave"]["amplitude"].as_f64().expect("amp"),
        wave32["wave"]["offset"].as_f64().expect("offset"),
    );

    // 余弦纹振幅与相位先与 manifest 公式复核（x=0 相位 0、振幅 .08、中值 .35）。
    let px0 = img4.pixel(0, 0).expect("pixel")[0];
    assert!((f64::from(px0) - (o4 + a4)).abs() <= 1e-6, "x=0 必须是波峰");
    let px1 = img4.pixel(1, 0).expect("pixel")[0];
    assert!(
        (f64::from(px1) - (o4 + a4 * (std::f64::consts::PI / 2.0).cos())).abs() <= 1e-6,
        "x=1 必须按余弦取值"
    );

    let neutral4 = run(&[], &img4);
    let neutral32 = run(&[], &img32);
    let pv0_4 = pv(&neutral4, win4);
    let pv0_32 = pv(&neutral32, win32);
    assert!((pv0_4 - 2.0 * a4).abs() <= 1e-6, "默认峰谷差必须是 2×振幅");

    // 纹理：4 px 响应随符号反向，且绝对响应 ≥ 32 px 的 2 倍。
    let mut d_tex = [0f64; 2];
    for (i, sign) in [0.5, -0.5].into_iter().enumerate() {
        let d4 = pv(&run(&[("detail.texture", sign)], &img4), win4) - pv0_4;
        let d32 = pv(&run(&[("detail.texture", sign)], &img32), win32) - pv0_32;
        assert!(
            f64::signum(d4) == f64::signum(sign),
            "纹理 {sign:+.1}@4px 必须随符号反向: {d4}"
        );
        assert!(
            d4.abs() >= 2.0 * d32.abs(),
            "纹理 4px 绝对响应必须 ≥32px 的 2 倍: {d4} vs {d32}"
        );
        d_tex[i] = d4;
        println!(
            "T28[engine] texture {sign:+.1}: ΔPV@4={d4:.5} ΔPV@32={d32:.5} ratio={:.2}",
            d4.abs() / d32.abs().max(1e-12)
        );
    }

    // 清晰度：32 px 响应随符号反向，且绝对响应 ≥ 4 px 的 2 倍（4 px 允许负向）。
    let mut d_cla = [0f64; 2];
    for (i, sign) in [0.5, -0.5].into_iter().enumerate() {
        let d4 = pv(&run(&[("detail.clarity", sign)], &img4), win4) - pv0_4;
        let d32 = pv(&run(&[("detail.clarity", sign)], &img32), win32) - pv0_32;
        assert!(
            f64::signum(d32) == f64::signum(sign),
            "清晰度 {sign:+.1}@32px 必须随符号反向: {d32}"
        );
        assert!(
            d32.abs() >= 2.0 * d4.abs(),
            "清晰度 32px 绝对响应必须 ≥4px 的 2 倍: {d32} vs {d4}"
        );
        d_cla[i] = d32;
        println!(
            "T28[engine] clarity {sign:+.1}: ΔPV@32={d32:.5} ΔPV@4={d4:.5} ratio={:.2}",
            d32.abs() / d4.abs().max(1e-12)
        );
    }
    assert!(d_tex[0].abs() > 0.0 && d_cla[0].abs() > 0.0);

    // 平坦窗守卫：清晰度与纹理在平坦 .55 区 ±.5 逐像素 |ΔY| ≤ 1e−6。
    let flat_win = (200u32, 176u32, 32u32, 32u32);
    let fog_img = {
        // fog 夹具：背景 .55，黑保护 .01、白保护 .99 两个窗。
        let (w, h) = (
            fog["size"][0].as_u64().expect("w") as u32,
            fog["size"][1].as_u64().expect("h") as u32,
        );
        let mut img = flat_image(w, h, fog["background_linear"].as_f64().expect("bg"));
        for (key, value) in [
            (
                "guard_black",
                fog["guard_black_linear"].as_f64().expect("black"),
            ),
            (
                "guard_white",
                fog["guard_white_linear"].as_f64().expect("white"),
            ),
        ] {
            let (x, y, rw, rh) = window_of(&fog["windows"][key]);
            for yy in y..y + rh {
                for xx in x..x + rw {
                    img.set_pixel(xx, yy, [value as f32, value as f32, value as f32, 1.0]);
                }
            }
        }
        img
    };
    let neutral_fog = run(&[], &fog_img);
    for op in ["detail.texture", "detail.clarity"] {
        for sign in [0.5, -0.5] {
            let out = run(&[(op, sign)], &fog_img);
            let worst = max_dy(&out, &neutral_fog, flat_win);
            assert!(worst <= 1e-6, "{op} {sign:+.1} 平坦窗必须不动: {worst}");
        }
    }
    println!("T28[engine] texture/clarity 平坦窗 ±.5 |ΔY|≤1e-6 通过");

    // 雾幕：灰雾 .55 的 ±.5 均值变化 ≥.02；黑 .01 与白 .99 保护窗不动。
    let haze_win = window_of(&fog["windows"]["haze"]);
    let black_win = window_of(&fog["windows"]["guard_black"]);
    let white_win = window_of(&fog["windows"]["guard_white"]);
    let mean0 = mean_y(&neutral_fog, haze_win);
    for sign in [0.5, -0.5] {
        let out = run(&[("detail.dehaze", sign)], &fog_img);
        let delta = mean_y(&out, haze_win) - mean0;
        assert!(
            f64::signum(delta) == -f64::signum(sign) && delta.abs() >= 0.02,
            "去雾 {sign:+.1} 对灰雾 .55 的均值变化必须 ≥.02 且反向: {delta}"
        );
        for (name, win) in [("黑", black_win), ("白", white_win)] {
            let worst = max_dy(&out, &neutral_fog, win);
            assert!(
                worst <= 1e-6,
                "去雾 {sign:+.1} {name}保护窗必须不动: {worst}"
            );
        }
        println!("T28[engine] dehaze {sign:+.1}: 灰雾 ΔY={delta:.4} 黑/白守卫不动");
    }

    // alpha 条带（贴源边）：三项 ±.5 的 alpha 与全透明 RGB 原样。
    let alpha_img = alpha_edge_image(
        &alpha["strips"],
        alpha["size"][0].as_u64().expect("w") as u32,
        alpha["size"][1].as_u64().expect("h") as u32,
    );
    let neutral_alpha = run(&[], &alpha_img);
    for op in ["detail.texture", "detail.clarity", "detail.dehaze"] {
        for sign in [0.5, -0.5] {
            let out = run(&[(op, sign)], &alpha_img);
            let (w, h) = (
                alpha["size"][0].as_u64().expect("w") as u32,
                alpha["size"][1].as_u64().expect("h") as u32,
            );
            for y in 0..h {
                for x in 0..w {
                    let pin = neutral_alpha.pixel(x, y).expect("pixel");
                    let pout = out.pixel(x, y).expect("pixel");
                    assert_eq!(pout[3], pin[3], "{op} {sign:+.1} alpha 在 ({x},{y}) 变化");
                    if pin[3] == 0.0 {
                        assert!(
                            pout[0] == 0.0 && pout[1] == 0.0 && pout[2] == 0.0,
                            "{op} {sign:+.1} 全透明 RGB 在 ({x},{y}) 非零"
                        );
                    }
                }
            }
        }
    }
    println!("T28[engine] alpha 0/1⁄65535/0.5/1 三项 ±.5 原样，A=0 恒零");

    // 源块交界：300×40 波形跨 x=256 块界，Region 与 Full 同坐标逐位相同。
    let wide = wave_image(300, 40, 4.0, a4, o4);
    let region = PixelRegion {
        x: 240,
        y: 8,
        width: 60,
        height: 24,
    };
    let full = run(&[("detail.texture", 0.5)], &wide);
    let tile = run_region(&[("detail.texture", 0.5)], &wide, region);
    for y in 0..region.height {
        for x in 0..region.width {
            let pf = full.pixel(region.x + x, region.y + y).expect("pixel");
            let pr = tile.pixel(x, y).expect("pixel");
            assert_eq!(pf, pr, "跨块界 Region vs Full 差在 ({x},{y})");
        }
    }
    println!("T28[engine] Region(240,8,60×24) 跨 x=256 源块界与 Full 逐位相同");
}

// ---------- 服务级与真图（#[ignore]） ----------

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

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-t28-{tag}-{}-{n}", std::process::id()));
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

fn set_param(service: &EditorService, key: &str, value: f64) {
    service
        .set_param(key, ParamValue::F32(value as f32))
        .unwrap_or_else(|e| panic!("参数 {key} 应被接纳: {e}"));
}

/// sRGB8 帧在窗口内的线性 Y 峰谷差（sRGB EOTF 独立解码）。
fn pv_srgb(frame: &Srgb8, win: (u32, u32, u32, u32)) -> f64 {
    let (x0, y0, w, h) = win;
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let i = ((y * frame.width + x) * 4) as usize;
            let c = [
                srgb_eotf(f64::from(frame.rgba[i]) / 255.0),
                srgb_eotf(f64::from(frame.rgba[i + 1]) / 255.0),
                srgb_eotf(f64::from(frame.rgba[i + 2]) / 255.0),
            ];
            let y_ = y_of(c);
            lo = lo.min(y_);
            hi = hi.max(y_);
        }
    }
    hi - lo
}

/// sRGB8 帧在窗口内的线性 Y 均值。
fn mean_y_srgb(frame: &Srgb8, win: (u32, u32, u32, u32)) -> f64 {
    let (x0, y0, w, h) = win;
    let mut sum = 0f64;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let i = ((y * frame.width + x) * 4) as usize;
            sum += y_of([
                srgb_eotf(f64::from(frame.rgba[i]) / 255.0),
                srgb_eotf(f64::from(frame.rgba[i + 1]) / 255.0),
                srgb_eotf(f64::from(frame.rgba[i + 2]) / 255.0),
            ]);
        }
    }
    sum / f64::from(w * h)
}

fn frame_bytes_equal(a: &Srgb8, b: &Srgb8, win: (u32, u32, u32, u32)) -> bool {
    let (x0, y0, w, h) = win;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let i = ((y * a.width + x) * 4) as usize;
            if a.rgba[i..i + 4] != b.rgba[i..i + 4] {
                return false;
            }
        }
    }
    true
}

/// 冻结夹具经真实管线（16-bit 解码 → 执行 → sRGB8）后的可测量判据。
#[test]
#[ignore = "需要本机 c05 冻结夹具：artifacts/c05-fixtures/（由 fixtures/tools/gen_c05_fixtures.py 生成）"]
fn frozen_fixtures_survive_the_service_pipeline() {
    let m = manifest();
    let fixtures = &m["fixtures"];
    let dir = workdir("fixtures");
    let fixture_dir = repo_root().join("artifacts/c05-fixtures");

    // 按登记 SHA-256 复算后才使用。
    for name in ["wave_p4", "wave_p32", "fog", "alpha_edge"] {
        let file = fixtures[name]["file"].as_str().expect("file");
        let path = fixture_dir.join(file);
        assert!(path.exists(), "缺少冻结夹具: {}", path.display());
        assert_eq!(
            sha256_of(&path),
            fixtures[name]["sha256"].as_str().expect("sha"),
            "夹具 {file} 与登记摘要不符"
        );
    }

    let open = |service: &EditorService, name: &str| {
        let path = fixture_dir.join(fixtures[name]["file"].as_str().expect("file"));
        service.open(&path).expect("打开夹具");
    };

    // 波形夹具：纹理@4 反号且响应 > 纹理@32；清晰度@32 反号且响应 > 清晰度@4。
    // （严格 ≥2× 在工作值精度判，见 b07_quantities_recompute_from_frozen_windows。）
    let service = EditorService::new();
    open(&service, "wave_p4");
    let win4 = window_of(&fixtures["wave_p4"]["window"]);
    let full4 = RenderTarget::Full;
    let neutral4 = capture(&service, 1, full4);
    let pv0_4 = pv_srgb(&neutral4, win4);
    let mut seq = 2u64;
    let mut d_tex4 = [0f64; 2];
    let mut d_cla4 = [0f64; 2];
    for (i, sign) in [0.5, -0.5].into_iter().enumerate() {
        set_param(&service, "detail.texture", sign);
        let _ = service.commit().expect("提交纹理");
        let frame = capture(&service, seq, full4);
        seq += 1;
        d_tex4[i] = pv_srgb(&frame, win4) - pv0_4;
        set_param(&service, "detail.texture", 0.0);
        set_param(&service, "detail.clarity", sign);
        let _ = service.commit().expect("提交清晰度");
        let frame = capture(&service, seq, full4);
        seq += 1;
        d_cla4[i] = pv_srgb(&frame, win4) - pv0_4;
        set_param(&service, "detail.texture", 0.0);
        set_param(&service, "detail.clarity", 0.0);
        let _ = service.commit().expect("复位质感");
        let back = capture(&service, seq, full4);
        seq += 1;
        assert_eq!(back, neutral4, "质感复位必须逐字节回中性");
    }
    assert!(
        d_tex4[0] > 0.0 && d_tex4[1] < 0.0,
        "纹理@4 反号: {d_tex4:?}"
    );
    println!("T28[service] wave_p4 纹理 ΔPV={d_tex4:?} 清晰度 ΔPV={d_cla4:?}");

    open(&service, "wave_p32");
    let win32 = window_of(&fixtures["wave_p32"]["window"]);
    let full32 = RenderTarget::Full;
    let neutral32 = capture(&service, seq, full32);
    seq += 1;
    let pv0_32 = pv_srgb(&neutral32, win32);
    let mut d_cla32 = [0f64; 2];
    let mut d_tex32 = [0f64; 2];
    for (i, sign) in [0.5, -0.5].into_iter().enumerate() {
        set_param(&service, "detail.clarity", sign);
        let _ = service.commit().expect("提交清晰度");
        let frame = capture(&service, seq, full32);
        seq += 1;
        d_cla32[i] = pv_srgb(&frame, win32) - pv0_32;
        set_param(&service, "detail.clarity", 0.0);
        set_param(&service, "detail.texture", sign);
        let _ = service.commit().expect("提交纹理");
        let frame = capture(&service, seq, full32);
        seq += 1;
        d_tex32[i] = pv_srgb(&frame, win32) - pv0_32;
        set_param(&service, "detail.clarity", 0.0);
        set_param(&service, "detail.texture", 0.0);
        let _ = service.commit().expect("复位质感");
        let back = capture(&service, seq, full32);
        seq += 1;
        assert_eq!(back, neutral32, "质感复位必须逐字节回中性");
    }
    assert!(
        d_cla32[0] > 0.0 && d_cla32[1] < 0.0,
        "清晰度@32 反号: {d_cla32:?}"
    );
    // 8-bit 精度只断言尺度序关系（严格 ≥2× 在工作值精度，见引擎级用例）。
    assert!(
        d_tex4[0].abs() > d_tex32[0].abs(),
        "纹理 4px 响应必须大于 32px（8-bit 序关系）: {d_tex4:?} vs {d_tex32:?}"
    );
    assert!(
        d_cla32[0].abs() > d_cla4[0].abs(),
        "清晰度 32px 响应必须大于 4px（8-bit 序关系）: {d_cla32:?} vs {d_cla4:?}"
    );
    println!("T28[service] wave_p32 清晰度 ΔPV={d_cla32:?} 纹理 ΔPV={d_tex32:?}");

    // 雾幕夹具：±.5 均值变化 ≥.02；黑/白保护窗与平坦背景窗逐字节不动。
    open(&service, "fog");
    let haze_win = window_of(&fixtures["fog"]["windows"]["haze"]);
    let black_win = window_of(&fixtures["fog"]["windows"]["guard_black"]);
    let white_win = window_of(&fixtures["fog"]["windows"]["guard_white"]);
    let flat_win = (200u32, 176u32, 32u32, 32u32);
    let full_fog = RenderTarget::Full;
    let neutral_fog = capture(&service, seq, full_fog);
    seq += 1;
    let mean0 = mean_y_srgb(&neutral_fog, haze_win);
    for sign in [0.5, -0.5] {
        set_param(&service, "detail.dehaze", sign);
        let _ = service.commit().expect("提交去雾");
        let frame = capture(&service, seq, full_fog);
        seq += 1;
        let delta = mean_y_srgb(&frame, haze_win) - mean0;
        assert!(
            f64::signum(delta) == -f64::signum(sign) && delta.abs() >= 0.02,
            "去雾 {sign:+.1} 灰雾均值变化必须 ≥.02 且反向: {delta}"
        );
        for (name, win) in [("黑", black_win), ("白", white_win)] {
            assert!(
                frame_bytes_equal(&frame, &neutral_fog, win),
                "去雾 {sign:+.1} {name}保护窗必须逐字节不动"
            );
        }
        println!("T28[service] dehaze {sign:+.1}: 灰雾 ΔY={delta:.4} 守卫窗逐字节不动");
        set_param(&service, "detail.dehaze", 0.0);
        let _ = service.commit().expect("复位去雾");
        let back = capture(&service, seq, full_fog);
        seq += 1;
        assert_eq!(back, neutral_fog, "去雾复位必须逐字节回中性");
    }

    // alpha 条带：三项 ±.5 的输出 alpha 与中性逐字节一致，全透明 RGB 保持 0。
    open(&service, "alpha_edge");
    let (aw, ah) = (
        fixtures["alpha_edge"]["size"][0].as_u64().expect("w") as u32,
        fixtures["alpha_edge"]["size"][1].as_u64().expect("h") as u32,
    );
    let full_a = RenderTarget::Full;
    let neutral_a = capture(&service, seq, full_a);
    seq += 1;
    // 「A=0 恒零」以 manifest 的 alpha code==0 条带为准（1/65535 条带输出 8-bit
    // alpha 也是 0，但工作 alpha 非零，RGB 允许非零）。
    let mut transparent = vec![false; aw as usize];
    for strip in fixtures["alpha_edge"]["strips"].as_array().expect("strips") {
        let x0 = strip["x"].as_u64().expect("x") as usize;
        let sw = strip["w"].as_u64().expect("w") as usize;
        if strip["rgba16"][3].as_u64().expect("a") == 0 {
            for slot in &mut transparent[x0..x0 + sw] {
                *slot = true;
            }
        }
    }
    for op in ["detail.texture", "detail.clarity", "detail.dehaze"] {
        for sign in [0.5, -0.5] {
            set_param(&service, op, sign);
            let _ = service.commit().expect("提交质感");
            let frame = capture(&service, seq, full_a);
            seq += 1;
            for y in 0..ah {
                for x in 0..aw {
                    let i = ((y * aw + x) * 4) as usize;
                    assert_eq!(
                        frame.rgba[i + 3],
                        neutral_a.rgba[i + 3],
                        "{op} {sign:+.1} alpha 在 ({x},{y}) 变化"
                    );
                    if transparent[x as usize] {
                        assert!(
                            frame.rgba[i] == 0 && frame.rgba[i + 1] == 0 && frame.rgba[i + 2] == 0,
                            "{op} {sign:+.1} 全透明 RGB 在 ({x},{y}) 非零"
                        );
                    }
                }
            }
            set_param(&service, op, 0.0);
            let _ = service.commit().expect("复位质感");
            let back = capture(&service, seq, full_a);
            seq += 1;
            assert_eq!(back, neutral_a, "质感复位必须逐字节回中性");
        }
    }
    println!("T28[service] alpha_edge 三项 ±.5 alpha 原样、A=0 恒零、复位逐字节");

    // 平坦背景窗：清晰度与纹理 ±.5 逐字节不动（引擎级 |ΔY|≤1e−6 的管线对应）。
    open(&service, "fog");
    let neutral_fog = capture(&service, seq, full_fog);
    seq += 1;
    for op in ["detail.texture", "detail.clarity"] {
        for sign in [0.5, -0.5] {
            set_param(&service, op, sign);
            let _ = service.commit().expect("提交质感");
            let frame = capture(&service, seq, full_fog);
            seq += 1;
            assert!(
                frame_bytes_equal(&frame, &neutral_fog, flat_win),
                "{op} {sign:+.1} 平坦背景窗必须逐字节不动"
            );
            set_param(&service, op, 0.0);
            let _ = service.commit().expect("复位质感");
            let back = capture(&service, seq, full_fog);
            seq += 1;
            assert_eq!(back, neutral_fog, "质感复位必须逐字节回中性");
        }
    }
    println!("T28[service] texture/clarity 平坦背景窗 ±.5 逐字节不动");
    std::fs::remove_dir_all(&dir).ok();
}

/// 水平梯度能量（线性 Y）：纹理／清晰度方向的体验度量。
fn grad_energy(frame: &Srgb8) -> f64 {
    let mut sum = 0f64;
    let mut count = 0u64;
    for y in 0..frame.height {
        for x in 0..frame.width - 1 {
            let i = ((y * frame.width + x) * 4) as usize;
            let j = ((y * frame.width + x + 1) * 4) as usize;
            let y1 = y_of([
                srgb_eotf(f64::from(frame.rgba[i]) / 255.0),
                srgb_eotf(f64::from(frame.rgba[i + 1]) / 255.0),
                srgb_eotf(f64::from(frame.rgba[i + 2]) / 255.0),
            ]);
            let y2 = y_of([
                srgb_eotf(f64::from(frame.rgba[j]) / 255.0),
                srgb_eotf(f64::from(frame.rgba[j + 1]) / 255.0),
                srgb_eotf(f64::from(frame.rgba[j + 2]) / 255.0),
            ]);
            sum += (y2 - y1).abs();
            count += 1;
        }
    }
    sum / count as f64
}

fn save_png(frame: &Srgb8, path: &Path) {
    let img = image::RgbaImage::from_fn(frame.width, frame.height, |x, y| {
        let i = ((y * frame.width + x) * 4) as usize;
        image::Rgba([
            frame.rgba[i],
            frame.rgba[i + 1],
            frame.rgba[i + 2],
            frame.rgba[i + 3],
        ])
    });
    img.save(path).expect("写截图");
}

/// 两张真片的三质感 ±0.5 截图与方向度量（体验补充，定量断言在夹具用例）。
#[test]
#[ignore = "真实样片：需 datasets/proto-photos/DSC_0055.JPG 与 datasets/raw-samples/_DSC3073.NEF"]
fn real_photos_texture_screenshots() {
    let shots = repo_root().join("artifacts/c05-verification/t28-shots");
    std::fs::create_dir_all(&shots).expect("截图目录");

    let photos = [
        (
            "ordinary",
            std::env::var("C05_ORDINARY").map_or_else(
                |_| repo_root().join("datasets/proto-photos/DSC_0055.JPG"),
                PathBuf::from,
            ),
            PixelRegion {
                x: 1200,
                y: 1000,
                width: 800,
                height: 600,
            },
        ),
        (
            "raw",
            std::env::var("C05_RAW").map_or_else(
                |_| repo_root().join("datasets/raw-samples/_DSC3073.NEF"),
                PathBuf::from,
            ),
            PixelRegion {
                x: 2000,
                y: 1400,
                width: 800,
                height: 600,
            },
        ),
    ];
    for (tag, source, region) in photos {
        assert!(source.exists(), "缺少真片: {}", source.display());
        println!(
            "T28[{tag}] sha256={} path={}",
            sha256_of(&source),
            source.display()
        );
        let dir = workdir(tag);
        let service = EditorService::new();
        service.open(&source).expect("打开真片");
        let target = RenderTarget::Region(region);
        let mut seq = 1u64;
        let neutral = capture(&service, seq, target);
        seq += 1;
        save_png(&neutral, &shots.join(format!("{tag}-neutral.png")));
        for (op, metric) in [
            ("detail.texture", "grad"),
            ("detail.clarity", "grad"),
            ("detail.dehaze", "mean_y"),
        ] {
            set_param(&service, op, 0.5);
            let _ = service.commit().expect("提交正向");
            let pos = capture(&service, seq, target);
            seq += 1;
            set_param(&service, op, -0.5);
            let _ = service.commit().expect("提交负向");
            let neg = capture(&service, seq, target);
            seq += 1;
            set_param(&service, op, 0.0);
            let _ = service.commit().expect("复位");
            let back = capture(&service, seq, target);
            seq += 1;
            assert_eq!(back, neutral, "{op} 复位必须逐字节回中性");
            assert_ne!(pos, neutral, "{op} +.5 必须可见");
            assert_ne!(neg, neutral, "{op} −.5 必须可见");
            assert_ne!(pos, neg, "{op} 正负必须不同");
            let name = op.strip_prefix("detail.").expect("op name");
            save_png(&pos, &shots.join(format!("{tag}-{name}-pos.png")));
            save_png(&neg, &shots.join(format!("{tag}-{name}-neg.png")));
            let measure = |frame: &Srgb8| {
                if metric == "grad" {
                    grad_energy(frame)
                } else {
                    mean_y_srgb(frame, (0, 0, region.width, region.height))
                }
            };
            let (e0, ep, en) = (measure(&neutral), measure(&pos), measure(&neg));
            println!(
                "T28[{tag}] {name}: +.5={ep:.5} 0={e0:.5} −.5={en:.5}（{}）",
                if metric == "grad" {
                    "梯度能量"
                } else {
                    "均值 Y"
                }
            );
            if metric == "grad" {
                assert!(
                    ep > e0 && en < e0,
                    "{tag} {name} 梯度能量方向应随符号变化: {ep} / {e0} / {en}"
                );
            } else {
                assert!(
                    ep < e0 && en > e0,
                    "{tag} {name} 均值 Y 方向应随符号变化: {ep} / {e0} / {en}"
                );
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }
    println!("T28[shots] 截图落盘 {}", shots.display());
}

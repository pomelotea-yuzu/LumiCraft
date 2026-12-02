//! 独立全尺寸显影对照（任务 3.2，V07）。
//!
//! 对照由 `scripts/probes/raw_reference.swift` 生成，**只是测量工具**：它不进运行依赖、
//! 不被产品路径调用，也不与 `raw/apple.rs` 共用一行代码。刻意选了三处不同来避免
//! "自己对自己"：URL 入口（不吃 Rust 字节、不给 hint）、`CIRenderDestination` + `CIRenderTask`
//! （显式钉死 flipped / colorSpace / alphaMode / dithered / clamped）、外加一张 8-bit sRGB PNG。
//!
//! 默认 `#[ignore]`：样片与对照产物都不入库。本机执行：
//!
//! ```bash
//! swiftc -O scripts/probes/raw_reference.swift -o /tmp/raw_ref
//! mkdir -p artifacts/c03-raw-ref
//! /tmp/raw_ref datasets/raw-samples/_DSC3505.NEF artifacts/c03-raw-ref
//! /tmp/raw_ref datasets/raw-samples/_DSC6640.NEF artifacts/c03-raw-ref
//! /tmp/raw_ref ~/Pictures/精选/_DSC2916.NEF artifacts/c03-raw-ref
//! cargo test -p lumicraft-io --test raw_reference_e2e -- --ignored --nocapture --test-threads=1
//! ```

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::float_cmp
)]

use std::path::{Path, PathBuf};

use lumicraft_io::{
    DEFAULT_MAX_SOURCE_BYTES, Limits, ReadOnlyInput, VerifiedBytes, inspect, normalize_with,
};
use serde_json::Value;

fn refs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
        .join("artifacts/c03-raw-ref")
}

fn hex(bytes: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

struct Reference {
    stem: String,
    json: Value,
}

fn references() -> Vec<Reference> {
    let dir = refs_dir();
    assert!(
        dir.exists(),
        "缺对照目录 {}：先跑 scripts/probes/raw_reference.swift（任务 3.2 记 blocked，不当通过）",
        dir.display()
    );
    let mut out = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("read refs dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "{} 下没有对照 JSON", dir.display());
    for path in entries {
        let text = std::fs::read_to_string(&path).unwrap();
        let json: Value = serde_json::from_str(&text).unwrap();
        out.push(Reference {
            stem: path.file_stem().unwrap().to_string_lossy().into_owned(),
            json,
        });
    }
    out
}

/// 对照里登记的 NEF 原片，按 SHA-256 复算后才使用。
/// 返回工作像素与 `inspect` 给出的 RAW 诊断。
fn developed(reference: &Reference) -> (lumicraft_core::WorkingImage, lumicraft_io::RawInfo) {
    let input = reference.json["input"]
        .as_str()
        .unwrap_or_else(|| panic!("{} 缺 input 路径", reference.stem));
    let registered = reference.json["sha256"].as_str().unwrap_or("");
    let raw = ReadOnlyInput::open(Path::new(input), DEFAULT_MAX_SOURCE_BYTES)
        .unwrap_or_else(|e| panic!("{} 原片读不出去（{e}）", reference.stem));
    assert_eq!(
        hex(raw.identity().as_bytes()),
        registered,
        "{} 的原片与对照登记不一致",
        reference.stem
    );
    let bytes = VerifiedBytes::establish(raw);
    let limits = Limits::default();
    let source = inspect(&bytes, &limits).expect("真实 RAW 应可 inspect");
    let image = normalize_with(&source, &bytes, &limits).expect("真实 RAW 应可显影");
    (image, source.raw.unwrap())
}

#[test]
#[ignore = "需要本机样片与 raw_reference.swift 的对照产物"]
fn adapter_matches_the_independent_reference_at_asymmetric_anchors() {
    // 锚点是刻意选的不点对称位置：四个角、中心、以及三处偏心点。行序反了、转了两次、
    // 或者拿到的是没转向的内嵌预览，都会在这里露出来。
    let mut worst = 0f32;
    let mut worst_where = String::new();
    let mut checked = 0usize;
    for reference in references() {
        let (image, raw) = developed(&reference);
        let ext = reference.json["output_extent"].as_array().unwrap();
        let (ew, eh) = (
            ext[0].as_u64().unwrap() as u32,
            ext[1].as_u64().unwrap() as u32,
        );
        assert_eq!(
            (image.width(), image.height()),
            (ew, eh),
            "{} 有效尺寸与对照不符",
            reference.stem
        );
        let native = reference.json["native_size"].as_array().unwrap();
        assert_eq!(
            (
                native[0].as_u64().unwrap() as u32,
                native[1].as_u64().unwrap() as u32
            ),
            (raw.native_size.0, raw.native_size.1),
            "{} 原生尺寸与对照不符",
            reference.stem
        );
        for anchor in reference.json["anchors"].as_array().unwrap() {
            let x = anchor["x"].as_u64().unwrap() as u32;
            let y = anchor["y"].as_u64().unwrap() as u32;
            let want = anchor["rgba"].as_array().unwrap();
            let got = image
                .pixel(x, y)
                .unwrap_or_else(|| panic!("{} 锚点 ({x},{y}) 越界", reference.stem));
            for c in 0..4 {
                let d = (got[c] - want[c].as_f64().unwrap() as f32).abs();
                if d > worst {
                    worst = d;
                    worst_where = format!("{} ({x},{y}) 通道 {c}", reference.stem);
                }
                checked += 1;
            }
        }
    }
    println!("浮点锚点比对：{checked} 个样本，最大偏差 {worst:.3e} @ {worst_where}");
    // 同一解码器、两条渲染路径：偏差应在浮点累加噪声量级，而不是"看着差不多"
    assert!(worst < 2e-3, "锚点偏差 {worst:.3e} 过大 @ {worst_where}");
}

#[test]
#[ignore = "需要本机样片与 raw_reference.swift 的对照产物"]
fn reference_png_pins_row_order_and_orientation() {
    // PNG 只用来钉**几何**：`writePNGRepresentation` 是又一条 8-bit 输出路径，本机实测它与
    // RGBAf 工作值在饱和／高频处可差到 12 码值（区块均值 3–10），所以不能逐码值等价比对。
    // 真正的判据是判决式的：同一张图按"首行=顶行"和"首行=底行"两种解释各比一次，
    // 恒等解释必须远胜翻转解释——行序反了会立刻输在这里，而不是靠放宽容差蒙过去。
    let grid = 40u32;
    let mut report = Vec::new();
    for reference in references() {
        let (image, _) = developed(&reference);
        let png = image::open(reference.json["png"].as_str().unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(
            (png.width(), png.height()),
            (image.width(), image.height()),
            "{} PNG 尺寸与显影结果不符",
            reference.stem
        );
        let mut identity = 0f64;
        let mut flipped = 0f64;
        let mut n = 0f64;
        for gy in 0..grid {
            for gx in 0..grid {
                let x = (u64::from(gx + 1) * u64::from(image.width()) / u64::from(grid + 1)) as u32;
                let y =
                    (u64::from(gy + 1) * u64::from(image.height()) / u64::from(grid + 1)) as u32;
                let Some(px) = image.pixel(x, y) else {
                    continue;
                };
                let ours = [
                    i32::from(lumicraft_io::icc::encode_u8(px[0])),
                    i32::from(lumicraft_io::icc::encode_u8(px[1])),
                    i32::from(lumicraft_io::icc::encode_u8(px[2])),
                ];
                let here = png.get_pixel(x, y).0;
                // 首行当底行读：纵向镜像
                let there = png.get_pixel(x, image.height() - 1 - y).0;
                for c in 0..3 {
                    identity += f64::from((ours[c] - i32::from(here[c])).unsigned_abs());
                    flipped += f64::from((ours[c] - i32::from(there[c])).unsigned_abs());
                }
                n += 1.0;
            }
        }
        let id_mean = identity / n / 3.0;
        let fl_mean = flipped / n / 3.0;
        report.push(format!(
            "{} 网格 {} 点：恒等 {id_mean:.2} 码值 vs 翻行 {fl_mean:.2} 码值",
            reference.stem, n
        ));
        // 本机实测恒等解释 1.1–2.3 码值；这条上限只拦"整体错位或编码走岔"，
        // 色彩等价门槛归 V05／V13，不在这里冒充。
        assert!(
            id_mean < 6.0,
            "{} 恒等解释都差 {id_mean:.2} 码值，几何或编码有问题",
            reference.stem
        );
        assert!(
            id_mean * 4.0 < fl_mean,
            "{} 翻行解释 ({fl_mean:.2}) 并不比恒等 ({id_mean:.2}) 差，行序未被钉住",
            reference.stem
        );
    }
    for line in &report {
        println!("{line}");
    }
}

#[test]
#[ignore = "需要本机样片与 raw_reference.swift 的对照产物"]
fn developed_pixels_are_not_the_embedded_preview() {
    // "可用内嵌预览的差异"：对照自己算出的差异就是证据，与被测接缝无关。
    let mut count = 0usize;
    for reference in references() {
        let diff = &reference.json["preview_diff"];
        assert_eq!(
            diff["identical_to_preview"].as_f64().unwrap(),
            0.0,
            "{} 的显影结果与内嵌预览相同",
            reference.stem
        );
        let max_abs = diff["max_abs"].as_f64().unwrap() as f32;
        let mean_abs = diff["mean_abs"].as_f64().unwrap() as f32;
        println!(
            "{} 预览差 max={max_abs:.4} mean={mean_abs:.4} 采样={}",
            reference.stem,
            diff["samples"].as_f64().unwrap() as u64
        );
        assert!(
            max_abs > 0.05,
            "{} 与预览差异过小（{max_abs}）",
            reference.stem
        );
        count += 1;
    }
    assert_eq!(count, 3, "应有三份样片对照");
    // R-C：IFD0 方向 6，输出已转成竖幅，而内嵌预览仍是传感器横向。
    // 两者不同向 ⇒ 方向由显影应用，且只应用了一次。
    let rc = references()
        .into_iter()
        .find(|r| r.stem == "_DSC2916")
        .expect("缺 R-C 对照");
    let out = rc.json["output_extent"].as_array().unwrap();
    let prev = rc.json["preview_extent"].as_array().unwrap();
    let (ow, oh) = (out[0].as_u64().unwrap(), out[1].as_u64().unwrap());
    let (pw, ph) = (prev[0].as_u64().unwrap(), prev[1].as_u64().unwrap());
    assert_eq!(
        (ow, oh),
        (ph, pw),
        "R-C 输出应是预览的转置，实际输出 {ow}x{oh} 预览 {pw}x{ph}"
    );
}

#[test]
#[ignore = "需要本机样片与 raw_reference.swift 的对照产物"]
fn reference_records_defaults_and_neutral_baseline() {
    // 零调整基准取"解码器原始中性值"，不是任何 UI 数字（选型 §4）。3.4 直接吃这两个数。
    for reference in references() {
        let d = &reference.json["default_settings"];
        let n = &reference.json["neutral"];
        println!(
            "{} 默认: exposure={} baseline={} neutral={}K/{} orient={}",
            reference.stem,
            d["exposure"].as_f64().unwrap(),
            d["baselineExposure"].as_f64().unwrap(),
            n["temperature"].as_f64().unwrap(),
            n["tint"].as_f64().unwrap(),
            reference.json["exif_orientation"].as_u64().unwrap(),
        );
        assert_eq!(d["exposure"].as_f64().unwrap(), 0.0, "默认曝光应为 0");
        assert!(
            n["temperature"].as_f64().unwrap() > 1000.0,
            "中性色温应为开尔文量级"
        );
    }
}

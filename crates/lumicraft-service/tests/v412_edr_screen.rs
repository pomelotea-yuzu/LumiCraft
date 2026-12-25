//! V4-12/13 · 原生 EDR 实屏截图（screencapture -H 产出的 10 位 HEIC）与 SDR 模拟截图回读。
//!
//! `V412_EDR_DIR=artifacts/v4-12-verification/task13/edr-screen \
//!  cargo test -p lumicraft-service --test v412_edr_screen -- --ignored --nocapture`
//! 截图几何来自同一页面的 production.jsonl geometry 行。

#![cfg(target_os = "macos")]
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::format_collect,
    reason = "实屏截图与固定阶梯坐标核对是证据；数值均为有限像素与日志字段"
)]

use std::path::PathBuf;

use lumicraft_io::AppleHeicReader;
use serde_json::{Value, json};

fn output_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("V412_EDR_DIR").expect("V412_EDR_DIR"))
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn patch_linear(samples: &[f32], width: u32, cx: u32, cy: u32) -> [f32; 3] {
    let mut sum = [0.0f64; 3];
    let mut count = 0u32;
    for dy in -2i32..=2 {
        for dx in -2i32..=2 {
            let px = cx as i32 + dx;
            let py = cy as i32 + dy;
            if px < 0 || py < 0 || px >= width as i32 {
                continue;
            }
            let offset = ((py as u32 * width + px as u32) * 4) as usize;
            for channel in 0..3 {
                sum[channel] += f64::from(samples[offset + channel]);
            }
            count += 1;
        }
    }
    let n = f64::from(count.max(1));
    [
        (sum[0] / n) as f32,
        (sum[1] / n) as f32,
        (sum[2] / n) as f32,
    ]
}

fn patch_base(samples: &[u16], width: u32, cx: u32, cy: u32) -> [f32; 3] {
    let mut sum = [0.0f64; 3];
    let mut count = 0u32;
    for dy in -2i32..=2 {
        for dx in -2i32..=2 {
            let px = cx as i32 + dx;
            let py = cy as i32 + dy;
            if px < 0 || py < 0 || px >= width as i32 {
                continue;
            }
            let offset = ((py as u32 * width + px as u32) * 4) as usize;
            for channel in 0..3 {
                sum[channel] += f64::from(samples[offset + channel]) / 65535.0;
            }
            count += 1;
        }
    }
    let n = f64::from(count.max(1));
    [
        (sum[0] / n) as f32,
        (sum[1] / n) as f32,
        (sum[2] / n) as f32,
    ]
}

fn screen_patch_xy(geometry: &Value, src_x: u32, src_y: u32) -> (u32, u32) {
    let window = &geometry["window"];
    let dom = &geometry["dom"];
    let canvas = &dom["canvas"];
    let mapping = &dom["mapping"];
    let scale = window["scale"].as_f64().unwrap_or(1.0);
    let wx = window["x"].as_f64().unwrap_or(0.0);
    let wy = window["y"].as_f64().unwrap_or(0.0);
    let left = canvas["left"].as_f64().unwrap_or(0.0);
    let top = canvas["top"].as_f64().unwrap_or(0.0);
    let dx = mapping["dx"].as_f64().unwrap_or(0.0);
    let dy = mapping["dy"].as_f64().unwrap_or(0.0);
    let scale_frame = mapping["scale"].as_f64().unwrap_or(1.0);
    // window.height 为窗口外高、innerHeight 为 WebView 视口高；差值即标题栏偏移。
    let titlebar =
        window["height"].as_f64().unwrap_or(0.0) - dom["innerHeight"].as_f64().unwrap_or(0.0);
    (
        ((wx + left) * scale + dx + f64::from(src_x) * scale_frame).round() as u32,
        ((wy + titlebar + top) * scale + dy + f64::from(src_y) * scale_frame).round() as u32,
    )
}

#[test]
#[ignore = "需要 macOS 实屏 EDR 截图与 ImageIO HDR 展开"]
fn native_edr_screen_preserves_highlight_ladder_over_sdr_mapping() {
    let dir = output_dir();
    let result: Value =
        serde_json::from_slice(&std::fs::read(dir.join("result.json")).unwrap()).unwrap();
    let geometry = &result["nativeGeometry"];
    let native_path = dir.join("02-native-edr.png");
    let sdr_path = dir.join("05-sdr-mapped.png");
    let native_bytes = std::fs::read(&native_path).unwrap();
    let sdr_bytes = std::fs::read(&sdr_path).unwrap();
    let limits = lumicraft_io::Limits::default();
    let native_probe = AppleHeicReader.probe(&native_bytes, &limits).unwrap();
    let sdr_probe = AppleHeicReader.probe(&sdr_bytes, &limits).unwrap();
    assert_eq!(native_probe.native_size, (3024, 1964));
    assert_eq!(native_probe.depth, Some(10));
    let native = AppleHeicReader
        .decode_hdr_float(&native_bytes, &limits)
        .unwrap();
    let sdr = AppleHeicReader
        .decode_hdr_float(&sdr_bytes, &limits)
        .unwrap();
    let native_base = AppleHeicReader.decode(&native_bytes, &limits).unwrap();
    let sdr_base = AppleHeicReader.decode(&sdr_bytes, &limits).unwrap();
    assert_eq!((native.width, native.height), native_probe.native_size);
    let levels: [(u32, f32); 4] = [(15, 0.25), (45, 1.15), (75, 2.0), (105, 3.5)];
    let y = 33;
    let mut native_patches = Vec::new();
    for (src_x, expected) in levels {
        let (px, py) = screen_patch_xy(geometry, src_x, y);
        let n = patch_linear(&native.samples, native.width, px, py);
        let s = patch_linear(&sdr.samples, sdr.width, px, py);
        let nb = patch_base(&native_base.samples, native_base.width, px, py);
        let sb = patch_base(&sdr_base.samples, sdr_base.width, px, py);
        native_patches.push(json!({
            "srcX": src_x, "expectedWorkLinear": expected,
            "screen": [px, py],
            "nativeRgb": n, "nativeLuma": 0.2126 * n[0] + 0.7152 * n[1] + 0.0722 * n[2],
            "nativeBase": nb,
            "sdrRgb": s, "sdrLuma": 0.2126 * s[0] + 0.7152 * s[1] + 0.0722 * s[2],
            "sdrBase": sb,
        }));
    }
    let luma = |patches: &[Value], key: &str| -> Vec<f64> {
        patches
            .iter()
            .map(|p| p[key].as_f64().unwrap())
            .collect::<Vec<_>>()
    };
    println!(
        "patches: {}",
        serde_json::to_string_pretty(&native_patches).unwrap()
    );
    let nl = luma(&native_patches, "nativeLuma");
    let sl = luma(&native_patches, "sdrLuma");
    assert!(
        nl.windows(2).all(|w| w[0] < w[1]),
        "原生 EDR 实屏应保留四级亮部阶梯: {nl:?}"
    );
    assert!(
        nl[3] > 1.0 && nl[3] > nl[1] * 1.15,
        "原生 EDR 超白高光应高于参考白并拉开相对层次: {nl:?}"
    );
    assert!(
        sl[2] < nl[2] && sl[3] < nl[3],
        "SDR 映射应压缩参考白以上高光: sdr={sl:?}, native={nl:?}"
    );
    assert!(
        sl[3] < 1.0 && sl[0] > 0.1,
        "SDR 映射实屏应落在参考白以内: {sl:?}"
    );
    for (idx, (_, expected)) in levels.iter().enumerate() {
        assert!(
            (nl[idx] - f64::from(*expected)).abs() < 0.15,
            "原生 EDR 实屏第 {idx} 级应接近工作图读数 {expected}: {nl:?}"
        );
    }
    assert!(
        native_probe.has_iso_gain_map || native_probe.has_apple_gain_map,
        "原生 EDR 截图应带增益图数据"
    );
    let manifest = json!({
        "nativeScreenshot": {
            "file": "02-native-edr.png",
            "sha256": sha256(&native_bytes),
            "probe": {
                "nativeSize": native_probe.native_size,
                "depth": native_probe.depth,
                "colorSpaceName": native_probe.color_space_name,
                "hasAppleGainMap": native_probe.has_apple_gain_map,
                "hasIsoGainMap": native_probe.has_iso_gain_map,
            },
        },
        "sdrScreenshot": {
            "file": "05-sdr-mapped.png",
            "sha256": sha256(&sdr_bytes),
            "probe": {
                "nativeSize": sdr_probe.native_size,
                "depth": sdr_probe.depth,
                "colorSpaceName": sdr_probe.color_space_name,
                "hasAppleGainMap": sdr_probe.has_apple_gain_map,
                "hasIsoGainMap": sdr_probe.has_iso_gain_map,
            },
        },
        "geometryUsed": geometry,
        "patches": native_patches,
    });
    let out = dir.join("v412-edr-screen-readback.json");
    std::fs::write(&out, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
    println!("V412_EDR_SCREEN_READBACK={}", out.display());
}

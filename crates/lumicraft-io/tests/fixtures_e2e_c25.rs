//! C25 定向夹具端到端（T08）。
//!
//! 默认 `#[ignore]`：夹具产物在 `artifacts/c25-fixtures/`（不入库），CI 上没有。
//! 本机执行方式：
//!
//! ```bash
//! swift fixtures/tools/gen_c25_heic.swift
//! python3 fixtures/tools/gen_c25_tiff.py
//! python3 fixtures/tools/gen_c25_expected.py
//! cargo test -p lumicraft-io --test c25_fixtures_e2e -- --ignored
//! ```

#![allow(clippy::unwrap_used)]
#![allow(clippy::many_single_char_names)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "期望表取值范围有限（码值 0..=65535、坐标 < 64）；坐标变量用短名以贴近表格结构"
)]

use std::path::{Path, PathBuf};

use lumicraft_io::{
    ColorLabel, Container, DEFAULT_MAX_SOURCE_BYTES, IoErrorCode, Limits, OrientationState,
    ReadOnlyInput, VerifiedBytes, inspect, normalize_with, probe,
};
use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn fixtures() -> Option<PathBuf> {
    let dir = repo_root().join("artifacts/c25-fixtures");
    if dir.join("heic_srgb.heic").exists() {
        Some(dir)
    } else {
        eprintln!("SKIP: 夹具目录不存在，先跑 gen_c25_heic.swift / gen_c25_tiff.py");
        None
    }
}

fn table(name: &str) -> Value {
    let text =
        std::fs::read_to_string(repo_root().join("fixtures/expected").join(name)).expect("期望表");
    text.parse().expect("期望表 JSON")
}

fn verified(dir: &Path, name: &str) -> VerifiedBytes {
    let input = ReadOnlyInput::open(&dir.join(name), DEFAULT_MAX_SOURCE_BYTES).expect("open");
    VerifiedBytes::establish(input)
}

#[test]
#[ignore = "需要本机 artifacts/c25-fixtures"]
fn heic_srgb_matches_expected_table() {
    let Some(dir) = fixtures() else { return };
    let t = table("c25_heic_table.json");
    let tol = t["tolerance"].as_f64().unwrap();
    let bytes = verified(&dir, "heic_srgb.heic");
    assert_eq!(probe(bytes.bytes()).container, Container::Heic);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    assert_eq!(source.stored_size, (64, 48));
    assert!(
        matches!(source.color, ColorLabel::DeclaredSrgb),
        "{:?}",
        source.color
    );
    let work = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    assert_eq!((work.width(), work.height()), (64, 48));
    for (name, entry) in t["srgb"].as_object().unwrap() {
        let (x, y) = (
            entry["stored"][0].as_u64().unwrap() as u32,
            entry["stored"][1].as_u64().unwrap() as u32,
        );
        let [r, g, b, _] = work.pixel(x, y).unwrap();
        for (ch, got) in [(0, r), (1, g), (2, b)] {
            let want = entry["expected_linear"][ch].as_f64().unwrap();
            assert!(
                (f64::from(got) - want).abs() <= tol,
                "{name} 通道 {ch}: {got} vs {want}"
            );
        }
    }
}

#[test]
#[ignore = "需要本机 artifacts/c25-fixtures"]
fn heic_p3_converts_per_declaration_not_relabeled() {
    let Some(dir) = fixtures() else { return };
    let t = table("c25_heic_table.json");
    let tol = t["tolerance"].as_f64().unwrap();
    let bytes = verified(&dir, "heic_p3.heic");
    let source = inspect(&bytes, &Limits::default()).unwrap();
    assert!(
        matches!(source.color, ColorLabel::Icc { .. }),
        "P3 必须按实际 ICC 解释: {:?}",
        source.color
    );
    let work = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    for (name, entry) in t["p3"].as_object().unwrap() {
        let (x, y) = (
            entry["stored"][0].as_u64().unwrap() as u32,
            entry["stored"][1].as_u64().unwrap() as u32,
        );
        let [r, g, b, _] = work.pixel(x, y).unwrap();
        for (ch, got) in [(0, r), (1, g), (2, b)] {
            let want = entry["expected_linear"][ch].as_f64().unwrap();
            assert!(
                (f64::from(got) - want).abs() <= tol,
                "{name} 通道 {ch}: {got} vs {want}"
            );
        }
    }
    // 不是重贴 sRGB 标签：P3 码值经声明的转换应与 sRGB 同码值的直接解释显著不同
    let tl = &t["p3"]["tl"];
    let code_r = tl["code"][0].as_f64().unwrap();
    let srgb_direct = lumicraft_io::icc::srgb_eotf(f32::from(code_r as u8) / 255.0);
    let got = work
        .pixel(
            tl["stored"][0].as_u64().unwrap() as u32,
            tl["stored"][1].as_u64().unwrap() as u32,
        )
        .unwrap()[0];
    assert!(
        (f64::from(got) - f64::from(srgb_direct)).abs() > 0.02,
        "P3 红通道与 sRGB 直接解释差异不足：重贴标签？{got} vs {srgb_direct}"
    );
}

#[test]
#[ignore = "需要本机 artifacts/c25-fixtures"]
fn heic_dir6_rotates_exactly_once() {
    let Some(dir) = fixtures() else { return };
    let t = table("c25_heic_table.json");
    let tol = t["tolerance"].as_f64().unwrap();
    let bytes = verified(&dir, "heic_dir6.heic");
    let source = inspect(&bytes, &Limits::default()).unwrap();
    // 存储尺寸 64×48；方向 6 的有效尺寸 48×64
    assert_eq!(source.stored_size, (64, 48));
    assert_eq!(source.effective_size, (48, 64));
    assert!(matches!(source.orientation, OrientationState::Declared(_)));
    let work = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    assert_eq!((work.width(), work.height()), (48, 64), "方向恰好应用一次");
    for (name, entry) in t["dir6"].as_object().unwrap() {
        let (cx, cy) = (
            entry["canonical"][0].as_u64().unwrap() as u32,
            entry["canonical"][1].as_u64().unwrap() as u32,
        );
        let [r, g, b, _] = work.pixel(cx, cy).unwrap();
        for (ch, got) in [(0, r), (1, g), (2, b)] {
            let want = entry["expected_linear"][ch].as_f64().unwrap();
            assert!(
                (f64::from(got) - want).abs() <= tol,
                "{name} 通道 {ch}: {got} vs {want}"
            );
        }
    }
}

#[test]
#[ignore = "需要本机 artifacts/c25-fixtures"]
fn heic_rejections_are_classified() {
    let Some(dir) = fixtures() else { return };
    // 截断结构 → 损坏
    let corrupt = verified(&dir, "heic_corrupt.heic");
    let e = inspect(&corrupt, &Limits::default()).unwrap_err();
    assert_eq!(e.code(), IoErrorCode::Corrupt, "{e}");
    // avif 品牌 → 不作为 HEIC 接纳（明确不支持）
    let avif = verified(&dir, "avif_brand.heic");
    let e2 = inspect(&avif, &Limits::default()).unwrap_err();
    assert_eq!(e2.code(), IoErrorCode::UnsupportedFormat, "{e2}");
}

#[test]
#[ignore = "需要本机 artifacts/c25-fixtures"]
fn heic_content_routes_regardless_of_suffix() {
    let Some(dir) = fixtures() else { return };
    // 后缀与内容不符：HEIC 字节伪装成 .png 仍按内容分流（C25-04）
    let _bytes = verified(&dir, "heic_srgb.heic");
    let renamed = dir.join("wrong_suffix.png");
    std::fs::copy(dir.join("heic_srgb.heic"), &renamed).unwrap();
    let input = ReadOnlyInput::open(&renamed, DEFAULT_MAX_SOURCE_BYTES).unwrap();
    let v = VerifiedBytes::establish(input);
    assert_eq!(probe(v.bytes()).container, Container::Heic);
    assert!(inspect(&v, &Limits::default()).is_ok());
    std::fs::remove_file(&renamed).ok();
}

#[test]
#[ignore = "需要本机 artifacts/c25-fixtures"]
fn tiff_ladder16_dark_levels_match_reference() {
    let Some(dir) = fixtures() else { return };
    let t = table("c25_tiff_table.json");
    let tol = t["tolerance"].as_f64().unwrap();
    let bytes = verified(&dir, "tiff_ladder16.tif");
    assert_eq!(probe(bytes.bytes()).container, Container::Tiff);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    assert_eq!(source.stored_size, (32, 32));
    let work = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    // 独立解码码值（image crate 直接调用），逐像素与独立期望对照
    let img = image::ImageReader::new(std::io::Cursor::new(bytes.bytes()))
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap();
    let rgba = match img {
        image::DynamicImage::ImageRgba16(i) => i,
        other => other.into_rgba16(),
    };
    let mut dark_pairs = Vec::new();
    for case in t["cases"].as_array().unwrap() {
        let code16 = case["code16"].as_u64().unwrap() as u16;
        let want = case["expected_linear"].as_f64().unwrap();
        // 找到该码值的像素位置：行 0 的 x=code16；行 y>=1 的 R=257*y 或 257*y'+16
        let mut found = None;
        'outer: for y in 0u32..32 {
            for x in 0u32..32 {
                let px = rgba.get_pixel(x, y).0[0];
                if px == code16 {
                    found = Some((x, y));
                    break 'outer;
                }
            }
        }
        let Some((x, y)) = found else {
            panic!("码值 {code16} 未在夹具中找到");
        };
        let got = work.pixel(x, y).unwrap()[0];
        assert!(
            (f64::from(got) - want).abs() <= tol,
            "码值 {code16}: {got} vs {want}（容差 {tol}）"
        );
        if case["code8_same"].as_u64().unwrap() == 0 && code16 > 0 {
            dark_pairs.push((code16, f64::from(got)));
        }
    }
    // 暗部级差仍在：同一 8 位码值的相邻 16 位码值必须产生可分辨的工作值
    dark_pairs.sort_by_key(|(c, _)| *c);
    for pair in dark_pairs.windows(2) {
        let (c1, v1) = pair[0];
        let (c2, v2) = pair[1];
        assert!(
            (v2 - v1).abs() >= tol,
            "暗部级差被吞掉: {c1}→{v1} vs {c2}→{v2}"
        );
    }
}

#[test]
#[ignore = "需要本机 artifacts/c25-fixtures"]
fn unsupported_tiff_variants_are_rejected_clearly() {
    let Some(dir) = fixtures() else { return };
    // 浮点样本 → 明确拒绝（不在已测变体；32 位位深在位深检查即拒绝）
    let float32 = verified(&dir, "tiff_float32.tif");
    let e = inspect(&float32, &Limits::default()).unwrap_err();
    assert_eq!(e.code(), IoErrorCode::UnsupportedFormat, "{e}");
    assert!(
        e.to_string().contains("16 位"),
        "拒绝原因要点名位深/样本格式: {e}"
    );
    // 多页 → 明确拒绝
    let multipage = verified(&dir, "tiff_multipage.tif");
    let e2 = inspect(&multipage, &Limits::default()).unwrap_err();
    assert_eq!(e2.code(), IoErrorCode::UnsupportedFormat, "{e2}");
    assert!(e2.to_string().contains("多页"), "拒绝原因要点名多页: {e2}");
}

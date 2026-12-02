//! 真 RAW 样片的显影端到端（任务 3.1，V07／V10）。
//!
//! 默认 `#[ignore]`：样片是用户本人拍摄的原片，**不入库**，CI 上没有。
//! 本机执行（结果由任务 7.2 记进 `implementation/verification.md`）：
//!
//! ```bash
//! cargo test -p lumicraft-io --test raw_e2e -- --ignored --nocapture
//! ```
//!
//! 样片清单从 `artifacts/c03-probe/sample-register.txt` 读取，并逐份复算 SHA-256：
//! 路径可以换机器，身份不能换——测的必须是登记过的那一份原片。
//!
//! 判据的来源都不是被测路径本身：
//! - 期望方向取自 EXIF IFD0 标签（本机另用独立 TIFF 遍历核对过 R-A/R-B=1、R-C=6）；
//! - "全尺寸"的期望来自"必须明显大于 NEF 内嵌的 160×120 缩略图"这一结构事实，
//!   而不是把适配器自己的返回值当标准答案。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::float_cmp
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lumicraft_core::grid::Orientation;
use lumicraft_io::{
    AppliedBy, ColorLabel, DEFAULT_MAX_SOURCE_BYTES, IoErrorCode, Limits, OrientationState,
    ReadOnlyInput, VerifiedBytes, inspect, normalize_with,
};

/// 登记文件里每份样片的代号与 IFD0 方向（本机独立核对的结论）。
struct Sample {
    label: &'static str,
    file_name: &'static str,
    /// IFD0 `Orientation` 的期望值；`None` = 标签缺失。
    exif_orientation: Option<u16>,
}

const SAMPLES: &[Sample] = &[
    Sample {
        label: "R-A",
        file_name: "_DSC3505.NEF",
        exif_orientation: Some(1),
    },
    Sample {
        label: "R-B",
        file_name: "_DSC6640.NEF",
        exif_orientation: Some(1),
    },
    // 真实非默认方向样片：V07 的"只转一次"靠它，不能拿方向 1 的同机型代替
    Sample {
        label: "R-C",
        file_name: "_DSC2916.NEF",
        exif_orientation: Some(6),
    },
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn hex_identity(verified: &VerifiedBytes) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for b in verified.identity().as_bytes() {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// 一次显影的像素统计：只记录，不当成通过判据。
struct Stats {
    non_finite: usize,
    over_one: usize,
    under_zero: usize,
    alpha_lo: f32,
    alpha_hi: f32,
    pixels: usize,
    first: [f32; 8],
}

fn scan(image: &lumicraft_core::WorkingImage) -> Stats {
    let mut st = Stats {
        non_finite: 0,
        over_one: 0,
        under_zero: 0,
        alpha_lo: f32::INFINITY,
        alpha_hi: f32::NEG_INFINITY,
        pixels: 0,
        first: [0f32; 8],
    };
    for (i, px) in image.as_slice().chunks(4).enumerate() {
        for v in &px[..3] {
            if !v.is_finite() {
                st.non_finite += 1;
            } else if *v > 1.0 {
                st.over_one += 1;
            } else if *v < 0.0 {
                st.under_zero += 1;
            }
        }
        if i < 2 {
            st.first[i * 4..i * 4 + 4].copy_from_slice(px);
        }
        st.alpha_lo = st.alpha_lo.min(px[3]);
        st.alpha_hi = st.alpha_hi.max(px[3]);
        st.pixels += 1;
    }
    st
}

/// 读登记表的 `hash  path` 行。
fn register() -> BTreeMap<String, PathBuf> {
    let text = std::fs::read_to_string(repo_root().join("artifacts/c03-probe/sample-register.txt"))
        .expect("缺少样片登记表 artifacts/c03-probe/sample-register.txt");
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(path)) = (parts.next(), parts.next()) else {
            continue;
        };
        out.insert(hash.to_ascii_lowercase(), PathBuf::from(expand_tilde(path)));
    }
    out
}

fn expand_tilde(path: &str) -> String {
    let absolute_or_home = if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            format!("{home}/{rest}")
        } else {
            path.to_string()
        }
    } else {
        path.to_string()
    };
    let p = PathBuf::from(&absolute_or_home);
    // 登记表里的相对路径以仓库根为基准；`cargo test` 的工作目录是 crate 目录。
    if p.is_relative() {
        repo_root().join(p).to_string_lossy().into_owned()
    } else {
        absolute_or_home
    }
}

/// 按代号取回**已核对身份**的字节；缺样片就明确报缺，不算通过。
fn verified_for(sample: &Sample, table: &BTreeMap<String, PathBuf>) -> VerifiedBytes {
    let path = table
        .values()
        .find(|p| p.file_name().is_some_and(|n| n == sample.file_name))
        .unwrap_or_else(|| {
            panic!(
                "{}（{}）未登记，V07 该样本记 blocked 而非跳过",
                sample.label, sample.file_name
            )
        });
    let input = ReadOnlyInput::open(path, DEFAULT_MAX_SOURCE_BYTES)
        .unwrap_or_else(|e| panic!("{} 读不出去: {e}", sample.label));
    let verified = VerifiedBytes::establish(input);
    let registered = table
        .iter()
        .find(|(_, p)| *p == path)
        .map(|(h, _)| h.clone())
        .expect("登记过的路径必有 hash");
    let actual = hex_identity(&verified);
    assert_eq!(
        actual, registered,
        "{} 内容与登记身份不一致，测的不是那份原片",
        sample.label
    );
    verified
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.1／7.2 执行并记录"]
fn real_nef_develops_full_size_and_rotates_exactly_once() {
    let table = register();
    let mut report = Vec::new();
    for sample in SAMPLES {
        let bytes = verified_for(sample, &table);
        let limits = Limits::default();
        let source = inspect(&bytes, &limits).expect("inspect 应接受真实 RAW");

        // 路由与结论归属
        assert!(source.container.is_raw(), "{} 未按 RAW 路由", sample.label);
        assert_eq!(source.color, ColorLabel::RawNative);
        assert_eq!(
            source.orientation_applied_by,
            AppliedBy::Adapter,
            "{} 的方向必须由适配器负责，io 层再转一次就是双转",
            sample.label
        );
        let raw = source.raw.clone().expect("RAW 源必须带显影诊断");
        assert_eq!(raw.uti, "com.nikon.raw-image");
        assert!(
            !raw.decoder_version.trim().is_empty(),
            "解码器版本必须可诊断"
        );
        assert_eq!(raw.make.as_deref(), Some("NIKON CORPORATION"));
        assert!(raw.model.is_some(), "{} 缺机型诊断", sample.label);

        // 方向：期望值来自 IFD0，而不是适配器的自述
        let expected_state = sample
            .exif_orientation
            .map_or(OrientationState::Missing, |v| {
                OrientationState::Declared(Orientation::from_exif(v).expect("合法方向"))
            });
        assert_eq!(
            source.orientation, expected_state,
            "{} 方向标签不符",
            sample.label
        );
        let direction = match expected_state {
            OrientationState::Declared(o) => o,
            _ => Orientation::Normal,
        };
        let expected_effective = direction.oriented_size(raw.native_size.0, raw.native_size.1);
        assert_eq!(source.effective_size, expected_effective);

        let image = normalize_with(&source, &bytes, &limits).expect("真实 RAW 显影应成功");
        assert_eq!((image.width(), image.height()), expected_effective);
        // 全尺寸判据：NEF 的 IFD0 只声明 160×120 缩略图，交付的必须是传感器尺寸的显影结果
        assert!(
            image.width().max(image.height()) >= 3000,
            "{} 只有 {}x{}，疑似内嵌预览",
            sample.label,
            image.width(),
            image.height()
        );

        let (lo, hi) = image.rgb_range();
        let st = scan(&image);
        // RAW 不透明。平台按浮点显影，alpha 会有 ~1e-7 的舍入（本机实测 R-B 上界
        // 1.0000004），所以判据是"贴着 1"而不是逐位等于 1。
        assert!(
            (st.alpha_lo - 1.0).abs() < 1e-4 && (st.alpha_hi - 1.0).abs() < 1e-4,
            "{} alpha 未贴着不透明：区间 [{}, {}]",
            sample.label,
            st.alpha_lo,
            st.alpha_hi
        );
        assert_eq!(st.non_finite, 0, "交付的像素必须全部有限");
        // 色匹配噪声量级 ~1e-9，允许；但明显为负的像素说明传递函数被重复应用
        assert!(lo > -1e-3, "R 通道下界 {lo} 异常");
        report.push(format!(
            "{label} {file} decoder={decoder} native={nw}x{nh} effective={ew}x{eh} \
             R[{lo:.6}, {hi:.6}] >1像素={over} <0像素={under} alpha=[{alo:.7}, {ahi:.7}]",
            label = sample.label,
            file = sample.file_name,
            decoder = raw.decoder_version,
            nw = raw.native_size.0,
            nh = raw.native_size.1,
            ew = image.width(),
            eh = image.height(),
            lo = lo,
            hi = hi,
            over = st.over_one,
            under = st.under_zero,
            alo = st.alpha_lo,
            ahi = st.alpha_hi,
        ));
    }
    for line in &report {
        println!("{line}");
    }
    assert_eq!(report.len(), SAMPLES.len());
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.1／7.2 执行并记录"]
fn same_input_and_settings_develop_identically() {
    // 同参数逐像素确定：缓存身份（V16）与参数复位（V09）都建立在这条之上
    let table = register();
    let sample = &SAMPLES[0];
    let bytes = verified_for(sample, &table);
    let limits = Limits::default();
    let source = inspect(&bytes, &limits).unwrap();
    let a = normalize_with(&source, &bytes, &limits).unwrap();
    let b = normalize_with(&source, &bytes, &limits).unwrap();
    assert_eq!(a.as_slice(), b.as_slice(), "同输入同设置必须逐样本一致");
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.1／7.2 执行并记录"]
fn truncated_raw_never_delivers_a_quiet_partial_result() {
    // V10 的注入：砍掉像素数据只留头部。要么明确失败，要么给出**完整**的全尺寸显影；
    // 任何"半张图"或缩略图尺寸都算违约。
    let table = register();
    let sample = &SAMPLES[0];
    let full = verified_for(sample, &table);
    let cut = ReadOnlyInput::from_bytes(full.bytes()[..64 * 1024].to_vec());
    let bytes = VerifiedBytes::establish(cut);
    let limits = Limits::default();
    match inspect(&bytes, &limits).and_then(|s| normalize_with(&s, &bytes, &limits)) {
        Ok(image) => {
            assert!(
                image.width().max(image.height()) >= 3000,
                "截断输入却拿到 {}x{}：疑似回退内嵌预览",
                image.width(),
                image.height()
            );
            assert!(
                image.as_slice().iter().all(|v| v.is_finite()),
                "截断输入不得交付非有限像素"
            );
        }
        Err(e) => {
            assert_eq!(e.stage(), lumicraft_io::Stage::Decode, "实际 {e}");
            assert!(
                matches!(
                    e.code(),
                    IoErrorCode::RawDecodeFailed | IoErrorCode::UnsupportedFormat
                ),
                "截断应报显影失败或不支持，实际 {e}"
            );
        }
    }
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.1／7.2 执行并记录"]
fn tight_budget_fails_before_allocating() {
    // V17：预算不足要在拿到内存之前失败，且分类是 budget 而不是 decode
    let table = register();
    let sample = &SAMPLES[0];
    let bytes = verified_for(sample, &table);
    let tight = Limits {
        max_pixels: 1_000,
        ..Limits::default()
    };
    let e = inspect(&bytes, &tight).expect_err("1000 像素预算必须放不下真 RAW");
    assert_eq!(e.code(), IoErrorCode::MemoryBudget, "实际 {e}");
}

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
use lumicraft_core::{ExposurePlan, WorkingImage};
use lumicraft_io::{
    AppliedBy, ColorLabel, Container, DEFAULT_MAX_SOURCE_BYTES, IoErrorCode, Limits,
    OrientationState, RawDeveloper, RawFlavor, RawRequest, RawSettings, ReadOnlyInput,
    VerifiedBytes, exposure_plan, inspect, neutral_targets, normalize_with, platform_developer,
    working_with_axes, working_with_exposure,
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

/// 采样网格上的 R−G−B 均值差：判据看的是**色度走向**，不是"看着变了"。
fn chroma(image: &lumicraft_core::WorkingImage) -> (f64, f64) {
    let (mut sr, mut sg, mut sb) = (0f64, 0f64, 0f64);
    let mut n = 0u64;
    let step_x = (image.width() / 64).max(1);
    let step_y = (image.height() / 64).max(1);
    let mut y = 0;
    while y < image.height() {
        let mut x = 0;
        while x < image.width() {
            if let Some(px) = image.pixel(x, y) {
                sr += f64::from(px[0]);
                sg += f64::from(px[1]);
                sb += f64::from(px[2]);
                n += 1;
            }
            x += step_x;
        }
        y += step_y;
    }
    let n = f64::from(u32::try_from(n).unwrap_or(u32::MAX));
    ((sr - sb) / n, (sg - sb) / n)
}

fn develop_at(table: &BTreeMap<String, PathBuf>, sample: &Sample, s: RawSettings) -> WorkingImage {
    let bytes = verified_for(sample, table);
    let req = RawRequest {
        bytes: &bytes,
        container: Container::Raw(RawFlavor::Nikon),
        settings: s,
        limits: &Limits::default(),
        exif_orientation: sample.exif_orientation,
    };
    platform_developer()
        .develop(&req)
        .expect("显影应成功")
        .image
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.4／7.2 执行并记录"]
fn raw_axis_mapping_moves_pixels_in_the_promised_direction() {
    // V09：两轴的符号、单调性与"相邻档不得无声同值"都要在真像素上量出来
    let table = register();
    let sample = &SAMPLES[0];
    let mut rb = Vec::new();
    let mut gb = Vec::new();
    for i in 0..=8u8 {
        let off = -1.0 + 2.0 * f32::from(i) / 8.0;
        let warm = develop_at(
            &table,
            sample,
            RawSettings {
                exposure_ev: 0.0,
                temperature_offset: off,
                tint_offset: 0.0,
                develop: None,
            },
        );
        let magenta = develop_at(
            &table,
            sample,
            RawSettings {
                exposure_ev: 0.0,
                temperature_offset: 0.0,
                tint_offset: off,
                develop: None,
            },
        );
        rb.push((off, chroma(&warm).0));
        gb.push((off, chroma(&magenta).1));
    }
    println!("色温 R−B：");
    for (off, v) in &rb {
        println!("  {off:+.2} → {v:+.5}");
    }
    println!("色调 G−B：");
    for (off, v) in &gb {
        println!("  {off:+.2} → {v:+.5}");
    }
    for w in rb.windows(2) {
        assert!(
            w[1].1 > w[0].1 + 1e-3,
            "色温 +{} 没有比 +{} 更暖：{:?} → {:?}",
            w[1].0,
            w[0].0,
            w[0].1,
            w[1].1
        );
    }
    for w in gb.windows(2) {
        assert!(
            w[1].1 < w[0].1 - 1e-3,
            "色调 +{} 没有比 +{} 更偏品红：{:?} → {:?}",
            w[1].0,
            w[0].0,
            w[0].1,
            w[1].1
        );
    }
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.4／7.2 执行并记录"]
fn single_axis_reset_and_full_reset_are_exact() {
    // 单轴复位：把色调推回去，画面必须与"从没动过色调"逐样本一致；
    // 全复位：两轴都归零，必须与 normalize 的零调整路径一致。
    let table = register();
    let sample = &SAMPLES[0];
    let warm_only = develop_at(
        &table,
        sample,
        RawSettings {
            exposure_ev: 0.0,
            temperature_offset: 0.6,
            tint_offset: 0.0,
            develop: None,
        },
    );
    let both = develop_at(
        &table,
        sample,
        RawSettings {
            exposure_ev: 0.0,
            temperature_offset: 0.6,
            tint_offset: 0.4,
            develop: None,
        },
    );
    let back = develop_at(
        &table,
        sample,
        RawSettings {
            exposure_ev: 0.0,
            temperature_offset: 0.6,
            tint_offset: 0.0,
            develop: None,
        },
    );
    assert_ne!(
        both.as_slice(),
        warm_only.as_slice(),
        "加色调偏移却完全没变化，映射没生效"
    );
    assert_eq!(
        back.as_slice(),
        warm_only.as_slice(),
        "单轴复位后与\"只动色温\"的基准不逐样本一致"
    );
    // 反向复位：把色温归零、色调保留，必须等于"只动色调"
    let green_only = develop_at(
        &table,
        sample,
        RawSettings {
            exposure_ev: 0.0,
            temperature_offset: 0.0,
            tint_offset: 0.4,
            develop: None,
        },
    );
    let temp_reset = develop_at(
        &table,
        sample,
        RawSettings {
            exposure_ev: 0.0,
            temperature_offset: 0.0,
            tint_offset: 0.4,
            develop: None,
        },
    );
    assert_eq!(temp_reset.as_slice(), green_only.as_slice());
    // 全复位 == normalize 的零调整路径
    let bytes = verified_for(sample, &table);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    let via_normalize = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    let via_develop = develop_at(&table, sample, RawSettings::default());
    assert_eq!(via_normalize.as_slice(), via_develop.as_slice());
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.4／7.2 执行并记录"]
fn filter_actually_accepts_the_mapped_values() {
    // "实际生效值"：换算出来的目标必须能在滤镜上逐位读回，否则映射只是纸面数字。
    let table = register();
    let sample = &SAMPLES[0];
    let bytes = verified_for(sample, &table);
    let req = RawRequest {
        bytes: &bytes,
        container: Container::Raw(RawFlavor::Nikon),
        settings: RawSettings {
            exposure_ev: 1.5,
            temperature_offset: 0.5,
            tint_offset: -0.25,
            develop: None,
        },
        limits: &Limits::default(),
        exif_orientation: Some(1),
    };
    let out = platform_developer().develop(&req).unwrap();
    assert_eq!(out.exposure_applied, 1.5, "曝光未被滤镜接受");
    let (want_k, want_t) = neutral_targets(out.info.neutral, &req.settings).unwrap();
    assert!(
        (out.neutral_applied.temperature - want_k).abs() < 1.0,
        "色温回读 {}，期望 {want_k}",
        out.neutral_applied.temperature
    );
    assert!(
        (out.neutral_applied.tint - want_t).abs() < 1.0,
        "色调回读 {}，期望 {want_t}",
        out.neutral_applied.tint
    );
    assert!(want_k > out.info.neutral.temperature, "正偏移应抬高色温");
    assert!(want_t < out.info.neutral.tint, "负偏移应压低色调");
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.4／7.2 执行并记录"]
fn extreme_offsets_do_not_collapse_into_each_other() {
    // 平台在 ±1000 的绝对档位上会让两极给出同一张图（10 号文档 §3）；
    // 归一化 ±1 必须离塌陷区足够远：两个极端各自单调、且互不相同。
    let table = register();
    let sample = &SAMPLES[0];
    let cold = develop_at(
        &table,
        sample,
        RawSettings {
            exposure_ev: 0.0,
            temperature_offset: -1.0,
            tint_offset: -1.0,
            develop: None,
        },
    );
    let hot = develop_at(
        &table,
        sample,
        RawSettings {
            exposure_ev: 0.0,
            temperature_offset: 1.0,
            tint_offset: 1.0,
            develop: None,
        },
    );
    let base = develop_at(&table, sample, RawSettings::default());
    assert_ne!(cold.as_slice(), hot.as_slice(), "两极同值：支持域必须收缩");
    assert_ne!(cold.as_slice(), base.as_slice());
    assert_ne!(hot.as_slice(), base.as_slice());
    let (rb_cold, _) = chroma(&cold);
    let (rb_base, _) = chroma(&base);
    let (rb_hot, _) = chroma(&hot);
    assert!(rb_cold < rb_base && rb_base < rb_hot, "极值处单调性丢失");
    assert!(cold.as_slice().iter().all(|v| v.is_finite()));
    assert!(hot.as_slice().iter().all(|v| v.is_finite()));
}

/// 全图均值，用来量"变亮了多少倍"。
fn mean_r(image: &WorkingImage) -> f64 {
    let mut sum = 0.0;
    let mut n = 0.0;
    let step_x = (image.width() / 64).max(1);
    let step_y = (image.height() / 64).max(1);
    let mut y = 0;
    while y < image.height() {
        let mut x = 0;
        while x < image.width() {
            if let Some(px) = image.pixel(x, y) {
                sum += f64::from(px[0]);
                n += 1.0;
            }
            x += step_x;
        }
        y += step_y;
    }
    sum / n
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库），由任务 3.5／7.2 执行并记录"]
fn raw_exposure_goes_to_the_developer_exactly_once() {
    // V08、V09：RAW 的 EV 只进显影参数，工作图上不得再叠同一增益。
    // 判据用倍率而不是"看着变亮了"：本机实测 RAW 显影曲线在 0→+1EV 约 ×2.2，
    // 若又被叠了一次 2^EV，比值会跳到 ≈4.9，直接越过上界。
    let table = register();
    let sample = &SAMPLES[0];
    let bytes = verified_for(sample, &table);
    let limits = Limits::default();
    let source = inspect(&bytes, &limits).unwrap();
    assert_eq!(source.source_kind(), lumicraft_core::SourceKind::Raw);

    let plan0 = exposure_plan(&source, 0.0).unwrap();
    assert_eq!(plan0.stages(), Vec::<&'static str>::new());
    let base = normalize_with(&source, &bytes, &limits).unwrap();
    let via_plan = working_with_exposure(&source, &bytes, &limits, &plan0).unwrap();
    assert_eq!(
        via_plan.data(),
        base.data(),
        "零 EV 必须与零调整显影逐样本一致"
    );

    let mut ratios = Vec::new();
    for ev in [-1.0f32, 1.0, 2.0] {
        let plan = exposure_plan(&source, ev).unwrap();
        assert_eq!(plan.stages(), vec!["raw_develop.exposure"]);
        assert_eq!(plan.working_gain_ev(), None, "RAW 计划不得携带工作图增益");
        let img = working_with_exposure(&source, &bytes, &limits, &plan).unwrap();
        assert_eq!(
            (img.width(), img.height()),
            (base.width(), base.height()),
            "改 EV 不该改变尺寸"
        );
        ratios.push((ev, mean_r(&img) / mean_r(&base)));
    }
    for (ev, r) in &ratios {
        println!("RAW {ev:+.1}EV 相对 0EV 的 R 均值倍率：{r:.4}");
    }
    // 单调
    assert!(ratios[0].1 < 1.0 && ratios[1].1 > 1.0 && ratios[2].1 > ratios[1].1);
    // 一次而非两次：+1EV 的倍率落在 (1, 3) 而不是 (2, 9)
    assert!(
        ratios[1].1 > 1.2 && ratios[1].1 < 3.0,
        "+1EV 倍率 {:.3} 不像只施加了一次",
        ratios[1].1
    );
    // 漏调：把计划换成普通图增益，RAW 源必须拒绝
    let mismatch = ExposurePlan::compile(lumicraft_core::SourceKind::Ordinary, 1.0);
    let e = working_with_exposure(&source, &bytes, &limits, &mismatch).unwrap_err();
    assert_eq!(e.stage(), lumicraft_io::Stage::Param);
}

/// V3-04/2.5：暗角/紫边经 `working_with_axes` 在全尺寸整图上真实生效。
/// 暗角提亮边角、中央几乎不变；两者都进 develop 路径而非缩放快路径。
#[test]
#[ignore = "需要本机许可 NEF 样片（不入库）"]
fn v304_vignette_defringe_apply_on_full_frame() {
    use lumicraft_io::RawAxes;
    use lumicraft_io::raw::RawDevelopSpec;

    let table = register();
    let sample = &SAMPLES[0];
    let bytes = verified_for(sample, &table);
    let source = inspect(&bytes, &Limits::default()).expect("应识别为 RAW");
    let plan = exposure_plan(&source, 0.0).unwrap();
    let limits = Limits::default();

    // 基准：显式全零配方（与旋钮对照组一致，排除 Apple 默认旋钮的影响）
    let zero_axes = RawAxes {
        temperature_offset: 0.0,
        tint_offset: 0.0,
        develop: Some(RawDevelopSpec::default()),
    };
    let base = working_with_axes(&source, &bytes, &limits, &plan, zero_axes).unwrap();

    // 暗角拉满
    let axes = RawAxes {
        temperature_offset: 0.0,
        tint_offset: 0.0,
        develop: Some(RawDevelopSpec {
            vignette: 100,
            ..RawDevelopSpec::default()
        }),
    };
    let vg = working_with_axes(&source, &bytes, &limits, &plan, axes).unwrap();

    assert_eq!(base.as_slice().len(), vg.as_slice().len());
    let (w, h) = (base.width(), base.height());
    let px = |img: &WorkingImage, x: u32, y: u32| -> [f32; 3] {
        let b = ((y * w + x) * 4) as usize;
        let s = img.as_slice();
        [s[b], s[b + 1], s[b + 2]]
    };
    let lum = |p: [f32; 3]| -> f32 { 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2] };

    let center = (w / 2, h / 2);
    let center_delta =
        (lum(px(&vg, center.0, center.1)) - lum(px(&base, center.0, center.1))).abs();
    let corner_delta = lum(px(&vg, 0, 0)) - lum(px(&base, 0, 0));
    println!("V3-04 暗角：中心 Δ={center_delta:.6}，边角 Δ={corner_delta:.6}（{w}x{h}）");
    assert!(corner_delta > 0.0, "边角应被提亮");
    assert!(
        center_delta < corner_delta * 0.5,
        "中心亮度变化应远小于边角"
    );

    // 紫边拉满：整体像素应有变化（真实照片边缘处触发），但 alpha 不变
    let axes_df = RawAxes {
        temperature_offset: 0.0,
        tint_offset: 0.0,
        develop: Some(RawDevelopSpec {
            defringe: 100,
            ..RawDevelopSpec::default()
        }),
    };
    let df = working_with_axes(&source, &bytes, &limits, &plan, axes_df).unwrap();
    let diff = base
        .as_slice()
        .chunks(4)
        .zip(df.as_slice().chunks(4))
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    println!("V3-04 去紫边改变像素数 = {diff} / {}", w * h);
    // 去紫边只应作用于极少数异常紫色窄带；若大面积改动说明判据退化成整幅偏色。
    assert!(
        diff * 1000 < (w as usize) * (h as usize),
        "去紫边改动超过 0.1% 像素，判据过松"
    );
    assert_eq!(df.as_slice()[3], base.as_slice()[3], "alpha 不变");
}

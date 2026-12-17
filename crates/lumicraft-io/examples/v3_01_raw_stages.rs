//! V3-01 · RAW 显影阶段诊断：定位 186ms 花在建滤镜(open)还是像素渲染(render)。
//!
//! `probe()` 只建 CIRAWFilter 并读元数据（不做 render）；`develop()` = probe 的全部
//! + setExposure/白平衡 + 新建 CIContext + render:toBitmap + 封装。两者中位数之差 ≈
//! 参数+上下文+渲染成本。据此选"复用上下文"还是"按视口出图"的优化方向。
//!
//! 运行：cargo run -p lumicraft-io --release --example v3_01_raw_stages
//! 证据：artifacts/v3-01-verification/raw-stages.jsonl

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    clippy::cast_sign_loss,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::default_constructed_unit_structs,
    clippy::items_after_statements,
    clippy::doc_markdown,
    clippy::doc_lazy_continuation,
    clippy::too_many_lines
)]

use std::time::Instant;

use lumicraft_io::{Limits, RawDeveloper, RawRequest, RawSettings};

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn median(xs: &mut [u64]) -> u64 {
    xs.sort_unstable();
    xs[xs.len() / 2]
}

fn main() {
    let root = root();
    let path = root.join("datasets/raw-samples/DSC_0055.NEF");
    assert!(path.exists(), "RAW 样片缺失: {}", path.display());
    let input = lumicraft_io::ReadOnlyInput::open(&path, lumicraft_io::DEFAULT_MAX_SOURCE_BYTES)
        .expect("读样片");
    let verified = lumicraft_io::VerifiedBytes::establish(input);
    let limits = Limits::default();
    let exif_orientation = match lumicraft_io::inspect(&verified, &limits)
        .expect("inspect")
        .orientation
    {
        lumicraft_io::OrientationState::Missing => None,
        lumicraft_io::OrientationState::Declared(o) => Some(o.exif_value()),
        lumicraft_io::OrientationState::Illegal(_) => panic!("非法方向"),
    };
    let dev = lumicraft_io::platform_developer();
    assert!(dev.has_backend(), "本机无 RAW 后端");

    // 只建 filter（probe）
    let mut probe_ms = Vec::new();
    for _ in 0..3 {
        // 预热
        let req = RawRequest {
            bytes: &verified,
            container: lumicraft_io::probe(verified.bytes()).container,
            settings: RawSettings::default(),
            limits: &limits,
            exif_orientation,
        };
        dev.probe(&req).expect("probe");
    }
    for _ in 0..9 {
        let req = RawRequest {
            bytes: &verified,
            container: lumicraft_io::probe(verified.bytes()).container,
            settings: RawSettings::default(),
            limits: &limits,
            exif_orientation,
        };
        let t = Instant::now();
        dev.probe(&req).expect("probe");
        probe_ms.push(t.elapsed().as_millis() as u64);
    }

    // 全尺寸 develop
    let mut develop_ms = Vec::new();
    for ev in [-0.45_f32, -0.35, -0.25, -0.15, 0.10, 0.20, 0.30, 0.40, 0.50] {
        let req = RawRequest {
            bytes: &verified,
            container: lumicraft_io::probe(verified.bytes()).container,
            settings: RawSettings {
                exposure_ev: ev,
                temperature_offset: 0.0,
                tint_offset: 0.0,
                develop: None,
            },
            limits: &limits,
            exif_orientation,
        };
        let t = Instant::now();
        let _out = dev.develop(&req).expect("develop");
        develop_ms.push(t.elapsed().as_millis() as u64);
    }

    let probe_med = median(&mut probe_ms);
    let develop_med = median(&mut develop_ms);
    let rest = develop_med.saturating_sub(probe_med);
    println!(
        "RAW stages: probe(open filter) median={probe_med}ms, develop(full) median={develop_med}ms, open+render rest≈{rest}ms"
    );
    println!("probe samples: {probe_ms:?}");
    println!("develop samples: {develop_ms:?}");

    // 按视口尺度出图（design §RAW 视口出图分支）：scale 使长边≈1280。
    let scale = 1280.0_f32 / 5568.0_f32;
    let mut scaled_ms = Vec::new();
    let mut scaled_size = (0u32, 0u32);
    for ev in [-0.45_f32, -0.35, -0.25, -0.15, 0.10, 0.20, 0.30, 0.40, 0.50] {
        let req = RawRequest {
            bytes: &verified,
            container: lumicraft_io::probe(verified.bytes()).container,
            settings: RawSettings {
                exposure_ev: ev,
                ..RawSettings::default()
            },
            limits: &limits,
            exif_orientation,
        };
        let t = Instant::now();
        let scaled = dev.develop_scaled(&req, scale).expect("develop_scaled");
        scaled_ms.push(t.elapsed().as_millis() as u64);
        scaled_size = (scaled.image.width(), scaled.image.height());
    }
    // 对照原尺寸显影：全尺寸 develop → 面积采样到 scaled 尺寸 vs 直接 scaled。
    // 验证高光/白平衡/取景一致（design §RAW 硬约束），不是逐字节（采样尺度不同）。
    let ev_cmp = 0.3_f32;
    let req_full = RawRequest {
        bytes: &verified,
        container: lumicraft_io::probe(verified.bytes()).container,
        settings: RawSettings {
            exposure_ev: ev_cmp,
            ..RawSettings::default()
        },
        limits: &limits,
        exif_orientation,
    };
    let full = dev.develop(&req_full).expect("full develop");
    let scaled_cmp = dev
        .develop_scaled(&req_full, scale)
        .expect("scaled develop");
    let stats = |img: &lumicraft_core::WorkingImage| -> (f64, f64, f64) {
        let slice = img.as_slice();
        let stride = img.stride();
        let w = img.width() as usize;
        let row = w * 4;
        let (mut sum, mut max, mut n) = (0f64, 0f64, 0usize);
        for y in 0..img.height() as usize {
            for px in slice[y * stride..y * stride + row].chunks(4) {
                let l = px[0] as f64 * 0.2126 + px[1] as f64 * 0.7152 + px[2] as f64 * 0.0722;
                sum += l;
                max = max.max(l);
                n += 1;
            }
        }
        (sum / n as f64, max, n as f64)
    };
    let (f_mean, f_max, _) = stats(&full.image);
    let (s_mean, s_max, _) = stats(&scaled_cmp.image);
    println!(
        "quality compare @EV={ev_cmp}: full mean={f_mean:.2} max={f_max:.2} | scaled mean={s_mean:.2} max={s_max:.2}"
    );
    let scaled_med = median(&mut scaled_ms);
    println!(
        "develop_scaled(scale={scale:.4}) median={scaled_med}ms, size={}x{}, samples={scaled_ms:?}",
        scaled_size.0, scaled_size.1
    );

    let out = root.join("artifacts/v3-01-verification/raw-stages.jsonl");
    std::fs::create_dir_all(out.parent().unwrap()).ok();
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&out)
    {
        let _ = writeln!(
            f,
            "{{\"event\":\"raw_stages\",\"probeMedianMs\":{probe_med},\"developMedianMs\":{develop_med},\"renderRestMs\":{rest},\"scaledMedianMs\":{scaled_med},\"scaledW\":{},\"scaledH\":{},\"fullMean\":{f_mean:.4},\"fullMax\":{f_max:.4},\"scaledMean\":{s_mean:.4},\"scaledMax\":{s_max:.4},\"probeSamples\":{probe_ms:?},\"developSamples\":{develop_ms:?},\"scaledSamples\":{scaled_ms:?}}}",
            scaled_size.0, scaled_size.1
        );
    }
}

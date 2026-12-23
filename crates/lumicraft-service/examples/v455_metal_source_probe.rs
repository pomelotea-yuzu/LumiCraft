//! V4-5.5/2.1 · 常驻普通图纹理与 Core Image→Metal 纹理 RAW 显影核对（浮点/显示/耗时）。
//!
//! 运行：cargo run -p lumicraft-service --release --example v455_metal_source_probe -- <out.json>
//! 结果：对同一 RAW 的 CPU 位图显影与 GPU 纹理显影逐样本对照（flipY）、显示 RGBA8 逐字节对照，
//! 以及缩放/区域显影、改 EV 复用、普通图底图上传核对。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used
)]

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lumicraft_core::WorkingImage;
use lumicraft_io::{
    AlphaHandling, Container, Limits, RawDeveloper, RawFlavor, RawRequest, RawSettings,
    ReadOnlyInput, inspect, normalize, platform_developer, reuse_session, to_srgb8,
};
use lumicraft_service::preview_metal::{PreviewGpu, RawDevelopRequest, RawFilter};
use serde_json::json;

fn elapsed_ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1000.0 * 1000.0).round() / 1000.0
}

fn load_verified(path: &Path) -> (ReadOnlyInput, lumicraft_io::VerifiedBytes) {
    let input = ReadOnlyInput::open(path, 512 * 1024 * 1024).expect("打开只读输入");
    let id = input.identity();
    let verified = reuse_session(&input, id).expect("复用会话字节");
    (input, verified)
}

fn raw_flavor(ext: &str) -> RawFlavor {
    match ext {
        "nef" => RawFlavor::Nikon,
        "arw" => RawFlavor::SonyArw,
        "cr3" => RawFlavor::CanonCr3,
        _ => panic!("unknown raw extension {ext}"),
    }
}

fn raw_uti(ext: &str) -> &'static str {
    match ext {
        "nef" => "com.nikon.raw-image",
        "arw" => "com.sony.arw-raw-image",
        "cr3" => "com.canon.cr3-raw-image",
        _ => panic!("unknown raw uti {ext}"),
    }
}

struct Diff {
    max_abs: f32,
    mean_abs: f64,
    mismatches: u64,
    samples: u64,
}

fn compare_f32_flipped(
    cpu: &WorkingImage,
    gpu: &PreviewGpu,
    tex: &lumicraft_service::preview_metal::GpuTexture,
) -> Diff {
    let (w, h) = (cpu.width(), cpu.height());
    assert_eq!((w, h), (tex.width(), tex.height()), "尺寸应一致");
    let read = tex.read_f32(0, 0, w, h).expect("回读 f32 纹理");
    let stride = cpu.stride();
    let data = cpu.as_slice();
    let mut max_abs = 0f32;
    let mut sum = 0f64;
    let mut mismatches = 0u64;
    let mut samples = 0u64;
    for y in 0..h as usize {
        let cpu_row = &data[y * stride..y * stride + w as usize * 4];
        let tex_row_start = (h as usize - 1 - y) * w as usize * 4;
        let tex_row = &read[tex_row_start..tex_row_start + w as usize * 4];
        for (a, b) in cpu_row.iter().zip(tex_row.iter()) {
            let d = (a - b).abs();
            if d > max_abs {
                max_abs = d;
            }
            sum += f64::from(d);
            if d > 1e-6 {
                mismatches += 1;
            }
            samples += 1;
        }
    }
    let _ = gpu;
    Diff {
        max_abs,
        mean_abs: (sum / samples.max(1) as f64 * 1e8).round() / 1e8,
        mismatches,
        samples,
    }
}

fn compare_u8(
    cpu_rgba: &[u8],
    gpu_rgba: &[u8],
    width: u32,
    height: u32,
    flip: bool,
) -> (u64, u64, u32) {
    let row = width as usize * 4;
    let mut mismatches = 0u64;
    let mut max_diff = 0u32;
    let mut total = 0u64;
    for row_index in 0..height as usize {
        let cpu_row = &cpu_rgba[row_index * row..(row_index + 1) * row];
        let target_row = if flip {
            height as usize - 1 - row_index
        } else {
            row_index
        };
        let gpu_row = &gpu_rgba[target_row * row..(target_row + 1) * row];
        for (cpu_byte, gpu_byte) in cpu_row.iter().zip(gpu_row.iter()) {
            let diff = u32::from(*cpu_byte).abs_diff(u32::from(*gpu_byte));
            if diff > 0 {
                mismatches += 1;
                max_diff = max_diff.max(diff);
            }
            total += 1;
        }
    }
    (mismatches, total, max_diff)
}

fn probe_raw(path: &Path, gpu: &PreviewGpu) -> serde_json::Value {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = std::fs::read(path).expect("读 RAW");
    let t = Instant::now();
    let filter = RawFilter::create(&bytes, raw_uti(&ext)).expect("RAW 滤镜创建");
    let filter_ms = elapsed_ms(t);
    let native = filter.native_size();
    let settings = RawSettings {
        exposure_ev: 1.2,
        temperature_offset: 0.4,
        tint_offset: -0.2,
        develop: None,
    };
    let request = RawDevelopRequest {
        settings,
        scale: 1.0,
        region: None,
        exif_orientation: None,
    };
    let t = Instant::now();
    let tex = gpu.develop_raw(&filter, &request).expect("GPU 整幅显影");
    let gpu_full_ms = elapsed_ms(t);

    let (_input, verified) = load_verified(path);
    let req = RawRequest {
        bytes: &verified,
        container: Container::Raw(raw_flavor(&ext)),
        settings,
        limits: &Limits::default(),
        exif_orientation: None,
    };
    let t = Instant::now();
    let cpu = platform_developer().develop(&req).expect("CPU 整幅显影");
    let cpu_full_ms = elapsed_ms(t);
    let full_diff = compare_f32_flipped(&cpu.image, gpu, &tex);

    let t = Instant::now();
    let gpu8 = gpu.to_srgb8(&tex).expect("GPU 显示转换");
    let gpu_display_ms = elapsed_ms(t);
    let t = Instant::now();
    let cpu8 = to_srgb8(&cpu.image, AlphaHandling::Keep);
    let cpu_display_ms = elapsed_ms(t);
    let (disp_mismatch, disp_total, disp_max) = compare_u8(
        &cpu8.rgba,
        &gpu8,
        cpu.image.width(),
        cpu.image.height(),
        true,
    );

    // 缩放显影（fit 尺度）与区域显影（100% 中心区域）
    let scale: f32 = 1084.0 / cpu.image.height().min(3712) as f32;
    let scaled_req = RawDevelopRequest {
        settings,
        scale,
        region: None,
        exif_orientation: None,
    };
    let t = Instant::now();
    let tex_scaled = gpu.develop_raw(&filter, &scaled_req).expect("GPU 缩放显影");
    let gpu_scaled_ms = elapsed_ms(t);
    let t = Instant::now();
    let cpu_scaled = platform_developer()
        .develop_scaled(&req, scale)
        .expect("CPU 缩放显影");
    let cpu_scaled_ms = elapsed_ms(t);
    let scaled_diff = compare_f32_flipped(&cpu_scaled.image, gpu, &tex_scaled);

    let (w, h) = (cpu.image.width(), cpu.image.height());
    let region = (
        w.saturating_sub(1626) / 2,
        h.saturating_sub(1084) / 2,
        1626.min(w),
        1084.min(h),
    );
    let region_req = RawDevelopRequest {
        settings,
        scale: 1.0,
        region: Some(region),
        exif_orientation: None,
    };
    let t = Instant::now();
    let tex_region = gpu.develop_raw(&filter, &region_req).expect("GPU 区域显影");
    let gpu_region_ms = elapsed_ms(t);
    let t = Instant::now();
    let cpu_region = platform_developer()
        .develop_region(&req, region)
        .expect("CPU 区域显影");
    let cpu_region_ms = elapsed_ms(t);
    let region_diff = compare_f32_flipped(&cpu_region.image, gpu, &tex_region);

    // 改 EV 复用同一滤镜
    let mut ev2 = settings;
    ev2.exposure_ev = 1.7;
    let ev_req = RawDevelopRequest {
        settings: ev2,
        scale: 1.0,
        region: None,
        exif_orientation: None,
    };
    let t = Instant::now();
    let tex_ev = gpu.develop_raw(&filter, &ev_req).expect("GPU 改 EV 显影");
    let gpu_ev_ms = elapsed_ms(t);
    let t = Instant::now();
    let cpu_ev = platform_developer()
        .develop(&RawRequest {
            settings: ev2,
            ..req
        })
        .expect("CPU 改 EV 显影");
    let cpu_ev_ms = elapsed_ms(t);
    let ev_diff = compare_f32_flipped(&cpu_ev.image, gpu, &tex_ev);

    json!({
        "path": path.file_name().and_then(|s| s.to_str()),
        "native": [native.0, native.1],
        "full": {"size": [w, h], "gpuMs": gpu_full_ms, "cpuMs": cpu_full_ms, "diff": {
            "maxAbs": full_diff.max_abs, "meanAbs": full_diff.mean_abs, "mismatches": full_diff.mismatches, "samples": full_diff.samples }},
        "display": {"gpuMs": gpu_display_ms, "cpuMs": cpu_display_ms,
            "mismatches": disp_mismatch, "samples": disp_total, "maxDiff": disp_max},
        "scaled": {"scale": scale, "size": [cpu_scaled.image.width(), cpu_scaled.image.height()],
            "gpuMs": gpu_scaled_ms, "cpuMs": cpu_scaled_ms, "maxAbs": scaled_diff.max_abs, "meanAbs": scaled_diff.mean_abs},
        "region": {"region": [region.0, region.1, region.2, region.3], "gpuMs": gpu_region_ms, "cpuMs": cpu_region_ms,
            "maxAbs": region_diff.max_abs, "meanAbs": region_diff.mean_abs},
        "evChangeReuse": {"gpuMs": gpu_ev_ms, "cpuMs": cpu_ev_ms, "maxAbs": ev_diff.max_abs, "meanAbs": ev_diff.mean_abs},
        "filterCreateMs": filter_ms,
    })
}

fn probe_ordinary(path: &Path, gpu: &PreviewGpu) -> serde_json::Value {
    let input = ReadOnlyInput::open(path, 512 * 1024 * 1024).expect("打开普通图");
    let id = input.identity();
    let verified = reuse_session(&input, id).expect("复用字节");
    let source = inspect(&verified, &Limits::default()).expect("探测普通图");
    let image = normalize(&source, &verified).expect("解码普通图");
    let t = Instant::now();
    let tex = gpu.upload_f32(&image).expect("上传 f32 纹理");
    let upload_ms = elapsed_ms(t);
    let t = Instant::now();
    let gpu8 = gpu.to_srgb8(&tex).expect("GPU 显示转换");
    let display_ms = elapsed_ms(t);
    let cpu8 = to_srgb8(&image, AlphaHandling::Keep);
    let (mismatch, total, max_diff) =
        compare_u8(&cpu8.rgba, &gpu8, image.width(), image.height(), false);
    // 浮点逐样本抽样核对（全幅 20MP 抽样 64 行 × 每 31 列）
    let read = tex
        .read_f32(0, 0, image.width(), image.height())
        .expect("回读纹理");
    let (w, h) = (image.width() as usize, image.height() as usize);
    let stride = image.stride();
    let data = image.as_slice();
    let mut max_abs = 0f32;
    let mut checked = 0u64;
    for y in (0..h).step_by(37) {
        let cpu_row = &data[y * stride..y * stride + w * 4];
        let tex_row = &read[y * w * 4..(y + 1) * w * 4];
        for x in (0..w).step_by(31) {
            for c in 0..4 {
                let d = (cpu_row[x * 4 + c] - tex_row[x * 4 + c]).abs();
                if d > max_abs {
                    max_abs = d;
                }
                checked += 1;
            }
        }
    }
    json!({
        "path": path.file_name().and_then(|s| s.to_str()),
        "size": [image.width(), image.height()],
        "uploadMs": upload_ms, "displayMs": display_ms,
        "displayMismatches": mismatch, "displaySamples": total, "displayMaxDiff": max_diff,
        "floatSampleMaxAbs": max_abs, "floatSamples": checked,
    })
}

fn main() {
    let out_path = std::env::args().nth(1).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../artifacts/v4-5.5-verification/probes/metal-source-probe.json")
            .display()
            .to_string()
    });
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let gpu = PreviewGpu::new();
    let mut result = serde_json::Map::new();
    for (key, rel) in [
        ("nef", "artifacts/v4-05-verification/fixtures/_DSC3073.NEF"),
        (
            "arw60",
            "datasets/person-samples/05_太郎活动中心_卡正站.ARW",
        ),
        ("cr3", "datasets/cr3-samples/Canon_EOS_R_CRAW_ISO_100.CR3"),
    ] {
        let path = root.join(rel);
        if path.exists() {
            let v = probe_raw(&path, &gpu);
            println!("{key}: {}", serde_json::to_string(&v).unwrap());
            result.insert(key.into(), v);
        }
    }
    for (key, rel) in [
        ("jpeg", "artifacts/v4-05-verification/fixtures/DSC_0055.JPG"),
        ("png", "datasets/raw-samples/lumicraft-r117.png"),
    ] {
        let path = root.join(rel);
        if path.exists() {
            let v = probe_ordinary(&path, &gpu);
            println!("{key}: {}", serde_json::to_string(&v).unwrap());
            result.insert(key.into(), v);
        }
    }
    if let Some(parent) = Path::new(&out_path).parent() {
        std::fs::create_dir_all(parent).expect("创建证据目录");
    }
    let mut file = File::create(&out_path).expect("写结果");
    writeln!(file, "{}", serde_json::to_string_pretty(&result).unwrap()).expect("写 JSON");
    println!("wrote {out_path}");
}

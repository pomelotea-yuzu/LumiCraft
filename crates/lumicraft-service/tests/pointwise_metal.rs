//! V4-05 · 交互逐像素链 Metal 后端对照（真机）：同一条 `PointwiseChain` 的
//! GPU 输出必须与 core 曝光/点算子公式同结果（容差内），alpha 逐位不变。
#![cfg(target_os = "macos")]
#![allow(
    clippy::cast_precision_loss,
    clippy::chunks_exact_to_as_chunks,
    reason = "合成对照夹具用像素坐标换算与固定 4 通道分块表达"
)]

use lumicraft_core::plan::{
    ContrastAdjustment, LightAdjustments, SaturationAdjustment, VibranceAdjustment,
};
use lumicraft_core::{PointwiseChain, WorkingImage};
use lumicraft_service::pointwise_metal::PointwiseGpu;

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn scale_around(y: f32, rgb: &mut [f32; 3], gain: f32) {
    for channel in rgb.iter_mut() {
        *channel = y + (*channel - y) * gain;
    }
}

/// 直接用 core 的算子方法按 CPU `PointOps` 顺序求值，作为 GPU 的参照。
fn cpu_reference(chain: &PointwiseChain, src: &[f32]) -> Vec<f32> {
    let mut out = src.to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        let mut rgb = [px[0], px[1], px[2]];
        for v in &mut rgb {
            *v *= chain.exposure_gain;
        }
        if let Some(wb) = chain.white_balance {
            for i in 0..3 {
                rgb[i] *= wb[i];
            }
        }
        if let Some(light) = chain.light {
            let gain = 2.0f32.powf(light.exponent_at(luma(rgb)));
            for v in &mut rgb {
                *v *= gain;
            }
        }
        if let Some(contrast) = chain.contrast {
            let gain = 2.0f32.powf(contrast.exponent_at(luma(rgb)));
            for v in &mut rgb {
                *v *= gain;
            }
        }
        if let Some(vibrance) = chain.vibrance {
            let gain = vibrance.gain_at(rgb);
            let y = luma(rgb);
            scale_around(y, &mut rgb, gain);
        }
        if let Some(saturation) = chain.saturation {
            let gain = saturation.gain();
            let y = luma(rgb);
            scale_around(y, &mut rgb, gain);
        }
        px[0] = rgb[0];
        px[1] = rgb[1];
        px[2] = rgb[2];
    }
    out
}

fn sample_image(width: u32, height: u32) -> WorkingImage {
    let mut data = vec![0f32; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let fx = x as f32 / (width - 1) as f32;
            let fy = y as f32 / (height - 1) as f32;
            // 覆盖暗部/中间调/高光/超白/负值与彩色饱和区，alpha 含半透明与全透明。
            data[i] = -0.08 + 1.35 * fx;
            data[i + 1] = 0.02 + 0.95 * fy;
            data[i + 2] = 0.10 + 0.80 * (1.0 - fx) * fy;
            data[i + 3] = match (x + y) % 5 {
                0 => 0.0,
                1 => 0.5,
                2 => 1.0,
                _ => 0.85,
            };
        }
    }
    WorkingImage::from_samples(width, height, width as usize * 4, data).unwrap()
}

fn chain() -> PointwiseChain {
    PointwiseChain {
        exposure_gain: 1.35,
        white_balance: Some([1.12, 0.98, 0.86]),
        light: Some(LightAdjustments {
            brightness: 0.15,
            highlights: -0.55,
            shadows: 0.6,
            whites: 0.25,
            blacks: -0.2,
        }),
        contrast: Some(ContrastAdjustment { contrast: 0.35 }),
        vibrance: Some(VibranceAdjustment { vibrance: 0.4 }),
        saturation: Some(SaturationAdjustment { saturation: -0.25 }),
    }
}

#[test]
fn pointwise_chain_gpu_matches_core_operator_formulas() {
    if !PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 96;
    let height = 64;
    let src = sample_image(width, height);
    let chain = chain();
    let output = PointwiseGpu::new()
        .execute(&chain, &src, None, None)
        .expect("Metal pointwise chain should run");
    let expected = cpu_reference(&chain, src.as_slice());
    assert_eq!(output.width(), width);
    assert_eq!(output.height(), height);
    for (i, (got, want)) in output.as_slice().iter().zip(expected.iter()).enumerate() {
        let tolerance = 5.0e-4 * (1.0 + want.abs());
        assert!(
            (got - want).abs() <= tolerance,
            "sample {i}: got {got}, want {want} (tolerance {tolerance})"
        );
    }
    // alpha 逐位不变（半透明与全透明都不能被颜色运算碰到）。
    for (got, want) in output
        .as_slice()
        .chunks_exact(4)
        .zip(src.as_slice().chunks_exact(4))
    {
        assert_eq!(got[3].to_bits(), want[3].to_bits());
    }
}

#[test]
fn identical_pixels_hit_cached_upload_across_runs() {
    if !PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let src = sample_image(48, 32);
    let gpu = PointwiseGpu::new();
    let first_chain = chain();
    let first = gpu
        .execute(&first_chain, &src, Some("fit:test"), None)
        .expect("first run");
    // 同一缓存键、不同参数：不得复用旧结果，应按新链重算。
    let second_chain = PointwiseChain {
        exposure_gain: 0.8,
        white_balance: None,
        light: None,
        contrast: Some(ContrastAdjustment { contrast: -0.4 }),
        vibrance: None,
        saturation: None,
    };
    let second = gpu
        .execute(&second_chain, &src, Some("fit:test"), None)
        .expect("second run");
    let expected = cpu_reference(&second_chain, src.as_slice());
    for (got, want) in second.as_slice().iter().zip(expected.iter()) {
        assert!(
            (got - want).abs() <= 5.0e-4 * (1.0 + want.abs()),
            "got {got}, want {want}"
        );
    }
    assert_ne!(first.as_slice(), second.as_slice(), "参数变了输出必须变");
}

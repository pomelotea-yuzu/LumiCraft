//! C21-01/02 · 深度供应者的准入、归一化、拒绝码与真实方向核对。
//! 合成供应者测试进门禁；真 Core ML 供应者定向测试默认 ignored（T12 真机运行）。

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_lossless,
    clippy::unnecessary_cast,
    clippy::items_after_statements,
    clippy::redundant_closure_for_method_calls,
    clippy::too_many_lines
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lumicraft_core::CoverageRect;
use lumicraft_service::depth::{
    CoreMlDepthProvider, DEPTH_H, DEPTH_W, DepthProvider, RawDepth, fit_proxy, normalize_raw,
};
use lumicraft_service::error::ServiceError;
use lumicraft_service::person::ProxyImage;

#[derive(Debug)]
struct CountingProvider {
    calls: Arc<AtomicUsize>,
    mode: &'static str,
}

impl DepthProvider for CountingProvider {
    fn version(&self) -> String {
        "synthetic.depth.r1".to_string()
    }

    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, ServiceError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match self.mode {
            "unavailable" => Err(ServiceError::Fault("depth.provider_unavailable")),
            "no_result" => Err(ServiceError::Fault("depth.no_result")),
            "bad" => Err(ServiceError::Fault("depth.invalid_result")),
            _ => {
                let count = (DEPTH_W * DEPTH_H) as usize;
                let depth = vec![0.5f32; count];
                let valid = vec![true; count];
                Ok(RawDepth {
                    depth,
                    valid,
                    width: DEPTH_W,
                    height: DEPTH_H,
                    rect: CoverageRect {
                        x0: 0,
                        y0: 0,
                        x1: DEPTH_W,
                        y1: DEPTH_H,
                    },
                    p02: 0.3,
                    p98: 0.7,
                })
            }
        }
    }
}

fn proxy(w: u32, h: u32, seed: u8) -> ProxyImage {
    ProxyImage {
        rgba: (0..(w * h * 4))
            .map(|i| ((i as u32 + seed as u32) % 251) as u8)
            .collect(),
        width: w,
        height: h,
    }
}

#[test]
fn counting_provider_reports_stable_states() {
    let calls = Arc::new(AtomicUsize::new(0));
    let ok = CountingProvider {
        calls: calls.clone(),
        mode: "ok",
    };
    let raw = ok.estimate(&proxy(100, 100, 1)).unwrap();
    assert_eq!(raw.depth.len(), (DEPTH_W * DEPTH_H) as usize);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    for (mode, code) in [
        ("unavailable", "depth.provider_unavailable"),
        ("no_result", "depth.no_result"),
        ("bad", "depth.invalid_result"),
    ] {
        let p = CountingProvider {
            calls: calls.clone(),
            mode,
        };
        let err = p.estimate(&proxy(100, 100, 2)).unwrap_err();
        assert!(
            err.stable_code().contains(code),
            "code={} want={code}",
            err.stable_code()
        );
    }
    // 每次调用都计数，拒绝也计入（准入拒绝在更外层，不在这里静默跳过）。
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[test]
fn fit_proxy_and_normalize_are_deterministic() {
    let (rgba, rect) = fit_proxy(&proxy(500, 300, 7));
    assert_eq!(rgba.len(), (DEPTH_W * DEPTH_H * 4) as usize);
    // 横图：fit 518×311，上下补 (392-311)/2=40（取整可能 40/41）
    assert_eq!(rect.width(), DEPTH_W);
    assert!(rect.height() <= DEPTH_H);
    assert_eq!(rect.x0, 0);
    assert!(rect.y0 <= 41);

    // 同样输入两次必须给同一结果（确定性，无随机散射）。
    let (rgba2, rect2) = fit_proxy(&proxy(500, 300, 7));
    assert_eq!(rgba, rgba2);
    assert_eq!(rect, rect2);
}

#[test]
fn near_constant_rejected_without_touching_padding() {
    let count = (DEPTH_W * DEPTH_H) as usize;
    let rect = CoverageRect {
        x0: 50,
        y0: 20,
        x1: 150,
        y1: 100,
    };
    // 有效区恒定，铺边区剧烈变化：不得靠铺边把 spread 抬过门槛。
    let mut values = vec![0.0f32; count];
    for y in rect.y0 as usize..rect.y1 as usize {
        for x in rect.x0 as usize..rect.x1 as usize {
            values[y * DEPTH_W as usize + x] = 0.5;
        }
    }
    assert!(normalize_raw(&values, rect).is_err());
}

/// 真 Core ML 供应者定向探针：需要本机已编译资源与 A/B 样片，默认不进门禁。
/// 运行：`LUMICRAFT_C21_DEPTH_MODEL=<...>/DepthSmall.mlmodelc \`
///   `LUMICRAFT_C21_SAMPLES=datasets cargo test -p lumicraft-service --test c21_depth_provider -- --ignored`
#[test]
#[ignore = "需要本机已编译模型与 A/B 样片，T12 定向运行"]
fn real_depth_on_registered_samples() {
    let samples = std::path::PathBuf::from(std::env::var("LUMICRAFT_C21_SAMPLES").unwrap());
    let model = std::env::var("LUMICRAFT_C21_DEPTH_MODEL").unwrap();
    unsafe { std::env::set_var("LUMICRAFT_C21_DEPTH_MODEL", model) };
    assert!(CoreMlDepthProvider::available());

    let provider = CoreMlDepthProvider;
    let a = samples.join("person-samples/picture1.jpg");
    let img = image::open(&a).unwrap().to_rgba8();
    let (w, h) = (img.width(), img.height());
    let proxy = ProxyImage {
        rgba: img.into_raw(),
        width: w,
        height: h,
    };
    let raw = provider.estimate(&proxy).unwrap();

    fn median_at(raw: &RawDepth, nx: f64, ny: f64) -> f32 {
        let x = (nx * DEPTH_W as f64).round() as usize;
        let y = (ny * DEPTH_H as f64).round() as usize;
        let mut v = Vec::new();
        for dy in -3isize..=3 {
            for dx in -3isize..=3 {
                let xx = (x as isize + dx).clamp(0, DEPTH_W as isize - 1) as usize;
                let yy = (y as isize + dy).clamp(0, DEPTH_H as isize - 1) as usize;
                let i = yy * DEPTH_W as usize + xx;
                if raw.valid[i] {
                    v.push(raw.depth[i]);
                }
            }
        }
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    }

    // T01 预登记：近栈道(0.55,0.66) > 中树线(0.15,0.58) > 远雪山(0.18,0.31)。
    // 注意坐标是原图归一化，模型输入经等比+铺边；这里按模型坐标抽样，
    // A 为竖图 fit 196×392、ox=161，故原图 x 需映射：mx=161+nx*196, my=ny*392。
    fn map_vertical(nx: f64, ny: f64) -> (f64, f64) {
        ((161.0 + nx * 196.0) / DEPTH_W as f64, ny)
    }
    let (nx, ny) = map_vertical(0.55, 0.66);
    let near = median_at(&raw, nx, ny);
    let (nx, ny) = map_vertical(0.15, 0.58);
    let mid = median_at(&raw, nx, ny);
    let (nx, ny) = map_vertical(0.18, 0.31);
    let far = median_at(&raw, nx, ny);
    assert!(
        near > mid && mid > far,
        "层次应近>中>远: near={near} mid={mid} far={far}"
    );

    let pv = provider.version();
    assert!(
        pv.contains("dadiv2s.f16.518x392"),
        "解释版本应锁定预处理: {pv}"
    );

    // B 图发丝边缘：横图 5000×3333 → fit 518×345，oy=(392-345)/2≈23。
    // 预登记发束(0.62,0.33) 应比发隙/亮天(0.66,0.33 / 0.85,0.15) 更近。
    let b = samples.join("person-samples/picture4.jpg");
    let img_b = image::open(&b).unwrap().to_rgba8();
    let (bw, bh) = (img_b.width(), img_b.height());
    let proxy_b = ProxyImage {
        rgba: img_b.into_raw(),
        width: bw,
        height: bh,
    };
    let raw_b = provider.estimate(&proxy_b).unwrap();
    fn map_horizontal(nx: f64, ny: f64) -> (f64, f64) {
        (nx, (23.0 + ny * 345.0) / DEPTH_H as f64)
    }
    let (nx, ny) = map_horizontal(0.62, 0.33);
    let strand = median_at(&raw_b, nx, ny);
    let (nx, ny) = map_horizontal(0.66, 0.33);
    let gap = median_at(&raw_b, nx, ny);
    let (nx, ny) = map_horizontal(0.85, 0.15);
    let sky = median_at(&raw_b, nx, ny);
    println!("B 发丝边缘: hair_strand={strand:.4} hair_gap={gap:.4} sky_open={sky:.4}");
    assert!(
        strand > gap,
        "发束应比发隙更近(分层): strand={strand} gap={gap}"
    );
    assert!(
        gap > sky || (gap - sky).abs() < 0.05,
        "发隙天空应不比开阔天空更近: gap={gap} sky={sky}"
    );
}

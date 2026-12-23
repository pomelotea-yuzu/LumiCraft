//! C33 · 默认后端安装入口证据：正式服务声明 Metal 为默认路径。
//!
//! 独立 integration test（独立进程）：`install_default_lens_backend` 会置位进程级 required
//! 并安装全局后端，需在干净进程里验证，不污染其他测试。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "像素对照夹具用固定 4 通道分块、显式索引与 clamp 后的量化"
)]

use lumicraft_core::{
    apply_lens_blur, apply_lens_blur_dispatched, is_lens_backend_required, lens_kernel_identity,
};
use lumicraft_service::EditorService;

const W: u32 = 64;
const H: u32 = 48;

fn fixture() -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut src = vec![0.0f32; (W * H * 4) as usize];
    let mut depth = vec![0.5f32; (W * H) as usize];
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            let v = if x % 4 < 2 { 0.9 } else { 0.1 };
            src[i..i + 4].copy_from_slice(&[v, v, v, 1.0]);
            depth[(y * W + x) as usize] = if y < H / 2 { 0.7 } else { 0.1 };
        }
    }
    let guide = vec![0.5f32; (W * H) as usize];
    (src, depth, guide)
}

#[test]
fn service_installs_metal_as_default_and_required() {
    let service = EditorService::new();

    // 安装前：没有要求平台后端。
    assert!(!is_lens_backend_required());

    let startup = match service.install_default_lens_backend() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("本机无可用 Metal 设备，跳过默认路径安装证据（如实登记）: {e}");
            return;
        }
    };

    // 安装后：声明要求后端，全局身份是 Metal（真实装载，非配置/暖缓存）。
    assert!(is_lens_backend_required());
    let identity = lens_kernel_identity().expect("安装后应有全局后端身份");
    assert!(
        identity.contains("lens-kernel:metal:"),
        "默认后端身份={identity}"
    );
    assert_eq!(identity, startup.identity);
    assert!(startup.device.contains("Apple"));
    eprintln!(
        "DEFAULT_BACKEND identity={identity} device={} maxThreads={}",
        startup.device, startup.max_threads
    );

    // 经正式默认入口（apply_lens_blur_dispatched，即 execute_lens_plan 走的那条）执行，
    // 结果与 CPU 叶算子同目标一致，证明默认路径确实调用了 Metal 核。
    let (src, depth, guide) = fixture();
    let mut expected = src.clone();
    apply_lens_blur(&mut expected, &depth, &guide, W, H, 0.7, 100);
    let mut actual = src.clone();
    apply_lens_blur_dispatched(&mut actual, &depth, &guide, W, H, 0.7, 100).unwrap();

    let max_diff = expected
        .iter()
        .zip(actual.iter())
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    eprintln!("DEFAULT_PATH_LINEAR_MAX_DIFF={max_diff:.8}");
    assert!(max_diff < 1e-3, "默认路径应与 CPU 同目标: {max_diff}");

    // 默认路径的量化层逐点一致。
    for (a, b) in expected.iter().zip(actual.iter()) {
        let qa = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        let qb = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
        assert_eq!(qa, qb, "量化层应逐点一致");
    }
}

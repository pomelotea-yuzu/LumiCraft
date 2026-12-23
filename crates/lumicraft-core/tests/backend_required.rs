//! C33 D3 · 后端必需的进程语义：require 后缺后端不得静默回退 CPU。
//!
//! 独立 integration test（独立进程）以免 `REQUIRED` 全局状态污染并行单测。

#![allow(clippy::cast_possible_truncation, reason = "夹具格尺寸为固定小常量")]

use lumicraft_core::{
    LensExecError, apply_lens_blur_dispatched, install_lens_kernel, is_lens_backend_required,
    require_lens_backend, uninstall_lens_kernel,
};

#[test]
fn required_backend_never_silently_falls_back_to_cpu() {
    let (w, h) = (4usize, 2usize);
    let mut src = vec![0.0f32; w * h * 4];
    let depth = vec![0.8f32; w * h];
    let guide = vec![0.5f32; w * h];

    // 未 require、未安装：默认走 CPU 参照，可执行。
    assert!(!is_lens_backend_required());
    apply_lens_blur_dispatched(&mut src, &depth, &guide, w as u32, h as u32, 0.5, 80).unwrap();

    // 声明要求后端后：缺后端是显式失败，不静默 CPU。
    require_lens_backend();
    assert!(is_lens_backend_required());
    let before = src.clone();
    assert_eq!(
        apply_lens_blur_dispatched(&mut src, &depth, &guide, w as u32, h as u32, 0.5, 80),
        Err(LensExecError::Unavailable)
    );
    assert_eq!(src, before, "失败不得改动像素");

    // 安装后端后恢复可执行（装一个 CPU 参照后端作替身，验证 required 下的正常路径）。
    install_lens_kernel(std::sync::Arc::new(lumicraft_core::CpuLensKernel));
    apply_lens_blur_dispatched(&mut src, &depth, &guide, w as u32, h as u32, 0.5, 80).unwrap();
    uninstall_lens_kernel();
}

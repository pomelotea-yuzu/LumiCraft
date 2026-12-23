//! C14 · 仅在 macOS 目标编译进程内 Vision 桥接。
//!
//! 编译产物只进 Cargo OUT_DIR；Objective-C 源文件本身入库，任何图片、模型或
//! 预览素材都不进构建。部署目标保持 13.0，Vision 只在 @available 门后动态解析。

fn main() {
    println!("cargo:rerun-if-changed=person_vision_bridge.m");
    println!("cargo:rerun-if-changed=skin_vision_bridge.m");
    println!("cargo:rerun-if-changed=warp_vision_bridge.m");
    println!("cargo:rerun-if-changed=culling_eye_bridge.m");
    println!("cargo:rerun-if-changed=sky_coreml_bridge.m");
    println!("cargo:rerun-if-changed=depth_coreml_bridge.m");
    println!("cargo:rerun-if-changed=lens_metal_bridge.m");
    println!("cargo:rerun-if-changed=pointwise_metal_bridge.m");
    println!("cargo:rerun-if-changed=edr_view_bridge.m");
    println!("cargo:rerun-if-changed=photo_layer_bridge.m");
    println!("cargo:rerun-if-changed=preview_metal_bridge.m");
    println!("cargo:rerun-if-changed=shaders/lc_lens_blur.metal");
    println!("cargo:rerun-if-changed=shaders/lc_pointwise.metal");
    // 自定义 cfg 必须对所有目标声明，否则非 macOS 上 rustc 报 unexpected cfg。
    println!("cargo:rustc-check-cfg=cfg(lumicraft_has_metallib)");
    println!("cargo:rustc-check-cfg=cfg(lumicraft_has_pointwise_metallib)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let library = std::path::Path::new(&out_dir).join("liblc_vision_bridge.a");
    let mut objects = Vec::new();
    for source in [
        "person_vision_bridge.m",
        "skin_vision_bridge.m",
        "warp_vision_bridge.m",
        "culling_eye_bridge.m",
        "sky_coreml_bridge.m",
        "depth_coreml_bridge.m",
        "lens_metal_bridge.m",
        "pointwise_metal_bridge.m",
        "edr_view_bridge.m",
        "photo_layer_bridge.m",
        "preview_metal_bridge.m",
    ] {
        let object = std::path::Path::new(&out_dir).join(source.replace(".m", ".o"));
        let status = std::process::Command::new("clang")
            .args([
                "-fobjc-arc",
                "-fmodules",
                "-mmacosx-version-min=13.0",
                "-O2",
                "-c",
                source,
                "-o",
            ])
            .arg(&object)
            .status()
            .expect("clang 可用");
        assert!(status.success(), "Vision 桥接编译失败: {source}");
        objects.push(object);
    }
    let status = std::process::Command::new("ar")
        .arg("rcs")
        .arg(&library)
        .args(&objects)
        .status()
        .expect("ar 可用");
    assert!(status.success(), "Vision 静态库归档失败");
    println!("cargo:rustc-link-search=native={out_dir}");
    println!("cargo:rustc-link-lib=static=lc_vision_bridge");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=CoreGraphics");
    println!("cargo:rustc-link-lib=framework=CoreVideo");
    println!("cargo:rustc-link-lib=framework=CoreML");
    // C33：Metal 为 macOS 13 系统必备框架，散景执行段走它；shader 源码内嵌编进二进制。
    println!("cargo:rustc-link-lib=framework=Metal");
    // V3-19：原生 EDR 呈现视图（NSView + CAMetalLayer）。
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=QuartzCore");
    // V4-5.5：原生照片层位于 WKWebView 下方（查找并置透明）。
    println!("cargo:rustc-link-lib=framework=WebKit");
    // 弱链接：macOS 13 仍能启动二进制，只是检测明确报不可用。
    println!("cargo:rustc-link-arg=-Wl,-weak_framework,Vision");
    // C33 T03（D1）：有完整 Xcode 的 metal 工具链时，构建期把 shader 预编译为随包
    // `.metallib`（运行期 newLibraryWithData，不依赖现装工具）；无工具链（仅 CLT/CI）
    // 时保持源码内嵌、运行期建库的既有形态，不阻塞构建。两种形态由 cfg 区分，
    // 执行身份分别记 `mlib<长度>` / `src<长度>`，不进成像身份。
    let metal_available = std::process::Command::new("xcrun")
        .args(["-f", "metal"])
        .output()
        .is_ok_and(|output| output.status.success());
    let mut has_metallib = false;
    let mut has_pointwise_metallib = false;
    if metal_available {
        has_metallib = compile_metallib("lc_lens_blur", std::path::Path::new(&out_dir));
        has_pointwise_metallib = compile_metallib("lc_pointwise", std::path::Path::new(&out_dir));
    }
    if has_metallib {
        println!("cargo:rustc-cfg=lumicraft_has_metallib");
    }
    if has_pointwise_metallib {
        println!("cargo:rustc-cfg=lumicraft_has_pointwise_metallib");
    }
}

/// 把 `shaders/<name>.metal` 预编译为 `<OUT_DIR>/<name>.metallib`；缺工具链返回 false。
fn compile_metallib(name: &str, out_dir: &std::path::Path) -> bool {
    let air = out_dir.join(format!("{name}.air"));
    let metallib = out_dir.join(format!("{name}.metallib"));
    let compiled = std::process::Command::new("xcrun")
        .args([
            "-sdk",
            "macosx",
            "metal",
            "-mmacosx-version-min=13.0",
            "-c",
            &format!("shaders/{name}.metal"),
            "-o",
        ])
        .arg(&air)
        .status()
        .is_ok_and(|status| status.success());
    compiled
        && std::process::Command::new("xcrun")
            .args(["-sdk", "macosx", "metallib"])
            .arg(&air)
            .arg("-o")
            .arg(&metallib)
            .status()
            .is_ok_and(|status| status.success())
}

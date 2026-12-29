fn main() {
    // CoreML 模型体积大、按红线不入库（见 .gitignore 的 *.mlmodelc/），干净 CI
    // checkout 里没有 resources/*.mlmodelc。tauri-build 会把 tauri.conf.json 里
    // 列出的 bundle.resources 当成必须存在的路径，缺失即让 build script 失败。
    //
    // 这里用官方的 TAURI_CONFIG 覆盖机制：仅在模型缺失时把 bundle.resources 覆盖为空，
    // 让门禁在干净 checkout 上能编译；本机模型齐全时不设置，打包仍会带上两个模型。
    // 外部（如全量检查）可能已传入 build.frontendDist 等覆写，必须保留其余字段。
    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let models = [
        crate_dir.join("resources/SkySegSmall.mlmodelc"),
        crate_dir.join("resources/DepthSmall.mlmodelc"),
    ];
    if models.iter().any(|path| !path.exists()) {
        println!("cargo:rerun-if-changed=resources");
        println!(
            "cargo:warning=CoreML 模型资源缺失，门禁构建跳过 bundle.resources；本机打包请先放置模型"
        );
        let mut config: serde_json::Value = match std::env::var("TAURI_CONFIG") {
            Ok(raw) => serde_json::from_str(&raw).expect("TAURI_CONFIG 必须是 JSON 片段"),
            Err(_) => serde_json::Value::Object(serde_json::Map::new()),
        };
        config["bundle"]["resources"] = serde_json::json!([]);
        let merged = config.to_string();
        // SAFETY: 单线程 build script，在调用 tauri_build::build() 之前设置，
        // 同一进程内后续读取；不存在并发读取该变量的线程。
        unsafe {
            std::env::set_var("TAURI_CONFIG", merged);
        }
    }

    tauri_build::build();

    // macOS 系统文件面板按主 bundle 的本地化目录选语言：开发模式直接运行裸二进制，
    // 不读取 .app 的 Info.plist，需在可执行文件旁提供 lproj 目录才能跟随系统语言。
    if let Ok(out_dir) = std::env::var("OUT_DIR")
        && let Some(profile_dir) = std::path::Path::new(&out_dir).ancestors().nth(3)
    {
        for lproj in ["zh-Hans.lproj", "en.lproj"] {
            let _ = std::fs::create_dir_all(profile_dir.join(lproj));
        }
    }
}

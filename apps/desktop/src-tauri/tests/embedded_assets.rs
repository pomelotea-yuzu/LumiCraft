// V4-01 · 枚举 Tauri 实际嵌入的前端资产，逐项核对本轮正式构建清单的路径与 SHA。
// LUMICRAFT_FRONTEND_MANIFEST 指定 manifest.json；可选 LUMICRAFT_EXPECTED_TEXT
// 验证 mark_controller 的受控改动确实进入嵌入资产。
use sha2::{Digest, Sha256};
use tauri::utils::assets::AssetKey;

#[test]
fn embedded_frontend_matches_manifest() {
    let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    let assets = context.assets();
    let keys: Vec<String> = assets
        .iter()
        .map(|(key, _)| key.trim_start_matches('/').to_string())
        .collect();
    assert!(
        keys.iter().any(|k| k == "production.html"),
        "缺少正式页面资产"
    );
    assert!(
        keys.iter().any(|k| k == "vendor/@tauri-apps/api/core.js"),
        "缺少官方 Tauri SDK 资产"
    );
    let Ok(manifest_path) = std::env::var("LUMICRAFT_FRONTEND_MANIFEST") else {
        return;
    };
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(manifest_path).expect("读取 manifest 失败"))
            .expect("解析 manifest 失败");
    let outputs = manifest["outputs"]
        .as_array()
        .expect("manifest.outputs 缺失");
    for entry in outputs {
        let path = entry["path"]
            .as_str()
            .expect("输出路径缺失")
            .strip_prefix("frontend/")
            .expect("输出路径必须位于 frontend/ 下");
        let content = assets
            .get(&AssetKey::from(path))
            .unwrap_or_else(|| panic!("包内缺少嵌入资产：{path}"));
        let digest = format!("{:x}", Sha256::digest(content.as_ref()));
        assert_eq!(
            digest,
            entry["sha256"].as_str().expect("摘要缺失"),
            "嵌入资产内容不符：{path}"
        );
        if path == "culling/mark_controller.js"
            && let Ok(expected) = std::env::var("LUMICRAFT_EXPECTED_TEXT")
        {
            assert!(
                String::from_utf8_lossy(content.as_ref()).contains(&expected),
                "受控改动未进入嵌入资产：{path}"
            );
        }
    }
    assert_eq!(
        keys.len(),
        outputs.len(),
        "包内嵌入资产数量与本轮清单不一致：{:?}",
        keys
    );
}

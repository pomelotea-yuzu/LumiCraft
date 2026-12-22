// V3-26 · 资源分享包命令。派生、预检是纯逻辑；发布、读清单是文件操作。
use super::*;
use lumicraft_service::share_import::{self, LocalIndex};
use lumicraft_service::share_package::{self, ShareSelection, ShareSource};
use lumicraft_service::{share_flow, share_package::ShareDerivation};

/// 派生分享结果：预览与清单绑定同一派生结果。
#[tauri::command]
pub fn prod_share_derive(
    sources: Vec<ShareSource>,
    selection: ShareSelection,
) -> Result<serde_json::Value, String> {
    let derivation = share_package::derive(&sources, &selection);
    let text = derivation
        .to_json()
        .map_err(|e| e.stable_code().to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// 发布分享包：目标目录由原生面板选定（尚不存在）。载荷映射由前端按派生结果提供。
#[tauri::command]
#[allow(non_snake_case, reason = "Tauri 命令参数沿用前端 camelCase 调用口径")]
pub fn prod_share_publish(
    derivationJson: String,
    path: String,
    payloads: Vec<(String, String)>,
) -> Result<serde_json::Value, String> {
    let derivation: ShareDerivation =
        serde_json::from_str(&derivationJson).map_err(|e| e.to_string())?;
    let mapped: Vec<(String, std::path::PathBuf)> = payloads
        .into_iter()
        .map(|(package_path, source)| (package_path, std::path::PathBuf::from(source)))
        .collect();
    let published = share_flow::publish(&std::path::PathBuf::from(&path), &derivation, &mapped)
        .map_err(|e| e.stable_code().to_string())?;
    Ok(
        json!({ "path": published.to_string_lossy().to_string(), "itemCount": derivation.items.len() }),
    )
}

/// 导入预检：从分享包读回派生结果，按本机目录区分新增/复用/同名异内容/缺依赖。
#[tauri::command]
pub fn prod_share_precheck(path: String) -> Result<serde_json::Value, String> {
    let derivation = share_flow::read_manifest(&std::path::PathBuf::from(&path))
        .map_err(|e| e.stable_code().to_string())?;
    // 本机目录当前为空投影：真实入口的目录由前端读取后传入；这里给出派生结果与空索引预览。
    let local = LocalIndex::new();
    let preview = share_import::precheck(&derivation, &local, &std::collections::BTreeMap::new());
    let text = format!(
        "{{\"format\":{},\"previewKey\":\"{}\",\"rows\":[{}],\"pendingDependencies\":[{}]}}",
        preview.format,
        preview.preview_key,
        preview
            .rows
            .iter()
            .map(|r| format!(
                "{{\"id\":\"{}\",\"decision\":\"{}\"}}",
                r.item.id,
                match r.decision {
                    share_import::ImportDecision::Add => "add",
                    share_import::ImportDecision::Reuse => "reuse",
                    share_import::ImportDecision::NameConflict => "conflict",
                    share_import::ImportDecision::MissingDependency => "missing",
                }
            ))
            .collect::<Vec<_>>()
            .join(","),
        preview
            .pending_dependencies
            .iter()
            .map(|d| format!("\"{}\"", d))
            .collect::<Vec<_>>()
            .join(",")
    );
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// 默认分享包名。
#[tauri::command]
pub fn prod_share_default_name() -> serde_json::Value {
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    json!({ "name": format!("lumicraft-share-{stamp}") })
}

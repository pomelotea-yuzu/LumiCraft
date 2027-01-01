// V3-26/V4-21 · 资源分享包命令。
// V4-21/任务4-5：派生与发布改为服务端口径（share_derive 模块 + prod_share_*_v2），
// 由页面传入派生 JSON 与载荷映射的旧命令已删除；导入预检由任务 6 以目标档库
// 真实索引替换（旧空索引口径一并移除）。
use super::*;

/// 默认分享包名。
#[tauri::command]
pub fn prod_share_default_name() -> serde_json::Value {
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    json!({ "name": format!("lumicraft-share-{stamp}") })
}

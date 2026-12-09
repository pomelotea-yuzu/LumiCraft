// C14 · build-candidate.sh 的最小 Tauri v2 `core` 入口。
// 与 @tauri-apps/api/core 的正式入口同义：只转发到 WebView 注入的 IPC。
export async function invoke(cmd, args = {}) {
  return window.__TAURI_INTERNALS__.invoke(cmd, args);
}

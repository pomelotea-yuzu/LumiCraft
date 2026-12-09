// C14 · build-candidate.sh 的最小 Tauri v2 `event` 入口。
// 正式 API 也是经 `plugin:event|listen` 注册回调；返回的函数用于退订。
export async function listen(event, handler) {
  return window.__TAURI_INTERNALS__.invoke('plugin:event|listen', { event, handler });
}

export async function once(event, handler) {
  const unlisten = await listen(event, (payload) => {
    unlisten();
    handler(payload);
  });
  return unlisten;
}

export async function emit(event, payload) {
  return window.__TAURI_INTERNALS__.invoke('plugin:event|emit', { event, payload });
}

// C14 · build-candidate.sh 的最小 Tauri v2 `event` 入口。
// 正式 API 也是经 `plugin:event|listen` 注册回调；返回的函数用于退订。
export async function listen(event, handler) {
  const ipc = window.__TAURI_INTERNALS__;
  const eventId = await ipc.invoke('plugin:event|listen', {
    event,
    target: { kind: 'Any' },
    handler: ipc.transformCallback(handler),
  });
  return async () => {
    window.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener(event, eventId);
    await ipc.invoke('plugin:event|unlisten', { event, eventId });
  };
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

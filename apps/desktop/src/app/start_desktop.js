// FIX10 · 任务25：显式启动/销毁装配。
// 入口只负责创建生命周期作用域并启动工作区；启动失败会清理已登记资源，
// 销毁后可重新调用 startDesktop 重建。
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createDesktopLifecycle } from "../shell/desktop_lifecycle.js";
import { mountDesktopWorkspace } from "./desktop_workspace.js";

function showStartupFailure(document, error) {
  const target = document?.getElementById?.("error");
  if (!target) return;
  target.textContent = `启动失败：${String(error?.message ?? error)}`;
}

export async function startDesktop({
  document = globalThis.document,
  invoke: invokeFn = invoke,
  listen: listenFn = listen,
  mountWorkspace = mountDesktopWorkspace,
} = {}) {
  const lifecycle = createDesktopLifecycle();
  let mounted = null;
  try {
    mounted = await mountWorkspace({ lifecycle, document, invoke: invokeFn, listen: listenFn });
    let destroyed = false;
    return {
      lifecycle,
      mounted,
      destroy() {
        if (destroyed) return;
        destroyed = true;
        lifecycle.dispose();
        mounted?.destroy?.();
      },
    };
  } catch (error) {
    lifecycle.dispose();
    showStartupFailure(document, error);
    throw error;
  }
}

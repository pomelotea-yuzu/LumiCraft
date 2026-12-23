// V3-20 · 参考图分栏视图控制器：外部文件选择/拖放、只读帧、取色与赋色草稿。
// 只持有参考会话 id、取景与色样；编辑侧命令与共享试用由页面保留。
// 模块导入没有 DOM/IPC 副作用，装配与事件绑定全部由页面显式调用。

export function referenceFilters() {
  return [{
    name: "照片",
    extensions: ["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "webp", "avif"],
  }];
}

// 从 dialog|open 结果取路径；取消返回 null。
export function pickedPath(result) {
  if (typeof result === "string" && result) return result;
  if (result && typeof result === "object" && typeof result.path === "string" && result.path) {
    return result.path;
  }
  return null;
}

// 从拖放事件取第一个本地文件路径；只接受 file:// 或普通绝对路径。
export function droppedPath(event) {
  const file = event?.dataTransfer?.files?.[0];
  if (!file) return null;
  const path = file.path || (typeof file.webkitRelativePath === "string" ? file.webkitRelativePath : "");
  return path || null;
}

// 画布点击 → 参考帧坐标。canvas 矩形与帧尺寸的缩放（适窗），坐标越界返回 null。
export function samplePoint(event, canvasRect, frameSize) {
  if (!canvasRect || !frameSize || !frameSize.width || !frameSize.height) return null;
  const scaleX = canvasRect.width / frameSize.width;
  const scaleY = canvasRect.height / frameSize.height;
  if (!scaleX || !scaleY) return null;
  const x = Math.floor((event.clientX - canvasRect.left) / scaleX);
  const y = Math.floor((event.clientY - canvasRect.top) / scaleY);
  if (x < 0 || y < 0 || x >= frameSize.width || y >= frameSize.height) return null;
  return { x, y };
}

export function createReferenceView({
  document: doc,
  invoke,
  status,
  fail,
  onColorSample,
  onReferenceChanged,
}) {
  const el = {
    pane: doc.getElementById("reference-pane"),
    openBtn: doc.getElementById("reference-open"),
    closeBtn: doc.getElementById("reference-close"),
    canvas: doc.getElementById("reference-canvas"),
    name: doc.getElementById("reference-name"),
    note: doc.getElementById("reference-note"),
    status: doc.getElementById("reference-status"),
    drop: doc.getElementById("reference-drop"),
  };
  let sessionId = 0;
  let generation = 0;
  let frameSize = null;
  let bound = false;

  function show(open) {
    if (el.pane) el.pane.hidden = !open;
  }

  async function openPath(path) {
    if (!path) return;
    if (sessionId) await close();
    const info = await invoke("prod_reference_open", { req: { path } });
    sessionId = info.sessionId;
    generation += 1;
    frameSize = { width: info.width, height: info.height };
    if (el.name) el.name.textContent = info.fileName || "";
    if (el.note) {
      el.note.textContent = info.interpretationNote || "";
      el.note.hidden = !info.interpretationNote;
    }
    show(true);
    onReferenceChanged?.();
    status?.(`参考图已载入：${info.fileName || ""}`);
    await render("fit");
  }

  async function close() {
    if (sessionId) {
      await invoke("prod_reference_close", { req: { sessionId } }).catch(() => {});
    }
    sessionId = 0;
    generation += 1;
    frameSize = null;
    show(false);
    onReferenceChanged?.();
  }

  async function render(mode) {
    if (!sessionId || !el.canvas) return;
    const gen = generation;
    const rect = el.canvas.getBoundingClientRect?.() || { width: 0, height: 0 };
    const bytes = await invoke("prod_reference_frame", {
      req: {
        sessionId,
        mode,
        width: Math.max(1, Math.round(rect.width || 512)),
        height: Math.max(1, Math.round(rect.height || 512)),
      },
    });
    if (gen !== generation || !sessionId) return; // 迟到回执丢弃
    const blob = new Blob([new Uint8Array(bytes)], { type: "image/png" });
    const url = URL.createObjectURL(blob);
    const image = new Image();
    await new Promise((resolve, reject) => {
      image.onload = resolve;
      image.onerror = reject;
      image.src = url;
    });
    const ctx = el.canvas.getContext("2d");
    el.canvas.width = image.width;
    el.canvas.height = image.height;
    ctx.drawImage(image, 0, 0);
    URL.revokeObjectURL(url);
  }

  function bind() {
    if (bound) return;
    bound = true;
    el.openBtn?.addEventListener("click", async () => {
      try {
        const result = await invoke("plugin:dialog|open", { options: { filters: referenceFilters() } });
        const path = pickedPath(result);
        if (path) await openPath(path);
      } catch (error) {
        fail?.(error?.message || String(error));
      }
    });
    el.closeBtn?.addEventListener("click", () => close().catch((error) => fail?.(error?.message || String(error))));
    el.drop?.addEventListener("dragover", (event) => { event.preventDefault?.(); });
    el.drop?.addEventListener("drop", (event) => {
      event.preventDefault?.();
      const path = droppedPath(event);
      if (path) openPath(path).catch((error) => fail?.(error?.message || String(error)));
    });
    el.canvas?.addEventListener("click", async (event) => {
      if (!sessionId) return;
      const rect = el.canvas.getBoundingClientRect();
      const point = samplePoint(event, { width: rect.width, height: rect.height }, frameSize);
      if (!point) return;
      const gen = generation;
      const sample = await invoke("prod_reference_sample", {
        req: { sessionId, x: point.x, y: point.y, radius: 0 },
      });
      if (gen !== generation || !sample) return;
      onColorSample?.(sample);
      if (el.status) el.status.textContent = `已取色 ${sample.r},${sample.g},${sample.b}（${sample.space}）`;
    });
  }

  return {
    bind,
    openPath,
    close,
    render,
    get sessionId() { return sessionId; },
    get frameSize() { return frameSize; },
  };
}

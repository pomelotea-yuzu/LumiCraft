// V3-20 / V4-14 · 参考图分栏视图控制器：外部文件选择/拖放、有界临时准备、
// 首帧解码后的代次接纳、只读帧、取色与赋色草稿。只持有参考会话 id、取景与色样。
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
  let pendingId = 0;
  let sampleSeq = 0;
  let bound = false;

  function show(open) {
    if (el.pane) el.pane.hidden = !open;
  }

  function discardPending() {
    const id = pendingId;
    pendingId = 0;
    if (id) void invoke("prod_reference_discard", { req: { preparedId: id } }).catch(() => {});
  }

  // 先渲染并解码，再按代次接受；失败或迟到时旧参考与画面保持不动。
  async function decodePreparedFrame(preparedId, gen, mode = "fit") {
    const rect = el.canvas?.getBoundingClientRect?.() || { width: 0, height: 0 };
    const bytes = await invoke("prod_reference_frame", {
      req: {
        preparedId,
        mode,
        width: Math.max(1, Math.round(rect.width || 512)),
        height: Math.max(1, Math.round(rect.height || 512)),
      },
    });
    if (gen !== generation || !preparedId) return false;
    const size = await decodePng(bytes);
    if (size) frameSize = size;
    return gen === generation;
  }

  async function decodePng(bytes) {
    if (!el.canvas) return null;
    const blob = new Blob([new Uint8Array(bytes)], { type: "image/png" });
    const url = URL.createObjectURL(blob);
    const image = new Image();
    try {
      await new Promise((resolve, reject) => {
        image.onload = resolve;
        image.onerror = reject;
        image.src = url;
      });
      const ctx = el.canvas.getContext("2d");
      el.canvas.width = image.width;
      el.canvas.height = image.height;
      ctx.drawImage(image, 0, 0);
      return { width: image.width, height: image.height };
    } finally {
      URL.revokeObjectURL(url);
    }
  }

  async function openPath(path) {
    if (!path) return;
    const gen = ++generation;
    discardPending();
    let prepared;
    try {
      prepared = await invoke("prod_reference_prepare", { req: { path } });
      if (gen !== generation) {
        void invoke("prod_reference_discard", { req: { preparedId: prepared.preparedId } }).catch(() => {});
        return;
      }
      pendingId = prepared.preparedId;
      const drawn = await decodePreparedFrame(prepared.preparedId, gen);
      if (!drawn || gen !== generation) return;
      const info = await invoke("prod_reference_accept", { req: { preparedId: prepared.preparedId } });
      if (gen !== generation) {
        void invoke("prod_reference_close", { req: { sessionId: info.sessionId } }).catch(() => {});
        return;
      }
      pendingId = 0;
      sessionId = info.sessionId;
      // frameSize 已在首帧解码时绑定实际呈现帧尺寸，与取色坐标同源。
      if (el.name) el.name.textContent = info.fileName || "";
      if (el.note) {
        el.note.textContent = info.interpretationNote || "";
        el.note.hidden = !info.interpretationNote;
      }
      show(true);
      onReferenceChanged?.();
      status?.(`参考图已载入：${info.fileName || ""}`);
    } catch (error) {
      // 坏图替换保留旧参考与旧画面，只释放临时租约。
      if (prepared?.preparedId) {
        void invoke("prod_reference_discard", { req: { preparedId: prepared.preparedId } }).catch(() => {});
      }
      if (pendingId === prepared?.preparedId) pendingId = 0;
      fail?.(error?.message || String(error));
    }
  }

  async function close() {
    generation += 1;
    discardPending();
    const old = sessionId;
    sessionId = 0;
    frameSize = null;
    if (old) {
      await invoke("prod_reference_close", { req: { sessionId: old } }).catch(() => {});
    }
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
    const size = await decodePng(bytes);
    if (size && gen === generation) frameSize = size;
  }

  function bind() {
    if (bound) return;
    bound = true;
    const pickAndOpen = async () => {
      try {
        const result = await invoke("plugin:dialog|open", { options: { filters: referenceFilters() } });
        const path = pickedPath(result);
        if (path) await openPath(path);
      } catch (error) {
        fail?.(error?.message || String(error));
      }
    };
    el.openBtn?.addEventListener("click", pickAndOpen);
    doc.getElementById("reference-replace")?.addEventListener("click", pickAndOpen);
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
      const point = samplePoint(event, rect, frameSize);
      if (!point) return;
      const gen = generation;
      const seq = ++sampleSeq;
      const sample = await invoke("prod_reference_sample", {
        req: { sessionId, x: point.x, y: point.y, radius: 0 },
      });
      if (gen !== generation || seq !== sampleSeq || !sample) return;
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
    get pendingId() { return pendingId; },
  };
}

// 源码模块边界整理 · 桌面批：任务区投影、换目录重试与有界刷新。
// 只持有当前批、代次与轮询；照片、编辑与保存状态仍由页面拥有。
import { acceptsResult, projectBatch, projectSync } from "./task_panel.js";

export function createTaskController({ document: doc, invoke, status, fail }) {
  const panel = doc.getElementById("task-panel");
  const rowsEl = doc.getElementById("task-rows");
  const stopBtn = doc.getElementById("task-stop");
  const undoBtn = doc.getElementById("task-undo");
  const unfinishedEl = doc.getElementById("task-unfinished");
  const openBtn = doc.getElementById("task-open");
  const closeBtn = doc.getElementById("task-close");
  const names = new Map();
  let current = null;
  let generation = 0;
  let retryIntent = 0;
  let timer = null;

  const reportError = (error) => fail(error?.message || String(error));

  function rememberName(photoId, fileName) {
    if (fileName) names.set(photoId, fileName.replace(/\.[^.]+$/, ""));
  }

  /** UI03 D4：把一批权威回执投影到固定任务区；后台刷新不移动焦点。 */
  function show(spec) {
    const { kind, batch, generation: seen } = spec;
    const projected = kind === "sync"
      ? projectSync(batch, { nameOf: (id) => names.get(id), generation: seen })
      : projectBatch(batch, { kind, nameOf: (id) => names.get(id), generation: seen });
    current = {
      kind,
      batchId: projected.batchId ?? batch?.id ?? batch?.batchId,
      generation: seen,
      projected,
    };
    panel.hidden = false;
    rowsEl.replaceChildren();
    for (const row of projected.rows) {
      const line = doc.createElement("div");
      line.className = "task-row";
      const name = doc.createElement("span");
      name.className = "task-name";
      name.textContent = `${row.name}：${row.label}`;
      line.append(name);
      if (row.retryable) {
        const retry = doc.createElement("button");
        retry.textContent = "换目录重试";
        retry.addEventListener("click", () => retryRow(row).catch((e) => fail(e?.message || String(e))));
        line.append(retry);
      }
      rowsEl.append(line);
    }
    stopBtn.hidden = !projected.stoppable;
    // V3-10：同步批次完成后提供「撤销本批」；导出批次的续跑由「未完成队列」承载。
    undoBtn.hidden = !(kind === "sync" && batch?.done === true);
  }

  /** 单个失败行换目录重试：固定原批/原图/原失败尝试，只提交所选行。 */
  async function retryRow(row) {
    if (!current || row.kind !== "export") return;
    const intent = ++retryIntent;
    const chosen = await invoke("plugin:dialog|open", {
      options: { title: `为 ${row.name} 选择替代文件夹`, directory: true, multiple: false },
    });
    if (intent !== retryIntent || !chosen) return;
    // 复查该行仍有效后才派单。
    if (!current?.projected?.rows.some((r) => r.batchId === row.batchId
      && r.photoId === row.photoId && r.retryable)) return;
    const nextGeneration = ++generation;
    await invoke("prod_export_retry", {
      batchId: row.batchId,
      photoId: row.photoId,
      targetDir: chosen,
      expectedAttempt: row.attempt,
    });
    refreshAfterRetry(row.batchId, nextGeneration);
  }

  function refreshAfterRetry(batchId, seen) {
    clearTimeout(timer);
    const tick = async () => {
      const batch = await invoke("prod_export_status", { batchId });
      // 晚回包先看当前仍在办的是不是原批，再看世代与身份；换批后不能回填。
      if (current?.batchId !== batchId) return;
      if (!acceptsResult(batch, { batchId, generation: seen })) return;
      show({ kind: "export", batch, generation: seen });
      if (!batch.done) timer = setTimeout(tick, 300);
    };
    timer = setTimeout(tick, 200);
  }

  /** V3-10：重开后列出未完成导出队列，逐批显示可续跑状态（只读）。 */
  async function loadUnfinished() {
    if (!unfinishedEl) return;
    const result = await invoke("prod_export_unfinished");
    const queues = result?.queues ?? [];
    unfinishedEl.replaceChildren();
    unfinishedEl.hidden = queues.length === 0;
    for (const queue of queues) {
      const line = doc.createElement("div");
      line.className = "task-row";
      const name = doc.createElement("span");
      name.className = "task-name";
      const done = queue.items.filter((item) => item.state === "published").length;
      name.textContent = `${queue.batchId}：未完成 ${queue.items.length - done} 项`;
      line.append(name);
      const resume = doc.createElement("button");
      resume.textContent = "继续导出";
      resume.addEventListener("click", () => {
        invoke("prod_export_continue", { batchId: queue.batchId })
          .then((result) => {
            status(`已继续导出批次 #${result?.batchId ?? ""}`);
            return loadUnfinished();
          })
          .catch(reportError);
      });
      line.append(resume);
      unfinishedEl.append(line);
    }
  }

  undoBtn.addEventListener("click", () => {
    invoke("prod_sync_undo")
      .then((result) => status(`已撤销同步批次 ${result?.batchId ?? ""}（${result?.undone ?? 0} 项）`))
      .catch(reportError);
  });

  openBtn.addEventListener("click", () => {
    panel.hidden = false;
    openBtn.focus();
    void loadUnfinished().catch(reportError);
  });
  closeBtn.addEventListener("click", () => {
    panel.hidden = true;
    openBtn.focus();
  });
  stopBtn.addEventListener("click", () => {
    if (!current || current.kind === "sync") return;
    invoke("prod_export_stop", { batchId: current.batchId })
      .then(() => status(`已请求停止批次 #${current.batchId}`))
      .catch(reportError);
  });

  return {
    show,
    rememberName,
    generation: () => generation,
    current: () => current,
    loadUnfinished,
    reportError,
  };
}

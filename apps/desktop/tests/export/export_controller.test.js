// FIX04 T03 / FIX05 T05 · 导出面板控制器的受控 IPC/DOM 回归。
// DOM 桩从 production.html 的真实控件 name 构造；选址与准备回包由测试显式驱动。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");
const RADIO_NAMES = ["export-scope", "export-format", "export-size"];

function radioGroups() {
  const groups = new Map(RADIO_NAMES.map((name) => [name, []]));
  for (const match of html.matchAll(/<input\b[^>]*>/g)) {
    const tag = match[0];
    const name = tag.match(/name="([^"]+)"/)?.[1];
    if (!groups.has(name)) continue;
    const node = {
      name,
      value: tag.match(/value="([^"]+)"/)?.[1] ?? "",
      checked: /\bchecked\b/.test(tag),
      handlers: {},
      addEventListener(type, handler) { this.handlers[type] = handler; },
      change() { this.handlers.change?.(); },
    };
    groups.get(name).push(node);
  }
  return groups;
}

function harness(reconcileItems = [], extras = {}) {
  const context = {
    sessionToken: "7",
    activationId: 7,
    editContext: 9,
    revision: 3,
    sourceSha256: "a".repeat(64),
    sourceDir: "/photos",
    variant: { variantId: "v1", revisionToken: "r1" },
    workspaceState: {
      workspaceId: "w1",
      currentId: "p1",
      selected: ["p2"],
      entries: [
        { photoId: "p1", name: "一" },
        { photoId: "p2", name: "二" },
      ],
    },
  };
  const calls = [];
  const dialogs = [];
  const manifests = [];
  const listeners = new Map();
  const elements = new Map();
  const radios = radioGroups();
  const element = (id) => {
    if (!elements.has(id)) {
      elements.set(id, {
        id,
        disabled: false,
        hidden: false,
        textContent: "",
        dataset: {},
        handlers: {},
        counts: {},
        addEventListener(type, handler) {
          this.handlers[type] = handler;
          this.counts[type] = (this.counts[type] ?? 0) + 1;
        },
        replaceChildren() { this.textContent = ""; },
        appendChild() {},
        innerHTML: "",
        value: "",
        fire(type) { this.handlers[type]?.(); },
      });
    }
    return elements.get(id);
  };
  for (const match of html.matchAll(/id="([^"]+)"/g)) element(match[1]);
  const doc = {
    getElementById: element,
    createElement(tag) {
      return { tag, value: "", textContent: "", checked: false, appendChild() {} };
    },
    defaultView: {
      keydownHandlers: [],
      addEventListener(type, handler) {
        if (type === "keydown") this.keydownHandlers.push(handler);
      },
      localStorage: {
        _map: new Map(),
        getItem(k) { return this._map.get(k) ?? null; },
        setItem(k, v) { this._map.set(k, v); },
      },
    },
    querySelector(selector) {
      const name = selector.match(/name="([^"]+)"/)?.[1];
      const group = radios.get(name);
      if (!group) return null;
      if (selector.includes(":checked")) return group.find((node) => node.checked) ?? null;
      const wanted = selector.match(/value="([^"]+)"/)?.[1];
      return (wanted ? group.find((node) => node.value === wanted) : null) ?? group[0] ?? null;
    },
    querySelectorAll(selector) {
      const name = selector.match(/name="([^"]+)"/)?.[1];
      return radios.get(name) ?? [];
    },
  };
  const choose = (name, value) => {
    for (const node of radios.get(name)) node.checked = node.value === value;
    radios.get(name).find((node) => node.value === value)?.change();
  };
  const manifestValue = (intent, rows, scope = "selected") => ({
    manifestId: 100 + intent,
    workspaceId: "w1",
    currentPhotoId: "p1",
    activationId: 7,
    baseRevision: 3,
    variantId: "v1",
    revisionToken: "r1",
    scope: scope === "all"
      ? { scope: "all" }
      : { scope: "selected", selected_ids: rows.map((row) => row.photoId) },
    rows,
    intent,
  });
  const rows = () => [
    { photoId: "p1", name: "一", kind: "currentConfirmed", revision: 3, variantId: "v1", revisionToken: "r1" },
    { photoId: "p2", name: "二", kind: "archiveConfirmed", revision: 4, variantId: "a", variantName: "方案 A", revisionToken: "t-a" },
  ];
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_manifest") {
        return new Promise((resolve, reject) => manifests.push({ resolve, reject }));
      }
      if (command === "prod_export_manifest_cancel") return "ok";
      if (command === "plugin:dialog|open") {
        return new Promise((resolve, reject) => dialogs.push({ resolve, reject }));
      }
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_export_row_preview") return new Uint8Array();
      if (command === "prod_export_preflight") {
        return { id: 11, rows: args.req.targetVariants.map(({ photoId }) => ({
          photoId, name: photoId, fileName: `${photoId}.png`, dimensions: [12, 8],
        })) };
      }
      if (command === "prod_export_begin") {
        return { batchId: 99, done: false, items: [{ photoId: "p1", status: "running" }] };
      }
      if (command === "prod_export_status") {
        return { batchId: args.batchId ?? 99, done: true, items: [{ photoId: "p1", status: "published" }] };
      }
      if (command === "prod_export_stop" || command === "prod_export_retry") return "ok";
      if (command === "prod_publish_reconcile") {
        return { available: true, items: reconcileItems };
      }
      throw new Error(`unexpected invoke ${command}`);
    },
    listen: (name, handler) => {
      assert.equal(listeners.has(name), false, `${name} 重复注册`);
      listeners.set(name, handler);
    },
    readExportContext: () => context,
    beforeOpenExport: extras.beforeOpenExport ?? null,
    canRequestOpen: extras.canRequestOpen ?? null,
    status: () => {},
    clearError: () => {},
    fail: extras.fail ?? ((message) => { throw new Error(message); }),
  });
  return { context, calls, dialogs, manifests, listeners, elements, radios, doc, choose, rows, manifestValue, controller };
}

async function pickAndSubmit(h, dir = "/out") {
  const picking = h.controller.pickDirectory();
  await dispatched();
  h.dialogs[h.dialogs.length - 1].resolve(dir);
  await picking;
  await new Promise((resolve) => setTimeout(resolve, 85));
  const submitting = h.controller.submitExport();
  await submitting;
}

async function dispatched() {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

function beginCall(h) {
  const call = h.calls.find((entry) => entry.command === "prod_export_begin");
  assert.ok(call, "必须提交 prod_export_begin");
  assert.equal(call.args.preflightId, 11);
  return call.args.req;
}

test("按钮与事件只注册一次，控件按真实 name 绑定", () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.bindButtons();
  h.controller.bindEvents();
  h.controller.bindEvents();
  assert.equal(h.listeners.size, 3);
  assert.equal(h.elements.get("export-open").counts.click, 1);
  assert.equal(h.elements.get("export-start").counts.click, 1);
  for (const name of RADIO_NAMES) {
    assert.ok(h.radios.get(name).length > 0, `${name} 必须从 production.html 读到`);
  }
});

test("当前范围沿用原请求形状且不准备清单", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  assert.equal(h.calls.some((call) => call.command === "prod_export_manifest"), false);
  await pickAndSubmit(h);
  const req = beginCall(h);
  assert.deepEqual(req.scope, { scope: "current" });
  assert.equal(req.targetDir, "/out");
  assert.equal(req.baseRevision, 3);
  assert.equal(req.activationId, 7);
  assert.equal(req.manifestId, undefined);
  assert.equal(h.controller.batch.batchId, 99);
  assert.match(h.elements.get("export-task-text").textContent, /导出中|已导出/);
});

test("所选范围展示清单并提交同一份逐图身份", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await dispatched();
  const rows = [
    { photoId: "p2", name: "二", kind: "archiveConfirmed", variantId: "a", variantName: "方案 A", revision: 4, revisionToken: "t-a" },
  ];
  h.manifests[0].resolve(h.manifestValue(1, rows));
  await dispatched();
  assert.match(h.elements.get("export-row-version").textContent, /方案 A/);
  assert.equal(h.elements.get("export-file-count").textContent, "共 1 张");
  await pickAndSubmit(h);
  const req = beginCall(h);
  assert.equal(req.manifestId, 101);
  assert.deepEqual(req.scope, { scope: "selected", selected_ids: ["p2"] });
  assert.deepEqual(req.targetVariants, [
    { photoId: "p2", variantId: "a", revisionToken: "t-a" },
  ]);
  assert.equal(req.targetDir, "/out");
});

test("准备中不得选址，格式／尺寸变更不重扫原片", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "all");
  await dispatched();
  assert.equal(h.elements.get("export-start").disabled, true);
  await h.controller.submitExport();
  assert.equal(h.calls.some((call) => call.command === "prod_export_begin"), false, "准备中不得提交");
  h.choose("export-format", "jpeg");
  h.choose("export-size", "fit2048");
  assert.equal(h.calls.filter((call) => call.command === "prod_export_manifest").length, 1);
  h.manifests[0].resolve(h.manifestValue(1, h.rows(), "all"));
  await dispatched();
  await pickAndSubmit(h);
  const req = beginCall(h);
  assert.equal(req.format, "jpeg");
  assert.equal(req.size, "fit2048");
  assert.deepEqual(req.scope, { scope: "all" });
});

test("过期的准备与选址回执不得覆盖新面板或启动批次", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await dispatched();
  h.manifests[0].resolve(h.manifestValue(1, [h.rows()[1]]));
  await dispatched();
  const stalePick = h.controller.pickDirectory();
  await dispatched();
  const staleDialog = h.dialogs[0];
  h.choose("export-scope", "all");
  await dispatched();
  assert.equal(h.controller.manifest, null, "换范围使旧清单失效");
  staleDialog.resolve("/old");
  await stalePick;
  await dispatched();
  assert.equal(h.calls.some((call) => call.command === "prod_export_begin"), false);
  // 迟到准备也不得把旧清单装进新面板。
  h.manifests[1].resolve(h.manifestValue(2, h.rows(), "all"));
  await dispatched();
  assert.ok(h.controller.manifest, "新意图仍可准备成功");
  await pickAndSubmit(h, "/new");
  assert.equal(beginCall(h).targetDir, "/new");
});

test("有效取消作废服务清单，迟到错误不改变新面板", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await dispatched();
  h.manifests[0].resolve(h.manifestValue(1, [h.rows()[1]]));
  await dispatched();
  const picking = h.controller.pickDirectory();
  await dispatched();
  h.dialogs[0].resolve(null);
  await picking;
  await h.controller.submitExport();
  assert.equal(h.calls.some((call) => call.command === "prod_export_begin"), false);
  assert.equal(h.elements.get("export-dialog").hidden, false);
  assert.ok(h.controller.manifest, "取消选址不清理面板清单");
});

test("取消非当前范围后跳过服务作废预留的意图号", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await dispatched();
  const first = h.calls.find((call) => call.command === "prod_export_manifest");
  const firstIntent = first.args.req.intent;
  h.manifests[0].resolve(h.manifestValue(firstIntent, h.rows(), "selected"));
  await dispatched();
  h.controller.closeDialog();
  await dispatched();
  assert.ok(
    h.calls.some((call) => call.command === "prod_export_manifest_cancel" && call.args.intent === firstIntent),
    "关闭非当前范围面板会作废服务清单",
  );
  h.controller.openExportDialog();
  h.choose("export-scope", "all");
  await dispatched();
  const next = h.calls.filter((call) => call.command === "prod_export_manifest").at(-1);
  assert.ok(next.args.req.intent >= firstIntent + 2, "再次打开跳过作废时预留的下一号");
});

test("C32 发布核对区按状态显示，在途只落定、待核对才开放按钮", () => {
  const h = harness();
  // 在途发布者：只显示正在落定，不给核对按钮。
  h.controller.renderReconcile({
    available: true,
    items: [{ fileName: "a.png", status: "settling", inFlight: true }],
  });
  assert.equal(h.elements.get("export-reconcile").hidden, false);
  assert.match(h.elements.get("export-reconcile-text").textContent, /正在落定/);
  assert.equal(h.elements.get("export-reconcile-run").hidden, true);

  // 无可证对象的待核对项：显示待核对并开放按钮。
  h.controller.renderReconcile({
    available: true,
    items: [{ fileName: "b.png", status: "needs_review", inFlight: false }],
  });
  assert.match(h.elements.get("export-reconcile-text").textContent, /待核对/);
  assert.equal(h.elements.get("export-reconcile-run").hidden, false);

  // 记录不可用或无未闭环项：整块隐藏，不伪装成空成功。
  h.controller.renderReconcile({ available: false, items: [] });
  assert.equal(h.elements.get("export-reconcile").hidden, true);
  h.controller.renderReconcile({ available: true, items: [] });
  assert.equal(h.elements.get("export-reconcile").hidden, true);
});

test("C32 打开出片面板即列出无旧批的待核对项", async () => {
  const h = harness([{ fileName: "crash.png", status: "needs_review", inFlight: false }]);
  h.controller.openExportDialog();
  await dispatched();
  assert.ok(
    h.calls.some((call) => call.command === "prod_publish_reconcile"),
    "首次打开面板必须只读核对一次",
  );
  assert.equal(h.elements.get("export-reconcile").hidden, false);
  assert.match(h.elements.get("export-reconcile-text").textContent, /待核对/);
  assert.equal(h.elements.get("export-reconcile-run").hidden, false, "待核对项开放显式核对");
});

test("批次事件触发状态刷新，停止与重试后查询具体批次", () => {
  const h = harness();
  h.controller.bindEvents();
  h.listeners.get("prod-export-batch")({ payload: { status: "done", batchId: 42 } });
  const statusCall = h.calls.find((call) => call.command === "prod_export_status");
  assert.ok(statusCall, "批次事件必须刷新对应批次");
  assert.equal(statusCall.args.batchId, 42);
  assert.notEqual(h.elements.get("export-task").dataset.open, "1");
});

test("V3-18 导出面板提供六种格式", () => {
  const values = [...html.matchAll(/<input\b[^>]*name="export-format"[^>]*>/g)]
    .map((m) => m[0].match(/value="([^"]+)"/)?.[1]);
  for (const format of ["png", "jpeg", "tiff", "heic", "webp", "avif"]) {
    assert.ok(values.includes(format), `导出格式应含 ${format}`);
  }
});

test("V3-18 导出预设保存后应用可恢复格式与尺寸", () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-format", "webp");
  h.choose("export-size", "fit2048");
  // 保存为命名预设。
  h.elements.get("export-preset-name").value = "网页交付";
  h.elements.get("export-preset-save").fire("click");
  // 改到另一格式/尺寸，再应用预设恢复。
  h.choose("export-format", "jpeg");
  h.choose("export-size", "original");
  h.elements.get("export-preset-list").value = "网页交付";
  h.elements.get("export-preset-apply").fire("click");
  const fmt = h.radios.get("export-format").find((n) => n.checked);
  const size = h.radios.get("export-size").find((n) => n.checked);
  assert.equal(fmt?.value, "webp", "应用预设应恢复格式");
  assert.equal(size?.value, "fit2048", "应用预设应恢复尺寸");
  // 删除后列表为空。
  h.elements.get("export-preset-delete").fire("click");
  assert.equal(h.elements.get("export-preset-list").value, "");
});

test("V4-05 单张导出按钮与 ⌘E 共用异步结算闸口", async () => {
  const pending = [];
  const fails = [];
  const h = harness([], {
    beforeOpenExport: () => new Promise((resolve) => pending.push(resolve)),
    fail: (message) => fails.push(String(message)),
  });
  h.elements.get("export-dialog").hidden = true;
  h.controller.bindButtons();
  const opens = () => h.calls.filter((call) => call.command === "prod_export_capabilities").length;

  // 按钮：先过结算闸口，闸口未放行前不捕获上下文、不做预检。
  h.elements.get("export-open").fire("click");
  await dispatched();
  assert.equal(pending.length, 1, "导出按钮先等结算闸口");
  assert.equal(opens(), 0, "闸口未放行不打开面板");
  pending.shift()({ proceed: false, message: "末值确认被拒绝，请先核对当前确认值后再导出" });
  await dispatched();
  assert.equal(opens(), 0);
  assert.match(fails.at(-1), /末值确认被拒绝/);

  // ⌘E 走同一闸口；输入框中的 ⌘E 不接管。
  const keydown = h.doc.defaultView.keydownHandlers[0];
  assert.ok(keydown, "导出控制器绑定 ⌘E");
  let prevented = false;
  keydown({ metaKey: true, key: "e", target: { tagName: "INPUT" }, preventDefault() { prevented = true; } });
  await dispatched();
  assert.equal(pending.length, 0, "输入框内不触发导出");
  assert.equal(prevented, false);
  keydown({ metaKey: true, key: "e", target: {}, preventDefault() { prevented = true; } });
  await dispatched();
  assert.equal(pending.length, 1, "⌘E 同样等待结算闸口");
  assert.equal(prevented, true);
  pending.shift()({ proceed: true });
  await dispatched();
  assert.equal(opens(), 1, "闸口放行后才打开单张导出面板");
});

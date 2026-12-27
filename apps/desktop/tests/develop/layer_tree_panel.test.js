// V4-18/1 · 独立图层面板入口、常驻列表、所选对象条与命令错误显示回归。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createLayerTreePanel, insertionTargetFor, srgbHexToLinear } from "../../src/develop/layer_tree_panel.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");

function fakeDocument() {
  const elements = new Map();
  const create = (tag) => ({
    tagName: tag,
    className: "",
    dataset: {},
    children: [],
    attributes: {},
    listeners: {},
    textContent: "",
    value: "",
    checked: false,
    disabled: false,
    hidden: false,
    style: {},
    appendChild(child) { this.children.push(child); return child; },
    append(...items) { this.children.push(...items); },
    replaceChildren(...items) { this.children = [...items]; },
    setAttribute(name, value) { this.attributes[name] = value; },
    getAttribute(name) { return this.attributes[name] ?? null; },
    addEventListener(name, handler) { (this.listeners[name] ??= []).push(handler); },
    dispatchEvent(event) { for (const fn of this.listeners[event.type] ?? []) fn(event); },
  });
  for (const [tag, id] of html.matchAll(/<[a-z][^>]*\bid="([^"]+)"[^>]*>/g)) {
    elements.set(id, { ...create("div"), id, hidden: /\bhidden\b/.test(tag) });
  }
  return {
    createElement: create,
    getElementById: (id) => elements.get(id) ?? null,
    elements,
  };
}

function hostWith(doc, tree, overrides = {}) {
  const failures = [];
  const statuses = [];
  const calls = [];
  const host = {
    document: doc,
    invoke: async (cmd, args) => {
      if (cmd === "prod_layer_tree_set") {
        calls.push({ cmd, req: args.req });
        if (overrides.failWith) throw overrides.failWith;
        docState.doc = { ...docState.doc, layer_composition: args.req.tree };
        return { ok: true, document: { ...docState.doc }, revision: 1, renderGeneration: 2 };
      }
      if (cmd === "prod_layer_thumbnails") {
        if (overrides.thumbError) throw overrides.thumbError;
        return { ok: true, thumbs: args.req.nodes.map((n) => ({ id: n.id, contentPngBase64: "iVBORw0KGgo=", maskPngBase64: "iVBORw0KGgo=" })) };
      }
      if (cmd === "prod_layer_convert_legacy_stack") {
        calls.push({ cmd, req: args.req });
        if (overrides.convertError) throw overrides.convertError;
        docState.doc = { layer_composition: {
          version: 1, root: { id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal", children: [
            { id: 2, name: "旧栈主体", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } },
              visible: true, opacity: 100, blend: "Normal", children: [] },
          ] },
        } };
        return { ok: true, revision: 3, renderGeneration: 4, document: { ...docState.doc } };
      }
      if (cmd === "prod_layer_source_diagnostics") {
        return { ok: true, nodes: overrides.diagnostics ?? [] };
      }
      if (cmd === "prod_layer_tree_relink_source") {
        calls.push({ cmd, req: args.req });
        if (overrides.relinkError) throw overrides.relinkError;
        return { ok: true, revision: 5, renderGeneration: 6, document: { ...docState.doc } };
      }
      if (cmd === "prod_boot_hint") return {
        fix08Asset: overrides.pickedPath ?? null,
        fix08AssetIntent: overrides.pickedIntent ?? "layer-add-photo",
      };
      if (cmd === "prod_composition_import") {
        if (overrides.importError) throw overrides.importError;
        return { content_id: "content-x", width: 10, height: 10, interpretation: 1, operator_version: 1, byte_sha256: "sha", locator: "managed://x" };
      }
      if (cmd === "prod_layer_add_photo" || cmd === "prod_layer_add_content") {
        const req = args.req;
        calls.push({ cmd, req });
        if (cmd === "prod_layer_add_photo" && overrides.addPhotoError) throw overrides.addPhotoError;
        if (cmd === "prod_layer_add_content" && overrides.addContentError) throw overrides.addContentError;
        const tree = structuredClone(docState.doc.layer_composition);
        const kind = cmd === "prod_layer_add_photo"
          ? { Photo: { ManagedImage: { asset: req.source.Managed.asset } } }
          : (req.kind.Group ? "Group" : { Solid: { color: req.kind.Solid.color, interpretation: 1 } });
        const node = {
          id: 99, name: req.name, kind,
          visible: true, opacity: 100, blend: "Normal", children: [],
        };
        const find = (n, id) => n.id === id ? n : (n.children ?? []).map((c) => find(c, id)).find(Boolean);
        const findParent = (n, id) => {
          for (let i = 0; i < (n.children ?? []).length; i += 1) {
            if (n.children[i].id === id) return { parent: n, index: i };
            const hit = findParent(n.children[i], id);
            if (hit) return hit;
          }
          return null;
        };
        if (req.insert === "RootTop") tree.root.children.push(node);
        else if (req.insert.InsideGroup) find(tree.root, req.insert.InsideGroup.group_id).children.push(node);
        else if (req.insert.Above) {
          const at = findParent(tree.root, req.insert.Above.node_id);
          at.parent.children.splice(at.index + 1, 0, node);
        }
        docState.doc = { ...docState.doc, layer_composition: tree };
        return { ok: true, nodeId: 99, revision: 2, renderGeneration: 3, document: { ...docState.doc } };
      }
      return {};
    },
    readContext: () => ({ activationId: 7, revision: 1 }),
    getDocument: () => docState.doc,
    setDocument: (d) => { docState.doc = d; },
    getActivationId: () => 7,
    setRevision: () => {},
    setEditGeneration: () => {},
    refreshVariantIdentity: () => {},
    requestPreview: async () => {},
    status: (t) => statuses.push(t),
    fail: (t) => failures.push(t),
  };
  const docState = { doc: { layer_composition: tree } };
  return { host, docState, failures, statuses, calls };
}

test("图层入口唯一：移除并列启用控件，旧合成栈在同一面板的兼容入口", () => {
  assert.ok(html.includes('id="tool-layers"'));
  assert.ok(!html.includes('id="layers-enabled"'), "不再有并列的「启用合成栈」开关");
  assert.ok(!html.includes('id="layer-tree-enter"'), "不再有并列的「开始图层合成」按钮");
  assert.ok(html.includes('id="layers-legacy-box"'), "旧合成操作位于同一面板兼容入口");
  for (const id of ["layer-tree-add-photo", "layer-tree-add-solid", "layer-tree-add-group", "layer-tree-summary-blend"]) {
    assert.ok(html.includes(`id="${id}"`), `缺少 ${id}`);
  }
});

test("无图层树时显示主图行提示与旧栈兼容入口，不预写图层树", () => {
  const doc = fakeDocument();
  const { host } = hostWith(doc, null);
  const panel = createLayerTreePanel(host);
  assert.equal(doc.elements.get("layer-tree-empty").hidden, false);
  assert.equal(doc.elements.get("layer-tree-summary").hidden, true);
  assert.equal(doc.elements.get("layer-tree-details").hidden, true);
  assert.equal(doc.elements.get("layers-legacy-box").hidden, false);
  assert.equal(panel.controller.tree(), null);
});

test("列表按实际叠放倒序且所选对象条回显，选中下层不写历史", () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "背景", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
        { id: 3, name: "人物", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 60, blend: "Multiply", children: [] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  const list = doc.elements.get("layer-tree-list");
  assert.deepEqual(list.children.map((r) => r.dataset.nodeId), ["3", "2"], "最上方对应最前方");
  assert.equal(doc.elements.get("layer-tree-empty").hidden, true);
  assert.equal(doc.elements.get("layers-legacy-box").hidden, true);
  assert.equal(doc.elements.get("layer-tree-summary-name").textContent, "人物");
  assert.equal(doc.elements.get("layer-tree-summary-opacity").value, "60");
  assert.equal(doc.elements.get("layer-tree-summary-blend").value, "Multiply");
  list.children[1].children.find((c) => c.className === "layer-name").dispatchEvent({ type: "click" });
  assert.equal(panel.controller.state.selected, 2, "可选中被完全遮挡的下层");
  assert.equal(doc.elements.get("layer-tree-summary-name").textContent, "背景");
  assert.equal(doc.elements.get("layer-tree-summary-opacity").value, "100");
  assert.equal(doc.elements.get("layer-tree-summary-blend").value, "Normal");
});

const flush = () => new Promise(setImmediate);

test("行内显隐、锁定、组折叠和内容/蒙版焦点各自处理，不误选并启动变换", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
        { id: 5, name: "组", kind: "Group", visible: true, opacity: 100, blend: "Normal", children: [
          { id: 6, name: "子层", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
        ] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  const list = doc.elements.get("layer-tree-list");
  assert.deepEqual(list.children.map((r) => r.dataset.nodeId), ["5", "6", "2"]);
  const groupRow = list.children[0];
  const fold = groupRow.children.find((c) => c.className === "layer-fold");
  fold.dispatchEvent({ type: "click" });
  assert.deepEqual(doc.elements.get("layer-tree-list").children.map((r) => r.dataset.nodeId), ["5", "2"], "折叠组隐藏子层");
  assert.equal(panel.controller.state.selected, 5, "折叠组不改变当前选择");

  const vis = doc.elements.get("layer-tree-list").children[1].children.find((c) => c.className === "layer-visible");
  vis.checked = false;
  vis.dispatchEvent({ type: "change" });
  await flush();
  assert.equal(panel.controller.tree().root.children[0].visible, false, "显隐各自处理");
  assert.equal(panel.controller.state.selected, 5, "点显隐不误选下层");

  const lock = doc.elements.get("layer-tree-list").children[1].children.find((c) => c.className === "layer-lock");
  lock.dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.tree().root.children[0].locked, true);

  const mask = doc.elements.get("layer-tree-list").children[1].children.find((c) => c.dataset.focus === "mask");
  mask.dispatchEvent({ type: "click" });
  assert.equal(panel.controller.state.target, "mask", "内容/蒙版焦点切换");
  assert.equal(doc.elements.get("layer-tree-summary-focus-mask").getAttribute("aria-pressed"), "true");
});

test("不透明度与混合模式随选择回显并在详情属性同步", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "底", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
        { id: 3, name: "顶", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 50, blend: "Screen", children: [] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  assert.equal(doc.elements.get("layer-tree-opacity").value, "50");
  assert.equal(doc.elements.get("layer-tree-blend").value, "Screen");
  const summaryBlend = doc.elements.get("layer-tree-summary-blend");
  summaryBlend.value = "Multiply";
  summaryBlend.dispatchEvent({ type: "change" });
  await flush();
  assert.equal(panel.controller.selectedNode().blend, "Multiply");
  assert.equal(doc.elements.get("layer-tree-blend").value, "Multiply", "详情属性同步回显");
  const list = doc.elements.get("layer-tree-list");
  list.dispatchEvent({ type: "keydown", key: "ArrowDown", preventDefault() {} });
  assert.equal(panel.controller.state.selected, 2, "窄窗键盘可达选择");
  assert.equal(doc.elements.get("layer-tree-summary-blend").value, "Normal");
});

test("可见行回填内容小图与蒙版覆盖小图，失败时显示占位", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "人物", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          mask: { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 }, children: [] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  createLayerTreePanel(host);
  await flush();
  const row = doc.elements.get("layer-tree-list").children[0];
  const content = row.children.find((c) => c.dataset.focus === "content");
  const mask = row.children.find((c) => c.dataset.focus === "mask");
  assert.equal(content.dataset.thumbState, "ready");
  assert.equal(content.children[0].tagName, "img");
  assert.ok(content.children[0].src.startsWith("data:image/png;base64,"));
  assert.equal(mask.dataset.hasMask, "1");
  assert.equal(mask.dataset.thumbState, "ready");

  const failed = fakeDocument();
  const { host: failHost } = hostWith(failed, tree, { thumbError: "layer_thumb.asset_missing" });
  createLayerTreePanel(failHost);
  await flush();
  const failRow = failed.elements.get("layer-tree-list").children[0];
  const failContent = failRow.children.find((c) => c.dataset.focus === "content");
  assert.equal(failContent.dataset.thumbState, "error");
  assert.equal(failContent.children[0].textContent, "!");
});

test("插入目标按当前选择固定：组、内容、效果行与无选中", () => {
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [
          { id: 4, name: "调整", kind: { Adjustment: {} }, visible: true, opacity: 100, blend: "Normal", children: [] },
        ] },
        { id: 5, name: "组", kind: "Group", visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  assert.equal(insertionTargetFor(tree, null), "RootTop");
  assert.deepEqual(insertionTargetFor(tree, 5), { InsideGroup: { group_id: 5 } });
  assert.deepEqual(insertionTargetFor(tree, 2), { Above: { node_id: 2 } });
  assert.deepEqual(insertionTargetFor(tree, 4), { Above: { node_id: 2 } }, "效果行取所属内容层定位");
});

test("添加照片：来源菜单、本机文件一次添层与取消/失败隔离", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "当前照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, calls } = hostWith(doc, tree, { pickedPath: "/tmp/second.png" });
  const panel = createLayerTreePanel(host);
  const sources = doc.elements.get("layer-add-photo-sources");
  doc.elements.get("layer-tree-add-photo").dispatchEvent({ type: "click" });
  assert.equal(sources.hidden, false);
  assert.equal(doc.elements.get("layer-add-photo-file").hidden, false);
  assert.equal(doc.elements.get("layer-add-photo-version").hidden, false);
  doc.elements.get("layer-add-photo-cancel").dispatchEvent({ type: "click" });
  assert.equal(sources.hidden, true);
  assert.equal(calls.length, 0, "取消不增层");

  doc.elements.get("layer-tree-add-photo").dispatchEvent({ type: "click" });
  doc.elements.get("layer-add-photo-file").dispatchEvent({ type: "click" });
  await flush();
  const addCall = calls.find((c) => c.cmd === "prod_layer_add_photo");
  assert.ok(addCall, "本机文件走一次添层命令");
  assert.deepEqual(addCall.req.insert, { Above: { node_id: 2 } });
  assert.equal(addCall.req.source.Managed.asset.content_id, "content-x");
  assert.equal(panel.controller.state.selected, 99, "确认后选中新增项");

  const failed = fakeDocument();
  const { host: failHost, calls: failCalls, failures } = hostWith(failed, tree, {
    pickedPath: "/tmp/broken.png",
    addPhotoError: "layer_add.tree_invalid",
  });
  createLayerTreePanel(failHost);
  failed.elements.get("layer-tree-add-photo").dispatchEvent({ type: "click" });
  failed.elements.get("layer-add-photo-file").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(failCalls.length, 1);
  assert.ok(failures.some((m) => m.includes("图层")), "添层失败显示可读原因");
});

test("添加纯色与新建组：确认后选中新增项，取消与重复回执不增层", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "当前照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, calls } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  assert.ok(Math.abs(srgbHexToLinear("#808080")[0] - 0.2159) < 0.001);
  doc.elements.get("layer-tree-add-solid").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layer-add-solid-row").hidden, false);
  doc.elements.get("layer-add-solid-cancel").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layer-add-solid-row").hidden, true);
  assert.equal(calls.length, 0, "取消颜色面板不增层");

  doc.elements.get("layer-tree-add-solid").dispatchEvent({ type: "click" });
  doc.elements.get("layer-add-solid-color").value = "#808080";
  doc.elements.get("layer-add-solid-apply").dispatchEvent({ type: "click" });
  await flush();
  const solidCall = calls.find((c) => c.cmd === "prod_layer_add_content");
  assert.ok(solidCall);
  assert.deepEqual(solidCall.req.insert, { Above: { node_id: 2 } });
  assert.ok(Math.abs(solidCall.req.kind.Solid.color[0] - 0.2159) < 0.001);
  assert.equal(panel.controller.state.selected, 99, "确认后选中纯色");

  calls.length = 0;
  doc.elements.get("layer-tree-add-group").dispatchEvent({ type: "click" });
  doc.elements.get("layer-tree-add-group").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(calls.length, 1, "在途重复回执不增层");
  assert.deepEqual(calls[0].req.kind, { Group: {} });
  assert.equal(panel.controller.state.selected, 99, "确认后选中新组");
});

test("命令失败显示可读中文原因，不冒充成功", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "人物", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, failures } = hostWith(doc, tree, { failWith: "layer_composition.clip_target" });
  const panel = createLayerTreePanel(host);
  await panel.controller.setOpacity(2, 40);
  assert.ok(failures.some((m) => m.includes("剪贴层")), `错误提示可读：${failures.join(" | ")}`);
  assert.equal(doc.elements.get("layer-tree-status").textContent.includes("剪贴层"), true);
});

test("V4-18/6 拖动落点提示、键盘上移下移与移入移出组", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "底", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
        { id: 3, name: "顶", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
        { id: 10, name: "组", kind: "Group", visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  const list = doc.elements.get("layer-tree-list");
  assert.deepEqual(list.children.map((r) => r.dataset.nodeId), ["10", "3", "2"]);

  // 拖动落点提示：把 2 拖到 3 上方
  list.children[2].dispatchEvent({ type: "dragstart", dataTransfer: { setData() {} } });
  list.children[1].dispatchEvent({ type: "dragover", clientY: 0, currentTarget: { getBoundingClientRect: () => ({ top: 0, height: 20 }) }, preventDefault() {} });
  assert.equal(list.children[1].dataset.drop, "above");
  list.children[1].dispatchEvent({ type: "drop", dataTransfer: { getData: () => "2" }, preventDefault() {} });
  await flush();
  assert.deepEqual(doc.elements.get("layer-tree-list").children.map((r) => r.dataset.nodeId), ["10", "2", "3"]);

  // 键盘可达单步上移
  doc.elements.get("layer-tree-list").children[1].children.find((c) => c.className === "layer-step" && c.textContent === "↑")
    .dispatchEvent({ type: "click" });
  await flush();
  assert.deepEqual(doc.elements.get("layer-tree-list").children.map((r) => r.dataset.nodeId), ["2", "10", "3"], "一次上移只记一步");
  assert.equal(panel.controller.state.selected, 2);

  // 移入组 / 移出组
  doc.elements.get("layer-tree-move-into").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.tree().root.children.find((n) => n.id === 10).children[0].id, 2);
  doc.elements.get("layer-tree-move-out").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.tree().root.children.some((n) => n.id === 2), true);
});

test("V4-18/6 无效背景关联就近提示并可解除", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "背景", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", background_for: 999, children: [] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  const row = doc.elements.get("layer-tree-list").children[0];
  assert.equal(row.dataset.invalidLink, "1");
  doc.elements.get("layer-tree-clear-link").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.tree().root.children[0].background_for, undefined);
  assert.equal(doc.elements.get("layer-tree-list").children[0].dataset.invalidLink, undefined);
});

test("V4-18/7 内容手柄手势一次确认、数值零值保留与取消", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false }, children: [] },
      ],
    },
  };
  const { host, calls } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  const box = { x: 100, y: 50, width: 200, height: 100 };
  assert.equal(panel.beginContentGesture({ x: 200, y: 100 }, box, "move"), true);
  panel.contentGesture().move({ x: 220, y: 100 });
  assert.equal(doc.elements.get("layer-tree-cx").value, "600", "手势预览回显但尚未写历史");
  await panel.contentGesture().finish(panel.contentGestureIdentity());
  assert.equal(calls.filter((c) => c.cmd === "prod_layer_tree_set").length, 1, "一次手势一步确认");
  assert.equal(panel.controller.tree().root.children[0].transform.center_x_permille, 600);

  doc.elements.get("layer-tree-cx").value = "0";
  doc.elements.get("layer-tree-cx").dispatchEvent({ type: "change" });
  await flush();
  assert.equal(panel.controller.tree().root.children[0].transform.center_x_permille, 0, "位置零值合法保留");

  panel.beginContentGesture({ x: 200, y: 100 }, box, "scale");
  assert.ok(panel.contentGesture().snapshot());
  panel.cancelContentGesture();
  assert.equal(panel.contentGesture().snapshot(), null);
});

test("V4-18/8 蒙版模式独立移动、复制范围、补擦入口与链接切换", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "人物", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
          mask: { object_id: "o1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0, defringe: false, detached_transform: null },
          children: [] },
      ],
    },
  };
  const painted = [];
  const { host, docState } = hostWith(doc, tree);
  host.getDocument = () => ({ ...docState.doc, manual_masks: [
    { enabled: true, object_id: "range-1", content_id: "range-c1", inset: 32, smooth: 4, feather: 6, defringe: true },
  ] });
  host.onMaskPaint = (id) => painted.push(id);
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "mask");
  assert.equal(panel.canvasMode(), "mask");

  const box = { x: 100, y: 50, width: 200, height: 100 };
  assert.equal(panel.beginContentGesture({ x: 200, y: 100 }, box, "move"), true);
  panel.contentGesture().move({ x: 220, y: 100 });
  await panel.contentGesture().finish(panel.contentGestureIdentity());
  const after = panel.controller.tree().root.children[0];
  assert.equal(after.transform.center_x_permille, 500, "内容位置不动");
  assert.equal(after.mask.detached_transform.center_x_permille, 600, "只移动蒙版");

  doc.elements.get("layer-tree-mask-copy-range").dispatchEvent({ type: "click" });
  await flush();
  const copied = panel.controller.tree().root.children[0].mask;
  assert.equal(copied.object_id, "range-1");
  assert.equal(copied.content_id, "range-c1");
  assert.equal(copied.inset, 32);
  assert.equal(copied.feather, 6);
  assert.equal(copied.defringe, true);

  doc.elements.get("layer-tree-mask-paint").dispatchEvent({ type: "click" });
  assert.deepEqual(painted, [2]);

  doc.elements.get("layer-tree-mask-link").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.state.target, "mask");
  assert.equal(panel.canvasMode(), "mask");
});

test("V4-18/9 调整层显示作用对象与参数，切换整幅合成一次确认", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          children: [
            { id: 8, name: "调整", kind: { Adjustment: { exposure_ev: 0.3, highlights: 0, shadows: 0, temperature: 0, tint: 0, saturation: 0, soften_permille: 0 } }, visible: true, opacity: 100, blend: "Normal", children: [] },
          ] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  panel.controller.select(8, "content");
  panel.render();
  assert.equal(doc.elements.get("layer-tree-adjustment").hidden, false);
  assert.equal(doc.elements.get("layer-tree-adjust-target").value, "2");
  assert.equal(doc.elements.get("layer-tree-adjust-exposure").value, "0.3");
  assert.equal(doc.elements.get("layer-tree-adjust-target").children.length, 2, "整幅合成 + 照片");

  doc.elements.get("layer-tree-adjust-target").value = "1";
  doc.elements.get("layer-tree-adjust-target").dispatchEvent({ type: "change" });
  await flush();
  assert.equal(panel.controller.tree().root.children.some((n) => n.id === 8), true, "已改到整幅合成");
  doc.elements.get("layer-tree-adjust-saturation").value = "-0.4";
  doc.elements.get("layer-tree-adjust-saturation").dispatchEvent({ type: "change" });
  await flush();
  assert.equal(panel.controller.tree().root.children.find((n) => n.id === 8).content.params.saturation, -0.4);
});

test("V4-18/10 描边与阴影独立启停、参数回显与一次确认", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "人物", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();

  doc.elements.get("layer-tree-stroke").checked = true;
  doc.elements.get("layer-tree-stroke-color").value = "#ff0000";
  doc.elements.get("layer-tree-stroke-width").value = "24";
  doc.elements.get("layer-tree-stroke-opacity").value = "75";
  doc.elements.get("layer-tree-stroke-opacity").dispatchEvent({ type: "change" });
  await flush();
  const stroked = panel.controller.tree().root.children[0].stroke;
  assert.equal(stroked.enabled, true);
  assert.equal(stroked.width_permille, 24);
  assert.equal(stroked.opacity_percent, 75);
  assert.ok(stroked.color[0] > 0.99 && stroked.color[1] < 0.01, "描边颜色线性红");

  doc.elements.get("layer-tree-stroke").checked = false;
  doc.elements.get("layer-tree-stroke").dispatchEvent({ type: "change" });
  await flush();
  assert.equal(panel.controller.tree().root.children[0].stroke.enabled, false);
  assert.equal(panel.controller.tree().root.children[0].stroke.width_permille, 24, "关闭描边保留参数");

  doc.elements.get("layer-tree-shadow").checked = true;
  doc.elements.get("layer-tree-shadow-density").value = "60";
  doc.elements.get("layer-tree-shadow-x").value = "50";
  doc.elements.get("layer-tree-shadow-blur").value = "20";
  doc.elements.get("layer-tree-shadow-blur").dispatchEvent({ type: "change" });
  await flush();
  const sh = panel.controller.tree().root.children[0].shadow;
  assert.equal(sh.enabled, true);
  assert.equal(sh.density_percent, 60);
  assert.equal(sh.offset_x_permille, 50);
  assert.equal(sh.blur_permille, 20);
  assert.equal(doc.elements.get("layer-tree-stroke").checked, false, "投影独立启停不影响描边");
});

test("V4-18/11 换底来源选择、检查底与正常候选帧门禁", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "主体", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          mask: { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 }, children: [] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  let frameNormal = false;
  host.candidateFrameInfo = () => ({ gen: 1, normalMode: frameNormal });
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();

  doc.elements.get("layer-tree-bg-try").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layer-tree-bg-sources").hidden, false);
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layer-tree-bg-sources").hidden, true);
  assert.ok(panel.controller.state.draft, "纯色候选建立草稿");
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, true, "未确认正常帧不能采用");

  doc.elements.get("layer-tree-bg-check-dark").dispatchEvent({ type: "click" });
  assert.equal(panel.controller.state.draft.checkBase, "dark");
  frameNormal = true;
  panel.render();
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, true, "检查底不解锁采用");

  doc.elements.get("layer-tree-bg-check-normal").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, false, "正常候选帧解锁采用");
  doc.elements.get("layer-tree-bg-commit").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.state.draft, null);
  assert.equal(panel.controller.tree().root.children.some((n) => n.background_for === 2), true);

  doc.elements.get("layer-tree-bg-try").dispatchEvent({ type: "click" });
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  doc.elements.get("layer-tree-bg-cancel").dispatchEvent({ type: "click" });
  assert.equal(panel.controller.state.draft, null, "取消恢复原底");
});

test("V4-18/12 旧栈显式转换：试用取消保留旧栈，确认一次互斥切换，失败可读", async () => {
  const doc = fakeDocument();
  const { host, calls, docState } = hostWith(doc, null, { convertError: "legacy_convert.cover_missing" });
  docState.doc = { composition: { enabled: true, layers: [{ id: 1, visible: true, opacity: 100 }] } };
  const panel = createLayerTreePanel(host);
  assert.equal(doc.elements.get("layers-legacy-box").hidden, false);
  doc.elements.get("layers-convert-try").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layers-convert-apply").disabled, false);
  assert.ok(doc.elements.get("layers-convert-hint").textContent.includes("互斥切换"));
  doc.elements.get("layers-convert-cancel").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layers-convert-apply").disabled, true);
  assert.equal(calls.length, 0, "取消不转换");

  doc.elements.get("layers-convert-try").dispatchEvent({ type: "click" });
  doc.elements.get("layers-convert-apply").dispatchEvent({ type: "click" });
  await flush();
  assert.ok(doc.elements.get("layer-tree-status").textContent.includes("覆盖"), "失败给出可读原因");
  assert.equal(docState.doc.composition.enabled, true, "失败保留旧栈");

  const ok = fakeDocument();
  const { host: okHost, calls: okCalls } = hostWith(ok, null);
  createLayerTreePanel(okHost);
  ok.elements.get("layers-convert-try").dispatchEvent({ type: "click" });
  ok.elements.get("layers-convert-apply").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(okCalls.length, 1);
  assert.equal(okCalls[0].cmd, "prod_layer_convert_legacy_stack");
  assert.equal(ok.elements.get("layers-legacy-box").hidden, true, "确认后互斥显示图层树");
  assert.equal(ok.elements.get("layer-tree-list").children[0].children.find((c) => c.className === "layer-name").textContent, "旧栈主体");
});

test("V4-18/13 图层级来源诊断、同身份重连与显式替换", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "街景", kind: { Photo: { ManagedImage: { asset: { content_id: "old" } } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, calls } = hostWith(doc, tree, {
    pickedPath: "/tmp/relocated.png",
    pickedIntent: "layer-relink",
    diagnostics: [{ nodeId: 2, name: "街景", status: "missing", reason: "composition.asset_missing", nextStep: "重新定位同名素材，或显式替换该层内容。" }],
  });
  const panel = createLayerTreePanel(host);
  await flush();
  const row = doc.elements.get("layer-tree-list").children[0];
  assert.equal(row.dataset.sourceError, "missing");
  assert.equal(doc.elements.get("layer-tree-diagnostic").hidden, false);
  assert.ok(doc.elements.get("layer-tree-diagnostic-text").textContent.includes("重新定位"));

  doc.elements.get("layer-tree-relink-source").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(calls[0].cmd, "prod_layer_tree_relink_source");
  assert.equal(calls[0].req.allowReplace, false);
  assert.equal(calls[0].req.nodeId, 2);

  doc.elements.get("layer-tree-replace-source").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(calls[1].req.allowReplace, true);
});

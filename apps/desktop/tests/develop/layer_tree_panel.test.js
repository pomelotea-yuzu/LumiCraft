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
  let backgroundGeneration = 0;
  let lastBackground = null;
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
          ? (req.source.Snapshot
            ? { Photo: { VersionSnapshot: { snapshot: req.source.Snapshot.snapshot } } }
            : { Photo: { ManagedImage: { asset: req.source.Managed.asset } } })
          : (req.kind === "Group" ? "Group" : { Solid: { color: req.kind.Solid.color, interpretation: 1 } });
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
      if (cmd === "prod_variant_list") {
        calls.push({ cmd });
        if (overrides.variantListError) throw overrides.variantListError;
        return {
          ok: true,
          variants: overrides.variants ?? [
            { variantId: "v1", name: "暖调", revision: 2, revisionToken: "tok-v1", current: true },
            { variantId: "v0", name: "原版", revision: 1, revisionToken: "tok-v0", current: false },
          ],
          current: null,
          activationId: 7,
          revision: 1,
        };
      }
      if (cmd === "prod_layer_render_version_snapshot") {
        calls.push({ cmd, req: structuredClone(args.req) });
        if (overrides.renderSnapshotError) throw overrides.renderSnapshotError;
        return {
          ok: true,
          snapshot: overrides.snapshot ?? {
            object_id: "snap-o", content_id: "snap-c", revision: 2, width: 16, height: 12,
            source: { photo_id: "p1", version_id: "v1", revision_token: "tok-v1" },
          },
        };
      }
      if (cmd === "prod_layer_project_adjustment_mask") {
        calls.push({ cmd, req: structuredClone(args.req) });
        if (overrides.projectError) throw overrides.projectError;
        return { ok: true, objectId: "proj-o", contentId: "proj-c" };
      }
      if (cmd === "prod_layer_copy_manual_mask") {
        calls.push({ cmd, req: structuredClone(args.req) });
        if (overrides.copyMaskError) throw overrides.copyMaskError;
        return { ok: true, objectId: "copied-o", contentId: "copied-c" };
      }
      if (cmd === "prod_layer_background_candidate_update") {
        calls.push({ cmd, req: structuredClone(args.req) });
        if (overrides.candidateError) {
          throw typeof overrides.candidateError === "function"
            ? overrides.candidateError(args.req) : overrides.candidateError;
        }
        backgroundGeneration += 1;
        lastBackground = structuredClone(args.req.background);
        return {
          ok: true,
          generation: backgroundGeneration,
          subjectNodeId: args.req.subjectNodeId,
          backgroundNodeId: 3,
          maskContentId: "c1",
          matchApplied: Boolean(args.req.matchPatch),
          checkBase: args.req.checkBase,
          revision: args.req.revision,
          revisionToken: "",
          variantId: "",
        };
      }
      if (cmd === "prod_layer_background_candidate_cancel") {
        calls.push({ cmd });
        return true;
      }
      if (cmd === "prod_layer_background_commit") {
        calls.push({ cmd, req: structuredClone(args.req) });
        if (overrides.commitError) {
          throw typeof overrides.commitError === "function"
            ? overrides.commitError(args.req) : overrides.commitError;
        }
        const tree = structuredClone(docState.doc.layer_composition);
        const subjectId = Number(args.req.subjectNodeId);
        const findParent = (n, id) => {
          for (let i = 0; i < (n.children ?? []).length; i += 1) {
            if (n.children[i].id === id) return { parent: n, index: i };
            const hit = findParent(n.children[i], id);
            if (hit) return hit;
          }
          return null;
        };
        const maxId = (n) => (n.children ?? []).reduce((m, c) => Math.max(m, maxId(c)), n.id ?? 0);
        const at = findParent(tree.root, subjectId);
        if (at) {
          const bg = structuredClone(lastBackground ?? {
            name: "背景",
            kind: { Solid: { color: [0.5, 0.5, 0.5], interpretation: 1 } },
            visible: true,
            locked: false,
            opacity: 100,
            blend: "Normal",
            transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
            children: [],
          });
          bg.id = maxId(tree.root) + 1;
          bg.background_for = subjectId;
          at.parent.children.splice(at.index, 0, bg);
        }
        docState.doc = { ...docState.doc, layer_composition: tree };
        return {
          ok: true,
          revision: Number(args.req.revision || 1) + 1,
          renderGeneration: 5,
          document: structuredClone(docState.doc),
        };
      }
      if (cmd === "prod_layer_background_match_estimate") {
        calls.push({ cmd, req: structuredClone(args.req) });
        if (overrides.matchError) {
          throw typeof overrides.matchError === "function"
            ? overrides.matchError(args.req) : overrides.matchError;
        }
        return overrides.matchEstimate ?? {
          ok: true, exposureEv: 0.7, temperature: 0.2, tint: 0.05,
          reliable: true, reason: "", exposureAvailable: true, colorAvailable: true,
        };
      }
      if (cmd === "prod_auto_detect") {
        calls.push({ cmd, req: structuredClone(args.req) });
        if (overrides.autoDetectError) throw overrides.autoDetectError;
        if (overrides.autoDetect) return await overrides.autoDetect(args.req);
        return { kind: "subject", reason: "", candidates: [{ candidate_id: "subject-1" }] };
      }
      if (cmd === "prod_auto_range_confirm") {
        calls.push({ cmd, req: structuredClone(args) });
        if (overrides.autoRangeError) throw overrides.autoRangeError;
        if (overrides.autoRange) return await overrides.autoRange(args);
        return { object_id: "auto-subject", develop_prefix: "", content_id: "auto-content" };
      }
      if (cmd === "prod_auto_cancel") {
        calls.push({ cmd });
        return true;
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
  assert.equal(calls[0].req.kind, "Group");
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
  const { host, docState, calls } = hostWith(doc, tree);
  host.getDocument = () => ({ ...docState.doc, manual_masks: {
    version: 1,
    masks: [{ id: 5, name: "主体", enabled: true, components: [{ id: 1, enabled: true, geometry: { kind: "linear" } }] }],
  } });
  host.selectedManualMaskId = () => 5;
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
  assert.equal(copied.object_id, "copied-o");
  assert.equal(copied.content_id, "copied-c");
  assert.equal(copied.inset, 0);
  assert.equal(copied.feather, 0);
  assert.equal(copied.detached_transform.center_x_permille, 500, "投影范围在新目标网格独立绑定");
  const copyCall = calls.find((c) => c.cmd === "prod_layer_copy_manual_mask");
  assert.equal(copyCall.req.nodeId, 2);
  assert.equal(copyCall.req.manualMaskId, 5);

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
  const previews = [];
  host.setCandidatePreview = (draft) => previews.push(draft ? { generation: draft.serviceGeneration, checkBase: draft.checkBase } : null);
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();

  doc.elements.get("layer-tree-bg-try").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layer-tree-bg-sources").hidden, false);
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  assert.equal(doc.elements.get("layer-tree-bg-sources").hidden, true);
  assert.ok(panel.controller.state.draft, "纯色候选建立草稿");
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, true, "未确认正常帧不能采用");
  await flush();
  const draft = panel.controller.state.draft;
  assert.ok(draft.serviceGeneration > 0, "服务候选已就绪");
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: draft.serviceGeneration,
    activation: 7, revision: 1, planId: "p1", seq: 1, normalMode: false,
  }), false, "非正常合成帧不能解锁");
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: draft.serviceGeneration,
    activation: 7, revision: 1, planId: "p1", seq: 1, normalMode: true,
  }), true);
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, false, "正常候选帧解锁采用");

  doc.elements.get("layer-tree-bg-check-dark").dispatchEvent({ type: "click" });
  await flush();
  const dark = panel.controller.state.draft;
  assert.equal(dark.checkBase, "dark");
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, true, "检查底不解锁采用");
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: dark.serviceGeneration,
    activation: 7, revision: 1, planId: "p2", seq: 2, normalMode: true,
  }), false, "检查底候选帧也不能解锁");

  doc.elements.get("layer-tree-bg-check-normal").dispatchEvent({ type: "click" });
  await flush();
  const normal = panel.controller.state.draft;
  assert.equal(normal.checkBase, "none");
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, true, "切回正常需要新的候选帧");
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: normal.serviceGeneration,
    activation: 7, revision: 1, planId: "p3", seq: 3, normalMode: true,
  }), true);
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, false);
  doc.elements.get("layer-tree-bg-commit").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.state.draft, null);
  assert.equal(panel.controller.tree().root.children.some((n) => n.background_for === 2), true);

  doc.elements.get("layer-tree-bg-try").dispatchEvent({ type: "click" });
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  await flush();
  doc.elements.get("layer-tree-bg-cancel").dispatchEvent({ type: "click" });
  assert.equal(panel.controller.state.draft, null, "取消恢复原底");
  assert.ok(previews.includes(null), "取消后清空候选预览");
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

test("FIX10 跨版迟到的图层响应被丢弃，不覆盖新版本文档", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, docState } = hostWith(doc, tree);
  let activation = 7;
  let revision = 1;
  let release = null;
  const baseInvoke = host.invoke;
  host.readContext = () => ({ activationId: activation, revision });
  host.getActivationId = () => activation;
  host.setRevision = (rev) => { revision = rev; };
  host.invoke = async (cmd, args) => {
    if (cmd === "prod_layer_tree_set") {
      return await new Promise((resolve) => {
        release = () => resolve({
          ok: true,
          revision: revision + 1,
          renderGeneration: 9,
          document: { layer_composition: structuredClone(args.req.tree) },
        });
      });
    }
    return baseInvoke(cmd, args);
  };
  const panel = createLayerTreePanel(host);
  const pending = panel.controller.setOpacity(2, 40);
  await flush();
  assert.equal(typeof release, "function", "旧版请求已在途");
  // 切到另一版本/照片：激活变化，档内是另一份未改透明度的树。
  activation = 8;
  revision = 1;
  docState.doc = { layer_composition: structuredClone(tree) };
  release();
  await pending;
  const finalTree = docState.doc.layer_composition;
  assert.equal(finalTree.root.children[0].opacity, 100, "旧版本回执不得写回新版本");
  assert.equal(revision, 1, "也不得推进新版本修订号");
});

test("FIX10 连续两次添层使用各自最新基线，最终形成两节点与两步请求", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, calls, docState } = hostWith(doc, tree);
  let revision = 1;
  let nextNodeId = 3;
  const baseInvoke = host.invoke;
  host.readContext = () => ({ activationId: 7, revision });
  host.setRevision = (rev) => { revision = rev; };
  host.invoke = async (cmd, args) => {
    if (cmd === "prod_layer_add_content") {
      calls.push({ cmd, req: args.req });
      const next = structuredClone(docState.doc.layer_composition);
      const node = {
        id: nextNodeId, name: args.req.name, kind: args.req.kind === "Group" ? "Group" : { Solid: { color: args.req.kind.Solid.color, interpretation: 1 } },
        visible: true, opacity: 100, blend: "Normal", children: [],
      };
      nextNodeId += 1;
      next.root.children.push(node);
      revision += 1;
      docState.doc = { ...docState.doc, layer_composition: next };
      return { ok: true, nodeId: node.id, revision, renderGeneration: revision + 10, document: structuredClone(docState.doc) };
    }
    return baseInvoke(cmd, args);
  };
  const panel = createLayerTreePanel(host);
  doc.elements.get("layer-tree-add-group").dispatchEvent({ type: "click" });
  await flush();
  doc.elements.get("layer-tree-add-solid").dispatchEvent({ type: "click" });
  doc.elements.get("layer-add-solid-apply").dispatchEvent({ type: "click" });
  await flush();
  const addCalls = calls.filter((c) => c.cmd === "prod_layer_add_content");
  assert.equal(addCalls.length, 2, "两次添层都应提交");
  assert.equal(addCalls[0].req.revision, 1);
  assert.equal(addCalls[1].req.revision, 2, "第二次添层携带第一次确认后的基线");
  assert.equal(addCalls[0].req.intent < addCalls[1].req.intent, true);
  assert.equal(docState.doc.layer_composition.root.children.length, 3, "新增两个节点且原有照片保留");
  assert.deepEqual(docState.doc.layer_composition.root.children.map((n) => n.id), [2, 3, 4]);
  assert.equal(revision, 3);
});

test("FIX10 设为背景关联到真正主图而不是附加照片", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 3, name: "附加照片", kind: { Photo: { ManagedImage: { asset: { content_id: "c-asset" } } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
        { id: 2, name: "当前照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
        { id: 4, name: "候选背景", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  panel.controller.select(4, "content");
  panel.render();
  doc.elements.get("layer-tree-background").dispatchEvent({ type: "click" });
  await flush();
  const result = panel.controller.tree();
  const bg = result.root.children.find((n) => n.id === 4);
  assert.equal(bg.background_for, 2, "背景应关联到当前照片主图");
  assert.notEqual(bg.background_for, 3, "不得关联到附加照片");
  assert.deepEqual(result.root.children.map((n) => n.id), [3, 4, 2], "关联后落在主体正下方");
});

test("FIX10 换底草稿按身份绑定，切选、切图换版与退出立即失效", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "主体", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          mask: { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 }, children: [] },
        { id: 3, name: "其他", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  let ctx = {
    activationId: 7, revision: 1, workspaceId: "ws1", currentPhotoId: "p1",
    sourceId: "src1", sourceSha256: "aa".repeat(32),
    variant: { variantId: "va", revisionToken: "tok-a" },
  };
  const { host, calls } = hostWith(doc, tree);
  const previews = [];
  host.readContext = () => ({ ...ctx });
  host.getActivationId = () => ctx.activationId;
  host.setRevision = (rev) => { ctx = { ...ctx, revision: Number(rev) }; };
  host.setCandidatePreview = (draft) => previews.push(draft ? draft.serviceGeneration : null);
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();

  doc.elements.get("layer-tree-bg-try").dispatchEvent({ type: "click" });
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  await flush();
  const draft = panel.controller.state.draft;
  assert.ok(draft && draft.serviceGeneration > 0);
  assert.equal(draft.origin.activationId, 7);
  assert.equal(draft.origin.variantId, "va");
  assert.equal(draft.origin.revision, 1);

  // 改选其他层：草稿立即作废，预览清空并通知服务取消。
  panel.controller.select(3, "content");
  await flush();
  assert.equal(panel.controller.state.draft, null, "选中变化使草稿作废");
  assert.ok(previews.includes(null), "清空候选预览");
  assert.ok(calls.some((c) => c.cmd === "prod_layer_background_candidate_cancel"));

  // 重新建立草稿后切照片/版本：旧代次的候选帧与采用都不再生效。
  panel.controller.select(2, "content");
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  await flush();
  const second = panel.controller.state.draft;
  assert.ok(second && second.serviceGeneration > 0);
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: second.serviceGeneration,
    activation: 7, revision: 1, planId: "p-old", seq: 1, normalMode: true,
  }), true);
  ctx = {
    ...ctx, activationId: 8, revision: 1,
    variant: { variantId: "vb", revisionToken: "tok-b" },
  };
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: second.serviceGeneration,
    activation: 7, revision: 1, planId: "p-old", seq: 1, normalMode: true,
  }), false, "切换照片/版本后旧候选帧被拒");
  assert.equal(panel.controller.state.draft, null, "切换后草稿作废");

  // 退出图层：面板重置草稿，作品不变。
  const before = JSON.stringify(doc.elements);
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  await flush();
  assert.ok(panel.controller.state.draft);
  panel.resetBackgroundDraft("已退出图层，换底草稿已作废。");
  await flush();
  assert.equal(panel.controller.state.draft, null);
  assert.ok(String(doc.elements.get("layer-tree-status").textContent).includes("退出"));
  assert.equal(panel.controller.tree().root.children.some((n) => n.background_for === 2), false, "草稿未写入确认树");
  assert.notEqual(before, "");
});

test("FIX10 换底本机主体候选走正式识别入口，切图迟到回执被丢弃", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "主体", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, calls } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();
  doc.elements.get("layer-tree-bg-detect").dispatchEvent({ type: "click" });
  await flush();
  assert.ok(calls.some((c) => c.cmd === "prod_auto_detect" && c.req?.kind === "subject"), "使用本机主体识别入口");
  const confirm = calls.find((c) => c.cmd === "prod_auto_range_confirm");
  assert.equal(confirm?.req?.selection, "subject");
  assert.equal(confirm?.req?.candidateId, "subject-1");
  const masked = panel.controller.tree().root.children[0].mask;
  assert.equal(masked?.object_id, "auto-subject");
  assert.equal(masked?.content_id, "auto-content");
  assert.equal(panel.controller.state.draft, null, "识别主体不直接建立换底草稿");

  // 识别期间切图：迟到候选不得写进新会话。
  let releaseDetect;
  const doc2 = fakeDocument();
  const tree2 = structuredClone(tree);
  const second = hostWith(doc2, tree2, {
    autoDetect: () => new Promise((resolve) => { releaseDetect = resolve; }),
  });
  let activation = 7;
  second.host.readContext = () => ({ activationId: activation, revision: 1 });
  second.host.getActivationId = () => activation;
  const panel2 = createLayerTreePanel(second.host);
  panel2.controller.select(2, "content");
  panel2.render();
  doc2.elements.get("layer-tree-bg-detect").dispatchEvent({ type: "click" });
  await flush();
  activation = 9;
  releaseDetect({ kind: "subject", reason: "", candidates: [{ candidate_id: "stale-subject" }] });
  await flush();
  assert.equal(second.calls.some((c) => c.cmd === "prod_auto_range_confirm"), false, "切图后不再确认旧主体候选");
  assert.equal(panel2.controller.tree().root.children[0].mask, undefined, "旧候选未落到新图");
});

test("FIX10 光色匹配按分项估计并随换底候选采用", async () => {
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
  const { host, calls } = hostWith(doc, tree, {
    matchEstimate: {
      ok: true, exposureEv: 0.8, temperature: 0.3, tint: -0.1,
      reliable: true, reason: "single_color", exposureAvailable: true, colorAvailable: false,
    },
  });
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();
  doc.elements.get("layer-tree-bg-try").dispatchEvent({ type: "click" });
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  await flush();
  const draft = panel.controller.state.draft;
  assert.ok(draft.serviceGeneration > 0);
  const estimateGeneration = draft.serviceGeneration;
  doc.elements.get("layer-tree-match-estimate").dispatchEvent({ type: "click" });
  await flush();
  const estimateCall = calls.find((c) => c.cmd === "prod_layer_background_match_estimate");
  assert.equal(estimateCall?.req?.candidateGeneration, estimateGeneration);
  const afterEstimate = panel.controller.state.draft;
  assert.equal(afterEstimate.match.useExposure, true);
  assert.equal(afterEstimate.match.useColor, false, "纯色底不采用色彩分项");
  assert.equal(afterEstimate.match.exposureEv, 0.8);
  assert.equal(afterEstimate.match.temperature, 0);
  assert.equal(afterEstimate.match.active, true);
  const updateWithMatch = calls.filter((c) => c.cmd === "prod_layer_background_candidate_update");
  const lastPatch = updateWithMatch.at(-1)?.req?.matchPatch;
  assert.equal(lastPatch?.useExposure, true);
  assert.equal(lastPatch?.useColor, false);
  assert.ok(Math.abs(Number(lastPatch?.exposureEv) - 0.8) < 1e-6);

  // 手动打开色彩并调强度后采用匹配：候选携带所选分项与强度缩放。
  doc.elements.get("layer-tree-match-color").checked = true;
  doc.elements.get("layer-tree-match-temp").value = "0.5";
  doc.elements.get("layer-tree-match-strength").value = "50";
  doc.elements.get("layer-tree-match-adopt").dispatchEvent({ type: "click" });
  await flush();
  const updated = panel.controller.state.draft;
  assert.equal(updated.match.active, true);
  assert.equal(updated.match.useColor, true);
  assert.equal(updated.match.strength, 0.5);
  const patch = calls.filter((c) => c.cmd === "prod_layer_background_candidate_update").at(-1)?.req?.matchPatch;
  assert.equal(patch?.useColor, true);
  assert.ok(Math.abs(Number(patch?.temperature) - 0.25) < 1e-6, "色彩按强度缩放");
  assert.ok(Math.abs(Number(patch?.exposureEv) - 0.4) < 1e-6, "明暗按强度缩放");

  // 取消全部分项：不再携带匹配补丁。
  doc.elements.get("layer-tree-match-exposure").checked = false;
  doc.elements.get("layer-tree-match-color").checked = false;
  doc.elements.get("layer-tree-match-adopt").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.state.draft.match.active, false);
  const emptyPatch = calls.filter((c) => c.cmd === "prod_layer_background_candidate_update").at(-1)?.req?.matchPatch;
  assert.equal(emptyPatch, null, "未选分项时不加入匹配调整");
});

test("FIX10 最新候选失败禁用采用，丢回执按原意图重试且取消不留改动", async () => {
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
  const { host, calls, docState } = hostWith(doc, tree);
  const baseInvoke = host.invoke;
  let failCandidate = false;
  const commitReqs = [];
  host.invoke = async (cmd, args) => {
    if (cmd === "prod_layer_background_candidate_update" && failCandidate) {
      failCandidate = false;
      throw "service.fault.background.preview";
    }
    if (cmd === "prod_layer_background_commit") {
      commitReqs.push(structuredClone(args.req));
      if (commitReqs.length === 1) throw new Error("ipc receipt lost");
    }
    return baseInvoke(cmd, args);
  };
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();
  doc.elements.get("layer-tree-bg-try").dispatchEvent({ type: "click" });
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  await flush();
  const first = panel.controller.state.draft;
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: first.serviceGeneration,
    activation: 7, revision: 1, planId: "p1", seq: 1, normalMode: true,
  }), true);
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, false);

  // 切检查底时最新候选失败：旧正常帧立即失效，采用被禁用。
  failCandidate = true;
  doc.elements.get("layer-tree-bg-check-dark").dispatchEvent({ type: "click" });
  await flush();
  const failed = panel.controller.state.draft;
  assert.equal(failed.frameReady, false, "最新候选失败禁用旧帧");
  assert.ok(String(failed.matchReason || "").length > 0);
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, true);

  // 重试当前候选并切回正常：需要新的已呈现帧才能采用。
  doc.elements.get("layer-tree-bg-check-dark").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: panel.controller.state.draft.serviceGeneration,
    activation: 7, revision: 1, planId: "p-dark", seq: 2, normalMode: true,
  }), false, "检查底帧不能解锁");
  doc.elements.get("layer-tree-bg-check-normal").dispatchEvent({ type: "click" });
  await flush();
  const ready = panel.controller.state.draft;
  assert.equal(panel.markBackgroundFramePresented({
    serviceGeneration: ready.serviceGeneration,
    activation: 7, revision: 1, planId: "p2", seq: 3, normalMode: true,
  }), true);
  assert.equal(doc.elements.get("layer-tree-bg-commit").disabled, false);

  // 丢回执：同意图重试并采用成功，历史只确认一次。
  doc.elements.get("layer-tree-bg-commit").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(commitReqs.length, 2, "丢回执后按原意图重试一次");
  assert.equal(commitReqs[0].intent, commitReqs[1].intent);
  assert.equal(commitReqs[0].candidateGeneration, commitReqs[1].candidateGeneration);
  assert.equal(panel.controller.state.draft, null);
  assert.equal(docState.doc.layer_composition.root.children.some((n) => n.background_for === 2), true);

  // 取消：清空草稿与服务候选，确认文档不变。
  const confirmed = JSON.stringify(docState.doc.layer_composition);
  doc.elements.get("layer-tree-bg-solid").dispatchEvent({ type: "click" });
  await flush();
  assert.ok(panel.controller.state.draft);
  const cancelsBefore = calls.filter((c) => c.cmd === "prod_layer_background_candidate_cancel").length;
  doc.elements.get("layer-tree-bg-cancel").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(panel.controller.state.draft, null);
  assert.ok(calls.filter((c) => c.cmd === "prod_layer_background_candidate_cancel").length > cancelsBefore);
  assert.equal(JSON.stringify(docState.doc.layer_composition), confirmed, "取消不改确认文档");
});


test("FIX10 带蒙版调整改目标须先确认范围：投影、移除与取消", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
          children: [
            { id: 8, name: "调整", kind: { Adjustment: { exposure_ev: 0.3, highlights: 0, shadows: 0, temperature: 0, tint: 0, saturation: 0, soften_permille: 0 } }, visible: true, opacity: 100, blend: "Normal",
              mask: { object_id: "old-o", content_id: "old-c", enabled: true, inset: 20, smooth: 4, feather: 6, defringe: true },
              children: [] },
          ] },
        { id: 10, name: "组", kind: "Group", visible: true, opacity: 100, blend: "Normal",
          children: [
            { id: 11, name: "子照片", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
          ] },
      ],
    },
  };
  const { host, calls, statuses } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  panel.controller.select(8, "content");
  panel.render();
  assert.equal(doc.elements.get("layer-tree-mask").hidden, false, "调整层可查看与设置范围");
  assert.equal(doc.elements.get("layer-tree-summary-focus-mask").disabled, false);
  const target = doc.elements.get("layer-tree-adjust-target");
  assert.equal(target.value, "2");
  target.value = "10";
  target.dispatchEvent({ type: "change" });
  await flush();
  assert.equal(doc.elements.get("layer-tree-adjust-target-confirm").hidden, false, "带蒙版改目标进入明确确认");
  assert.equal(panel.controller.tree().root.children[0].children[0].id, 8, "确认前不改树");
  assert.equal(calls.some((c) => c.cmd === "prod_layer_tree_set"), false);
  assert.ok(doc.elements.get("layer-tree-adjust-target-hint").textContent.includes("组"));

  doc.elements.get("layer-tree-adjust-target-cancel").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(doc.elements.get("layer-tree-adjust-target-confirm").hidden, true);
  assert.equal(target.value, "2", "取消恢复原目标");
  assert.equal(panel.controller.tree().root.children[0].children[0].mask.object_id, "old-o");

  target.value = "10";
  target.dispatchEvent({ type: "change" });
  await flush();
  doc.elements.get("layer-tree-adjust-target-remove").dispatchEvent({ type: "click" });
  await flush();
  const removed = panel.controller.tree().root.children.find((n) => n.id === 10).children.find((n) => n.id === 8);
  assert.ok(removed, "移除蒙版后可改目标");
  assert.equal(removed.mask, undefined);
  assert.equal(panel.controller.state.selected, 8);
  assert.equal(calls.filter((c) => c.cmd === "prod_layer_tree_set").length, 1, "移除蒙版与改目标一次确认");

  const doc2 = fakeDocument();
  const tree2 = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
          children: [
            { id: 8, name: "调整", kind: { Adjustment: { exposure_ev: 0.3, highlights: 0, shadows: 0, temperature: 0, tint: 0, saturation: 0, soften_permille: 0 } }, visible: true, opacity: 100, blend: "Normal",
              mask: { object_id: "old-o", content_id: "old-c", enabled: true, inset: 20, smooth: 4, feather: 6, defringe: true },
              children: [] },
          ] },
        { id: 10, name: "组", kind: "Group", visible: true, opacity: 100, blend: "Normal",
          children: [
            { id: 11, name: "子照片", kind: { Photo: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
          ] },
      ],
    },
  };
  const h2 = hostWith(doc2, tree2);
  const p2 = createLayerTreePanel(h2.host);
  p2.controller.select(8, "content");
  p2.render();
  const target2 = doc2.elements.get("layer-tree-adjust-target");
  target2.value = "10";
  target2.dispatchEvent({ type: "change" });
  await flush();
  doc2.elements.get("layer-tree-adjust-target-project").dispatchEvent({ type: "click" });
  await flush();
  const projectCall = h2.calls.find((c) => c.cmd === "prod_layer_project_adjustment_mask");
  assert.equal(projectCall.req.adjustmentId, 8);
  assert.equal(projectCall.req.targetId, 10);
  const moved = p2.controller.tree().root.children.find((n) => n.id === 10).children.find((n) => n.id === 8);
  assert.ok(moved, "投影后改到新目标");
  assert.equal(moved.mask.object_id, "proj-o");
  assert.equal(moved.mask.content_id, "proj-c");
  assert.equal(moved.mask.inset, 0, "投影已把边缘并入覆盖");
  assert.equal(moved.mask.defringe, true, "保留原去边色开关");
  assert.equal(moved.mask.detached_transform.center_x_permille, 500);
  assert.ok(doc2.elements.get("layer-tree-status").textContent.includes("已投影范围"));
});

test("FIX10 添加修复走 V4-16 正式入口并保留已有图层修复记录", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal",
          children: [
            { id: 9, name: "修复", kind: { Repair: { photo_id: 2, object_id: "legacy-r", content_id: "legacy-c", enabled: true } }, visible: true, opacity: 100, blend: "Normal", children: [] },
          ] },
      ],
    },
  };
  const { host, calls } = hostWith(doc, tree);
  let opened = 0;
  host.openRepairTool = () => { opened += 1; };
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();
  doc.elements.get("layer-tree-add-repair").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(opened, 1, "走正式修复工具入口");
  assert.equal(calls.some((c) => c.cmd === "prod_layer_tree_set"), false, "不直接写独立图层修复路径");
  assert.equal(panel.controller.tree().root.children[0].children[0].id, 9, "已有图层修复记录保留");
  assert.ok(doc.elements.get("layer-tree-status").textContent.includes("主图")
    && doc.elements.get("layer-tree-status").textContent.includes("保留"));
});


test("FIX10 已保存版本按确切修订生成固定画面并添层", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, calls, docState } = hostWith(doc, tree);
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();
  doc.elements.get("layer-add-photo-version").dispatchEvent({ type: "click" });
  await flush();
  const list = doc.elements.get("layer-add-photo-version-list");
  assert.equal(list.children.length, 2, "列出当前照片的已保存版本");
  assert.ok(list.children[0].textContent.includes("暖调"));
  assert.ok(list.children[0].textContent.includes("r2"));
  assert.equal(doc.elements.get("layer-add-photo-version-apply").disabled, false);
  list.value = "1";
  doc.elements.get("layer-add-photo-version-apply").dispatchEvent({ type: "click" });
  await flush();
  const renderCall = calls.find((c) => c.cmd === "prod_layer_render_version_snapshot");
  assert.ok(renderCall, "经服务渲染固定画面");
  assert.equal(renderCall.req.variantId, "v0");
  assert.equal(renderCall.req.revisionToken, "tok-v0", "固定所见修订令牌");
  assert.equal(renderCall.req.activationId, 7);
  const addCall = calls.find((c) => c.cmd === "prod_layer_add_photo");
  assert.ok(addCall, "渲染后一次添层");
  assert.equal(addCall.req.source.Snapshot.snapshot.object_id, "snap-o");
  assert.equal(addCall.req.source.Snapshot.snapshot.source.version_id, "v1");
  const added = panel.controller.tree().root.children.find((n) => n.id === 99);
  assert.ok(added, "新层进入确认树");
  assert.equal(added.content.source.VersionSnapshot.snapshot.content_id, "snap-c");
  assert.equal(docState.doc.layer_composition.root.children.some((n) => n.id === 99), true);
});

test("FIX10 已保存版本在切换照片或版本后不继续添层", async () => {
  const doc = fakeDocument();
  const tree = {
    version: 1,
    root: {
      id: 1, name: "整幅作品", kind: "Root", visible: true, opacity: 100, blend: "Normal",
      children: [
        { id: 2, name: "照片", kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      ],
    },
  };
  const { host, calls, docState } = hostWith(doc, tree);
  let variant = { variantId: "v1", revisionToken: "tok-v1" };
  const original = host.readContext;
  host.readContext = () => ({ ...original(), variant });
  const panel = createLayerTreePanel(host);
  panel.controller.select(2, "content");
  panel.render();
  doc.elements.get("layer-add-photo-version").dispatchEvent({ type: "click" });
  await flush();
  const list = doc.elements.get("layer-add-photo-version-list");
  list.value = "0";
  variant = { variantId: "v-other", revisionToken: "tok-other" };
  doc.elements.get("layer-add-photo-version-apply").dispatchEvent({ type: "click" });
  await flush();
  assert.equal(calls.some((c) => c.cmd === "prod_layer_render_version_snapshot"), false, "切换版本后不渲染旧选择");
  assert.equal(calls.some((c) => c.cmd === "prod_layer_add_photo"), false);
  assert.equal(docState.doc.layer_composition.root.children.length, 1);
});

// V4-17/15 · 旧单槽肤质提示、原样续修与显式切换（草稿撤下旧槽 + 同一步采用）。
import test from "node:test";
import assert from "node:assert/strict";
import { createPortraitWorkspace, PORTRAIT_CATEGORIES } from "../../src/develop/portrait_workspace.js";

const wait = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));

function makeNode(tag = "div") {
  return {
    tagName: tag,
    children: [],
    dataset: {},
    attrs: {},
    style: {},
    hidden: false,
    disabled: false,
    textContent: "",
    title: "",
    className: "",
    value: "0",
    _events: {},
    appendChild(child) { this.children.push(child); return child; },
    append(...kids) { this.children.push(...kids); },
    replaceChildren(...kids) { this.children = kids; },
    addEventListener(name, fn) { (this._events[name] ??= []).push(fn); },
    removeEventListener() {},
    setAttribute(name, value) { this.attrs[name] = String(value); },
    fire(name, event = {}) { for (const fn of this._events[name] ?? []) fn(event); },
    querySelectorAll(selector) {
      if (selector === "[data-portrait-category]") {
        return this.children.filter((child) => child.dataset?.portraitCategory);
      }
      return [];
    },
    closest() { return null; },
  };
}

function makeDoc() {
  const nodes = new Map();
  const doc = {
    activeElement: null,
    createElement(tag) { return makeNode(tag); },
    getElementById(id) {
      if (!nodes.has(id)) nodes.set(id, makeNode("div"));
      return nodes.get(id);
    },
  };
  const categories = doc.getElementById("pw-categories");
  for (const item of PORTRAIT_CATEGORIES) {
    const button = makeNode("button");
    button.dataset.portraitCategory = item.key;
    button.textContent = item.label;
    categories.appendChild(button);
  }
  return { doc, nodes };
}

function findById(root, id) {
  if (!root) return null;
  if (root.id === id) return root;
  for (const child of root.children ?? []) {
    const hit = findById(child, id);
    if (hit) return hit;
  }
  return null;
}

function harness() {
  const { doc, nodes } = makeDoc();
  const calls = [];
  const state = {
    revision: 1,
    docState: { portrait: null, refine: null },
    skinSlot: {
      object_id: "skin-old",
      provider_version: "probe",
      person_object_id: "p-old",
      enabled: true,
      params: { smooth: 0.5, cool_warm: 0, reduce_red: 0 },
      strokes: [],
      spots: [],
    },
    previews: 0,
    cancels: 0,
    settles: 0,
    manualFallback: null,
    patches: [],
  };
  const invoke = async (name, args = {}) => {
    calls.push([name, args]);
    if (name === "prod_skin_detect_for") return { key: "sk-1", candidates: [{ coverage: 0.5 }] };
    if (name === "prod_portrait_stage_skin") {
      return {
        requestId: args.req.requestId,
        activation: 1,
        revision: args.req.revision,
        generation: 1,
        personObjectId: args.req.personObjectId,
        entryId: "",
        part: "skin",
        objects: [
          {
            role: "skin",
            objectId: "stage-skin-1",
            contentId: "cov",
            developPrefix: "d",
            width: 8,
            height: 8,
          },
        ],
      };
    }
    if (name === "prod_portrait_stage_cancel") return { cancelled: true };
    if (name === "prod_portrait_adopt_range") {
      state.revision += 1;
      state.docState = {
        portrait: {
          version: 1,
          entries: [{
            entry_id: "portrait-1",
            person_object_id: "p-old",
            enabled: true,
            texture_enabled: true,
            tone_enabled: true,
            light_enabled: true,
            texture: { smooth: 0 },
            tone: { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 },
            light: { under_eye: 0, shine: 0, fine_light: 0 },
            restore_strokes: [],
            skin_object_id: "portrait-skin-1",
            protection_object_id: null,
            features: null,
            blemish_repair_ids: [],
          }],
        },
        refine: null,
      };
      state.skinSlot = null;
      return {
        entryId: "portrait-1",
        personObjectId: "p-old",
        part: "skin",
        objectIds: ["portrait-skin-1"],
        createdEntry: true,
        revision: state.revision,
        changed: true,
        document: state.docState,
      };
    }
    return {};
  };
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke,
    readContext: () => ({
      portraitSegment: state.docState.portrait,
      refineSegment: state.docState.refine,
      skinSlot: state.skinSlot,
      activationId: 1,
      revision: state.revision,
      sourceHex: "aa",
      compare: false,
    }),
    status: () => {},
    clearError: () => {},
    fail: (message) => { state.lastFail = message; },
    applyRevision: (out) => {
      if (out.revision < state.revision) return false;
      state.revision = out.revision;
      if (out.document) state.docState = out.document;
      return true;
    },
    requestPreview: () => { state.previews += 1; },
    refreshStatus: () => {},
    drawOverlay: () => {},
    applyPatches: async (patches) => {
      state.patches.push(...patches);
      return { status: "unchanged", revision: state.revision, document: state.docState };
    },
    ensureGesture: async () => ({}),
    finishGesture: async () => ({ status: "unchanged", revision: state.revision, document: state.docState }),
    cancelGesture: async () => { state.cancels += 1; },
    awaitSettleDecision: async () => { state.settles += 1; return null; },
    readSampledItems: () => [],
    setObserve: () => {},
    readObserve: () => "",
    manualFallback: (category) => { state.manualFallback = category; },
  });
  return { doc, nodes, calls, state, workspace };
}

test("V4-17/15 旧版肤质：显示旧槽、原样续修与取消", () => {
  const h = harness();
  h.workspace.setVisible(true);
  const notice = () => findById(h.nodes.get("pw-params"), "pw-legacy-skin");
  assert.ok(notice(), "旧单槽应显示旧版肤质提示");
  assert.match(findById(notice(), "pw-legacy-skin-text").textContent, /旧版肤质/);
  assert.match(findById(notice(), "pw-legacy-skin-text").textContent, /0\.50/);
  findById(notice(), "pw-legacy-continue").fire("click");
  assert.equal(h.state.manualFallback, "texture", "原样续修进入旧皮肤工具");
  findById(notice(), "pw-legacy-dismiss").fire("click");
  assert.equal(notice(), null, "取消后隐藏提示");
});

test("V4-17/15 旧版肤质显式切换：草稿撤下旧槽、取消不写档、采用一步切换并可撤销", async () => {
  const h = harness();
  h.workspace.setVisible(true);
  const notice = () => findById(h.nodes.get("pw-params"), "pw-legacy-skin");
  findById(notice(), "pw-legacy-switch").fire("click");
  await wait(20);
  const detect = h.calls.find(([name]) => name === "prod_skin_detect_for");
  assert.equal(detect[1].personId, "p-old", "按旧槽人物重新派生皮肤范围");
  const stage = h.calls.find(([name]) => name === "prod_portrait_stage_skin");
  assert.equal(stage[1].req.clearLegacySkin, true);
  assert.equal(stage[1].req.personObjectId, "p-old");
  assert.ok(h.state.patches.some((patch) => patch.kind === "skin" && patch.clear === true), "草稿撤下旧槽");
  const portraitPatch = h.state.patches.find((patch) => patch.kind === "portrait");
  assert.ok(portraitPatch, "草稿加入新版中性条目");
  const draft = JSON.parse(portraitPatch.segmentJson);
  const temp = draft.entries.find((item) => item.skin_object_id === "stage-skin-1");
  assert.ok(temp, "新条目引用暂存范围");
  assert.equal(temp.person_object_id, "p-old");
  assert.equal(temp.texture.smooth, 0, "新版条目参数中性");
  assert.ok(findById(notice(), "pw-legacy-adopt"), "暂存后显示采用切换");
  assert.ok(h.state.previews > 0, "切换前请求草稿预览");
  assert.equal(h.calls.filter(([name]) => name === "prod_portrait_adopt_range").length, 0, "暂存不写档");

  // 取消切换：取消暂存与草稿，回到提示初始状态。
  const requestId = stage[1].req.requestId;
  findById(notice(), "pw-legacy-cancel").fire("click");
  await wait(20);
  assert.ok(
    h.calls.some(([name, args]) => name === "prod_portrait_stage_cancel" && args.req.requestId === requestId),
    "取消切换清理暂存",
  );
  assert.ok(h.state.cancels > 0, "取消切换取消草稿手势");
  assert.ok(findById(notice(), "pw-legacy-switch"), "取消后回到显式切换入口");
  assert.equal(h.state.docState.portrait, null, "取消不写档");
  assert.ok(h.state.skinSlot, "旧槽保留");

  // 重新暂存并采用：先取消草稿，再走同一暂存采用事务（撤旧槽 + 建中性条目）。
  findById(notice(), "pw-legacy-switch").fire("click");
  await wait(20);
  const beforeAdoptSettles = h.state.settles;
  findById(notice(), "pw-legacy-adopt").fire("click");
  await wait(30);
  assert.ok(h.state.settles > beforeAdoptSettles, "采用前等待/取消草稿手势");
  assert.equal(h.calls.filter(([name]) => name === "prod_portrait_adopt_range").length, 1);
  assert.equal(h.state.skinSlot, null, "旧槽同一步撤下");
  const entry = h.state.docState.portrait.entries[0];
  assert.equal(entry.entry_id, "portrait-1");
  assert.equal(entry.skin_object_id, "portrait-skin-1");
  assert.equal(entry.texture.smooth, 0, "新版条目参数中性");
  assert.equal(h.workspace.selectedKey(), "portrait-1", "采用后选中新条目");
  assert.equal(notice(), null, "切换后旧版提示消失");
});

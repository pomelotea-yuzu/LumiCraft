// V4-17/1 · 人像工作区：八类入口、人物配对、上下文文案与参数行接线。
import test from "node:test";
import assert from "node:assert/strict";
import {
  PORTRAIT_CATEGORIES,
  portraitPersons,
  describePortraitContext,
  portraitItemObserve,
  portraitPersonObserve,
  portraitCategoryFromLegacyTool,
  createPortraitWorkspace,
  createQuickRetouchDraft,
  quickRetouchActual,
  quickRetouchSummary,
} from "../../src/develop/portrait_workspace.js";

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

function findById(root, id) {
  if (!root) return null;
  if (root.id === id) return root;
  for (const child of root.children ?? []) {
    const hit = findById(child, id);
    if (hit) return hit;
  }
  return null;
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

function entry(overrides = {}) {
  return {
    entry_id: "e1",
    person_object_id: "p1",
    enabled: true,
    texture_enabled: true,
    tone_enabled: true,
    light_enabled: true,
    texture: { smooth: 0.3 },
    tone: { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 },
    light: { under_eye: 0, shine: 0, light: 0, fine_light: 0 },
    restore_strokes: [],
    skin_object_id: "skin-1",
    protection_object_id: null,
    features: null,
    ...overrides,
  };
}

test("八类入口齐全且旧局部子工具映射到同一类别", () => {
  assert.deepEqual(PORTRAIT_CATEGORIES.map((c) => c.key), [
    "texture", "tone", "blemish", "facial", "hair", "makeup", "faceShape", "bodyShape",
  ]);
  assert.equal(portraitCategoryFromLegacyTool("skin"), "texture");
  assert.equal(portraitCategoryFromLegacyTool("portrait"), "texture");
  assert.equal(portraitCategoryFromLegacyTool("warp"), "faceShape");
  assert.equal(portraitCategoryFromLegacyTool("bodyShape"), "bodyShape");
  assert.equal(portraitCategoryFromLegacyTool("linear"), null);
});

test("人物配对：同本人覆盖且两段各一条才关联，保留各自条目 ID", () => {
  const portrait = {
    entries: [entry({ entry_id: "pe1", person_object_id: "p1" })],
  };
  const refine = {
    shaping: {
      entries: [
        { entry_id: "se1", person_object_id: "p1", enabled: true, parts: [] },
        { entry_id: "se2", person_object_id: "p2", enabled: true, parts: [{ part_id: "jaw" }] },
      ],
    },
  };
  const groups = portraitPersons(portrait, refine);
  assert.equal(groups.length, 2);
  assert.equal(groups[0].key, "pe1", "成对时以人像条目 ID 为主");
  assert.equal(groups[0].shapingEntryId, "se1");
  assert.equal(groups[0].ambiguous, false);
  assert.equal(groups[1].key, "se2", "只有形变条目时仍列出该人");
  assert.equal(groups[1].portraitEntryId, null);
});

test("一对多或多对多不自动配对并标出待核对归属", () => {
  const portrait = {
    entries: [
      entry({ entry_id: "pe1", person_object_id: "p1" }),
      entry({ entry_id: "pe2", person_object_id: "p1" }),
    ],
  };
  const refine = { shaping: { entries: [{ entry_id: "se1", person_object_id: "p1", parts: [] }] } };
  const groups = portraitPersons(portrait, refine);
  assert.equal(groups.length, 3);
  assert.ok(groups.every((g) => g.ambiguous));
  assert.deepEqual(groups.map((g) => g.key), ["pe1", "pe2", "se1"]);
});

test("上下文栏：未选人、候选与已确认给出不同徽标和下一步", () => {
  const none = describePortraitContext({
    category: "texture", personLabel: null, selectedCount: 0, rangeStatus: "idle",
  });
  assert.equal(none.badge, "待确认范围");
  assert.match(none.actionLine, /识别当前人/);
  const candidate = describePortraitContext({
    category: "texture", personLabel: "人物 1", selectedCount: 1, rangeStatus: "candidate",
  });
  assert.equal(candidate.badge, "候选待采用");
  assert.match(candidate.actionLine, /采用范围/);
  const adopted = describePortraitContext({
    category: "texture", personLabel: "人物 1", selectedCount: 1, rangeStatus: "adopted",
  });
  assert.equal(adopted.badge, "已确认");
  assert.match(adopted.actionLine, /柔肤/);
  assert.match(adopted.toolLine, /人像 · 肤质/);
  assert.match(adopted.exitLine, /返回调整/);
});

test("单项与当前人对照配方按类别与稳定条目生成", () => {
  assert.equal(portraitItemObserve("texture", "e1"), "portrait:texture");
  assert.equal(portraitItemObserve("tone", "e1"), "portrait:tone");
  assert.equal(portraitItemObserve("facial", "e1"), "features:facial@e1");
  assert.equal(portraitItemObserve("hair", "e1"), "features:hair@e1");
  assert.equal(portraitItemObserve("makeup", "e1"), "features:cosmetic@e1");
  assert.equal(portraitItemObserve("faceShape", "e1"), "refine:shaping");
  assert.equal(portraitItemObserve("blemish", "e1"), "");
  assert.equal(portraitPersonObserve("e1"), "portrait:all@e1");
});

test("控制器：已有肤质条目直接显示参数、范围已确认并可拖动提交一步", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  let docState = {
    portrait: { version: 1, entries: [entry()] },
    refine: null,
  };
  let lastDraft = null;
  let revision = 2;
  let previews = 0;
  const patches = [];
  let begins = 0;
  let finishes = 0;
  let cancels = 0;
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait,
      refineSegment: docState.refine,
      activationId: 1,
      revision,
      sourceHex: "aa",
      compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      docState = out.document;
      return true;
    },
    requestPreview: () => { previews += 1; },
    refreshStatus: () => {},
    drawOverlay: () => {},
    applyPatches: async (list, options) => {
      patches.push({ list, options });
      for (const patch of list) {
        if (patch.kind === "portrait") lastDraft = JSON.parse(patch.segmentJson);
      }
      if (options?.commit) {
        revision += 1;
        docState = { ...docState, portrait: lastDraft };
        return { status: "confirmed", revision, document: docState, renderGeneration: revision };
      }
      return { draft: docState };
    },
    ensureGesture: async () => { begins += 1; },
    finishGesture: async () => {
      finishes += 1;
      revision += 1;
      docState = { ...docState, portrait: lastDraft };
      return { status: "confirmed", revision, document: docState, renderGeneration: revision };
    },
    cancelGesture: async () => { cancels += 1; },
    readSampledItems: () => [],
    setObserve: () => {},
    readObserve: () => "",
  });
  workspace.setVisible(true);
  assert.equal(nodes.get("pw-context-badge").textContent, "已确认");
  assert.match(nodes.get("pw-context-target").textContent, /人物 1/);
  assert.match(nodes.get("pw-context-action").textContent, /柔肤/);
  // 肤质首屏直接呈现参数行（柔肤滑杆），前一行是组停用/复位/恢复笔控件。
  const row = nodes.get("pw-params").children.find((child) => child.dataset?.param === "portrait.texture.smooth");
  assert.ok(row, "应有保纹理柔肤参数行");
  const range = row.children[1];
  const input = range.children[0];
  assert.equal(input.value, "0.3");
  input.value = "0.8";
  input.fire("input");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(begins, 1, "走统一手势意图开始一次");
  assert.equal(patches.length, 1);
  assert.equal(patches[0].list[0].kind, "portrait");
  assert.equal(revision, 2, "拖动中不推进修订");
  input.fire("change");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(finishes, 1, "松手一次确认");
  assert.equal(cancels, 0);
  assert.equal(revision, 3);
  assert.equal(docState.portrait.entries[0].texture.smooth, 0.8);
  assert.ok(previews > 0);
});

test("控制器：无人物时提示识别；单人候选暂存范围并显式采用建条目", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  let docState = { portrait: null, refine: null };
  let revision = 1;
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_person_detect") {
        return { key: "k1", provider: "vision", candidates: [{ handle: "person-1", coverage: 0.4 }] };
      }
      if (name === "prod_portrait_stage_person") {
        return {
          requestId: req.req.requestId, activation: 1, revision: 1, generation: 1,
          personObjectId: "stage-person-1", entryId: "", part: "",
          objects: [{ role: "person", objectId: "stage-person-1", contentId: "cov-p", developPrefix: "" }],
        };
      }
      if (name === "prod_skin_detect_for") return { key: "sk", candidates: [{ coverage: 0.3 }] };
      if (name === "prod_portrait_stage_skin") {
        return {
          requestId: req.req.requestId, activation: 1, revision: 1, generation: 2,
          personObjectId: "stage-person-1", entryId: "", part: "skin",
          objects: [
            { role: "person", objectId: "stage-person-1", contentId: "cov-p", developPrefix: "" },
            { role: "skin", objectId: "stage-skin-1", contentId: "cov-s", developPrefix: "d" },
          ],
        };
      }
      if (name === "prod_portrait_adopt_range") {
        revision += 1;
        docState = {
          portrait: {
            version: 1,
            entries: [entry({ entry_id: "new-1", person_object_id: "auto-person-1", skin_object_id: "auto-skin-1" })],
          },
          refine: null,
        };
        return {
          entryId: "new-1", personObjectId: "auto-person-1", part: "skin",
          objectIds: ["auto-person-1", "auto-skin-1"], createdEntry: true,
          revision, changed: true, document: docState,
        };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait,
      refineSegment: docState.refine,
      activationId: 1,
      revision,
      sourceHex: "aa",
      compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  // 进入人像且无人时后台自动发起一次本机检测；单人候选自动选中并暂存范围候选。
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name]) => name === "prod_person_detect"), "自动发起后台检测");
  assert.ok(calls.some(([name]) => name === "prod_portrait_stage_person"), "暂存本人边界");
  assert.ok(calls.some(([name]) => name === "prod_portrait_stage_skin"), "暂存皮肤范围");
  assert.ok(!calls.some(([name]) => name === "prod_person_range" || name === "prod_skin_range"), "候选阶段不写档");
  assert.equal(nodes.get("pw-context-badge").textContent, "候选待采用");
  assert.equal(nodes.get("pw-range-adopt").disabled, false);
  nodes.get("pw-range-adopt").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const adopt = calls.find(([name]) => name === "prod_portrait_adopt_range");
  assert.ok(adopt, "显式采用走多附件事务命令");
  assert.equal(adopt[1].req.revision, 1, "采用携带候选基线修订");
  assert.ok(!calls.some(([name]) => name === "prod_portrait_bind_range"));
  assert.equal(nodes.get("pw-context-badge").textContent, "已确认");
  assert.equal(docState.portrait.entries[0].entry_id, "new-1");
});

test("同覆盖异 ID：两段各一条且覆盖内容同一时配对并保留原 ID", () => {
  const portrait = { entries: [entry({ entry_id: "pe1", person_object_id: "p-portrait" })] };
  const refine = {
    shaping: {
      entries: [{ entry_id: "se1", person_object_id: "p-shaping", enabled: true, parts: [] }],
    },
  };
  const coverage = { "p-portrait": "cov-1", "p-shaping": "cov-1" };
  const groups = portraitPersons(portrait, refine, (id) => coverage[id]);
  assert.equal(groups.length, 1);
  assert.equal(groups[0].portraitEntryId, "pe1");
  assert.equal(groups[0].shapingEntryId, "se1", "形变命令仍携带自己的原 ID");
  // 没有覆盖映射时两个 ID 各自保留，不强行配对。
  const apart = portraitPersons(portrait, refine);
  assert.equal(apart.length, 2);
});

test("多选：人物栏主动进入多选，选中人数可见，退出回到单人", () => {
  const { doc, nodes } = makeDoc();
  const portrait = {
    version: 1,
    entries: [
      entry({ entry_id: "e1", person_object_id: "p1", skin_object_id: "s1" }),
      entry({ entry_id: "e2", person_object_id: "p2", skin_object_id: "s2" }),
    ],
  };
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async () => ({}),
    readContext: () => ({
      portraitSegment: portrait, refineSegment: null,
      activationId: 1, revision: 1, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: () => true,
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  assert.deepEqual(workspace.selectedKeys(), ["e1"]);
  nodes.get("pw-people-multi").fire("click");
  assert.equal(nodes.get("pw-people-multi").textContent, "退出多选");
  nodes.get("pw-people").children[1].fire("click");
  assert.deepEqual(workspace.selectedKeys(), ["e1", "e2"]);
  assert.equal(nodes.get("pw-people-count").textContent, "已选 2 人");
  nodes.get("pw-people-multi").fire("click");
  assert.deepEqual(workspace.selectedKeys(), ["e2"]);
});

test("控制器：画布命中选人、检测错序按框找回、Esc 取消候选、切版本作废候选", async () => {
  const { doc, nodes } = makeDoc();
  let ctx = { activationId: 1, revision: 1, sourceHex: "aa", compare: false };
  let detectionCalls = 0;
  const cancelCalls = [];
  const boxes = [
    { handle: "person-1", x0: 0, y0: 0, x1: 100, y1: 100, coverage: 0.3 },
    { handle: "person-2", x0: 150, y0: 0, x1: 250, y1: 100, coverage: 0.3 },
  ];
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      if (name === "prod_person_detect") {
        detectionCalls += 1;
        return { key: `k${detectionCalls}`, candidates: detectionCalls === 1 ? boxes : [...boxes].reverse() };
      }
      if (name === "prod_portrait_stage_person") {
        return {
          requestId: req.req.requestId, activation: 1, revision: 1, generation: 1,
          personObjectId: "stage-person-1", entryId: "", part: "",
          objects: [{ role: "person", objectId: "stage-person-1", contentId: "cov-p", developPrefix: "" }],
        };
      }
      if (name === "prod_skin_detect_for") return { key: "sk", candidates: [{ coverage: 0.3 }] };
      if (name === "prod_portrait_stage_skin") {
        return {
          requestId: req.req.requestId, activation: 1, revision: 1, generation: 2,
          personObjectId: "stage-person-1", entryId: "", part: "skin",
          objects: [
            { role: "person", objectId: "stage-person-1", contentId: "cov-p", developPrefix: "" },
            { role: "skin", objectId: "stage-skin-1", contentId: "cov-s", developPrefix: "d" },
          ],
        };
      }
      if (name === "prod_portrait_stage_cancel") {
        cancelCalls.push(req.req.requestId);
        return { cancelled: true };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: null, refineSegment: null,
      activationId: ctx.activationId, revision: ctx.revision,
      sourceHex: ctx.sourceHex, compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: () => true,
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(detectionCalls, 1, "进入人像自动检测一次");
  // 画布点在第二个候选内 → 选中候选 2 并生成范围候选。
  assert.equal(workspace.pickAtSource({ x: 200, y: 50 }), true);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(nodes.get("pw-context-badge").textContent, "候选待采用");
  // 重新检测且候选顺序翻转：原选择按框找回（box2 变为 index 0）。
  nodes.get("pw-range-detect").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const buttons = nodes.get("pw-people").children;
  assert.equal(buttons[0].dataset.active, "1", "顺序翻转后仍指向原人物");
  assert.equal(buttons[1].dataset.active, "0");
  // Esc 取消未采用候选并清理服务暂存。
  assert.equal(workspace.handleEscape(), true);
  assert.equal(nodes.get("pw-context-badge").textContent, "待确认范围");
  assert.ok(cancelCalls.length >= 1, "Esc 取消未采用的暂存候选");
  // 再次生成候选后切到独立版本：候选与检测作废。
  nodes.get("pw-range-detect").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  workspace.pickAtSource({ x: 200, y: 50 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(nodes.get("pw-context-badge").textContent, "候选待采用");
  ctx = { ...ctx, activationId: 2 };
  workspace.syncFromDocument();
  // 独立版本不沿用旧检测候选，并重新进入后台检测（识别中）。
  assert.equal(nodes.get("pw-context-badge").textContent, "识别中");
  assert.equal(nodes.get("pw-people").children.length, 0, "独立版本不沿用旧检测候选");
});

test("观测摘要：切人丢弃迟到回执，切回复用缓存，缺失部位提供手绘入口", async () => {
  const { doc, nodes } = makeDoc();
  const portrait = {
    version: 1,
    entries: [
      entry({ entry_id: "e1", person_object_id: "p1", skin_object_id: "s1" }),
      entry({ entry_id: "e2", person_object_id: "p2", skin_object_id: "s2" }),
    ],
  };
  const observeCalls = [];
  const resolvers = [];
  const fallbacks = [];
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: (name, req) => {
      if (name === "prod_portrait_observe") {
        observeCalls.push(req.req.personObjectId);
        return new Promise((resolve) => resolvers.push({ id: req.req.personObjectId, resolve }));
      }
      return Promise.resolve({});
    },
    readContext: () => ({
      portraitSegment: portrait, refineSegment: null,
      activationId: 1, revision: 3, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: () => true,
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
    manualFallback: (category) => fallbacks.push(category),
  });
  workspace.setVisible(true);
  workspace.setCategory("facial");
  assert.deepEqual(observeCalls, ["p1"], "进入五官按当前人物请求观测");
  // 切到第二人：旧人回执迟到必须丢弃。
  nodes.get("pw-people").children[1].fire("click");
  assert.deepEqual(observeCalls, ["p1", "p2"]);
  resolvers.find((item) => item.id === "p1").resolve({
    face_attribution: "unique",
    parts: [{ label: "left_eye", available: true }, { label: "teeth", available: false, reason: "manual" }],
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  const hintAfterLate = findById(nodes.get("pw-params"), "pw-observation-hint");
  assert.equal(hintAfterLate, null, "迟到回执不改当前人的提示");
  resolvers.find((item) => item.id === "p2").resolve({
    face_attribution: "none",
    parts: [
      { label: "left_eye", available: false, reason: "no_face" },
      { label: "right_eye", available: false, reason: "no_face" },
      { label: "lips", available: false, reason: "no_face" },
      { label: "teeth", available: false, reason: "manual" },
      { label: "brow", available: false, reason: "no_face" },
      { label: "eyeshadow", available: false, reason: "no_face" },
      { label: "blush", available: false, reason: "manual" },
    ],
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  const hint = findById(nodes.get("pw-params"), "pw-observation-hint");
  assert.ok(hint, "当前人观测完成后显示可用性提示");
  assert.match(hint.textContent, /需手绘\/标定/);
  assert.match(hint.textContent, /未检出人脸/);
  const manual = findById(nodes.get("pw-params"), "pw-observation-manual");
  manual.fire("click");
  assert.deepEqual(fallbacks, ["facial"], "缺自动结果时提供手绘/标定入口");
  // 切回第一人：复用缓存，不重复请求观测。
  nodes.get("pw-people").children[0].fire("click");
  assert.equal(observeCalls.length, 2, "同版本同人切回复用有效观测");
  const reused = findById(nodes.get("pw-params"), "pw-observation-hint");
  assert.ok(reused);
  assert.match(reused.textContent, /可用：左眼/);
});

test("控制器：切换八类类别更新类别状态与参数区", () => {
  const { doc, nodes } = makeDoc();
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async () => ({}),
    readContext: () => ({
      portraitSegment: { version: 1, entries: [entry()] },
      refineSegment: null,
      activationId: 1,
      revision: 1,
      sourceHex: "aa",
      compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: () => true,
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  for (const item of PORTRAIT_CATEGORIES) {
    workspace.setCategory(item.key);
    assert.equal(workspace.category(), item.key);
    assert.match(nodes.get("pw-context-tool").textContent, new RegExp(item.label));
  }
  // 肤色类别包含快速精修行 + 组控件行 + 4 项肤色 + 3 项光影参数。
  workspace.setCategory("tone");
  assert.equal(nodes.get("pw-params").children.length, 9);
});

test("控制器：手工建人画人物边界与首个部位一步采用，丢回执按原请求查回，取消清理暂存", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  let docState = { portrait: null, refine: null };
  let revision = 3;
  let adoptAttempts = 0;
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_person_detect") return { key: "k-empty", candidates: [] };
      if (name === "prod_portrait_stage_paint") {
        const part = req.req.part;
        const person = { role: "person", objectId: "stage-person-1", contentId: "cov-p", developPrefix: "" };
        if (part === "person") {
          return {
            requestId: req.req.requestId, activation: 1, revision: 3, generation: 1,
            personObjectId: "stage-person-1", entryId: "", part: "",
            objects: [person],
          };
        }
        return {
          requestId: req.req.requestId, activation: 1, revision: 3, generation: 2,
          personObjectId: "stage-person-1", entryId: "", part,
          objects: [person, { role: "part", objectId: "stage-part-1", contentId: "cov-h", developPrefix: "" }],
        };
      }
      if (name === "prod_portrait_adopt_range") {
        adoptAttempts += 1;
        if (adoptAttempts === 1) throw new Error("回执丢失");
        revision += 1;
        return {
          entryId: "manual-1", personObjectId: "auto-person-1", part: "hair",
          objectIds: ["auto-person-1", "portrait-part-1"], createdEntry: true,
          revision, changed: true, document: docState,
        };
      }
      if (name === "prod_portrait_adopt_query") {
        revision += 1;
        docState = {
          portrait: {
            version: 1,
            entries: [entry({
              entry_id: "manual-1", person_object_id: "auto-person-1", skin_object_id: null,
              features: { version: 1, facial_enabled: true, hair_enabled: true, cosmetic_enabled: true, facial: {}, cosmetic: {}, hair: { hair: { item_id: "manual-1-hair", enabled: true, range_object_id: "portrait-part-1", protection_object_id: null, params: {} } } },
            })],
          },
          refine: null,
        };
        return {
          requestId: req.req.requestId, activation: 1, revision,
          entryId: "manual-1", personObjectId: "auto-person-1", part: "hair",
          objectIds: ["auto-person-1", "portrait-part-1"], createdEntry: true,
        };
      }
      if (name === "prod_document") return docState;
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      activationId: 1, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  await new Promise((resolve) => setTimeout(resolve, 0));

  // 画人物边界与首个部位（头发）：暂存到服务，不写当前修订。
  nodes.get("pw-manual-person").fire("click");
  assert.equal(workspace.paintRole(), "person");
  await workspace.commitPaintStroke({ erase: false, radius: 4, feather: 0.3, paths: [[{ x: 8, y: 8 }]] });
  workspace.setCategory("hair");
  nodes.get("pw-manual-part").fire("click");
  assert.equal(workspace.paintRole(), "part");
  await workspace.commitPaintStroke({ erase: false, radius: 3, feather: 0.3, paths: [[{ x: 8, y: 4 }]] });
  const paintCalls = calls.filter(([name]) => name === "prod_portrait_stage_paint");
  assert.equal(paintCalls.length, 2);
  assert.equal(paintCalls[0][1].req.part, "person");
  assert.equal(paintCalls[1][1].req.part, "hair");
  assert.equal(paintCalls[0][1].req.requestId, paintCalls[1][1].req.requestId, "同一手工意图共用请求身份");
  assert.equal(nodes.get("pw-context-badge").textContent, "候选待采用");

  // 采用回执丢失：按原请求查回结算并拉回权威文档，一次落定。
  nodes.get("pw-range-adopt").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name]) => name === "prod_portrait_adopt_query"), "丢回执查回原结算");
  assert.ok(calls.some(([name]) => name === "prod_document"), "结算后拉回权威文档");
  assert.equal(nodes.get("pw-context-badge").textContent, "已确认");
  assert.equal(docState.portrait.entries[0].entry_id, "manual-1");

  // 取消手工：取消未采用的暂存候选并清理绘制角色。
  nodes.get("pw-manual-person").fire("click");
  assert.equal(workspace.paintRole(), "person");
  nodes.get("pw-manual-cancel").fire("click");
  assert.equal(workspace.paintRole(), "");
  assert.ok(calls.some(([name]) => name === "prod_portrait_stage_cancel"), "取消手工清理服务暂存");
});

test("控制器：有效覆盖检查、补擦/保护与重算受阻和采用", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  const overlayTargets = [];
  let docState = { portrait: { version: 1, entries: [entry({ entry_id: "e1", person_object_id: "p1", skin_object_id: "s1" })] }, refine: null };
  let revision = 4;
  let recomputeAttempts = 0;
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_portrait_overlay_view") {
        return { viewKey: "vk", requestId: "", rgba: [0, 190, 230, 128], width: 1, height: 1, originX: 0, originY: 0, regionWidth: 1, regionHeight: 1, cropView: false };
      }
      if (name === "prod_portrait_paint_range") {
        revision += 1;
        docState = {
          portrait: {
            version: 1,
            entries: [entry({
              entry_id: "e1", person_object_id: "p1",
              skin_object_id: req.req.protection ? "s1" : "range-new-1",
              protection_object_id: req.req.protection ? "protect-new-1" : null,
            })],
          },
          refine: null,
        };
        return { entryId: "e1", objectId: req.req.protection ? "protect-new-1" : "range-new-1", revision, changed: true, document: docState };
      }
      if (name === "prod_person_detect") {
        return { key: "k1", candidates: [{ handle: "person-1", coverage: 0.4 }] };
      }
      if (name === "prod_portrait_stage_person") {
        return {
          requestId: req.req.requestId, activation: 1, revision, generation: 1,
          personObjectId: "stage-person-1", entryId: "e1", part: "",
          objects: [{ role: "person", objectId: "stage-person-1", contentId: "cov-p", developPrefix: "" }],
        };
      }
      if (name === "prod_portrait_recompute_stage") {
        recomputeAttempts += 1;
        const canAdopt = recomputeAttempts > 1;
        return {
          requestId: req.req.requestId, activation: 1, revision,
          entryId: "e1", part: "skin", oldPersonObjectId: "p1", newPersonObjectId: "stage-person-1",
          samePerson: true, overlap: 0.82, canAdopt,
          affected: canAdopt
            ? [{ kind: "skin", entryId: "e1", label: "skin", objectId: "s1", status: "rebind", reason: "" }]
            : [{ kind: "repair", entryId: "e1", label: "3", objectId: "s1", status: "invalid_donor", reason: "footprint" }],
        };
      }
      if (name === "prod_portrait_adopt_range") {
        revision += 1;
        docState = {
          portrait: { version: 1, entries: [entry({ entry_id: "e1", person_object_id: "auto-person-9", skin_object_id: "auto-skin-9" })] },
          refine: null,
        };
        return {
          entryId: "e1", personObjectId: "auto-person-9", part: "skin",
          objectIds: ["auto-person-9", "auto-skin-9"], createdEntry: false,
          revision, changed: true, document: docState,
        };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      activationId: 1, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
    setCoverageOverlay: (target) => overlayTargets.push(target),
    refreshCoverageOverlay: () => { calls.push(["refreshCoverageOverlay", null]); },
  });
  workspace.setVisible(true);

  // 有效覆盖查看开关：传递当前条目与部位，可再次点击隐藏。
  nodes.get("pw-coverage-view").fire("click");
  assert.deepEqual(overlayTargets.at(-1), { entryId: "e1", part: "skin" });
  assert.equal(nodes.get("pw-coverage-view").textContent, "隐藏有效覆盖");
  nodes.get("pw-coverage-view").fire("click");
  assert.equal(overlayTargets.at(-1), null);

  // 补擦/擦除：画布笔迹转成擦除笔并走补擦绑定命令。
  nodes.get("pw-range-erase").fire("click");
  assert.equal(workspace.paintRole(), "erase");
  await workspace.commitPaintStroke({ erase: false, radius: 3, feather: 0.3, paths: [[{ x: 5, y: 5 }]] });
  const eraseCall = calls.find(([name]) => name === "prod_portrait_paint_range");
  assert.ok(eraseCall);
  assert.equal(eraseCall[1].req.part, "skin");
  assert.equal(eraseCall[1].req.protection, false);
  assert.equal(eraseCall[1].req.strokes[0].erase, true, "补擦角色提交擦除笔");
  assert.ok(calls.some(([name]) => name === "refreshCoverageOverlay"));

  // 保护笔：提交保护范围并更新条目。
  nodes.get("pw-range-protect-paint").fire("click");
  assert.equal(workspace.paintRole(), "protect-range");
  await workspace.commitPaintStroke({ erase: false, radius: 2, feather: 0.3, paths: [[{ x: 6, y: 6 }]] });
  const protectCall = calls.filter(([name]) => name === "prod_portrait_paint_range").at(-1);
  assert.equal(protectCall[1].req.protection, true);
  assert.equal(docState.portrait.entries[0].protection_object_id, "protect-new-1");

  // 重算受阻：列出受影响项且采用按钮禁用。
  nodes.get("pw-range-recompute").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.match(nodes.get("pw-range-detail").textContent, /暂不能采用/);
  assert.equal(nodes.get("pw-range-adopt").disabled, true);
  // 再次重算可采纳：采用走同一事务命令并更新引用。
  nodes.get("pw-range-recompute").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.match(nodes.get("pw-range-detail").textContent, /重算候选/);
  assert.equal(nodes.get("pw-range-adopt").disabled, false);
  nodes.get("pw-range-adopt").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name]) => name === "prod_portrait_adopt_range"));
  assert.equal(docState.portrait.entries[0].person_object_id, "auto-person-9");
});

test("控制器：两人不同值换人改一项、停用复位与恢复笔", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  const makeEntry = (id, person, coolWarm) => entry({
    entry_id: id, person_object_id: person, skin_object_id: `skin-${id}`,
    texture: { smooth: 0 },
    tone: { even: 0, reduce_red: 0, cool_warm: coolWarm, neck: 0 },
    light: { under_eye: 0, shine: 0, fine_light: 0 },
    restore_strokes: [],
  });
  let docState = {
    portrait: { version: 1, entries: [makeEntry("e1", "p1", 0.8), makeEntry("e2", "p2", -0.8)] },
    refine: null,
  };
  let revision = 1;
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_portrait_apply") {
        revision += 1;
        docState = { ...docState, portrait: req.req.segment };
        return { revision, changed: true, document: docState };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      activationId: 1, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  workspace.setCategory("tone");
  const findRow = (key) => nodes.get("pw-params").children.find((child) => child.dataset?.param === key);
  const coolInput = () => findRow("portrait.tone.cool_warm").children[1].children[0];
  assert.equal(coolInput().value, "0.8");

  // 换到第二人：显示其不同值，改一个字段只写第二人。
  nodes.get("pw-people").children[1].fire("click");
  assert.equal(coolInput().value, "-0.8");
  const evenInput = findRow("portrait.tone.even").children[1].children[0];
  evenInput.value = "0.4";
  evenInput.fire("change");
  await new Promise((resolve) => setTimeout(resolve, 0));
  let entries = docState.portrait.entries;
  assert.equal(entries[0].tone.cool_warm, 0.8, "第一人值不变");
  assert.equal(entries[1].tone.even, 0.4, "只改第二人的一个字段");
  assert.equal(entries[1].tone.cool_warm, -0.8, "第二人其余值保留");

  // 停用第二人肤色组：保留参数值，按钮改为启用。
  findById(nodes.get("pw-params"), "pw-tone-toggle").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  entries = docState.portrait.entries;
  assert.equal(entries[1].tone_enabled, false);
  assert.equal(entries[1].tone.even, 0.4, "停用保留参数值");
  assert.equal(findById(nodes.get("pw-params"), "pw-tone-toggle").textContent, "启用肤色");

  // 复位肤色组：参数归零，第一人不受影响。
  findById(nodes.get("pw-params"), "pw-tone-reset").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  entries = docState.portrait.entries;
  assert.equal(entries[1].tone.even, 0);
  assert.equal(entries[1].tone.cool_warm, 0);
  assert.equal(entries[0].tone.cool_warm, 0.8);

  // 肤质恢复笔：画布笔迹写入当前人恢复笔迹。
  workspace.setCategory("texture");
  findById(nodes.get("pw-params"), "pw-restore-paint").fire("click");
  assert.equal(workspace.paintRole(), "restore");
  await workspace.commitPaintStroke({
    erase: false, radius: 6, feather: 0.3,
    paths: [[{ x: 10, y: 12 }, { x: 11, y: 12 }]],
  });
  entries = docState.portrait.entries;
  assert.equal(entries[1].restore_strokes.length, 1);
  assert.equal(entries[1].restore_strokes[0].erase, false);
  assert.equal(entries[1].restore_strokes[0].radius, 6);
  assert.deepEqual(entries[1].restore_strokes[0].points, [[10, 12], [11, 12]]);
  assert.equal(entries[0].restore_strokes.length, 0, "恢复笔只写当前人");
});

test("控制器：逐人祛瑕勾选核对、手工取样、按 ID 换源/停用/删除", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  const fails = [];
  const repair1 = {
    entry: "sampled", id: 1, kind: "point", enabled: true, strength: 0.85,
    target_anchor: { x: 20.5, y: 20.5 }, source_anchor: { x: 30.5, y: 20.5 },
    donor_cover: { object_id: "donor-1", develop_prefix: "" },
    target: { kind: "circle", center: { x: 20.5, y: 20.5 }, radius: 5, feather: 0.5 },
  };
  const makeDocState = () => ({
    portrait: {
      version: 1,
      entries: [entry({
        entry_id: "e1", person_object_id: "p1", skin_object_id: "s1",
        blemish_repair_ids: [1],
      })],
    },
    refine: null,
    sampled_repairs: { version: 1, items: [repair1] },
  });
  let docState = makeDocState();
  let revision = 2;
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_portrait_blemish_suggest") {
        return {
          entry_id: "e1", person_object_id: "p1", source_hex: "aa", revision, activation: 1,
          skin_object_id: "s1", skin_develop_prefix: "",
          candidates: [
            { id: "b:1", x: 20.5, y: 20.5, radius: 5, score: 0.8 },
            { id: "b:2", x: 24.5, y: 20.5, radius: 5, score: 0.7 },
          ],
        };
      }
      if (name === "prod_blemish_repair_preview") {
        const valid = Math.abs(req.req.x - 20.5) < 0.75;
        return {
          entryId: "e1", personObjectId: "p1", repairId: valid ? 1 : 2, existing: valid,
          targetAnchor: [req.req.x, req.req.y], sourceAnchor: [30.5, 20.5], radius: 5,
          valid, reason: valid ? "" : "target_outside", targetPixels: 20, donorPixels: 20,
          donorCoverId: "s1",
        };
      }
      if (name === "prod_blemish_repair_adopt") {
        revision += 1;
        const item = {
          ...repair1, id: 2,
          target_anchor: { x: req.req.x, y: req.req.y },
          donor_cover: { object_id: "donor-2", develop_prefix: "" },
        };
        docState = {
          ...docState,
          portrait: {
            version: 1,
            entries: [entry({
              entry_id: "e1", person_object_id: "p1", skin_object_id: "s1",
              blemish_repair_ids: [1, 2],
            })],
          },
          sampled_repairs: { version: 1, items: [repair1, item] },
        };
        return { entryId: "e1", repairId: 2, revision, changed: true, document: docState };
      }
      if (name === "prod_blemish_repair_remove") {
        revision += 1;
        const ids = docState.portrait.entries[0].blemish_repair_ids.filter((id) => id !== req.req.repairId);
        docState = {
          ...docState,
          portrait: {
            version: 1,
            entries: [entry({
              entry_id: "e1", person_object_id: "p1", skin_object_id: "s1",
              blemish_repair_ids: ids,
            })],
          },
          sampled_repairs: {
            version: 1,
            items: docState.sampled_repairs.items.filter((item) => item.id !== req.req.repairId),
          },
        };
        return { entryId: "e1", repairId: req.req.repairId, revision, changed: true, document: docState };
      }
      if (name === "prod_blemish_repair_resample") {
        revision += 1;
        const anchor = req.req.sourceAnchor
          ? { x: req.req.sourceAnchor[0], y: req.req.sourceAnchor[1] }
          : { x: 34.5, y: 20.5 };
        const items = docState.sampled_repairs.items.map((item) =>
          item.id === req.req.repairId ? { ...item, source_anchor: anchor } : item);
        docState = { ...docState, sampled_repairs: { version: 1, items } };
        return { entryId: "e1", repairId: req.req.repairId, revision, changed: true, document: docState };
      }
      if (name === "prod_blemish_repair_enabled") {
        revision += 1;
        const items = docState.sampled_repairs.items.map((item) =>
          item.id === req.req.repairId ? { ...item, enabled: req.req.enabled } : item);
        docState = { ...docState, sampled_repairs: { version: 1, items } };
        return { entryId: "e1", repairId: req.req.repairId, revision, changed: true, document: docState };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      doc: docState, document: docState,
      activationId: 1, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: (message) => fails.push(message),
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  workspace.setCategory("blemish");
  const params = () => nodes.get("pw-params");
  findById(params(), "pw-blemish-detect").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const list = findById(params(), "pw-blemish-list");
  assert.equal(list.children.length, 2);
  const checks = list.children.map((row) => row.children[0]);
  assert.equal(checks[0].checked, true, "已归属的候选显示为已纳入");
  assert.equal(checks[1].checked, false);

  // 勾选第二处：全尺寸足迹越界 → 拒绝且不改文档。
  checks[1].checked = true;
  checks[1].fire("change");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name]) => name === "prod_blemish_repair_preview"));
  assert.ok(fails.some((message) => message.includes("拒绝采用")), "越界候选给出拒绝理由");
  assert.deepEqual(docState.portrait.entries[0].blemish_repair_ids, [1]);

  // 取消勾选第一处：按 ID 删除并解除归属。
  const checksAfterReject = findById(params(), "pw-blemish-list").children.map((row) => row.children[0]);
  checksAfterReject[0].checked = false;
  checksAfterReject[0].fire("change");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name, req]) => name === "prod_blemish_repair_remove" && req.req.repairId === 1));
  assert.deepEqual(docState.portrait.entries[0].blemish_repair_ids, []);

  // 手工取样：无效位置给出不可用，有效位置采用并关联。
  findById(params(), "pw-blemish-manual").fire("click");
  assert.equal(workspace.blemishPickActive(), true);
  await workspace.pickBlemishAt({ x: 24.5, y: 20.5 });
  assert.equal(workspace.blemishPickActive(), false);
  const invalidBox = findById(params(), "pw-blemish-manual-preview");
  assert.match(invalidBox.children[0].textContent, /不可用/);
  assert.equal(invalidBox.children[1].disabled, true);
  await workspace.pickBlemishAt({ x: 20.5, y: 20.5 });
  const validBox = findById(params(), "pw-blemish-manual-preview");
  assert.match(validBox.children[0].textContent, /手工取样：目标/);
  assert.equal(validBox.children[1].disabled, false);
  validBox.children[1].fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name]) => name === "prod_blemish_repair_adopt"));
  assert.deepEqual(docState.portrait.entries[0].blemish_repair_ids, [1, 2]);

  // 已归属列表：按 ID 换源、点选新源、停用与删除。
  const repairsBox = findById(params(), "pw-blemish-repairs");
  assert.equal(repairsBox.children.length, 2);
  const row1 = repairsBox.children[0];
  row1.children.find((child) => child.dataset?.blemishAction === "resample").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name, req]) => name === "prod_blemish_repair_resample" && req.req.repairId === 1));
  const row1After = findById(params(), "pw-blemish-repairs").children[0];
  row1After.children.find((child) => child.dataset?.blemishAction === "pick-source").fire("click");
  assert.equal(workspace.blemishSourcePickActive(), true);
  await workspace.pickBlemishSourceAt({ x: 36.5, y: 22.5 });
  const picked = calls.filter(([name]) => name === "prod_blemish_repair_resample").at(-1);
  assert.deepEqual(picked[1].req.sourceAnchor, [36.5, 22.5]);
  assert.equal(workspace.blemishSourcePickActive(), false);

  const row1Toggle = findById(params(), "pw-blemish-repairs").children[0];
  row1Toggle.children.find((child) => child.dataset?.blemishAction === "toggle").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name, req]) => name === "prod_blemish_repair_enabled" && req.req.enabled === false));
  const row1Remove = findById(params(), "pw-blemish-repairs").children[0];
  row1Remove.children.find((child) => child.dataset?.blemishAction === "remove").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(docState.portrait.entries[0].blemish_repair_ids, [2]);

  // Esc 退出取样/换源点选。
  findById(params(), "pw-blemish-manual").fire("click");
  assert.equal(workspace.handleEscape(), true);
  assert.equal(workspace.blemishPickActive(), false);
});


test("快速精修草稿：首次默认纳入、原值零默认保留、总强度/固定/0%/停用组", () => {
  const first = createQuickRetouchDraft(
    { texture: { smooth: 0 }, tone: { reduce_red: 0 }, light: { under_eye: 0, shine: 0 } },
    { firstTime: true },
  );
  assert.equal(first.total, 100);
  assert.ok(first.items.every((item) => item.include && item.available));
  const actual = (draft, key) => quickRetouchActual(draft, draft.items.find((item) => item.key === key));
  assert.equal(actual(first, "texture.smooth"), 0.25);
  assert.equal(actual(first, "tone.reduce_red"), 0.15);
  assert.equal(actual(first, "light.under_eye"), 0.2);
  assert.equal(actual(first, "light.shine"), 0.15);
  first.total = 50;
  assert.ok(Math.abs(actual(first, "texture.smooth") - 0.125) < 1e-6);
  first.total = 0;
  assert.equal(actual(first, "texture.smooth"), 0);
  const smooth = first.items.find((item) => item.key === "texture.smooth");
  smooth.fixed = true;
  smooth.candidate = 0.42;
  smooth.include = true;
  assert.equal(actual(first, "texture.smooth"), 0.42, "0% 时固定候选仍生效");

  const existing = createQuickRetouchDraft({
    texture: { smooth: 0.4 },
    tone: { reduce_red: 0 },
    light: { under_eye: 0.3, shine: 0 },
    tone_enabled: false,
  });
  const byKey = Object.fromEntries(existing.items.map((item) => [item.key, item]));
  assert.equal(byKey["texture.smooth"].include, true);
  assert.equal(byKey["tone.reduce_red"].include, false, "原值为零默认保留");
  assert.equal(byKey["light.under_eye"].include, true);
  assert.equal(byKey["light.shine"].include, false);
  assert.equal(byKey["tone.reduce_red"].available, false, "停用组不可纳入");
  const summary = quickRetouchSummary(existing);
  assert.deepEqual(summary.follow.sort(), ["light.under_eye", "texture.smooth"]);
  assert.ok(summary.kept.includes("tone.reduce_red") && summary.kept.includes("light.shine"));
  existing.blemishes.add("b:1");
  assert.deepEqual(quickRetouchSummary(existing).blemishes, ["b:1"]);
});

test("控制器：快速精修面板采用、丢回执查回、切人不采用与取消", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  let docState = {
    portrait: {
      version: 1,
      entries: [
        entry({
          entry_id: "e1", person_object_id: "p1", skin_object_id: "s1",
          texture: { smooth: 0 }, tone: { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 },
          light: { under_eye: 0, shine: 0, fine_light: 0 },
        }),
        entry({
          entry_id: "e2", person_object_id: "p2", skin_object_id: "s2",
          texture: { smooth: 0 }, tone: { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 },
          light: { under_eye: 0, shine: 0, fine_light: 0 },
        }),
      ],
    },
    refine: null,
  };
  let revision = 3;
  let applyAttempts = 0;
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_portrait_blemish_suggest") {
        return {
          entry_id: "e1", person_object_id: "p1", source_hex: "aa", revision, activation: 1,
          skin_object_id: "s1", skin_develop_prefix: "",
          candidates: [{ id: "b:1", x: 32.5, y: 32.5, radius: 5, score: 0.8 }],
        };
      }
      if (name === "prod_quick_retouch_apply") {
        applyAttempts += 1;
        if (applyAttempts === 1) throw new Error("回执丢失");
        return { requestId: req.req.requestId, activation: 1, revision, changed: true, document: docState };
      }
      if (name === "prod_quick_retouch_query") {
        revision += 1;
        docState = {
          ...docState,
          portrait: {
            version: 1,
            entries: [
              entry({
                entry_id: "e1", person_object_id: "p1", skin_object_id: "s1",
                texture: { smooth: 0.33 }, tone: { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 },
                light: { under_eye: 0, shine: 0, fine_light: 0 },
                blemish_repair_ids: [1],
              }),
              docState.portrait.entries[1],
            ],
          },
          sampled_repairs: { version: 1, items: [{ entry: "sampled", id: 1, enabled: true }] },
        };
        return {
          requestId: req.req.requestId, activation: 1, revision,
          entryId: "e1", changed: true, repairIds: [1], donorCoverIds: ["d1"],
        };
      }
      if (name === "prod_document") return docState;
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      doc: docState, document: docState,
      activationId: 1, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async (patches) => { calls.push(["applyPatches", patches]); }, readSampledItems: () => [],
    ensureGesture: async () => {}, finishGesture: async () => ({ status: "unchanged" }),
    cancelGesture: async () => { calls.push(["cancelGesture", {}]); },
    awaitSettleDecision: async () => null,
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  const params = () => nodes.get("pw-params");
  findById(params(), "pw-quick-open").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const panel = () => findById(params(), "pw-quick-panel");
  assert.ok(panel());
  // 已存在条目原值全零：默认全部保留；没有实际变化时不发起空预览手势。
  assert.match(findById(panel(), "pw-quick-summary").textContent, /保留原值/);
  assert.equal(calls.filter(([name]) => name === "applyPatches").length, 0, "全保留草稿不发起预览手势");
  const smoothCheck = panel().children.find((child) => child.dataset?.quickRow === "texture.smooth")?.children[0];
  assert.equal(smoothCheck.checked, false);
  assert.equal(smoothCheck.attrs["aria-label"], "纳入保纹理柔肤");
  smoothCheck.checked = true;
  smoothCheck.fire("change");
  const total = findById(panel(), "pw-quick-total");
  total.value = "50";
  total.fire("input");
  let actual = panel().children.find((child) => child.dataset?.quickRow === "texture.smooth")
    .children.find((child) => child.dataset?.quickActual === "texture.smooth");
  assert.equal(actual.textContent, "0.125");
  const candidate = panel().children.find((child) => child.dataset?.quickRow === "texture.smooth")
    .children.find((child) => child.dataset?.quickValue === "texture.smooth");
  candidate.value = "0.33";
  candidate.fire("change");
  assert.equal(actual.textContent, "0.330", "固定候选不受总强度影响");
  // 勾选一处祛瑕（初始未纳入）。
  const blemishBox = findById(panel(), "pw-quick-blemishes");
  const blemishCheck = blemishBox.children[0].children[0];
  assert.equal(blemishCheck.checked, false);
  blemishCheck.checked = true;
  blemishCheck.fire("change");
  assert.match(findById(panel(), "pw-quick-summary").textContent, /勾选祛瑕：1 处/);

  // 采用：丢回执后按原请求查回结算，不重复确认。
  findById(panel(), "pw-quick-apply").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  const applyCall = calls.find(([name]) => name === "prod_quick_retouch_apply");
  assert.equal(applyCall[1].req.smooth, 0.33);
  assert.equal(applyCall[1].req.reduceRed, 0, "线上字段为 camelCase");
  assert.equal(applyCall[1].req.underEye, 0);
  assert.equal(applyCall[1].req.shine, 0);
  assert.ok(!("reduce_red" in applyCall[1].req), "不得发送 snake_case 字段");
  assert.equal(applyCall[1].req.blemishes.length, 1);
  assert.ok(calls.some(([name]) => name === "prod_quick_retouch_query"));
  assert.equal(calls.filter(([name]) => name === "prod_quick_retouch_apply").length, 1, "不重复确认");
  assert.equal(docState.portrait.entries[0].texture.smooth, 0.33);
  assert.ok(!params().children.some((child) => child.id === "pw-quick-panel"), "采用后关闭草稿");

  // 切人后采用：不提交并提示草稿未采用。
  findById(params(), "pw-quick-open").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  nodes.get("pw-people").children[1].fire("click");
  const applyCount = calls.filter(([name]) => name === "prod_quick_retouch_apply").length;
  findById(params(), "pw-quick-apply")?.fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(calls.filter(([name]) => name === "prod_quick_retouch_apply").length, applyCount, "切人后不采用");
  assert.ok(!params().children.some((child) => child.id === "pw-quick-panel"));

  // 取消恢复原修订（取消草稿手势）。
  nodes.get("pw-people").children[0].fire("click");
  findById(params(), "pw-quick-open").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const beforeCancelRev = revision;
  findById(params(), "pw-quick-cancel").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name]) => name === "cancelGesture"), "取消走统一手势取消");
  assert.equal(revision, beforeCancelRev);
  assert.ok(!params().children.some((child) => child.id === "pw-quick-panel"));
});


test("控制器：五官/头发/妆容范围保护入口、缺范围禁用、启停复位与颜色", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  let docState = {
    portrait: {
      version: 1,
      entries: [entry({
        entry_id: "e1", person_object_id: "p1", skin_object_id: "s1",
        features: {
          version: 1, facial_enabled: true, hair_enabled: true, cosmetic_enabled: true,
          facial: {}, hair: {}, cosmetic: {},
        },
      })],
    },
    refine: null,
  };
  let revision = 5;
  let makeupConflict = false;
  let suggestUnreliable = false;
  const ensureItem = (features, label) => {
    const family = ["left_eye", "right_eye", "lips", "teeth"].includes(label) ? "facial"
      : label === "hair" ? "hair" : "cosmetic";
    if (!features[family]) features[family] = {};
    if (!features[family][label]) {
      features[family][label] = {
        item_id: `e1-${label}`, enabled: true, range_object_id: null, protection_object_id: null,
        params: family === "cosmetic" ? { color: [0.43, 0.16, 0.11], opacity: 0 } : {},
      };
    }
    return features[family][label];
  };
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_feature_suggest") {
        return {
          entry_id: "e1", person_object_id: "p1", source_hex: "aa", revision, activation: 1,
          candidates: [{
            label: "lips", x0: 10, y0: 20, x1: 26, y1: 40,
            reliability: suggestUnreliable ? 0.4 : 0.9,
            reason: suggestUnreliable ? "few_points" : "",
          }],
        };
      }
      if (name === "prod_feature_makeup_conflict") {
        return { entryId: "e1", label: req.req.label, oldPart: "lip", overlap: makeupConflict ? 0.8 : 0, conflict: makeupConflict };
      }
      if (name === "prod_feature_adopt_makeup") {
        revision += 1;
        docState = { ...docState, portrait: req.req.segment };
        return { revision, changed: true, document: docState };
      }
      if (name === "prod_feature_paint_range") {
        revision += 1;
        const features = docState.portrait.entries[0].features;
        const item = ensureItem(features, req.req.label);
        const erase = Boolean(req.req.strokes?.[0]?.erase);
        if (req.req.protection) {
          item.protection_object_id = erase ? null : "feat-prot-1";
        } else {
          item.range_object_id = "feat-range-1";
        }
        docState = { ...docState, portrait: { ...docState.portrait, entries: [...docState.portrait.entries] } };
        return { entryId: "e1", objectId: req.req.protection ? "feat-prot-1" : "feat-range-1", revision, changed: true, document: docState };
      }
      if (name === "prod_portrait_apply") {
        revision += 1;
        docState = { ...docState, portrait: req.req.segment };
        return { revision, changed: true, document: docState };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      doc: docState, document: docState,
      activationId: 1, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  workspace.setCategory("facial");
  const params = () => nodes.get("pw-params");
  const findDeep = (predicate) => {
    const stack = [...(params().children ?? [])];
    while (stack.length) {
      const node = stack.shift();
      if (predicate(node)) return node;
      stack.push(...(node.children ?? []));
    }
    return null;
  };
  const findRow = (key) => findDeep((node) => node.dataset?.param === key);
  // 缺范围：明确提示且参数禁用、尝试调节不提交。
  assert.match(findById(params(), "pw-feature-range-hint").textContent, /缺范围|尚未建立|无范围时参数禁用/);
  const whitenRow = findRow("portrait.facial.left_eye.whiten");
  assert.equal(whitenRow.children[1].children[0].disabled, true);
  const applyCount = () => calls.filter(([name]) => name === "prod_portrait_apply").length;
  const before = applyCount();
  whitenRow.children[1].children[0].value = "0.5";
  whitenRow.children[1].children[0].fire("change");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(applyCount(), before, "无范围时不得只调参数");

  // 切到嘴唇：识别候选→采用生成裁剪范围，参数解禁。
  findDeep((node) => node.dataset?.portraitPart === "lips").fire("click");
  assert.match(findById(params(), "pw-feature-range-hint").textContent, /缺范围|尚未建立|无范围时参数禁用/);
  // 闭嘴/侧脸等不可靠候选（如 reason=few_points）：采用禁用，改用手绘。
  suggestUnreliable = true;
  findById(params(), "pw-feature-suggest").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const unreliable = findById(params(), "pw-feature-candidates");
  assert.equal(unreliable.children[0].children.find((child) => child.dataset?.featureAdopt === "lips").disabled, true);
  suggestUnreliable = false;
  findById(params(), "pw-feature-suggest").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const candidates = findById(params(), "pw-feature-candidates");
  assert.ok(candidates);
  candidates.children[0].children.find((child) => child.dataset?.featureAdopt === "lips").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const paintCall = calls.find(([name]) => name === "prod_feature_paint_range");
  assert.equal(paintCall[1].req.label, "lips");
  assert.equal(paintCall[1].req.protection, false);
  assert.equal(docState.portrait.entries[0].features.facial.lips.range_object_id, "feat-range-1");
  assert.match(findById(params(), "pw-feature-range-hint").textContent, /范围已确认/);
  assert.equal(findRow("portrait.facial.lips.saturation").children[1].children[0].disabled, false);

  // 调一个字段后复位该部位。
  const satInput = findRow("portrait.facial.lips.saturation").children[1].children[0];
  satInput.value = "0.5";
  satInput.fire("change");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(docState.portrait.entries[0].features.facial.lips.params.saturation, 0.5);
  findById(params(), "pw-feature-reset").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(docState.portrait.entries[0].features.facial.lips.params.saturation, 0);

  // 画保护与擦保护：笔迹按保护/擦除提交。
  findById(params(), "pw-feature-protect").fire("click");
  assert.equal(workspace.paintRole(), "feature-protect");
  await workspace.commitPaintStroke({ erase: false, radius: 4, feather: 0.2, paths: [[{ x: 20, y: 30 }]] });
  const protectCall = calls.filter(([name]) => name === "prod_feature_paint_range").at(-1);
  assert.equal(protectCall[1].req.protection, true);
  assert.equal(protectCall[1].req.strokes[0].erase, false);
  assert.equal(docState.portrait.entries[0].features.facial.lips.protection_object_id, "feat-prot-1");
  findById(params(), "pw-feature-unprotect").fire("click");
  assert.equal(workspace.paintRole(), "feature-unprotect");
  await workspace.commitPaintStroke({ erase: false, radius: 4, feather: 0.2, paths: [[{ x: 20, y: 30 }]] });
  const eraseCall = calls.filter(([name]) => name === "prod_feature_paint_range").at(-1);
  assert.equal(eraseCall[1].req.protection, true);
  assert.equal(eraseCall[1].req.strokes[0].erase, true);
  assert.equal(docState.portrait.entries[0].features.facial.lips.protection_object_id, null);

  // 逐项停用/启用。
  findById(params(), "pw-feature-toggle").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(docState.portrait.entries[0].features.facial.lips.enabled, false);
  findById(params(), "pw-feature-toggle").fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(docState.portrait.entries[0].features.facial.lips.enabled, true);

  // 妆容：颜色选择与范围入口。
  workspace.setCategory("makeup");
  assert.match(findById(params(), "pw-feature-range-hint").textContent, /缺范围|尚未建立|无范围时参数禁用/);
  findById(params(), "pw-feature-paint").fire("click");
  assert.equal(workspace.paintRole(), "feature-range");
  await workspace.commitPaintStroke({ erase: false, radius: 5, feather: 0.2, paths: [[{ x: 30, y: 30 }]] });
  const makeupCall = calls.filter(([name]) => name === "prod_feature_paint_range").at(-1);
  assert.equal(makeupCall[1].req.label, "lipstick");
  const colorSelect = findById(params(), "pw-makeup-color");
  assert.equal(colorSelect.disabled, false);
  makeupConflict = true;
  colorSelect.value = "1";
  colorSelect.fire("change");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name]) => name === "prod_feature_adopt_makeup"), "旧唇色重叠时合并一步归零");
  assert.deepEqual(docState.portrait.entries[0].features.cosmetic.lipstick.params.color, [0.5, 0.12, 0.08]);
  makeupConflict = false;

  // 头发：范围入口同样可用。
  workspace.setCategory("hair");
  findById(params(), "pw-feature-paint").fire("click");
  await workspace.commitPaintStroke({ erase: false, radius: 6, feather: 0.2, paths: [[{ x: 32, y: 12 }]] });
  const hairCall = calls.filter(([name]) => name === "prod_feature_paint_range").at(-1);
  assert.equal(hairCall[1].req.label, "hair");
  assert.equal(docState.portrait.entries[0].features.hair.hair.range_object_id, "feat-range-1");
});

test("控制器：脸形/身形候选核对、手工标定、取消重标定、过渡与折叠保留旧编辑、保护与覆盖", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  const overlayTargets = [];
  let docState = {
    portrait: { version: 1, entries: [entry({ entry_id: "e1", person_object_id: "p1", skin_object_id: "s1" })] },
    refine: {
      version: 2,
      liquify: { enabled: true, strokes: [], restores: [], freeze: [], freeze_version: 0 },
      shaping: { enabled: true, entries: [] },
    },
  };
  let revision = 5;
  let calibrateFailure = null;
  let adjustReject = false;
  const ensureRefine = () => {
    if (!docState.refine) {
      docState.refine = {
        version: 2,
        liquify: { enabled: true, strokes: [], restores: [], freeze: [], freeze_version: 0 },
        shaping: { enabled: true, entries: [] },
      };
    }
    return docState.refine;
  };
  const findShapingPart = (entryId, partId) => docState.refine?.shaping?.entries
    .find((item) => item.entry_id === entryId)?.parts.find((part) => part.part_id === partId);
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, args) => {
      calls.push([name, args]);
      if (name === "prod_refine_suggest") {
        return {
          entryId: "", personObjectId: "p1", sourceHex: "aa", revision, activation: 1,
          candidates: [
            { label: "jaw", kind: "jaw", side: "center", x0: 12, y0: 18, x1: 28, y1: 30, reliability: 0.9, reason: "" },
            { label: "nose", kind: "nose", side: "center", x0: 16, y0: 20, x1: 24, y1: 28, reliability: 0.85, reason: "" },
            { label: "mouth", kind: "mouth", side: "center", x0: 0, y0: 0, x1: 0, y1: 0, reliability: 0, reason: "地标点不足，需手绘" },
            { label: "shoulder_left", kind: "shoulder", side: "left", x0: 0, y0: 0, x1: 0, y1: 0, reliability: 0, reason: "需要手绘标定（缺可靠关节观测）" },
          ],
        };
      }
      if (name === "prod_shaping_calibrate") {
        const req = args.req;
        if (calibrateFailure) {
          return { ok: false, revision, changed: false, ...calibrateFailure };
        }
        revision += 1;
        const refine = JSON.parse(JSON.stringify(ensureRefine()));
        let shapingEntry = refine.shaping.entries.find((item) => item.entry_id === req.entryId)
          ?? refine.shaping.entries.find((item) => item.person_object_id === req.personObjectId);
        if (!shapingEntry) {
          shapingEntry = { entry_id: "se1", person_object_id: req.personObjectId, enabled: true, parts: [] };
          refine.shaping.entries.push(shapingEntry);
        }
        const [sx, sy] = req.start;
        const [ex, ey] = req.end;
        const length = Math.hypot(ex - sx, ey - sy);
        const old = shapingEntry.parts.find((part) => part.part_id === req.partId);
        const kind = req.partId.startsWith("shoulder") ? "shoulder" : req.partId === "nose" ? "nose" : "jaw";
        const side = req.partId.endsWith("left") ? "left" : "center";
        const nextPart = {
          part_id: req.partId, kind, side,
          enabled: old ? old.enabled : true,
          geometry: {
            start: { x: sx, y: sy }, end: { x: ex, y: ey },
            center: { x: (sx + ex) / 2, y: (sy + ey) / 2 }, boundary: length / 2,
          },
          params: {
            amount: old?.params?.amount ?? 0, axis: [1, 0],
            inner: Math.max(1, length * 0.25), outer: Math.max(2, length * 0.8),
          },
          range_object_id: old?.range_object_id ?? "shape-support-1",
          protect_object_id: old?.protect_object_id ?? null,
          exclude_object_id: old?.exclude_object_id ?? null,
          restore: old?.restore ?? 0,
        };
        const previous = old ? JSON.parse(JSON.stringify(old)) : null;
        if (old) Object.assign(old, nextPart);
        else shapingEntry.parts.push(nextPart);
        docState = { ...docState, refine };
        const wirePart = {
          ...nextPart, entryId: shapingEntry.entry_id,
          inner: nextPart.params.inner, outer: nextPart.params.outer,
          fixedEnd: kind === "shoulder" ? [sx, sy] : null, calibrated: true,
        };
        return {
          ok: true, reason: "",
          hint: previous ? "已重标定；原位移量、恢复与保护保留，可撤销" : "已标定并生成支撑范围；可调位移量与保护",
          limit: null, revision, changed: true, entryId: shapingEntry.entry_id,
          part: wirePart,
          previous: previous ? { ...previous, entryId: shapingEntry.entry_id, inner: previous.params.inner, outer: previous.params.outer } : null,
          document: docState,
        };
      }
      if (name === "prod_shaping_adjust_preview") {
        const req = args.req;
        if (adjustReject) {
          return {
            action: {
              ok: false, reason: "fold_risk",
              hint: "该力度可能折叠或拉伸过度；当前边界与过渡下位移量约不超过 0.25，已保留原值",
              limit: 0.25, revision, changed: false,
            },
            segment: null,
          };
        }
        const refine = JSON.parse(JSON.stringify(ensureRefine()));
        const part = refine.shaping.entries.find((item) => item.entry_id === req.entryId)
          ?.parts.find((item) => item.part_id === req.partId);
        if (req.amount != null) part.params.amount = req.amount;
        if (req.restore != null) part.restore = req.restore;
        if (req.boundary != null) part.geometry.boundary = req.boundary;
        return {
          action: { ok: true, hint: "已核对部位参数", revision, changed: false, part },
          segment: refine,
        };
      }
      if (name === "prod_shaping_paint") {
        revision += 1;
        const req = args.req;
        const refine = JSON.parse(JSON.stringify(ensureRefine()));
        const part = refine.shaping.entries.find((item) => item.entry_id === req.entryId)
          ?.parts.find((item) => item.part_id === req.partId);
        const erase = Boolean(req.strokes?.[0]?.erase);
        const field = req.mode === "support" ? "range_object_id"
          : req.mode === "protect" ? "protect_object_id" : "exclude_object_id";
        part[field] = erase ? null : `shape-${req.mode}-1`;
        docState = { ...docState, refine };
        return {
          ok: true, hint: `${req.mode} 已更新`, revision, changed: true,
          objectId: `shape-${req.mode}-1`, document: docState,
        };
      }
      if (name === "prod_refine_set_part") {
        revision += 1;
        const req = args.req;
        const refine = JSON.parse(JSON.stringify(ensureRefine()));
        const part = refine.shaping.entries.find((item) => item.entry_id === req.entryId)
          ?.parts.find((item) => item.part_id === req.partId);
        part.enabled = req.enabled;
        docState = { ...docState, refine };
        return { revision, changed: true, document: docState };
      }
      if (name === "prod_refine_reset_part") {
        revision += 1;
        const req = args.req;
        const refine = JSON.parse(JSON.stringify(ensureRefine()));
        const part = refine.shaping.entries.find((item) => item.entry_id === req.entryId)
          ?.parts.find((item) => item.part_id === req.partId);
        part.params.amount = 0;
        part.restore = 0;
        docState = { ...docState, refine };
        return { revision, changed: true, document: docState };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      doc: docState, document: docState,
      activationId: 1, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      if (out.document) docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async (list, options) => {
      for (const patch of list) {
        if (patch.kind === "refine") {
          const refine = JSON.parse(patch.segmentJson);
          if (options?.commit) {
            revision += 1;
            docState = { ...docState, refine };
            return { status: "confirmed", revision, document: docState, renderGeneration: revision };
          }
          return { draft: { ...docState, refine } };
        }
      }
      return { status: "unchanged", revision, document: docState };
    },
    ensureGesture: async () => {},
    finishGesture: async () => ({ status: "unchanged", revision, document: docState }),
    cancelGesture: async () => {},
    readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
    setCoverageOverlay: (target) => { overlayTargets.push(target); },
    refreshCoverageOverlay: () => {},
  });
  workspace.setVisible(true);
  workspace.setCategory("faceShape");
  const params = () => nodes.get("pw-params");
  const findDeep = (predicate) => {
    const stack = [...(params().children ?? [])];
    while (stack.length) {
      const node = stack.shift();
      if (predicate(node)) return node;
      stack.push(...(node.children ?? []));
    }
    return null;
  };
  const byDataset = (key, value) => findDeep((node) => node.dataset?.[key] === value);
  const wait = () => new Promise((resolve) => setTimeout(resolve, 0));

  // 尚未建立形变条目：提示可按同一人物补建；候选可靠项可采、不可靠项转手工标定。
  assert.match(findById(params(), "pw-shape-hint").textContent, /尚未建立形变条目/);
  assert.ok(byDataset("shapeCalibrate", "jaw"));
  findById(params(), "pw-shape-suggest").fire("click");
  await wait();
  const candidates = findById(params(), "pw-shape-candidates");
  assert.ok(candidates, "候选列表应渲染");
  const mouthAdopt = findDeep((node) => node.dataset?.shapeAdopt === "mouth");
  assert.equal(mouthAdopt.textContent, "手工标定");
  mouthAdopt.fire("click");
  assert.equal(workspace.shapeCalibrationActive(), true);
  assert.match(findById(params(), "pw-shape-hint").textContent, /请点选/);
  // 点选起点后 Esc 取消重标定：不写文档，保留原标定。
  await workspace.pickShapeCalibrationAt({ x: 10, y: 20 });
  assert.deepEqual(workspace.shapeCalibrationStart(), { x: 10, y: 20 });
  assert.equal(workspace.handleEscape(), true);
  assert.equal(workspace.shapeCalibrationActive(), false);
  assert.equal(calls.filter(([name]) => name === "prod_shaping_calibrate").length, 0);

  // 手工标定下颌：两点提交服务，补建条目与支撑范围。
  byDataset("shapeCalibrate", "jaw").fire("click");
  await workspace.pickShapeCalibrationAt({ x: 12, y: 24 });
  await workspace.pickShapeCalibrationAt({ x: 28, y: 24 });
  const calibrateCall = calls.find(([name]) => name === "prod_shaping_calibrate");
  assert.equal(calibrateCall[1].req.partId, "jaw");
  assert.deepEqual(calibrateCall[1].req.start, [12, 24]);
  assert.deepEqual(calibrateCall[1].req.end, [28, 24]);
  assert.equal(docState.refine.shaping.entries[0].parts[0].part_id, "jaw");
  assert.equal(workspace.shapePartView().part_id, "jaw");
  assert.match(byDataset("shapeGeometry", "jaw").textContent, /边界/);

  // 采用可靠候选（鼻宽）：以候选矩形两端标定。
  findById(params(), "pw-shape-suggest").fire("click");
  await wait();
  const noseAdopt = findDeep((node) => node.dataset?.shapeAdopt === "nose");
  assert.equal(noseAdopt.textContent, "采用");
  noseAdopt.fire("click");
  await wait();
  const noseCall = calls.filter(([name]) => name === "prod_shaping_calibrate").at(-1);
  assert.equal(noseCall[1].req.partId, "nose");
  assert.deepEqual(noseCall[1].req.start, [16, 24]);
  assert.deepEqual(noseCall[1].req.end, [24, 24]);
  assert.ok(findShapingPart("se1", "nose"));

  // 过渡不足/折叠：服务拒绝时保留原值与旧标定。
  const beforeReject = JSON.parse(JSON.stringify(docState.refine.shaping.entries[0].parts[0]));
  calibrateFailure = { reason: "transition_insufficient", hint: "过渡空间不足：外半径与内半径至少相差 1.0 源像素" };
  findById(params(), "pw-shape-recalibrate-jaw").fire("click");
  await workspace.pickShapeCalibrationAt({ x: 14, y: 24 });
  await workspace.pickShapeCalibrationAt({ x: 26, y: 24 });
  assert.match(findById(params(), "pw-shape-hint").textContent, /过渡空间不足/);
  assert.deepEqual(docState.refine.shaping.entries[0].parts[0], beforeReject);
  calibrateFailure = null;
  findById(params(), "pw-shape-recalibrate-jaw").fire("click");
  await workspace.pickShapeCalibrationAt({ x: 14, y: 24 });
  await workspace.pickShapeCalibrationAt({ x: 26, y: 24 });
  assert.ok(findById(params(), "pw-shape-calibrate-diff"), "重标定后显示前后对照");
  const recalibrated = docState.refine.shaping.entries[0].parts[0];
  assert.equal(recalibrated.geometry.start.x, 14);

  // 调位移量：折叠风险拒绝保留原值并显示上限提示；正常值写入。
  adjustReject = true;
  const amountRow = findDeep((node) => node.dataset?.param === "portrait.shape.jaw");
  amountRow.children[1].children[0].value = "0.9";
  amountRow.children[1].children[0].fire("change");
  await wait();
  assert.equal(findShapingPart("se1", "jaw").params.amount, 0);
  assert.match(findById(params(), "pw-shape-hint").textContent, /折叠|0\.25/);
  adjustReject = false;
  const amountRow2 = findDeep((node) => node.dataset?.param === "portrait.shape.jaw");
  amountRow2.children[1].children[0].value = "0.4";
  amountRow2.children[1].children[0].fire("change");
  await wait();
  assert.equal(findShapingPart("se1", "jaw").params.amount, 0.4);

  // 恢复与边界调整。
  const restoreInput = findById(params(), "pw-shape-restore-jaw");
  restoreInput.value = "0.5";
  restoreInput.fire("change");
  await wait();
  assert.equal(findShapingPart("se1", "jaw").restore, 0.5);
  const boundaryInput = findById(params(), "pw-shape-boundary-jaw");
  boundaryInput.value = "7";
  boundaryInput.fire("change");
  await wait();
  assert.equal(findShapingPart("se1", "jaw").geometry.boundary, 7);

  // 保护/擦保护与排除：笔迹按模式提交并绑定到部位。
  findById(params(), "pw-shape-protect-jaw").fire("click");
  assert.equal(workspace.paintRole(), "shape-protect");
  await workspace.commitPaintStroke({ erase: false, radius: 4, feather: 0.2, paths: [[{ x: 20, y: 24 }]] });
  const protectCall = calls.filter(([name]) => name === "prod_shaping_paint").at(-1);
  assert.equal(protectCall[1].req.mode, "protect");
  assert.equal(protectCall[1].req.strokes[0].erase, false);
  assert.equal(findShapingPart("se1", "jaw").protect_object_id, "shape-protect-1");
  findById(params(), "pw-shape-unprotect-jaw").fire("click");
  await workspace.commitPaintStroke({ erase: false, radius: 4, feather: 0.2, paths: [[{ x: 20, y: 24 }]] });
  const unprotectCall = calls.filter(([name]) => name === "prod_shaping_paint").at(-1);
  assert.equal(unprotectCall[1].req.mode, "protect");
  assert.equal(unprotectCall[1].req.strokes[0].erase, true);
  findById(params(), "pw-shape-exclude-jaw").fire("click");
  await workspace.commitPaintStroke({ erase: false, radius: 3, feather: 0.2, paths: [[{ x: 22, y: 24 }]] });
  assert.equal(findShapingPart("se1", "jaw").exclude_object_id, "shape-exclude-1");

  // 覆盖查看：按所选部位与类型请求作用区视图。
  findById(params(), "pw-shape-select-jaw").fire("click");
  findById(params(), "pw-shape-overlay").fire("click");
  assert.deepEqual(overlayTargets.at(-1), { entryId: "se1", part: "jaw", shaping: true, kind: "action" });
  const kindSelect = findById(params(), "pw-shape-overlay-kind");
  kindSelect.value = "support";
  kindSelect.fire("change");
  assert.deepEqual(overlayTargets.at(-1), { entryId: "se1", part: "jaw", shaping: true, kind: "support" });
  findById(params(), "pw-shape-overlay").fire("click");
  assert.equal(overlayTargets.at(-1), null);

  // 停用/启用与复位保留标定与保护。
  findById(params(), "pw-shape-toggle-jaw").fire("click");
  await wait();
  assert.equal(findShapingPart("se1", "jaw").enabled, false);
  findById(params(), "pw-shape-toggle-jaw").fire("click");
  await wait();
  assert.equal(findShapingPart("se1", "jaw").enabled, true);
  findById(params(), "pw-shape-reset-jaw").fire("click");
  await wait();
  assert.equal(findShapingPart("se1", "jaw").params.amount, 0);
  assert.equal(findShapingPart("se1", "jaw").restore, 0);
  assert.ok(findShapingPart("se1", "jaw").geometry);
  assert.equal(findShapingPart("se1", "jaw").exclude_object_id, "shape-exclude-1");

  // 身形：肩部显示固定端（起点位移为 0）并可手工标定。
  workspace.setCategory("bodyShape");
  byDataset("shapeCalibrate", "shoulder_left").fire("click");
  await workspace.pickShapeCalibrationAt({ x: 14, y: 24 });
  await workspace.pickShapeCalibrationAt({ x: 26, y: 24 });
  const shoulderCall = calls.filter(([name]) => name === "prod_shaping_calibrate").at(-1);
  assert.equal(shoulderCall[1].req.partId, "shoulder_left");
  assert.match(byDataset("shapeGeometry", "shoulder_left").textContent, /固定端.*位移为 0/);
  assert.equal(workspace.shapePartView().kind, "shoulder");
});

test("控制器：多人共同调整标量、混合、显式绝对值、缺范围/停用/冲突重试与回单人", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  const makePerson = (id, person, smooth, even, coolWarm, shine) => entry({
    entry_id: id, person_object_id: person, skin_object_id: `skin-${id}`,
    texture_enabled: true, tone_enabled: true, light_enabled: true,
    texture: { smooth }, tone: { even, reduce_red: 0, cool_warm: coolWarm, neck: 0 },
    light: { under_eye: 0, shine, fine_light: 0 },
  });
  let docState = {
    portrait: {
      version: 1,
      entries: [
        makePerson("e1", "p1", 0.2, 0.1, 0.4, 0.3),
        makePerson("e2", "p2", 0.6, 0.5, -0.2, 0.7),
        makePerson("e3", "p3", 0.4, 0.2, 0.0, 0.1),
      ],
    },
    refine: null,
  };
  let revision = 1;
  let rejectOnce = false;
  let staleOnce = false;
  const readValue = (entry, group, field) => Number(entry?.[group]?.[field] ?? 0);
  const sharedTargets = (req) => req.entryIds.map((entryId) => {
    const entry = docState.portrait.entries.find((item) => item.entry_id === entryId);
    if (!entry) return { entryId, eligible: false, reason: "missing_entry", value: 0 };
    const value = readValue(entry, req.group, req.field);
    const reason = entry.enabled === false ? "entry_disabled"
      : entry[`${req.group}_enabled`] === false ? "group_disabled"
        : !entry.skin_object_id ? "missing_range" : "";
    return { entryId, eligible: !reason, reason, value };
  });
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, args) => {
      calls.push([name, args]);
      if (name === "prod_portrait_shared_adjust") {
        const req = args.req;
        if (staleOnce) {
          staleOnce = false;
          revision += 1;
          throw new Error("service.stale.portrait.shared_revision");
        }
        const targets = sharedTargets(req);
        if (rejectOnce) {
          rejectOnce = false;
          return {
            ok: false, reason: "ineligible",
            hint: "部分目标缺皮肤范围或对应组已停用；请调整选择或先补齐条件，未写入任何人物",
            revision, changed: false, group: req.group, field: req.field, value: req.value,
            targets: [{ entryId: req.entryIds[1], eligible: false, reason: "missing_range", value: 0 }],
          };
        }
        if (targets.some((target) => !target.eligible)) {
          return {
            ok: false, reason: "ineligible",
            hint: "部分目标缺皮肤范围或对应组已停用；请调整选择或先补齐条件，未写入任何人物",
            revision, changed: false, group: req.group, field: req.field, value: req.value, targets,
          };
        }
        revision += 1;
        const next = JSON.parse(JSON.stringify(docState.portrait));
        for (const entryId of req.entryIds) {
          const entry = next.entries.find((item) => item.entry_id === entryId);
          entry[req.group][req.field] = req.value;
        }
        docState = { ...docState, portrait: next };
        return {
          ok: true, reason: "", hint: `已共同调整 ${req.entryIds.length} 人；可整步撤销`,
          revision, changed: true, group: req.group, field: req.field, value: req.value,
          targets, document: docState,
        };
      }
      if (name === "prod_portrait_apply") {
        revision += 1;
        docState = { ...docState, portrait: args.req.segment };
        return { revision, changed: true, document: docState };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      activationId: 1, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      if (out.document) docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: () => {}, readObserve: () => "",
  });
  workspace.setVisible(true);
  workspace.setCategory("texture");
  const params = () => nodes.get("pw-params");
  const findDeep = (predicate) => {
    const stack = [...(params().children ?? [])];
    while (stack.length) {
      const node = stack.shift();
      if (predicate(node)) return node;
      stack.push(...(node.children ?? []));
    }
    return null;
  };
  const findRow = (key) => findDeep((node) => node.dataset?.param === key);
  const wait = () => new Promise((resolve) => setTimeout(resolve, 0));

  // 进入多选并勾选两人：不同原值显示「混合」，显式改值以同一绝对值写入。
  nodes.get("pw-people-multi").fire("click");
  nodes.get("pw-people").children[1].fire("click");
  assert.match(findById(params(), "pw-shared-summary").textContent, /共同调整 2 人/);
  const smoothRow = () => findRow("portrait.texture.smooth");
  assert.equal(smoothRow().dataset.mixed, "1");
  assert.equal(smoothRow().children[1].children[1].textContent, "混合");
  assert.equal(smoothRow().children[1].children[0].disabled, false);
  smoothRow().children[1].children[0].value = "0.45";
  smoothRow().children[1].children[0].fire("change");
  await wait();
  let sharedCall = calls.filter(([name]) => name === "prod_portrait_shared_adjust").at(-1);
  assert.deepEqual(sharedCall[1].req.entryIds, ["e1", "e2"]);
  assert.equal(sharedCall[1].req.group, "texture");
  assert.equal(sharedCall[1].req.field, "smooth");
  assert.equal(sharedCall[1].req.value, 0.45);
  assert.equal(docState.portrait.entries[0].texture.smooth, 0.45);
  assert.equal(docState.portrait.entries[1].texture.smooth, 0.45);
  assert.equal(docState.portrait.entries[2].texture.smooth, 0.4, "未选第三人保持原值");
  assert.notEqual(smoothRow().dataset.mixed, "1");
  assert.equal(smoothRow().children[1].children[1].textContent, "0.45");

  // 肤色类别：三人不同值显示混合；改一个字段只写该字段，其余字段保留。
  nodes.get("pw-people").children[2].fire("click");
  workspace.setCategory("tone");
  const coolRow = () => findRow("portrait.tone.cool_warm");
  assert.equal(coolRow().dataset.mixed, "1");
  assert.equal(coolRow().children[1].children[1].textContent, "混合");
  coolRow().children[1].children[0].value = "0.3";
  coolRow().children[1].children[0].fire("change");
  await wait();
  assert.deepEqual(docState.portrait.entries.map((item) => item.tone.cool_warm), [0.3, 0.3, 0.3]);
  const evenRow = () => findRow("portrait.tone.even");
  assert.equal(evenRow().dataset.mixed, "1");
  assert.deepEqual(docState.portrait.entries.map((item) => item.tone.even), [0.1, 0.5, 0.2]);

  // 缺范围/停用组：就地列出原因并禁用该字段行，不悄悄跳过成员。
  docState = {
    ...docState,
    portrait: {
      ...docState.portrait,
      entries: docState.portrait.entries.map((item) => item.entry_id === "e2"
        ? { ...item, tone_enabled: false }
        : item.entry_id === "e3" ? { ...item, skin_object_id: null } : item),
    },
  };
  workspace.syncFromDocument();
  const targetsText = findById(params(), "pw-shared-targets").children.map((row) => row.textContent).join("|");
  assert.match(targetsText, /肤色组已停用/);
  assert.match(targetsText, /缺皮肤范围/);
  const disabledEven = findRow("portrait.tone.even");
  assert.equal(disabledEven.children[1].children[0].disabled, true);
  assert.match(disabledEven.title, /肤色组已停用/);
  assert.match(disabledEven.title, /缺皮肤范围/);

  // 服务复核失败：保留原值并显示服务逐人原因；修复后重试成功。
  docState = {
    ...docState,
    portrait: {
      ...docState.portrait,
      entries: docState.portrait.entries.map((item) => ({
        ...item,
        tone_enabled: true,
        skin_object_id: `skin-${item.entry_id}`,
      })),
    },
  };
  workspace.syncFromDocument();
  rejectOnce = true;
  const beforeReject = JSON.parse(JSON.stringify(docState.portrait));
  coolRow().children[1].children[0].value = "0.6";
  coolRow().children[1].children[0].fire("change");
  await wait();
  assert.deepEqual(docState.portrait, beforeReject, "服务拒绝时不得部分写入");
  assert.match(findById(params(), "pw-shared-hint").textContent, /未写入任何人物/);
  assert.match(findById(params(), "pw-shared-service-issues").textContent, /缺皮肤范围/);
  coolRow().children[1].children[0].value = "0.6";
  coolRow().children[1].children[0].fire("change");
  await wait();
  assert.deepEqual(docState.portrait.entries.map((item) => item.tone.cool_warm), [0.6, 0.6, 0.6]);

  // 修订冲突：保留原值并提示重试；下一次按新基线成功。
  staleOnce = true;
  const beforeStale = JSON.parse(JSON.stringify(docState.portrait));
  evenRow().children[1].children[0].value = "0.33";
  evenRow().children[1].children[0].fire("change");
  await wait();
  assert.deepEqual(docState.portrait, beforeStale, "修订冲突不得写入");
  assert.match(findById(params(), "pw-shared-hint").textContent, /修订已变化.*重试/);
  const retryRevision = revision;
  evenRow().children[1].children[0].value = "0.33";
  evenRow().children[1].children[0].fire("change");
  await wait();
  sharedCall = calls.filter(([name]) => name === "prod_portrait_shared_adjust").at(-1);
  assert.equal(sharedCall[1].req.revision, retryRevision, "重试使用刷新后的共同基线");
  assert.deepEqual(docState.portrait.entries.map((item) => item.tone.even), [0.33, 0.33, 0.33]);

  // 其他类别多人时提示仅支持肤质/肤色/光影，避免误改单人目标。
  workspace.setCategory("facial");
  assert.match(findById(params(), "pw-shared-notice").textContent, /仅支持肤质、肤色和光影标量/);
  workspace.setCategory("tone");

  // 退出多选回到单人：显示所选人自己的值，可继续独立修改且不影响另一人。
  nodes.get("pw-people-multi").fire("click");
  const singleEven = findRow("portrait.tone.even");
  assert.equal(singleEven.children[1].children[0].value, "0.33");
  singleEven.children[1].children[0].value = "0.9";
  singleEven.children[1].children[0].fire("change");
  await wait();
  const applyCall = calls.filter(([name]) => name === "prod_portrait_apply").at(-1);
  assert.ok(applyCall, "回到单人后走单人提交");
  assert.deepEqual(docState.portrait.entries.map((item) => item.tone.even), [0.33, 0.33, 0.9]);
});

test("控制器：单项字段/当前人物/修复/部位对照的观察身份、改选换版本与退出恢复", async () => {
  const { doc, nodes } = makeDoc();
  const calls = [];
  let docState = {
    portrait: {
      version: 1,
      entries: [
        entry({
          entry_id: "e1", person_object_id: "p1", skin_object_id: "s1",
          blemish_repair_ids: [7, 8],
          tone: { even: 0.4, reduce_red: 0, cool_warm: 0.8, neck: 0 },
        }),
        entry({
          entry_id: "e2", person_object_id: "p2", skin_object_id: "s2",
          tone: { even: 0.2, reduce_red: 0, cool_warm: -0.4, neck: 0 },
        }),
      ],
    },
    refine: {
      version: 2,
      liquify: { enabled: true, strokes: [], restores: [], freeze: [], freeze_version: 0 },
      shaping: {
        enabled: true,
        entries: [
          {
            entry_id: "se1", person_object_id: "p1", enabled: true,
            parts: [
              { part_id: "jaw", kind: "jaw", side: "center", enabled: true },
              { part_id: "mouth", kind: "mouth", side: "center", enabled: true },
            ],
          },
          {
            entry_id: "se2", person_object_id: "p2", enabled: true,
            parts: [{ part_id: "jaw", kind: "jaw", side: "center", enabled: true }],
          },
        ],
      },
    },
    sampled_repairs: {
      version: 1,
      items: [
        { entry: "sampled", id: 7, enabled: true, target_anchor: { x: 16, y: 24 } },
        { entry: "sampled", id: 8, enabled: true, target_anchor: { x: 18, y: 26 } },
      ],
    },
  };
  let revision = 5;
  let activationId = 1;
  let observe = "";
  const observeLog = [];
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, args) => {
      calls.push([name, args]);
      if (name === "prod_portrait_apply") {
        revision += 1;
        return { revision, changed: true, document: docState };
      }
      return {};
    },
    readContext: () => ({
      portraitSegment: docState.portrait, refineSegment: docState.refine,
      doc: docState, document: docState,
      activationId, revision, sourceHex: "aa", compare: false,
    }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: (out) => {
      if (out.revision < revision) return false;
      revision = out.revision;
      if (out.document) docState = out.document;
      return true;
    },
    requestPreview: () => {}, refreshStatus: () => {}, drawOverlay: () => {},
    applyPatches: async () => {}, readSampledItems: () => [],
    setObserve: (value) => { observe = value; observeLog.push(value); },
    readObserve: () => observe,
    setWholeCompare: async () => {},
  });
  // 精确单项/部位/修复观察字符串（不传选项时保持旧口径兼容）。
  assert.equal(portraitItemObserve("tone", "e1", { fieldKey: "tone.cool_warm" }), "portrait:field@e1:tone.cool_warm");
  assert.equal(portraitItemObserve("facial", "e1", { fieldKey: "facial.left_eye.whiten" }), "portrait:field@e1:facial.left_eye.whiten");
  assert.equal(portraitItemObserve("faceShape", "e1", { shapingEntryId: "se1", partId: "jaw" }), "refine:part@se1:jaw");
  assert.equal(portraitItemObserve("blemish", "e1", { repairId: 7 }), "repair:item@7");
  assert.equal(portraitPersonObserve("e1"), "portrait:all@e1");

  workspace.setVisible(true);
  workspace.setCategory("tone");
  const params = () => nodes.get("pw-params");
  const findDeep = (predicate) => {
    const stack = [...(params().children ?? [])];
    while (stack.length) {
      const node = stack.shift();
      if (predicate(node)) return node;
      stack.push(...(node.children ?? []));
    }
    return null;
  };
  const findRow = (key) => findDeep((node) => node.dataset?.param === key);
  const people = () => nodes.get("pw-people");
  const wait = () => new Promise((resolve) => setTimeout(resolve, 0));

  // 选中冷暖参数后开启单项对照：观察固定到该人该字段。
  const coolRow = findRow("portrait.tone.cool_warm");
  coolRow.children[1].children[0].value = "0.8";
  coolRow.children[1].children[0].fire("change");
  await wait();
  const applyBeforeCompare = calls.filter(([name]) => name === "prod_portrait_apply").length;
  const revisionBeforeCompare = revision;
  nodes.get("pw-compare-item").fire("click");
  assert.equal(observe, "portrait:field@e1:tone.cool_warm");
  assert.equal(nodes.get("pw-compare-item").dataset.active, "1");

  // 等待中改选：观察目标更新到新人，不写文档也不记历史。
  people().children[1].fire("click");
  assert.equal(observe, "portrait:field@e2:tone.cool_warm");
  assert.equal(revision, revisionBeforeCompare);
  assert.equal(calls.filter(([name]) => name === "prod_portrait_apply").length, applyBeforeCompare);

  // 退出对照：观察清空、按钮复位，历史与修订不变。
  nodes.get("pw-compare-item").fire("click");
  assert.equal(observe, "");
  assert.equal(nodes.get("pw-compare-item").dataset.active, "0");
  assert.equal(revision, revisionBeforeCompare);

  // 当前人物对照：切人更新目标，切类别保留，退出清空。
  people().children[0].fire("click");
  nodes.get("pw-compare-person").fire("click");
  assert.equal(observe, "portrait:all@e1");
  assert.equal(nodes.get("pw-compare-person").dataset.active, "1");
  workspace.setCategory("facial");
  assert.equal(observe, "portrait:all@e1");
  people().children[1].fire("click");
  assert.equal(observe, "portrait:all@e2");
  nodes.get("pw-compare-person").fire("click");
  assert.equal(observe, "");

  // 部位对照：选择部位后只旁路该部位；切人更新到该人的形变条目。
  people().children[0].fire("click");
  workspace.setCategory("faceShape");
  findById(params(), "pw-shape-select-jaw").fire("click");
  nodes.get("pw-compare-item").fire("click");
  assert.equal(observe, "refine:part@se1:jaw");
  people().children[1].fire("click");
  assert.equal(observe, "refine:part@se2:jaw");
  nodes.get("pw-compare-item").fire("click");
  assert.equal(observe, "");

  // 修复对照：默认选首处归属祛瑕，点选第二处修复后观察身份随之更新。
  people().children[0].fire("click");
  workspace.setCategory("blemish");
  nodes.get("pw-compare-item").fire("click");
  assert.equal(observe, "repair:item@7");
  const row8 = findDeep((node) => node.dataset?.repairId === "8");
  row8.fire("click");
  assert.equal(observe, "repair:item@8");
  nodes.get("pw-compare-item").fire("click");
  assert.equal(observe, "");

  // 换版本（激活变化）：对照退出、观察清空，不产生任何编辑。
  workspace.setCategory("tone");
  nodes.get("pw-compare-person").fire("click");
  assert.equal(observe, "portrait:all@e1");
  activationId = 2;
  workspace.syncFromDocument();
  assert.equal(observe, "");
  assert.equal(calls.filter(([name]) => name === "prod_portrait_apply").length, applyBeforeCompare);
  assert.ok(observeLog.includes(""), "退出与换版本均清空观察");
});

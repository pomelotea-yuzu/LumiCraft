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
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_portrait_gesture_begin") return { session: 1, gesture: 5 };
      if (name === "prod_portrait_gesture_draft") { lastDraft = req.req.segment; return {}; }
      if (name === "prod_portrait_gesture_commit") {
        revision += 1;
        docState = { ...docState, portrait: lastDraft };
        return { revision, changed: true, document: docState };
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
    requestPreview: () => { previews += 1; },
    refreshStatus: () => {},
    drawOverlay: () => {},
    applyPatches: async () => {},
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
  assert.ok(calls.some(([name]) => name === "prod_portrait_gesture_begin"));
  assert.ok(calls.some(([name]) => name === "prod_portrait_gesture_draft"));
  assert.equal(revision, 2, "拖动中不推进修订");
  input.fire("change");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([name]) => name === "prod_portrait_gesture_commit"));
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
  // 肤色类别包含组控件行 + 4 项肤色 + 3 项光影参数。
  workspace.setCategory("tone");
  assert.equal(nodes.get("pw-params").children.length, 8);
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

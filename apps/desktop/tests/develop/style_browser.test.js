import test from "node:test";
import assert from "node:assert/strict";
import {
  ALL_CATEGORY,
  applyMessage,
  ackMatches,
  createThumbScheduler,
  filterPresets,
  needsBrowse,
  presetCategories,
  quickPresets,
  selectionForTrial,
  THUMB_MAX_OBJECTS,
  THUMB_MAX_PENDING,
} from "../../src/develop/style_browser.js";

const entries = [
  { id: "1", name: "暖调", usable: true, categories: ["基础与光调"], keys: ["exposure.ev"] },
  { id: "2", name: "晴空", usable: true, categories: ["反差与浓淡"], keys: ["tone.contrast"] },
  { id: "3", name: "坏档", usable: false, reason: "service.preset.corrupt", categories: [], keys: [] },
];

test("目录按名称与真实分类取交集，坏项不冒充可用", () => {
  assert.deepEqual(filterPresets(entries, "  暖 ", ALL_CATEGORY).map((e) => e.id), ["1"]);
  assert.deepEqual(filterPresets(entries, "", "反差与浓淡").map((e) => e.id), ["2"]);
  assert.equal(usableCountFor(entries), 2);
  assert.deepEqual(presetCategories(entries.filter((e) => e.usable)), [ALL_CATEGORY, "反差与浓淡", "基础与光调"]);
  assert.deepEqual(quickPresets(entries).map((e) => e.id), ["1", "2"]);
  assert.equal(needsBrowse([...Array(6)].map((_, i) => ({ id: String(i), usable: true }))), false);
  assert.equal(needsBrowse([...Array(7)].map((_, i) => ({ id: String(i), usable: true }))), true);
});

function usableCountFor(list) {
  return list.filter((entry) => entry.usable).length;
}

test("空选不隐式试全部，选回被去掉的键仍保留预设顺序", () => {
  const all = ["exposure.ev", "tone.contrast"];
  assert.deepEqual(selectionForTrial(all, [], "selected"), []);
  assert.deepEqual(selectionForTrial(all, all, "all"), all);
  assert.deepEqual(selectionForTrial(all, ["tone.contrast"]), ["tone.contrast"]);
});

test("迟到回执按意图与上下文拒绝", () => {
  const ticket = { intent: 3 };
  const context = { activationId: 8, editContext: 11, baseRevision: 2 };
  assert.equal(ackMatches({ intent: 3, ...context }, ticket, context), true);
  assert.equal(ackMatches({ intent: 2, ...context }, ticket, context), false);
  assert.equal(ackMatches({ intent: 3, ...context, activationId: 9 }, ticket, context), false);
});

test("应用回执不把确认说成已保存", () => {
  assert.equal(applyMessage({ changed: false }), "与当前编辑相同，未新增修订");
  assert.match(applyMessage({ changed: true, revision: 4, saveState: { state: "pending" } }), /正在保存/);
  assert.match(applyMessage({ changed: true, revision: 4, saveState: { state: "failed" } }), /保存失败/);
});

test("缩略图单工作位、16 待办与旧代次归还不越界", async () => {
  const released = [];
  const payloads = [];
  const scheduler = createThumbScheduler({
    release: (token) => released.push(token),
    onImage: (image) => payloads.push(image),
    isCurrent: (requestGeneration, generation) => requestGeneration === generation,
    invoke: async (_command, { req }) => {
      await new Promise((resolve) => setTimeout(resolve, 1));
      return { token: Number(req.presetId), patchId: req.patchId, pngBase64: "YWJj", bytes: 3 };
    },
  });
  scheduler.open(1);
  const many = [...Array(20)].map((_, i) => ({
    id: String(i + 1),
    patchId: `p${i + 1}`,
    usable: true,
  }));
  let accepted = 0;
  for (const entry of many) if (scheduler.enqueue(entry)) accepted += 1;
  assert.equal(accepted, THUMB_MAX_PENDING + 1, "最多 16 待办 + 1 在途");
  assert.equal(scheduler.enqueue(many[0]), false, "同一项不重复排队");
  assert.equal(scheduler.stats().pending <= THUMB_MAX_PENDING, true);
  assert.equal(scheduler.stats().active <= 1, true);
  await flush();
  assert.equal(scheduler.stats().objects <= THUMB_MAX_OBJECTS, true);
  const before = scheduler.stats().objects;
  scheduler.open(2);
  assert.equal(scheduler.stats().objects, 0, "重开先归还全部界面对象");
  assert.equal(released.length >= before, true);
  const lateReleased = [];
  const lateShown = [];
  const lateScheduler = createThumbScheduler({
    release: (token) => lateReleased.push(token),
    onImage: (image) => lateShown.push(image),
    isCurrent: (requestGeneration, generation) => requestGeneration === generation,
    invoke: async () => {
      await new Promise((resolve) => setTimeout(resolve, 6));
      return { token: 999, patchId: "p1", pngBase64: "YWJj", bytes: 3 };
    },
  });
  lateScheduler.open(1);
  lateScheduler.enqueue({ id: "late", patchId: "p1", usable: true });
  lateScheduler.open(2);
  await flush();
  assert.deepEqual(lateReleased, [999], "失效的在途载荷明确归还");
  assert.equal(lateShown.length, 0, "旧回包不复活");
});

test("过期载荷按实际字节与指纹拒绝，并归还租约", async () => {
  const released = [];
  const scheduler = createThumbScheduler({
    release: (token) => released.push(token),
    onImage: () => assert.fail("不应accept"),
    isCurrent: () => true,
    invoke: async () => ({ token: 7, patchId: "other", pngBase64: "YWJj", bytes: 3 }),
  });
  scheduler.open(1);
  scheduler.enqueue({ id: "a", patchId: "expected", usable: true });
  await flush();
  assert.deepEqual(released, [7]);
});

async function flush() {
  for (let i = 0; i < 60; i += 1) {
    await new Promise((resolve) => setTimeout(resolve, 1));
  }
}

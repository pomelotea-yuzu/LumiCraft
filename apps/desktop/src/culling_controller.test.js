import test from "node:test";
import assert from "node:assert/strict";
import {
  adoptAuthorized,
  adoptPage,
  adoptStart,
  adoptStatus,
  allocateIntent,
  beginView,
  checkedClean,
  createCullingState,
  hideSuggestions,
  markStarted,
  markStopped,
  reasonFor,
} from "./culling_controller.js";

const startFlow = () => {
  let s = createCullingState();
  const a = allocateIntent(s);
  s = a.state;
  s = markStarted(s, a.intent);
  s = adoptStart(s, a.intent, { runId: 7, intent: a.intent });
  return { s, intent: a.intent };
};

test("C28-02 意图回票前可停，旧 Start 晚到不推进", () => {
  let s = createCullingState();
  const a = allocateIntent(s);
  s = a.state;
  s = markStarted(s, a.intent);
  s = markStopped(s, a.intent);
  // 旧回票按原意图被拒，不产生 run。
  const after = adoptStart(s, a.intent, { runId: 1, intent: a.intent });
  assert.equal(after.runId, null);
  // 新意图可启动。
  const b = allocateIntent(after);
  const s2 = adoptStart(markStarted(b.state, b.intent), b.intent, { runId: 2, intent: b.intent });
  assert.equal(s2.runId, 2);
  // 旧 run 的状态不覆盖新状态。
  assert.equal(adoptStatus(s2, { runId: 1, phase: "settled" }).runId, 2);
});

test("C28-02 普通状态不打开投影门，复验绑定版本才展示", () => {
  const { s } = startFlow();
  const polled = adoptStatus(s, { runId: 7, phase: "settled", resultRevision: 3, hasResult: true });
  const page = {
    runId: 7, viewEpoch: 1, resultRevision: 3, pageToken: 10,
    items: [{ photoId: "a", suggestions: [], states: [["all", "completed"]] }],
  };
  // 没有 beginView + authorize，取页不接纳。
  assert.deepEqual(adoptPage(polled, page).suggestions, {});

  let v = beginView(polled);
  assert.equal(v.view.viewEpoch, 1);
  let ok = adoptAuthorized(v, { authorized: true, resultRevision: 3 });
  let shown = adoptPage(ok, page);
  assert.ok(shown.suggestions.a);
  // 失活后再显示分配新 epoch，同一页（旧 epoch）不得回填。
  let hidden = hideSuggestions(shown);
  let v2 = beginView(hidden);
  assert.equal(v2.view.viewEpoch, 2);
  const ok2 = adoptAuthorized(v2, { authorized: true, resultRevision: 3 });
  assert.deepEqual(adoptPage(ok2, page).suggestions, shown.suggestions, "相同建议集合，但按新 epoch 接纳");
  assert.equal(adoptPage(ok2, { ...page, viewEpoch: 1, pageToken: 11 }).pageToken, null);
});

test("C28-02 同名对端用稳定序号，筛选隐藏时提示且不改筛选", () => {
  const group = {
    entries: [
      { photoId: "a", name: "IMG_0001.JPG", starred: true },
      { photoId: "b", name: "IMG_0001.JPG", starred: false },
    ],
  };
  const item = {
    suggestions: [{ kind: "similar", reason: "group_pair_low_distance", counterpart: "b" }],
    states: [["all", "completed"]],
  };
  const all = reasonFor(item, group, "all");
  assert.match(all.text, /#2/);
  assert.equal(all.hiddenHint, false);
  const starred = reasonFor(item, group, "starred");
  assert.equal(starred.hiddenHint, true);
  assert.match(starred.text, /切回「全部」/);
});

test("C28-03 只有完成且无建议才称未发现，未判/失败不算通过", () => {
  assert.equal(checkedClean({ suggestions: [], states: [["all", "completed"]] }, "blur"), true);
  assert.equal(
    checkedClean({ suggestions: [], states: [["blur", "undecidable"], ["all", "completed"]] }, "blur"),
    false,
  );
  assert.equal(
    checkedClean({ suggestions: [], states: [["blur", "failed"]] }, "blur"),
    false,
  );
  assert.equal(
    checkedClean(
      { suggestions: [{ kind: "maybe_blurry", reason: "x" }], states: [["all", "completed"]] },
      "blur",
    ),
    false,
  );
});

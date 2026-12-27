// V4-14/14 · 参考匹配独立候选：逐项试用/强度、临时对照、取消、失效与一步采用。
import assert from "node:assert/strict";
import test from "node:test";
import { createMatchCandidate } from "../../src/develop/match_candidate.js";

const ANALYSIS = {
  interpretation: 2,
  luminance: {
    spec: { component: { enabled: true, strength_percent: 100 }, range: { mask_id: "sky" }, protection: 1000 },
    points: [
      { input: 200, output: 260 }, { input: 500, output: 540 }, { input: 800, output: 820 },
    ],
  },
  hue: {
    spec: { component: { enabled: true, strength_percent: 100 }, range: { mask_id: "" }, protection: 1000 },
    shadow: { center: 210, weight: 500 }, mid: { center: 210, weight: 700 }, high: { center: 210, weight: 500 },
  },
  saturation: {
    spec: { component: { enabled: true, strength_percent: 100 }, range: { mask_id: "" }, protection: 800 },
    gain: 1250,
  },
};

function harness() {
  let base = { revision: 5, segment: null, referenceId: 17 };
  let draft = null;
  const calls = [];
  let failPreview = false;
  const candidate = createMatchCandidate({
    readBaseline: () => base,
    previewDraft: async (seg) => {
      calls.push("preview");
      if (failPreview) throw new Error("preview.failed");
      draft = seg;
    },
    commitDraft: async () => {
      calls.push("commit");
      base = { ...base, revision: base.revision + 1, segment: draft };
      draft = null;
    },
    cancelDraft: async () => { calls.push("cancel"); draft = null; },
    status() {},
  });
  return {
    candidate, calls,
    get base() { return base; },
    get draft() { return draft; },
    setPreviewFail(v) { failPreview = v; },
    bumpRevision() { base = { ...base, revision: base.revision + 1 }; },
    changeReference() { base = { ...base, referenceId: base.referenceId + 1 }; },
  };
}

test("逐项勾选与强度调整，试用不写历史，采用保留未选项与既有范围", async () => {
  const h = harness();
  h.candidate.start(ANALYSIS);
  h.candidate.setSelected("hue", false);
  h.candidate.setSelected("saturation", false);
  assert.equal(await h.candidate.preview(), true);
  assert.deepEqual(h.calls, ["preview"], "试用不写历史");
  assert.equal(h.candidate.canAdopt, true);
  assert.equal(h.draft.color.reference_match.hue ?? null, null);
  assert.deepEqual(h.draft.color.reference_match.luminance.spec.range, { mask_id: "sky" });

  h.candidate.setStrength("luminance", 0);
  assert.equal(h.candidate.canAdopt, false, "最新帧未绘制前不得采用");
  assert.equal(await h.candidate.preview(), true);
  assert.equal(await h.candidate.adopt(), true);
  assert.deepEqual(h.calls, ["preview", "preview", "commit"]);
  assert.equal(h.base.segment.color.reference_match.luminance.spec.component.strength_percent, 0, "明确零写入");
  assert.equal(h.base.segment.color.reference_match.hue ?? null, null, "未选项保持不变");
});

test("组合三项采用与临时对照，取消恢复确认基线", async () => {
  const h = harness();
  h.candidate.start(ANALYSIS);
  assert.equal(await h.candidate.preview(), true);
  assert.equal(h.candidate.canAdopt, true);
  await h.candidate.compareBefore();
  assert.equal(h.candidate.canAdopt, false, "临时看匹配前时不得采用");
  assert.equal(h.candidate.comparing, true);
  await h.candidate.releaseCompare();
  assert.equal(h.candidate.canAdopt, true);
  await h.candidate.cancel();
  assert.deepEqual(h.calls, ["preview", "preview", "preview", "cancel"]);
  assert.equal(h.base.revision, 5, "未采用离页为零历史");
});

test("最新帧失败、换参考或切版使候选失效", async () => {
  const h = harness();
  h.candidate.start(ANALYSIS);
  h.setPreviewFail(true);
  await assert.rejects(() => h.candidate.preview());
  assert.equal(h.candidate.canAdopt, false);

  h.setPreviewFail(false);
  await h.candidate.preview();
  h.changeReference();
  assert.equal(await h.candidate.adopt(), false, "换参考后不得采用旧候选");
  assert.equal(h.base.revision, 5);

  h.candidate.start(ANALYSIS);
  await h.candidate.preview();
  h.bumpRevision();
  assert.equal(await h.candidate.adopt(), false, "切版后不得采用旧候选");
  assert.equal(h.base.revision, 6);
});

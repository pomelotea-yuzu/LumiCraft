import test from "node:test";
import assert from "node:assert/strict";
import {
  buildSyncCompareRows,
  clampSyncCompareIndex,
  createSyncCompareState,
  findSyncCompareRowIndex,
  resolveSyncCompareKey,
  selectSyncCompareRow,
  setSyncComparePane,
  setSyncCompareSide,
  shouldAcceptSyncPreview,
  stepSyncCompareRow,
  syncComparePosition,
  syncImpactRows,
  syncImpactStatusLabel,
  syncMaskActionLabel,
  syncPortraitActionLabel,
  syncPortraitStrengthLabel,
  syncReasonLabel,
} from "../../src/shared/sync_compare.js";

const variants = [
  { variantId: "v1", name: "默认方案", revision: 3, revisionToken: "t1", current: true },
  { variantId: "v2", name: "高光", revision: 1, revisionToken: "t2", current: false },
];

const targets = [
  { photoId: "p1", name: "A.jpg", variants },
  { photoId: "p2", name: "B.jpg", variants: [] },
];

test("对照行带标题、版本标识与影响摘要，首次保存与副本分别标注", () => {
  const rows = buildSyncCompareRows([
    { rowId: 1, photoId: "p1", variantId: "v1", changed: true, beforePng: "b1", afterPng: "a1" },
    { rowId: 2, photoId: "p1", variantId: "v2", changed: false, newVersion: true },
    { rowId: 3, photoId: "p2", variantId: null, changed: false },
    { rowId: 4, photoId: "p3", variantId: null, changed: false, reason: "sync.target_stale" },
  ], targets, (photoId) => (photoId === "p3" ? "C.jpg" : photoId));

  assert.equal(rows.length, 4);
  assert.equal(rows[0].title, "A.jpg");
  assert.equal(rows[0].versionLabel, "默认方案 · 第 3 版（当前）");
  assert.equal(rows[0].impactText, "应用到所选版本");
  assert.equal(rows[0].beforePng, "b1");
  assert.equal(rows[0].afterPng, "a1");

  assert.equal(rows[1].versionLabel, "高光 · 第 1 版");
  assert.equal(rows[1].impactText, "保存到同步副本");

  assert.equal(rows[2].title, "B.jpg");
  assert.equal(rows[2].versionLabel, "首次保存");
  assert.equal(rows[2].impactText, "没有可写入的变化");

  assert.equal(rows[3].title, "C.jpg");
  assert.equal(rows[3].versionLabel, "首次保存");
  assert.equal(rows[3].impactText, "目标版本已变化，请重新打开同步");
  assert.equal(rows[3].reason, "sync.target_stale");
});

test("当前行选择与位置说明，越界时收敛在有效范围", () => {
  let state = createSyncCompareState();
  assert.deepEqual(state, { index: 0, side: "before", pane: "image" });
  assert.equal(syncComparePosition(state.index, 3), "第 1 / 3 张");
  state = stepSyncCompareRow(state, 1, 3);
  assert.equal(state.index, 1);
  state = stepSyncCompareRow(state, 5, 3);
  assert.equal(state.index, 2, "向后不越界");
  state = stepSyncCompareRow(state, -9, 3);
  assert.equal(state.index, 0, "向前不越界");
  state = selectSyncCompareRow(state, 7, 3);
  assert.equal(state.index, 2);
  assert.equal(clampSyncCompareIndex(-1, 0), 0);
  assert.equal(syncComparePosition(0, 0), "暂无目标");
  state = setSyncCompareSide(state, "after");
  state = setSyncComparePane(state, "settings");
  assert.equal(state.side, "after");
  assert.equal(state.pane, "settings");

  const rows = buildSyncCompareRows([
    { photoId: "p1", variantId: "v1", changed: true },
    { photoId: "p1", variantId: "v2", changed: true },
    { photoId: "p2", variantId: null, changed: false },
  ], targets);
  assert.equal(findSyncCompareRowIndex(rows, "p1", "v2"), 1, "优先定位同照片同版本");
  assert.equal(findSyncCompareRowIndex(rows, "p2", "v1"), 2, "版本缺失时退回同照片首行");
  assert.equal(findSyncCompareRowIndex(rows, "missing"), -1);
});

test("键盘换行尊重输入与蒙版工具优先，窄窗对照区左右切换前后", () => {
  const base = { editable: false, inPreview: true, inTargets: false, narrow: false };
  assert.equal(resolveSyncCompareKey("ArrowDown", base), "next");
  assert.equal(resolveSyncCompareKey("ArrowUp", base), "prev");
  assert.equal(resolveSyncCompareKey("ArrowRight", base), "next", "宽窗对照区左右也是换行");
  assert.equal(resolveSyncCompareKey("ArrowLeft", base), "prev");

  assert.equal(
    resolveSyncCompareKey("ArrowDown", { ...base, editable: true }),
    null,
    "输入、选择与蒙版工具优先处理自己的按键",
  );
  assert.equal(
    resolveSyncCompareKey("ArrowDown", { editable: false, inPreview: false, inTargets: false, narrow: false }),
    null,
    "焦点不在对照区或目标列表时不拦截",
  );
  assert.equal(
    resolveSyncCompareKey("ArrowDown", { editable: false, inPreview: false, inTargets: true, narrow: false }),
    "next",
    "目标列表可用方向键换行",
  );
  assert.equal(
    resolveSyncCompareKey("ArrowLeft", { ...base, narrow: true }),
    "before",
    "窄窗对照区左右切换同步前后",
  );
  assert.equal(
    resolveSyncCompareKey("ArrowRight", { ...base, narrow: true }),
    "after",
  );
  assert.equal(
    resolveSyncCompareKey("ArrowLeft", { editable: false, inPreview: false, inTargets: true, narrow: true }),
    "prev",
    "目标列表始终换行",
  );
  assert.equal(resolveSyncCompareKey("Enter", base), null);
});

test("同步原因与蒙版动作中文说明，未知码保留原码", () => {
  assert.equal(syncReasonLabel("sync.target_stale"), "目标版本已变化，请重新打开同步");
  assert.equal(syncReasonLabel("service.stale.sync.mask_conflict"), "目标已有同类蒙版，默认跳过");
  assert.equal(syncReasonLabel("sync.unknown_code"), "sync.unknown_code");
  assert.equal(syncReasonLabel(null), "");
  assert.equal(syncReasonLabel("light.group_paused"), "分组已关闭，组内取值未应用");
  assert.equal(syncReasonLabel("geometry.grid_mismatch"), "画幅网格不相容，保留目标构图");
  assert.equal(
    syncReasonLabel("sync.ordinary_conflict"),
    "目标已有修改，默认整行跳过；可替换选定项或另建版本",
  );
  assert.equal(syncReasonLabel("portrait.conflict"), "目标该人物已有精修，默认跳过");
  assert.equal(syncReasonLabel("portrait.needs_target_entry"), "需在目标照片上确认人物条目");
  assert.equal(syncPortraitActionLabel("newVersion"), "另建版本");
  assert.equal(syncPortraitActionLabel("needs"), "待确认");
  assert.equal(syncPortraitActionLabel("replace"), "替换所选强度");
  assert.equal(syncPortraitStrengthLabel("texture"), "肤质");
  assert.equal(syncPortraitStrengthLabel("tone"), "肤色");
  assert.equal(syncPortraitStrengthLabel("light"), "光影");
  assert.equal(syncMaskActionLabel("newVersion"), "另建版本");
  assert.equal(syncMaskActionLabel("replace"), "替换指定蒙版");
  assert.equal(syncMaskActionLabel("strange"), "strange");
  assert.equal(syncMaskActionLabel(null), "");
});

test("逐项影响按真实差异显示新增替换复位保留与不适用原因", () => {
  const rows = buildSyncCompareRows([
    {
      rowId: 1,
      photoId: "p1",
      variantId: "v1",
      changed: true,
      impact: [
        { key: "exposure.ev", status: "replace" },
        { key: "tone.contrast", status: "add" },
        { key: "style.film_grain", status: "reset" },
        { key: "light.luma_curve", status: "keep" },
        { key: "geometry.grid_mismatch", status: "skip", reason: "geometry.grid_mismatch" },
      ],
    },
  ], targets);
  assert.equal(rows[0].impact.length, 5);
  assert.equal(syncImpactStatusLabel("add"), "新增");
  assert.equal(syncImpactStatusLabel("replace"), "替换");
  assert.equal(syncImpactStatusLabel("reset"), "复位");
  assert.equal(syncImpactStatusLabel("keep"), "保留");
  assert.equal(syncImpactStatusLabel("skip"), "不适用");
  const labels = new Map([
    ["exposure.ev", "曝光"],
    ["tone.contrast", "对比度"],
  ]);
  const view = syncImpactRows(rows[0].impact, (key) => labels.get(key) ?? key);
  assert.deepEqual(view[0], {
    key: "exposure.ev",
    label: "曝光",
    status: "replace",
    statusText: "替换",
    note: null,
  });
  assert.equal(view[1].label, "对比度");
  assert.equal(view[1].statusText, "新增");
  assert.equal(view[3].statusText, "保留");
  assert.equal(view[4].statusText, "不适用");
  assert.equal(view[4].note, "画幅网格不相容，保留目标构图");
  assert.equal(view[2].note, null, "非跳过项不附原因");
});

test("改选或切行后迟到的预览与覆盖回执不再被接纳", () => {
  const review = { generation: 2 };
  assert.equal(shouldAcceptSyncPreview(review, review, 2, review.generation), true);
  assert.equal(shouldAcceptSyncPreview(review, review, 1, review.generation), false, "旧代次回执丢弃");
  assert.equal(shouldAcceptSyncPreview({}, review, 2, review.generation), false, "已切走的弹窗回执丢弃");
  assert.equal(shouldAcceptSyncPreview(null, review, 2, review.generation), false);
});

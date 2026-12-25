import test from "node:test";
import assert from "node:assert/strict";
import {
  syncResultSummary,
  syncRowResults,
  syncRowResultText,
} from "../../src/shared/sync_results.js";

const labels = { "exposure.ev": "曝光", "light.curve.rgb": "曲线" };
const labelOf = (key) => labels[key] ?? key;
const nameOf = (photoId) => ({ p1: "A.jpg", p2: "B.jpg" }[photoId] ?? photoId);

test("V4-10/11 单项成功提示带实际落盘版本与另建副本说明", () => {
  const batch = {
    id: 1,
    done: true,
    items: [{
      photoId: "p2",
      outcome: { kind: "saved", revision: 1 },
      saved: { variantId: "copy", variantName: "同步副本 1", revision: 1, action: "newVersion" },
      applied: [{ key: "exposure.ev", status: "add" }],
    }],
  };
  const summary = syncResultSummary(batch, { labelOf, nameOf });
  assert.equal(summary.single, true);
  assert.equal(
    summary.text,
    "已把曝光同步到 1 张（B.jpg · 同步副本 1 · 第 1 版（另建副本））",
  );
  assert.equal(summary.savedCount, 1);
  assert.equal(summary.photoCount, 1);
  assert.equal(summary.versionCount, 1);
});

test("V4-10/11 同照片多版本按照片与版本分别计数", () => {
  const batch = {
    id: 2,
    done: true,
    items: [
      {
        photoId: "p2", outcome: { kind: "saved" },
        saved: { variantId: "v1", variantName: "默认方案", revision: 2, action: "replaced" },
        applied: [{ key: "exposure.ev", status: "replace" }],
      },
      {
        photoId: "p2", outcome: { kind: "saved" },
        saved: { variantId: "v2", variantName: "默认方案", revision: 1, action: "firstSave" },
        applied: [{ key: "exposure.ev", status: "add" }],
      },
    ],
  };
  const summary = syncResultSummary(batch, { labelOf, nameOf });
  assert.equal(summary.single, false);
  assert.equal(summary.photoCount, 1);
  assert.equal(summary.versionCount, 2);
  assert.equal(summary.text, "已把曝光同步到 1 张的 2 个版本（B.jpg）");

  const wide = {
    id: 3,
    done: true,
    items: [
      {
        photoId: "p1", outcome: { kind: "saved" },
        saved: { variantId: "v1", variantName: "默认方案", revision: 1, action: "firstSave" },
        applied: [{ key: "exposure.ev", status: "add" }, { key: "light.curve.rgb", status: "add" }],
      },
      {
        photoId: "p2", outcome: { kind: "saved" },
        saved: { variantId: "v2", variantName: "默认方案", revision: 2, action: "replaced" },
        applied: [{ key: "exposure.ev", status: "replace" }, { key: "light.curve.rgb", status: "add" }],
      },
      {
        photoId: "p2", outcome: { kind: "saved" },
        saved: { variantId: "v3", variantName: "同步副本 1", revision: 1, action: "newVersion" },
        applied: [{ key: "exposure.ev", status: "add" }],
      },
    ],
  };
  assert.equal(
    syncResultSummary(wide, { labelOf, nameOf }).text,
    "已把曝光、曲线同步到 2 张（3 个目标版本）",
  );
});

test("V4-10/11 结果行区分处理中、无变化、跳过、停止未执行与已保存", () => {
  const processing = syncRowResults({ done: false, items: [
    { photoId: "p1", outcome: { kind: "notRun" } },
  ] }, { labelOf, nameOf });
  assert.equal(processing[0].status, "processing");
  assert.equal(processing[0].statusText, "处理中");
  assert.equal(processing[0].detailText, "处理中");

  const done = syncRowResults({
    done: true,
    stopped: true,
    items: [
      {
        photoId: "p1", outcome: { kind: "saved", revision: 3 },
        saved: { variantId: "v2", variantName: "同步副本 1", revision: 1, action: "newVersion" },
        applied: [
          { key: "exposure.ev", status: "replace" },
          { key: "light.curve.rgb", status: "skip", reason: "style.protected" },
        ],
      },
      { photoId: "p2", outcome: { kind: "unchanged" }, applied: [{ key: "exposure.ev", status: "keep" }] },
      { photoId: "p2", outcome: { kind: "skipped", reason: "sync.target_stale" }, nextStep: "reopen" },
      { photoId: "p1", outcome: { kind: "failed", reason: "archive.write" }, nextStep: "retry" },
      { photoId: "p2", outcome: { kind: "notRun" }, nextStep: "retry" },
    ],
  }, { labelOf, nameOf });
  assert.deepEqual(
    done.map((row) => [row.status, row.statusText]),
    [
      ["saved", "已保存"],
      ["unchanged", "无变化"],
      ["skipped", "跳过"],
      ["failed", "失败"],
      ["stopped", "停止未执行"],
    ],
  );
  assert.match(done[0].versionText, /同步副本 1 · 第 1 版（另建副本）/);
  assert.match(done[0].detailText, /落盘：同步副本 1 · 第 1 版（另建副本）/);
  assert.match(done[0].detailText, /曝光（替换）/);
  assert.match(done[0].detailText, /曲线（不适用：参考匹配带皮肤保护范围，未复用）/);
  assert.equal(done[1].detailText.includes("原值保留"), true);
  assert.equal(done[2].reasonText, "目标版本已变化，请重新打开同步");
  assert.equal(done[2].nextStepText, "重新打开同步预览核对最新来源与目标");
  assert.equal(done[3].detailText.includes("失败"), false);
  assert.equal(done[3].reasonText, "archive.write");
  assert.equal(done[3].nextStepText, "可在任务中心重试未完成项");
  assert.equal(done[4].detailText, "下一步：可在任务中心重试未完成项");

  const noRecord = syncRowResultText({
    status: "saved",
    saved: { variantId: "v1", variantName: "默认方案", revision: 1, action: "firstSave" },
    applied: [{ key: "exposure.ev", status: "add" }],
  }, { labelOf });
  assert.equal(noRecord, "落盘：默认方案 · 第 1 版（无档首存） · 项目：曝光（新增）");
});

test("V4-10/11 无写入完成提示保留原因分类而不冒充成功", () => {
  const summary = syncResultSummary({
    id: 4,
    done: true,
    items: [
      { photoId: "p1", outcome: { kind: "unchanged" } },
      { photoId: "p2", outcome: { kind: "skipped", reason: "sync.ordinary_conflict" }, nextStep: "review" },
    ],
  }, { labelOf, nameOf });
  assert.equal(summary.savedCount, 0);
  assert.equal(summary.text, "同步完成：未写入目标；无变化 1、跳过 1");
});

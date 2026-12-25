import test from "node:test";
import assert from "node:assert/strict";
import {
  SyncRowLoader,
  syncFrameWindow,
} from "../../src/shared/sync_row_loader.js";

const settle = async () => {
  for (let i = 0; i < 4; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
};

function pendingRow(rowId, extra = {}) {
  return {
    rowId,
    photoId: `photo-${rowId}`,
    variantId: null,
    state: "pending",
    changed: false,
    beforePng: null,
    afterPng: null,
    ...extra,
  };
}

function harness(total, options = {}) {
  const prepareCalls = [];
  const frameCalls = [];
  const discarded = [];
  let snapshot = null;
  const loader = new SyncRowLoader({
    open: async () => ({
      token: options.token ?? 7,
      rows: Array.from({ length: total }, (_, rowId) => pendingRow(rowId)),
    }),
    prepareRow: async (token, rowId) => {
      prepareCalls.push(rowId);
      if (options.prepare) return options.prepare(token, rowId);
      return {
        ...pendingRow(rowId),
        state: "ready",
        changed: true,
        impact: [{ key: "exposure.ev", status: "add" }],
      };
    },
    loadFrames: async (token, rowIds) => {
      frameCalls.push([...rowIds]);
      if (options.loadFrames) return options.loadFrames(token, rowIds);
      return {
        token,
        rows: rowIds.map((rowId) => ({
          rowId,
          beforePng: `before-${rowId}`,
          afterPng: `after-${rowId}`,
          reason: null,
        })),
        cachedRows: rowIds,
      };
    },
    discard: (token) => discarded.push(token),
    onChange: (next) => {
      snapshot = next;
    },
    ...options.loader,
  });
  return {
    loader,
    prepareCalls,
    frameCalls,
    discarded,
    snapshot: () => snapshot ?? loader.getSnapshot(),
  };
}

test("syncFrameWindow 只含当前与邻近行并夹在工作范围内", () => {
  assert.deepEqual(syncFrameWindow(0, 5), [0, 1]);
  assert.deepEqual(syncFrameWindow(2, 5), [1, 2, 3]);
  assert.deepEqual(syncFrameWindow(4, 5), [3, 4]);
  assert.deepEqual(syncFrameWindow(0, 0), []);
  assert.deepEqual(syncFrameWindow(3, 4, 2), [1, 2, 3]);
});

test("大范围只为当前窗口请求前后帧，切行回收旧帧并按距离优先准备", async () => {
  const h = harness(8);
  await h.loader.start();
  await settle();
  assert.equal(h.snapshot().token, 7);
  assert.ok(h.prepareCalls.length >= 1);
  assert.equal(h.prepareCalls[0], 0, "当前行最优先准备");
  await settle();
  assert.ok(h.snapshot().rows.every((row) => row.state === "ready"), "后台队列最终准备全部行");
  const requested = new Set(h.frameCalls.flat());
  assert.deepEqual([...requested].sort(), [0, 1], "初始窗口只请求当前与下行");
  assert.equal(h.snapshot().rows[7].beforePng, null, "窗口外不加载图像");
  assert.equal(h.snapshot().rows[1].beforePng, "before-1");

  h.frameCalls.length = 0;
  h.loader.setCurrentIndex(4);
  await settle();
  const windowIds = h.snapshot().frameWindow;
  assert.deepEqual(windowIds, [3, 4, 5]);
  const switched = new Set(h.frameCalls.flat());
  assert.deepEqual([...switched].sort(), [3, 4, 5], "切行只为新窗口三行备图");
  assert.equal(h.snapshot().rows[1].beforePng, null, "旧窗口图像被回收");
  assert.equal(h.snapshot().rows[4].beforePng, "before-4");
  assert.equal(h.snapshot().confirm.rows, null, "普通全局项目在全部影响就绪后可整批确认");
});

test("切行时迟到帧回执不会污染当前窗口图像", async () => {
  const deferred = [];
  const h = harness(5, {
    loadFrames: async (token, rowIds) => new Promise((resolve) => {
      deferred.push({ rowIds, resolve: () => resolve({
        token,
        rows: rowIds.map((rowId) => ({
          rowId,
          beforePng: `before-${rowId}`,
          afterPng: `after-${rowId}`,
          reason: null,
        })),
        cachedRows: rowIds,
      }) });
    }),
  });
  await h.loader.start();
  await settle();
  const initial = deferred.length;
  assert.deepEqual([...new Set(deferred.flatMap((entry) => entry.rowIds))].sort(), [0, 1]);
  const oldRequests = deferred.splice(0, initial);
  h.loader.setCurrentIndex(4);
  await settle();
  assert.equal(deferred.length, 1);
  assert.deepEqual(deferred[0].rowIds, [3, 4], "切行后只为新窗口备图");
  deferred[0].resolve();
  await settle();
  for (const request of oldRequests) request.resolve();
  await settle();
  assert.equal(h.snapshot().rows[0].beforePng, null, "延迟的旧窗口回执被丢弃");
  assert.equal(h.snapshot().rows[1].beforePng, null);
  assert.equal(h.snapshot().rows[4].beforePng, "before-4");
});

test("慢行在途时切行，队列下一项跟随新的当前行", async () => {
  let releaseSlow;
  const slow = new Promise((resolve) => { releaseSlow = resolve; });
  const prepareCalls = [];
  const h = harness(5, {
    loader: { concurrency: 1 },
    prepare: async (_token, rowId) => {
      prepareCalls.push(rowId);
      if (rowId === 0) await slow;
      return { ...pendingRow(rowId), state: "ready", changed: true };
    },
  });
  await h.loader.start();
  await settle();
  assert.deepEqual(prepareCalls, [0], "当前行正在准备");
  h.loader.setCurrentIndex(4);
  await settle();
  assert.equal(prepareCalls.length, 1, "不并发堆叠慢行请求");
  releaseSlow();
  await settle();
  assert.equal(prepareCalls[1], 4, "慢行结束后优先准备新的当前行");
});

test("备图失败可重试或排除，确认计划明确区分整批与已准备子集", async () => {
  let failRowZero = true;
  const h = harness(4, {
    loadFrames: async (token, rowIds) => ({
      token,
      rows: rowIds.map((rowId) => {
        if (rowId === 0 && failRowZero) {
          return { rowId, beforePng: null, afterPng: null, reason: "service.budget.encode" };
        }
        return { rowId, beforePng: `before-${rowId}`, afterPng: `after-${rowId}`, reason: null };
      }),
      cachedRows: rowIds,
    }),
  });
  await h.loader.start();
  await settle();
  let snapshot = h.snapshot();
  assert.equal(snapshot.frameErrors.get(0), "service.budget.encode");
  assert.equal(snapshot.confirm.subset, true);
  assert.deepEqual(snapshot.confirm.frameFailedIds, [0]);
  assert.deepEqual(snapshot.confirm.rows, [1, 2, 3], "备图失败行不进入已准备子集");
  assert.ok(snapshot.confirm.confirmable);

  failRowZero = false;
  h.loader.retryFrames(0);
  await settle();
  snapshot = h.snapshot();
  assert.equal(snapshot.frameErrors.size, 0);
  assert.equal(snapshot.frameStatus.get(0), "ready");
  assert.equal(snapshot.confirm.rows, null, "重试成功后恢复整批确认");

  h.loader.excludeRow(2);
  await settle();
  snapshot = h.snapshot();
  assert.equal(snapshot.confirm.subset, true);
  assert.deepEqual(snapshot.confirm.rows, [0, 1, 3]);
  assert.deepEqual(snapshot.confirm.outsideIds, [2]);
  assert.equal(snapshot.rows[2].beforePng, null, "排除行丢弃已加载图像");

  h.loader.restoreRow(2);
  await settle();
  snapshot = h.snapshot();
  assert.equal(snapshot.confirm.rows, null, "恢复后可整批确认");
});

test("目标匹配行须完成画面核对后才进入确认范围", async () => {
  let resolveFrames;
  const h = harness(3, {
    prepare: async (_token, rowId) => ({
      ...pendingRow(rowId),
      state: "ready",
      changed: true,
      masks: rowId === 1 ? [{ sourceMaskId: 1, action: "add", needs: [] }] : [],
    }),
    loadFrames: async (token, rowIds) => {
      if (rowIds.includes(1)) {
        return new Promise((resolve) => {
          resolveFrames = () => resolve({
            token,
            rows: rowIds.map((rowId) => ({ rowId, beforePng: `b-${rowId}`, afterPng: `a-${rowId}`, reason: null })),
          });
        });
      }
      return {
        token,
        rows: rowIds.map((rowId) => ({ rowId, beforePng: `b-${rowId}`, afterPng: `a-${rowId}`, reason: null })),
      };
    },
  });
  await h.loader.start();
  await settle();
  h.loader.setCurrentIndex(1);
  await settle();
  let snapshot = h.snapshot();
  assert.deepEqual(snapshot.confirm.reviewBlockedIds, [1], "未完成画面核对的目标匹配行暂不可确认");
  assert.deepEqual(snapshot.confirm.rows, [0, 2], "只确认不依赖画面核对的已就绪行");
  resolveFrames();
  await settle();
  snapshot = h.snapshot();
  assert.deepEqual(snapshot.confirm.reviewBlockedIds, []);
  assert.equal(snapshot.confirm.rows, null);
});

test("准备失败可重试；取消后停止排队并丢弃迟到结果", async () => {
  let failures = 1;
  const prepareCalls = [];
  const h = harness(3, {
    prepare: async (_token, rowId) => {
      prepareCalls.push(rowId);
      if (rowId === 0 && failures > 0) {
        failures -= 1;
        throw new Error("service.budget.external");
      }
      return { ...pendingRow(rowId), state: "ready", changed: true };
    },
  });
  await h.loader.start();
  await settle();
  let snapshot = h.snapshot();
  assert.ok(snapshot.failedIds.includes(0));
  assert.equal(snapshot.rows[0].state, "failed");
  assert.deepEqual(snapshot.confirm.rows, [1, 2], "失败行不进入已确认子集");
  h.loader.retryRow(0);
  await settle();
  snapshot = h.snapshot();
  assert.deepEqual(snapshot.failedIds, []);
  assert.equal(snapshot.confirm.rows, null);
  assert.equal(prepareCalls.filter((id) => id === 0).length, 2, "失败行显式重试");

  const gated = harness(4, {
    loader: { concurrency: 1 },
    prepare: async (_token, rowId) => {
      if (rowId === 0) await new Promise(() => {});
      return { ...pendingRow(rowId), state: "ready", changed: true };
    },
  });
  await gated.loader.start();
  await settle();
  const beforeCalls = gated.prepareCalls.length;
  gated.loader.dispose();
  await settle();
  assert.deepEqual(gated.discarded, [7], "关闭会话释放服务候选与帧租约");
  assert.equal(gated.prepareCalls.length, beforeCalls, "关闭后不再发出排队请求");
});

test("确认接纳后断开本地跟踪不会取消已接纳批次", async () => {
  const h = harness(2);
  await h.loader.start();
  await settle();
  h.loader.dispose(false);
  assert.deepEqual(h.discarded, [], "已接纳批次由服务停止/完成，不再发送取消");
});

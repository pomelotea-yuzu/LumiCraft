// V4-05 · 严格 TS 手势控制器：身份绑定、末值确认结算与清晰帧拆开、回执丢失/未明恢复。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createGestureController } from "../../src/develop/gesture_controller.js";

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function patch(value, key = "exposure.ev") {
  return { kind: "global", key, value };
}

function createHarness() {
  const calls = [];
  const held = new Map(); // cmd -> queue of deferreds
  const overrides = new Map(); // cmd -> fn(args, index)
  const state = {
    activation: 1,
    editContext: 1,
    gesture: 0,
    confirmedDoc: {},
    documents: new Map(), // intent -> doc
    seqs: new Map(),
    revision: 0,
    commits: 0,
    settles: new Map(), // intent -> result
    gate: null,
  };
  function hold(cmd) {
    const list = held.get(cmd) ?? [];
    const d = deferred();
    list.push(d);
    held.set(cmd, list);
    return d;
  }
  function override(cmd, fn) {
    overrides.set(cmd, fn);
  }
  async function invoke(cmd, args = {}) {
    calls.push({ cmd, args });
    const custom = overrides.get(cmd);
    if (custom) {
      const out = await custom(args, calls.filter((c) => c.cmd === cmd).length);
      if (out !== undefined) return out;
    }
    const queue = held.get(cmd);
    if (queue?.length) {
      return queue.shift().promise;
    }
    switch (cmd) {
      case "prod_gesture_begin_intent": {
        const intent = args.req.intent;
        state.gesture += 1;
        state.seqs.set(intent, { last: 0, token: { session: 1, gesture: state.gesture } });
        return { session: 1, gesture: state.gesture };
      }
      case "prod_gesture_apply_intent": {
        const { token, intent, seq, patches } = args.req;
        const entry = state.seqs.get(intent);
        if (!entry || entry.token.gesture !== token.gesture || entry.last + 1 !== seq) {
          throw new Error("service.stale.gesture");
        }
        entry.last = seq;
        const doc = { ...(state.documents.get(intent) ?? state.confirmedDoc) };
        for (const item of patches) doc[item.key] = item.value;
        state.documents.set(intent, doc);
        return { draft: { global: doc }, renderGeneration: intent * 100 + seq };
      }
      case "prod_gesture_commit_intent": {
        const { token, intent } = args.req;
        const entry = state.seqs.get(intent);
        if (!entry || entry.token.gesture !== token.gesture) throw new Error("service.stale.gesture");
        state.commits += 1;
        const doc = state.documents.get(intent) ?? state.confirmedDoc;
        const keys = new Set([...Object.keys(doc), ...Object.keys(state.confirmedDoc)]);
        const changed = [...keys].some((key) => Math.abs(Number(doc[key] ?? 0) - Number(state.confirmedDoc[key] ?? 0)) > 1e-9);
        if (!changed) {
          const result = { status: "unchanged", revision: state.revision, document: { global: doc }, published: false, renderGeneration: intent * 100 };
          state.settles.set(intent, result);
          return result;
        }
        state.revision += 1;
        state.confirmedDoc = { ...doc };
        const result = {
          status: "confirmed",
          outcome: "committed",
          revision: state.revision,
          imagingId: `img-${state.revision}`,
          document: { global: doc },
          renderGeneration: intent * 100 + 50,
          save: { state: "saved" },
          published: true,
        };
        state.settles.set(intent, result);
        return result;
      }
      case "prod_gesture_cancel_intent":
        return { document: { global: {} } };
      case "prod_gesture_settle_status": {
        const result = state.settles.get(args.req.intent);
        if (!result) return { status: "unknown", reason: "no_settlement" };
        return result;
      }
      default:
        throw new Error(`unexpected invoke ${cmd}`);
    }
  }
  function controller(extra = {}) {
    const events = { drafts: [], confirmed: [], settled: [], unknown: [], errors: [], gestures: [], clear: 0 };
    const controller = createGestureController({
      invoke,
      readActivation: () => state.activation,
      readSourceId: () => "photo-a",
      readEditContext: () => state.editContext,
      requestPreview: () => Promise.resolve(),
      requestClearFrame: () => {
        events.clear += 1;
        return extra.clearFrame ? extra.clearFrame() : Promise.resolve();
      },
      trace: () => {},
      onGestureChange: (view) => events.gestures.push(view),
      onDraft: (receipt) => events.drafts.push(receipt),
      onConfirmed: (result) => events.confirmed.push(result),
      onSettled: (result) => events.settled.push(result),
      onUnknown: (result) => events.unknown.push(result),
      onError: (error) => events.errors.push(error),
      onSealed: extra.onSealed ?? (() => {}),
    });
    return { controller, events };
  }
  return {
    state, calls, hold, override, invoke, controller,
    count: (cmd) => calls.filter((c) => c.cmd === cmd).length,
    callsOf: (cmd) => calls.filter((c) => c.cmd === cmd),
  };
}

test("2.1 慢 begin/apply 回执不回拨新输入：latest 只给最新输入，中间输入被合并", async () => {
  const h = createHarness();
  const beginGate = deferred();
  const applyGate = deferred();
  h.override("prod_gesture_begin_intent", async (_args, index) => {
    if (index === 1) await beginGate.promise;
    return undefined;
  });
  h.override("prod_gesture_apply_intent", async (_args, index) => {
    if (index === 1) await applyGate.promise;
    return undefined;
  });
  const { controller, events } = h.controller();
  controller.apply([patch(0.4)]);
  controller.apply([patch(0.8)]);
  controller.apply([patch(1.2)]);
  await tick();
  assert.equal(h.count("prod_gesture_apply_intent"), 0, "begin 未回执前不发送补丁");
  beginGate.resolve();
  await tick();
  await tick();
  assert.equal(h.count("prod_gesture_apply_intent"), 1);
  assert.equal(h.callsOf("prod_gesture_apply_intent")[0].args.req.patches[0].value, 0.4);
  applyGate.resolve();
  await tick();
  await tick();
  // 在途 0.4 的回执到达时本地已有更新输入：latest=false，不得回写控件。
  assert.equal(events.drafts[0].latest, false);
  assert.equal(events.drafts[0].draft.global["exposure.ev"], 0.4);
  await tick();
  await tick();
  assert.equal(h.count("prod_gesture_apply_intent"), 2);
  assert.equal(h.callsOf("prod_gesture_apply_intent")[1].args.req.patches[0].value, 1.2, "0.8 被最新 1.2 取代");
  assert.equal(events.drafts[1].latest, true);
  assert.equal(events.drafts[1].draft.global["exposure.ev"], 1.2);
  assert.equal(events.errors.length, 0);
});

test("2.2 松手结算不等清晰帧；重复结束复用同一结算且只确认一次", async () => {
  const h = createHarness();
  const never = new Promise(() => {});
  const { controller, events } = h.controller({ clearFrame: () => never });
  controller.apply([patch(1.0)]);
  await tick();
  const first = controller.finish();
  const repeated = controller.finish();
  assert.equal(first, repeated, "重复结束复用同一结算 promise");
  const result = await first;
  assert.equal(result.status, "confirmed");
  assert.equal(result.revision, 1);
  assert.equal(h.count("prod_gesture_commit_intent"), 1, "只确认一次");
  assert.equal(events.clear, 1, "清晰帧独立请求且不阻塞结算");
  await controller.finish();
  assert.equal(h.count("prod_gesture_commit_intent"), 1, "结算后重复结束不再提交");
  assert.equal(events.confirmed.length, 1);
});

test("2.2 反向后立刻松手只确认末值", async () => {
  const h = createHarness();
  const { controller, events } = h.controller();
  controller.apply([patch(1.0)]);
  controller.apply([patch(1.8)]);
  controller.apply([patch(0.6)]);
  const result = await controller.finish();
  assert.equal(result.status, "confirmed");
  const applied = h.callsOf("prod_gesture_apply_intent").map((c) => c.args.req.patches[0].value);
  assert.equal(applied.at(-1), 0.6, "松手冲刷末值");
  assert.equal(h.count("prod_gesture_commit_intent"), 1);
  assert.equal(h.state.revision, 1, "一次拖动只产生一个修订");
  assert.equal(events.confirmed.length, 1);
});

test("2.2 取消不新增历史；拖回起点为 unchanged", async () => {
  const h = createHarness();
  const { controller, events } = h.controller();
  // 拖回起点：与基线同值 → unchanged
  controller.apply([patch(0)]);
  const unchanged = await controller.finish();
  assert.equal(unchanged.status, "unchanged");
  assert.equal(h.state.commits, 1);
  assert.equal(h.state.revision, 0, "无变化不产生修订");

  // 取消：不确认，迟到 finish 复用取消结果
  controller.apply([patch(2.0)]);
  await tick();
  await controller.cancel();
  assert.equal(h.count("prod_gesture_cancel_intent"), 1);
  assert.equal(h.count("prod_gesture_commit_intent"), 1, "取消不触发确认");
  assert.ok(events.settled.some((r) => r.status === "cancelled"));
  const after = await controller.finish();
  assert.equal(after.status, "cancelled");
  assert.equal(h.count("prod_gesture_commit_intent"), 1);
  assert.equal(h.state.revision, 0);
});

test("2.2 取消先于 begin 回执抵达：发墓碑且不复活", async () => {
  const h = createHarness();
  const beginGate = deferred();
  h.override("prod_gesture_begin_intent", async (_args, index) => {
    if (index === 1) await beginGate.promise;
    return undefined;
  });
  const { controller, events } = h.controller();
  controller.apply([patch(0.5)]);
  await tick();
  const cancelPromise = controller.cancel();
  beginGate.resolve();
  await cancelPromise;
  assert.equal(h.count("prod_gesture_cancel_intent"), 1);
  assert.equal(h.count("prod_gesture_apply_intent"), 0, "取消后不发送补丁");
  assert.equal(h.count("prod_gesture_commit_intent"), 0);
  assert.ok(events.settled.some((r) => r.status === "cancelled"));
});

test("2.2 第二次松手早于第一次确认回执：前一笔结算后才登记下一笔", async () => {
  const h = createHarness();
  const commitGate = deferred();
  h.override("prod_gesture_commit_intent", async (_args, index) => {
    if (index === 1) await commitGate.promise;
    return undefined;
  });
  const { controller, events } = h.controller();
  controller.apply([patch(1.0)]);
  const first = controller.finish();
  await tick();
  await tick();
  assert.equal(h.count("prod_gesture_commit_intent"), 1);
  assert.equal(h.count("prod_gesture_begin_intent"), 1);

  // 第一次确认回执未到：第二次拖动先本地回显并封存自己的输入。
  controller.apply([patch(2.0)]);
  const second = controller.finish();
  await tick();
  await tick();
  assert.equal(h.count("prod_gesture_begin_intent"), 1, "前一确认未结算前不登记下一笔");
  assert.equal(h.count("prod_gesture_apply_intent"), 1, "下一笔补丁待前一结算后才发送");

  commitGate.resolve();
  const r1 = await first;
  const r2 = await second;
  assert.equal(r1.status, "confirmed");
  assert.equal(r1.revision, 1);
  assert.equal(r2.status, "confirmed");
  assert.equal(r2.revision, 2);
  const order = h.calls.map((c) => c.cmd).filter((cmd) => cmd !== "prod_gesture_settle_status");
  assert.deepEqual(
    order.slice(0, 5),
    ["prod_gesture_begin_intent", "prod_gesture_apply_intent", "prod_gesture_commit_intent",
     "prod_gesture_begin_intent", "prod_gesture_apply_intent"],
    "第一笔 commit 完成后才登记下一笔 begin",
  );
  assert.deepEqual(events.confirmed.map((r) => r.revision), [1, 2]);
  assert.equal(h.state.revision, 2);
});

test("2.2 已确认回执丢失：按原身份查结算得到 confirmed", async () => {
  const h = createHarness();
  h.override("prod_gesture_commit_intent", () => {
    throw new Error("ipc.timeout");
  });
  h.override("prod_gesture_settle_status", (args) => ({
    status: "confirmed", revision: 5, imagingId: "img-5", document: { global: { "exposure.ev": 1.0 } },
    renderGeneration: 77, published: true, save: { state: "saved" },
  }));
  const { controller, events } = h.controller();
  controller.apply([patch(1.0)]);
  const result = await controller.finish();
  assert.equal(result.status, "confirmed");
  assert.equal(result.from, "query");
  assert.equal(result.revision, 5);
  const commitReq = h.callsOf("prod_gesture_commit_intent")[0].args.req;
  const queryReq = h.callsOf("prod_gesture_settle_status")[0].args.req;
  assert.deepEqual(queryReq.token, commitReq.token, "按原令牌查询");
  assert.equal(queryReq.intent, commitReq.intent);
  assert.equal(queryReq.activation, commitReq.activation);
  assert.equal(events.confirmed.length, 1);
  assert.equal(events.unknown.length, 0);
});

test("2.2 账本推进后快照发布失败：按原结算补齐发布，不重复写历史", async () => {
  const h = createHarness();
  let queries = 0;
  h.override("prod_gesture_commit_intent", () => ({
    status: "unsettled", revision: 1, published: false, reason: "test.publish_failed", renderGeneration: 150,
  }));
  h.override("prod_gesture_settle_status", () => {
    queries += 1;
    return {
      status: "confirmed", revision: 1, imagingId: "img-1", document: { global: { "exposure.ev": 1.0 } },
      renderGeneration: 150, published: true, save: { state: "saved" },
    };
  });
  const { controller, events } = h.controller();
  controller.apply([patch(1.0)]);
  const result = await controller.finish();
  assert.equal(result.status, "confirmed");
  assert.equal(result.revision, 1);
  assert.equal(result.published, true);
  assert.equal(h.count("prod_gesture_commit_intent"), 1, "不重新提交历史");
  assert.ok(queries >= 1, "同身份查询补齐发布");
  assert.equal(events.confirmed.length, 1);
});

test("2.2 状态未明时保留下一笔待处理输入，可判别后继续", async () => {
  const h = createHarness();
  let settled = false;
  let visible = false;
  h.override("prod_gesture_commit_intent", async (_args, index) => {
    if (index === 1) throw new Error("ipc.timeout");
    return undefined;
  });
  h.override("prod_gesture_settle_status", () => {
    if (!visible) return { status: "unknown", reason: "no_settlement" };
    if (!settled) {
      settled = true;
      // 第二次查询起可判别（模拟服务补齐快照后）
      h.state.revision = 1;
    }
    return {
      status: "confirmed", revision: 1, imagingId: "img-1", document: { global: { "exposure.ev": 1.0 } },
      renderGeneration: 150, published: true,
    };
  });
  const { controller, events } = h.controller();
  controller.apply([patch(1.0)]);
  const first = await controller.finish();
  assert.equal(first.status, "unknown");
  assert.equal(events.unknown.length, 1);
  assert.equal(controller.uncertainResult.status, "unknown");

  // 下一笔输入先回显并封存；前一笔未明期间不登记
  controller.apply([patch(2.0)]);
  const second = controller.finish();
  await tick();
  assert.equal(h.count("prod_gesture_begin_intent"), 1, "未明期间保留下一笔待处理输入");
  // 状态仍不可判别时导出/切换查询直接返回未明、不无限等待
  const decision = await controller.awaitSettleDecision();
  assert.equal(decision.status, "unknown");

  // 状态可判别后继续：下一笔按确认基线登记并结算
  visible = true;
  const retried = await controller.retryUncertain();
  assert.equal(retried.status, "confirmed");
  const r2 = await second;
  assert.equal(r2.status, "confirmed");
  assert.equal(r2.revision, 2);
  assert.deepEqual(events.confirmed.map((r) => r.revision), [1, 2]);
  assert.equal(h.state.revision, 2);
});

test("2.2 旧回执迟到不回填草稿（新激活/新手势）", async () => {
  const h = createHarness();
  const applyGate = deferred();
  h.override("prod_gesture_apply_intent", async (_args, index) => {
    if (index === 1) await applyGate.promise;
    return undefined;
  });
  const { controller, events } = h.controller();
  controller.apply([patch(0.5)]);
  await tick();
  await tick();
  await controller.cancel();
  applyGate.resolve();
  await tick();
  await tick();
  assert.equal(events.drafts.length, 0, "取消后的迟到草稿不回填");
});

test("2.4 导出闸口：未松手拖动按取消处理；等待中换片作废原意图", async () => {
  const h = createHarness();
  const { controller, events } = h.controller();
  controller.apply([patch(2.0)]);
  await tick();
  const decision = await controller.awaitSettleDecision();
  assert.equal(decision.status, "cancelled");
  assert.equal(h.count("prod_gesture_cancel_intent"), 1);
  assert.equal(h.count("prod_gesture_commit_intent"), 0);
  assert.equal(h.state.revision, 0);
  assert.equal(events.confirmed.length, 0);

  // 新激活的上一笔未明不再阻塞当前导出（按激活核对由调用方完成）
  h.state.activation = 2;
  h.override("prod_gesture_commit_intent", () => {
    throw new Error("ipc.timeout");
  });
  h.override("prod_gesture_settle_status", () => ({ status: "unknown", reason: "no_settlement" }));
  const { controller: c2, events: e2 } = h.controller();
  c2.apply([patch(1.0)]);
  const unknown = await c2.finish();
  assert.equal(unknown.status, "unknown");
  assert.equal(e2.unknown.length, 1);
  // 同一激活下再次查询仍是未明 → 闸口返回未明；换激活后放行
  const blocked = await c2.awaitSettleDecision();
  assert.equal(blocked.status, "unknown");
  h.state.activation = 3;
  const afterSwitch = await c2.awaitSettleDecision();
  assert.equal(afterSwitch.activation, 2, "旧激活结果由调用方按激活核对后忽略");
});

test("2.1 数值输入与复位走 commit:true 一次结算；无变化为 unchanged", async () => {
  const h = createHarness();
  const { controller, events } = h.controller();
  const first = await controller.apply([patch(0.75)], { commit: true });
  assert.equal(first.status, "confirmed");
  assert.equal(first.revision, 1);
  assert.equal(h.count("prod_gesture_commit_intent"), 1, "数值提交一次确认");
  // 复位到基线 0：内容变化 → 一次新确认
  const reset = await controller.apply([patch(0)], { commit: true });
  assert.equal(reset.status, "confirmed");
  assert.equal(reset.revision, 2);
  assert.equal(h.state.revision, 2);
  // 无变化提交（同值）：unchanged 不新增历史
  const unchanged = await controller.apply([patch(0)], { commit: true });
  assert.equal(unchanged.status, "unchanged");
  assert.equal(h.state.revision, 2);
  assert.equal(events.confirmed.length, 3, "unchanged 同样回读确认文档并清掉草稿");
  assert.equal(events.confirmed.at(-1).status, "unchanged");
  assert.equal(events.settled.at(-1).status, "unchanged");
});

test("2.1 ensure() 等待 begin 回执并给出带令牌的激活视图", async () => {
  const h = createHarness();
  const { controller, events } = h.controller();
  const view = await controller.ensure();
  assert.equal(view.session, 1);
  assert.equal(view.gesture, 1);
  assert.equal(view.activation, 1);
  assert.equal(h.count("prod_gesture_begin_intent"), 1);
  const gestures = events.gestures.filter(Boolean);
  assert.equal(gestures.at(-1).session, 1, "令牌回来后通知激活视图");
  await controller.cancel();
});

test("2.2 服务侧明确拒绝：按拒绝收尾并撤销意图，不阻塞后续输入", async () => {
  const h = createHarness();
  h.override("prod_gesture_commit_intent", (_args, index) => {
    if (index === 1) throw new Error("service.stale.revision_token");
    return undefined;
  });
  const { controller, events } = h.controller();
  controller.apply([patch(1.0)]);
  const first = await controller.finish();
  assert.equal(first.status, "rejected");
  assert.equal(first.reason, "service.stale.revision_token");
  assert.equal(h.count("prod_gesture_cancel_intent"), 1, "清理残留意图");
  assert.equal(events.unknown.length, 0, "不进入未明闸门");
  assert.equal(controller.uncertainResult, null);
  // 下一笔手势按新意图重新登记并成功。
  const second = await controller.apply([patch(0.5)], { commit: true });
  assert.equal(second.status, "confirmed");
  assert.equal(second.revision, 1);
  assert.equal(events.confirmed.length, 1);
});

test("2.1 曲线/混色/光色/高光保持全局手势候选作用域，几何补丁退出", async () => {
  const globalPatches = [
    { kind: "curve", channel: "rgb", curve: null },
    { kind: "mix", band: "red", adjust: null },
    { kind: "lightColor", lightColor: { luma_curve: null } },
    { kind: "hdr", highlightEv: 100, enabled: true },
    { kind: "lutStack", segmentJson: "{}" },
  ];
  for (const item of globalPatches) {
    const h = createHarness();
    const { controller, events } = h.controller();
    controller.apply([item]);
    await tick();
    await tick();
    assert.equal(events.gestures.filter(Boolean).at(-1).globalOnly, true, item.kind);
    await controller.cancel();
  }
  const h = createHarness();
  const { controller, events } = h.controller();
  controller.apply([{ kind: "crop", rect: null }]);
  await tick();
  await tick();
  assert.equal(events.gestures.filter(Boolean).at(-1).globalOnly, false);
  await controller.cancel();
});

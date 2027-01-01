// V4-22/任务 7 · 选择性恢复确认页：目标库、编辑差异、缺失项、附带修订、实际落点、
// 可能移出内容；选择/改名/重连重新生成计划；取消/换候选无写入与迟到回执丢弃。

import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import {
  createSelectiveRestore,
  describeEditComparison,
  parsePlan,
  planActionLabel,
} from "../../src/shell/selective_restore.js";

function makeElement(tag = "div") {
  const listeners = [];
  const el = {
    tagName: tag.toUpperCase(),
    className: "",
    hidden: false,
    disabled: false,
    checked: false,
    value: "",
    type: "",
    src: "",
    alt: "",
    dataset: {},
    attrs: new Map(),
    children: [],
    textContent: "",
    scrollIntoView() {},
    append(...nodes) {
      for (const node of nodes) {
        node.parent = el;
        el.children.push(node);
      }
    },
    replaceChildren(...nodes) {
      el.children = [];
      el.append(...nodes);
    },
    setAttribute(name, value) {
      el.attrs.set(name, String(value));
    },
    getAttribute(name) {
      return el.attrs.get(name) ?? null;
    },
    removeAttribute(name) {
      el.attrs.delete(name);
    },
    addEventListener(type, fn, opts) {
      listeners.push({ type, fn, signal: opts?.signal ?? null });
    },
    dispatch(type, event = {}) {
      for (const { type: t, fn, signal } of [...listeners]) {
        if (t !== type || signal?.aborted) continue;
        fn({ preventDefault() {}, stopPropagation() {}, ...event });
      }
    },
    querySelectorAll(selector) {
      if (selector === "[role='option']") return el.children.filter((c) => c.getAttribute("role") === "option");
      return [];
    },
  };
  return el;
}

const IDS = {
  "selective-restore-dialog": "div",
  "selective-restore-recents": "div",
  "selective-restore-status": "p",
  "selective-restore-meta": "p",
  "selective-restore-choose": "button",
  "selective-restore-open": "button",
  "selective-restore-close": "button",
  "selective-restore-catalog": "div",
  "selective-restore-search": "input",
  "selective-restore-catalog-note": "p",
  "selective-restore-items": "div",
  "selective-restore-more": "button",
  "selective-restore-preview": "div",
  "selective-restore-preview-img": "img",
  "selective-restore-preview-note": "p",
  "selective-restore-plan": "button",
  "selective-restore-confirm": "div",
  "selective-restore-target": "p",
  "selective-restore-missing": "p",
  "selective-restore-plan-items": "div",
  "selective-restore-plan-photos": "div",
  "selective-restore-plan-resources": "div",
  "selective-restore-removals": "p",
  "selective-restore-plan-note": "p",
  "selective-restore-confirm-back": "button",
  "selective-restore-refresh": "button",
  "selective-restore-confirm-submit": "button",
};

function makeDoc() {
  const map = new Map();
  for (const [id, tag] of Object.entries(IDS)) {
    const el = makeElement(tag);
    el.id = id;
    map.set(id, el);
  }
  return {
    doc: {
      getElementById: (id) => map.get(id) ?? null,
      createElement: (tag) => makeElement(tag),
    },
    ids: map,
  };
}

const ITEMS = [
  {
    itemId: "photo:1",
    itemKind: "photo",
    displayName: "默认方案",
    sourceName: "photo.png",
    variantId: "v1",
    revision: 1,
    revisionToken: "tok-1",
    savedAt: 1700,
    sourceSha256: "a".repeat(64),
  },
  {
    itemId: "layout:w1",
    itemKind: "layout",
    displayName: "画框作品",
    sourceName: "",
    variantId: "",
    revision: 2,
    revisionToken: "tok-w",
    savedAt: 1701,
    sourceSha256: "",
  },
];

function catalogPage(items = ITEMS) {
  return {
    candidateId: "cand:1",
    kind: "bundle",
    createdAt: 1700,
    photoCount: 1,
    workCount: 1,
    variantCount: 1,
    totalItems: items.length,
    matchedItems: items.length,
    offset: 0,
    limit: 80,
    hasMore: false,
    query: "",
    items,
  };
}

function samplePlan() {
  return {
    candidateId: "cand:1",
    targetLibraryName: "工作档库",
    targetLibraryPath: "/data/target",
    items: [
      {
        itemId: "photo:1",
        itemKind: "photo",
        displayName: "默认方案",
        revision: 1,
        action: "add_variant",
        options: ["add_variant", "skip"],
        targetName: "默认方案 2",
        reason: "same_source_other_edit",
        editComparison: {
          basis: "target",
          targetResource: "v-target",
          targetRevision: 1,
          changedGroups: ["global", "lut"],
        },
      },
      {
        itemId: "layout:w1",
        itemKind: "layout",
        displayName: "画框作品",
        revision: 2,
        action: "add_copy",
        options: ["add_copy", "skip"],
        targetName: "画框作品 2",
        reason: "same_name",
        editComparison: { basis: "no_target", changedGroups: [] },
      },
    ],
    photoInputs: [
      {
        contentId: "a".repeat(64),
        sourcePath: "/photos/photo.png",
        variantId: "v1",
        revision: 1,
        documentOrigin: "photo_edit",
        baseline: false,
        displayName: "默认方案",
        action: "add_variant",
        options: ["add_variant", "skip"],
        targetName: "默认方案 2",
        reason: "same_source_other_edit",
        itemIds: ["photo:1", "layout:w1"],
      },
      {
        contentId: "b".repeat(64),
        sourcePath: "/photos/old.png",
        variantId: "",
        revision: 0,
        documentOrigin: "confirmed_document",
        baseline: true,
        displayName: "原片基线",
        action: "add_new",
        options: ["add_new", "skip"],
        targetName: "原片基线",
        targetRevision: 0,
        targetSourceId: 7,
        reason: "baseline_target_source",
        itemIds: ["layout:w1"],
      },
    ],
    resources: [
      {
        kind: "original",
        identity: "a".repeat(64),
        displayName: "photo.png",
        action: "add_copy",
        options: ["add_copy", "skip"],
        targetName: "photo-1.png",
        landingPath: "/photos/photo-1.png",
        reason: "same_name_other_content",
        itemIds: ["photo:1", "layout:w1"],
      },
      {
        kind: "lut",
        identity: "c".repeat(64),
        interpretation: "lumicraft.lut.local.v1",
        displayName: "同名LUT",
        action: "add_new",
        options: ["add_new", "skip"],
        targetName: "同名LUT 2",
        reason: "same_name_other_content",
        itemIds: ["photo:1"],
      },
    ],
    diagnostics: [
      {
        code: "ambiguous_baseline_source",
        itemId: "layout:w1",
        component: "frame:10",
        identity: "b".repeat(64),
        detail: "multiple_target_sources_share_content",
      },
    ],
    possibleRemovals: [],
    verification: {
      readyItemIds: ["photo:1"],
      blockedItemIds: ["layout:w1"],
      items: [
        {
          itemId: "photo:1",
          itemKind: "photo",
          displayName: "默认方案",
          revision: 1,
          ready: true,
          blockers: [],
          warnings: [],
        },
        {
          itemId: "layout:w1",
          itemKind: "layout",
          displayName: "画框作品",
          revision: 2,
          ready: false,
          blockers: [
            {
              code: "font_missing",
              dependencyKind: "font",
              identity: "Missing Serif",
              displayName: "Missing Serif",
              availability: "needs_reconnect",
              verificationScope: "font_family_probe",
              component: "caption:13",
              role: "caption_font",
              required: true,
            },
            {
              code: "original_offline",
              dependencyKind: "original",
              identity: "b".repeat(64),
              availability: "needs_reconnect",
              verificationScope: "file_sha256",
              component: "frame:10",
              role: "frame_binding",
              required: true,
            },
          ],
          warnings: [],
        },
      ],
    },
  };
}

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const tick = () => new Promise((res) => setImmediate(res));
async function flush() {
  await tick();
  await tick();
}

function applyReqToPlan(req) {
  const plan = samplePlan();
  return {
    ...plan,
    candidateId: req.candidateId,
    items: plan.items
      .filter((item) => req.selectedItemIds.includes(item.itemId))
      .map((item) => {
        const rename = req.renames.find((entry) => entry.itemId === item.itemId);
        const skip = req.skippedItemIds.includes(item.itemId);
        return {
          ...item,
          targetName: rename ? rename.name : item.targetName,
          action: skip ? "skip" : item.action,
          reason: skip ? "user_skip" : item.reason,
        };
      }),
  };
}

function harness({ planImpl, planError, pickReconnect } = {}) {
  const { doc, ids } = makeDoc();
  const calls = [];
  const plans = [];
  let urlSeq = 0;
  const ctrl = createSelectiveRestore({
    document: doc,
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "prod_auto_backup_status") {
        return { entries: [{ fileName: "auto-300", path: "/data/auto-300", createdAt: 300, kind: "bundle" }] };
      }
      if (cmd === "prod_selective_restore_open") {
        return { candidateId: "cand:1", kind: "bundle", createdAt: 1700, photoCount: 1, workCount: 1, targetLibraryName: "工作档库", targetLibraryPath: "/data/target" };
      }
      if (cmd === "prod_selective_restore_close") return { closed: true };
      if (cmd === "prod_selective_restore_catalog") return catalogPage();
      if (cmd === "prod_selective_restore_preview") return new Promise(() => {});
      if (cmd === "prod_selective_restore_plan") {
        plans.push(args.req);
        if (planError) throw planError;
        if (planImpl) return planImpl(args.req, plans.length);
        return applyReqToPlan(args.req);
      }
      return null;
    },
    createObjectUrl: (bytes) => {
      urlSeq += 1;
      return `blob:${urlSeq}:${bytes.length}`;
    },
    revokeObjectUrl: () => {},
    pickReconnect,
  });
  return { ctrl, ids, calls, plans };
}

async function openCatalog(harnessRef) {
  harnessRef.ctrl.open();
  await tick();
  await harnessRef.ctrl.openCandidateAt(0);
  await flush();
}

function allText(element) {
  if (!element) return "";
  const own = typeof element.textContent === "string" ? element.textContent : "";
  const children = (element.children ?? []).map((child) => allText(child)).join(" ");
  return `${own} ${children}`.trim();
}

function walk(element, predicate, out = []) {
  if (!element || typeof element !== "object") return out;
  if (predicate(element)) out.push(element);
  for (const child of element.children ?? []) walk(child, predicate, out);
  return out;
}

test("plan parser and labels explain actions, reasons and edit differences", () => {
  const plan = parsePlan(samplePlan());
  assert.ok(plan);
  assert.equal(plan.items.length, 2);
  assert.equal(plan.photoInputs[1].baseline, true);
  assert.equal(plan.verification.items[1].blockers.length, 2);
  assert.equal(parsePlan(null), null);
  assert.equal(parsePlan({ candidateId: "" }), null);
  assert.equal(planActionLabel("add_copy"), "另名副本");
  assert.match(describeEditComparison(plan.items[0].editComparison), /全局参数、LUT/);
  assert.match(describeEditComparison(plan.items[1].editComparison), /目标库暂无同源对象/);
  assert.match(describeEditComparison({ basis: "unreadable", changedGroups: [] }), /无法比较/);
});

test("confirmation page shows target, differences, missing deps, attached revisions and landing paths", async () => {
  const harnessRef = harness();
  const { ctrl, ids, calls, plans } = harnessRef;
  await openCatalog(harnessRef);

  await ctrl.toggleSelection("photo:1");
  await ctrl.toggleSelection("layout:w1");
  assert.deepEqual(ctrl.state().selectedItemIds, ["photo:1", "layout:w1"]);
  assert.equal(ids.get("selective-restore-plan").hidden, false);
  assert.equal(ids.get("selective-restore-plan").disabled, false);

  await ctrl.requestPlan();
  assert.equal(ctrl.state().phase, "confirm");
  assert.equal(plans.length, 1);
  assert.deepEqual(plans[0], {
    candidateId: "cand:1",
    selectedItemIds: ["photo:1", "layout:w1"],
    reconnects: [],
    skippedItemIds: [],
    renames: [],
  });
  assert.equal(ids.get("selective-restore-confirm").hidden, false);
  assert.equal(ids.get("selective-restore-catalog").hidden, true);
  assert.match(ids.get("selective-restore-target").textContent, /目标档库：工作档库（\/data\/target）/);
  assert.match(ids.get("selective-restore-missing").textContent, /缺少所需字体/);
  assert.match(ids.get("selective-restore-missing").textContent, /原片离线或不可读/);
  assert.match(ids.get("selective-restore-missing").textContent, /font_family_probe/);

  const itemRows = ids.get("selective-restore-plan-items").children;
  assert.equal(itemRows.length, 2);
  assert.equal(itemRows[0].dataset.action, "add_variant");
  assert.match(allText(itemRows[0]), /挂为新方案/);
  assert.match(allText(itemRows[0]), /编辑差异：全局参数、LUT/);
  assert.equal(itemRows[1].dataset.action, "add_copy");
  assert.match(allText(itemRows[1]), /另名副本/);
  const blockerEls = walk(itemRows[1], (el) => el.className === "selective-plan-blocker");
  assert.equal(blockerEls.length, 2);
  const reconnectButtons = walk(itemRows[1], (el) => el.className === "selective-plan-reconnect");
  assert.equal(reconnectButtons.length, 1);

  const photoRows = ids.get("selective-restore-plan-photos").children;
  assert.equal(photoRows.length, 2);
  assert.match(photoRows[0].textContent, /照片修订：默认方案/);
  assert.equal(photoRows[1].dataset.attached, "true");
  assert.match(photoRows[1].textContent, /附带照片修订/);
  assert.match(photoRows[1].textContent, /原片基线/);
  assert.equal(photoRows[1].dataset.action, "add_new");

  const resourceRows = ids.get("selective-restore-plan-resources").children;
  assert.equal(resourceRows.length, 2);
  assert.match(resourceRows[0].textContent, /落点 \/photos\/photo-1\.png/);
  assert.match(resourceRows[1].textContent, /同名LUT 2/);
  assert.match(ids.get("selective-restore-removals").textContent, /可能移出的现有内容：无/);
  assert.match(ids.get("selective-restore-plan-note").textContent, /可恢复 1 项，受阻 1 项/);
  assert.equal(ids.get("selective-restore-confirm-submit").disabled, true);

  // 改名：重新生成计划并刷新显示名称。
  await ctrl.renameItem("photo:1", "旧版找回");
  assert.equal(plans.length, 2);
  assert.deepEqual(plans[1].renames, [{ itemId: "photo:1", name: "旧版找回" }]);
  assert.match(allText(ids.get("selective-restore-plan-items").children[0]), /旧版找回/);
  assert.equal(ctrl.state().renames["photo:1"], "旧版找回");

  // 跳过：重新生成计划并反映跳过动作。
  await ctrl.setSkipped("layout:w1", true);
  assert.equal(plans.length, 3);
  assert.deepEqual(plans[2].skippedItemIds, ["layout:w1"]);
  assert.equal(ids.get("selective-restore-plan-items").children[1].dataset.action, "skip");
  assert.match(allText(ids.get("selective-restore-plan-items").children[1]), /已选择跳过/);

  // 重连：记录本次重连路径并重新生成计划，不改动目标库。
  const originalIdentity = "b".repeat(64);
  await ctrl.reconnectOriginal(originalIdentity, "/restored/photo.png");
  assert.equal(plans.length, 4);
  assert.deepEqual(plans[3].reconnects, [
    { kind: "original", identity: originalIdentity, path: "/restored/photo.png" },
  ]);
  assert.equal(ctrl.state().reconnects.length, 1);

  // 选择变化同样重算计划。
  await ctrl.toggleSelection("photo:1", false);
  assert.equal(plans.length, 5);
  assert.deepEqual(plans[4].selectedItemIds, ["layout:w1"]);
  assert.equal(ids.get("selective-restore-plan-items").children.length, 1);

  // 返回选择页后取消/关闭：不产生确认写入调用，状态清空。
  ctrl.backToCatalog();
  assert.equal(ctrl.state().phase, "catalog");
  assert.equal(ids.get("selective-restore-confirm").hidden, true);
  ctrl.close();
  await flush();
  assert.equal(ctrl.state().phase, "closed");
  assert.equal(ctrl.state().candidate, null);
  assert.deepEqual(ctrl.state().selectedItemIds, []);
  assert.equal(ctrl.state().plan.plan, null);
  const writes = calls.filter(([cmd]) =>
    /confirm|publish|commit|restore_apply/.test(cmd),
  );
  assert.equal(writes.length, 0, "取消与关闭不产生写入调用");
  assert.ok(calls.some(([cmd]) => cmd === "prod_selective_restore_close"));
});

test("reconnect picker uses chosen path and regenerates plan; back/close resets plan state", async () => {
  const picked = [];
  const harnessRef = harness({
    pickReconnect: async (blocker) => {
      picked.push(blocker);
      return "/restored/picked.png";
    },
  });
  const { ctrl, ids, plans } = harnessRef;
  await openCatalog(harnessRef);
  await ctrl.toggleSelection("layout:w1");
  await ctrl.requestPlan();
  assert.equal(ctrl.state().phase, "confirm");
  const reconnectButtons = walk(
    ids.get("selective-restore-plan-items"),
    (el) => el.className === "selective-plan-reconnect",
  );
  assert.equal(reconnectButtons.length, 1);
  reconnectButtons[0].dispatch("click");
  await flush();
  assert.equal(picked.length, 1);
  assert.equal(picked[0].dependencyKind, "original");
  assert.equal(picked[0].identity, "b".repeat(64));
  assert.equal(plans.length, 2);
  assert.deepEqual(plans[1].reconnects, [
    { kind: "original", identity: "b".repeat(64), path: "/restored/picked.png" },
  ]);
  assert.equal(ctrl.state().phase, "confirm");

  // 直接关闭确认页：清空选择、改名、跳过与重连，避免影响下一次候选。
  ctrl.close();
  await flush();
  const next = harnessRef;
  await openCatalog(next);
  assert.deepEqual(ctrl.state().selectedItemIds, []);
  assert.deepEqual(ctrl.state().reconnects, []);
  assert.deepEqual(ctrl.state().renames, {});
  assert.deepEqual(ctrl.state().skippedItemIds, []);
  assert.equal(ctrl.state().plan.phase, "idle");
});

test("late plan responses are discarded and stale or changing target forces re-check", async () => {
  const slow = deferred();
  const gateRef = harness({
    planImpl: async (req, callIndex) => {
      if (callIndex === 1) return slow.promise;
      return { ...applyReqToPlan(req), targetLibraryName: "新目标档库", targetLibraryPath: "/data/new" };
    },
  });
  await openCatalog(gateRef);
  await gateRef.ctrl.toggleSelection("photo:1");
  const firstPlan = gateRef.ctrl.requestPlan();
  await tick();
  await gateRef.ctrl.requestPlan();
  assert.equal(gateRef.ctrl.state().phase, "confirm");
  assert.match(gateRef.ids.get("selective-restore-target").textContent, /新目标档库/);
  slow.resolve(samplePlan());
  await firstPlan;
  await flush();
  assert.match(gateRef.ids.get("selective-restore-target").textContent, /新目标档库/);
  assert.equal(gateRef.ids.get("selective-restore-plan-items").children[0].dataset.action, "add_variant");

  // 目标库切换、候选变化或依赖失联：服务端报过期时退回选择页并提示重新核对。
  const staleRef = harness({ planError: new Error("service.stale.selective.candidate_stale") });
  await openCatalog(staleRef);
  await staleRef.ctrl.toggleSelection("photo:1");
  await staleRef.ctrl.requestPlan();
  const staleState = staleRef.ctrl.state();
  assert.equal(staleState.phase, "catalog");
  assert.equal(staleState.plan.phase, "failed");
  assert.match(staleState.error, /已变化|重新核对/);
  assert.equal(staleRef.ids.get("selective-restore-confirm").hidden, true);
  assert.equal(staleRef.ids.get("selective-restore-confirm-submit").hidden, true);
});

test("dialogs template exposes confirmation regions and controls", () => {
  let dir = process.cwd();
  let html = null;
  for (let i = 0; i < 8 && !html; i += 1) {
    const candidate = join(dir, "apps/desktop/src/templates/dialogs.html");
    if (existsSync(candidate)) html = readFileSync(candidate, "utf8");
    else dir = dirname(dir);
  }
  assert.ok(html, "应能定位正式对话框模板");
  const dialog = html.slice(html.indexOf('id="selective-restore-dialog"'));
  for (const id of [
    "selective-restore-plan",
    "selective-restore-confirm",
    "selective-restore-target",
    "selective-restore-missing",
    "selective-restore-plan-items",
    "selective-restore-plan-photos",
    "selective-restore-plan-resources",
    "selective-restore-removals",
    "selective-restore-plan-note",
    "selective-restore-confirm-back",
    "selective-restore-refresh",
    "selective-restore-confirm-submit",
  ]) {
    assert.ok(dialog.includes(`id="${id}"`), `确认页缺少 ${id}`);
  }
});

import test from "node:test";
import assert from "node:assert/strict";
import {
  buildFormalSyncRequest,
  captureSyncSource,
  presentTargets,
  syncFileType,
  syncMaskCandidates,
  syncUnavailableReason,
} from "../../src/shared/sync_confirm.js";

const context = {
  currentId: "p1",
  sourceSha256: "b".repeat(64),
  activationId: 5,
  editContext: 7,
  baseRevision: 3,
  variant: { variantId: "v1", revisionToken: "r1" },
};

test("capture source uses explicit no-record branch only when identity absent", () => {
  const full = captureSyncSource(context);
  assert.equal(full.noRecord, false);
  assert.equal(full.bindingSha256, "b".repeat(64));
  const empty = captureSyncSource({ ...context, variant: null });
  assert.equal(empty.noRecord, true);
});

test("present targets keeps unavailable rows with reasons and lets other valid targets confirm", () => {
  const precheck = {
    rows: [
      {
        photoId: "p2",
        name: "B",
        status: "archiveConfirmed",
        reason: null,
        bindingSha256: "c".repeat(64),
        variants: [
          { variantId: "v2", name: "默认", revision: 4, revisionToken: "r2", current: true },
          { variantId: "v3", name: "高光", revision: 2, revisionToken: "r3", current: false },
        ],
      },
      {
        photoId: "p3",
        name: "C",
        status: "unavailable",
        reason: "archive.token_missing",
        bindingSha256: null,
        variants: [],
      },
    ],
  };
  const presented = presentTargets(precheck, null);
  assert.equal(presented.confirmable, true, "其它有效目标仍可确认");
  assert.equal(presented.rows.length, 2);
  assert.equal(presented.rows[0].chosen, "v2");
  assert.deepEqual(presented.rows[1].chosenIds, [], "失联行默认不纳入写入");
  assert.equal(presented.rows[1].reason, "archive.token_missing");
  assert.equal(presented.unavailable.length, 1);

  const onlyUnavailable = presentTargets({ rows: [precheck.rows[1]] }, null);
  assert.equal(onlyUnavailable.confirmable, false);

  const usable = {
    rows: [precheck.rows[0]],
  };
  assert.equal(presentTargets(usable, null).confirmable, true);
});

test("formal request binds selected variant with exact token and excludes no-record default", () => {
  const precheck = {
    rows: [
      {
        photoId: "p2",
        name: "B",
        status: "archiveConfirmed",
        bindingSha256: "c".repeat(64),
        variants: [
          { variantId: "v2", name: "默认", revision: 4, revisionToken: "r2", current: true },
          { variantId: "v3", name: "高光", revision: 2, revisionToken: "r3", current: false },
        ],
      },
    ],
  };
  const presented = presentTargets(precheck, null);
  const base = {
    workspaceId: "w1",
    sourcePhotoId: "p1",
    targetIds: ["p2"],
  };
  const req = buildFormalSyncRequest(
    base,
    captureSyncSource(context),
    presented.rows,
    { p2: "v3" },
    ["tone.contrast"],
  );
  assert.equal(req.targetVariants.length, 1);
  assert.deepEqual(req.targetVariants[0].expectation, {
    kind: "exact",
    variantId: "v3",
    revision: 2,
    revisionToken: "r3",
  });
  assert.equal(req.targetVariants[0].bindingSha256, "c".repeat(64));
  assert.deepEqual(req.sourceConfirmation, captureSyncSource(context));
  assert.deepEqual(req.film, { keys: [] });
  assert.deepEqual(req.lightColorKeys, []);

  // 无档目标：显式 noRecord，不带方案头。
  const noRecordRows = [
    { photoId: "p3", status: "noRecord", bindingSha256: "d".repeat(64), variants: [] },
  ];
  const req2 = buildFormalSyncRequest(base, captureSyncSource(context), noRecordRows, {}, ["exposure.ev"]);
  assert.deepEqual(req2.targetVariants[0].expectation, { kind: "noRecord" });

  // 缺字段一律不成请求。
  assert.equal(buildFormalSyncRequest(base, captureSyncSource(context), presented.rows, {}, []), null);
  assert.equal(
    buildFormalSyncRequest(base, { ...captureSyncSource(context), bindingSha256: "" }, presented.rows, {}, ["k"]),
    null,
  );
});

test("formal request splits light-color keys from scalar and film keys", () => {
  const base = {
    workspaceId: "w1",
    sourcePhotoId: "p1",
    targetIds: ["p2"],
  };
  const rows = [
    { photoId: "p2", status: "noRecord", bindingSha256: "c".repeat(64), variants: [] },
  ];
  const req = buildFormalSyncRequest(
    base,
    captureSyncSource(context),
    rows,
    {},
    ["tone.contrast", "light.band.red", "light.group.curves", "style.film_grain"],
  );
  assert.deepEqual(req.keys, ["tone.contrast"]);
  assert.deepEqual(req.lightColorKeys, ["light.band.red", "light.group.curves"]);
  assert.deepEqual(req.film, { keys: ["style.film_grain"] });
});

test("同一照片可同步多个确切版本，参考版本自身不会出现在目标里", () => {
  const reference = { ...captureSyncSource(context), sourcePhotoId: "a", variantId: "a1" };
  const precheck = { rows: ["a", "b"].map((photoId) => ({
    photoId, status: "ready", bindingSha256: "e".repeat(64),
    variants: [1, 2].map((revision) => ({
      variantId: photoId + revision, revision, revisionToken: `token-${photoId}-${revision}`,
      current: revision === 1,
    })),
  })) };
  const selected = { a: ["a2"], b: ["b1", "b2"] };
  const targets = presentTargets(precheck, selected, reference);
  assert.deepEqual(targets.rows[0].variants.map((item) => item.variantId), ["a2"]);
  const request = buildFormalSyncRequest({}, reference, targets.rows, selected, ["tone.contrast"]);
  assert.deepEqual(request.targetIds, ["a", "b"]);
  assert.deepEqual(request.targetVariants.map((item) => item.expectation.variantId), ["a2", "b1", "b2"]);
  assert.equal(buildFormalSyncRequest({}, reference, targets.rows, { ...selected, a: ["a1"] }, ["tone.contrast"]), null);
});

test("formal request carries segment sync options and allows segments-only sync", () => {
  const base = { workspaceId: "w1", sourcePhotoId: "p1", targetIds: ["p2"] };
  const rows = [
    { photoId: "p2", status: "noRecord", bindingSha256: "c".repeat(64), variants: [] },
  ];
  const req = buildFormalSyncRequest(
    base,
    captureSyncSource(context),
    rows,
    {},
    [],
    { rawDevelop: true, geometry: false },
  );
  assert.ok(req, "只勾段同步也应成请求");
  assert.deepEqual(req.keys, []);
  assert.deepEqual(req.segments, { rawDevelop: true, geometry: false });
});

test("V3-14/4.1 只选蒙版也能成请求，且只传蒙版 ID 不含轮廓", () => {
  const base = { workspaceId: "w1", sourcePhotoId: "p1", targetIds: ["p2"] };
  const rows = [{
    photoId: "p2",
    name: "b",
    status: "ready",
    bindingSha256: "c".repeat(64),
    variants: [{ variantId: "v2", revision: 1, revisionToken: "r2", current: true }],
  }];
  const req = buildFormalSyncRequest(
    base,
    captureSyncSource(context),
    rows,
    {},
    [],
    {},
    [1, 3],
  );
  assert.ok(req, "只勾蒙版也应成请求");
  assert.deepEqual(req.keys, []);
  assert.deepEqual(req.autoMaskIds, [1, 3]);
  assert.deepEqual(req.segments, { rawDevelop: false, geometry: false });
  // 无蒙版、无键、无段 → 不成请求。
  assert.equal(buildFormalSyncRequest(base, captureSyncSource(context), rows, {}, [], {}, []), null);
});

test("V3-14/4.1 提取可同步蒙版候选：只含启用自动区，不返回轮廓/笔迹", () => {
  const doc = { manual_masks: { version: 1, masks: [
    { id: 7, name: "人物1·面部", enabled: true,
      components: [{ id: 1, enabled: true, geometry: { kind: "automatic", selection: "face", object_id: "obj-9" } }],
      refine: [{ brush: "x" }], params: { "exposure.ev": 1.2 } },
    { id: 8, name: "手绘", enabled: true,
      components: [{ id: 1, enabled: true, geometry: { kind: "drawn", points: [1, 2] } }] },
    { id: 9, name: "停用", enabled: false,
      components: [{ id: 1, enabled: true, geometry: { kind: "automatic", selection: "skin" } }] },
    { id: 10, name: "自动+停用区", enabled: true,
      components: [
        { id: 1, enabled: true, geometry: { kind: "automatic", selection: "person" } },
        { id: 2, enabled: false, geometry: { kind: "automatic", selection: "face" } },
      ] },
  ] } };
  const list = syncMaskCandidates(doc);
  assert.deepEqual(list.map((m) => m.id), [7, 10], "只列启用且有启用自动区的蒙版");
  assert.equal(list[0].name, "人物1·面部");
  assert.deepEqual(list[0].kinds, ["face"]);
  assert.equal(list[0].refined, true, "有补擦笔迹应标记需重新修边");
  assert.equal(list[0].params, 1);
  assert.deepEqual(list[1].kinds, ["person"], "停用自动区不进入种类摘要");
  // 不返回任何轮廓/点/笔迹/object_id/person_id。
  const serialized = JSON.stringify(list);
  for (const leak of ["obj-9", "points", "brush", "object_id", "component"]) {
    assert.ok(!serialized.includes(leak), `候选不应含 ${leak}`);
  }
});

test("V3-14/4.1 无蒙版段或空段返回空候选", () => {
  assert.deepEqual(syncMaskCandidates(null), []);
  assert.deepEqual(syncMaskCandidates({}), []);
  assert.deepEqual(syncMaskCandidates({ manual_masks: { version: 1, masks: [] } }), []);
});

test("组图目标默认采用成员引用版本；仅引用原片且有版本时须显式选定", () => {
  const precheck = {
    rows: [
      {
        photoId: "m1", name: "A.jpg", status: "ready", bindingSha256: "a".repeat(64),
        variants: [
          { variantId: "v1", name: "默认", revision: 2, revisionToken: "t1", current: true },
          { variantId: "v2", name: "高光", revision: 1, revisionToken: "t2", current: false },
        ],
        preferredVariantId: "v2",
      },
      {
        photoId: "m2", name: "B.jpg", status: "ready", bindingSha256: "b".repeat(64),
        variants: [{ variantId: "v3", name: "默认", revision: 1, revisionToken: "t3", current: true }],
        preferredVariantId: null,
      },
      {
        photoId: "m3", name: "C.jpg", status: "noRecord", bindingSha256: "c".repeat(64),
        variants: [], preferredVariantId: null,
      },
      {
        photoId: "m4", name: "D.jpg", status: "unavailable", reason: "source.unavailable",
        bindingSha256: null, variants: [],
      },
    ],
  };
  const presented = presentTargets(precheck, null, null, { namedSet: true });
  assert.deepEqual(presented.rows[0].chosenIds, ["v2"]);
  assert.equal(presented.rows[0].needsChoice, false);
  assert.deepEqual(presented.rows[1].chosenIds, []);
  assert.equal(presented.rows[1].needsChoice, true);
  assert.deepEqual(presented.rows[2].chosenIds, [null], "无档目标按首次保存默认带入");
  assert.deepEqual(presented.rows[3].chosenIds, [], "失联成员保留行但不阻挡其余有效行");
  assert.equal(presented.needsSelection, true);
  assert.equal(presented.confirmable, false);

  const chosen = presentTargets(precheck, { m2: ["v3"] }, null, { namedSet: true });
  assert.equal(chosen.needsSelection, false);
  assert.equal(chosen.confirmable, true);
  assert.deepEqual(chosen.rows[1].chosenIds, ["v3"]);

  const excludedSource = presentTargets(
    precheck,
    null,
    { sourcePhotoId: "m1", variantId: "v2" },
    { namedSet: true },
  );
  assert.deepEqual(excludedSource.rows[0].variants.map((v) => v.variantId), ["v1"]);
  assert.deepEqual(excludedSource.rows[0].chosenIds, [], "参考版本自身不进目标，同文件其它版本可选");
});

test("重复组图引用按文件键合并为一行，同文件不同版本分别列出，同内容不同文件各自保留", () => {
  const variants = [
    { variantId: "v1", name: "默认", revision: 2, revisionToken: "t1", current: true },
    { variantId: "v2", name: "高光", revision: 1, revisionToken: "t2", current: false },
  ];
  const row = (photoId, fileKey, location, preferredVariantId) => ({
    photoId,
    name: "A.jpg",
    location,
    fileKey,
    status: "ready",
    bindingSha256: "s".repeat(64),
    variants,
    preferredVariantId,
  });
  const precheck = {
    rows: [
      row("m1", "file-a", "组一/子目录", "v1"),
      row("m2", "file-a", "组一/子目录", "v1"),
      row("m3", "file-b", "组二/别处", "v1"),
    ],
  };
  const presented = presentTargets(precheck, null, null, { namedSet: true });
  assert.equal(presented.rows.length, 2, "两个重复引用合并成一行，不同文件各自一行");
  assert.equal(presented.rows[0].photoId, "m1");
  assert.equal(presented.rows[0].location, "组一/子目录");
  assert.equal(presented.rows[0].fileKey, "file-a");
  assert.deepEqual(presented.rows[0].chosenIds, ["v1"]);
  assert.equal(presented.rows[1].fileKey, "file-b");
  assert.equal(presented.rows[1].location, "组二/别处");

  const twoVersions = {
    rows: [
      row("m1", "file-a", "组一", "v1"),
      row("m2", "file-a", "组一", "v2"),
    ],
  };
  const merged = presentTargets(twoVersions, null, null, { namedSet: true });
  assert.equal(merged.rows.length, 1);
  assert.deepEqual(merged.rows[0].chosenIds, ["v1", "v2"], "同文件的两个版本分别列出");
  const source = {
    sourcePhotoId: "source", bindingSha256: "a".repeat(64), noRecord: false,
    variantId: "s1", revision: 1, revisionToken: "st", activationId: 1, editContext: 1,
  };
  const request = buildFormalSyncRequest({ workspaceId: "w" }, source, merged.rows, {}, ["tone.contrast"]);
  assert.deepEqual(request.targetIds, ["m1"], "重复引用只写一次");
  assert.deepEqual(request.targetVariants.map((entry) => entry.expectation.variantId), ["v1", "v2"]);

  const rawDuplicate = buildFormalSyncRequest({ workspaceId: "w" }, source, [
    { ...row("m1", "file-a", "组一", "v1"), chosenIds: ["v1"] },
    { ...row("m2", "file-a", "组一", "v1"), chosenIds: ["v1"] },
    { ...row("m3", "file-b", "组二", "v1"), chosenIds: ["v1"] },
  ], {}, ["tone.contrast"]);
  assert.deepEqual(rawDuplicate.targetIds, ["m1", "m3"]);
  assert.equal(rawDuplicate.targetVariants.length, 2, "同内容不同文件各自保留");
});

test("参考文件按文件键排除来源版本，同内容不同文件不会被误排除", () => {
  const variants = [
    { variantId: "v1", name: "默认", revision: 2, revisionToken: "t1", current: true },
    { variantId: "v2", name: "高光", revision: 1, revisionToken: "t2", current: false },
  ];
  const row = (photoId, fileKey) => ({
    photoId, name: "A.jpg", location: "目录", fileKey, status: "ready",
    bindingSha256: "s".repeat(64), variants, preferredVariantId: "v1",
  });
  const precheck = {
    rows: [
      row("src", "file-a"),
      row("dup", "file-a"),
      row("other", "file-c"),
    ],
  };
  const presented = presentTargets(
    precheck,
    null,
    { sourcePhotoId: "src", variantId: "v1" },
    { namedSet: true },
  );
  assert.equal(presented.rows.length, 2, "参考文件仅剩其它版本可显式选择；不同文件保留");
  assert.deepEqual(presented.rows[0].variants.map((v) => v.variantId), ["v2"]);
  assert.deepEqual(presented.rows[0].chosenIds, []);
  assert.equal(presented.rows[1].photoId, "other");
  assert.deepEqual(presented.rows[1].chosenIds, ["v1"]);
});

test("不可用原因与文件类型给出可读说明", () => {
  assert.equal(syncUnavailableReason("source.changed"), "原片内容已变化");
  assert.equal(syncUnavailableReason("archive.token_missing"), "版本缺少修订令牌");
  assert.equal(syncUnavailableReason("service.fault.unknown"), "service.fault.unknown");
  assert.equal(syncUnavailableReason(null), "档库不可用");
  assert.equal(syncFileType("A.NEF"), "RAW");
  assert.equal(syncFileType("B.jpg"), "JPEG");
  assert.equal(syncFileType("C.heic"), "HEIC");
});

test("正式请求携带显式 LUT 选择与可复用全图创意键，缺省保持未选", () => {
  const presented = presentTargets({
    rows: [{
      photoId: "p2", name: "B.jpg", location: "dir", fileKey: "file-b", status: "ready",
      bindingSha256: "s".repeat(64), variants: [], currentVariantId: null,
    }],
  }, null);
  const base = { workspaceId: "w" };
  const source = captureSyncSource(context);
  const plain = buildFormalSyncRequest(base, source, presented.rows, {}, ["exposure.ev"]);
  assert.equal(plain.lut, "unselected");
  assert.deepEqual(plain.creativeKeys, []);
  assert.deepEqual(plain.portraitKeys, []);
  assert.deepEqual(plain.portraitTargets, []);

  const rich = buildFormalSyncRequest(
    base, source, presented.rows, {}, ["exposure.ev"], {}, [], {
      lutFromSource: true,
      creativeKeys: ["style.color.gradient", "style.fx.vignette"],
    },
  );
  assert.equal(rich.lut, "from_source");
  assert.deepEqual(rich.creativeKeys, ["style.color.gradient", "style.fx.vignette"]);

  const portraitTargets = [{
    photoId: "p2", variantId: null, sourceEntryId: "e1", action: "new", point: [0.5, 0.5],
  }];
  const portraitOnly = buildFormalSyncRequest(base, source, presented.rows, {}, [], {}, [], {
    portraitKeys: ["portrait.e1.tone"],
    portraitTargets,
  });
  assert.ok(portraitOnly, "只选人像强度也能构成请求");
  assert.deepEqual(portraitOnly.portraitKeys, ["portrait.e1.tone"]);
  assert.deepEqual(portraitOnly.portraitTargets, portraitTargets);

  const lutOnly = buildFormalSyncRequest(base, source, presented.rows, {}, [], {}, [], {
    lutFromSource: true,
  });
  assert.ok(lutOnly, "只选 LUT 也能构成请求");
  assert.deepEqual(lutOnly.keys, []);
  assert.equal(lutOnly.lut, "from_source");

  const creativeOnly = buildFormalSyncRequest(base, source, presented.rows, {}, [], {}, [], {
    creativeKeys: ["style.fx.fade"],
  });
  assert.ok(creativeOnly, "只选可复用创意项也能构成请求");
  assert.deepEqual(creativeOnly.creativeKeys, ["style.fx.fade"]);
  assert.equal(
    buildFormalSyncRequest(base, source, presented.rows, {}, [], {}, [], {}),
    null,
    "没有任何项目时不构成请求",
  );
});

test("V4-10/9 正式请求携带逐行普通项目冲突策略，缺省为空", () => {
  const presented = presentTargets({
    rows: [{
      photoId: "p2", name: "B.jpg", status: "ready", bindingSha256: "s".repeat(64),
      variants: [{ variantId: "v2", name: "默认", revision: 1, revisionToken: "t2", current: true }],
    }],
  }, null);
  const base = { workspaceId: "w" };
  const source = captureSyncSource(context);
  const rowActions = [{ photoId: "p2", variantId: "v2", action: "newVersion" }];
  const withConflict = buildFormalSyncRequest(
    base, source, presented.rows, {}, ["exposure.ev"], {}, [], { rowActions },
  );
  assert.deepEqual(withConflict.rowActions, rowActions);
  const plain = buildFormalSyncRequest(base, source, presented.rows, {}, ["exposure.ev"]);
  assert.deepEqual(plain.rowActions, []);
});

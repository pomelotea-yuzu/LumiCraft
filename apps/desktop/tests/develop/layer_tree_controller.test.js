// V3-22 · 图层树控制器的确定性测试：wire 转换、选择投影、结构编辑、
// 复制换底隔离、剪贴/背景/修复关系校验、在途回执过期。

import test from "node:test";
import assert from "node:assert/strict";
import {
  initialTree,
  treeFromWire,
  treeToWire,
  nodeKind,
  isEffect,
  isContent,
  flatRows,
  allNodes,
  findNode,
  primaryPhoto,
  validateTree,
  createLayerTreeController,
  ROOT_ID,
} from "../../src/develop/layer_tree_controller.js";

function treeWith(ids) {
  const t = initialTree();
  t.root.children = ids.map((id) => ({
    id,
    name: `n${id}`,
    content: { kind: "photo", source: { CurrentPhoto: { instance: true, subject_cutout: false } } },
    visible: true,
    locked: false,
    opacity: 100,
    blend: "Normal",
    children: [],
  }));
  return t;
}

test("wire 往返：外部标记枚举归一并可还原", () => {
  const wire = {
    version: 1,
    enabled: true,
    template: "",
    root: {
      id: 1,
      name: "整幅作品",
      kind: "Root",
      visible: true,
      opacity: 100,
      transform: {},
      children: [
        {
          id: 2,
          name: "人物",
          kind: { Photo: { CurrentPhoto: { instance: false, subject_cutout: true } } },
          visible: true,
          opacity: 100,
          transform: {},
          children: [],
        },
      ],
    },
  };
  const inner = treeFromWire(wire);
  assert.equal(nodeKind(inner.root), "root");
  assert.equal(nodeKind(inner.root.children[0]), "photo");
  const back = treeToWire(inner);
  assert.equal(back.root.kind, "Root");
  assert.ok(back.root.children[0].kind.Photo);
  assert.equal(back.root.children[0].kind.Photo.CurrentPhoto.subject_cutout, true);
});

test("flatRows 反向展示且效果行缩进", () => {
  const t = treeWith([2, 3]);
  t.root.children[0].children.push({
    id: 4,
    name: "调整",
    content: { kind: "adjustment", params: {} },
    visible: true,
    opacity: 100,
    blend: "Normal",
    children: [],
  });
  const rows = flatRows(t);
  assert.deepEqual(rows.map((r) => [r.node.id, r.depth]), [[2, 0], [4, 1], [3, 0]]);
  assert.ok(isEffect(rows[1].node));
  assert.ok(isContent(rows[0].node));
});

test("primaryPhoto 找主节点不看实例", () => {
  const t = treeWith([5, 6]);
  t.root.children[0].content.source.CurrentPhoto.instance = false;
  assert.equal(primaryPhoto(t).id, 5);
});

test("validateTree 拒绝剪贴不紧邻、悬空背景、修复非照片", () => {
  const t = treeWith([2, 3, 4]);
  t.root.children[2].clip_to = 2; // 隔了 3，非紧邻
  assert.equal(validateTree(t), "layer_composition.clip_target");

  const t2 = treeWith([2, 3]);
  t2.root.children[0].background_for = 999;
  assert.equal(validateTree(t2), "layer_composition.background_target");

  const t3 = treeWith([2]);
  t3.root.children.push({
    id: 9,
    name: "修复",
    content: { kind: "repair", ref: { photo_id: 999, object_id: "r", content_id: "c" } },
    visible: true,
    opacity: 100,
    blend: "Normal",
    children: [],
  });
  assert.equal(validateTree(t3), "layer_composition.repair_target");
  t3.root.children[1].content.ref.photo_id = 2;
  t3.root.children[1].content.ref.object_id = "";
  assert.equal(validateTree(t3), "layer_composition.mask_ref", "修复记录必须有对象引用");
});

test("查看操作不写历史：选择/单看/折叠只改内存", () => {
  let commits = 0;
  const t = treeWith([2, 3]);
  const c = createLayerTreeController({
    currentTree: () => t,
    applyTree: async () => { commits += 1; return true; },
    status: () => {},
  });
  c.select(3, "mask");
  c.setSolo(3);
  c.toggleFold(3);
  assert.equal(c.state.selected, 3);
  assert.equal(c.state.target, "mask");
  assert.equal(commits, 0, "查看操作不写历史");
});

test("rename/显隐/透明度：一次动作一次补丁", async () => {
  let current = treeWith([2, 3]);
  const patches = [];
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { patches.push(next); current = next; return true; },
    status: () => {},
  });
  await c.rename(2, "人物");
  assert.equal(findNode(current, 2).name, "人物");
  await c.setFlag(2, "locked", true);
  assert.equal(findNode(current, 2).locked, true);
  await c.setOpacity(3, 60);
  assert.equal(findNode(current, 3).opacity, 60);
  assert.equal(patches.length, 3);
});

test("duplicate 副本分配新 ID，原节点不变", async () => {
  let current = treeWith([2, 3]);
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { current = next; return true; },
    status: () => {},
  });
  await c.duplicate(3);
  assert.equal(current.root.children.length, 3);
  const copy = current.root.children[2];
  assert.notEqual(copy.id, 3, "副本拿到新 ID");
  assert.ok(copy.id > 3);
  assert.equal(findNode(current, 3).id, 3, "原节点不变");
});

test("duplicate 组副本重映内部剪贴到副本对应层", async () => {
  let current = treeWith([2]);
  const group = {
    id: 10,
    name: "组",
    content: { kind: "group" },
    visible: true, opacity: 100, blend: "Normal", children: [
      { id: 11, name: "底", content: { kind: "photo", source: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
      { id: 12, name: "纹理", content: { kind: "photo", source: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", clip_to: 11, children: [] },
    ],
  };
  current.root.children.push(group);
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { current = next; return true; },
    status: () => {},
  });
  await c.duplicate(10);
  const copy = current.root.children[2];
  const copyClip = copy.children[1];
  assert.notEqual(copyClip.id, 12);
  assert.equal(copyClip.clip_to, copy.children[0].id, "副本剪贴指向副本内对应层");
  assert.equal(findNode(current, 12).clip_to, 11, "原组剪贴不变");
});

test("duplicate 单独复制主体解除背景关联", async () => {
  let current = treeWith([2]);
  current.root.children[0].content = { kind: "photo", source: { CurrentPhoto: { instance: false, subject_cutout: false } } };
  current.root.children.push({
    id: 99, name: "背景", content: { kind: "solid", color: [0,0,0] },
    visible: true, opacity: 100, blend: "Normal", children: [],
  });
  current.root.children[0].background_for = 99;
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { current = next; return true; },
    status: () => {},
  });
  await c.duplicate(2, { detachBackground: true });
  assert.equal(findNode(current, 2).background_for, 99, "原主体关联不变");
  const copy = current.root.children[1];
  assert.notEqual(copy.id, 2);
  assert.equal(copy.background_for, undefined, "副本解除关联");
});

test("group/ungroup 与在途回执过期", async () => {
  let current = treeWith([2, 3]);
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { current = next; return true; },
    status: () => {},
  });
  await c.group([2, 3]);
  assert.equal(nodeKind(current.root.children[0]), "group");
  assert.equal(current.root.children[0].children.length, 2);
  await c.ungroup(current.root.children[0].id);
  assert.equal(current.root.children.length, 2);

  // 过期回执：applyTree 前代次变化 → 不落新代次。
  let accepted = 0;
  const c2 = createLayerTreeController({
    currentTree: () => treeWith([2, 3]),
    applyTree: async () => { c2.invalidate(); accepted += 1; return true; },
    status: () => {},
  });
  const result = await c2.rename(2, "过期");
  assert.equal(result, null, "代次变化的回执被丢弃");
});

function ctrl(get, set, msgs = []) {
  return createLayerTreeController({
    currentTree: get,
    applyTree: async (next) => { set(next); return true; },
    status: (m) => msgs.push(m),
  });
}

test("2.2 主节点保护：删除被拒，隐藏允许", async () => {
  let current = initialTree();
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  assert.equal(c.isPrimary(2), true);
  await c.remove(2);
  assert.equal(current.root.children.length, 1, "主节点未被删除");
  assert.ok(msgs.some((m) => m.includes("主节点")));
  await c.setFlag(2, "visible", false);
  assert.equal(findNode(current, 2).visible, false);
});

test("2.2 剪贴到紧邻下方、再次点击解除", async () => {
  let current = treeWith([2, 3]);
  const c = ctrl(() => current, (n) => { current = n; });
  await c.setClip(3);
  assert.equal(findNode(current, 3).clip_to, 2);
  await c.setClip(3);
  assert.equal(findNode(current, 3).clip_to, undefined);
});

test("2.2 锁定冲突：编组整体拒绝", async () => {
  let current = treeWith([2, 3]);
  current.root.children[0].locked = true;
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  await c.group([2, 3]);
  assert.equal(current.root.children.length, 2, "锁定对象参与，未编组");
  assert.ok(msgs.some((m) => m.includes("锁定")));
});

test("2.2 指定背景关联", async () => {
  let current = treeWith([2, 3]);
  current.root.children[1].content = { kind: "solid", color: [0,0,0] };
  const c = ctrl(() => current, (n) => { current = n; });
  await c.setBackgroundFor(3, 2);
  assert.equal(findNode(current, 3).background_for, 2);
});

test("3.2 调整层挂在选中对象下，目标由父节点隐含", async () => {
  let current = treeWith([2, 3]);
  const c = ctrl(() => current, (n) => { current = n; });
  c.select(2);
  await c.addAdjustment({ exposure_ev: 0.3, highlights: 0, shadows: 0, temperature: 0, tint: 0, saturation: 0, soften_permille: 0 });
  const photo = findNode(current, 2);
  assert.equal(photo.children.length, 1);
  assert.equal(nodeKind(photo.children[0]), "adjustment");
  assert.equal(photo.children[0].content.params.exposure_ev, 0.3);
  // 选效果行再加调整 → 挂到根（整幅作品），不嵌套在效果下。
  c.select(photo.children[0].id);
  await c.addAdjustment();
  assert.equal(current.root.children.at(-1).content.kind, "adjustment");
});

test("3.3 修复层只属于照片，四种工具共用引用", async () => {
  let current = treeWith([2, 3]);
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  await c.addRepair(2);
  assert.equal(findNode(current, 2).children.length, 0, "无修复对象引用不创建图层修复记录");
  assert.ok(msgs.some((m) => m.includes("修复") && m.includes("工具")));
  await c.addRepair(2, "repair-obj", "repair-c");
  assert.equal(findNode(current, 2).children.length, 1);
  assert.equal(nodeKind(findNode(current, 2).children[0]), "repair");
  const ref = findNode(current, 2).children[0].content.ref;
  assert.equal(ref.photo_id, 2);
  assert.equal(ref.object_id, "repair-obj");
  // 非照片节点拒绝。
  await c.addRepair(999);
  assert.ok(msgs.some((m) => m.includes("照片")));
});

test("4.1 换底草稿：取消不写历史、采用只替换指定背景", async () => {
  let current = treeWith([2]);
  current.root.children[0].content = { kind: "photo", source: { CurrentPhoto: { instance: false, subject_cutout: false } } };
  current.root.children[0].mask = { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 };
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  const bg = { id: 99, name: "街景", content: { kind: "solid", color: [0,0,0] }, visible: true, opacity: 100, blend: "Normal", children: [] };
  // 建立已有背景关联（自底向上存储：背景紧贴主体下方）
  current.root.children.unshift({ ...bg, background_for: 2 });
  const before = JSON.stringify(current);
  c.tryReplaceBackground(2, { ...bg, name: "新背景" });
  assert.equal(JSON.stringify(current), before, "草稿不改作品");
  c.cancelDraft();
  assert.equal(JSON.stringify(current), before, "取消不写历史");
  // 再次草稿并采用
  const draft = c.tryReplaceBackground(2, { ...bg, name: "新背景" });
  c.confirmCandidateFrame(draft.candidateGen, true);
  await c.commitBackground();
  const subject = findNode(current, 2);
  const attached = current.root.children.find((n) => n.background_for === 2);
  assert.equal(attached.name, "新背景", "只替换指定背景");
  assert.equal(subject.id, 2, "主体不变");
  assert.equal(current.root.children.length, 2, "其他内容层数量不变");
});

test("4.1 换底冲突：锁定主体拒绝草稿", () => {
  let current = treeWith([2]);
  current.root.children[0].locked = true;
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  c.tryReplaceBackground(2, { name: "bg" });
  assert.equal(c.state.draft, null);
  assert.ok(msgs.some((m) => m.includes("锁定")));
});

test("4.1 换底停用旧匹配：取消保留原状态，采用后停用且保留来源", async () => {
  let current = treeWith([2]);
  current.root.children[0].mask = { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 };
  current.root.children[0].children.push({
    id: 9,
    name: "匹配光色 · 旧底",
    content: { kind: "adjustment", params: { exposure_ev: 0.5, match_source: "旧底" } },
    visible: true,
    opacity: 100,
    blend: "Normal",
    children: [],
  });
  const c = ctrl(() => current, (n) => { current = n; });
  const bg = { id: 99, name: "新背景", content: { kind: "solid", color: [0, 0, 0] }, visible: true, opacity: 100, blend: "Normal", children: [] };
  c.tryReplaceBackground(2, bg);
  c.cancelDraft();
  assert.equal(findNode(current, 9).visible, true, "取消换底恢复旧匹配状态");
  const draft = c.tryReplaceBackground(2, bg);
  c.confirmCandidateFrame(draft.candidateGen, true);
  await c.commitBackground();
  const row = findNode(current, 9);
  assert.equal(row.visible, false, "采用换底后旧匹配默认停用");
  assert.equal(row.content.params.exposure_ev, 0.5, "旧匹配参数保留");
  assert.equal(row.content.params.match_source, "旧底", "来源标记保留");
});

test("4.2 投影设置整步提交，关闭保留其他字段", async () => {
  let current = treeWith([2]);
  const c = ctrl(() => current, (n) => { current = n; });
  await c.setShadow(2, { enabled: true, offset_x_permille: 300, offset_y_permille: 400, blur_permille: 20, color: [0,0,0], density_percent: 80 });
  const sh = findNode(current, 2).shadow;
  assert.equal(sh.enabled, true);
  assert.equal(sh.offset_x_permille, 300);
  await c.setShadow(2, { ...sh, enabled: false });
  assert.equal(findNode(current, 2).shadow.enabled, false);
  assert.equal(findNode(current, 2).shadow.offset_x_permille, 300, "关闭不抹参数");
});

test("4.3 采用匹配：只采用选中分项、带来源标记、可单独停用", async () => {
  let current = treeWith([2]);
  const c = ctrl(() => current, (n) => { current = n; });
  await c.adoptMatch(2, { exposure_ev: 0.5, temperature: 0, tint: 0 }, "bg-A");
  const row = findNode(current, 2).children[0];
  assert.equal(nodeKind(row), "adjustment");
  assert.equal(row.content.params.exposure_ev, 0.5);
  assert.equal(row.content.params.temperature, 0);
  assert.equal(row.content.params.match_source, "bg-A");
  await c.setFlag(row.id, "visible", false);
  assert.equal(findNode(current, row.id).visible, false, "停用不影响参数");
  assert.equal(findNode(current, row.id).content.params.exposure_ev, 0.5);
});

test("5.4 拖动末值一次提交：中间候选不记步", async () => {
  let current = treeWith([2]);
  let commits = 0;
  const c = ctrl(() => current, (n) => { commits += 1; current = n; });
  // 模拟拖动：多次候选只把末值提交一次（手势草稿由调用方合并，控制器只接末值）。
  await c.setTransform(2, { center_x_permille: 520 });
  await c.setTransform(2, { center_x_permille: 560 });
  await c.setTransform(2, { center_x_permille: 600 });
  assert.equal(findNode(current, 2).transform.center_x_permille, 600);
  assert.equal(commits, 3, "每次控制器调用一次提交；手势合并由调用方做（末值一次）");
});

test("5.4 过期帧：代次变化后旧提交被丢弃", async () => {
  let current = treeWith([2]);
  let live = true;
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (n) => { current = n; if (!live) c.invalidate(); return true; },
    status: () => {},
  });
  live = false;
  const result = await c.setOpacity(2, 30);
  assert.equal(result, null, "代次变化的回执不落到新选择");
});

test("V4-18/6 编组按原列表次序而不是 ID 次序", async () => {
  let current = treeWith([2, 9, 5]);
  const c = ctrl(() => current, (n) => { current = n; });
  await c.group([2, 5, 9]);
  assert.deepEqual(current.root.children[0].children.map((n) => n.id), [2, 9, 5]);
});

test("V4-18/6 剪贴关系被破坏时拒绝重排，保留原确认序", async () => {
  let current = treeWith([2, 3, 4]);
  current.root.children[1].clip_to = 2;
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  await c.reorder(4, 3);
  assert.deepEqual(current.root.children.map((n) => n.id), [2, 3, 4], "拒绝破坏剪贴的重排");
  assert.ok(msgs.some((m) => m.includes("剪贴")));
});

test("V4-18/6 有效关联背景与主体成对保护，跨组单独移动被拒", async () => {
  let current = treeWith([2, 3, 4]);
  current.root.children[0].background_for = 3;
  current.root.children[1].mask = { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 };
  current.root.children.push({
    id: 10, name: "组", content: { kind: "group" },
    visible: true, opacity: 100, blend: "Normal", children: [],
  });
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  await c.moveNode(2, { kind: "inside", targetId: 10 });
  assert.equal(current.root.children[0].id, 2, "背景未单独跨组");
  assert.ok(msgs.some((m) => m.includes("成对")));
  await c.moveNode(3, { kind: "inside", targetId: 10 });
  assert.equal(current.root.children.some((n) => n.id === 3), true, "主体未单独跨组");
  await c.clearBackgroundFor(2);
  assert.equal(findNode(current, 2).background_for, undefined, "解除关联后可单独移动");
  await c.moveNode(2, { kind: "inside", targetId: 10 });
  assert.equal(findNode(current, 2)?.id, 2);
  assert.equal(findNode(current, 10).children[0].id, 2, "解除后可移入组");
});

test("V4-18/6 锁定祖先与带效果组拒绝结构变动", async () => {
  let current = treeWith([2, 3]);
  current.root.children.push({
    id: 10, name: "组", content: { kind: "group" }, locked: true,
    visible: true, opacity: 100, blend: "Normal", children: [
      { id: 11, name: "子层", content: { kind: "photo", source: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
    ],
  });
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  await c.moveNode(11, { kind: "outside" });
  assert.equal(current.root.children[2].children.length, 1, "锁定祖先下的子层未移出");
  assert.ok(msgs.some((m) => m.includes("锁定")));

  current.root.children[2].locked = false;
  current.root.children[2].children.push({
    id: 12, name: "调整", content: { kind: "adjustment", params: {} },
    visible: true, opacity: 100, blend: "Normal", children: [],
  });
  msgs.length = 0;
  await c.ungroup(10);
  assert.equal(findNode(current, 10)?.id, 10, "带效果组未解组");
  assert.ok(msgs.some((m) => m.includes("效果")));
});

test("V4-18/9 调整层作用对象显式切换与带蒙版范围核对", async () => {
  let current = treeWith([2]);
  current.root.children.push({
    id: 10, name: "组", content: { kind: "group" },
    visible: true, opacity: 100, blend: "Normal", children: [
      { id: 11, name: "子照片", content: { kind: "photo", source: { CurrentPhoto: { instance: true, subject_cutout: false } } }, visible: true, opacity: 100, blend: "Normal", children: [] },
    ],
  });
  const msgs = [];
  const c = ctrl(() => current, (n) => { current = n; }, msgs);
  await c.setAdjustmentTarget(2, 10);
  assert.equal(findNode(current, 2).id, 2, "无调整层时拒绝");
  c.select(2);
  await c.addAdjustment({ exposure_ev: 0.5 });
  const adj = findNode(current, 2).children[0];
  assert.equal(findNode(current, 2).children.length, 1, "默认挂在选中内容层下");

  await c.setMask(adj.id, { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 });
  await c.setAdjustmentTarget(adj.id, 10);
  assert.equal(findNode(current, adj.id)?.id, adj.id, "带蒙版改目标须明确选择范围处理");
  assert.ok(msgs.some((m) => m.includes("蒙版")));
  const projected = {
    object_id: "m2", content_id: "c2", enabled: true, inset: 0, smooth: 0, feather: 0,
    defringe: false,
    detached_transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
    relative_transform: null,
  };
  await c.setAdjustmentTarget(adj.id, 10, { mask: projected });
  const moved = findNode(current, 10).children.find((n) => n.id === adj.id);
  assert.ok(moved, "投影原范围后可改到组");
  assert.equal(moved.mask.object_id, "m2");
  assert.equal(moved.mask.content_id, "c2");
  await c.setAdjustmentTarget(adj.id, 1, { mask: "remove" });
  const atRoot = current.root.children.find((n) => n.id === adj.id);
  assert.ok(atRoot, "移除蒙版后可改到整幅合成");
  assert.equal(atRoot.mask, undefined, "明确移除蒙版作用于完整目标");
  await c.setMask(adj.id, { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 });
  await c.clearMask(adj.id);
  await c.setAdjustmentTarget(adj.id, 10);
  assert.equal(findNode(current, 10).children.some((n) => n.id === adj.id), true, "无蒙版可直接改目标");
  await c.setAdjustmentParams(adj.id, { exposure_ev: -0.5, saturation: 0.2 });
  assert.equal(findNode(current, adj.id).content.params.exposure_ev, -0.5);
  assert.equal(findNode(current, adj.id).content.params.saturation, 0.2);
});

test("V4-18/11 只有最新正常候选帧可解锁采用，检查底与失败回执不能解锁", async () => {
  let current = treeWith([2]);
  current.root.children[0].mask = { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 };
  const c = ctrl(() => current, (n) => { current = n; });
  const bg = { id: 99, name: "街景", content: { kind: "solid", color: [0, 0, 0] }, visible: true, opacity: 100, blend: "Normal", children: [] };
  const d1 = c.tryReplaceBackground(2, bg);
  assert.equal(c.confirmCandidateFrame(d1.candidateGen - 1, true), false, "旧代次不能解锁");
  await c.commitBackground();
  assert.equal(current.root.children.length, 1, "未确认帧不采用");

  c.setCandidateCheckBase("dark");
  assert.equal(c.confirmCandidateFrame(d1.candidateGen, true), false, "切检查底后旧候选不再解锁");
  const dark = c.state.draft;
  assert.equal(c.confirmCandidateFrame(dark.candidateGen, true), false, "检查底帧即使最新也不能解锁");
  await c.commitBackground();
  assert.equal(current.root.children.length, 1, "检查底不能解锁采用");

  c.setCandidateCheckBase("none");
  const restored = c.state.draft;
  assert.equal(c.confirmCandidateFrame(restored.candidateGen, true), true, "返回正常合成帧后可解锁");
  await c.commitBackground();
  assert.equal(current.root.children.length, 2, "返回正常合成帧后可一步采用");

  const d2 = c.tryReplaceBackground(2, { ...bg, name: "海边" });
  c.markCandidateFailed(d2.candidateGen, "候选帧失败");
  await c.commitBackground();
  assert.equal(current.root.children.find((n) => n.background_for === 2).name, "街景", "最新候选失败保留原底");
  const oldBgId = current.root.children.find((n) => n.background_for === 2).id;
  const d3 = c.tryReplaceBackground(2, { ...bg, name: "海边" });
  c.confirmCandidateFrame(d3.candidateGen, true);
  await c.commitBackground();
  const adopted = current.root.children.find((n) => n.background_for === 2);
  assert.equal(adopted.name, "海边", "重试后可确认最新候选");
  assert.equal(adopted.id, oldBgId, "沿用已有背景层身份");
});

test("FIX10 重命名在途改透明度：串行提交且最终树同时保留两处改动", async () => {
  let current = treeWith([2, 3]);
  const sent = [];
  const pending = [];
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: (next) => {
      sent.push(structuredClone(next));
      return new Promise((resolve) => {
        pending.push(() => { current = next; resolve(true); });
      });
    },
    status: () => {},
  });
  const tick = () => new Promise((resolve) => setImmediate(resolve));
  const first = c.rename(2, "人物");
  const second = c.setOpacity(2, 40);
  await tick();
  assert.equal(pending.length, 1, "第二个动作必须等第一个提交结束");
  assert.equal(sent.length, 1);
  pending.shift()();
  await tick();
  assert.equal(sent.length, 2, "第二次提交基于第一次成功后的树");
  pending.shift()();
  await Promise.all([first, second]);
  assert.equal(sent[0].root.children[0].name, "人物");
  assert.equal(sent[0].root.children[0].opacity, 100);
  assert.equal(sent[1].root.children[0].name, "人物", "透明度提交不得丢掉在途改名");
  assert.equal(sent[1].root.children[0].opacity, 40);
  assert.equal(findNode(current, 2).name, "人物");
  assert.equal(findNode(current, 2).opacity, 40);
  assert.equal(c.state.busy, false);
});

test("FIX10 松手立刻改选：提交仍落在原节点，改选不被回拨", async () => {
  let current = treeWith([2, 3]);
  const sent = [];
  let release;
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: (next, origin) => {
      sent.push({ next: structuredClone(next), origin });
      return new Promise((resolve) => {
        release = () => { current = next; resolve(true); };
      });
    },
    status: () => {},
  });
  c.select(2);
  const pendingCommit = c.setTransform(2, { center_x_permille: 620 });
  c.select(3); // 松手后立即改选另一层
  await Promise.resolve();
  release();
  await pendingCommit;
  assert.equal(sent.length, 1);
  assert.equal(findNode(current, 2).transform.center_x_permille, 620, "变换落在手势原对象");
  assert.equal(findNode(current, 3).transform, undefined, "不得误落到新选择");
  assert.equal(c.state.selected, 3, "改选保持不变");
});

test("FIX10 连续两次添层：第二次基于第一次结果，两节点都在最终树", async () => {
  let current = treeWith([2]);
  const sent = [];
  const pending = [];
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: (next) => {
      sent.push(structuredClone(next));
      return new Promise((resolve) => {
        pending.push(() => { current = next; resolve(true); });
      });
    },
    status: () => {},
  });
  const tick = () => new Promise((resolve) => setImmediate(resolve));
  c.select(2);
  const first = c.addAdjustment({ exposure_ev: 0.2 });
  const second = c.addAdjustment({ exposure_ev: 0.6 });
  await tick();
  assert.equal(pending.length, 1, "第二次添层排队在前一次之后");
  pending.shift()();
  await tick();
  assert.equal(pending.length, 1);
  pending.shift()();
  await Promise.all([first, second]);
  assert.equal(sent.length, 2);
  assert.deepEqual(current.root.children.map((n) => n.id), [2, 4], "第二次添层挂在根，不覆盖第一次");
  assert.equal(findNode(current, 2).children.length, 1);
  assert.equal(findNode(current, 2).children[0].content.params.exposure_ev, 0.2);
  assert.equal(findNode(current, 4).content.params.exposure_ev, 0.6);
});

test("FIX10 提交失败后取消同批队列，后续动作不落到失败基线", async () => {
  let current = treeWith([2, 3]);
  const calls = [];
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => {
      calls.push(structuredClone(next));
      if (calls.length === 1) return false;
      current = next;
      return true;
    },
    status: () => {},
  });
  const first = c.rename(2, "失败");
  const second = c.setOpacity(2, 30);
  await Promise.all([first, second]);
  assert.equal(calls.length, 1, "首提交失败后，基于它的待写动作作废");
  assert.equal(findNode(current, 2).name, "n2");
  assert.equal(findNode(current, 2).opacity, 100);
  await c.rename(2, "重试");
  assert.equal(findNode(current, 2).name, "重试", "失败后可继续单步操作");
});

function layerPhoto(id, extra = {}) {
  return {
    id,
    name: `照片${id}`,
    content: { kind: "photo", source: { CurrentPhoto: { instance: true, subject_cutout: false } } },
    visible: true,
    locked: false,
    opacity: 100,
    blend: "Normal",
    children: [],
    ...extra,
  };
}

function layerSolid(id, extra = {}) {
  return {
    id,
    name: `纯色${id}`,
    content: { kind: "solid", color: [0.2, 0.3, 0.4], interpretation: 1 },
    visible: true,
    locked: false,
    opacity: 100,
    blend: "Normal",
    children: [],
    ...extra,
  };
}

function layerGroup(id, children = [], extra = {}) {
  return {
    id,
    name: `组${id}`,
    content: { kind: "group" },
    visible: true,
    locked: false,
    opacity: 100,
    blend: "Normal",
    children,
    ...extra,
  };
}

test("FIX10 主图只认当前照片非实例，附加片与副本可定位可删除", async () => {
  let current = initialTree();
  const managed = layerPhoto(3);
  managed.content = { kind: "photo", source: { ManagedImage: { asset: { content_id: "c-managed" } } } };
  const snapshot = layerPhoto(4);
  snapshot.content = { kind: "photo", source: { VersionSnapshot: { snapshot: { object_id: "snap" } } } };
  current.root.children.unshift(managed, snapshot);
  assert.equal(primaryPhoto(current).id, 2, "受管照片与快照不得被识别为主图");

  let applied = 0;
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { applied += 1; current = next; return true; },
    status: () => {},
  });
  assert.equal(c.isPrimary(2), true);
  assert.equal(c.isPrimary(3), false);
  assert.equal(c.isPrimary(4), false);
  assert.equal(c.isPrimary(managed), false);
  await c.remove(3);
  assert.equal(findNode(current, 3), null, "附加受管照片可删除");

  await c.duplicate(2);
  const copy = current.root.children.find((n) => n.id !== 2 && n.id !== 4);
  assert.ok(copy, "复制主图产生新节点");
  assert.equal(copy.content.source.CurrentPhoto.instance, true, "副本标为实例而不是新主图");
  assert.equal(primaryPhoto(current).id, 2);
  assert.equal(c.isPrimary(copy.id), false);
  await c.remove(copy.id);
  assert.equal(findNode(current, copy.id), null, "附加副本可删除");
  assert.equal(applied, 3);

  const old = treeWith([2, 3]);
  old.root.children[0].content.source.CurrentPhoto.instance = false;
  old.root.children[1].content.source.CurrentPhoto.instance = false;
  let legacy = old;
  const lc = createLayerTreeController({
    currentTree: () => legacy,
    applyTree: async (next) => { legacy = next; return true; },
    status: () => {},
  });
  assert.equal(primaryPhoto(old).id, 2, "旧树多标主标记时首个为规范主图");
  assert.equal(lc.isPrimary(2), true);
  assert.equal(lc.isPrimary(3), false);
  await lc.remove(3);
  assert.equal(findNode(legacy, 3), null, "旧树非规范附加层可删除");
});

test("FIX10 编组保留相对与整体层序，拒绝非连续选择、锁定祖先、混合、效果与关联拆分", async () => {
  let current = treeWith([4, 2, 3]);
  current.root.children[1].visible = false;
  current.root.children[1].transform = {
    center_x_permille: 640, center_y_permille: 500, scale_percent: 100,
    angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true,
  };
  let applied = 0;
  const msgs = [];
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { applied += 1; current = next; return true; },
    status: (m) => msgs.push(m),
  });
  await c.group([4, 3]);
  assert.equal(applied, 0, "非连续选择不得编组");
  assert.deepEqual(current.root.children.map((n) => n.id), [4, 2, 3], "原整体层序不变");
  assert.ok(msgs.some((m) => m.includes("连续")), `应提示连续选择：${msgs.join("|")}`);

  await c.group([4, 2, 3]);
  assert.equal(applied, 1);
  assert.equal(nodeKind(current.root.children[0]), "group");
  assert.deepEqual(current.root.children[0].children.map((n) => n.id), [4, 2, 3], "相对层序保持");
  assert.equal(current.root.children[0].children[1].visible, false, "子层显隐保持");
  assert.equal(current.root.children[0].children[1].transform.center_x_permille, 640, "子层变换保持");

  let lockedTree = initialTree();
  lockedTree.root.children.push(layerGroup(10, [layerPhoto(11), layerPhoto(12)], { locked: true }));
  let lockedApplied = 0;
  const lockedMsgs = [];
  const lc = createLayerTreeController({
    currentTree: () => lockedTree,
    applyTree: async (next) => { lockedApplied += 1; lockedTree = next; return true; },
    status: (m) => lockedMsgs.push(m),
  });
  await lc.group([11, 12]);
  assert.equal(lockedApplied, 0, "锁定祖先内的子层不得编组");
  assert.equal(findNode(lockedTree, 10).children.length, 2);
  assert.ok(lockedMsgs.some((m) => m.includes("锁定")));

  let mixed = treeWith([2, 3, 4]);
  mixed.root.children[1].blend = "Multiply";
  const mixedMsgs = [];
  let mixedApplied = 0;
  const mc = createLayerTreeController({
    currentTree: () => mixed,
    applyTree: async (next) => { mixedApplied += 1; mixed = next; return true; },
    status: (m) => mixedMsgs.push(m),
  });
  await mc.group([2, 3, 4]);
  assert.equal(mixedApplied, 0, "含非正常混合的内容不得无损编组");
  assert.equal(mixed.root.children.length, 3);
  assert.ok(mixedMsgs.some((m) => m.includes("混合")));

  let withEffect = treeWith([2]);
  withEffect.root.children.push({
    id: 4, name: "调整", content: { kind: "adjustment", params: {} },
    visible: true, locked: false, opacity: 100, blend: "Normal", children: [],
  });
  const effectMsgs = [];
  let effectApplied = 0;
  const ec = createLayerTreeController({
    currentTree: () => withEffect,
    applyTree: async (next) => { effectApplied += 1; withEffect = next; return true; },
    status: (m) => effectMsgs.push(m),
  });
  await ec.group([2, 4]);
  assert.equal(effectApplied, 0, "效果行不得编入组");
  assert.equal(withEffect.root.children.length, 2);
  assert.ok(effectMsgs.some((m) => m.includes("效果")));

  let pair = treeWith([2, 3, 4]);
  pair.root.children[0].background_for = 3;
  pair.root.children[1].mask = { object_id: "m1", content_id: "c1", enabled: true, inset: 0, smooth: 0, feather: 0 };
  const pairMsgs = [];
  let pairApplied = 0;
  const pc = createLayerTreeController({
    currentTree: () => pair,
    applyTree: async (next) => { pairApplied += 1; pair = next; return true; },
    status: (m) => pairMsgs.push(m),
  });
  await pc.group([3, 4]);
  assert.equal(pairApplied, 0, "拆开关联背景与主体不得编组");
  assert.equal(findNode(pair, 2).background_for, 3);
  assert.ok(pairMsgs.some((m) => m.includes("背景")));
  await pc.group([2, 3, 4]);
  assert.equal(pairApplied, 1);
  assert.deepEqual(pair.root.children[0].children.map((n) => n.id), [2, 3, 4], "成对背景与主体一起保持原序");
});

test("FIX10 解组前核对显隐、变换、效果与关联，等价时一次提交", async () => {
  const cases = [
    ["显隐", (g) => { g.visible = false; }, "隐藏"],
    ["变换", (g) => { g.transform = { ...g.transform, center_x_permille: 620 }; }, "变换"],
    ["不透明度与混合", (g) => { g.opacity = 50; }, "不透明度"],
    ["蒙版", (g) => { g.mask = { object_id: "m", content_id: "c", enabled: true, inset: 0, smooth: 0, feather: 0 }; }, "蒙版"],
    ["投影", (g) => { g.shadow = { enabled: true }; }, "效果"],
    ["描边", (g) => { g.stroke = { enabled: true }; }, "效果"],
    ["参与剪贴或背景", (g) => { g.background_for = 2; }, "关联"],
    ["效果行", (g) => {
      g.children.push({
        id: 13, name: "调整", content: { kind: "adjustment", params: {} },
        visible: true, locked: false, opacity: 100, blend: "Normal", children: [],
      });
    }, "效果"],
    ["子层混合", (g) => { g.children[1].blend = "Screen"; }, "混合"],
    ["锁定", (g) => { g.locked = true; }, "锁定"],
  ];
  for (const [name, mutate, keyword] of cases) {
    let current = initialTree();
    current.root.children.push(layerGroup(10, [
      layerPhoto(11),
      layerPhoto(12),
      layerSolid(14),
    ], { transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true } }));
    mutate(findNode(current, 10));
    let applied = 0;
    const msgs = [];
    const c = createLayerTreeController({
      currentTree: () => current,
      applyTree: async (next) => { applied += 1; current = next; return true; },
      status: (m) => msgs.push(m),
    });
    await c.ungroup(10);
    assert.equal(applied, 0, `${name} 无法等价保持时不得解组`);
    assert.equal(findNode(current, 10)?.id, 10, `${name} 必须保留确认组`);
    assert.ok(msgs.some((m) => m.includes(keyword)), `${name} 提示：${msgs.join("|")}`);
  }

  let referenced = initialTree();
  referenced.root.children.push(layerGroup(10, [layerPhoto(11)]), layerSolid(12, { clip_to: 10 }));
  let refApplied = 0;
  const refMsgs = [];
  const rc = createLayerTreeController({
    currentTree: () => referenced,
    applyTree: async (next) => { refApplied += 1; referenced = next; return true; },
    status: (m) => refMsgs.push(m),
  });
  await rc.ungroup(10);
  assert.equal(refApplied, 0, "被外部剪贴引用的组不能直接解组");
  assert.equal(findNode(referenced, 10)?.id, 10);
  assert.ok(refMsgs.some((m) => m.includes("关联")));

  let nested = initialTree();
  nested.root.children.push(layerGroup(20, [layerGroup(10, [layerPhoto(11)])], { locked: true }));
  let nestedApplied = 0;
  const nestedMsgs = [];
  const nc = createLayerTreeController({
    currentTree: () => nested,
    applyTree: async (next) => { nestedApplied += 1; nested = next; return true; },
    status: (m) => nestedMsgs.push(m),
  });
  await nc.ungroup(10);
  assert.equal(nestedApplied, 0, "锁定祖先下的组不得解组");
  assert.equal(findNode(nested, 10)?.id, 10);
  assert.ok(nestedMsgs.some((m) => m.includes("锁定")));

  let current = initialTree();
  current.root.children.push(layerGroup(10, [
    layerPhoto(11, {
      visible: false,
      transform: {
        center_x_permille: 640, center_y_permille: 500, scale_percent: 100,
        angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true,
      },
    }),
    layerPhoto(12),
  ]));
  let applied = 0;
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { applied += 1; current = next; return true; },
    status: () => {},
  });
  await c.ungroup(10);
  assert.equal(applied, 1, "等价解组一次提交");
  assert.deepEqual(current.root.children.map((n) => n.id), [2, 11, 12], "子层按原序回到父层");
  assert.equal(findNode(current, 11).visible, false, "子层显隐不变");
  assert.equal(findNode(current, 11).transform.center_x_permille, 640, "子层变换不变");
});

test("FIX10 剪贴共享底层、背景同父紧邻、锁定祖先与跨组移动", async () => {
  let current = initialTree();
  current.root.children.push(layerSolid(3), layerSolid(4), layerSolid(5), layerSolid(6));
  const msgs = [];
  let applied = 0;
  const c = createLayerTreeController({
    currentTree: () => current,
    applyTree: async (next) => { applied += 1; current = next; return true; },
    status: (m) => msgs.push(m),
  });
  await c.setClip(4);
  assert.equal(findNode(current, 4).clip_to, 3);
  await c.setClip(5);
  assert.equal(findNode(current, 5).clip_to, 3, "连续剪贴共享同一底层");
  assert.equal(validateTree(current), null);
  await c.moveNode(6, { kind: "below", targetId: 4 });
  assert.equal(applied, 2, "插入剪贴链中间被拒");
  assert.deepEqual(current.root.children.map((n) => n.id), [2, 3, 4, 5, 6]);
  assert.ok(msgs.some((m) => m.includes("剪贴")), `应提示剪贴：${msgs.join("|")}`);

  let locked = initialTree();
  locked.root.children.push(layerGroup(10, [layerPhoto(11), layerSolid(12)], { locked: true }));
  const lockedMsgs = [];
  let lockedApplied = 0;
  const lc = createLayerTreeController({
    currentTree: () => locked,
    applyTree: async (next) => { lockedApplied += 1; locked = next; return true; },
    status: (m) => lockedMsgs.push(m),
  });
  await lc.setClip(12);
  assert.equal(lockedApplied, 0, "锁定祖先内不得设置剪贴");
  assert.equal(findNode(locked, 12).clip_to, undefined);
  assert.ok(lockedMsgs.some((m) => m.includes("锁定")));

  let bgTree = initialTree();
  bgTree.root.children.push(layerSolid(3));
  const bgMsgs = [];
  let bgApplied = 0;
  const bc = createLayerTreeController({
    currentTree: () => bgTree,
    applyTree: async (next) => { bgApplied += 1; bgTree = next; return true; },
    status: (m) => bgMsgs.push(m),
  });
  await bc.setBackgroundFor(3, 2);
  assert.deepEqual(bgTree.root.children.map((n) => n.id), [3, 2], "关联背景落到主体正下方");
  assert.equal(findNode(bgTree, 3).background_for, 2);
  assert.equal(validateTree(bgTree), null);
  assert.equal(bgApplied, 1);
  bgTree.root.children.push(layerGroup(10, [layerSolid(4)]));
  const beforeCross = JSON.stringify(bgTree);
  await bc.moveNode(3, { kind: "inside", targetId: 10 });
  assert.equal(JSON.stringify(bgTree), beforeCross, "背景与主体不得单独跨组");
  assert.ok(bgMsgs.some((m) => m.includes("成对")));
  await bc.setBackgroundFor(4, 2);
  assert.equal(JSON.stringify(bgTree), beforeCross, "跨组背景关联被拒");
  assert.ok(bgMsgs.some((m) => m.includes("同一组")));
  bgTree.root.children.push(layerSolid(5));
  const beforeDuplicate = JSON.stringify(bgTree);
  await bc.setBackgroundFor(5, 2);
  assert.equal(JSON.stringify(bgTree), beforeDuplicate, "同一主体不得重复关联背景");
  assert.ok(bgMsgs.some((m) => m.includes("已有背景")));
  await bc.clearBackgroundFor(3);
  assert.equal(findNode(bgTree, 3).background_for, undefined);
  await bc.moveNode(3, { kind: "inside", targetId: 10 });
  assert.equal(findNode(bgTree, 10).children.some((n) => n.id === 3), true, "解除关联后可单独跨组移动");
});

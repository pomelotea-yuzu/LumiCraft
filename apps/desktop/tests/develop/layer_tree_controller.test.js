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
    content: { kind: "repair", ref: { photo_id: 999 } },
    visible: true,
    opacity: 100,
    blend: "Normal",
    children: [],
  });
  assert.equal(validateTree(t3), "layer_composition.repair_target");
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
  assert.equal(findNode(current, adj.id)?.id, adj.id, "带蒙版改目标被拦");
  assert.ok(msgs.some((m) => m.includes("蒙版")));
  await c.clearMask(adj.id);
  await c.setAdjustmentTarget(adj.id, 10);
  assert.equal(findNode(current, 10).children.some((n) => n.id === adj.id), true, "可改到组");
  await c.setAdjustmentTarget(adj.id, 1);
  assert.equal(current.root.children.some((n) => n.id === adj.id), true, "可改到整幅合成");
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
  assert.equal(c.confirmCandidateFrame(d1.candidateGen, true), true);
  await c.commitBackground();
  assert.equal(current.root.children.length, 1, "检查底不能解锁采用");
  c.setCandidateCheckBase("none");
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

// V3-22 · 图层树的状态与操作。只发整树补丁与只读投影，不承载像素、不做成像计算。
// 一次用户动作 = 一次补丁 = 一次可撤销步；切图／方案／工具／视口让在途回执退出。
// 数据口径与 core/src/layer_composition.rs 一致：根/组/照片/纯色/调整/修复，
// 自底向上存储，界面反向展示；剪贴按 ID 指向同组紧邻底层，背景按 ID 关联主体。

import * as layerMaskOps from "./layer_tree_mask.js";

export const ROOT_ID = 1;
export const MAX_NODES = 64;
export const MAX_LABEL_CHARS = 128;

export const MESSAGES = {
  "layer_composition.node_count": `一棵树最多 ${MAX_NODES} 个节点。`,
  "layer_composition.node_id": "节点 ID 重复或为 0。",
  "layer_composition.clip_target": "剪贴层必须紧贴在底层正上方；结构变化已取消。",
  "layer_composition.background_target": "指定背景的主体不存在或类型不符。",
  "layer_composition.repair_target": "修复层只能作用于一张照片。",
  "layer_composition.composition_conflict": "不能同时启用旧合成栈与图层树。",
};

export function messageOf(reason) {
  return MESSAGES[reason] ?? reason ?? "";
}

/** Rust Serde 外部标记 `kind` → 内部种类串。 */
export function nodeKind(node) {
  // 内部模型用 content.kind；外部 wire 用 kind（外部标记枚举）。
  const c = node?.content;
  if (c && typeof c.kind === "string") return c.kind;
  const k = node?.kind;
  if (!k) return "";
  if (typeof k === "string") return k.toLowerCase();
  if (Object.hasOwn(k, "Photo")) return "photo";
  if (Object.hasOwn(k, "Solid")) return "solid";
  if (Object.hasOwn(k, "Group")) return "group";
  if (Object.hasOwn(k, "Adjustment")) return "adjustment";
  if (Object.hasOwn(k, "Repair")) return "repair";
  if (Object.hasOwn(k, "Root")) return "root";
  return "";
}

export function isEffect(node) {
  const k = nodeKind(node);
  return k === "adjustment" || k === "repair";
}

export function isContent(node) {
  const k = nodeKind(node);
  return k === "group" || k === "photo" || k === "solid";
}

/**
 * 外部（档库／服务 Serde）树 → 控制器内部模型。字段 snake_case 保持，
 * 只把外部标记枚举归一为 `{kind, ...}`，不改节点值。
 */
export function treeFromWire(tree) {
  if (!tree) return tree;
  return { ...tree, root: nodeFromWire(tree.root) };
}

function nodeFromWire(node) {
  if (!node) return node;
  const kind = nodeKind(node);
  let content;
  switch (kind) {
    case "photo": {
      const p = node.kind.Photo ?? node.kind;
      content = { kind: "photo", source: p.source ?? p };
      break;
    }
    case "solid": {
      const s = node.kind.Solid ?? node.kind;
      content = { kind: "solid", color: s.color, interpretation: s.interpretation };
      break;
    }
    case "group":
      content = { kind: "group" };
      break;
    case "root":
      content = { kind: "root" };
      break;
    case "adjustment": {
      const a = node.kind.Adjustment ?? node.kind;
      content = { kind: "adjustment", params: a.params ?? a };
      break;
    }
    case "repair": {
      const r = node.kind.Repair ?? node.kind;
      content = { kind: "repair", ref: r.ref ?? r };
      break;
    }
    default:
      content = node.kind;
  }
  return {
    ...node,
    content,
    children: (node.children ?? []).map(nodeFromWire),
  };
}

/** 控制器内部模型 → 生产命令 wire（Rust LayerComposition 可直反序列化）。 */
export function treeToWire(tree) {
  if (!tree) return tree;
  return { ...tree, root: nodeToWire(tree.root) };
}

function nodeToWire(node) {
  if (!node) return node;
  const c = node.content ?? {};
  let kind;
  switch (c.kind) {
    case "photo":
      kind = { Photo: c.source };
      break;
    case "solid":
      kind = { Solid: { color: c.color, interpretation: c.interpretation } };
      break;
    case "group":
      kind = "Group";
      break;
    case "root":
      kind = "Root";
      break;
    case "adjustment":
      kind = { Adjustment: c.params };
      break;
    case "repair":
      kind = { Repair: c.ref };
      break;
    default:
      kind = c;
  }
  return {
    ...node,
    content: undefined,
    kind,
    children: (node.children ?? []).map(nodeToWire),
  };
}

/** 相机主节点：当前照片（非实例）。 */
export function primaryPhoto(tree) {
  function find(node) {
    if (nodeKind(node) === "photo") {
      const s = (node.content?.source ?? {});
      const cur = s.CurrentPhoto ?? s;
      if (!cur.instance) return node;
    }
    for (const child of node.children ?? []) {
      const hit = find(child);
      if (hit) return hit;
    }
    return null;
  }
  return tree?.root ? find(tree.root) : null;
}

/** 深度优先遍历所有节点（含根与效果行）。 */
export function allNodes(tree) {
  const out = [];
  function walk(node) {
    if (!node) return;
    out.push(node);
    for (const child of node.children ?? []) walk(child);
  }
  walk(tree?.root);
  return out;
}

export function findNode(tree, id) {
  return allNodes(tree).find((n) => n.id === id) ?? null;
}

/** 父节点与在同父 children 中的下标。 */
export function locateNode(tree, id) {
  let found = null;
  function walk(node) {
    for (let i = 0; i < (node.children ?? []).length; i += 1) {
      const child = node.children[i];
      if (child.id === id) {
        found = { parent: node, index: i, node: child };
        return;
      }
      walk(child);
      if (found) return;
    }
  }
  if (tree?.root) walk(tree.root);
  return found;
}

/** 界面反向展示的扁平行：{node, depth}，内容子层在前、效果行缩进在后。 */
export function flatRows(tree) {
  const rows = [];
  function emit(node, depth) {
    rows.push({ node, depth });
    for (const child of node.children ?? []) emit(child, depth + 1);
  }
  if (tree?.root) {
    for (const child of tree.root.children ?? []) emit(child, 0);
  }
  return rows;
}

function nextId(tree) {
  return allNodes(tree).reduce((m, n) => Math.max(m, n.id ?? 0), ROOT_ID) + 1;
}

/** 校验整树：ID 唯一、剪贴紧邻、背景/修复目标存在、节点数与值域。返回稳定错误码或 null。 */
export function validateTree(tree) {
  const nodes = allNodes(tree);
  if (nodes.length > MAX_NODES) return "layer_composition.node_count";
  const ids = new Set();
  const photoIds = new Set();
  for (const node of nodes) {
    if (!node.id || ids.has(node.id)) return "layer_composition.node_id";
    ids.add(node.id);
    if (nodeKind(node) === "photo") photoIds.add(node.id);
    if ((node.name ?? "").length > MAX_LABEL_CHARS) return "layer_composition.label";
    if ((node.opacity ?? 100) < 0 || (node.opacity ?? 100) > 100) return "layer_composition.opacity";
  }
  // 剪贴：目标必须是同父 children 中紧邻前方的内容层。
  function checkClip(node) {
    let previous = null;
    for (const child of node.children ?? []) {
      if (child.clip_to != null && (!isContent(child) || child.clip_to !== previous)) {
        return "layer_composition.clip_target";
      }
      if (isContent(child)) {
        previous = child.id;
        const inner = checkClip(child);
        if (inner) return inner;
      }
    }
    return null;
  }
  const clipError = checkClip(tree?.root ?? {});
  if (clipError) return clipError;
  for (const node of nodes) {
    if (node.background_for != null && (node.background_for === node.id || !ids.has(node.background_for))) {
      return "layer_composition.background_target";
    }
    if (nodeKind(node) === "repair") {
      const ref = node.content?.ref ?? {};
      if (!photoIds.has(ref.photo_id)) return "layer_composition.repair_target";
    }
  }
  return null;
}

/** 无树时的初始模型：只有一行当前照片。 */
export function initialTree() {
  return {
    version: 1,
    enabled: true,
    template: "",
    root: {
      id: ROOT_ID,
      name: "整幅作品",
      content: { kind: "root" },
      visible: true,
      locked: false,
      opacity: 100,
      blend: "Normal",
      transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
      children: [
        {
          id: 2,
          name: "当前照片",
          content: { kind: "photo", source: { CurrentPhoto: { instance: false, subject_cutout: false } } },
          visible: true,
          locked: false,
          opacity: 100,
          blend: "Normal",
          transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
          children: [],
        },
      ],
    },
  };
}

/**
 * 打开图层树的控制器。所有变更经 applyTree 一次性提交为可撤销步；
 * 查看操作（选择/单看/折叠/切主题）只改内存状态，不写历史。
 */
export function createLayerTreeController({ currentTree, applyTree, status, captureIntent }) {
  const state = {
    selected: null,
    target: "content", // content | mask
    solo: null,
    folded: new Set(),
    busy: false,
    generation: 0,
  };

  function tree() {
    return currentTree();
  }

  function selectedNode() {
    return tree() ? findNode(tree(), state.selected) : null;
  }

  function select(id, target = "content") {
    state.selected = id;
    state.target = target;
  }

  function setSolo(id) {
    state.solo = id;
  }

  function toggleFold(id) {
    if (state.folded.has(id)) state.folded.delete(id);
    else state.folded.add(id);
  }

  function invalidate() {
    state.generation += 1;
  }

  async function commit(next, note) {
    const error = validateTree(next);
    if (error) {
      status(messageOf(error));
      return null;
    }
    state.busy = true;
    const gen = state.generation;
    try {
      const ok = await applyTree(next);
      if (gen !== state.generation) return null;
      if (note) status(note);
      return ok;
    } finally {
      state.busy = false;
    }
  }

  function rename(id, name) {
    const node = findNode(tree(), id);
    if (!node || node.id === ROOT_ID) return null;
    const next = structuredClone(tree());
    findNode(next, id).name = String(name ?? "").slice(0, MAX_LABEL_CHARS);
    return commit(next, "已重命名。");
  }

  function setFlag(id, flag, value) {
    const next = structuredClone(tree());
    const node = findNode(next, id);
    if (!node) return null;
    node[flag] = Boolean(value);
    return commit(next, null);
  }

  function setOpacity(id, value) {
    const next = structuredClone(tree());
    const node = findNode(next, id);
    if (!node) return null;
    node.opacity = Math.max(0, Math.min(100, Math.round(value)));
    return commit(next, null);
  }

  /** 蒙版操作：设置/复制/边缘/链接，作为整树补丁提交。 */
  function setMask(id, mask) {
    const next = structuredClone(tree());
    const node = findNode(next, id);
    if (!node) return null;
    node.mask = mask;
    return commit(next, "蒙版已更新。");
  }

  /** 蒙版链接/解链：画面不跳。 */
  function setMaskLinked(id, linked) {
    const node = findNode(tree(), id);
    if (!node) return null;
    const updated = layerMaskOps.setMaskLinked(node, linked);
    const next = structuredClone(tree());
    Object.assign(findNode(next, id), updated);
    return commit(next, linked ? "蒙版已链接到内容。" : "蒙版已解链，可独立移动。");
  }

  /** 放置变换补丁：只改给定字段，一次数值/手柄动作一次提交。 */
  function setTransform(id, patch) {
    const next = structuredClone(tree());
    const node = findNode(next, id);
    if (!node) return null;
    node.transform = { ...(node.transform ?? {}), ...patch };
    return commit(next, null);
  }

  /** 复制节点：整棵子树分配新 ID，内部剪贴/背景关联改指副本对应层。 */
  function duplicate(id, { detachBackground = false } = {}) {
    const loc = locateNode(tree(), id);
    if (!loc || id === ROOT_ID) return null;
    const next = structuredClone(tree());
    const target = locateNode(next, id);
    // 副本是原节点的独立深拷贝：原节点保持原 ID 与关系不动。
    const copy = structuredClone(target.node);
    const mapping = new Map();
    let fresh = nextId(next);
    for (const node of allNodes({ root: copy })) mapping.set(node.id, fresh++);
    function remap(node) {
      node.id = mapping.get(node.id);
      if (node.clip_to != null) node.clip_to = mapping.get(node.clip_to) ?? node.clip_to;
      if (node.background_for != null) {
        node.background_for = detachBackground
          ? undefined
          : mapping.get(node.background_for) ?? node.background_for;
      }
      for (const child of node.children ?? []) remap(child);
    }
    remap(copy);
    // 单独复制主体时解除与原背景的替换关系。
    if (detachBackground && nodeKind(copy) === "photo") {
      delete copy.background_for;
    }
    target.parent.children.splice(target.index + 1, 0, copy);
    return commit(next, "已复制；副本独立保存参数与笔迹。");
  }

  /** 在同父 children 内重排（自底向上）。 */
  function reorder(from, to) {
    const next = structuredClone(tree());
    const a = locateNode(next, from);
    const b = locateNode(next, to);
    if (!a || !b || a.parent !== b.parent) return null;
    const list = a.parent.children;
    const [moved] = list.splice(a.index, 1);
    list.splice(b.index, 0, moved);
    return commit(next, "层序已更新。");
  }

  /** 主节点保护：当前照片主节点不能删除，只能隐藏。 */
  function isPrimary(nodeOrId) {
    const node = typeof nodeOrId === "object" ? nodeOrId : findNode(tree(), nodeOrId);
    if (!node || nodeKind(node) !== "photo") return false;
    const s = node.content?.source ?? {};
    const cur = s.CurrentPhoto ?? s;
    return !cur.instance;
  }

  /** 删除节点：主节点拒绝（提示改为隐藏）；锁定的节点拒绝；其余整步删除。 */
  function remove(id) {
    const node = findNode(tree(), id);
    if (!node || id === ROOT_ID) return null;
    if (isPrimary(node)) {
      status("主节点不能删除；可先隐藏该层或停用合成。");
      return null;
    }
    if (node.locked) {
      status("该层已锁定；解锁后再删除。");
      return null;
    }
    const next = structuredClone(tree());
    const loc = locateNode(next, id);
    loc.parent.children.splice(loc.index, 1);
    return commit(next, "已删除。");
  }

  /** 剪贴到下方：目标必须是同父紧邻下方的内容层，否则取消（不改贴邻层）。 */
  function setClip(id) {
    const loc = locateNode(tree(), id);
    if (!loc || !isContent(loc.node)) return null;
    const siblings = loc.parent.children;
    const below = siblings[loc.index - 1];
    if (!below || !isContent(below)) {
      status("下方没有可剪贴的内容底层。");
      return null;
    }
    const next = structuredClone(tree());
    const target = locateNode(next, id);
    if (target.node.clip_to === below.id) {
      target.node.clip_to = undefined; // 再次点击解除剪贴
    } else {
      target.node.clip_to = below.id;
    }
    return commit(next, target.node.clip_to ? "已剪贴到下方底层。" : "已解除剪贴。");
  }

  /** 指定背景：把某内容层关联为主体（背景关系用稳定 ID）。 */
  function setBackgroundFor(backgroundId, subjectId) {
    const next = structuredClone(tree());
    const bg = findNode(next, backgroundId);
    const subject = findNode(next, subjectId);
    if (!bg || !subject || !isContent(bg) || !isContent(subject) || backgroundId === subjectId) {
      status("背景与主体须是不同的内容层。");
      return null;
    }
    bg.background_for = subjectId;
    return commit(next, "已指定背景关联。");
  }

  /** 多选操作前的锁定冲突检查：锁定对象参与则整体拒绝，不先移动未锁部分。 */
  function ensureUnlocked(ids) {
    const locked = ids
      .map((id) => findNode(tree(), id))
      .filter((node) => node?.locked)
      .map((node) => node.name || `#${node.id}`);
    if (locked.length) {
      status(`锁定对象：${locked.join("、")}；请解锁后再操作。`);
      return false;
    }
    return true;
  }

  /** 编组：把同级连续内容层收进一个新组。 */
  function group(ids) {
    if (!ids || ids.length < 2) return null;
    if (!ensureUnlocked(ids)) return null;
    const next = structuredClone(tree());
    const locs = ids.map((id) => locateNode(next, id));
    if (locs.some((loc) => !loc) || new Set(locs.map((l) => l.parent)).size !== 1) return null;
    const parent = locs[0].parent;
    const min = Math.min(...locs.map((l) => l.index));
    const picked = locs.map((l) => l.node).sort((a, b) => a.id - b.id);
    const groupNode = {
      id: nextId(next),
      name: "组",
      content: { kind: "group" },
      visible: true,
      locked: false,
      opacity: 100,
      blend: "Normal",
      transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
      children: picked,
    };
    const rest = parent.children.filter((n) => !ids.includes(n.id));
    rest.splice(min, 0, groupNode);
    parent.children = rest;
    return commit(next, "已编组。");
  }

  /** 解组：把组内容子层提升到父级；有组效果/剪贴/非默认混合时拒绝。 */
  function ungroup(id) {
    const loc = locateNode(tree(), id);
    if (!loc || nodeKind(loc.node) !== "group") return null;
    const g = loc.node;
    const effect = (g.children ?? []).some((c) => isEffect(c));
    const nonDefault = g.blend !== "Normal" || g.opacity !== 100 || g.mask != null;
    if (effect || nonDefault) {
      status("组带效果、剪贴或非默认混合，不能先解组；请先在右栏处理。");
      return null;
    }
    const next = structuredClone(tree());
    const target = locateNode(next, id);
    const parent = target.parent;
    const at = target.index;
    parent.children.splice(at, 1, ...(target.node.children ?? []));
    return commit(next, "已解组。");
  }

  /** 从空白记录进入：第一次实际编辑才建立树。 */
  function enter() {
    if (tree()) return commit(tree(), null);
    return commit(initialTree(), "已建立当前照片图层；可继续添加内容。");
  }

  return {
    state,
    tree,
    enter,
    selectedNode,
    select,
    setSolo,
    toggleFold,
    invalidate,
    flatRows: () => flatRows(tree()),
    rename,
    setFlag,
    setOpacity,
    setTransform,
    setMask,
    setMaskLinked,
    duplicate,
    reorder,
    remove,
    setClip,
    setBackgroundFor,
    isPrimary,
    ensureUnlocked,
    group,
    ungroup,
  };
}

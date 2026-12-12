// C19 · 合成栈右栏的状态与操作。只发意图与整栈补丁，不承载像素、不做成像计算。
// 一次用户动作 = 一次补丁 = 一次可撤销步；切图 / 方案 / 工具 / 视口让在途回执退出。

export const MAX_LAYERS = 8;
export const CENTER_MIN = -2000;
export const CENTER_MAX = 3000;
export const SCALE_MIN = 1;
export const SCALE_MAX = 800;
export const TEMPLATE_PHOTO_CARD = "photo-card.v1";

const MESSAGES = {
  "composition.content_mismatch": "素材内容已改变；原引用保留，请显式替换或重新定位。",
  "composition.subject_missing": "照片层的主体裁切依赖已失效；回 C18 重选，或关闭该层主体裁切。",
  "composition.provider_unavailable": "本机素材暂不可用；可先隐藏该层，引用仍保留。",
  "composition.layer_count": `栈最多 ${MAX_LAYERS} 层。`,
};

export function messageOf(reason) {
  return MESSAGES[reason] ?? reason ?? "";
}

export function isSolid(layer) {
  return layer?.content?.kind === "solid";
}

export function isPhoto(layer) {
  return layer?.content?.kind === "photo";
}

/** 纯色层不接受位置 / 缩放；返回规整后的层（不可变）。 */
export function normalizeLayer(layer) {
  if (!layer) return layer;
  const next = { ...layer };
  if (isSolid(layer)) {
    next.transform = { center_x_permille: 500, center_y_permille: 500, scale_percent: 100 };
  }
  return next;
}

/** 校验一份整栈补丁的层 ID、槽约束与值域；返回稳定错误码或 null。 */
export function validateStack(stack) {
  const layers = stack?.layers ?? [];
  if (!layers.length) return null;
  if (layers.length > MAX_LAYERS) return "composition.layer_count";
  const ids = new Set();
  let photos = 0;
  let backgrounds = 0;
  for (const layer of layers) {
    if (!layer.id || ids.has(layer.id)) return "composition.layer_id";
    ids.add(layer.id);
    if (isPhoto(layer)) photos += 1;
    if (layer.background) backgrounds += 1;
    const t = layer.transform ?? {};
    if (!isSolid(layer)) {
      const cx = t.center_x_permille ?? 500;
      const cy = t.center_y_permille ?? 500;
      const s = t.scale_percent ?? 100;
      if (cx < CENTER_MIN || cx > CENTER_MAX || cy < CENTER_MIN || cy > CENTER_MAX || s < SCALE_MIN || s > SCALE_MAX) {
        return "composition.transform";
      }
    }
    if ((layer.opacity ?? 100) < 0 || (layer.opacity ?? 100) > 100) return "composition.opacity";
  }
  if (photos !== 1) return "composition.photo_layer";
  if (backgrounds > 1) return "composition.background_count";
  return null;
}

function nextLayerId(layers) {
  return layers.reduce((max, layer) => Math.max(max, layer.id ?? 0), 0) + 1;
}

/** 打开图层右栏的控制器；所有变更经 applyStack 一次性提交为可撤销步。 */
export function createLayersController({ invoke, currentStack, applyStack, status }) {
  const state = {
    selected: null,
    reasons: [],
    busy: false,
    generation: 0,
    templatePreview: null,
  };

  function layers() {
    return currentStack()?.layers ?? [];
  }

  function selectedLayer() {
    return layers().find((layer) => layer.id === state.selected) ?? null;
  }

  function select(id) {
    state.selected = id;
  }

  async function commitStack(stack, note) {
    const error = validateStack(stack);
    if (error) {
      status(messageOf(error));
      return null;
    }
    state.busy = true;
    const gen = state.generation;
    try {
      const ok = await applyStack(stack);
      if (gen !== state.generation) return null; // 在途回执过期，不落到新代次
      if (note) status(note);
      return ok;
    } finally {
      state.busy = false;
    }
  }

  /** 换背景：把某层标为背景（至多一层），纯色铺满 O。 */
  function setBackground(id) {
    const stack = currentStack();
    if (!stack) return null;
    const next = {
      ...stack,
      layers: stack.layers.map((layer) => ({ ...layer, background: layer.id === id })),
    };
    return commitStack(next, "背景已更新；可继续换色或换图。");
  }

  /** 添加一层图片素材（引用由选片步骤给出，本体在档库）。 */
  function addImage(reference) {
    const stack = currentStack();
    if (!stack) return null;
    const id = nextLayerId(stack.layers);
    const next = {
      ...stack,
      layers: [
        ...stack.layers,
        {
          id,
          content: { kind: "image", reference },
          visible: true,
          opacity: 100,
          transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100 },
          background: false,
        },
      ],
    };
    return commitStack(next, "已添加图片层。");
  }

  /** 排序：把 from 层移到 to 层位置（自底向顶）。 */
  function reorder(from, to) {
    const stack = currentStack();
    if (!stack) return null;
    const list = [...stack.layers];
    const i = list.findIndex((layer) => layer.id === from);
    const j = list.findIndex((layer) => layer.id === to);
    if (i < 0 || j < 0 || i === j) return null;
    const [moved] = list.splice(i, 1);
    list.splice(j, 0, moved);
    return commitStack({ ...stack, layers: list }, "层序已更新。");
  }

  /** 显隐：保留引用，隐藏层不强制读取素材。 */
  function setVisible(id, visible) {
    const stack = currentStack();
    if (!stack) return null;
    const next = {
      ...stack,
      layers: stack.layers.map((layer) => (layer.id === id ? { ...layer, visible: Boolean(visible) } : layer)),
    };
    return commitStack(next, visible ? "层已显示。" : "层已隐藏；引用保留。");
  }

  /** 透明度：整数 0–100。 */
  function setOpacity(id, opacity) {
    const stack = currentStack();
    if (!stack) return null;
    const value = Math.max(0, Math.min(100, Math.round(opacity)));
    const next = {
      ...stack,
      layers: stack.layers.map((layer) => (layer.id === id ? { ...layer, opacity: value } : layer)),
    };
    return commitStack(next, `透明度 ${value}%。`);
  }

  /** 等比移动 / 缩放一次手势只在松手时提交一次。 */
  function setTransform(id, transform) {
    const stack = currentStack();
    if (!stack) return null;
    const layer = stack.layers.find((l) => l.id === id);
    if (!layer || isSolid(layer)) return null;
    const next = {
      ...stack,
      layers: stack.layers.map((l) =>
        l.id === id
          ? {
              ...l,
              transform: {
                center_x_permille: Math.round(transform.center_x_permille ?? l.transform.center_x_permille),
                center_y_permille: Math.round(transform.center_y_permille ?? l.transform.center_y_permille),
                scale_percent: Math.round(transform.scale_percent ?? l.transform.scale_percent),
              },
            }
          : l,
      ),
    };
    return commitStack(next, "层变换已应用。");
  }

  /** 模板试用：先展开为可编辑层预览，确认才写栈（一次撤销步），取消不写档。 */
  async function previewTemplate(subjectCutout) {
    state.busy = true;
    try {
      const wire = await invoke("prod_composition_template", {
        req: { template: TEMPLATE_PHOTO_CARD, subject_cutout: Boolean(subjectCutout) },
      });
      state.templatePreview = wire;
      status("照片卡片已展开为独立层；确认替换整个栈，取消不改动。");
      return wire;
    } finally {
      state.busy = false;
    }
  }

  function cancelTemplate() {
    state.templatePreview = null;
    status("模板试用已取消，原栈未改变。");
  }

  async function confirmTemplate() {
    if (!state.templatePreview) return null;
    const gen = state.generation;
    state.busy = true;
    try {
      const wire = await invoke("prod_composition_apply_template", {
        req: { template: TEMPLATE_PHOTO_CARD, subject_cutout: Boolean(state.templatePreview.subject_cutout) },
      });
      if (gen !== state.generation) return null;
      state.templatePreview = null;
      status("模板已应用；各层可分别选中、替换和变换。");
      return wire;
    } finally {
      state.busy = false;
    }
  }

  /** 素材诊断：不等准确帧即可读状态；旧画面只作参考。 */
  async function diagnose() {
    try {
      const wires = await invoke("prod_composition_status");
      state.reasons = wires ?? [];
      const broken = state.reasons.filter((w) => w.reason !== "ok" && w.reason !== "inactive");
      status(broken.length ? broken.map((w) => messageOf(w.reason)).join(" ") : "各层素材正常。");
      return state.reasons;
    } catch (error) {
      status(String(error?.message ?? error ?? "素材诊断失败"));
      return [];
    }
  }

  /** 同身份重绑：只改目标层定位，不改身份、不改其他方案。 */
  async function relink(layerId, locator) {
    try {
      const wire = await invoke("prod_composition_relink", {
        req: { layer_id: layerId, locator },
      });
      status("已重绑到同身份素材；等待当前方案的新准确帧确认恢复。");
      return wire;
    } catch (error) {
      status(error?.message ?? "重绑被拒：内容身份不同，请显式替换。");
      return null;
    }
  }

  /** 显式停用：保留栈与引用，整体旁路回原成像链，可撤销。 */
  function setEnabled(enabled) {
    const stack = currentStack();
    if (!stack) return null;
    return commitStack({ ...stack, enabled: Boolean(enabled) }, enabled ? "合成已启用。" : "合成已停用；栈与引用保留。");
  }

  function invalidate() {
    state.generation += 1;
    state.templatePreview = null;
    state.selected = null;
  }

  return {
    state,
    layers,
    selectedLayer,
    select,
    setBackground,
    addImage,
    reorder,
    setVisible,
    setOpacity,
    setTransform,
    normalizeLayer,
    previewTemplate,
    cancelTemplate,
    confirmTemplate,
    diagnose,
    relink,
    setEnabled,
    invalidate,
    messageOf,
  };
}

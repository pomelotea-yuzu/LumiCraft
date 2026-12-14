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
  return contentKind(layer) === "solid";
}

export function isPhoto(layer) {
  return contentKind(layer) === "photo";
}

/** 内容种类：兼容内部 `{content:{kind}}` 与 Rust Serde 外部标记 `{content:{Photo|Solid|Image}}`。 */
export function contentKind(layer) {
  const c = layer?.content;
  if (!c) return "";
  if (typeof c.kind === "string") return c.kind;
  if (Object.hasOwn(c, "Photo")) return "photo";
  if (Object.hasOwn(c, "Solid")) return "solid";
  if (Object.hasOwn(c, "Image")) return "image";
  return "";
}

/** 层内容的规范身份字段：内部模型取 `reference`，Serde 外部标记取 `Image.asset`。 */
function contentAsset(layer) {
  const c = layer?.content ?? {};
  return c.reference ?? c.Image?.asset ?? null;
}

/**
 * 外部（档库／服务 Serde）栈 → 控制器内部模型。只做形状归一，不改层值。
 * Rust `LayerContent` 是外部标记枚举且字段 snake_case；控制器统一用 `content.kind`。
 */
export function stackFromWire(stack) {
  if (!stack) return stack;
  return {
    ...stack,
    layers: (stack.layers ?? []).map((layer) => {
      const kind = contentKind(layer);
      let content;
      if (kind === "solid") {
        content = { kind: "solid", color: layer.content.Solid?.color ?? layer.content.color };
      } else if (kind === "photo") {
        content = {
          kind: "photo",
          subject_cutout: layer.content.Photo?.subject_cutout ?? layer.content.subject_cutout ?? false,
        };
      } else if (kind === "image") {
        content = { kind: "image", reference: contentAsset(layer) };
      } else {
        content = layer.content;
      }
      return { ...layer, content };
    }),
  };
}

/**
 * 控制器内部模型 → 生产命令 wire。输出 Rust `CompositionStack` 可直反序列化的
 * 外部标记枚举（camelCase 请求由 Tauri serde 处理，这里只管结构）。
 */
export function stackToWire(stack) {
  if (!stack) return stack;
  return {
    ...stack,
    layers: (stack.layers ?? []).map((layer) => {
      const kind = contentKind(layer);
      let content;
      if (kind === "solid") {
        content = { Solid: { color: layer.content.color } };
      } else if (kind === "photo") {
        content = { Photo: { subject_cutout: Boolean(layer.content.subject_cutout) } };
      } else if (kind === "image") {
        content = { Image: { asset: layer.content.reference } };
      } else {
        content = layer.content;
      }
      return { ...layer, content };
    }),
  };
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

/** D1：无合成栈时，第一次实际编辑用一层原照片（居中、100%、不裁切）初始化。 */
export function initialStack() {
  return {
    version: 1,
    enabled: true,
    template: "",
    layers: [
      {
        id: 1,
        content: { kind: "photo", subject_cutout: false },
        visible: true,
        opacity: 100,
        transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100 },
        background: false,
      },
    ],
  };
}

/** 打开图层右栏的控制器；所有变更经 applyStack 一次性提交为可撤销步。 */
export function createLayersController({ invoke, currentStack, applyStack, status, captureIntent }) {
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
    const stack = currentStack() ?? initialStack();
    if (!stack) return null;
    const next = {
      ...stack,
      layers: stack.layers.map((layer) => ({ ...layer, background: layer.id === id })),
    };
    return commitStack(next, "背景已更新；可继续换色或换图。");
  }

  /** 添加一层图片素材（引用由选片步骤给出，本体在档库）。无栈时先用原照片层初始化。 */
  function addImage(reference) {
    const stack = currentStack() ?? initialStack();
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

  /**
   * FIX08/D2：从原生选中的文件导入为受管素材，返回新引用（不写栈）。
   * 「添加」由调用方再 addImage(reference)；「替换」走显式 replaceAsset。
   */
  async function importAsset(path, name) {
    state.busy = true;
    try {
      const reference = await invoke("prod_composition_import", {
        req: { path, name: String(name ?? "").slice(0, 128) },
      });
      status("本机素材已导入为受管引用；图片层可添加或替换。");
      return reference;
    } catch (error) {
      status(error?.message ?? "素材导入失败；源文件未改动。");
      return null;
    } finally {
      state.busy = false;
    }
  }

  /** 显式替换目标层素材为新身份（可撤销）；与同身份重绑严格分开。 */
  function replaceAsset(id, reference) {
    const stack = currentStack();
    if (!stack) return null;
    const next = {
      ...stack,
      layers: stack.layers.map((layer) =>
        layer.id === id && contentKind(layer) === "image"
          ? { ...layer, content: { kind: "image", reference } }
          : layer,
      ),
    };
    return commitStack(next, "素材已替换（新身份，可撤销）。");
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
        req: { template: TEMPLATE_PHOTO_CARD, subjectCutout: Boolean(subjectCutout) },
      });
      // 固定本次试用的裁切选择：wire 的字段名由 Rust serde 决定（subjectCutout/cutout/嵌套），
      // 不能依赖回读某个固定键；确认阶段必须用用户当时看到的那次选择。
      state.templatePreview = { ...wire, _subjectCutout: Boolean(subjectCutout) };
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
      // 用试用时固定的裁切选择，不从 wire 回读（其字段名随 serde 形态，易读成 undefined）。
      const wire = await invoke("prod_composition_apply_template", {
        req: {
          template: TEMPLATE_PHOTO_CARD,
          subjectCutout: Boolean(state.templatePreview._subjectCutout),
        },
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
    // FIX08/R11：异步前固定捕获身份，服务端按确切方案头条件落库。
    const intent = typeof captureIntent === "function" ? captureIntent() : null;
    const req = {
      layerId,
      locator,
      ...(intent
        ? {
            activation: intent.activationId,
            variantId: intent.variantId,
            expectedRevision: intent.revision,
            revisionToken: intent.revisionToken,
          }
        : {}),
    };
    try {
      const wire = await invoke("prod_composition_relink", { req });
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
    importAsset,
    replaceAsset,
    setEnabled,
    invalidate,
    messageOf,
  };
}

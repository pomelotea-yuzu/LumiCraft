// V3-11 · 手动蒙版右栏面板的 DOM 状态与操作接线。只发意图与整段补丁，不承载像素。
// 段构造用 manual_mask_tools.js 的纯函数；覆盖显示模式与选中蒙版是纯面板状态。

import {
  emptySegment,
  segmentIsEmpty,
  maskLabel,
  componentKindLabel,
  blendLabel,
  DEFAULT_BRUSH,
  loadBrushPresets,
  saveBrushPresets,
  upsertPreset,
  removePreset,
  duplicateMask,
  removeMask,
  updateMask,
  addRefineStroke,
  setMaskBoundary,
  setMaskProtection,
} from "./manual_mask_tools.js";

export const OVERLAY_MODES = Object.freeze(["color", "grayscale", "hidden"]);
export const OVERLAY_LABELS = Object.freeze({
  color: "彩色叠加",
  grayscale: "黑白蒙版",
  hidden: "隐藏覆盖",
});

/** 覆盖模式的规范值：非法值回落到彩色叠加。 */
export function normalizeOverlay(mode) {
  return mode === "grayscale" || mode === "hidden" ? mode : "color";
}

/** 面板状态：选中蒙版、覆盖模式、当前工具、画笔预设。 */
export function createPanelState() {
  return {
    selectedMaskId: null,
    overlay: "color",
    localTool: "linear",
    brush: { ...DEFAULT_BRUSH },
  };
}

/** 选中蒙版后工具查找定位的目标；无蒙版时回到「新建蒙版」。 */
export function locateTarget(selectedMaskId, masks) {
  if (selectedMaskId == null) return "new-mask";
  const mask = (masks ?? []).find((m) => m.id === selectedMaskId);
  return mask ? `mask:${mask.id}` : "new-mask";
}

/**
 * 创建面板控制器。
 * @param opts.document 当前文档（函数）
 * @param opts.segmentFromDocument 从文档读段（函数）
 * @param opts.setSegment 提交整段（函数，返回 Promise<boolean>）
 * @param opts.requestPreview 提交后刷新预览（函数）
 * @param opts.storage 预设存储（localStorage 或测试替身，可空）
 */
export function createManualMaskPanel({
  document,
  segmentFromDocument,
  setSegment,
  requestPreview,
  storage,
  invoke,
  readContext,
  lutDepsForMask,
  unbindLutsForMask,
}) {
  const state = createPanelState();
  let presets = loadBrushPresets(storage);
  let candidate = null;

  const segment = () => segmentFromDocument(document()) ?? emptySegment();
  const masks = () => segment().masks ?? [];

  async function apply(next) {
    const ok = await setSegment(next);
    if (ok) requestPreview?.();
    return ok;
  }

  return {
    state,
    segment,
    masks,

    /** 选中一个蒙版（仅面板状态，不写文档）。 */
    selectMask(maskId) {
      state.selectedMaskId = maskId ?? null;
    },

    /** 设置覆盖显示模式（仅影响面板绘制，不进文档）。 */
    setOverlay(mode) {
      state.overlay = normalizeOverlay(mode);
    },

    /** 设置当前局部工具（仅面板状态）。 */
    setTool(tool) {
      state.localTool = tool || "linear";
    },

    /** 新建蒙版（纯段构造 + 提交），返回选中 ID。 */
    async newMask(name) {
      const seg = segment();
      const id = (seg.masks ?? []).reduce((max, m) => Math.max(max, m.id), 0) + 1;
      const mask = {
        id,
        name: name || `蒙版 ${id}`,
        enabled: true,
        components: [],
        edge: { inset: 0, smooth: 0, feather: 0 },
        refine: [],
        inverted: false,
        params: {},
      };
      const ok = await apply({ version: seg.version ?? 1, masks: [...(seg.masks ?? []), mask] });
      if (ok) state.selectedMaskId = id;
      return ok ? id : null;
    },

    /** 复制蒙版。 */
    duplicate(maskId) {
      return apply(duplicateMask(segment(), maskId));
    },

    /** 删除蒙版；若删的是选中项则清空选中。V4-13：引用该蒙版的 LUT 先列出依赖并一次确认移除。 */
    async deleteMask(maskId) {
      const next = removeMask(segment(), maskId);
      const deps = typeof lutDepsForMask === "function" ? lutDepsForMask(maskId) ?? [] : [];
      let ok;
      if (deps.length && typeof unbindLutsForMask === "function") {
        const message = `以下 LUT 正在使用这个蒙版：\n${deps.map((name) => `· ${name}`).join("\n")}\n\n删除蒙版将同时移除这些 LUT 条目（可一步撤销恢复）。继续？`;
        if (!window.confirm(message)) return false;
        ok = await unbindLutsForMask(maskId, next);
        if (ok) requestPreview?.();
      } else if (deps.length) {
        window.alert?.("该蒙版仍被 LUT 使用；请先在「风格 · 当前 LUT」换绑或移除受影响条目。");
        return false;
      } else {
        ok = await apply(next);
      }
      if (ok && state.selectedMaskId === maskId) state.selectedMaskId = null;
      return ok;
    },

    /** 启停蒙版。 */
    toggleMask(maskId) {
      return apply(
        updateMask(segment(), maskId, (m) => {
          m.enabled = m.enabled === false;
          return m;
        }),
      );
    },

    /** 重命名蒙版。 */
    renameMask(maskId, name) {
      return apply(
        updateMask(segment(), maskId, (m) => {
          m.name = name;
          return m;
        }),
      );
    },

    /** 整蒙版反选。 */
    invertMask(maskId) {
      return apply(
        updateMask(segment(), maskId, (m) => {
          m.inverted = !m.inverted;
          return m;
        }),
      );
    },

    /** V3-14/3.3：追加一笔人工补擦（加画/擦除），只改指定蒙版。 */
    addRefine(maskId, stroke) {
      return apply(addRefineStroke(segment(), maskId, stroke));
    },

    /** V3-14/3.3：设置人物边界上限（P′）引用。 */
    setBoundary(maskId, ref) {
      return apply(setMaskBoundary(segment(), maskId, ref));
    },

    /** V3-14/3.3：设置最终保护覆盖（全保护处保持原样）。 */
    setProtection(maskId, ref) {
      return apply(setMaskProtection(segment(), maskId, ref));
    },

    /** 启停组件。 */
    toggleComponent(maskId, componentId) {
      return apply(
        updateMask(segment(), maskId, (m) => {
          const c = (m.components ?? []).find((x) => x.id === componentId);
          if (c) c.enabled = c.enabled === false;
          return m;
        }),
      );
    },

    /** 删除组件。 */
    deleteComponent(maskId, componentId) {
      return apply(
        updateMask(segment(), maskId, (m) => {
          m.components = (m.components ?? []).filter((c) => c.id !== componentId);
          return m;
        }),
      );
    },

    /** 设置组件的组合运算（add/subtract/intersect）。 */
    setComponentBlend(maskId, componentId, blend) {
      return apply(
        updateMask(segment(), maskId, (m) => {
          const component = (m.components ?? []).find((c) => c.id === componentId);
          if (component) component.blend = blend;
          return m;
        }),
      );
    },

    /** 反选单个组件。 */
    invertComponent(maskId, componentId) {
      return apply(
        updateMask(segment(), maskId, (m) => {
          const component = (m.components ?? []).find((c) => c.id === componentId);
          if (component) component.inverted = !component.inverted;
          return m;
        }),
      );
    },

    /** 调整笔刷半径（含快捷键 [ ] 调用），钳在 [1, 512]。 */
    nudgeBrushSize(delta) {
      state.brush.radius = Math.max(1, Math.min(512, state.brush.radius + delta));
      return state.brush.radius;
    },

    /** 面板列表视图模型（供 DOM 渲染）。 */
    viewModel() {
      const seg = segment();
      return {
        masks: (seg.masks ?? []).map((m, i) => ({
          id: m.id,
          name: m.name,
          label: maskLabel(m, i),
          enabled: m.enabled !== false,
          selected: m.id === state.selectedMaskId,
          components: (m.components ?? []).map((c) => ({
            id: c.id,
            enabled: c.enabled !== false,
            kind: componentKindLabel(c.geometry?.kind),
            blend: blendLabel(c.blend),
            inverted: Boolean(c.inverted),
          })),
        })),
        overlay: state.overlay,
        overlayLabel: OVERLAY_LABELS[state.overlay],
        tool: state.localTool,
        locate: locateTarget(state.selectedMaskId, seg.masks),
      };
    },

    // ---- 固定范围候选（显影底图取样 → 确认挂到选中蒙版的范围组件） ----

    /** 当前候选（只读投影）。 */
    candidate() {
      return candidate ? { ...candidate } : null;
    },

    /** 从显影底图生成范围候选。rule 为 RangeRuleWire。 */
    async requestRange(rule) {
      if (!invoke) return null;
      try {
        const ctx = readContext?.() ?? {};
        candidate = await invoke("prod_request_range_candidate", {
          ruleJson: JSON.stringify(rule),
          activation: ctx.activationId ?? null,
        });
        return candidate;
      } catch (error) {
        return null;
      }
    },

    /**
     * 确认候选：对象入档拿到引用，随后把范围组件挂上 object_id（缺则新建）。
     * 返回对象 ID；无候选或无选中蒙版时返回 null。
     */
    async confirmRange(maskId) {
      if (!invoke || !candidate) return null;
      try {
        const ctx = readContext?.() ?? {};
        const confirm = await invoke("prod_confirm_range_candidate", {
          activation: ctx.activationId ?? null,
        });
        if (!confirm?.object_id) return null;
        const geometryKind = candidate.kind === "luminance" ? "luminance_range" : "color_range";
        const ok = await apply(
          updateMask(segment(), maskId, (m) => {
            const geometry = {
              kind: geometryKind,
              object_id: confirm.object_id,
              develop_prefix: confirm.develop_prefix,
            };
            const existing = (m.components ?? []).find((c) => c.geometry?.kind === geometryKind);
            if (existing) {
              existing.geometry = geometry;
            } else {
              const id = (m.components ?? []).reduce((max, c) => Math.max(max, c.id), 0) + 1;
              m.components = [...(m.components ?? []), { id, enabled: true, blend: "add", inverted: false, geometry }];
            }
            return m;
          }),
        );
        candidate = null;
        return ok ? confirm.object_id : null;
      } catch {
        return null;
      }
    },

    /** 取消候选（不写任何状态）。 */
    cancelRange() {
      candidate = null;
    },

    // ---- 画笔预设（本机偏好） ----
    presets() {
      return presets.slice();
    },
    setBrush(settings) {
      state.brush = { ...state.brush, ...settings };
    },
    savePreset(name) {
      presets = upsertPreset(presets, name, state.brush);
      saveBrushPresets(presets, storage);
      return presets.slice();
    },
    loadPreset(name) {
      const found = presets.find((p) => p.name === name);
      if (found) state.brush = { ...DEFAULT_BRUSH, ...found };
      return state.brush;
    },
    deletePreset(name) {
      presets = removePreset(presets, name);
      saveBrushPresets(presets, storage);
      return presets.slice();
    },
  };
}

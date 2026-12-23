// V3-16 · 五官细节、头发与妆容控制器：按当前人物与部位读写 features 段。
// 参数写入复用 V3-15 的整段手势命令（EditPatch::Portrait 已含 features），本模块只做
// 部位枚举、参数↔滑杆映射与对照/覆盖/诊断接线。纯函数导出以便离线单测。

export const PARTS = [
  { label: "left_eye", name: "左眼" },
  { label: "right_eye", name: "右眼" },
  { label: "lips", name: "嘴唇" },
  { label: "teeth", name: "牙齿" },
  { label: "hair", name: "头发" },
  { label: "brow", name: "眉色" },
  { label: "eyeshadow", name: "眼影" },
  { label: "blush", name: "腮红" },
  { label: "lipstick", name: "唇妆" },
];

export function clone(segment) {
  return segment ? JSON.parse(JSON.stringify(segment)) : null;
}

/// 定位条目下某部位项（返回可读写引用；不存在返回 null）。
export function partItem(entry, label) {
  const f = entry?.features;
  if (!f) return null;
  switch (label) {
    case "left_eye": return f.facial?.left_eye ?? null;
    case "right_eye": return f.facial?.right_eye ?? null;
    case "lips": return f.facial?.lips ?? null;
    case "teeth": return f.facial?.teeth ?? null;
    case "hair": return f.hair?.hair ?? null;
    case "brow": return f.cosmetic?.brow ?? null;
    case "eyeshadow": return f.cosmetic?.eyeshadow ?? null;
    case "blush": return f.cosmetic?.blush ?? null;
    case "lipstick": return f.cosmetic?.lipstick ?? null;
    default: return null;
  }
}

/// 列出某条目已建档的部位（有项即可，参数可中性）。
export function listedParts(entry) {
  return PARTS.filter((part) => partItem(entry, part.label));
}

/// 部位参数 → 四个滑杆值 + 颜色。不同部位映射不同字段。
export function paramsToSliders(label, params) {
  const p = params ?? {};
  switch (label) {
    case "left_eye":
    case "right_eye":
      return { primary: p.whiten ?? 0, secondary: p.reduce_cast ?? 0, detail: p.iris_detail ?? 0, gloss: p.sparkle ?? 0, color: null };
    case "lips":
      return { primary: 0, secondary: p.hue ?? 0, detail: p.saturation ?? 0, gloss: 0, color: null };
    case "teeth":
      return { primary: p.whiten ?? 0, secondary: p.reduce_cast ?? 0, detail: 0, gloss: 0, color: null };
    case "hair":
      return { primary: p.tint ?? 0, secondary: 0, detail: 0, gloss: p.gloss ?? 0, color: null };
    case "brow":
    case "eyeshadow":
    case "blush":
    case "lipstick":
      return { primary: p.opacity ?? 0, secondary: 0, detail: 0, gloss: 0, color: p.color ?? null };
    default:
      return { primary: 0, secondary: 0, detail: 0, gloss: 0, color: null };
  }
}

/// 滑杆值 → 部位参数（只写该部位实际使用的字段，其余不动）。
export function slidersToParams(label, params, values) {
  const next = { ...(params ?? {}) };
  switch (label) {
    case "left_eye":
    case "right_eye":
      next.whiten = values.primary;
      next.reduce_cast = values.secondary;
      next.iris_detail = values.detail;
      next.sparkle = values.gloss;
      break;
    case "lips":
      next.hue = values.secondary;
      next.saturation = values.detail;
      break;
    case "teeth":
      next.whiten = values.primary;
      next.reduce_cast = values.secondary;
      break;
    case "hair":
      next.tint = values.primary;
      next.gloss = values.gloss;
      break;
    case "brow":
    case "eyeshadow":
    case "blush":
    case "lipstick":
      next.opacity = values.primary;
      if (values.color) next.color = values.color;
      break;
    default:
      break;
  }
  return next;
}

/// sRGB 十六进制 → 线性工作 RGB（近似 2.2 伽马），与 core 妆容目标色同口径。
export function hexToLinear(hex) {
  const text = String(hex ?? "#b06a4a").replace("#", "");
  const byte = (i) => parseInt(text.slice(i, i + 2), 16) / 255;
  return [0, 2, 4].map((i) => {
    const s = byte(i);
    return s <= 0.04045 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  });
}

/// 线性工作 RGB → sRGB 十六进制（仅用于把存档色回填到 color 控件）。
export function linearToHex(rgb) {
  const toByte = (v) => {
    const s = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
    return Math.round(Math.max(0, Math.min(1, s)) * 255).toString(16).padStart(2, "0");
  };
  return `#${toByte(rgb[0])}${toByte(rgb[1])}${toByte(rgb[2])}`;
}

export function nextCompare(current, group) {
  return current === group ? "" : group;
}

function defaultColor(label) {
  if (label === "hair") return "#5a3a2a";
  if (label === "lipstick" || label === "lips") return "#b06a4a";
  if (label === "blush") return "#c98a86";
  if (label === "brow") return "#6b4a3a";
  return "#8a6a9a";
}

export function createPortraitFeaturesController({
  document: doc,
  invoke,
  readContext,
  status,
  fail,
  applyRevision,
  requestPreview,
  readCompare,
  setCompare,
  readSelectedId,
  openRepairTool,
}) {
  const el = {
    panel: doc.getElementById("v316-controls"),
    part: doc.getElementById("v316-part"),
    suggest: doc.getElementById("v316-suggest"),
    candidates: doc.getElementById("v316-candidates"),
    overlay: doc.getElementById("v316-overlay"),
    diagnose: doc.getElementById("v316-diagnose"),
    primary: doc.getElementById("v316-primary"),
    primaryOut: doc.getElementById("v316-primary-out"),
    secondary: doc.getElementById("v316-secondary"),
    secondaryOut: doc.getElementById("v316-secondary-out"),
    detail: doc.getElementById("v316-detail"),
    detailOut: doc.getElementById("v316-detail-out"),
    gloss: doc.getElementById("v316-gloss"),
    glossOut: doc.getElementById("v316-gloss-out"),
    color: doc.getElementById("v316-color"),
    toggle: doc.getElementById("v316-toggle"),
    reset: doc.getElementById("v316-reset"),
    stray: doc.getElementById("v316-stray-hair"),
    compareFacial: doc.getElementById("v316-compare-facial"),
    compareHair: doc.getElementById("v316-compare-hair"),
    compareCosmetic: doc.getElementById("v316-compare-cosmetic"),
    compareAll: doc.getElementById("v316-compare-all"),
    status: doc.getElementById("v316-status"),
  };

  let segment = null;
  let entryId = null;
  let label = "";
  let gesture = null;
  let pendingDraft = Promise.resolve();
  let busy = false;
  let suggestWire = null;

  function currentEntry() {
    return segment?.entries?.find((e) => e.entry_id === entryId) ?? null;
  }

  function syncPartList() {
    if (!el.part) return;
    const entry = currentEntry();
    const parts = entry ? listedParts(entry) : [];
    const options = parts.length
      ? parts.map((p) => {
          const option = doc.createElement("option");
          option.value = p.label;
          option.textContent = p.name;
          return option;
        })
      : [(() => {
          const option = doc.createElement("option");
          option.value = "";
          option.textContent = "（未建档，先在「人物」确认范围）";
          return option;
        })()];
    el.part.replaceChildren(...options);
    if (label && parts.some((p) => p.label === label)) {
      el.part.value = label;
    } else {
      label = parts.length ? parts[0].label : "";
      if (parts.length) el.part.value = label;
    }
  }

  function syncSliders() {
    const item = label ? partItem(currentEntry(), label) : null;
    const values = paramsToSliders(label, item?.params);
    const set = (input, out, value) => {
      if (!input) return;
      if (doc.activeElement !== input) input.value = String(value);
      if (out) out.textContent = Number(value).toFixed(2);
    };
    set(el.primary, el.primaryOut, values.primary);
    set(el.secondary, el.secondaryOut, values.secondary);
    set(el.detail, el.detailOut, values.detail);
    set(el.gloss, el.glossOut, values.gloss);
    if (el.color) {
      el.color.value = values.color ? linearToHex(values.color) : defaultColor(label);
    }
    if (el.toggle) el.toggle.textContent = item?.enabled === false ? "启用" : "停用";
    for (const [button, group] of [
      [el.compareFacial, "facial"],
      [el.compareHair, "hair"],
      [el.compareCosmetic, "cosmetic"],
      [el.compareAll, "all"],
    ]) {
      if (!button) continue;
      const on = (readCompare?.() ?? "").split("@")[0] === group;
      button.dataset.active = on ? "1" : "0";
      button.setAttribute?.("aria-pressed", String(on));
    }
  }

  function syncFromDocument() {
    const ctx = readContext();
    const next = clone(ctx.portraitSegment ?? null);
    const selected = readSelectedId?.() ?? null;
    segment = next;
    suggestWire = null;
    renderCandidates();
    if (selected && next?.entries?.some((e) => e.entry_id === selected)) {
      entryId = selected;
    } else if (next?.entries?.length) {
      entryId = next.entries[0].entry_id;
    } else {
      entryId = null;
    }
    syncPartList();
    syncSliders();
  }

  function readSliderValues() {
    const values = {
      primary: Number(el.primary?.value ?? 0),
      secondary: Number(el.secondary?.value ?? 0),
      detail: Number(el.detail?.value ?? 0),
      gloss: Number(el.gloss?.value ?? 0),
    };
    if (el.color && ["brow", "eyeshadow", "blush", "lipstick"].includes(label)) {
      values.color = hexToLinear(el.color.value);
    }
    return values;
  }

  /// 把当前滑杆写进段的副本（供草稿与提交共用）。
  function withEditedParams(mutate) {
    if (!segment || !entryId || !label || busy) return null;
    const next = clone(segment);
    const entry = next.entries.find((e) => e.entry_id === entryId);
    const item = partItem(entry, label);
    if (!entry || !item) return null;
    mutate(entry, item);
    return next;
  }

  async function beginGesture() {
    if (gesture) return gesture;
    const token = await invoke("prod_portrait_gesture_begin");
    gesture = { session: token.session, gesture: token.gesture };
    return gesture;
  }

  function tokenReq() {
    return gesture ? { token: { session: gesture.session, gesture: gesture.gesture } } : null;
  }

  function onSliderInput() {
    const next = withEditedParams((entry, item) => {
      item.params = slidersToParams(label, item.params, readSliderValues());
    });
    if (!next) return;
    pendingDraft = pendingDraft.then(async () => {
      try {
        await beginGesture();
        await invoke("prod_portrait_gesture_draft", {
          req: { ...tokenReq(), segment: next, activation: readContext().activationId },
        });
        requestPreview?.();
      } catch (error) {
        fail(error?.message || String(error));
      }
    });
  }

  async function onSliderChange() {
    if (!gesture) return;
    try {
      await pendingDraft;
      const out = await invoke("prod_portrait_gesture_commit", { req: tokenReq() });
      gesture = null;
      if (applyRevision?.(out, readContext().activationId) === false) return;
      status("五官/头发/妆容已更新");
      requestPreview?.();
      syncFromDocument();
    } catch (error) {
      gesture = null;
      fail(error?.message || String(error));
    }
  }

  async function commitSegment(mutate, note) {
    const next = withEditedParams(mutate);
    if (!next || busy) return;
    busy = true;
    try {
      // 3.2：新旧唇妆/腮红重叠时先提示，同意后把旧项归零与采用新项合成一步。
      if (["lipstick", "blush"].includes(label)) {
        const conflict = await invoke("prod_feature_makeup_conflict", {
          req: { entryId, label },
        });
        if (conflict?.conflict) {
          const part = label === "lipstick" ? "旧唇色" : "旧腮红";
          const agreed = doc.defaultView?.confirm
            ? doc.defaultView.confirm(`${part}与新部位重叠，采用新项会把${part}归零（可整步撤销）。继续？`)
            : true;
          if (!agreed) return;
          const out = await invoke("prod_feature_adopt_makeup", {
            req: { label, segment: next, activation: readContext().activationId },
          });
          if (applyRevision?.(out, readContext().activationId) === false) return;
          status(note);
          requestPreview?.();
          syncFromDocument();
          return;
        }
      }
      const out = await invoke("prod_portrait_apply", {
        req: { segment: next, activation: readContext().activationId },
      });
      if (applyRevision?.(out, readContext().activationId) === false) return;
      status(note);
      requestPreview?.();
      syncFromDocument();
    } catch (error) {
      fail(error?.message || String(error));
    } finally {
      busy = false;
    }
  }

  function toggleCompare(group) {
    const current = readCompare?.() ?? "";
    // 当前组（同人物）再点取消；带当前稳定条目 ID， avoids 旁路其他人。
    const currentGroup = current.split("@")[0];
    const next = currentGroup === group ? "" : `${group}@${entryId}`;
    setCompare?.(next);
    syncSliders();
  }

  function renderCandidates() {
    if (!el.candidates) return;
    if (!suggestWire || !suggestWire.candidates?.length) {
      el.candidates.replaceChildren();
      return;
    }
    const rows = suggestWire.candidates.map((c) => {
      const row = doc.createElement("div");
      const name = PARTS.find((p) => p.label === c.label)?.name ?? c.label;
      const reliable = c.reliability >= 0.6 && !c.reason;
      const text = doc.createElement("span");
      text.textContent = `${name} ${c.x0},${c.y0}–${c.x1},${c.y1}${reliable ? "" : `（不可靠：${c.reason || "低置信"}）`}`;
      row.appendChild(text);
      if (reliable) {
        const adopt = doc.createElement("button");
        adopt.type = "button";
        adopt.textContent = "采用";
        adopt.addEventListener("click", () => { void adoptCandidate(c); });
        row.appendChild(adopt);
      }
      return row;
    });
    el.candidates.replaceChildren(...rows);
  }

  async function suggest() {
    if (!entryId || busy) return;
    const activation = readContext().activationId;
    try {
      const wire = await invoke("prod_feature_suggest", { req: { entryId, activation } });
      if (activation !== readContext().activationId || wire?.entry_id !== entryId) return;
      suggestWire = wire;
      renderCandidates();
      status(wire.candidates?.length ? "候选已就绪，逐处采用后建档" : "未获得可靠候选，可手绘");
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  /// 采用候选：用矩形中心与半径走既有手绘覆盖命令生成范围对象，再绑定到部位。
  async function adoptCandidate(candidate) {
    if (!entryId || busy) return;
    const cx = (candidate.x0 + candidate.x1) / 2;
    const cy = (candidate.y0 + candidate.y1) / 2;
    const radius = Math.max(2, Math.round(Math.max(candidate.x1 - candidate.x0, candidate.y1 - candidate.y0) / 2));
    busy = true;
    try {
      const covered = await invoke("prod_portrait_paint_cover", {
        req: {
          strokes: [{ erase: false, radius, feather: 0.25, paths: [[{ x: cx, y: cy }]] }],
          protection: false,
          activation: readContext().activationId,
        },
      });
      const out = await invoke("prod_feature_bind_range", {
        req: { entryId, personObjectId: "", label: candidate.label, objectId: covered.object_id, protection: false, activation: readContext().activationId },
      });
      status(`已采用${PARTS.find((p) => p.label === candidate.label)?.name ?? candidate.label}候选`);
      suggestWire = null;
      renderCandidates();
      syncFromDocument();
      void out;
    } catch (error) {
      fail(error?.message || String(error));
    } finally {
      busy = false;
    }
  }

  async function showOverlay() {
    if (!entryId || !label) return;
    try {
      const overlay = await invoke("prod_feature_overlay", {
        req: { entryId, label, mode: "color" },
      });
      status(overlay?.width ? "覆盖已生成" : "该部位尚未绑定范围（待设置）");
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  async function diagnose() {
    try {
      const rows = await invoke("prod_feature_diagnostics");
      const mine = (rows ?? []).filter((row) => row.entryId === entryId);
      if (!mine.length) {
        status("当前生效部位依赖正常或未建档");
      } else {
        const missing = mine.filter((row) => row.status === "missing");
        status(missing.length
          ? `${missing.length} 处依赖缺失，成片受阻；恢复对象或停用该项后可出片`
          : "生效部位依赖正常");
      }
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  // 事件绑定
  for (const [input, out] of [
    [el.primary, el.primaryOut],
    [el.secondary, el.secondaryOut],
    [el.detail, el.detailOut],
    [el.gloss, el.glossOut],
  ]) {
    input?.addEventListener("input", () => {
      if (out) out.textContent = Number(input.value).toFixed(2);
      onSliderInput();
    });
    input?.addEventListener("change", () => { void onSliderChange(); });
  }
  el.color?.addEventListener("change", () => {
    void commitSegment(() => {}, "颜色已更新");
  });
  el.part?.addEventListener("change", () => {
    label = el.part.value;
    syncSliders();
  });
  el.toggle?.addEventListener("click", () => {
    void commitSegment((entry, item) => { item.enabled = item.enabled === false; }, "部位已切换");
  });
  el.reset?.addEventListener("click", () => {
    void commitSegment((entry, item) => {
      const neutral = { left_eye: { whiten: 0, reduce_cast: 0, iris_detail: 0, sparkle: 0 },
        right_eye: { whiten: 0, reduce_cast: 0, iris_detail: 0, sparkle: 0 },
        lips: { hue: 0, saturation: 0, wrinkle: 0 },
        teeth: { reduce_cast: 0, whiten: 0 },
        hair: { tint: 0, gloss: 0 } }[label] ?? { opacity: 0, color: item.params.color };
      item.params = neutral;
    }, "该项已复位");
  });
  el.suggest?.addEventListener("click", () => { void suggest(); });
  el.overlay?.addEventListener("click", () => { void showOverlay(); });
  el.diagnose?.addEventListener("click", () => { void diagnose(); });
  el.stray?.addEventListener("click", () => openRepairTool?.());
  el.compareFacial?.addEventListener("click", () => toggleCompare("facial"));
  el.compareHair?.addEventListener("click", () => toggleCompare("hair"));
  el.compareCosmetic?.addEventListener("click", () => toggleCompare("cosmetic"));
  el.compareAll?.addEventListener("click", () => toggleCompare("all"));

  function setVisible(visible) {
    if (!el.panel) return;
    el.panel.hidden = !visible;
    if (visible) {
      syncFromDocument();
      if (readCompare?.()) setCompare?.("");
    } else {
      suggestWire = null;
      renderCandidates();
    }
  }

  return { setVisible, syncFromDocument, listedParts: () => label };
}

// C18 · 主体／天空候选与已确认区的右栏状态。只发意图与替换许可，不承载覆盖样点。

const KINDS = new Set(["subject", "sky"]);

export function isAutoKind(kind) {
  return KINDS.has(kind);
}

const MESSAGES = {
  "auto.no_result": "没有找到可靠结果；已有选区未改变。",
  "auto.unavailable": "当前设备不支持这个离线功能；手工局部工具仍可用。",
  "auto.failed": "本机识别失败；可重试或继续用手工局部工具。",
  "auto.budget": "系统资源不足，识别未启动；可稍后重试。",
  "auto.replace_required": "已有同类选区；请明确选择「替换」。",
};

/** 候选预览的灰度值按 64×64 行序绘制到给定 canvas；没有候选时清空。 */
export function paintCandidatePreview(canvas, candidate) {
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  const w = canvas.width, h = canvas.height;
  ctx.clearRect(0, 0, w, h);
  if (!candidate?.preview?.length) return;
  const side = Math.round(Math.sqrt(candidate.preview.length));
  if (side * side !== candidate.preview.length) return;
  const off = document.createElement("canvas");
  off.width = side; off.height = side;
  const octx = off.getContext("2d");
  const image = octx.createImageData(side, side);
  candidate.preview.forEach((value, index) => {
    image.data[index * 4] = 255;
    image.data[index * 4 + 1] = 60;
    image.data[index * 4 + 2] = 60;
    image.data[index * 4 + 3] = value;
  });
  octx.putImageData(image, 0, 0);
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(off, 0, 0, w, h);
}

/** 把当前区的反选标记翻转，保留对象、笔迹与局部参数；一次补丁一次修订。 */
export function invertAutoRegion(region) {
  const g = region?.geometry;
  if (!isAutoKind(g?.kind)) return null;
  return {
    id: region.id,
    enabled: region.enabled !== false,
    geometry: { ...g, inverted: !Boolean(g.inverted) },
    params: region.params ?? {},
  };
}

/** 自动区一笔携带落笔时的所见侧，反选后再修边不会把加减解释反。 */
export function autoStroke(stroke, inverted) {
  return { stroke, inverted: Boolean(inverted) };
}

export function createAutoMaskController({ invoke, applyPatches, current, status }) {
  const state = {
    kind: "subject",
    candidates: { subject: null, sky: null },
    reasons: { subject: "", sky: "" },
    busy: false,
  };

  function candidate() {
    return state.candidates[state.kind];
  }

  function existingRegion(kind = state.kind) {
    const regions = current()?.local_regions ?? [];
    return regions.find((region) => region.geometry?.kind === kind) ?? null;
  }

  function message() {
    if (state.reasons[state.kind]) {
      return MESSAGES[state.reasons[state.kind]] ?? state.reasons[state.kind];
    }
    if (candidate()) {
      return existingRegion()
        ? "未应用候选：旧选区仍在生效。确认替换会清除原反选和手修，保留参数与开关。"
        : "未应用候选：确认后才开始影响照片。";
    }
    const region = existingRegion();
    return region
      ? "已有选区：选中只查看或继续修边；「本机识别」会先看新候选，不会直接替换。"
      : "在本机离线生成覆盖；先看候选，再决定是否应用。";
  }

  async function detect(kind = state.kind) {
    if (!isAutoKind(kind) || state.busy) return null;
    state.kind = kind;
    state.busy = true;
    state.reasons[kind] = "";
    status(`${kind === "subject" ? "主体" : "天空"}识别在本机进行…`);
    try {
      const wire = await invoke("prod_auto_detect", { req: { kind } });
      state.candidates[kind] = wire.candidates?.[0] ?? null;
      state.reasons[kind] = wire.candidates?.length ? "" : wire.reason || "auto.failed";
      status(message());
      return state.candidates[kind];
    } catch (error) {
      state.candidates[kind] = null;
      state.reasons[kind] = error?.message
        || (typeof error === "string" ? error : String(error || "auto.failed"));
      status(message());
      return null;
    } finally {
      state.busy = false;
    }
  }

  async function apply(replace = false) {
    if (!candidate() || state.busy) return null;
    state.busy = true;
    try {
      const confirmed = await invoke("prod_auto_confirm", {
        req: { kind: state.kind, replace, candidateId: candidate().candidate_id },
      });
      state.candidates[state.kind] = null;
      status(`已${replace ? "替换" : "应用"}选区，修订 ${confirmed.revision}。`);
      return confirmed;
    } catch (error) {
      const code = error?.message ?? String(error);
      if (code.includes("auto.model_changed") || code.includes("auto.candidates")) {
        state.candidates[state.kind] = null;
        state.reasons[state.kind] = "候选已失效，请重新识别。";
        status(message());
      } else {
        status(MESSAGES[code] ?? code);
      }
      return null;
    } finally {
      state.busy = false;
    }
  }

  async function cancel(kind = state.kind) {
    state.candidates[kind] = null;
    state.reasons[kind] = "";
    status(message());
    // 让服务端候选槽与代次一并失效：迟到回执/旧所见候选不能再写入。
    try {
      await invoke("prod_auto_cancel", {});
    } catch {
      // 本地已放弃候选；后端调用失败不影响 UI 状态（下次识别会重新取键）。
    }
  }

  function setKind(kind) {
    if (!isAutoKind(kind)) return;
    state.kind = kind;
    status(message());
  }

  // V3-14/2.2：点选物体。候选只存所见 key + 实例摘要，落点由画布映射后传入。
  const object = { detection: null, hit: null, overlay: null, busy: false };
  let objectGeneration = 0;
  let hitGeneration = 0;

  async function detectObjects() {
    if (object.busy) return null;
    const generation = ++objectGeneration;
    object.overlay = null;
    object.busy = true;
    status("正在本机分离前景实例…");
    try {
      const detection = await invoke("prod_auto_object_detect");
      if (generation !== objectGeneration) return null;
      object.detection = detection;
      object.hit = null;
      status(
        object.detection?.instances?.length
          ? `分离出 ${object.detection.instances.length} 件物体，在画面上点选。`
          : "没有可分出的物体，允许改点或手绘。",
      );
      return object.detection;
    } catch (error) {
      if (generation !== objectGeneration) return null;
      object.detection = null;
      object.hit = null;
      status(error?.message ?? String(error));
      return null;
    } finally {
      if (generation === objectGeneration) object.busy = false;
    }
  }

  /** 在所见候选上按 S 坐标落点命中；重复点同一处循环改选。 */
  async function hitObject(x, y) {
    if (!object.detection?.key) return null;
    const generation = objectGeneration;
    const pick = ++hitGeneration;
    try {
      const hit = await invoke("prod_auto_object_hit", {
        req: { x, y, current: object.hit, seen: object.detection.key },
      });
      if (generation !== objectGeneration || pick !== hitGeneration) return null;
      object.hit = hit;
      object.overlay = null;
      status(hit == null ? "只命中背景，换一处点或手绘细分。" : `已选中第 ${hit + 1} 件。`);
      if (hit != null) {
        const overlay = await invoke("prod_auto_object_overlay", { req: { hit, seen: object.detection.key } });
        if (generation !== objectGeneration || pick !== hitGeneration) return null;
        object.overlay = overlay;
      }
      return hit;
    } catch (error) {
      if (generation === objectGeneration) status(error?.message ?? String(error));
      return null;
    }
  }

  /** 确认命中实例成 auto_object 范围对象，返回引用供挂到命名蒙版。 */
  async function confirmObject() {
    if (!object.detection?.key || object.hit == null) return null;
    const generation = objectGeneration;
    try {
      const confirmed = await invoke("prod_auto_object_confirm", {
        req: { hit: object.hit, seen: object.detection.key },
      });
      if (generation !== objectGeneration) return null;
      status("已应用所选物体。");
      object.detection = null;
      object.hit = null;
      object.overlay = null;
      return confirmed;
    } catch (error) {
      if (generation === objectGeneration) status(error?.message ?? String(error));
      return null;
    }
  }

  function cancelObjects() {
    ++objectGeneration;
    object.busy = false;
    object.detection = null;
    object.hit = null;
    object.overlay = null;
    status("已放弃点选候选。");
  }

  async function invert() {
    const region = existingRegion();
    if (!region) return null;
    const patch = invertAutoRegion(region);
    if (!patch) return null;
    await applyPatches([{ kind: "localRegion", ...patch }], { commit: true });
    status("已反选；后续加减按当前所见范围生效。");
    return patch;
  }

  return {
    state,
    detect,
    apply,
    cancel,
    setKind,
    invert,
    candidate,
    existingRegion,
    message,
    // V3-14/2.2 点选物体
    object,
    detectObjects,
    hitObject,
    confirmObject,
    cancelObjects,
  };
}

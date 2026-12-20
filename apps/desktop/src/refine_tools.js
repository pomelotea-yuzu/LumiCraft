// V3-17 · 自由液化与人物形变的纯数据工具：从拖动轨迹构造稳定笔迹、冻结/恢复、
// 按人/按部位启停与复位、分组对照。无 DOM/IPC 副作用，可单测；由控制器调用。

export const EMPTY_SEGMENT = Object.freeze({
  version: 2,
  liquify: { enabled: true, strokes: [], restores: [], freeze: [], freeze_version: 0 },
  shaping: { enabled: true, entries: [] },
});

export function cloneSegment(segment) {
  return segment ? JSON.parse(JSON.stringify(segment)) : null;
}

export function emptySegment() {
  return cloneSegment(EMPTY_SEGMENT);
}

/** 稳定 ID：前缀 + 单调序号，段内唯一；跨会话从段内最大值续。 */
export function nextId(prefix, segment, field = "strokes") {
  const used = collectIds(segment, field);
  let n = 1;
  while (used.has(`${prefix}${n}`)) n += 1;
  return `${prefix}${n}`;
}

function collectIds(segment, field) {
  const ids = new Set();
  if (!segment) return ids;
  for (const s of segment.liquify?.strokes ?? []) ids.add(s.id);
  for (const s of segment.liquify?.restores ?? []) ids.add(s.id);
  for (const s of segment.liquify?.freeze ?? []) ids.add(s.id);
  for (const e of segment.shaping?.entries ?? []) {
    ids.add(e.entry_id);
    for (const p of e.parts ?? []) ids.add(p.part_id);
  }
  return ids;
}

function brush(center, size, aspect = 1) {
  return {
    center: { x: center.x, y: center.y },
    axis_u: [size, 0],
    axis_v: [0, size * aspect],
  };
}

/**
 * 从拖动轨迹构造推移笔迹。锚点取屏幕坐标（投影由服务按 when 映射完成），
 * 逐段推力 = 相邻锚点的位移向量；径向笔用 delta 的标量分量表示有符号扩缩量。
 * 空轨迹、零位移或零力度返回 null（不记历史）。
 */
export function fitPushStrength(points, { size, strength, breaks = [] }) {
  let length = 0;
  for (let index = 1; index < points.length; index += 1) {
    if (!breaks.includes(index)) length += Math.hypot(points[index].x - points[index - 1].x, points[index].y - points[index - 1].y);
  }
  return length > 0 ? Math.min(strength, size * 0.16 / length) : 0;
}

export function buildPushStroke({ id, points, size = 20, strength = 1, softness = 0.5, freezeRef = 0, breaks = [] }) {
  if (!Array.isArray(points) || points.length < 2) return null;
  const anchors = points.map((p) => ({ x: p.x, y: p.y }));
  const deltas = [];
  let moved = false;
  for (let i = 1; i < anchors.length; i += 1) {
    if (breaks.includes(i)) { deltas.push([0, 0]); continue; }
    const dx = anchors[i].x - anchors[i - 1].x;
    const dy = anchors[i].y - anchors[i - 1].y;
    if (Math.abs(dx) > 1e-6 || Math.abs(dy) > 1e-6) moved = true;
    deltas.push([dx, dy]);
  }
  if (!moved || strength <= 0) return null;
  return {
    id,
    kind: "push",
    anchors,
    deltas,
    brushes: anchors.map((p) => brush(p, size)),
    softness,
    strength,
    freeze_ref: freezeRef,
    disabled: false,
  };
}

/** 单点径向笔：膨胀/收缩单击一次。 */
export function buildRadialStroke({ id, point, kind, size = 20, strength = 1, softness = 0.5, freezeRef = 0 }) {
  if (kind !== "inflate" && kind !== "deflate") return null;
  if (!point || strength <= 0) return null;
  const center = { x: point.x, y: point.y };
  const amp = kind === "inflate" ? size * 0.18 : -size * 0.18;
  return {
    id,
    kind,
    anchors: [center, center],
    deltas: [[amp, 0]],
    brushes: [brush(center, size), brush(center, size)],
    softness,
    strength,
    freeze_ref: freezeRef,
    disabled: false,
  };
}

/** 预览拖动把一个草稿笔替换到第 index 笔；index 固定为起笔前笔数，不累加。 */
export function draftStroke(segment, index, stroke) {
  const next = cloneSegment(segment) ?? emptySegment();
  next.liquify.strokes = next.liquify.strokes.slice(0, index);
  if (stroke) next.liquify.strokes.push(stroke);
  return next;
}

/** 冻结/解冻：画一笔保护轮廓；clearFreeze 只清当前冻结区，不动已落笔的引用。 */
export function applyFreeze(segment, stroke) {
  const next = cloneSegment(segment) ?? emptySegment();
  const group = next.liquify;
  const version = group.freeze_version ?? 0;
  if (group.freeze.length && group.strokes.some((item) => item.freeze_ref === version)) {
    group.frozen_versions ??= {};
    group.frozen_versions[version] = group.freeze;
  }
  group.freeze = stroke ? [...group.freeze, stroke] : [];
  group.freeze_version = version + 1;
  return next;
}

export function buildFreezeStroke({ id, points, size = 20, strength = 1 }) {
  if (!Array.isArray(points) || points.length < 1) return null;
  return {
    id,
    points: points.map((p) => ({ x: p.x, y: p.y })),
    radius: size,
    strength,
  };
}

/** 液化恢复笔：按权重把受影响笔迹的位移拉回零。 */
export function applyLiquifyRestore(segment, { id, targets, weights, center, size = 20 }) {
  const next = cloneSegment(segment) ?? emptySegment();
  if (!Array.isArray(targets) || !targets.length) return next;
  const w = targets.map((_, i) => weights?.[i] ?? 1);
  next.liquify.restores = (next.liquify.restores ?? []).filter((r) => r.id !== id);
  next.liquify.restores.push({
    id,
    targets: [...targets],
    brush: brush(center ?? { x: 0, y: 0 }, size),
    weights: w,
    disabled: false,
  });
  return next;
}

/** 删除原笔时同步去掉恢复笔对它的引用，避免悬空引用阻断落地。 */
export function removeStroke(segment, strokeId) {
  const next = cloneSegment(segment) ?? emptySegment();
  next.liquify.strokes = next.liquify.strokes.filter((s) => s.id !== strokeId);
  next.liquify.restores = (next.liquify.restores ?? []).map((r) => {
    const copy = JSON.parse(JSON.stringify(r));
    const keep = r.targets
      .map((t, i) => (t === strokeId ? null : i))
      .filter((i) => i !== null);
    copy.targets = keep.map((i) => r.targets[i]);
    copy.weights = keep.map((i) => r.weights[i]);
    return copy;
  }).filter((r) => r.targets.length > 0);
  return next;
}

/** 部位恢复：只减弱选中人当前部位的位移，保留标定与保护。 */
export function setPartRestore(segment, entryId, partId, value) {
  const next = cloneSegment(segment) ?? emptySegment();
  const entry = next.shaping.entries.find((e) => e.entry_id === entryId);
  const part = entry?.parts?.find((p) => p.part_id === partId);
  if (part) part.restore = Math.max(0, Math.min(1, value));
  return next;
}

/** 调部位位移量：只改 amount，保留侧别、几何、范围与保护。 */
export function setPartAmount(segment, entryId, partId, amount) {
  const next = cloneSegment(segment) ?? emptySegment();
  const entry = next.shaping.entries.find((e) => e.entry_id === entryId);
  const part = entry?.parts?.find((p) => p.part_id === partId);
  if (part) part.params.amount = Math.max(-1, Math.min(1, amount));
  return next;
}

/** 复位部位：参数归零、清除恢复，保留几何与保护。 */
export function resetPart(segment, entryId, partId) {
  const next = cloneSegment(segment) ?? emptySegment();
  const entry = next.shaping.entries.find((e) => e.entry_id === entryId);
  const part = entry?.parts?.find((p) => p.part_id === partId);
  if (part) {
    part.params.amount = 0;
    part.restore = 0;
  }
  return next;
}

/** 逐个部位切换启用；部位不存在时返回原段（不建条目）。 */
export function setPartEnabled(segment, entryId, partId, enabled) {
  const next = cloneSegment(segment) ?? emptySegment();
  const entry = next.shaping.entries.find((e) => e.entry_id === entryId);
  const part = entry?.parts?.find((p) => p.part_id === partId);
  if (part) part.enabled = !!enabled;
  return next;
}

/** 建立首项人物形变条目（候选/蒙版/手绘三路共用），返回新段与新条目 ID。 */
export function addShapingEntry(segment, { entryId, personObjectId, parts = [] }) {
  const next = cloneSegment(segment) ?? emptySegment();
  const existing = next.shaping.entries.find((e) => e.entry_id === entryId);
  if (existing) return { segment: next, entryId };
  next.shaping.entries.push({
    entry_id: entryId,
    person_object_id: personObjectId,
    enabled: true,
    parts,
  });
  return { segment: next, entryId };
}

/** 部位模板：左右以人物自身为准，成对部位强制带侧别。 */
export function makePart({ partId, kind, side, geometry, params, rangeObjectId }) {
  return {
    part_id: partId,
    kind,
    side: side ?? "center",
    enabled: true,
    geometry: geometry ?? null,
    params: params ?? { amount: 0, axis: [1, 0], inner: 1, outer: 2 },
    range_object_id: rangeObjectId ?? null,
    protect_object_id: null,
    exclude_object_id: null,
    restore: 0,
  };
}

/** 分组对照：点同一组再点取消；返回旁路组名（""=全部显示）。 */
export function nextCompare(current, group) {
  return current === group ? "" : group;
}

/** 候选矩形 → 部位标定几何：横轴两端、中心与半宽；退化矩形返回 null。 */
export function geometryFromRect(rect) {
  const [x0, y0, x1, y1] = rect;
  if (!(x1 > x0 && y1 > y0)) return null;
  const cy = (y0 + y1) / 2;
  const half = (x1 - x0) / 2;
  return {
    start: { x: x0, y: cy },
    end: { x: x1, y: cy },
    center: { x: (x0 + x1) / 2, y: cy },
    boundary: Math.max(1, half),
  };
}

/** 从可靠候选采用部位；不可靠/已有同 ID 时不重复建。 */
export function adoptCandidate(segment, entryId, candidate) {
  if (!(candidate.reliability > 0)) return cloneSegment(segment) ?? emptySegment();
  const geometry = geometryFromRect([candidate.x0, candidate.y0, candidate.x1, candidate.y1]);
  if (!geometry) return cloneSegment(segment) ?? emptySegment();
  const next = cloneSegment(segment) ?? emptySegment();
  const entry = next.shaping.entries.find((e) => e.entry_id === entryId);
  if (!entry || entry.parts.some((p) => p.part_id === candidate.label)) return next;
  entry.parts.push({
    part_id: candidate.label,
    kind: candidate.kind,
    side: candidate.side,
    enabled: true,
    geometry,
    params: {
      amount: 0,
      axis: [1, 0],
      inner: Math.max(1, geometry.boundary / 2),
      outer: Math.max(2, geometry.boundary * 2),
    },
    range_object_id: candidate.rangeObjectId ?? entry.person_object_id,
    protect_object_id: null,
    exclude_object_id: null,
    restore: 0,
  });
  return next;
}

/** 批量采用可靠候选；候选绑定条目/修订/激活一致性由调用方先核对。 */
export function adoptReliable(segment, entryId, wire) {
  if (!wire || (wire.entryId ?? wire.entry_id) !== entryId) return cloneSegment(segment) ?? emptySegment();
  let next = cloneSegment(segment) ?? emptySegment();
  for (const c of wire.candidates ?? []) {
    if (c.reliability > 0) next = adoptCandidate(next, entryId, c);
  }
  return next;
}

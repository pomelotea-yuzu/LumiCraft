// 源码模块边界整理 · 桌面批：覆盖层绘制。
// 只接收当前帧的只读投影；照片画布、手势编排与控制器仍由页面拥有。
export function createOverlayRenderer({
  canvas,
  ctx,
  geometrySourceToVisible,
  selectedRegion,
  repairSpots,
  radialHandles,
  warpMarkPoint,
  fix02,
  drawMaskOverlay,
  drawRangeCandidateOverlay,
  drawDiagnosticOverlay,
}) {
  let view = {};

function composedToDevice(mapping, point) {
  return {
    x: (point.x - mapping.originX) * mapping.scale + mapping.dx,
    y: (point.y - mapping.originY) * (mapping.scaleY ?? mapping.scale) + mapping.dy,
  };
}

function drawOverlay() {
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  // V3-11：蒙版权重覆盖（服务求值；在特定工具下由页面提供回调），画在手柄之下。
  if (view.maskOverlay && drawMaskOverlay) drawMaskOverlay(ctx, view.maskOverlay, view.maskOverlayMode);
  // V4-17/5：人物/部位有效覆盖（按当前呈现帧对齐；只读查看）。
  if (view.portraitOverlay && drawMaskOverlay) drawMaskOverlay(ctx, view.portraitOverlay, "color");
  // V3-11：范围候选覆盖预览（对照用），画在蒙版覆盖之上、手柄之下。
  if (view.rangeCandidateOverlay && drawRangeCandidateOverlay) {
    drawRangeCandidateOverlay(ctx, view.rangeCandidateOverlay);
  }
  if (view.diagnosticOverlay && drawDiagnosticOverlay) {
    drawDiagnosticOverlay(ctx, view.diagnosticOverlay);
  }
  if (view.generativeCoverage) drawGenerativeCoverageOverlay();
  if (view.generativePatch) drawGenerativePatchOverlay();
  if (view.gesture && view.fix02Pending > 0) {
    fix02("overlay", {
      intent: view.gesture.intent, coveredT: view.fix02LastInputT,
      pending: view.fix02Pending, phase: "painted",
    });
    view.fix02Pending = 0;
  }
  if (view.colorSampleMark?.device) {
    // V4-16/3：颜色范围取样标记——用同帧设备坐标，不随旧映射漂移。
    const d = view.colorSampleMark.device;
    const rgb = view.colorSampleMark.displayRgb ?? [255, 255, 255];
    ctx.save();
    ctx.strokeStyle = "#f2c14e";
    ctx.lineWidth = 2;
    const r = 10;
    ctx.beginPath();
    ctx.moveTo(d.x - r, d.y); ctx.lineTo(d.x + r, d.y);
    ctx.moveTo(d.x, d.y - r); ctx.lineTo(d.x, d.y + r);
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(d.x, d.y, 5, 0, Math.PI * 2);
    ctx.fillStyle = `rgb(${rgb[0]}, ${rgb[1]}, ${rgb[2]})`;
    ctx.fill();
    ctx.stroke();
    ctx.restore();
  }
  if (!view.mapping || view.compare) return;
  const m = view.mapping;
  // V3-08：取样位置十字标记（查看状态，跟随成片映射、不写历史）。
  if (view.sampleMark) {
    const d = composedToDevice(m, overlayPoint(view.sampleMark.source));
    ctx.strokeStyle = view.sampleMark.kind === "split" ? "#f2c14e" : "#4ea8f2";
    ctx.lineWidth = 1.5;
    const r = 9;
    ctx.beginPath();
    ctx.moveTo(d.x - r, d.y); ctx.lineTo(d.x + r, d.y);
    ctx.moveTo(d.x, d.y - r); ctx.lineTo(d.x, d.y + r);
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(d.x, d.y, 4, 0, Math.PI * 2);
    ctx.stroke();
  }
  const inCropView = view.tool === "crop";
  const doc = view.doc;
  if (view.tool === "gradient" && ["liquify", "refineLiquify"].includes(view.localTool)) {
    const hover = view.liquifyHover;
    if (view.localTool === "refineLiquify") drawFrozenArea(doc.refine?.liquify?.freeze ?? []);
    if (hover) {
      ctx.beginPath();
      ctx.strokeStyle = "#fff";
      ctx.lineWidth = 1.5;
      ctx.ellipse(hover.x, hover.y, hover.radius * m.scale,
        hover.radius * (m.scaleY ?? m.scale), 0, 0, Math.PI * 2);
      ctx.stroke();
    }
    return;
  }
  if (view.tool === "gradient" && view.localTool === "bodyShape") {
    drawShapingGuide(view.refinePart);
    return;
  }
  if (view.tool === "gradient" && view.localTool === "warp") return;
  if (inCropView && doc.crop && view.composition) {
    const a = composedToDevice(m, { x: doc.crop.x, y: doc.crop.y });
    const b = composedToDevice(m, { x: doc.crop.x + doc.crop.width, y: doc.crop.y + doc.crop.height });
    ctx.strokeStyle = "#f2c14e";
    ctx.lineWidth = 2;
    ctx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
    // FIX07-03：四角手柄只画在覆盖层，指示可直接缩放；不进照片帧或成片。
    ctx.fillStyle = "#f2c14e";
    for (const corner of [
      { x: a.x, y: a.y },
      { x: b.x, y: a.y },
      { x: b.x, y: b.y },
      { x: a.x, y: b.y },
    ]) {
      ctx.fillRect(corner.x - 4, corner.y - 4, 8, 8);
    }
    ctx.fillStyle = "rgba(0,0,0,0.35)";
    ctx.fillRect(0, 0, canvas.width, a.y);
    ctx.fillRect(0, b.y, canvas.width, canvas.height - b.y);
    ctx.fillRect(0, a.y, a.x, b.y - a.y);
    ctx.fillRect(b.x, a.y, canvas.width - b.x, b.y - a.y);
  }
  if (view.levelLine) {
    const a = composedToDevice(m, view.levelLine.start);
    const b = composedToDevice(m, view.levelLine.end);
    ctx.strokeStyle = "#f2c14e";
    ctx.lineWidth = 2;
    ctx.setLineDash([6, 4]);
    ctx.beginPath();
    ctx.moveTo(a.x, a.y);
    ctx.lineTo(b.x, b.y);
    ctx.stroke();
    ctx.setLineDash([]);
  }
  if (view.tool === "gradient" && view.localTool === "person") drawPersonCandidates();
  else if (view.tool === "gradient" && view.localTool === "makeup") drawMakeupOverlay();
  else if (view.tool === "gradient" && view.localTool === "skin") drawSkinSpots();
  else if (view.tool === "gradient") drawRegionOverlay(doc);
  if (view.tool === "portrait") {
    // V4-17/10：当前标定部位的内外半径、起止点与固定端；标定中显示已点起点。
    if (view.shapePart) drawShapingGuide(view.shapePart);
    if (view.shapeCalibrationStart) drawShapeCalibrationStart(view.shapeCalibrationStart);
    drawPortraitPaintOverlay();
  }
  if (view.tool === "repair") {
    drawRepairOverlay(doc);
    drawSampledRepairOverlay();
    drawPendingRepairSource();
    drawRepairStrokeOverlay();
    drawRepairProtectOverlay();
  }
}

function drawFrozenArea(freezes) {
  const m = view.mapping;
  ctx.save();
  ctx.strokeStyle = "rgba(89,190,255,0.45)";
  ctx.fillStyle = ctx.strokeStyle;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  for (const freeze of freezes) {
    const points = freeze.points.map((point) => composedToDevice(m, overlayPoint(point)));
    if (!points.length) continue;
    ctx.beginPath();
    const radius = freeze.radius * m.scale;
    if (points.length === 1) {
      ctx.arc(points[0].x, points[0].y, radius, 0, Math.PI * 2);
      ctx.fill();
    } else {
      ctx.lineWidth = radius * 2;
      ctx.moveTo(points[0].x, points[0].y);
      for (const point of points.slice(1)) ctx.lineTo(point.x, point.y);
      ctx.stroke();
    }
  }
  ctx.restore();
}

function drawShapingGuide(part) {
  if (!part?.geometry) return;
  const { start, end, center } = part.geometry;
  const project = (point) => composedToDevice(view.mapping, overlayPoint(point));
  const fixed = project(start);
  const endPoint = project(end);
  ctx.save();
  ctx.strokeStyle = "#f2c14e";
  ctx.fillStyle = "#f2c14e";
  ctx.lineWidth = 1.5;
  for (const radius of [part.params.inner, part.params.outer]) {
    ctx.setLineDash(radius === part.params.outer ? [5, 4] : []);
    ctx.beginPath();
    for (let i = 0; i <= 48; i += 1) {
      const angle = i * Math.PI / 24;
      const point = project({ x: center.x + radius * Math.cos(angle), y: center.y + radius * Math.sin(angle) });
      if (i === 0) ctx.moveTo(point.x, point.y);
      else ctx.lineTo(point.x, point.y);
    }
    ctx.stroke();
  }
  ctx.setLineDash([]);
  ctx.beginPath();
  ctx.moveTo(fixed.x, fixed.y);
  ctx.lineTo(endPoint.x, endPoint.y);
  ctx.stroke();
  ctx.fillRect(fixed.x - 4, fixed.y - 4, 8, 8);
  ctx.restore();
}

/** V4-17/10：手工标定已点起点（等待移动端；Esc 取消不改编辑）。 */
function drawShapeCalibrationStart(start) {
  const m = view.mapping;
  if (!m || view.compare) return;
  const p = composedToDevice(m, overlayPoint(start));
  ctx.save();
  ctx.strokeStyle = "#f2c14e";
  ctx.fillStyle = "#f2c14e";
  ctx.lineWidth = 2;
  ctx.beginPath();
  ctx.arc(p.x, p.y, 5, 0, Math.PI * 2);
  ctx.stroke();
  ctx.beginPath();
  ctx.moveTo(p.x - 8, p.y);
  ctx.lineTo(p.x + 8, p.y);
  ctx.moveTo(p.x, p.y - 8);
  ctx.lineTo(p.x, p.y + 8);
  ctx.stroke();
  ctx.restore();
}

/** V4-16：按源坐标点映射到设备坐标（形变缓存优先）。 */
function repairDevicePoint(point) {
  return composedToDevice(view.mapping, overlayPoint(warpMarkPoint(point)));
}

/** V4-16：画修复目标/保护形状轮廓（源坐标）。 */
function drawRepairShape(shape, style, width, dashed = false) {
  if (!shape) return;
  const m = view.mapping;
  const scale = (m.scale || 1) * (m.backing || 1);
  ctx.save();
  ctx.strokeStyle = style;
  ctx.lineWidth = width;
  ctx.setLineDash(dashed ? [5, 4] : []);
  if (shape.kind === "circle") {
    const c = repairDevicePoint(shape.center);
    ctx.beginPath();
    ctx.arc(c.x, c.y, Math.max(3, shape.radius * scale), 0, Math.PI * 2);
    ctx.stroke();
  } else if (shape.kind === "brush") {
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    for (const stroke of shape.strokes ?? []) {
      ctx.lineWidth = Math.max(1.5, stroke.radius * 2 * scale);
      for (const path of stroke.paths ?? []) {
        if (!path.length) continue;
        ctx.beginPath();
        path.forEach((point, index) => {
          const p = repairDevicePoint(point);
          if (index === 0) ctx.moveTo(p.x, p.y);
          else ctx.lineTo(p.x, p.y);
        });
        if (path.length === 1) {
          const p = repairDevicePoint(path[0]);
          ctx.lineTo(p.x + 0.01, p.y);
        }
        ctx.stroke();
      }
    }
  } else if (shape.kind === "area") {
    ctx.lineWidth = width;
    for (const component of shape.components ?? []) {
      const g = component.geometry;
      if (!g) continue;
      if (g.kind === "lasso" && (g.points ?? []).length >= 3) {
        ctx.beginPath();
        g.points.forEach((point, index) => {
          const p = repairDevicePoint(point);
          if (index === 0) ctx.moveTo(p.x, p.y);
          else ctx.lineTo(p.x, p.y);
        });
        ctx.closePath();
        ctx.stroke();
      } else if (g.kind === "radial") {
        const c = repairDevicePoint(g.center);
        ctx.beginPath();
        ctx.ellipse(c.x, c.y, Math.max(2, g.radius_x * scale), Math.max(2, g.radius_y * scale), 0, 0, Math.PI * 2);
        ctx.stroke();
      } else if (g.kind === "brush") {
        drawRepairShape({ kind: "brush", strokes: g.strokes ?? [] }, style, width, dashed);
      }
    }
  }
  ctx.restore();
}

/**
 * V3-12：取样修复标记——目标形状/取样源同形虚线+连线、保护轮廓。
 * 隐藏辅助标记后完全不画；标记不进成片也不进导出。
 */
function drawSampledRepairOverlay() {
  const m = view.mapping;
  if (!m || view.compare || view.markersHidden) return;
  const items = view.sampledRepairs ?? [];
  if (!items.length) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  for (const item of items) {
    if (item.entry === "legacy") continue;
    const selected = Number(item.id) === Number(view.sampledSelectedId);
    const target = item.target_anchor;
    const source = item.source_anchor;
    if (!target || !source) continue;
    const t = composedToDevice(m, overlayPoint(warpMarkPoint(target)));
    const s = composedToDevice(m, overlayPoint(warpMarkPoint(source)));
    const color = selected ? "#f2c14e" : "rgba(78,168,242,0.85)";
    // 目标实线圆（锚点）
    ctx.strokeStyle = color;
    ctx.lineWidth = selected ? 2.5 : 1.5;
    ctx.setLineDash([]);
    ctx.beginPath();
    ctx.arc(t.x, t.y, 8 * scale, 0, Math.PI * 2);
    ctx.stroke();
    if (selected) {
      // V4-16：显示实际目标形状轮廓与保护笔迹，区分目标、保护与生效范围。
      drawRepairShape(item.target, color, 1.5, false);
      const protStrokes = item.protection?.shape?.kind === "brush"
        ? item.protection.shape.strokes ?? [] : [];
      for (const stroke of protStrokes) {
        drawRepairShape({ kind: "brush", strokes: [stroke] },
          stroke.erase ? "rgba(235,120,120,0.75)" : "rgba(106,214,140,0.8)", 1.2, false);
      }
      if (item.protection && item.protection.shape?.kind !== "brush") {
        drawRepairShape(item.protection.shape, "rgba(106,214,140,0.8)", 1.2, true);
      }
    }
    // 取样源虚线圆 + 连线
    ctx.setLineDash([5, 4]);
    ctx.beginPath();
    ctx.arc(s.x, s.y, 8 * scale, 0, Math.PI * 2);
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(t.x, t.y);
    ctx.lineTo(s.x, s.y);
    ctx.stroke();
    ctx.setLineDash([]);
    // 保护斜纹：用短斜线示意（保护区形状由服务精确求值，这里只作定位提示）
    if (item.protection) {
      ctx.strokeStyle = selected ? "rgba(242,193,78,0.9)" : "rgba(235,120,120,0.8)";
      ctx.lineWidth = 1;
      for (let i = -8; i <= 8; i += 4) {
        ctx.beginPath();
        ctx.moveTo(t.x + i * scale - 3, t.y + 10 * scale);
        ctx.lineTo(t.x + i * scale + 3, t.y + 4 * scale);
        ctx.stroke();
      }
    }
  }
}

/** V4-16：正在落笔的修复笔迹与成对来源标记（仿制源随目标按偏移移动）。 */
function drawRepairStrokeOverlay() {
  const stroke = view.repairStroke;
  const m = view.mapping;
  if (!stroke || !m || view.compare) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  const color = "#f2c14e";
  if (stroke.tool === "brush" || stroke.tool === "clone") {
    ctx.save();
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    ctx.strokeStyle = color;
    ctx.lineWidth = Math.max(1.5, stroke.radius * 2 * scale);
    for (const path of stroke.paths ?? []) {
      if (!path.length) continue;
      ctx.beginPath();
      path.forEach((point, index) => {
        const p = composedToDevice(m, overlayPoint(warpMarkPoint(point)));
        if (index === 0) ctx.moveTo(p.x, p.y);
        else ctx.lineTo(p.x, p.y);
      });
      if (path.length === 1) {
        const p = composedToDevice(m, overlayPoint(warpMarkPoint(path[0])));
        ctx.lineTo(p.x + 0.01, p.y);
      }
      ctx.stroke();
    }
    ctx.restore();
  } else if (stroke.tool === "area") {
    const points = (stroke.paths ?? []).flat();
    if (points.length >= 2) {
      ctx.save();
      ctx.strokeStyle = color;
      ctx.lineWidth = 1.5;
      ctx.setLineDash([5, 4]);
      ctx.beginPath();
      points.forEach((point, index) => {
        const p = composedToDevice(m, overlayPoint(warpMarkPoint(point)));
        if (index === 0) ctx.moveTo(p.x, p.y);
        else ctx.lineTo(p.x, p.y);
      });
      ctx.stroke();
      ctx.restore();
    }
  }
  // 成对来源标记：仿制/已指定来源时随目标轮廓移动。
  if (stroke.sourceAnchor) {
    const s = repairDevicePoint(stroke.sourceAnchor);
    const first = stroke.paths?.[0]?.[0];
    const t = first ? repairDevicePoint(first) : null;
    ctx.save();
    ctx.strokeStyle = "#7ad7ff";
    ctx.lineWidth = 2;
    ctx.setLineDash([5, 4]);
    ctx.beginPath();
    ctx.arc(s.x, s.y, Math.max(4, 8 * scale), 0, Math.PI * 2);
    ctx.stroke();
    if (t) {
      ctx.beginPath();
      ctx.moveTo(t.x, t.y);
      ctx.lineTo(s.x, s.y);
      ctx.stroke();
    }
    ctx.restore();
  }
}

/** V4-16：正在绘制的保护笔迹（绿=补画，红=擦除）。 */
function drawRepairProtectOverlay() {
  const paint = view.repairProtectPaint;
  const m = view.mapping;
  if (!paint || !m || view.compare) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.strokeStyle = paint.erase ? "rgba(235,120,120,0.8)" : "rgba(106,214,140,0.85)";
  ctx.lineWidth = Math.max(1.5, paint.radius * 2 * scale);
  for (const path of paint.paths ?? []) {
    if (!path.length) continue;
    ctx.beginPath();
    path.forEach((point, index) => {
      const p = composedToDevice(m, overlayPoint(warpMarkPoint(point)));
      if (index === 0) ctx.moveTo(p.x, p.y);
      else ctx.lineTo(p.x, p.y);
    });
    if (path.length === 1) {
      const p = composedToDevice(m, overlayPoint(warpMarkPoint(path[0])));
      ctx.lineTo(p.x + 0.01, p.y);
    }
    ctx.stroke();
  }
  ctx.restore();
}

/** V4-17/4：人像手工建人正在绘制的笔迹（青=人物/部位，绿=保护）。 */
function drawPortraitPaintOverlay() {
  const paint = view.portraitPaint;
  const m = view.mapping;
  if (!paint || !m || view.compare) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.strokeStyle = String(paint.role).includes("protect")
    ? "rgba(106,214,140,0.85)"
    : paint.role === "erase"
      ? "rgba(235,120,120,0.85)"
      : paint.role === "restore"
        ? "rgba(242,193,78,0.85)"
        : "rgba(122,215,255,0.85)";
  ctx.lineWidth = Math.max(1.5, paint.radius * 2 * scale);
  for (const path of paint.paths ?? []) {
    if (!path.length) continue;
    ctx.beginPath();
    path.forEach((point, index) => {
      const p = composedToDevice(m, overlayPoint(warpMarkPoint(point)));
      if (index === 0) ctx.moveTo(p.x, p.y);
      else ctx.lineTo(p.x, p.y);
    });
    if (path.length === 1) {
      const p = composedToDevice(m, overlayPoint(warpMarkPoint(path[0])));
      ctx.lineTo(p.x + 0.01, p.y);
    }
    ctx.stroke();
  }
  ctx.restore();
}

/** 待用来源标记（指定取样后等待落笔）。 */
function drawPendingRepairSource() {
  const source = view.pendingRepairSource;
  const m = view.mapping;
  if (!source || !m || view.compare) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  const p = composedToDevice(m, overlayPoint(warpMarkPoint(source)));
  ctx.save();
  ctx.strokeStyle = "#7ad7ff";
  ctx.lineWidth = 2;
  ctx.setLineDash([5, 4]);
  ctx.beginPath();
  ctx.arc(p.x, p.y, Math.max(4, 8 * scale), 0, Math.PI * 2);
  ctx.stroke();
  ctx.setLineDash([]);
  ctx.beginPath();
  ctx.moveTo(p.x - 5, p.y);
  ctx.lineTo(p.x + 5, p.y);
  ctx.moveTo(p.x, p.y - 5);
  ctx.lineTo(p.x, p.y + 5);
  ctx.stroke();
  ctx.restore();
}

/** C14：把已检测的候选覆盖框投到画布；只画覆盖层，不进照片帧。 */
function drawPersonCandidates() {
  const m = view.mapping;
  const person = view.person;
  if (!m || !view.composition || !person) return;
  for (const [index, candidate] of (person.candidates ?? []).entries()) {
    const a = composedToDevice(m, overlayPoint({ x: candidate.x0, y: candidate.y0 }));
    const b = composedToDevice(m, overlayPoint({ x: candidate.x1, y: candidate.y1 }));
    ctx.strokeStyle = index === person.selected ? "#f2c14e" : "#7ad7ff";
    ctx.lineWidth = index === person.selected ? 3 : 1;
    ctx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
  }
}

/** C17：按已画帧把候选作用区投到画布；非准确候选不写入照片。 */
function drawMakeupOverlay() {
  const overlay = view.makeupOverlay;
  const m = view.mapping;
  if (!overlay || !m || view.compare || !view.composition) return;
  const { x0, y0, x1, y1 } = overlay.rect;
  const corners = [
    { x: x0, y: y0 },
    { x: x1, y: y0 },
    { x: x1, y: y1 },
    { x: x0, y: y1 },
  ].map((source) => {
    const visible = geometrySourceToVisible(view.composition, source, view.compositionMode);
    return composedToDevice(m, visible);
  });
  ctx.save();
  ctx.beginPath();
  ctx.moveTo(corners[0].x, corners[0].y);
  for (const point of corners.slice(1)) ctx.lineTo(point.x, point.y);
  ctx.closePath();
  ctx.fillStyle = overlay.view === "lip" ? "rgba(255,58,84,0.16)" : "rgba(255,160,48,0.14)";
  ctx.fill();
  ctx.strokeStyle = overlay.view === "lip" ? "#ff6d8a" : "#ffb15c";
  ctx.setLineDash([7, 4]);
  ctx.lineWidth = 2;
  ctx.stroke();
  ctx.restore();
}

/** 只在肤质工具下画祛瑕点标记：标记不进成片，也不进导出。 */
function drawSkinSpots() {
  const m = view.mapping;
  if (!m || view.compare || !view.composition) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  for (const spot of view.skinSpots) {
    if (!Number.isFinite(spot.x) || !Number.isFinite(spot.y)) continue;
    const anchored = warpMarkPoint({ x: spot.x, y: spot.y });
    const visible = geometrySourceToVisible(view.composition, anchored, view.compositionMode);
    const center = composedToDevice(m, visible);
    const selected = spot.id === view.skinActive;
    ctx.lineWidth = selected ? 2.5 : 1.5;
    ctx.strokeStyle = selected ? "#f2c14e" : "rgba(242,193,78,0.65)";
    ctx.beginPath();
    ctx.arc(center.x, center.y, Math.max(3, spot.radius * scale), 0, Math.PI * 2);
    ctx.stroke();
  }
}

/** 只在修补工具下画修补标记：足迹圈与选中点高亮。标记不进成片，也不进导出。 */
function drawRepairOverlay(doc) {
  const m = view.mapping;
  if (!m || view.compare) return;
  const spots = repairSpots(doc);
  if (!spots.length) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  for (const spot of spots) {
    const center = composedToDevice(m, overlayPoint(warpMarkPoint(spot.center)));
    const selected = spot.id === view.repair.selectedId;
    const radius = Math.max(3, (spot.radius ?? 0) * scale);
    ctx.lineWidth = selected ? 2.5 : 1.5;
    ctx.strokeStyle = selected ? "#f2c14e" : "rgba(78,168,242,0.85)";
    ctx.beginPath();
    ctx.arc(center.x, center.y, radius, 0, Math.PI * 2);
    ctx.stroke();
    if (selected) {
      ctx.fillStyle = "#f2c14e";
      ctx.beginPath();
      ctx.arc(center.x, center.y, 3, 0, Math.PI * 2);
      ctx.fill();
    }
  }
}

/** 只画**当前选中**的局部选区：定位靠它，成片与导出都不含这些标记。 */
function drawRegionOverlay(doc) {
  const m = view.mapping;
  const region = selectedRegion(doc);
  if (!m || !region || view.compare) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  const kind = region.geometry?.kind;
  ctx.lineWidth = 2;
  if (kind === "linear") {
    const g = region.geometry;
    const start = composedToDevice(m, overlayPoint(g.start));
    const end = composedToDevice(m, overlayPoint(g.end));
    ctx.strokeStyle = "#4ea8f2";
    ctx.beginPath();
    ctx.moveTo(start.x, start.y);
    ctx.lineTo(end.x, end.y);
    ctx.stroke();
    for (const p of [start, end]) drawHandle(p);
    // 中点标出权重 0.5 的位置，便于肉眼核对方向没有反
    const mid = composedToDevice(m, overlayPoint({
      x: (g.start.x + g.end.x) / 2,
      y: (g.start.y + g.end.y) / 2,
    }));
    ctx.fillStyle = "#4ea8f2";
    ctx.beginPath();
    ctx.arc(mid.x, mid.y, 4, 0, Math.PI * 2);
    ctx.fill();
  } else if (kind === "radial") {
    const g = region.geometry;
    ctx.strokeStyle = "#4ea8f2";
    drawEllipse(g.center, g.radius_x, g.radius_y, false);
    if (g.feather > 0) {
      // 内圈是权重 1 的实心范围：虚线示意羽化从哪里开始衰减
      ctx.setLineDash([4, 4]);
      drawEllipse(g.center, g.radius_x * (1 - g.feather), g.radius_y * (1 - g.feather), false);
      ctx.setLineDash([]);
    }
    for (const handle of radialHandles(region)) drawHandle(composedToDevice(m, overlayPoint(handle)));
  } else if (kind === "brush") {
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    for (const stroke of region.geometry.strokes ?? []) {
      ctx.strokeStyle = stroke.erase ? "rgba(179,38,30,0.7)" : "rgba(78,168,242,0.7)";
      ctx.lineWidth = Math.max(1.5, stroke.radius * 2 * scale);
      for (const path of stroke.paths) {
        if (!path.length) continue;
        ctx.beginPath();
        path.forEach((point, index) => {
          const p = composedToDevice(m, overlayPoint(point));
          if (index === 0) ctx.moveTo(p.x, p.y);
          else ctx.lineTo(p.x, p.y);
        });
        // 单点子路径是圆：给线段一个可渲染的最小长度
        if (path.length === 1) {
          const p = composedToDevice(m, overlayPoint(path[0]));
          ctx.lineTo(p.x + 0.01, p.y);
        }
        ctx.stroke();
      }
    }
  }
}

function drawEllipse(center, radiusX, radiusY) {
  let first = true;
  ctx.beginPath();
  for (let i = 0; i <= 72; i++) {
    const t = (i / 72) * Math.PI * 2;
    const p = composedToDevice(view.mapping, overlayPoint({
      x: center.x + Math.cos(t) * radiusX,
      y: center.y + Math.sin(t) * radiusY,
    }));
    if (first) {
      ctx.moveTo(p.x, p.y);
      first = false;
    } else {
      ctx.lineTo(p.x, p.y);
    }
  }
  ctx.stroke();
}

function drawHandle(devicePoint) {
  ctx.fillStyle = "#ffffff";
  ctx.beginPath();
  ctx.arc(devicePoint.x, devicePoint.y, 7, 0, Math.PI * 2);
  ctx.fill();
  ctx.strokeStyle = "#4ea8f2";
  ctx.lineWidth = 2;
  ctx.stroke();
}

/** V4-24/3.1：候选实际覆盖与保护依据（与采用／出片同一矩形口径）。 */
function drawGenerativeCoverageOverlay() {
  const spec = view.generativeCoverage;
  const m = view.mapping;
  if (!m || !spec) return;
  const rect = (r) => {
    if (!r) return null;
    const tl = composedToDevice(m, { x: r.x, y: r.y });
    const br = composedToDevice(m, { x: r.x + r.width, y: r.y + r.height });
    return { x: tl.x, y: tl.y, width: br.x - tl.x, height: br.y - tl.y };
  };
  const stroke = (r, color, dashed, fill) => {
    if (!r || r.width <= 0 || r.height <= 0) return;
    ctx.save();
    ctx.setLineDash(dashed ? [6, 4] : []);
    ctx.strokeStyle = color;
    ctx.lineWidth = dashed ? 1.5 : 2;
    if (fill) {
      ctx.fillStyle = fill;
      ctx.fillRect(r.x, r.y, r.width, r.height);
    }
    ctx.strokeRect(r.x, r.y, r.width, r.height);
    ctx.restore();
  };
  stroke(rect(spec.originalRect), "rgba(120,215,255,0.9)", true, null);
  stroke(rect(spec.sentRect), "rgba(255,205,90,0.9)", true, null);
  stroke(rect(spec.editableRect), "rgba(255,150,60,0.95)", false, "rgba(255,150,60,0.12)");
}

/** 源坐标 → 当前画面网格坐标：旋转、裁框原点一次性由构图回执扣掉。 */
/** V4-24/1.2：生成式草稿范围轮廓；形状坐标按呈现帧像素记录，设备坐标只加居中留白。 */
function drawGenerativePatchOverlay() {
  const m = view.mapping;
  const spec = view.generativePatch;
  if (!m || !spec) return;
  const device = (p) => ({ x: p.x + m.dx, y: p.y + m.dy });
  const drawShape = (shape, color, width, dashed) => {
    if (!shape) return;
    ctx.save();
    ctx.strokeStyle = color;
    ctx.lineWidth = width;
    ctx.setLineDash(dashed ? [5, 4] : []);
    if (shape.kind === "circle") {
      const c = device(shape.center);
      ctx.beginPath();
      ctx.arc(c.x, c.y, Math.max(3, shape.radius), 0, Math.PI * 2);
      ctx.stroke();
    } else if (shape.kind === "brush") {
      ctx.lineCap = "round";
      ctx.lineJoin = "round";
      for (const stroke of shape.strokes ?? []) {
        ctx.lineWidth = Math.max(1.5, stroke.radius * 2);
        for (const path of stroke.paths ?? []) {
          if (!path.length) continue;
          ctx.beginPath();
          path.forEach((point, index) => {
            const p = device(point);
            if (index === 0) ctx.moveTo(p.x, p.y);
            else ctx.lineTo(p.x, p.y);
          });
          if (path.length === 1) {
            const p = device(path[0]);
            ctx.lineTo(p.x + 0.01, p.y);
          }
          ctx.stroke();
        }
      }
    } else if (shape.kind === "area") {
      for (const component of shape.components ?? []) {
        const g = component.geometry;
        if (!g) continue;
        if (g.kind === "lasso" && (g.points ?? []).length >= 3) {
          ctx.beginPath();
          g.points.forEach((point, index) => {
            const p = device(point);
            if (index === 0) ctx.moveTo(p.x, p.y);
            else ctx.lineTo(p.x, p.y);
          });
          ctx.closePath();
          ctx.stroke();
        } else if (g.kind === "brush") {
          drawShape({ kind: "brush", strokes: g.strokes ?? [] }, color, width, dashed);
        } else if (g.kind === "radial") {
          const c = device(g.center);
          ctx.beginPath();
          ctx.ellipse(c.x, c.y, Math.max(2, g.radius_x), Math.max(2, g.radius_y), 0, 0, Math.PI * 2);
          ctx.stroke();
        }
      }
    }
    ctx.restore();
  };
  drawShape(spec.targetShape, "rgba(255,150,60,0.95)", 1.6, false);
  drawShape(spec.protectShape, "rgba(106,214,140,0.9)", 1.4, true);
  const paint = spec.paint;
  if (paint) {
    ctx.save();
    ctx.strokeStyle = paint.kind === "protect"
      ? "rgba(106,214,140,0.95)"
      : "rgba(255,150,60,0.95)";
    ctx.lineWidth = paint.kind === "lasso" ? 1.6 : Math.max(1.5, paint.radius * 2);
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    ctx.setLineDash(paint.kind === "protect" ? [5, 4] : []);
    for (const path of paint.paths ?? []) {
      if (!path.length) continue;
      ctx.beginPath();
      path.forEach((point, index) => {
        const p = device(point);
        if (index === 0) ctx.moveTo(p.x, p.y);
        else ctx.lineTo(p.x, p.y);
      });
      ctx.stroke();
    }
    ctx.restore();
  }
}

function overlayPoint(point) {
  if (!view.composition) return point;
  return geometrySourceToVisible(view.composition, point, view.compositionMode);
}


  function render(next) {
    view = next;
    drawOverlay();
  }

  return { render, composedToDevice };
}

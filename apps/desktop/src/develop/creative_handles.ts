// V4-14/3 · 光效画布手柄（严格 TS）：构图后归一坐标 ↔ 画布设备坐标的换算、
// 命中判定、绘制与拖动。翻转/裁剪/缩放/平移后手柄与数值控件始终对应同一画幅位置。

import { normalizeShape } from "../shared/effect_handles.js";

export interface CompositionSize {
  width: number;
  height: number;
}

export interface Mapping {
  originX: number;
  originY: number;
  scale: number;
  scaleY?: number;
  dx: number;
  dy: number;
}

export interface DevicePoint {
  x: number;
  y: number;
}

export interface ShapeLike {
  center_x: number;
  center_y: number;
  radius_x: number;
  radius_y: number;
  feather: number;
  rotation: number;
}

export interface HandleGeometry {
  center: DevicePoint;
  radiusHandle: DevicePoint;
  rx: number;
  ry: number;
}

export interface ShapeTarget {
  key: string;
  shape: unknown;
}

export function composedToDevice(mapping: Mapping, point: DevicePoint): DevicePoint {
  return {
    x: (point.x - mapping.originX) * mapping.scale + mapping.dx,
    y: (point.y - mapping.originY) * (mapping.scaleY ?? mapping.scale) + mapping.dy,
  };
}

export function deviceToComposed(mapping: Mapping, point: DevicePoint): DevicePoint {
  return {
    x: (point.x - mapping.dx) / mapping.scale + mapping.originX,
    y: (point.y - mapping.dy) / (mapping.scaleY ?? mapping.scale) + mapping.originY,
  };
}

export function handleGeometry(
  shape: unknown,
  composition: CompositionSize,
  mapping: Mapping,
): HandleGeometry | null {
  if (!composition || composition.width <= 0 || composition.height <= 0 || !mapping) return null;
  const s = normalizeShape(shape) as ShapeLike;
  const scaleY = mapping.scaleY ?? mapping.scale;
  const center = composedToDevice(mapping, {
    x: s.center_x / 1000 * composition.width,
    y: s.center_y / 1000 * composition.height,
  });
  const rx = s.radius_x / 1000 * composition.width * mapping.scale;
  const ry = s.radius_y / 1000 * composition.height * scaleY;
  return {
    center,
    radiusHandle: { x: center.x + rx, y: center.y },
    rx,
    ry,
  };
}

export type HandleMode = "center" | "radius";

export function hitTestHandle(
  geometry: HandleGeometry,
  point: DevicePoint,
  tolerance = 12,
): HandleMode | null {
  const dist = (a: DevicePoint) => Math.hypot(a.x - point.x, a.y - point.y);
  if (dist(geometry.radiusHandle) <= tolerance) return "radius";
  if (dist(geometry.center) <= tolerance) return "center";
  return null;
}

export function drawCreativeEffectHandles(
  ctx: CanvasRenderingContext2D,
  targets: ShapeTarget[],
  composition: CompositionSize,
  mapping: Mapping,
  preview?: { key: string; shape: unknown } | null,
): void {
  if (!ctx || !composition || !mapping) return;
  for (const target of targets) {
    const shape = preview && preview.key === target.key ? preview.shape : target.shape;
    const geo = handleGeometry(shape, composition, mapping);
    if (!geo) continue;
    ctx.save();
    ctx.strokeStyle = "#e3ae65";
    ctx.fillStyle = "#e3ae65";
    ctx.lineWidth = 1.5;
    ctx.setLineDash([5, 3]);
    ctx.beginPath();
    ctx.ellipse(geo.center.x, geo.center.y, Math.max(2, geo.rx), Math.max(2, geo.ry), 0, 0, Math.PI * 2);
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.beginPath();
    ctx.arc(geo.center.x, geo.center.y, 5, 0, Math.PI * 2);
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(geo.center.x - 9, geo.center.y);
    ctx.lineTo(geo.center.x + 9, geo.center.y);
    ctx.moveTo(geo.center.x, geo.center.y - 9);
    ctx.lineTo(geo.center.x, geo.center.y + 9);
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(geo.radiusHandle.x, geo.radiusHandle.y, 5, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
  }
}

const clampTick = (value: number, fallback: number, min = 0, max = 1000): number =>
  Number.isFinite(value) ? Math.max(min, Math.min(max, Math.round(value))) : fallback;

export function dragCreativeShape(
  shape: unknown,
  mode: HandleMode,
  from: DevicePoint,
  to: DevicePoint,
  composition: CompositionSize,
  mapping: Mapping,
): unknown {
  const s = normalizeShape(shape) as ShapeLike;
  const scaleY = mapping.scaleY ?? mapping.scale;
  const dx = (to.x - from.x) / mapping.scale / composition.width * 1000;
  const dy = (to.y - from.y) / scaleY / composition.height * 1000;
  if (mode === "center") {
    return {
      ...s,
      center_x: clampTick(s.center_x + dx, s.center_x),
      center_y: clampTick(s.center_y + dy, s.center_y),
    };
  }
  const start = deviceToComposed(mapping, from);
  const end = deviceToComposed(mapping, to);
  const center = {
    x: s.center_x / 1000 * composition.width,
    y: s.center_y / 1000 * composition.height,
  };
  return {
    ...s,
    radius_x: clampTick(Math.abs(end.x - center.x) / composition.width * 1000 * 2, s.radius_x, 10, 1000),
    radius_y: clampTick(Math.abs(end.y - center.y) / composition.height * 1000 * 2, s.radius_y, 10, 1000),
  };
}

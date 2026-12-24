// 源码模块边界整理 · 桌面批：二进制帧解码、画布取尺与受限取证。
// 只处理已收到的帧与画布尺寸；取票、死线与状态机仲裁仍由页面编排。
export function resizeSurfaces(canvas, overlay, devicePixelRatio = 1) {
  const dpr = devicePixelRatio || 1;
  const w = Math.max(1, Math.round(canvas.clientWidth * dpr));
  const h = Math.max(1, Math.round(canvas.clientHeight * dpr));
  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w;
    canvas.height = h;
  }
  if (overlay.width !== w || overlay.height !== h) {
    overlay.width = w;
    overlay.height = h;
  }
  overlay.style.width = `${canvas.clientWidth}px`;
  overlay.style.height = `${canvas.clientHeight}px`;
  return { width: w, height: h, dprMilli: Math.round(dpr * 1000) };
}

// 二进制帧：4B LE 元数据长度 + JSON + 紧凑 RGBA8。逐项验长度与口径。
export function decodeFrame(buf, canvas, allowMetaOnly = false) {
  const view = new DataView(buf);
  if (buf.byteLength < 4) throw new Error("frame_truncated_header");
  const metaLen = view.getUint32(0, true);
  if (metaLen === 0 || metaLen > 64 * 1024 || 4 + metaLen > buf.byteLength) {
    throw new Error("frame_meta_size");
  }
  const meta = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, metaLen)));
  // V3-08：帧版本升到 4（元数据带 histogram）；旧帧必须拒收而非尽力显示。
  if (meta.version !== 4) throw new Error("frame_version");
  // V3-03/3.3：送显帧可能是 sRGB 回退或 Display P3 广色域；未知目标必须拒绝，
  // 不能当 sRGB 硬显示（那会把 P3 像素画错色）。与后端 is_known_frame_color_space 对齐。
  if (meta.colorSpace !== "srgb" && meta.colorSpace !== "display-p3") {
    throw new Error("frame_color_space");
  }
  if (!meta.width || !meta.height) throw new Error("frame_dimension");
  const need = meta.width * meta.height * 4;
  if (meta.width > canvas.width || meta.height > canvas.height) {
    throw new Error(
      `frame_exceeds_canvas 帧=${meta.width}×${meta.height} 画布=${canvas.width}×${canvas.height}`,
    );
  }
  // V4-5.5/3.1：原生照片层直出模式允许元数据-only 帧（像素由 GPU 纹理直接呈现）。
  if (buf.byteLength === 4 + metaLen) {
    if (!allowMetaOnly) throw new Error("frame_pixel_length");
    return { meta, imageData: null };
  }
  if (buf.byteLength !== 4 + metaLen + need) throw new Error("frame_pixel_length");
  const rgba = new Uint8ClampedArray(buf, 4 + metaLen, need);
  return { meta, imageData: new ImageData(rgba, meta.width, meta.height) };
}

/** 画布中央固定照片区（64×64 设备像素）的 RGBA 摘要：重绘同值不算新帧。 */
export function frameDigest(canvas, ctx, side = 64) {
  const x = Math.max(0, Math.floor((canvas.width - side) / 2));
  const y = Math.max(0, Math.floor((canvas.height - side) / 2));
  let hash = 2166136261;
  try {
    const data = ctx.getImageData(x, y, side, side).data;
    for (let i = 0; i < data.length; i += 4) {
      hash ^= data[i];
      hash = Math.imul(hash, 16777619);
      hash ^= data[i + 1];
      hash = Math.imul(hash, 16777619);
      hash ^= data[i + 2];
      hash = Math.imul(hash, 16777619);
      hash ^= data[i + 3];
      hash = Math.imul(hash, 16777619);
    }
  } catch {
    return "unreadable";
  }
  return (hash >>> 0).toString(16);
}

export async function recordFrontend(invoke, event, sourceId, seq, micros, detail) {
  await invoke("prod_record_frontend", { req: { event, sourceId, seq, micros, detail } }).catch(() => {});
}

/** FIX07 帧取证：发令处冻结身份，putImageData 之后只取一次固定区。 */
export function createFrameProbe(invoke) {
  const frozen = new Map();
  let config = null;

  function configure(next) {
    config = next?.enabled ? next : null;
  }

  function freeze(key, req, plan, identity) {
    if (!config) return;
    const parts = String(config.roi || "").split(",").map(Number);
    if (parts.length !== 4 || !parts.every(Number.isFinite)) return;
    const roi = {
      x: Math.trunc(parts[0]), y: Math.trunc(parts[1]),
      width: Math.trunc(parts[2]), height: Math.trunc(parts[3]),
    };
    if (roi.x < req.x || roi.y < req.y
      || roi.x + roi.width > req.x + req.width
      || roi.y + roi.height > req.y + req.height) return;
    frozen.set(key, {
      frameKey: key,
      requestSeq: req.seq,
      ...identity,
      compositionId: req.compositionId,
      planMode: req.mode,
      observe: req.observe,
      outputRegion: { x: req.x, y: req.y, width: req.width, height: req.height },
      roi,
    });
  }

  async function capture(key, meta, imageData) {
    const entry = frozen.get(key);
    if (!entry) return;
    frozen.delete(key);
    if (!imageData) return;
    const { x, y, width, height } = entry.roi;
    const localX = x - entry.outputRegion.x;
    const localY = y - entry.outputRegion.y;
    const rgba = [];
    for (let row = 0; row < height; row += 1) {
      const from = ((localY + row) * imageData.width + localX) * 4;
      for (let at = from; at < from + width * 4; at += 1) rgba.push(imageData.data[at]);
    }
    await invoke("prod_fix07_capture_frame", {
      req: { ...entry, frameSeq: meta.seq, colorSpace: meta.colorSpace, roi: entry.roi, rgba },
    }).catch(() => {});
  }

  return { configure, freeze, capture };
}

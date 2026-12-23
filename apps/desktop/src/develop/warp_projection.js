// C16-02 · 形变生效时的点投影封装。
//
// 画面显示的是形变后的 W 网格，而修补／局部／皮肤等源坐标工具的锚点存在形变前的
// S 网格。落点入库要把画面点经当帧形变回投到 S（toSource），标记显示要把 S 锚点
// 正向投到 W（toWarp）。投影算法只在核心实现（WarpField::inverse/forward），前端
// 通过 prod_warp_project 查询，不复制位移算法、不接收整图位移。
//
// 当帧身份（activation/revision）随凭据传入：失配时核心拒绝，前端不接该落点。

/** 形变槽是否有生效形变：无锚点控制也无笔迹时投影恒等，省去每次落点的 IPC。 */
export function warpActive(slot) {
  if (!slot || slot.enabled === false) return false;
  const controls = slot.controls ?? [];
  if (controls.some((value) => Number.isFinite(value) && value !== 0)) return true;
  return (slot.strokes ?? []).some(
    (stroke) => Number.isFinite(stroke?.strength) && stroke.strength !== 0
      && (stroke.points?.length ?? 0) > 1,
  );
}

/**
 * 建一个当帧投影器。
 *
 * @param {{invoke: Function}} deps invoke(name, { req }) 返回 { points: [[x,y],...] }
 */
export function createWarpProjector({ invoke }) {
  // 批内去重、同轮合并：落点是逐点/逐笔调用，缓存按 (direction, x, y) 命中。
  let cacheKey = "";
  let cache = new Map();

  function invalidate() {
    cacheKey = "";
    cache = new Map();
  }

  /**
   * 投影一批点。无任何生效形变时原样返回（不发起 IPC）。
   * @returns {Promise<Array<{x:number,y:number}>|null>} null 表示失配/失败，调用方不接落点。
   */
  async function project(points, direction, identity, active) {
    if (!active || !identity || !Number.isFinite(identity.activation)
      || !Number.isFinite(identity.revision)) {
      return points.map((p) => ({ x: p.x, y: p.y }));
    }
    const key = `${direction}|${identity.activation}|${identity.revision}`;
    const reusable = cacheKey === key;
    const miss = reusable
      ? points.filter((p) => !cache.has(`${p.x},${p.y}`))
      : points;
    if (miss.length) {
      try {
        const out = await invoke("prod_warp_project", {
          req: {
            activation: identity.activation,
            revision: identity.revision,
            direction,
            points: miss.map((p) => [p.x, p.y]),
          },
        });
        const returned = out?.points ?? [];
        if (!reusable) {
          cacheKey = key;
          cache = new Map();
        }
        miss.forEach((p, i) => {
          const q = returned[i];
          if (Array.isArray(q) && Number.isFinite(q[0]) && Number.isFinite(q[1])) {
            cache.set(`${p.x},${p.y}`, { x: q[0], y: q[1] });
          }
        });
      } catch {
        // 映射失配或核心拒绝：整批不接，由调用方决定如何提示。
        return null;
      }
    }
    const result = points.map((p) => cache.get(`${p.x},${p.y}`));
    return result.every(Boolean) ? result : null;
  }

  return { project, invalidate };
}

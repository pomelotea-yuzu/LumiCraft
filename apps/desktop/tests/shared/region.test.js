// node --test apps/desktop/src/region.test.js
// 回归：320×192 普通图在 2560×1280 画布下切 100% 不得越界（C03 V21 手测缺陷）。
import test from "node:test";
import assert from "node:assert/strict";
import { clampRegion } from "../../src/shared/region.js";

test("小图 100% 整图 1:1，不拿画布尺寸当裁片区域", () => {
  const r = clampRegion({ width: 2560, height: 1280 }, { width: 320, height: 192 }, 0, 0, "full100");
  assert.deepEqual(r, { x: 0, y: 0, width: 320, height: 192 });
  // 服务侧 validate_region 要求右／下边界严格落在图内。
  assert.ok(r.x + r.width <= 320 && r.y + r.height <= 192);
});

test("RAW 大图 100% 按 pan 裁出画布大小的一块", () => {
  const r = clampRegion({ width: 2560, height: 1280 }, { width: 5568, height: 3712 }, 100, 200, "full100");
  assert.deepEqual(r, { x: 100, y: 200, width: 2560, height: 1280 });
});

test("pan 超过可平移范围时钳到右下边界，区域不越出源图", () => {
  const r = clampRegion({ width: 2560, height: 1280 }, { width: 5568, height: 3712 }, 999999, 999999, "full100");
  assert.deepEqual(r, { x: 3008, y: 2432, width: 2560, height: 1280 });
  assert.equal(r.x + r.width, 5568);
  assert.equal(r.y + r.height, 3712);
});

test("负 pan 与小图 double clamp 不得产生零宽或负坐标", () => {
  const small = clampRegion({ width: 2560, height: 1280 }, { width: 320, height: 192 }, -50, -50, "full100");
  assert.deepEqual(small, { x: 0, y: 0, width: 320, height: 192 });
  const edge = clampRegion({ width: 100, height: 100 }, { width: 40, height: 40 }, 39, 39, "full100");
  assert.deepEqual(edge, { x: 0, y: 0, width: 40, height: 40 });
});

test("适窗模式忽略 pan 并交付画布尺寸框", () => {
  const r = clampRegion({ width: 2560, height: 1280 }, { width: 320, height: 192 }, 80, 90, "fit");
  assert.deepEqual(r, { x: 0, y: 0, width: 2560, height: 1280 });
});

// ---- C04 2.2：指针 ⇄ 源坐标（W05 的可独立计算部分）----
import {
  compareTarget,
  composedSize,
  cropFromPoints,
  composedToSource,
  frameMapping,
  gradientUsable,
  gradientWeight,
  pointerToComposed,
  previewTarget,
  savePending,
  historyEnabled,
} from "../../src/shared/region.js";

const near = (value, expected, eps = 1e-9) => {
  assert.ok(Math.abs(value - expected) <= eps, `${value} 应约等于 ${expected}`);
};

test("适窗 DPR 2：CSS 指针按实际 backing 与居中留白逆映射到成片网格", () => {
  // 2000×1000 装进 800×600 画布：scale=0.4 → 交付 800×400，上下各留 100 物理像素
  const canvas = { width: 800, height: 600 };
  const source = { width: 2000, height: 1000 };
  const mapping = frameMapping({
    canvas,
    frame: { width: 800, height: 400 },
    grid: composedSize(source, null),
    origin: { x: 0, y: 0 },
    backing: 2,
  });
  assert.equal(mapping.scale, 0.4);
  assert.deepEqual({ dx: mapping.dx, dy: mapping.dy }, { dx: 0, dy: 100 });
  const point = pointerToComposed(mapping, { left: 0, top: 0 }, 100, 150);
  assert.deepEqual(point, { x: 500, y: 500 });
  // 画布左上角之外的留白仍会算出画面外的坐标：由调用方判有效性
  const corner = pointerToComposed(mapping, { left: 0, top: 0 }, 0, 0);
  assert.equal(corner.y, -250);
});

test("适窗 DPR 1 与 2 在同一物理位置上得到同一个成片坐标", () => {
  const canvas = { width: 800, height: 600 };
  const composed = { width: 2000, height: 1000 };
  const at = (backing, clientX, clientY) =>
    pointerToComposed(
      frameMapping({
        canvas,
        frame: { width: 800, height: 400 },
        grid: composed,
        origin: { x: 0, y: 0 },
        backing,
      }),
      { left: 0, top: 0 },
      clientX,
      clientY,
    );
  // 同一物理位置：DPR 2 的一半 CSS 像素 == DPR 1 的整段 CSS 像素
  assert.deepEqual(at(2, 100, 150), at(1, 200, 300));
});

test("裁剪后成片网格的原点必须加回源坐标，四角落在裁剪边界", () => {
  const source = { width: 2000, height: 1000 };
  const crop = { x: 400, y: 200, width: 1200, height: 600 };
  assert.deepEqual(composedSize(source, crop), { width: 1200, height: 600 });
  const canvas = { width: 600, height: 600 };
  const mapping = frameMapping({
    canvas,
    frame: { width: 600, height: 300 }, // 1200×600 ×0.5
    grid: composedSize(source, crop),
    origin: { x: 0, y: 0 },
    backing: 1,
  });
  assert.equal(mapping.dy, 150);
  const topLeft = composedToSource(pointerToComposed(mapping, { left: 0, top: 0 }, 0, 150), crop);
  assert.deepEqual(topLeft, { x: 400, y: 200 }, "画面左上角 = 裁剪原点");
  const bottomRight = composedToSource(pointerToComposed(mapping, { left: 0, top: 0 }, 600, 450), crop);
  assert.deepEqual(bottomRight, { x: 1600, y: 800 }, "右下角 = 裁剪右下边界（半开）");
});

test("100% 平移取片：origin 参与换算，缩放恒为 1", () => {
  const source = { width: 2000, height: 1000 };
  const crop = { x: 400, y: 200, width: 1200, height: 600 };
  const composed = composedSize(source, crop);
  const canvas = { width: 800, height: 400 };
  const region = clampRegion(canvas, composed, 100, 50, "full100");
  assert.deepEqual(region, { x: 100, y: 50, width: 800, height: 400 });
  const mapping = frameMapping({
    canvas,
    frame: { width: region.width, height: region.height },
    grid: { width: region.width, height: region.height },
    origin: { x: region.x, y: region.y },
    backing: 1,
  });
  assert.equal(mapping.scale, 1);
  const point = composedToSource(pointerToComposed(mapping, { left: 0, top: 0 }, 10, 20), crop);
  assert.deepEqual(point, { x: 510, y: 270 });
});

test("裁剪取整：起点向下、终点向上，与拖拽方向无关", () => {
  const source = { width: 2000, height: 1000 };
  const a = { x: 100.2, y: 50.9 };
  const b = { x: 300.7, y: 420.1 };
  assert.deepEqual(cropFromPoints(a, b, source), { x: 100, y: 50, width: 201, height: 371 });
  assert.deepEqual(
    cropFromPoints(b, a, source),
    cropFromPoints(a, b, source),
    "反向拖拽必须得到同一矩形",
  );
});

test("越界拖拽夹回源边界；退化与非有限输入一律拒绝", () => {
  const source = { width: 2000, height: 1000 };
  assert.deepEqual(cropFromPoints({ x: -50, y: -50 }, { x: 3000, y: 3000 }, source), {
    x: 0,
    y: 0,
    width: 2000,
    height: 1000,
  });
  assert.equal(cropFromPoints({ x: 10, y: 10 }, { x: 10.4, y: 10.4 }, source), null, "误点不算裁剪");
  assert.equal(cropFromPoints({ x: NaN, y: 1 }, { x: 50, y: 50 }, source), null);
  assert.equal(cropFromPoints({ x: 0, y: 0 }, { x: Infinity, y: 50 }, source), null);
});

test("渐变端点判据与 Rust 同口径：有限、在界内、距离 ≥ 1 源像素", () => {
  const source = { width: 100, height: 100 };
  assert.equal(gradientUsable({ x: 0, y: 0 }, { x: 1, y: 0 }, source), true, "恰好 1 像素合法");
  assert.equal(gradientUsable({ x: 0, y: 0 }, { x: 0.9, y: 0 }, source), false);
  assert.equal(gradientUsable({ x: 0, y: 0 }, { x: 100, y: 100 }, source), true, "允许落在图边界");
  assert.equal(gradientUsable({ x: -0.5, y: 0 }, { x: 10, y: 0 }, source), false);
  assert.equal(gradientUsable({ x: 0, y: 0 }, { x: NaN, y: 10 }, source), false);
});

test("渐变权重是投影并截断，与 Rust 的取样定义一致", () => {
  const start = { x: 0, y: 0 };
  const end = { x: 10, y: 0 };
  assert.equal(gradientWeight(start, end, { x: 0, y: 0 }), 0);
  assert.equal(gradientWeight(start, end, { x: 5, y: 7 }), 0.5, "与 y 无关");
  assert.equal(gradientWeight(start, end, { x: 10, y: 0 }), 1);
  assert.equal(gradientWeight(start, end, { x: -20, y: 0 }), 0, "起点之前截断为 0");
  assert.equal(gradientWeight(start, end, { x: 20, y: 0 }), 1, "终点之外截断为 1");
  const diag = gradientWeight({ x: 0, y: 0 }, { x: 100, y: 50 }, { x: 50, y: 25 });
  near(diag, 0.5);
});

test("映射拒绝退化输入，不会悄悄给出 0 缩放", () => {
  assert.throws(() =>
    frameMapping({
      canvas: { width: 800, height: 600 },
      frame: { width: 0, height: 400 },
      grid: { width: 100, height: 100 },
      origin: { x: 0, y: 0 },
      backing: 1,
    }),
  );
  assert.throws(() =>
    frameMapping({
      canvas: { width: 800, height: 600 },
      frame: { width: 800, height: 400 },
      grid: { width: 100, height: 100 },
      origin: { x: 0, y: 0 },
      backing: 0,
    }),
  );
});

// 预览目标尺寸：Fit 走画布设备像素，100% 才按源坐标取裁片。
test("fit targets the canvas, not the source size", () => {
  const vp = { width: 2560, height: 1194 };
  const grid = { width: 5568, height: 3712 };
  assert.deepEqual(previewTarget("fit", grid, vp), { width: 2560, height: 1194 });
  assert.deepEqual(previewTarget("cropview", grid, vp), { width: 2560, height: 1194 });
  // 100% 取的是那块 1:1 裁片，尺寸等于裁片而不是画布
  const region = { width: 2560, height: 1194 };
  assert.deepEqual(previewTarget("full100", region, vp), { width: 2560, height: 1194 });
  const small = { width: 320, height: 192 };
  assert.deepEqual(previewTarget("full100", small, vp), { width: 320, height: 192 });
});

// B04：「前」只是观察配方，不改取景。100% 切「前」仍比同一块裁片，
// 只有未确认的整图工具视图退回成片 Fit。
test("compare keeps the confirmed framing", () => {
  assert.equal(compareTarget({ tool: "view", view: "fit" }), "fit");
  assert.equal(compareTarget({ tool: "gradient", view: "fit" }), "fit");
  assert.equal(compareTarget({ tool: "view", view: "full100" }), "full100");
  assert.equal(compareTarget({ tool: "gradient", view: "full100" }), "full100");
  assert.equal(compareTarget({ tool: "crop", view: "full100" }), "fit");
  assert.equal(compareTarget({ tool: "crop", view: "fit" }), "fit");
});

test("角标只在未落定时继续盯，终态立刻停表", () => {
  assert.equal(savePending("saving"), true);
  assert.equal(savePending("unsaved"), true);
  for (const done of ["saved", "failed", "detached"]) {
    assert.equal(savePending(done), false, done);
  }
});

test("历史按钮只认服务侧深度", () => {
  assert.deepEqual(historyEnabled({ undo: 0, redo: 0 }), { undo: false, redo: false });
  assert.deepEqual(historyEnabled({ undo: 3, redo: 0 }), { undo: true, redo: false });
  assert.deepEqual(historyEnabled({ undo: 2, redo: 1 }), { undo: true, redo: true });
  // 查不到历史（无会话）也算空，不能留一个能点的假按钮
  assert.deepEqual(historyEnabled(undefined), { undo: false, redo: false });
});


test("适窗横纵取整比例不同，实际画面半像素独立回投", () => {
  // 101×53 的画面 Fit 为 50×26，横纵比例不同，居中物理偏移 (2, 6)。
  const mapping = frameMapping({
    canvas: { width: 54, height: 38 }, frame: { width: 50, height: 26 },
    grid: { width: 101, height: 53 }, origin: { x: 0, y: 0 }, backing: 2,
  });
  const p = pointerToComposed(mapping, { left: 10, top: 20 }, 32.25, 34.75);
  near(p.x, 85.85);
  near(p.y, 1245.5 / 26);
});

// C16-R02 / C16-02：Fit 两轴各自取整的独立锚点。不是用正反同一公式自证，
// 而是拿已知网格中心点算出它在设备上的位置，回投后必须仍是该点；若把横比例
// 套到纵轴，误差必须超出规范要求的 0.5 源像素。
test("C16-02 非整比 Fit 独立锚点：纵向不得套用横向比例", () => {
  const canvas = { width: 1200, height: 800 };
  const grid = { width: 3001, height: 2000 };
  const frame = { width: 1000, height: 666 }; // 两轴取整比例 1000/3001 ≠ 666/2000
  const mapping = frameMapping({
    canvas, frame, grid, origin: { x: 0, y: 0 }, backing: 1,
  });
  near(mapping.scale, 1000 / 3001);
  near(mapping.scaleY, 0.333);
  assert.deepEqual({ dx: mapping.dx, dy: mapping.dy }, { dx: 100, dy: 67 });

  // 独立锚点：网格 (1500.5, 1000) 的设备位置由各自比例解析算出。
  const deviceX = 100 + 1500.5 * (1000 / 3001);
  const deviceY = 67 + 1000 * 0.333;
  const p = pointerToComposed(mapping, { left: 0, top: 0 }, deviceX, deviceY);
  near(p.x, 1500.5, 1e-6);
  near(p.y, 1000, 1e-6);

  // 误用宽比例回投同一设备点，纵向偏出半像素：这正是被禁止的旧换算。
  const wrongY = (deviceY - mapping.dy) / mapping.scale;
  assert.ok(
    Math.abs(wrongY - 1000) > 0.5,
    `宽比例误投纵向偏差应大于半像素，实际 ${Math.abs(wrongY - 1000)}`,
  );
});

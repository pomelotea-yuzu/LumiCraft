// V3-03/1.3：统一工具目录与⌘K查找逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  buildCatalog, toolEntries, searchCatalog, locateResult, hasBothScopesFor,
} from "./tool_catalog.js";

const model = {
  sourceKind: "ordinary",
  groups: [
    {
      id: "light",
      title: "光色",
      items: [
        { key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05 },
        { key: "color.temperature", label: "色温", min: -100, max: 100, step: 1 },
        { key: "tone.contrast", label: "对比", min: -100, max: 100, step: 1 },
      ],
    },
  ],
  discs: [
    {
      id: "wb", title: "白平衡",
      x: { key: "color.temperature", negative: "冷", positive: "暖" },
      y: { key: "exposure.ev", negative: "暗", positive: "亮" },
    },
  ],
  local: [
    { key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05 },
  ],
};

test("目录把全局、圆盘、局部汇成一份，保留作用域", () => {
  const c = buildCatalog(model);
  assert.ok(c.length >= 6);
  assert.ok(c.some((e) => e.key === "exposure.ev" && e.scope === "global" && e.kind === "slider"));
  assert.ok(c.some((e) => e.key === "exposure.ev" && e.scope === "local"));
  assert.ok(c.some((e) => e.key === "color.temperature" && e.kind === "disc" && e.axis === "x"));
  assert.equal(buildCatalog(null).length, 0);
});

test("中文名/别名/英文 key 都能命中", () => {
  const c = buildCatalog(model);
  assert.ok(searchCatalog(c, "曝光").length >= 2);
  assert.ok(searchCatalog(c, "亮度").some((e) => e.key === "exposure.ev")); // 别名
  assert.ok(searchCatalog(c, "ev").some((e) => e.key === "exposure.ev")); // key 小写
  assert.ok(searchCatalog(c, "冷暖").some((e) => e.key === "color.temperature"));
  assert.equal(searchCatalog(c, "不存在的工具").length, 0);
  assert.equal(searchCatalog(c, "").length, c.length);
});

test("查找「曝光」区分全局与局部，不合并", () => {
  const c = buildCatalog(model);
  const hits = searchCatalog(c, "曝光");
  const scopes = hasBothScopesFor(hits, "exposure.ev");
  assert.equal(scopes.global, true);
  assert.equal(scopes.local, true);
});

test("专用工具入口可搜（裁剪/局部/风格/色彩）", () => {
  const tools = toolEntries();
  assert.ok(searchCatalog(tools, "裁切").some((e) => e.key === "tool.crop"));
  assert.ok(searchCatalog(tools, "选区").some((e) => e.key === "tool.local"));
  assert.ok(searchCatalog(tools, "lut").some((e) => e.key === "tool.style"));
});

test("选中结果只返回定位描述：含作用域/分类/控件，不含任何补丁或值", () => {
  const c = buildCatalog(model);
  const globalExposure = searchCatalog(c, "曝光").find((e) => e.scope === "global");
  const loc = locateResult(globalExposure);
  assert.equal(loc.key, "exposure.ev");
  assert.equal(loc.scope, "global");
  assert.equal(loc.group, "light");
  assert.equal(loc.kind, "slider");
  assert.equal(Object.hasOwn(loc, "value"), false, "定位不能携带参数值");
  assert.equal(Object.hasOwn(loc, "patch"), false, "定位不能携带补丁");
  assert.deepEqual(locateResult(null), null);
});

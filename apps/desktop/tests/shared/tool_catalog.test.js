// V3-03/1.3：统一工具目录与⌘K查找逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  buildCatalog, toolEntries, searchCatalog, locateResult, hasBothScopesFor,
} from "../../src/shared/tool_catalog.js";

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

test("目录把全局和局部汇成一份，保留作用域", () => {
  const c = buildCatalog(model);
  assert.equal(c.length, 4);
  assert.equal(c.filter((entry) => entry.scope === "global" && entry.key === "exposure.ev").length, 1);
  assert.ok(c.some((e) => e.key === "exposure.ev" && e.scope === "global" && e.kind === "slider"));
  assert.ok(c.some((e) => e.key === "exposure.ev" && e.scope === "local"));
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

test("液化和身形的搜索结果定位到正常面板与对应工具", () => {
  const tools = toolEntries();
  const liquify = locateResult(searchCatalog(tools, "膨胀")[0]);
  const shaping = locateResult(searchCatalog(tools, "肩线")[0]);
  assert.deepEqual([liquify.tool, liquify.localTool], ["crop", "refineLiquify"]);
  assert.deepEqual([shaping.tool, shaping.localTool], ["portrait", "bodyShape"]);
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

test("V3-04 查找「降噪」区分基础显影与额外降噪", () => {
  // 额外降噪：全局滑杆 detail.denoise（C08 画质轴）
  const extraModel = {
    sourceKind: "raw",
    groups: [{
      id: "detail",
      title: "画质",
      items: [{ key: "detail.denoise", label: "降噪", min: -1, max: 1, step: 0.01 }],
    }],
    discs: [],
    local: [],
  };
  const combined = [...buildCatalog(extraModel), ...toolEntries()];
  const hits = searchCatalog(combined, "降噪");
  const extra = hits.find((e) => e.key === "detail.denoise");
  const basic = hits.find((e) => e.key === "tool.rawDevelop");
  assert.ok(extra, "额外降噪滑杆应命中");
  assert.ok(basic, "基础显影入口应命中（别名含基础降噪）");
  assert.notEqual(extra.label, basic.label, "两者标签必须可区分");
  assert.equal(extra.kind, "slider");
  assert.equal(basic.kind, "tool");
});

test("V3-14/3.1 命名蒙版六项独立 scope，与全局/旧选区同名项三者并存", () => {
  const withMask = {
    ...model,
    maskParams: [
      { key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05 },
      { key: "tone.highlights", label: "高光", min: -1, max: 1, step: 0.01 },
      { key: "tone.shadows", label: "阴影", min: -1, max: 1, step: 0.01 },
      { key: "color.temperature", label: "色温", min: -1, max: 1, step: 0.01 },
      { key: "color.tint", label: "色调", min: -1, max: 1, step: 0.01 },
      { key: "color.saturation", label: "饱和度", min: -1, max: 1, step: 0.01 },
    ],
  };
  const c = buildCatalog(withMask);
  const scopes = hasBothScopesFor(searchCatalog(c, "曝光"), "exposure.ev");
  assert.equal(scopes.global, true);
  assert.equal(scopes.local, true);
  const masks = c.filter((e) => e.scope === "mask");
  assert.equal(masks.length, 6);
  assert.equal(masks.find((e) => e.key === "exposure.ev").groupTitle, "蒙版");
  const loc = locateResult(masks[0]);
  assert.equal(loc.scope, "mask");
  assert.equal(loc.kind, "slider");
  assert.equal(Object.hasOwn(loc, "value"), false, "蒙版定位不携带参数值");
});

test("V3-21 景深/散景/方向与径向模糊只定位控件不应用效果", () => {
  const entries = toolEntries();
  const dof = searchCatalog(entries, "散景");
  assert.ok(dof.some((e) => e.key === "tool.depthOfField"), "散景应定位到景深");
  const dir = searchCatalog(entries, "方向模糊");
  assert.ok(dir.some((e) => e.key === "tool.motionBlur"), "方向模糊应定位到动态模糊");
  const radial = searchCatalog(entries, "径向模糊");
  assert.ok(radial.some((e) => e.key === "tool.motionBlur"), "径向模糊应定位到动态模糊");
  const loc = locateResult(dir.find((e) => e.key === "tool.motionBlur"));
  assert.equal(loc.tool, "style");
  assert.equal(loc.control, "motion-box");
  const dofLoc = locateResult(dof.find((e) => e.key === "tool.depthOfField"));
  assert.equal(dofLoc.control, "dof-box");
  // 定位描述不含参数值，查找本身不改变效果。
  assert.equal(Object.hasOwn(loc, "value"), false);
});

test("V4-15/1 旧镜头虚化独立入口，景深与动态模糊仍各自定位", () => {
  const entries = toolEntries();
  const lens = searchCatalog(entries, "镜头虚化").find((e) => e.key === "tool.lensBlur");
  assert.ok(lens, "旧镜头虚化应有独立入口");
  const lensLoc = locateResult(lens);
  assert.deepEqual([lensLoc.tool, lensLoc.control], ["style", "lens-box"]);
  assert.equal(Object.hasOwn(lensLoc, "value"), false);
  // 景深入口不再抢「镜头虚化」别名。
  const dof = entries.find((e) => e.key === "tool.depthOfField");
  assert.ok(!dof.aliases.includes("镜头虚化"));
  assert.equal(locateResult(dof).control, "dof-box");
  const motion = entries.find((e) => e.key === "tool.motionBlur");
  assert.equal(locateResult(motion).control, "motion-box");
});

test("V4-08 曲线与颜色混合项目可查，通道定位随结果携带", () => {
  const entries = toolEntries();
  const curve = searchCatalog(entries, "曲线");
  assert.ok(curve.some((e) => e.key === "light.curve" && e.project === "curve"));
  const red = curve.find((e) => e.key === "light.curve.red");
  assert.ok(red);
  const redLoc = locateResult(red);
  assert.deepEqual([redLoc.project, redLoc.channel, redLoc.tool], ["curve", "red", "view"]);
  assert.equal(Object.hasOwn(redLoc, "value"), false);
  const mix = searchCatalog(entries, "混色");
  assert.ok(mix.some((e) => e.key === "light.mix" && e.project === "mix"));
  const mixLoc = locateResult(mix.find((e) => e.key === "light.mix"));
  assert.deepEqual([mixLoc.project, mixLoc.tool], ["mix", "view"]);
});

test("V4-14/1 风格 13 项与参考调色按稳定键可查且只定位不写值", () => {
  const entries = toolEntries();
  const effectKeys = [
    "style.color.gradient", "style.color.duotone", "style.color.selective",
    "style.color.split_tone", "style.color.film_tone", "style.fx.fade",
    "style.fx.vignette", "style.fx.spot", "style.fx.leak", "style.fx.local_light",
    "style.fx.soft_focus", "style.fx.glow_ext", "style.fx.grain_size",
  ];
  for (const key of effectKeys) {
    const found = entries.find((e) => e.key === key);
    assert.ok(found, `${key} 应有独立查找入口`);
    const loc = locateResult(found);
    assert.equal(loc.tool, "style");
    assert.equal(loc.control, `effect:${key.split(".").pop()}`);
    assert.equal(Object.hasOwn(loc, "value"), false, "定位不能携带参数值");
    assert.equal(Object.hasOwn(loc, "patch"), false, "定位不能携带补丁");
  }
  const ref = locateResult(searchCatalog(entries, "参考调色")[0]);
  assert.equal(ref.control, "reference-open");
  assert.equal(Object.hasOwn(ref, "value"), false);
  // 创意暗角与基础显影暗角保留为不同入口，均按各自别名命中。
  const vignettes = searchCatalog([...buildCatalog(model), ...entries], "暗角");
  assert.ok(vignettes.some((e) => e.key === "tool.rawDevelop"));
  assert.ok(vignettes.some((e) => e.key === "style.fx.vignette"));
});

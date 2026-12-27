// V3-03/1.3：一份工具目录给查找、左栏、菜单共用（纯函数，可单测）。
//
// 目录只描述"工具叫什么、在哪分类、属于哪个作用域、控件怎么定位"，选中结果只做
// 展开/滚动/聚焦，**不应用效果**。中文名、别名都从同一份目录来，避免每个入口各抄一遍。

/** 曝光这类同名工具的别名：全局与局部靠 scope 区分，不靠名字。 */
const ALIASES = {
  "exposure.ev": ["曝光", "亮度", "ev"],
  "color.temperature": ["色温", "白平衡", "冷暖"],
  "color.tint": ["色调", "洋红", "绿色"],
  "tone.highlights": ["高光", "亮部"],
  "tone.shadows": ["阴影", "暗部"],
  "tone.contrast": ["对比", "反差"],
  "color.vibrance": ["自然饱和度", "鲜艳"],
  "color.saturation": ["饱和度"],
  // V3-08：光色进阶控件别名，按修图目的/画面部位可查。
  "light.grading.total": ["分级", "色彩分级", "调色", "总体色调"],
  "light.grading.shadows": ["阴影染色", "暗部色调"],
  "light.grading.highlights": ["高光染色", "亮部色调"],
  "light.split": ["分色", "指定颜色", "色相范围", "取色"],
  "light.mono": ["黑白", "灰度", "黑白混色", "去色"],
  "light.luma": ["明度曲线", "亮度曲线"],
};

/**
 * 从面板规格建目录。model 形状见 panel.js::panelModel：
 * { groups:[{id,title,items:[{key,label,...}]}], local:[{key,label,...}] }
 * 每项结果：{ key, label, aliases, group, scope, kind }
 * scope: "global" | "local"；kind: "slider" | "tool"
 */
export function buildCatalog(model) {
  const entries = [];
  if (!model) return entries;
  for (const group of model.groups ?? []) {
    for (const item of group.items ?? []) {
      entries.push({
        key: item.key,
        label: item.label ?? item.key,
        aliases: ALIASES[item.key] ?? [],
        group: group.id,
        groupTitle: group.title ?? "",
        scope: "global",
        kind: "slider",
      });
    }
  }
  for (const item of model.local ?? []) {
    entries.push({
      key: item.key,
      label: item.label ?? item.key,
      aliases: ALIASES[item.key] ?? [],
      group: "local",
      groupTitle: "局部",
      scope: "local",
      kind: "slider",
    });
  }
  // V3-14/3.1：命名蒙版六项独立 scope，查找「曝光」等同名项时可与全局、旧选区区分。
  for (const item of model.maskParams ?? []) {
    entries.push({
      key: item.key,
      label: item.label ?? item.key,
      aliases: ALIASES[item.key] ?? [],
      group: "mask",
      groupTitle: "蒙版",
      scope: "mask",
      kind: "slider",
    });
  }
  return entries;
}

// V4-14/1：「风格」内的稳定效果键入口。只定位到对应参数行，查找不应用、不改写参数。
// 键与 Core 的 CreativeStyleSegment 分项一致，color_order 换序后仍能按稳定键找到。
export const STYLE_EFFECT_ENTRIES = [
  { key: "style.reference", label: "参考调色", aliases: ["参考图", "取色", "赋色", "reference"], control: "reference-open" },
  { key: "style.color.gradient", label: "渐变映射", aliases: ["渐变", "色标", "gradient"], control: "effect:gradient" },
  { key: "style.color.duotone", label: "双色调", aliases: ["暗部亮部", "duotone"], control: "effect:duotone" },
  { key: "style.color.selective", label: "选择性留色", aliases: ["留色", "色相中心", "selective"], control: "effect:selective" },
  { key: "style.color.split_tone", label: "分区染色", aliases: ["暗部染色", "亮部染色", "split tone"], control: "effect:split_tone" },
  { key: "style.color.film_tone", label: "胶片色调", aliases: ["冷暖", "film tone"], control: "effect:film_tone" },
  { key: "style.fx.fade", label: "褪色", aliases: ["fade"], control: "effect:fade" },
  { key: "style.fx.vignette", label: "创意暗角", aliases: ["暗角", "vignette"], control: "effect:vignette" },
  { key: "style.fx.spot", label: "光斑", aliases: ["椭圆光斑", "spot"], control: "effect:spot" },
  { key: "style.fx.leak", label: "漏光", aliases: ["light leak"], control: "effect:leak" },
  { key: "style.fx.local_light", label: "局部光照", aliases: ["曝光量", "local light"], control: "effect:local_light" },
  { key: "style.fx.soft_focus", label: "柔焦", aliases: ["柔化", "soft focus"], control: "effect:soft_focus" },
  { key: "style.fx.glow_ext", label: "辉光扩展", aliases: ["辉光", "阈值", "glow"], control: "effect:glow_ext" },
  { key: "style.fx.grain_size", label: "颗粒粗细", aliases: ["颗粒", "grain"], control: "effect:grain_size" },
].map((entry) => ({ ...entry, scope: "global", kind: "tool", tool: "style", groupTitle: "风格" }));

/** 专用工具入口（裁剪/局部/修补/风格…），控件位置是工具页签 id。 */
export function toolEntries() {
  return [
    { key: "tool.crop", label: "裁剪", aliases: ["裁切", "旋转", "构图"], scope: "global", kind: "tool", tool: "crop" },
    // V4-17/1：正式「人像」八类入口，查找只定位到对应类别，不应用效果。
    { key: "portrait.texture", label: "肤质", aliases: ["柔肤", "皮肤", "磨皮", "纹理", "保纹理"], scope: "global", kind: "tool", tool: "portrait", localTool: "texture" },
    { key: "portrait.tone", label: "肤色", aliases: ["均匀", "减红", "冷暖", "脸颈", "眼下", "油光", "光影"], scope: "global", kind: "tool", tool: "portrait", localTool: "tone" },
    { key: "portrait.blemish", label: "祛瑕", aliases: ["瑕疵", "痘", "斑点", "点修"], scope: "global", kind: "tool", tool: "portrait", localTool: "blemish" },
    { key: "portrait.facial", label: "五官", aliases: ["眼睛", "眼白", "虹膜", "眼神光", "嘴唇", "牙齿"], scope: "global", kind: "tool", tool: "portrait", localTool: "facial" },
    { key: "portrait.hair", label: "头发", aliases: ["发色", "光泽", "发丝"], scope: "global", kind: "tool", tool: "portrait", localTool: "hair" },
    { key: "portrait.makeup", label: "妆容", aliases: ["美妆", "唇妆", "腮红", "眼影", "眉色"], scope: "global", kind: "tool", tool: "portrait", localTool: "makeup" },
    { key: "portrait.faceShape", label: "脸形", aliases: ["脸形", "瘦脸", "下颌", "轮廓"], scope: "global", kind: "tool", tool: "portrait", localTool: "faceShape" },
    { key: "portrait.bodyShape", label: "身形", aliases: ["身形", "瘦身", "腰身", "肩线", "四肢"], scope: "global", kind: "tool", tool: "portrait", localTool: "bodyShape" },
    // V3-17：自由液化在构图下，脸形与身形在人像下；两组分属不同分类，查找各定位到对应控件。
    { key: "tool.liquify", label: "自由液化", aliases: ["液化", "推移", "膨胀", "收缩", "冻结", "恢复笔"], scope: "global", kind: "tool", tool: "crop", localTool: "refineLiquify" },
    { key: "tool.bodyShape", label: "脸形与身形", aliases: ["脸形", "身形", "瘦脸", "肩线", "腰身", "四肢", "五官微调"], scope: "global", kind: "tool", tool: "portrait", localTool: "bodyShape" },
    { key: "tool.local", label: "局部", aliases: ["选区", "渐变", "笔刷"], scope: "local", kind: "tool", tool: "gradient" },
    ...[
      ["subject", "选择主体"], ["background", "选择背景"], ["sky", "选择天空"],
      ["object", "点选物体"], ["depth", "深度区间"], ["person", "人物分区"],
    ].map(([localTool, label]) => ({
      key: `tool.mask.${localTool}`, label, scope: "local", kind: "tool", tool: "gradient", localTool,
    })),
    { key: "tool.repair", label: "修复", aliases: ["修补", "点修", "修复画笔", "仿制图章", "区域修补"], scope: "global", kind: "tool", tool: "repair" },
    { key: "tool.style", label: "风格", aliases: ["预设", "胶片", "lut", "镜头虚化"], scope: "global", kind: "tool", tool: "style" },
    ...STYLE_EFFECT_ENTRIES,
    // V3-21：景深、散景与两类动态模糊的查找入口，只定位控件不应用效果。
    { key: "tool.depthOfField", label: "景深", aliases: ["景深", "虚化", "对焦", "焦点", "散景", "circular", "bokeh", "背景虚化"], scope: "global", kind: "tool", tool: "style", control: "dof-box" },
    { key: "tool.motionBlur", label: "动态模糊", aliases: ["动态模糊", "方向模糊", "径向模糊", "拖影", "变焦", "motion blur"], scope: "global", kind: "tool", tool: "style", control: "motion-box" },
    // V4-15/1：旧镜头虚化保留独立入口，与新版景深分开，已生效的旧版在面板明确标示。
    { key: "tool.lensBlur", label: "镜头虚化", aliases: ["镜头虚化", "旧镜头虚化", "旧版虚化", "lens blur"], scope: "global", kind: "tool", tool: "style", control: "lens-box" },
    { key: "tool.colorInfo", label: "文件与色彩", aliases: ["色彩", "色域", "配置", "icc"], scope: "global", kind: "tool", tool: "colorInfo" },
    // V3-04：显影面板的基础项作为独立查找入口，与「额外降噪/锐化」全局滑杆同名不同类，
    // 查找「降噪」时两者都出现，用户能区分基础与额外并定位到各自控件。
    { key: "tool.rawDevelop", label: "基础显影", aliases: ["显影", "镜头校正", "基础降噪", "基础锐化", "高光恢复", "暗角", "紫边", "畸变"], scope: "global", kind: "tool", tool: "rawDevelop" },
    // V4-08/1.2：右栏项目入口（曲线/颜色混合），与光色进阶控件共用实际控件定位。
    { key: "light.curve.luma", label: "明度曲线", aliases: ["明度曲线", "亮度曲线", "y 曲线"], scope: "global", kind: "tool", tool: "view", project: "curve", channel: "luma" },
    { key: "light.curve.rgb", label: "RGB 总曲线", aliases: ["rgb 曲线", "总曲线", "复合曲线"], scope: "global", kind: "tool", tool: "view", project: "curve", channel: "rgb" },
    { key: "light.curve.red", label: "红色曲线", aliases: ["红色曲线", "红曲线", "r 通道"], scope: "global", kind: "tool", tool: "view", project: "curve", channel: "red" },
    { key: "light.curve.green", label: "绿色曲线", aliases: ["绿色曲线", "绿曲线", "g 通道"], scope: "global", kind: "tool", tool: "view", project: "curve", channel: "green" },
    { key: "light.curve.blue", label: "蓝色曲线", aliases: ["蓝色曲线", "蓝曲线", "b 通道"], scope: "global", kind: "tool", tool: "view", project: "curve", channel: "blue" },
    { key: "light.curve", label: "曲线", aliases: ["曲线", "点曲线", "明度曲线", "rgb", "红", "绿", "蓝"], scope: "global", kind: "tool", tool: "view", project: "curve" },
    { key: "light.mix", label: "颜色混合", aliases: ["混色", "颜色混合", "八色域", "色域混合", "色相混合"], scope: "global", kind: "tool", tool: "view", project: "mix" },
    // V3-08：光色进阶控件入口，定位到「分级与黑白」折叠组内的对应控件。
    { key: "light.grading", label: "色彩分级", aliases: ["分级", "阴影", "中间调", "高光", "色调", "平衡", "混合"], scope: "global", kind: "tool", tool: "lightColor" },
    { key: "light.split", label: "自定义分色", aliases: ["分色", "指定颜色", "色相范围", "取色"], scope: "global", kind: "tool", tool: "lightColor" },
    { key: "light.mono", label: "黑白混色", aliases: ["黑白", "灰度", "去色"], scope: "global", kind: "tool", tool: "lightColor" },
  ];
}

function matches(entry, needle) {
  const q = needle.trim().toLowerCase();
  if (!q) return true;
  const haystack = [entry.label, ...(entry.aliases ?? []), entry.key, entry.groupTitle]
    .filter(Boolean)
    .map((s) => String(s).toLowerCase());
  return haystack.some((h) => h.includes(q));
}

/**
 * 搜索目录：中文名/别名/英文 key 命中都算；query 空时返回全部。
 * 同名全局/局部都保留（靠 scope 区分），不合并。
 */
export function searchCatalog(catalog, query) {
  return catalog.filter((entry) => matches(entry, query ?? ""));
}

/**
 * 选中结果 → 定位描述（调用方据此展开/滚动/聚焦，不应用效果）。
 * 返回 { scope, group, key, kind, tool? }；找不到返回 null。
 */
export function locateResult(entry) {
  if (!entry) return null;
  return {
    key: entry.key,
    label: entry.label,
    scope: entry.scope,
    group: entry.group,
    groupTitle: entry.groupTitle ?? "",
    kind: entry.kind,
    ...(entry.tool ? { tool: entry.tool } : {}),
    ...(entry.project ? { project: entry.project } : {}),
    ...(entry.channel ? { channel: entry.channel } : {}),
    ...(entry.localTool ? { localTool: entry.localTool } : {}),
    ...(entry.control ? { control: entry.control } : {}),
  };
}

/** 查找结果是否区分全局/局部曝光（spec Scenario：查找「曝光」要能选全局项）。 */
export function hasBothScopesFor(results, key) {
  const hits = results.filter((r) => r.key === key);
  return {
    global: hits.some((r) => r.scope === "global"),
    local: hits.some((r) => r.scope === "local"),
  };
}

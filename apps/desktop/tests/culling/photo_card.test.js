import test from "node:test";
import assert from "node:assert/strict";
import {
  createPhotoCard,
  failureReasonText,
  graphemes,
  splitFileName,
  truncateFileName,
} from "../../src/culling/photo_card.js";

function fakeDocument() {
  const create = (tag) => ({
    tagName: tag.toUpperCase(),
    className: "",
    dataset: {},
    attributes: {},
    children: [],
    listeners: {},
    textContent: "",
    title: "",
    type: "",
    src: "",
    alt: "",
    hidden: false,
    checked: false,
    value: "",
    style: {},
    append(...items) { this.children.push(...items); },
    replaceChildren(...items) { this.children = [...items]; },
    setAttribute(name, value) { this.attributes[name] = value; },
    removeAttribute(name) { delete this.attributes[name]; },
    addEventListener(name, handler) { (this.listeners[name] ??= []).push(handler); },
    dispatch(name, event = {}) {
      for (const handler of this.listeners[name] ?? []) handler(event);
    },
  });
  return { createElement: create };
}

function find(root, predicate) {
  if (predicate(root)) return root;
  for (const child of root.children ?? []) {
    const hit = find(child, predicate);
    if (hit) return hit;
  }
  return null;
}

function baseModel(overrides = {}) {
  return {
    photoId: "p1",
    name: "111119.jpg",
    failed: false,
    thumbUrl: null,
    thumbPlaceholder: "111119.jpg",
    isCurrent: false,
    editingLabel: "",
    starred: false,
    checked: false,
    flag: 0,
    markLabel: "未标记",
    selectPair: false,
    pairMembers: [],
    pair: null,
    jpegName: null,
    suggested: null,
    explicitSide: false,
    compareSide: null,
    ...overrides,
  };
}

const monoMeasure = (text) => graphemes(text).length;

test("文件名拆分保留大小写扩展名，无扩展名保持主名", () => {
  assert.deepEqual(splitFileName("111119.jpg"), { main: "111119", ext: ".jpg" });
  assert.deepEqual(splitFileName("111119.NEF"), { main: "111119", ext: ".NEF" });
  assert.deepEqual(splitFileName("noext"), { main: "noext", ext: "" });
  assert.deepEqual(splitFileName(".hidden"), { main: ".hidden", ext: "" });
  assert.deepEqual(splitFileName("trail."), { main: "trail.", ext: "" });
});

test("短名原样呈现；长名截断开头并完整保留扩展名", () => {
  assert.deepEqual(truncateFileName("111.jpg", 20, monoMeasure), {
    main: "111", ext: ".jpg", text: "111.jpg", truncated: false,
  });
  const long = truncateFileName("1111199999.jpg", 8, monoMeasure);
  assert.equal(long.ext, ".jpg", "完整保留扩展名");
  assert.equal(long.text, `${long.main}${long.ext}`);
  assert.equal(long.main, "111…", "保留尽可能多的开头并以省略号收尾");
  assert.ok(monoMeasure(long.text) <= 8);
  assert.equal(long.truncated, true);
  assert.equal(truncateFileName("1111199999.jpg", 9, monoMeasure).main, "1111…");
  // 极窄时只露省略号和扩展名。
  const narrow = truncateFileName("1111199999.NEF", 5, monoMeasure);
  assert.equal(narrow.main, "…");
  assert.equal(narrow.ext, ".NEF");
  assert.equal(narrow.text, "….NEF");
  // 更窄仍保留省略号和完整扩展名。
  const smallest = truncateFileName("1111199999.NEF", 2, monoMeasure);
  assert.equal(smallest.text, "….NEF");
});

test("无扩展名按常规单行截短，按字素截断不拆组合字符", () => {
  assert.deepEqual(truncateFileName("longfilename", 5, monoMeasure), {
    main: "long…", ext: "", text: "long…", truncated: true,
  });
  const combining = "a\u0301b\u0301c\u0301d\u0301e\u0301";
  assert.equal(graphemes(combining).length, 5);
  const fitted = truncateFileName(combining, 3, monoMeasure);
  assert.equal(fitted.truncated, true);
  assert.equal(graphemes(fitted.main).length, 3, "开头两字素 + 省略号");
  assert.equal(fitted.main, "a\u0301b\u0301…");
});

test("长中文与混合字符、大小写后缀、无扩展名和窄窗均按实宽保留完整扩展名", () => {
  // 测量：中文按 2 宽、其他按 1 宽，模拟实际字体宽度差异。
  const mixedMeasure = (text) => graphemes(text)
    .reduce((sum, ch) => sum + (/[\u4e00-\u9fff]/.test(ch) ? 2 : 1), 0);
  const chinese = truncateFileName("很长的中文文件名示例.NEF", 12, mixedMeasure);
  assert.equal(chinese.ext, ".NEF", "大小写扩展名原样保留");
  assert.equal(chinese.text, `${chinese.main}${chinese.ext}`);
  assert.equal(chinese.main, "很长的…", "按实际字宽保留尽可能多的开头");
  assert.ok(mixedMeasure(chinese.text) <= 12);
  const mixed = truncateFileName("2026年度_photo-final-01.jpeg", 16, mixedMeasure);
  assert.equal(mixed.ext, ".jpeg");
  assert.equal(mixed.text, `${mixed.main}${mixed.ext}`);
  assert.ok(mixedMeasure(mixed.text) <= 16);
  const noExt = truncateFileName("README说明文件", 6, mixedMeasure);
  assert.equal(noExt.ext, "");
  assert.equal(noExt.main, "READM…");
  assert.equal(noExt.text, "READM…");
  const short = truncateFileName("猫.jpg", 40, mixedMeasure);
  assert.deepEqual(short, { main: "猫", ext: ".jpg", text: "猫.jpg", truncated: false });
  // 极窄窗：只露省略号和完整扩展名。
  const narrow = truncateFileName("很长的中文文件名示例.JPG", 5, mixedMeasure);
  assert.equal(narrow.text, "….JPG");
});

test("截断后悬停、聚焦与辅助技术仍可得全名", () => {
  const doc = fakeDocument();
  const fullName = "2026年度_很长的混合字符文件名示例_v2.NEF";
  const handle = createPhotoCard(doc, baseModel({ photoId: "p9", name: fullName }), {
    readWidth: () => 10,
    measure: (text) => graphemes(text).length,
    readFont: () => "12px sans-serif",
  });
  const card = handle.el;
  const info = find(card, (n) => n.className === "photo-card-info");
  const name = find(info, (n) => n.className === "photo-name");
  const main = find(name, (n) => n.className === "photo-name-main");
  const ext = find(name, (n) => n.className === "photo-name-ext");
  assert.ok(graphemes(`${main.textContent}${ext.textContent}`).length <= 10, "显示按实宽截断");
  assert.equal(ext.textContent, ".NEF", "完整扩展名保留");
  assert.equal(name.title, fullName, "悬停可得全名");
  assert.equal(name.dataset.fullName, fullName);
  const open = find(card, (n) => n.className === "photo-open");
  assert.match(open.attributes["aria-label"], new RegExp(fullName.replace(/\./g, "\\.")), "辅助技术可得全名");
  assert.equal(open.title, fullName);
  const check = find(card, (n) => n.className === "photo-select");
  assert.ok(check.attributes["aria-label"].includes(fullName));
  const star = find(card, (n) => n.className === "photo-star");
  assert.ok(star.attributes["aria-label"].includes(fullName));
  // 聚焦只改变焦点标记，不改变完整名称与截断显示。
  card.dispatch("focusin", {});
  assert.equal(card.dataset.focus, "1");
  assert.equal(name.title, fullName);
  assert.equal(ext.textContent, ".NEF");
});

test("卡片创建时已就绪的缩略图立即渲染，未就绪时也显示占位", () => {
  const doc = fakeDocument();
  const ready = createPhotoCard(doc, baseModel({ thumbUrl: "blob:thumb-1" }));
  const readyBox = find(ready.el, (n) => n.className === "thumb-box");
  const img = find(readyBox, (n) => n.tagName === "IMG");
  assert.ok(img, "初始模型已有缩略图地址时直接挂出 img");
  assert.equal(img.src, "blob:thumb-1");

  const pending = createPhotoCard(doc, baseModel({ thumbUrl: null, thumbPlaceholder: "读取中" }));
  const pendingBox = find(pending.el, (n) => n.className === "thumb-box");
  const placeholder = find(pendingBox, (n) => n.className === "thumb-placeholder");
  assert.ok(placeholder, "未就绪时保留占位而不是空盒");
  assert.equal(placeholder.textContent, "读取中");
});

test("卡片拆分为照片区、信息栏与操作区，状态独立且可访问名称完整", () => {
  const doc = fakeDocument();
  const handle = createPhotoCard(doc, baseModel({
    isCurrent: true,
    editingLabel: "当前",
    starred: true,
    checked: true,
    flag: 1,
    markLabel: "初选",
    selectPair: true,
    pairMembers: ["p1", "p2"],
    pair: { rawId: "p1", jpegId: "p2", collapsed: true },
    jpegName: "111119.JPG",
    suggested: { rawId: "p1", jpegId: "p3", otherName: "other.NEF" },
  }), { readWidth: () => 8, measure: monoMeasure, readFont: () => "12px sans-serif" });
  const card = handle.el;
  assert.equal(card.className, "photo-card");
  assert.equal(card.dataset.current, "1");
  assert.equal(card.dataset.starred, "1");
  assert.equal(card.dataset.selected, "1");
  assert.equal(card.dataset.flag, "1");

  const media = find(card, (n) => n.className === "photo-card-media");
  const info = find(card, (n) => n.className === "photo-card-info");
  const actions = find(card, (n) => n.className === "photo-card-actions");
  assert.ok(media && info && actions, "照片区、信息栏与操作区分开承载");

  const open = find(media, (n) => n.className === "photo-open");
  assert.equal(open.attributes["aria-current"], "true");
  assert.match(open.attributes["aria-label"], /111119\.jpg/, "辅助技术可得全名");
  assert.equal(open.title, "111119.jpg");
  const star = find(media, (n) => n.className === "photo-star");
  assert.equal(star.attributes["aria-pressed"], "true");
  assert.match(star.attributes["aria-label"], /111119\.jpg/);
  const check = find(media, (n) => n.className === "photo-select");
  assert.equal(check.checked, true);
  assert.equal(check.dataset.selectPair, "1");
  assert.equal(check.dataset.pairMembers, "p1,p2");
  assert.match(check.attributes["aria-label"], /111119\.jpg/);

  const name = find(info, (n) => n.className === "photo-name");
  assert.equal(name.title, "111119.jpg", "悬停可得全名");
  assert.equal(name.dataset.fullName, "111119.jpg");
  const main = find(name, (n) => n.className === "photo-name-main");
  const ext = find(name, (n) => n.className === "photo-name-ext");
  assert.equal(ext.textContent, ".jpg", "扩展名单独保留完整");
  assert.equal(`${main.textContent}${ext.textContent}`, "111….jpg", "按实宽截断主名并保留扩展名");
  const markState = find(info, (n) => n.className === "photo-mark-state");
  assert.equal(markState.textContent, "初选", "去掉每张卡重复的「选片：」前缀");
  const mark = find(media, (n) => n.className === "photo-mark");
  assert.equal(mark.textContent, "初选");
  assert.match(mark.attributes["aria-label"], /当前 初选/);
  assert.equal(find(actions, (n) => n.className === "photo-mark"), null, "打标按钮统一放到照片区角落");
  const currentBadge = find(media, (n) => n.className === "card-current-badge");
  assert.equal(currentBadge.textContent, "当前");
  assert.equal(currentBadge.hidden, false);
});

test("状态更新只改现有节点：收藏、勾选、标记、当前与焦点各自独立", () => {
  const doc = fakeDocument();
  let marked = 0;
  let confirmed = null;
  let toggled = null;
  const handle = createPhotoCard(doc, baseModel(), {
    onMark: () => { marked += 1; },
    onPairConfirm: (rawId, jpegId) => { confirmed = [rawId, jpegId]; },
    onPairToggle: (anchorId, open) => { toggled = [anchorId, open]; },
  });
  const card = handle.el;
  const info = find(card, (n) => n.className === "photo-card-info");
  const name = find(info, (n) => n.className === "photo-name");
  handle.update(baseModel({
    starred: true,
    checked: true,
    flag: 2,
    markLabel: "精选",
    isCurrent: true,
    editingLabel: "当前",
    suggested: { rawId: "p1", jpegId: "p2", otherName: "b.NEF" },
    pair: { rawId: "p1", jpegId: "p2", collapsed: true },
    jpegName: "a.JPG",
  }));
  assert.equal(find(card, (n) => n.className === "photo-name"), name, "更新不重建节点");
  assert.equal(card.dataset.starred, "1");
  assert.equal(card.dataset.selected, "1");
  assert.equal(card.dataset.flag, "2");
  assert.equal(card.dataset.current, "1");
  const mark = find(card, (n) => n.className === "photo-mark");
  mark.dispatch("click", { stopPropagation() {} });
  assert.equal(marked, 1);
  const confirm = find(card, (n) => n.className === "pair-confirm");
  assert.equal(confirm.hidden, false);
  confirm.dispatch("click", { stopPropagation() {} });
  assert.deepEqual(confirmed, ["p1", "p2"]);
  const fold = find(card, (n) => n.className === "pair-toggle");
  assert.equal(fold.textContent, "展开配对");
  fold.dispatch("click", { stopPropagation() {} });
  assert.deepEqual(toggled, ["p1", true]);
  const jpegBtn = find(card, (n) => n.className === "pair-choose-jpeg");
  assert.equal(jpegBtn.hidden, false);
  assert.match(jpegBtn.attributes["aria-label"], /a\.JPG/);
  // 焦点独立于当前：焦点进入/离开只改 data-focus。
  card.dispatch("focusin", {});
  assert.equal(card.dataset.focus, "1");
  card.dispatch("focusout", {});
  assert.equal(card.dataset.focus, undefined);
  // 缩略图更新不破坏现有节点。
  handle.setThumb("blob:x");
  const image = find(card, (n) => n.tagName === "IMG");
  assert.equal(image.src, "blob:x");
});

test("失败卡片把原因和重试放在卡片内，并移除全局错误的依赖", () => {
  const doc = fakeDocument();
  let retried = null;
  const handle = createPhotoCard(doc, baseModel({
    photoId: "bad",
    name: "broken.RAF",
    failed: true,
    failReason: "io.decode.raw_decode_failed",
  }), { onRetryOpen: (id) => { retried = id; } });
  const card = handle.el;
  assert.equal(card.dataset.failed, "1");
  const placeholder = find(card, (n) => n.className === "thumb-placeholder");
  assert.equal(placeholder.textContent, "打不开");
  const open = find(card, (n) => n.className === "photo-open");
  assert.match(open.attributes["aria-label"], /打不开：RAW 解码失败/);
  const note = find(card, (n) => n.className === "photo-fail-note");
  assert.equal(note.hidden, false);
  assert.equal(find(note, (n) => n.className === "photo-fail-text").textContent, "RAW 解码失败");
  const retry = find(note, (n) => n.className === "photo-fail-retry");
  assert.equal(retry.textContent, "重试");
  retry.dispatch("click", { stopPropagation() {} });
  assert.equal(retried, "bad");
  // 恢复正常后失败提示与标记一起消失。
  handle.update(baseModel({ photoId: "bad", name: "broken.RAF", failed: false }));
  assert.equal(card.dataset.failed, "0");
  assert.equal(note.hidden, true);
  assert.equal(failureReasonText("io.decode.raw_decode_failed"), "RAW 解码失败");
  assert.equal(failureReasonText(null), "无法读取原片");
});

test("照片带合并项换侧入口可点击并指向另一侧", () => {
  const doc = fakeDocument();
  const chosen = [];
  const handle = createPhotoCard(doc, baseModel({
    photoId: "raw",
    name: "shot.NEF",
    sideSwitch: { photoId: "jpg", label: "修 JPEG" },
  }), { onChooseSide: (id) => chosen.push(id) });
  const side = find(handle.el, (n) => n.className === "photo-side-switch");
  assert.equal(side.hidden, false);
  assert.equal(side.textContent, "修 JPEG");
  assert.equal(side.dataset.chooseSide, "jpg");
  side.dispatch("click", { stopPropagation() {} });
  assert.deepEqual(chosen, ["jpg"]);
  // 独立项无换侧入口。
  const single = createPhotoCard(doc, baseModel({ photoId: "solo", name: "solo.jpg" }));
  assert.equal(find(single.el, (n) => n.className === "photo-side-switch").hidden, true);
});

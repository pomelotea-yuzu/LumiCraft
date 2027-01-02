// V4-24/2.1 · 发送确认控制器回归：实际图像与蒙版都成功呈现才可确认；预览失败、错帧迟到、
// 返回取消、切图或配置变化都不可发送；确认命令只携带当前草稿与一次性令牌。
import test from "node:test";
import assert from "node:assert/strict";

import { createGenerativeConfirmController } from "../../src/develop/generative_confirm_controller.js";

function makeView(overrides = {}) {
  return {
    draftId: 7,
    operation: "erase",
    description: "remove sign",
    prompt: "Remove the content...",
    baselineRevision: 3,
    activation: 11,
    confirmationToken: 9,
    confirmed: false,
    send: {
      requestKind: "image_edit",
      scopeKind: "crop",
      purpose: "生成式消除：移除圈定干扰物并补全周围画面",
      scopeNote: "局部区域 400×300（位于原画幅 (100, 100)），缩放到 1024×1024 发送；占原画幅 12.0%",
      contextNote: "外发上下文：原画幅 (100, 100) 处 400×300 局部裁区；裁区内受保护像素也会作为上下文发送",
      editableNote: "可编辑范围：原画幅 (120, 120) 处 300×220（已扣除保护）",
      prompt: "Remove the content...",
      provider: "OpenAI GPT Image API",
      model: "gpt-image-2.5-sunburst",
      quality: "medium",
      size: "1024x1024",
      imageWidth: 1024,
      imageHeight: 1024,
      maskWidth: 1024,
      maskHeight: 1024,
      hasImage: true,
      hasMask: true,
      originalWidth: 3000,
      originalHeight: 2000,
      finalWidth: 3000,
      finalHeight: 2000,
      originalOffsetX: 0,
      originalOffsetY: 0,
      sentRectOnOriginal: { x: 100, y: 100, width: 400, height: 300 },
      editableRectOnOriginal: { x: 120, y: 120, width: 300, height: 220 },
      sentPixelFraction: 0.12,
      imageDigest: "a".repeat(64),
      maskDigest: "b".repeat(64),
      packageDigest: "c".repeat(64),
      cost: { summary: "输出约 $0.01–$0.21", note: "失败请求也可能计费" },
      billingSubject: "用户自己的 OpenAI API 账户（按量计费）",
      dataUse: "默认不用于训练",
      retention: "不超过 30 天",
      provenance: "C2PA",
    },
    ...overrides,
  };
}

function element(id) {
  const listeners = new Map();
  return {
    id,
    hidden: true,
    disabled: false,
    className: "",
    textContent: "",
    src: "",
    attrs: new Map(),
    children: [],
    replaceChildren() {
      this.children = [];
    },
    append(...nodes) {
      this.children.push(...nodes);
    },
    setAttribute(name, value) {
      this.attrs.set(name, String(value));
    },
    removeAttribute(name) {
      this.attrs.delete(name);
      if (name === "src") this.src = "";
    },
    addEventListener(type, fn) {
      const list = listeners.get(type) ?? [];
      list.push(fn);
      listeners.set(type, list);
    },
    dispatch(type, event = {}) {
      for (const fn of [...(listeners.get(type) ?? [])]) fn(event);
    },
  };
}

function buildDom() {
  const ids = [
    "generative-confirm-dialog", "gc-title", "gc-meta", "gc-image", "gc-mask",
    "gc-image-wrap", "gc-mask-wrap", "gc-note", "gc-confirm", "gc-cancel", "gc-close",
  ];
  const elements = new Map(ids.map((id) => [id, element(id)]));
  const listeners = new Map();
  const doc = {
    getElementById: (id) => elements.get(id) ?? null,
    createElement: () => element("p"),
    addEventListener(type, fn) {
      const list = listeners.get(type) ?? [];
      list.push(fn);
      listeners.set(type, list);
    },
    dispatchEvent(event) {
      for (const fn of [...(listeners.get(event?.type) ?? [])]) fn(event);
      return true;
    },
  };
  return { doc, elements, el: (id) => elements.get(id) };
}

function fakeUrls() {
  const created = [];
  const revoked = [];
  return {
    created,
    revoked,
    create: (blob) => {
      const url = `blob:test-${created.length + 1}`;
      created.push({ url, blob });
      return url;
    },
    revoke: (url) => revoked.push(url),
  };
}

function makeInvoke() {
  const calls = [];
  const queue = [];
  const invoke = (cmd, args) => new Promise((resolve, reject) => {
    calls.push({ cmd, args });
    queue.push({ cmd, args, resolve, reject });
  });
  const take = (cmd, index = 0) => queue.filter((entry) => entry.cmd === cmd)[index];
  return { calls, queue, invoke, take };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

async function openWithPreviewsReady(dom, backend, view, options = {}) {
  const controller = createGenerativeConfirmController({
    document: dom.doc,
    invoke: backend.invoke,
    openTopLayer: () => {},
    closeTopLayer: () => {},
  });
  controller.open(view, options);
  const image = backend.take("prod_generative_preview_image");
  assert.ok(image, "应请求 prod_generative_preview_image");
  image.resolve(new Uint8Array([1, 2, 3]));
  await tick();
  const mask = backend.take("prod_generative_preview_mask");
  assert.ok(mask, "应请求 prod_generative_preview_mask");
  mask.resolve(new Uint8Array([1, 2, 3]));
  await tick();
  return controller;
}

test("confirm stays disabled until both actual image and mask previews are shown", async () => {
  const dom = buildDom();
  const backend = makeInvoke();
  const urls = fakeUrls();
  const originalCreate = URL.createObjectURL;
  const originalRevoke = URL.revokeObjectURL;
  URL.createObjectURL = urls.create;
  URL.revokeObjectURL = urls.revoke;
  try {
    const confirmed = [];
    const controller = createGenerativeConfirmController({
      document: dom.doc,
      invoke: backend.invoke,
      openTopLayer: () => {},
      closeTopLayer: () => {},
    });
    controller.open(makeView(), { onConfirmed: (receipt) => confirmed.push(receipt) });
    assert.equal(dom.el("gc-confirm").disabled, true, "预览未就绪前不可确认");
    assert.match(dom.el("gc-note").textContent, /两者均成功显示后才能确认/);
    const metaText = dom.el("gc-meta").children.map((p) => p.textContent).join("\n");
    assert.ok(metaText.includes("外发上下文："));
    assert.ok(metaText.includes("可编辑范围："));
    assert.ok(metaText.includes("可编辑目标：原画幅 (120, 120) 处 300×220"));
    assert.ok(metaText.includes("OpenAI GPT Image API"));
    assert.ok(metaText.includes("用户自己的 OpenAI API 账户"));
    assert.ok(metaText.includes("默认不用于训练"));

    const imageCall = backend.take("prod_generative_preview_image");
    imageCall.resolve(new Uint8Array([1, 2]));
    await tick();
    assert.equal(dom.el("gc-confirm").disabled, true, "仅图像就绪仍不可确认");
    assert.equal(dom.el("gc-image").src, "blob:test-1");
    const maskCall = backend.take("prod_generative_preview_mask");
    maskCall.resolve(new Uint8Array([3, 4]));
    await tick();
    assert.equal(dom.el("gc-mask").src, "blob:test-2");
    assert.equal(dom.el("gc-confirm").disabled, false);
    assert.deepEqual(backend.calls.map((call) => call.cmd), [
      "prod_generative_preview_image",
      "prod_generative_preview_mask",
    ]);

    dom.el("gc-confirm").dispatch("click");
    await tick();
    const sendCall = backend.take("prod_generative_send_confirm");
    assert.ok(sendCall, "确认后只调用正式发送命令");
    assert.deepEqual(sendCall.args, { draftId: 7, token: 9 });
    sendCall.resolve({ draftId: 7, submitted: true });
    await tick();
    assert.equal(confirmed.length, 1);
    assert.equal(dom.el("generative-confirm-dialog").hidden, true);
    assert.deepEqual(urls.revoked, ["blob:test-1", "blob:test-2"]);
  } finally {
    URL.createObjectURL = originalCreate;
    URL.revokeObjectURL = originalRevoke;
  }
});

test("mask preview failure blocks confirm and sends nothing", async () => {
  const dom = buildDom();
  const backend = makeInvoke();
  const urls = fakeUrls();
  const originalCreate = URL.createObjectURL;
  const originalRevoke = URL.revokeObjectURL;
  URL.createObjectURL = urls.create;
  URL.revokeObjectURL = urls.revoke;
  try {
    const controller = createGenerativeConfirmController({
      document: dom.doc,
      invoke: backend.invoke,
      openTopLayer: () => {},
      closeTopLayer: () => {},
    });
    controller.open(makeView());
    backend.take("prod_generative_preview_image").resolve(new Uint8Array([1]));
    await tick();
    backend.take("prod_generative_preview_mask").reject(new Error("mask preview unavailable"));
    await tick();
    assert.equal(dom.el("gc-image").src, "", "蒙版失败时已读图像也不保留展示");
    assert.equal(dom.el("gc-confirm").disabled, true);
    assert.match(dom.el("gc-note").textContent, /预览读取失败，确认不可用：mask preview unavailable/);
    assert.deepEqual(urls.revoked, ["blob:test-1"]);
    dom.el("gc-confirm").dispatch("click");
    await tick();
    assert.equal(backend.take("prod_generative_send_confirm"), undefined);
  } finally {
    URL.createObjectURL = originalCreate;
    URL.revokeObjectURL = originalRevoke;
  }
});

test("empty preview bytes also keep confirm unavailable", async () => {
  const dom = buildDom();
  const backend = makeInvoke();
  const controller = createGenerativeConfirmController({
    document: dom.doc,
    invoke: backend.invoke,
    openTopLayer: () => {},
    closeTopLayer: () => {},
  });
  controller.open(makeView());
  backend.take("prod_generative_preview_image").resolve(new Uint8Array([]));
  await tick();
  assert.equal(dom.el("gc-confirm").disabled, true);
  assert.match(dom.el("gc-note").textContent, /发送图像预览为空/);
  assert.equal(backend.take("prod_generative_preview_mask"), undefined, "图像为空不再继续取蒙版");
  dom.el("gc-confirm").dispatch("click");
  await tick();
  assert.equal(backend.take("prod_generative_send_confirm"), undefined);
});

test("late preview from an old draft frame is discarded and cannot unlock the new dialog", async () => {
  const dom = buildDom();
  const backend = makeInvoke();
  const urls = fakeUrls();
  const originalCreate = URL.createObjectURL;
  const originalRevoke = URL.revokeObjectURL;
  URL.createObjectURL = urls.create;
  URL.revokeObjectURL = urls.revoke;
  try {
    const controller = createGenerativeConfirmController({
      document: dom.doc,
      invoke: backend.invoke,
      openTopLayer: () => {},
      closeTopLayer: () => {},
    });
    const first = makeView();
    const second = makeView({ draftId: 8, confirmationToken: 10 });
    controller.open(first);
    // 旧对话框预览尚未返回，用户已返回并重新打开新草稿的确认框。
    controller.open(second);
    backend.take("prod_generative_preview_image", 0).resolve(new Uint8Array([9]));
    await tick();
    assert.equal(dom.el("gc-image").src, "", "旧帧预览不得显示到新对话框");
    assert.equal(dom.el("gc-confirm").disabled, true);
    backend.take("prod_generative_preview_image", 1).resolve(new Uint8Array([8]));
    await tick();
    backend.take("prod_generative_preview_mask", 0).resolve(new Uint8Array([8]));
    await tick();
    assert.equal(dom.el("gc-confirm").disabled, false);
    dom.el("gc-confirm").dispatch("click");
    await tick();
    const sendCall = backend.take("prod_generative_send_confirm");
    assert.deepEqual(sendCall.args, { draftId: 8, token: 10 });
    assert.equal(urls.created.length, 2, "只创建新代次的图像与蒙版 URL");
  } finally {
    URL.createObjectURL = originalCreate;
    URL.revokeObjectURL = originalRevoke;
  }
});

test("cancel or back closes the dialog and never calls send", async () => {
  const dom = buildDom();
  const backend = makeInvoke();
  const urls = fakeUrls();
  const originalCreate = URL.createObjectURL;
  const originalRevoke = URL.revokeObjectURL;
  URL.createObjectURL = urls.create;
  URL.revokeObjectURL = urls.revoke;
  try {
    const cancelled = [];
    const controller = await openWithPreviewsReady(dom, backend, makeView(), {
      onCancelled: (draft) => cancelled.push(draft),
    });
    assert.equal(dom.el("gc-confirm").disabled, false);
    dom.el("gc-cancel").dispatch("click");
    await tick();
    const cancelCall = backend.take("prod_generative_draft_cancel_confirmation");
    assert.ok(cancelCall);
    assert.deepEqual(cancelCall.args, { draftId: 7 });
    cancelCall.resolve(undefined);
    await tick();
    assert.equal(backend.take("prod_generative_send_confirm"), undefined);
    assert.equal(dom.el("generative-confirm-dialog").hidden, true);
    assert.equal(cancelled.length, 1);
    assert.deepEqual(urls.revoked, ["blob:test-1", "blob:test-2"]);
  } finally {
    URL.createObjectURL = originalCreate;
    URL.revokeObjectURL = originalRevoke;
  }
});

test("photo/version change or service configuration change invalidates an open confirmation", async () => {
  const dom = buildDom();
  const backend = makeInvoke();
  const urls = fakeUrls();
  const originalCreate = URL.createObjectURL;
  const originalRevoke = URL.revokeObjectURL;
  URL.createObjectURL = urls.create;
  URL.revokeObjectURL = urls.revoke;
  try {
    const controller = await openWithPreviewsReady(dom, backend, makeView());
    assert.equal(dom.el("gc-confirm").disabled, false);
    dom.doc.dispatchEvent({ type: "lumicraft:generative-context-changed" });
    assert.equal(dom.el("gc-confirm").disabled, true);
    assert.match(dom.el("gc-note").textContent, /画面或版本已变化，本次发送确认已失效/);
    dom.el("gc-confirm").dispatch("click");
    await tick();
    assert.equal(backend.take("prod_generative_send_confirm"), undefined);

    controller.open(makeView({ draftId: 9, confirmationToken: 12 }));
    backend.take("prod_generative_preview_image", 1).resolve(new Uint8Array([1]));
    await tick();
    backend.take("prod_generative_preview_mask", 1).resolve(new Uint8Array([2]));
    await tick();
    assert.equal(dom.el("gc-confirm").disabled, false);
    dom.doc.dispatchEvent({ type: "lumicraft:generative-state" });
    assert.equal(dom.el("gc-confirm").disabled, true);
    assert.match(dom.el("gc-note").textContent, /服务配置已变化/);
    dom.el("gc-confirm").dispatch("click");
    await tick();
    assert.equal(backend.take("prod_generative_send_confirm"), undefined);
  } finally {
    URL.createObjectURL = originalCreate;
    URL.revokeObjectURL = originalRevoke;
  }
});

// FIX10 · 任务 3：版本回执在较新开图/换版发起后不得接管旧会话。
import test from "node:test";
import assert from "node:assert/strict";
import { createVersionWorkspace } from "../../src/develop/session/version_workspace.js";

function fakeDocument() {
  const elements = new Map();
  const element = () => ({
    hidden: false,
    value: "",
    textContent: "",
    disabled: false,
    childElementCount: 0,
    attributes: {},
    listeners: {},
    append(...items) { this.children = [...(this.children ?? []), ...items]; },
    replaceChildren(...items) { this.children = items; this.childElementCount = items.length; },
    addEventListener(name, handler) { (this.listeners[name] ??= []).push(handler); },
    setAttribute(name, value) { this.attributes[name] = value; },
    focus() {},
    select() {},
  });
  return {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, element());
      return elements.get(id);
    },
    createElement: element,
  };
}

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

test("较早发出的版本回执在较新开图/换版序号之后返回时被丢弃", async () => {
  const document = fakeDocument();
  let latest = 0;
  let nextSeq = 0;
  const adopted = [];
  const replies = [];
  const workspace = createVersionWorkspace({
    document,
    invoke: async (cmd) => {
      assert.equal(cmd, "prod_variant_receipt");
      const reply = deferred();
      replies.push(reply);
      return reply.promise;
    },
    openTopLayer: () => {},
    closeTopLayer: () => {},
    readContext: () => ({
      sourcePath: "/tmp/photo.png",
      variant: { variantId: "v1", revisionToken: "r1" },
      activationId: 7,
      workspace: { workspaceId: "w1" },
      photoId: "p1",
    }),
    adoptOpened: async (info, path) => { adopted.push({ info, path }); },
    beginReceipt: () => { nextSeq += 1; latest = nextSeq; return nextSeq; },
    isReceiptCurrent: (seq) => seq === latest,
    status: () => {},
    fail: (message) => { throw new Error(message); },
    clearError: () => {},
  });

  const first = workspace.adoptVariantReceipt();
  // 较新的开图/换版先发起：旧回执到达时序号已过期。
  nextSeq += 1;
  latest = nextSeq;
  replies[0].resolve({ activationId: 7, variant: { variantId: "v1" } });
  await first;
  assert.equal(adopted.length, 0, "过期版本回执不得接管会话");

  const second = workspace.adoptVariantReceipt();
  replies[1].resolve({ activationId: 8, variant: { variantId: "v2" } });
  await second;
  assert.equal(adopted.length, 1);
  assert.equal(adopted[0].info.activationId, 8);
  assert.equal(adopted[0].path, "/tmp/photo.png");
});

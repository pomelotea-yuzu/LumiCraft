// V3-23 · 排版工作区的前端状态机。
// 只持有版式意图、修订与代次，不缓存像素：整份文档由服务按 typed JSON 收发，
// 合法性由 Core 校验。迟到写按修订拒绝；工作区切换/缩放只更新视图状态，不产生修订。

export const LAYOUT_ROOT_ID = 1;

/** 建一个空的排版工作区状态。 */
export function createLayoutState() {
  return {
    assetId: "",
    displayName: "",
    revision: 0,
    document: null,
    viewState: "",
    // 单调递增的意图号：切作品、切行、重开时作废在途回执。
    intent: 0,
    // 正在进行的确认（含期望修订），用于丢弃迟到回执。
    pending: null,
    dirty: false,
    // V4-20：当前打开的逐张套版草稿（原确认输入快照）。
    batchDraft: null,
  };
}

/** 下一个意图号（只增不复用）。 */
export function nextIntent(state) {
  state.intent += 1;
  return state.intent;
}

/** 采纳一次打开回执：按意图号判断归属，过期的丢弃。 */
export function adoptOpen(state, intent, receipt) {
  if (intent !== state.intent) return false;
  state.assetId = receipt.assetId || "";
  state.displayName = receipt.displayName || "";
  state.revision = receipt.revision || 0;
  state.document = receipt.document || null;
  state.viewState = receipt.viewState || "";
  state.pending = null;
  state.dirty = false;
  // 消费本次意图：同一意图的迟到回执不再被采纳。
  state.intent += 1;
  return true;
}

/** 发起一次确认前登记意图与期望修订；返回本次意图号。 */
export function beginCommit(state) {
  if (!state.document || !state.assetId) return null;
  const intent = nextIntent(state);
  state.pending = { intent, revision: state.revision };
  return intent;
}

/** 采纳一次确认回执：只有意图与期望修订都匹配才推进，否则保留草稿并作废。 */
export function adoptCommit(state, intent, receipt) {
  if (!state.pending || state.pending.intent !== intent) return false;
  if (receipt && receipt.revision === state.pending.revision + 1) {
    state.revision = receipt.revision;
    state.pending = null;
    state.dirty = false;
    return true;
  }
  // 修订冲突或空回执：作废本次意图，保留当前草稿供重试。
  state.pending = null;
  return false;
}

/** 作废指定意图（切作品/切行/重开）：丢弃对应在途回执。 */
export function invalidate(state, intent) {
  if (state.pending && state.pending.intent <= intent) {
    state.pending = null;
  }
}

/** 更新当前文档的一个不可变副本，并标脏（不产生修订）。 */
export function editDocument(state, mutate) {
  if (!state.document) return state.document;
  const next = structuredClone(state.document);
  mutate(next);
  state.document = next;
  state.dirty = true;
  return next;
}

/** 读取节点 ID：同时兼容 Core serde 的 snake_case 与本地 camelCase。 */
export function nodeIdOf(node) {
  return node?.node_id ?? node?.nodeId ?? 0;
}

/** 下一个可用节点 ID（现有最大 + 1）。 */
export function nextNodeId(document) {
  let max = LAYOUT_ROOT_ID;
  const walk = (node) => {
    if (!node) return;
    max = Math.max(max, nodeIdOf(node));
    for (const child of node.children || []) walk(child);
  };
  walk(document?.root);
  return max + 1;
}

/** 在文档里追加一个空照片框（返回节点 ID）。用 Core serde 同形（snake_case + 大写变体）。 */
export function addEmptyFrame(document) {
  const nodeId = nextNodeId(document);
  document.root.children.push({
    node_id: nodeId,
    name: `照片框 ${nodeId}`,
    kind: {
      Frame: {
        framing: { fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500 },
        border: {
          outer_pad_permille: 0,
          inner_pad_permille: 0,
          radius_permille: 0,
          stroke_permille: 0,
          stroke_color: { r: 0, g: 0, b: 0 },
          shadow: null,
        },
        binding: null,
        mask: null,
      },
    },
    transform: { x: 0, y: 0, width: 320, height: 240, angle_millideg: 0, flip_h: false, flip_v: false },
    visible: true,
    locked: false,
    children: [],
  });
  return nodeId;
}

/** 依据节点 ID 找到画框节点。 */
export function findNode(document, nodeId) {
  const walk = (node) => {
    if (!node) return null;
    if (nodeIdOf(node) === nodeId) return node;
    for (const child of node.children || []) {
      const found = walk(child);
      if (found) return found;
    }
    return null;
  };
  return walk(document?.root);
}

/** 视图状态序列化：选择、视口、缩放——不进修订。 */
export function serializeView(state, { selection = [], zoom = 1, panX = 0, panY = 0 } = {}) {
  return JSON.stringify({ selection, zoom, panX, panY });
}

/**
 * 构造调用服务命令所需的参数对象（供 production.js 的 invoke 使用）。
 * 不会修改状态。
 */
export function commitRequest(state, name) {
  return {
    assetId: state.assetId,
    expectedRevision: state.revision,
    name: name || state.displayName,
    document: state.document,
    viewState: state.viewState,
  };
}

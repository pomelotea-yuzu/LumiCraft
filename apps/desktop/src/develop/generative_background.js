// V4-24/1.3 · 图层「生成背景」入口纯逻辑：核对主体内容层、可用主体覆盖、锁层、
// 已有背景与剪贴插入位置，并组装纯文字草稿请求与摘要。只读当前文档树，不联网。

export const GENERATIVE_BACKGROUND_ERROR_HINTS = {
  background_subject: "请先选中可作为主体的内容层（照片、纯色或组）。",
  subject_locked: "主体层或其父组已锁定：请先解锁后再生成背景。",
  background_subject_mask: "无可用主体覆盖：请先点「识别主体」或为该层建立主体蒙版。",
  background_locked: "已有背景层已锁定：请先解锁已有背景后再替换。",
  background_relation: "已有背景与主体的层关系不合法：请先整理图层顺序。",
  background_relation_invalid: "已有背景与主体的层关系不合法：请先整理图层顺序。",
  match_locked: "主体下的光色匹配调整已锁定：请先解锁后再生成背景。",
  description_required: "生成背景需要填写背景描述。",
  description_too_long: "描述过长，请精简文字后再试。",
  description_characters: "描述包含不支持的字符，请改用普通文字。",
  disabled: "外部服务已停用：请前往设置 → 生成式处理启用后再试。",
  credential_missing: "未配置 API 密钥：请前往设置 → 生成式处理配置。",
  credential_unavailable: "无法读取系统钥匙串中的密钥：请前往设置检查。",
  credential_store_unavailable: "系统钥匙串不可用：请前往设置检查。",
};

function nodeKind(node) {
  const k = node?.content?.kind ?? node?.kind;
  if (typeof k === "string") return k.toLowerCase();
  if (k && typeof k === "object") {
    for (const name of ["Photo", "Solid", "Group", "Adjustment", "Repair", "Root"]) {
      if (Object.prototype.hasOwnProperty.call(k, name)) return name.toLowerCase();
    }
  }
  return "";
}

export function isContentLayer(node) {
  const kind = nodeKind(node);
  return kind === "photo" || kind === "solid" || kind === "group";
}

function findPath(node, id, trail = []) {
  if (!node) return null;
  const next = [...trail, node];
  if (node.id === id) return next;
  for (const child of node.children ?? []) {
    const found = findPath(child, id, next);
    if (found) return found;
  }
  return null;
}

function nodeName(node) {
  return node?.name || `#${node?.id ?? "?"}`;
}

function hasSubjectCoverage(node) {
  const mask = node?.mask;
  return Boolean(
    mask && mask.enabled !== false
      && String(mask.object_id ?? "") !== ""
      && String(mask.content_id ?? "") !== "",
  );
}

/**
 * 选中节点 → 生成背景可用性与位置说明。
 * `ok: false` 时 `code` 与 `hint` 指出阻塞原因（不调用服务、不外发）。
 */
export function backgroundEntryState(tree, nodeId) {
  const base = {
    ok: false,
    code: "background_subject",
    hint: GENERATIVE_BACKGROUND_ERROR_HINTS.background_subject,
    subjectName: "",
    replacesExisting: false,
    locationText: "",
  };
  if (!tree?.root || nodeId == null) return base;
  const path = findPath(tree.root, nodeId);
  if (!path || path.length < 2) return base;
  const node = path[path.length - 1];
  if (!isContentLayer(node)) return base;
  const subjectName = nodeName(node);
  if (path.some((item) => item.locked)) {
    return {
      ...base,
      code: "subject_locked",
      hint: GENERATIVE_BACKGROUND_ERROR_HINTS.subject_locked,
      subjectName,
    };
  }
  if (!hasSubjectCoverage(node)) {
    return {
      ...base,
      code: "background_subject_mask",
      hint: GENERATIVE_BACKGROUND_ERROR_HINTS.background_subject_mask,
      subjectName,
    };
  }
  const parent = path[path.length - 2];
  const siblings = parent.children ?? [];
  const existing = siblings.find((item) => item.id !== node.id && item.background_for === node.id);
  let replacesExisting = false;
  let locationText = `新背景将插入到「${subjectName}」正下方`;
  if (existing) {
    if (existing.locked) {
      return {
        ...base,
        code: "background_locked",
        hint: GENERATIVE_BACKGROUND_ERROR_HINTS.background_locked,
        subjectName,
        replacesExisting: true,
      };
    }
    replacesExisting = true;
    locationText = `将替换现有背景层「${nodeName(existing)}」；新背景仍位于「${subjectName}」下方`;
  } else {
    // 与 plan_background_tree 同口径：沿主体剪贴链找到链首，新背景插到该链首之前。
    let anchor = node;
    const seen = new Set();
    while (anchor?.clip_to != null) {
      if (seen.has(anchor.id)) break;
      seen.add(anchor.id);
      const clipPath = findPath(tree.root, anchor.clip_to);
      if (!clipPath || clipPath.length < 2) break;
      anchor = clipPath[clipPath.length - 1];
    }
    if (anchor && anchor.id !== node.id) {
      locationText = `沿用剪贴顺序：新背景将置于「${nodeName(anchor)}」之前（${subjectName} 下方）`;
    }
  }
  return {
    ok: true,
    code: "ready",
    hint: locationText,
    subjectName,
    replacesExisting,
    locationText,
  };
}

/** 组装 `prod_generative_draft_prepare` 请求（纯文字背景，不发送图像或蒙版）。 */
export function buildBackgroundRequest({ subjectNodeId, description } = {}) {
  const text = String(description ?? "").trim();
  if (!text) {
    return { error: GENERATIVE_BACKGROUND_ERROR_HINTS.description_required };
  }
  if (subjectNodeId == null) {
    return { error: GENERATIVE_BACKGROUND_ERROR_HINTS.background_subject };
  }
  return {
    req: {
      operation: "background",
      description: text,
      subjectNodeId: Number(subjectNodeId),
    },
  };
}

export function backgroundErrorHint(error) {
  const text = String(error?.message ?? error ?? "").trim();
  if (!text) return "准备生成背景失败，请重试。";
  const tagged = /service\.generative\.([a-z_]+)/.exec(text);
  if (tagged && GENERATIVE_BACKGROUND_ERROR_HINTS[tagged[1]]) {
    return GENERATIVE_BACKGROUND_ERROR_HINTS[tagged[1]];
  }
  const plain = /^[a-z_]+$/.test(text) ? text : "";
  if (plain && GENERATIVE_BACKGROUND_ERROR_HINTS[plain]) {
    return GENERATIVE_BACKGROUND_ERROR_HINTS[plain];
  }
  return text;
}

/** 已准备草稿摘要：强调纯文字包与输出规格（实际发送文字单独显示）。 */
export function backgroundDraftSummary(view) {
  if (!view) return "";
  const send = view.send ?? {};
  const kind = send.requestKind === "text_only"
    ? "纯文字请求（不发送照片、蒙版或 EXIF）"
    : `请求类型 ${send.requestKind ?? "未知"}`;
  const size = send.size ? ` · 输出 ${send.size}` : "";
  return `${kind}${size}`;
}

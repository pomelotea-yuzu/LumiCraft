// V4-04/2.1 · 正式选片照片卡片组件（严格 TS）。
// 上方照片区（当前/焦点/收藏/勾选/选片标记），下方独立信息栏（文件名、完整扩展名与选片状态）。
// 文件名按实际可用宽度与字体测量保留尽可能多的开头，按字素截断主名并始终保留完整扩展名。

import type { FlagCode } from "./contracts.js";

export interface FileNameParts {
  main: string;
  ext: string;
}

/** 拆分主名与完整扩展名（保留原始大小写与点号；无扩展名时 ext 为空）。 */
export function splitFileName(name: string): FileNameParts {
  const dot = name.lastIndexOf(".");
  if (dot > 0 && dot < name.length - 1) {
    return { main: name.slice(0, dot), ext: name.slice(dot) };
  }
  return { main: name, ext: "" };
}

let segmenter: { segment(input: string): Iterable<{ segment: string }> } | null = null;
try {
  const Ctor = (Intl as unknown as {
    Segmenter?: new (locales?: string, options?: { granularity: "grapheme" }) => {
      segment(input: string): Iterable<{ segment: string }>;
    };
  }).Segmenter;
  if (Ctor) segmenter = new Ctor(undefined, { granularity: "grapheme" });
} catch {
  segmenter = null;
}

/** 按字素切分（组合字符与 emoji 不被截断在中间）。 */
export function graphemes(text: string): string[] {
  if (!segmenter) return Array.from(text);
  return Array.from(segmenter.segment(text), (part) => part.segment);
}

export interface TruncatedName extends FileNameParts {
  text: string;
  truncated: boolean;
}

/**
 * 按可用宽度截断文件名：
 * - 放得下：原样呈现（主名 + 完整扩展名）；
 * - 有扩展名放不下：保留尽可能多的主名开头 + "…" + 完整扩展名；极窄时只露 "…" + 扩展名；
 * - 无扩展名：常规单行截短（开头 + "…"）。
 */
export function truncateFileName(
  name: string,
  availableWidth: number,
  measure: (text: string) => number,
): TruncatedName {
  const { main, ext } = splitFileName(name);
  if (availableWidth <= 0 || measure(name) <= availableWidth) {
    return { main, ext, text: name, truncated: false };
  }
  const ellipsis = "…";
  const mainGraphemes = graphemes(main);
  const fit = (budget: number, maxCount: number): string => {
    let best = "";
    let lo = 0;
    let hi = Math.max(0, maxCount);
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const candidate = mainGraphemes.slice(0, mid).join("") + ellipsis;
      if (measure(candidate) <= budget) {
        best = candidate;
        lo = mid + 1;
      } else {
        hi = mid - 1;
      }
    }
    return best || ellipsis;
  };
  if (ext) {
    // 预留完整扩展名的最小显示空间。
    const budget = availableWidth - measure(ext);
    const prefix = fit(budget, Math.max(0, mainGraphemes.length - 1));
    return { main: prefix, ext, text: prefix + ext, truncated: true };
  }
  const prefix = fit(availableWidth, Math.max(0, mainGraphemes.length - 1));
  return { main: prefix, ext: "", text: prefix, truncated: true };
}

export interface PhotoCardModel {
  photoId: string;
  name: string;
  failed: boolean;
  failReason?: string | null;
  thumbUrl: string | null;
  thumbPlaceholder: string;
  /** 临时读失败时占位可点击重试。 */
  thumbRetry?: boolean;
  isCurrent: boolean;
  editingLabel: string;
  starred: boolean;
  checked: boolean;
  flag: FlagCode;
  markLabel: string;
  selectPair: boolean;
  pairMembers: string[];
  /** 已确认配对（含双侧时显示 RAW + JPEG 标注与展开/收起）；单侧在场为 null。 */
  pair: { rawId: string; jpegId: string; collapsed: boolean } | null;
  jpegName: string | null;
  /** 待确认候选提示（确认前不共享标记）。 */
  suggested: { rawId: string; jpegId: string; otherName: string } | null;
  /** 照片带合并项明确换侧入口（切到配对另一侧继续修图）。 */
  sideSwitch?: { photoId: string; label: string } | null;
  explicitSide: boolean;
  compareSide: "L" | "R" | null;
}

export interface PhotoCardHandlers {
  onMark?: (photoId: string) => void;
  onRetryOpen?: (photoId: string) => void;
  onChooseJpeg?: (photoId: string) => void;
  onPairConfirm?: (rawId: string, jpegId: string) => void;
  onPairToggle?: (anchorId: string, open: boolean) => void;
  onChooseSide?: (photoId: string) => void;
  measure?: (text: string, font: string) => number;
  readFont?: (el: HTMLElement) => string;
  readWidth?: (el: HTMLElement) => number;
}

export interface PhotoCardHandle {
  el: HTMLElement;
  refitName(): void;
  update(next: PhotoCardModel): void;
  setThumb(url: string | null, placeholder?: string, retry?: boolean): void;
}

/** 把工作区/解码错误码收成卡片上可读的简短原因。 */
export function failureReasonText(code?: string | null): string {
  const raw = String(code ?? "");
  if (!raw) return "无法读取原片";
  if (/raw_decode_failed/i.test(raw)) return "RAW 解码失败";
  if (/io\.decode\.|corrupt/i.test(raw)) return "原片解码失败";
  if (/not_found|notfound|missing/i.test(raw)) return "找不到原片";
  if (/permission|denied/i.test(raw)) return "无权读取原片";
  if (/^io\./.test(raw)) return "原片读取失败";
  if (/^service\.fault\.workspace/.test(raw)) return "工作区核对失败";
  return raw;
}

function defaultMeasure(text: string): number {
  return text.length * 8;
}

export function createPhotoCard(
  doc: Document,
  initial: PhotoCardModel,
  handlers: PhotoCardHandlers = {},
): PhotoCardHandle {
  let model = initial;

  const card = doc.createElement("div");
  card.className = "photo-card";
  card.setAttribute("role", "listitem");

  const media = doc.createElement("div");
  media.className = "photo-card-media";

  const open = doc.createElement("button");
  open.type = "button";
  open.className = "photo-open";
  open.dataset.openPhoto = model.photoId;

  const box = doc.createElement("div");
  box.className = "thumb-box";
  open.append(box);

  const currentBadge = doc.createElement("span");
  currentBadge.className = "card-current-badge";

  const star = doc.createElement("button");
  star.type = "button";
  star.className = "photo-star";
  star.dataset.starPhoto = model.photoId;

  const check = doc.createElement("input");
  check.type = "checkbox";
  check.className = "photo-select";
  check.dataset.selectPhoto = model.photoId;

  const markBtn = doc.createElement("button");
  markBtn.type = "button";
  markBtn.className = "photo-mark";
  markBtn.dataset.markPhoto = model.photoId;
  markBtn.addEventListener("click", (event) => {
    event.stopPropagation?.();
    handlers.onMark?.(model.photoId);
  });

  media.append(open, currentBadge, star, check, markBtn);

  const info = doc.createElement("div");
  info.className = "photo-card-info";

  const nameEl = doc.createElement("span");
  nameEl.className = "photo-name";
  const mainEl = doc.createElement("span");
  mainEl.className = "photo-name-main";
  const extEl = doc.createElement("span");
  extEl.className = "photo-name-ext";
  nameEl.append(mainEl, extEl);

  const markState = doc.createElement("span");
  markState.className = "photo-mark-state";

  const pairFlag = doc.createElement("span");
  pairFlag.className = "pair-flag";
  pairFlag.textContent = "RAW + JPEG";
  pairFlag.setAttribute("aria-label", "已确认配对：同一拍摄的 RAW 与 JPEG");

  const suggest = doc.createElement("span");
  suggest.className = "pair-suggest";

  const failNote = doc.createElement("span");
  failNote.className = "photo-fail-note";
  const failText = doc.createElement("span");
  failText.className = "photo-fail-text";
  const failRetry = doc.createElement("button");
  failRetry.type = "button";
  failRetry.className = "photo-fail-retry";
  failRetry.textContent = "重试";
  failRetry.addEventListener("click", (event) => {
    event.stopPropagation?.();
    handlers.onRetryOpen?.(model.photoId);
  });
  failNote.append(failText, failRetry);

  info.append(nameEl, markState, pairFlag, suggest, failNote);

  const actions = doc.createElement("div");
  actions.className = "photo-card-actions";

  const jpegBtn = doc.createElement("button");
  jpegBtn.type = "button";
  jpegBtn.className = "pair-choose-jpeg";
  jpegBtn.textContent = "修 JPEG";
  jpegBtn.addEventListener("click", (event) => {
    event.stopPropagation?.();
    if (model.pair) handlers.onChooseJpeg?.(model.pair.jpegId);
  });
  actions.append(jpegBtn);

  const confirmBtn = doc.createElement("button");
  confirmBtn.type = "button";
  confirmBtn.className = "pair-confirm";
  confirmBtn.textContent = "确认配对";
  confirmBtn.addEventListener("click", (event) => {
    event.stopPropagation?.();
    if (model.suggested) handlers.onPairConfirm?.(model.suggested.rawId, model.suggested.jpegId);
  });
  actions.append(confirmBtn);

  const sideBtn = doc.createElement("button");
  sideBtn.type = "button";
  sideBtn.className = "photo-side-switch";
  sideBtn.addEventListener("click", (event) => {
    event.stopPropagation?.();
    if (model.sideSwitch) handlers.onChooseSide?.(model.sideSwitch.photoId);
  });
  actions.append(sideBtn);

  const foldBtn = doc.createElement("button");
  foldBtn.type = "button";
  foldBtn.className = "pair-toggle";
  foldBtn.addEventListener("click", (event) => {
    event.stopPropagation?.();
    if (model.pair) handlers.onPairToggle?.(model.pair.rawId, model.pair.collapsed);
  });
  actions.append(foldBtn);

  card.append(media, info, actions);

  card.addEventListener("focusin", () => { card.dataset.focus = "1"; });
  card.addEventListener("focusout", () => { delete card.dataset.focus; });

  function renderThumb(): void {
    box.replaceChildren();
    if (model.thumbUrl) {
      const image = doc.createElement("img");
      image.decoding = "sync";
      image.src = model.thumbUrl;
      image.alt = "";
      // 提前解码，避免滚入视野时才解码导致卡片先白一下再出图。
      try {
        void image.decode?.()?.catch?.(() => {});
      } catch {
        // 无 decode 或解码失败时按普通图片加载。
      }
      box.append(image);
    } else {
      const placeholder = doc.createElement("span");
      placeholder.className = "thumb-placeholder";
      placeholder.textContent = model.failed ? "打不开" : model.thumbPlaceholder;
      if (model.failed) {
        placeholder.title = model.failReason ? `技术信息：${model.failReason}` : "";
      } else if (model.thumbRetry) {
        placeholder.dataset.thumbRetry = model.photoId;
        placeholder.setAttribute("role", "button");
        placeholder.setAttribute("aria-label", `${model.name}：缩略图读取失败，点击重试`);
      }
      box.append(placeholder);
    }
  }

  function refitName(): void {
    nameEl.title = model.name;
    nameEl.dataset.fullName = model.name;
    open.title = model.name;
    const width = handlers.readWidth ? handlers.readWidth(nameEl) : 0;
    if (!width || width <= 0) {
      const parts = splitFileName(model.name);
      mainEl.textContent = parts.main;
      extEl.textContent = parts.ext;
      return;
    }
    const font = handlers.readFont?.(nameEl) ?? "12px sans-serif";
    const measure = (text: string): number => (handlers.measure ? handlers.measure(text, font) : defaultMeasure(text));
    const fitted = truncateFileName(model.name, width, measure);
    mainEl.textContent = fitted.main;
    extEl.textContent = fitted.ext;
  }

  function update(next: PhotoCardModel): void {
    const nameChanged = next.name !== model.name;
    const thumbChanged = next.thumbUrl !== model.thumbUrl
      || next.thumbPlaceholder !== model.thumbPlaceholder
      || Boolean(next.thumbRetry) !== Boolean(model.thumbRetry)
      || Boolean(next.failed) !== Boolean(model.failed)
      || (next.failReason ?? null) !== (model.failReason ?? null);
    model = next;

    card.dataset.photoCard = model.photoId;
    card.dataset.current = model.isCurrent ? "1" : "0";
    card.dataset.selected = model.checked ? "1" : "0";
    card.dataset.starred = model.starred ? "1" : "0";
    card.dataset.failed = model.failed ? "1" : "0";
    card.dataset.flag = String(model.flag);
    if (model.compareSide) card.dataset.compareSide = model.compareSide;
    else delete card.dataset.compareSide;

    open.dataset.openPhoto = model.photoId;
    const failReason = failureReasonText(model.failReason);
    open.setAttribute(
      "aria-label",
      `打开 ${model.name}${model.isCurrent ? "（当前）" : ""}${model.failed ? `（打不开：${failReason}）` : ""}`,
    );
    if (model.isCurrent) open.setAttribute("aria-current", "true");
    else open.removeAttribute("aria-current");

    currentBadge.textContent = model.editingLabel;
    currentBadge.hidden = !model.isCurrent;

    star.dataset.starPhoto = model.photoId;
    star.textContent = model.starred ? "★" : "☆";
    star.setAttribute("aria-pressed", model.starred ? "true" : "false");
    star.setAttribute("aria-label", `${model.starred ? "取消星标" : "收藏"} ${model.name}`);

    check.checked = model.checked;
    check.dataset.selectPhoto = model.photoId;
    if (model.selectPair) {
      check.dataset.selectPair = "1";
      check.dataset.pairMembers = model.pairMembers.join(",");
    } else {
      delete check.dataset.selectPair;
      delete check.dataset.pairMembers;
    }
    check.setAttribute("aria-label", `批量勾选 ${model.name}`);
    check.dataset.checked = model.checked ? "1" : "0";

    // 统一状态文案：去掉每张卡重复的「选片：」前缀；网格由右下角胶囊承载，照片带保留信息行状态。
    markState.textContent = model.markLabel;
    markState.dataset.flag = String(model.flag);
    markState.setAttribute("aria-label", `选片标记：${model.markLabel}`);

    markBtn.dataset.markPhoto = model.photoId;
    markBtn.dataset.flag = String(model.flag);
    markBtn.textContent = model.markLabel;
    markBtn.title = `点击切换选片标记（当前 ${model.markLabel}）`;
    markBtn.setAttribute("aria-label", `切换选片标记（${model.name}）：当前 ${model.markLabel}`);

    failNote.hidden = !model.failed;
    if (model.failed) {
      failText.textContent = failReason;
      failNote.title = model.failReason ? `技术信息：${model.failReason}` : "";
      failRetry.dataset.retryOpen = model.photoId;
      failRetry.setAttribute("aria-label", `重试打开 ${model.name}`);
    }

    const showPairFlag = Boolean(model.pair && model.pair.collapsed);
    pairFlag.hidden = !showPairFlag;

    const showJpeg = Boolean(model.pair && model.pair.collapsed);
    jpegBtn.hidden = !showJpeg;
    if (model.pair) {
      jpegBtn.dataset.chooseJpeg = model.pair.jpegId;
      jpegBtn.setAttribute("aria-label", `单独修同组的 JPEG（${model.jpegName ?? "JPEG"}）`);
    }

    const showSuggest = Boolean(model.suggested);
    suggest.hidden = !showSuggest;
    if (model.suggested) {
      suggest.dataset.pairSuggest = `${model.suggested.rawId}|${model.suggested.jpegId}`;
      suggest.textContent = `可能同拍：${model.suggested.otherName}`;
      confirmBtn.dataset.confirmPair = `${model.suggested.rawId}|${model.suggested.jpegId}`;
      confirmBtn.setAttribute("aria-label", `核对并确认与 ${model.suggested.otherName} 共享标记`);
    }
    confirmBtn.hidden = !showSuggest;

    const showSide = Boolean(model.sideSwitch);
    sideBtn.hidden = !showSide;
    if (model.sideSwitch) {
      sideBtn.dataset.chooseSide = model.sideSwitch.photoId;
      sideBtn.textContent = model.sideSwitch.label;
      sideBtn.setAttribute("aria-label", `${model.sideSwitch.label}（${model.name}）`);
    }

    const showFold = Boolean(model.pair);
    foldBtn.hidden = !showFold;
    if (model.pair) {
      foldBtn.dataset.pairToggle = model.pair.rawId;
      foldBtn.textContent = model.pair.collapsed ? "展开配对" : "收起配对";
      foldBtn.setAttribute("aria-pressed", model.pair.collapsed ? "false" : "true");
      foldBtn.setAttribute("aria-label", `${model.pair.collapsed ? "展开" : "收起"}配对（${model.name}）`);
    }
    actions.hidden = !(showJpeg || showSuggest || showSide || showFold);

    if (thumbChanged) renderThumb();
    if (nameChanged || !mainEl.textContent) refitName();
    else {
      nameEl.title = model.name;
      nameEl.dataset.fullName = model.name;
    }
  }

  function setThumb(url: string | null, placeholder?: string, retry?: boolean): void {
    model = {
      ...model,
      thumbUrl: url,
      thumbPlaceholder: placeholder ?? model.thumbPlaceholder,
      thumbRetry: retry ?? model.thumbRetry ?? false,
    };
    renderThumb();
  }

  update(initial);
  renderThumb();
  return { el: card, refitName, update, setThumb };
}

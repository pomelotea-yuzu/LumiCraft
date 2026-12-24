// V4-09/1.2-2.5 · 组图创建确认与编排视图（严格 TS DOM 层）。
// 只负责渲染与交互转回调：成员小图、全组序号、版本名、单格状态、小屏排列、取景检查、
// 拖动插入与键盘换序、候选选择、版本清单、重连、删除确认、未保存离场与下游核对清单。

import type {
  LayoutHandoffPlanReceipt,
  LayoutHandoffRowWire,
  MemberVersionWire,
  SetListWire,
} from "./photo_set_contracts.js";
import type { SetState } from "./photo_set_state.js";
import type { PreviewMetaWire, PreviewState } from "./photo_set_preview_loader.js";
import {
  currentPageMembers,
  gridShape,
  pageCount,
  pageSize,
  previewCenterMovable,
  clampPreviewCenter,
  squareObjectPosition,
  type DraftMember,
  type PreviewCenter,
  type PreviewMode,
} from "./photo_set_state.js";

export interface CreatePreviewItem {
  key: string;
  photoId: string;
  name: string;
  side: string;
  sides: Array<{ photoId: string; name: string; side: string; hidden?: boolean }>;
  hidden: boolean;
  failed: boolean;
  reason: string | null;
}

export interface CreateRenderModel {
  scope: "selected" | "starred";
  items: CreatePreviewItem[];
  count: number;
  hiddenCount: number;
  hiddenNote: string;
  emptyReason: string | null;
  selectedCount: number;
  starredCount: number;
  choices: Record<string, string>;
  workspaceId: string | null;
  note?: string;
  busy?: boolean;
}

export interface CandidateOption {
  key: string;
  source: "workspace" | "external";
  photoId?: string;
  refId?: string;
  path?: string;
  sha256?: string;
  relPath?: string | null;
  name: string;
  side: string;
}

export interface CandidateDialogState {
  mode: "add" | "replace";
  memberId: string | null;
  title: string;
  options: CandidateOption[];
}

export interface InspectModel {
  memberId: string;
  memberName: string;
  variantLabel: string;
  originalMode: boolean;
  center: PreviewCenter | null;
  note: string;
}

export interface VersionsModel {
  memberId: string;
  memberName: string;
  variantId: string;
  verified: boolean;
  reason: string | null;
  variants: MemberVersionWire[];
  loading: boolean;
  note?: string;
}

export interface PhotoSetEditModel {
  state: SetState;
  previewStates: Record<string, PreviewState>;
  inspect: InspectModel | null;
  inspectState: PreviewState | null;
  inspectMeta: PreviewMetaWire | null;
  versions: VersionsModel | null;
  candidate?: CandidateDialogState | null;
  layoutPlan?: LayoutHandoffPlanReceipt | null;
  deleteOpen: boolean;
  leaveOpen: boolean;
  originalChoice: boolean;
  conflict: boolean;
  dirty: boolean;
  busy: boolean;
  note: string;
}

export interface PhotoSetViewDeps {
  document: Document;
  window: Window | null;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  openTopLayer: (dialog: HTMLElement, initial: HTMLElement | null, onCancel?: () => void) => void;
  closeTopLayer: (dialog: HTMLElement) => void;
  onCreateScope: (scope: "selected" | "starred") => void;
  onCreateChooseSide: (key: string, photoId: string) => void;
  onCreate: (name: string) => void;
  onOpenSet: (setId: string) => void;
  onCloseList: () => void;
  onNameChange: (name: string) => void;
  onPreviewMode: (mode: PreviewMode) => void;
  onPageStep: (delta: number) => void;
  onPageLayout: (op: { perPage?: number; cycleAspect?: boolean }) => void;
  onSelectMember: (memberId: string) => void;
  onOpenInspect: (memberId: string) => void;
  onInspectOriginal: (original: boolean) => void;
  onInspectCenter: (center: PreviewCenter | null) => void;
  onInspectReset: () => void;
  onInspectCancel: () => void;
  onInspectClose: () => void;
  onMoveMember: (from: number, to: number) => void;
  onMoveBy: (memberId: string, delta: number) => void;
  onMovePage: (memberId: string, direction: -1 | 1) => void;
  onMoveEdge: (memberId: string, edge: "start" | "end") => void;
  onRemoveMember: (memberId: string) => void;
  onOpenVersions: (memberId: string) => void;
  onChooseVariant: (memberId: string, variantId: string, meta: { name: string; token: string }) => void;
  onCloseVersions: () => void;
  onOpenCandidate: (mode: "add" | "replace", memberId?: string) => void;
  onCandidateCancel: () => void;
  onCandidateConfirm: (selected: CandidateOption[], context: { mode: "add" | "replace"; memberId: string | null }) => void;
  onPickExternalFiles: () => void;
  onSave: () => void;
  onSync: () => void;
  onExport: () => void;
  onLayout: () => void;
  onEditMember: (memberId: string) => void;
  onRelinkMember: (memberId: string) => void;
  onDeleteRequest: () => void;
  onDeleteConfirm: () => void;
  onDeleteCancel: () => void;
  onCloseEdit: () => void;
  onLeaveChoice: (choice: "save" | "discard" | "stay") => void;
  onRetryPreview: (key: string) => void;
  onLayoutConfirm: (rows: LayoutHandoffRowWire[]) => void;
  onLayoutCancel: () => void;
  onReloadConflict: () => void;
  onOriginalChoice: (choice: "fromOriginal" | "versions" | "cancel") => void;
}

function el<T extends HTMLElement>(doc: Document, id: string): T | null {
  return doc.getElementById(id) as T | null;
}

function makeButton(doc: Document, text: string, className = ""): HTMLButtonElement {
  const button = doc.createElement("button");
  button.type = "button";
  button.textContent = text;
  if (className) button.className = className;
  return button;
}

function statusKind(state: PreviewState | undefined): { text: string; kind: string } {
  if (!state || state.status === "idle") return { text: "待加载", kind: "idle" };
  if (state.status === "loading") return { text: "加载中…", kind: "loading" };
  if (state.status === "ready") {
    if (state.meta.rawEmbedded) return { text: "RAW 内嵌参考 · 非指定版本", kind: "embedded" };
    if (state.meta.source === "saved_version") return { text: `已保存版本 r${state.meta.revision}`, kind: "ready" };
    if (state.meta.source === "baseline") return { text: "画面就绪", kind: "ready" };
    return { text: "预览就绪", kind: "ready" };
  }
  if (state.status === "temporary") return { text: state.label, kind: "temporary" };
  if (state.status === "stale") return { text: state.label, kind: "stale" };
  return { text: state.label, kind: "missing" };
}

function dropSlotForIndex(from: number, slot: number): number {
  return from < slot ? slot - 1 : slot;
}

export function createPhotoSetView(deps: PhotoSetViewDeps) {
  const { document: doc, invoke } = deps;
  const listDialog = el<HTMLElement>(doc, "photo-set-dialog");
  const editDialog = el<HTMLElement>(doc, "photo-set-edit-dialog");
  const grid = el<HTMLElement>(doc, "photo-set-grid");
  const actions = el<HTMLElement>(doc, "photo-set-actions");

  let candidateState: CandidateDialogState | null = null;
  const candidateSelected = new Set<string>();
  let candidateExternal: CandidateOption[] = [];
  let createThumbCache = new Map<string, { url?: string; state: "loading" | "ready" | "missing" }>();
  const createThumbEpoch = { value: 0 };
  let layoutRowSelection = new Set<string>();
  let layoutPlan: LayoutHandoffPlanReceipt | null = null;
  let dragState: { memberId: string; from: number } | null = null;
  let lastEdit: PhotoSetEditModel | null = null;
  let inspectMeta: PreviewMetaWire | null = null;
  let inspectModel: InspectModel | null = null;
  let inspectState: PreviewState | null = null;
  let closeListHandler: (() => void) | null = null;
  let closeEditHandler: (() => void) | null = null;
  let activeName = "";

  function openDialog(dialog: HTMLElement | null, initial: HTMLElement | null, onCancel: () => void) {
    if (!dialog) return;
    dialog.hidden = false;
    deps.openTopLayer(dialog, initial, onCancel);
  }
  function closeDialog(dialog: HTMLElement | null, onCancel?: () => void) {
    if (!dialog) return;
    dialog.hidden = true;
    deps.closeTopLayer(dialog);
    onCancel?.();
  }
  function releaseImageSources(root: ParentNode | null) {
    if (!root) return;
    for (const img of Array.from(root.querySelectorAll<HTMLImageElement>("img"))) {
      img.removeAttribute("src");
    }
  }
  function clearMediaRoot(root: HTMLElement | null) {
    if (!root) return;
    releaseImageSources(root);
    root.replaceChildren();
  }

  // ---- 创建与列表 ----

  function releaseCreateThumbs() {
    createThumbEpoch.value += 1;
    for (const entry of createThumbCache.values()) {
      if (entry.url) URL.revokeObjectURL(entry.url);
    }
    createThumbCache = new Map();
    clearMediaRoot(el<HTMLElement>(doc, "photo-set-create-preview"));
  }

  function loadCreateThumb(workspaceId: string | null, photoId: string, img: HTMLImageElement) {
    if (!workspaceId) return;
    const cached = createThumbCache.get(photoId);
    if (cached?.state === "ready" && cached.url) {
      img.src = cached.url;
      img.hidden = false;
      return;
    }
    if (cached) return;
    createThumbCache.set(photoId, { state: "loading" });
    const epoch = createThumbEpoch.value;
    void Promise.resolve()
      .then(() => invoke("prod_workspace_thumbnail", { workspaceId, photoId }))
      .then((reply) => {
        if (epoch !== createThumbEpoch.value) return;
        const bytes = reply instanceof Uint8Array ? reply : new Uint8Array(reply as ArrayBuffer);
        if (!bytes.length) throw new Error("empty");
        const buffer = new ArrayBuffer(bytes.byteLength);
        new Uint8Array(buffer).set(bytes);
        const url = URL.createObjectURL(new Blob([buffer], { type: "image/png" }));
        createThumbCache.set(photoId, { url, state: "ready" });
        if (img.isConnected) {
          img.src = url;
          img.hidden = false;
        }
      })
      .catch(() => {
        if (epoch === createThumbEpoch.value) createThumbCache.set(photoId, { state: "missing" });
      });
  }

  function renderCreate(model: CreateRenderModel) {
    if (!listDialog) return;
    const scopeSel = el<HTMLButtonElement>(doc, "photo-set-scope-selected");
    const scopeStar = el<HTMLButtonElement>(doc, "photo-set-scope-starred");
    scopeSel?.setAttribute("aria-pressed", model.scope === "selected" ? "true" : "false");
    scopeStar?.setAttribute("aria-pressed", model.scope === "starred" ? "true" : "false");
    const selCount = el<HTMLElement>(doc, "photo-set-selected-count");
    const starCount = el<HTMLElement>(doc, "photo-set-starred-count");
    if (selCount) selCount.textContent = String(model.selectedCount);
    if (starCount) starCount.textContent = String(model.starredCount);
    const preview = el<HTMLElement>(doc, "photo-set-create-preview");
    const countEl = el<HTMLElement>(doc, "photo-set-create-count");
    const createBtn = el<HTMLButtonElement>(doc, "photo-set-create");
    if (preview) {
      clearMediaRoot(preview);
      for (const [index, item] of model.items.entries()) {
        const row = doc.createElement("div");
        row.className = "ps-create-item";
        row.setAttribute("role", "listitem");
        row.dataset.photoId = item.photoId;
        row.dataset.key = item.key;
        const thumb = doc.createElement("div");
        thumb.className = "ps-create-thumb";
        const placeholder = doc.createElement("span");
        placeholder.className = "thumb-placeholder";
        placeholder.textContent = item.failed ? "不可用" : "…";
        const img = doc.createElement("img");
        img.alt = `${item.name} 小图`;
        img.hidden = true;
        thumb.append(placeholder, img);
        loadCreateThumb(model.workspaceId, item.photoId, img);
        const ord = doc.createElement("span");
        ord.className = "ps-card-ord";
        ord.textContent = String(index + 1);
        const name = doc.createElement("span");
        name.className = "ps-name";
        name.textContent = item.name;
        name.title = item.name;
        const meta = doc.createElement("span");
        meta.className = "ps-meta";
        const side = doc.createElement("span");
        side.textContent = item.side;
        meta.append(side);
        if (item.hidden) {
          const hidden = doc.createElement("span");
          hidden.className = "ps-hidden-tag";
          hidden.textContent = "当前筛选隐藏";
          meta.append(hidden);
        }
        if (item.reason) {
          const reason = doc.createElement("span");
          reason.textContent = item.reason;
          meta.append(reason);
        }
        row.append(thumb, ord, name, meta);
        if (item.sides.length > 1) {
          const picker = doc.createElement("div");
          picker.className = "ps-side-picker";
          picker.setAttribute("role", "group");
          picker.setAttribute("aria-label", `${item.name} 取用侧`);
          for (const sideOption of item.sides) {
            const btn = makeButton(doc, sideOption.side);
            const active = model.choices[item.key] === sideOption.photoId
              || (model.choices[item.key] === undefined && sideOption.photoId === item.photoId);
            btn.setAttribute("aria-pressed", active ? "true" : "false");
            btn.title = `${sideOption.name}${sideOption.hidden ? "（当前筛选隐藏）" : ""}`;
            btn.addEventListener("click", () => deps.onCreateChooseSide(item.key, sideOption.photoId));
            picker.append(btn);
          }
          row.append(picker);
        }
        preview.append(row);
      }
    }
    if (countEl) {
      const scopeLabel = model.scope === "selected" ? "勾选" : "精选";
      if (model.emptyReason) {
        countEl.textContent = model.emptyReason;
      } else {
        const parts = [`将创建 ${model.count} 张组图（来源：${scopeLabel}）`];
        if (model.hiddenNote) parts.push(model.hiddenNote);
        countEl.textContent = parts.join(" · ");
      }
    }
    if (createBtn) createBtn.disabled = model.count === 0 || Boolean(model.busy);
    if (model.note !== undefined) setListNote(model.note);
  }

  function renderList(rows: SetListWire[]) {
    const list = el<HTMLElement>(doc, "photo-set-list");
    if (!list) return;
    list.replaceChildren();
    if (!rows.length) {
      const empty = doc.createElement("p");
      empty.className = "dlg-note";
      empty.textContent = "还没有命名组图。勾选或精选照片后新建。";
      list.append(empty);
      return;
    }
    for (const row of rows) {
      const card = doc.createElement("div");
      card.className = "photo-set-card";
      card.setAttribute("role", "listitem");
      const label = doc.createElement("span");
      label.textContent = `${row.displayName} · ${row.memberCount} 张`;
      card.append(label);
      const open = makeButton(doc, "打开");
      open.setAttribute("aria-label", `打开组图 ${row.displayName}`);
      open.addEventListener("click", () => deps.onOpenSet(row.setId));
      card.append(open);
      list.append(card);
    }
  }

  // ---- 编排视图 ----

  function setEditNameValue(name: string) {
    const input = el<HTMLInputElement>(doc, "photo-set-edit-name");
    if (input && input.value !== name) input.value = name;
  }

  function renderActionBar(model: PhotoSetEditModel, state: SetState) {
    if (!actions) return;
    actions.replaceChildren();
    const active = state.members.find((m) => m.memberId === state.lastMemberId) ?? null;
    if (!active) {
      const hint = doc.createElement("span");
      hint.textContent = state.members.length
        ? "选择一张成员以调整顺序、版本或移出。"
        : "组图为空：移出最后一张后请替换或删除整组。";
      actions.append(hint);
      return;
    }
    const index = state.members.findIndex((m) => m.memberId === active.memberId);
    const total = state.members.length;
    const pages = pageCount(state);
    const activeLabel = doc.createElement("strong");
    activeLabel.textContent = `已选 #${index + 1} ${active.displayName}`;
    actions.append(activeLabel);

    const addAction = (id: string, text: string, title: string, onClick: () => void, disabled = false) => {
      const btn = makeButton(doc, text);
      btn.id = id;
      btn.title = title;
      btn.setAttribute("aria-label", title);
      btn.disabled = disabled;
      btn.addEventListener("click", onClick);
      actions.append(btn);
    };
    const focusBtn = (id: string) => {
      const node = el<HTMLButtonElement>(doc, id);
      if (node && !node.disabled) node.focus({ preventScroll: true });
    };
    addAction("ps-act-up", "上移", `${active.displayName} 上移一位（Alt+↑）`, () => {
      deps.onMoveBy(active.memberId, -1); focusBtn("ps-act-up");
    }, index <= 0);
    addAction("ps-act-down", "下移", `${active.displayName} 下移一位（Alt+↓）`, () => {
      deps.onMoveBy(active.memberId, 1); focusBtn("ps-act-down");
    }, index >= total - 1);
    addAction("ps-act-prev-page", "移到上页末", `${active.displayName} 移到上一页末尾（Alt+PageUp）`, () => {
      deps.onMovePage(active.memberId, -1); focusBtn("ps-act-prev-page");
    }, state.page <= 0 || pages <= 1);
    addAction("ps-act-next-page", "移到下页首", `${active.displayName} 移到下一页开头（Alt+PageDown）`, () => {
      deps.onMovePage(active.memberId, 1); focusBtn("ps-act-next-page");
    }, state.page >= pages - 1 || pages <= 1);
    addAction("ps-act-start", "移到组首", `${active.displayName} 移到组首（Alt+Home）`, () => {
      deps.onMoveEdge(active.memberId, "start"); focusBtn("ps-act-start");
    }, index <= 0);
    addAction("ps-act-end", "移到组尾", `${active.displayName} 移到组尾（Alt+End）`, () => {
      deps.onMoveEdge(active.memberId, "end"); focusBtn("ps-act-end");
    }, index >= total - 1);
    addAction("ps-act-variant", "版本…", `${active.displayName} 选择版本`, () => deps.onOpenVersions(active.memberId));
    addAction("ps-act-replace", "替换…", `替换 ${active.displayName} 的文件`, () => deps.onOpenCandidate("replace", active.memberId));
    addAction("ps-act-remove", "移出", `移出 ${active.displayName}（只改变成员关系）`, () => deps.onRemoveMember(active.memberId));
    if (active.sha256 && !active.candidateRef) {
      addAction("ps-act-relink", "重新定位…", `重新定位 ${active.displayName} 的原片`, () => deps.onRelinkMember(active.memberId));
    }
    addAction("ps-act-edit", "进入精修", `进入 ${active.displayName} 的所选版本精修`, () => deps.onEditMember(active.memberId));
    if (total === 1) {
      const hint = doc.createElement("span");
      hint.className = "dlg-note";
      hint.textContent = "仅剩 1 张：可替换该成员，或使用「删除整组…」。";
      actions.append(hint);
    }
    void model;
  }

  function usesSquareDisplay(state: SetState | null): boolean {
    if (!state) return false;
    if (state.previewMode === "small_square") return true;
    return state.previewMode === "pages" && state.aspectMode === "target";
  }

  function cardThumbElement(state: SetState, member: DraftMember, preview: PreviewState | undefined) {
    const thumb = doc.createElement("div");
    thumb.className = "ps-card-thumb";
    const img = doc.createElement("img");
    img.alt = `${member.displayName} 小图`;
    img.hidden = true;
    if (preview?.status === "ready") {
      img.src = preview.url;
      img.hidden = false;
      const meta = preview.meta;
      const square = usesSquareDisplay(state);
      img.style.objectFit = square ? "cover" : "contain";
      if (square && !meta.rawEmbedded) {
        const pos = squareObjectPosition(member.previewCenter, meta.effectiveWidth, meta.effectiveHeight);
        img.style.objectPosition = `${pos[0]}% ${pos[1]}%`;
      } else {
        img.style.objectPosition = "50% 50%";
      }
    }
    const placeholder = doc.createElement("span");
    placeholder.className = "thumb-placeholder";
    const info = statusKind(preview);
    placeholder.textContent = preview?.status === "ready" ? "" : info.text;
    thumb.append(placeholder, img);
    return { thumb, img, placeholder };
  }

  function renderGrid(model: PhotoSetEditModel) {
    if (!grid) return;
    const state = model.state;
    const members = currentPageMembers(state);
    const shape = gridShape(members.length);
    grid.style.gridTemplateColumns = `repeat(${shape.columns}, minmax(0, 1fr))`;
    grid.style.maxWidth = members.length
      ? `${Math.min(560, shape.columns * 176 + (shape.columns - 1) * 8)}px`
      : "100%";
    if (!members.length) grid.style.gridTemplateColumns = "1fr";
    clearMediaRoot(grid);
    const emptyHint = el<HTMLElement>(doc, "photo-set-empty-hint");
    if (emptyHint) emptyHint.hidden = members.length > 0;
    for (const member of members) {
      const globalIndex = state.members.findIndex((m) => m.memberId === member.memberId);
      const card = doc.createElement("div");
      card.className = "ps-card-item";
      card.setAttribute("role", "listitem");
      card.dataset.memberId = member.memberId;
      card.dataset.ordinal = String(globalIndex + 1);
      card.tabIndex = 0;
      card.draggable = true;
      card.setAttribute("aria-selected", state.lastMemberId === member.memberId ? "true" : "false");
      card.setAttribute("aria-label", `第 ${globalIndex + 1} 张 ${member.displayName}，${versionLabel(member)}`);
      const preview = model.previewStates[member.memberId];
      const { thumb, img } = cardThumbElement(state, member, preview);
      thumb.append();
      const ord = doc.createElement("span");
      ord.className = "ps-card-ord";
      ord.textContent = String(globalIndex + 1);
      const name = doc.createElement("span");
      name.className = "ps-card-name";
      name.textContent = member.displayName;
      name.title = member.displayName;
      const version = doc.createElement("span");
      version.className = "ps-card-version";
      version.textContent = versionLabel(member);
      version.title = versionLabel(member);
      const status = doc.createElement("span");
      status.className = "ps-card-status";
      status.dataset.key = member.memberId;
      const info = statusKind(preview);
      status.dataset.kind = info.kind;
      status.textContent = info.text;
      card.append(ord, thumb, name, version, status);
      if (preview && (preview.status === "temporary" || preview.status === "stale")) {
        const retry = makeButton(doc, preview.status === "stale" ? "刷新版本" : "重试");
        retry.className = "ps-retry";
        retry.addEventListener("click", (event) => {
          event.stopPropagation();
          if (preview.status === "stale") deps.onOpenVersions(member.memberId);
          else deps.onRetryPreview(member.memberId);
        });
        card.append(retry);
      }
      card.addEventListener("click", () => {
        deps.onSelectMember(member.memberId);
        deps.onOpenInspect(member.memberId);
      });
      card.addEventListener("keydown", (event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          deps.onSelectMember(member.memberId);
          deps.onOpenInspect(member.memberId);
          return;
        }
        if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
          event.preventDefault();
          event.stopPropagation();
          deps.onMoveBy(member.memberId, event.key === "ArrowUp" ? -1 : 1);
          return;
        }
        if (event.altKey && (event.key === "PageUp" || event.key === "PageDown")) {
          event.preventDefault();
          event.stopPropagation();
          deps.onMovePage(member.memberId, event.key === "PageUp" ? -1 : 1);
          return;
        }
        if (event.altKey && (event.key === "Home" || event.key === "End")) {
          event.preventDefault();
          event.stopPropagation();
          deps.onMoveEdge(member.memberId, event.key === "Home" ? "start" : "end");
          return;
        }
        if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
          event.preventDefault();
          const idx = state.members.findIndex((m) => m.memberId === member.memberId);
          const nextIdx = idx + (event.key === "ArrowRight" ? 1 : -1);
          const next = state.members[nextIdx];
          if (!next) return;
          deps.onSelectMember(next.memberId);
          window.setTimeout(() => {
            const nextEl = grid.querySelector<HTMLElement>(`[data-member-id="${cssEscape(next.memberId)}"]`);
            nextEl?.focus({ preventScroll: true });
          }, 0);
        }
      });
      card.addEventListener("dragstart", (event) => {
        dragState = { memberId: member.memberId, from: globalIndex };
        card.classList.add("dragging");
        event.dataTransfer?.setData("text/plain", member.memberId);
        if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
      });
      card.addEventListener("dragend", () => {
        dragState = null;
        clearDropClasses();
        card.classList.remove("dragging");
      });
      card.addEventListener("dragover", (event) => {
        if (!dragState) return;
        event.preventDefault();
        if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
        clearDropClasses();
        const rect = card.getBoundingClientRect();
        const after = rect.width > 0
          ? event.clientX > rect.left + rect.width / 2
          : event.clientY > rect.top + rect.height / 2;
        const slot = globalIndex + (after ? 1 : 0);
        card.dataset.dropSlot = String(slot);
        card.dataset.dropMarker = after ? "after" : "before";
        // 不能用 class 在 drag 期间稳定显示时，调用方仍按 slot 处理；给自身加标记供测试。
        card.classList.add(after ? "drop-after" : "drop-before");
      });
      card.addEventListener("drop", (event) => {
        if (!dragState) return;
        event.preventDefault();
        const rect = card.getBoundingClientRect();
        const after = rect.width > 0
          ? event.clientX > rect.left + rect.width / 2
          : event.clientY > rect.top + rect.height / 2;
        const slot = globalIndex + (after ? 1 : 0);
        const from = dragState.from;
        const target = Math.max(0, Math.min(state.members.length - 1, dropSlotForIndex(from, slot)));
        dragState = null;
        clearDropClasses();
        if (target !== from) deps.onMoveMember(from, target);
      });
      grid.append(card);
    }
    grid.onkeydown = (event) => {
      if (event.key === "Escape") {
        dragState = null;
        clearDropClasses();
      }
    };
  }

  function clearDropClasses() {
    if (!grid) return;
    for (const node of Array.from(grid.querySelectorAll(".ps-card-item"))) {
      node.classList.remove("drop-before", "drop-after");
      (node as HTMLElement).removeAttribute("data-drop-slot");
      (node as HTMLElement).removeAttribute("data-drop-marker");
    }
  }

  function versionLabel(member: DraftMember): string {
    if (!member.variantId) return "原片";
    return member.variantName ? `版本：${member.variantName}` : "版本：未命名";
  }

  function cssEscape(value: string): string {
    return (deps.window as unknown as { CSS?: { escape?: (v: string) => string } })?.CSS?.escape
      ? (deps.window as unknown as { CSS: { escape: (v: string) => string } }).CSS.escape(value)
      : value.replace(/["\\]/g, "\\$&");
  }

  function renderEdit(model: PhotoSetEditModel) {
    lastEdit = model;
    activeName = model.state.displayName;
    setEditNameValue(model.state.displayName);
    const state = model.state;
    if (!editDialog) return;
    const draftEl = el<HTMLElement>(doc, "photo-set-draft-state");
    if (draftEl) {
      draftEl.textContent = model.busy
        ? "保存中…"
        : model.dirty
          ? "有未保存的修改"
          : `已保存 · 修订 ${state.revision}`;
    }
    for (const [id, mode] of [
      ["set-preview-square", "small_square"],
      ["set-preview-original", "small_original"],
      ["set-preview-pages", "pages"],
    ] as const) {
      el<HTMLButtonElement>(doc, id)?.setAttribute("aria-pressed", state.previewMode === mode ? "true" : "false");
    }
    const pagesOptions = el<HTMLElement>(doc, "photo-set-pages-options");
    if (pagesOptions) pagesOptions.hidden = state.previewMode !== "pages";
    for (const button of Array.from(doc.querySelectorAll<HTMLButtonElement>(".set-per-page"))) {
      button.setAttribute("aria-pressed", Number(button.dataset.count) === state.perPage ? "true" : "false");
    }
    const aspectBtn = el<HTMLButtonElement>(doc, "set-aspect");
    if (aspectBtn) {
      aspectBtn.textContent = `比例：${state.aspectMode === "target" ? `目标 ${state.targetRatio}` : "原比例"}`;
      aspectBtn.setAttribute("aria-pressed", state.aspectMode === "target" ? "true" : "false");
    }
    const pages = pageCount(state);
    const pageEl = el<HTMLElement>(doc, "photo-set-page");
    if (pageEl) {
      const modeLabel = state.previewMode === "pages"
        ? `分页预览 · 每页 ${pageSize(state)} 张 · ${state.aspectMode === "target" ? `目标 ${state.targetRatio}` : "原比例"}`
        : `小屏${state.previewMode === "small_square" ? "方形" : "原比例"} · 每页 ${pageSize(state)} 张`;
      pageEl.textContent = `第 ${state.page + 1}/${pages} 页 · 共 ${state.members.length} 张 · ${modeLabel}`;
    }
    const prevBtn = el<HTMLButtonElement>(doc, "photo-set-edit-prev");
    const nextBtn = el<HTMLButtonElement>(doc, "photo-set-edit-next");
    if (prevBtn) prevBtn.disabled = state.page <= 0;
    if (nextBtn) nextBtn.disabled = state.page >= pages - 1;
    renderGrid(model);
    renderActionBar(model, state);
    renderInspect(model);
    renderVersionsPanel(model.versions);
    if (model.candidate !== undefined) renderCandidatePanel(model.candidate);
    if (model.layoutPlan !== undefined) renderLayoutPanel(model.layoutPlan);
    const deletePanel = el<HTMLElement>(doc, "photo-set-delete-panel");
    if (deletePanel) {
      deletePanel.hidden = !model.deleteOpen;
      const text = el<HTMLElement>(doc, "photo-set-delete-text");
      if (text) {
        text.textContent = `将删除组图「${state.displayName || "未命名"}」及其 ${state.members.length} 个成员关系。原片、标记、编辑版本和其他组图会保留，但本组的顺序、取景与版本引用将无法恢复。`;
      }
    }
    const leavePanel = el<HTMLElement>(doc, "photo-set-leave-panel");
    if (leavePanel) leavePanel.hidden = !model.leaveOpen;
    const originalPanel = el<HTMLElement>(doc, "photo-set-original-panel");
    if (originalPanel) originalPanel.hidden = !model.originalChoice;
    const reloadBtn = el<HTMLButtonElement>(doc, "photo-set-reload");
    if (reloadBtn) reloadBtn.hidden = !model.conflict;
    const saveBtn = el<HTMLButtonElement>(doc, "photo-set-save");
    if (saveBtn) saveBtn.disabled = model.busy || state.members.length === 0;
    const deleteBtn = el<HTMLButtonElement>(doc, "photo-set-delete");
    if (deleteBtn) deleteBtn.disabled = model.busy;
    setEditNote(model.note);
  }

  function applyPreviewState(key: string, state: PreviewState) {
    if (key.startsWith("inspect:")) {
      const memberId = key.slice("inspect:".length);
      if (inspectModel?.memberId === memberId) {
        inspectState = state;
        renderInspectState();
      }
      return;
    }
    if (!grid) return;
    const card = grid.querySelector(`[data-member-id="${cssEscape(key)}"]`);
    if (!card) return;
    const status = card.querySelector<HTMLElement>(".ps-card-status");
    const info = statusKind(state);
    if (status) {
      status.dataset.kind = info.kind;
      status.textContent = info.text;
    }
    const thumb = card.querySelector<HTMLElement>(".ps-card-thumb");
    const img = thumb?.querySelector<HTMLImageElement>("img");
    const placeholder = thumb?.querySelector<HTMLElement>(".thumb-placeholder");
    if (img && thumb) {
      if (state.status === "ready") {
        img.src = state.url;
        img.hidden = false;
        if (placeholder) placeholder.textContent = "";
        const member = lastEdit?.state.members.find((m) => m.memberId === key);
        const square = usesSquareDisplay(lastEdit?.state ?? null);
        img.style.objectFit = square ? "cover" : "contain";
        if (member && square && !state.meta.rawEmbedded) {
          const pos = squareObjectPosition(member.previewCenter, state.meta.effectiveWidth, state.meta.effectiveHeight);
          img.style.objectPosition = `${pos[0]}% ${pos[1]}%`;
        } else {
          img.style.objectPosition = "50% 50%";
        }
      } else {
        img.hidden = true;
        img.removeAttribute("src");
        if (placeholder) placeholder.textContent = info.text;
      }
    }
    const existingRetry = card.querySelector<HTMLButtonElement>(".ps-retry");
    const needsRetry = state.status === "temporary" || state.status === "stale";
    if (needsRetry && !existingRetry) {
      const retry = makeButton(doc, state.status === "stale" ? "刷新版本" : "重试");
      retry.className = "ps-retry";
      retry.addEventListener("click", (event) => {
        event.stopPropagation();
        if (state.status === "stale") deps.onOpenVersions(key);
        else deps.onRetryPreview(key);
      });
      card.append(retry);
    } else if (needsRetry && existingRetry) {
      existingRetry.textContent = state.status === "stale" ? "刷新版本" : "重试";
    } else if (!needsRetry && existingRetry) {
      existingRetry.remove();
    }
  }

  function renderInspect(model: PhotoSetEditModel) {
    inspectModel = model.inspect;
    inspectMeta = model.inspectMeta;
    inspectState = model.inspectState;
    const panel = el<HTMLElement>(doc, "photo-set-inspect");
    if (!panel) return;
    panel.hidden = !model.inspect;
    if (!model.inspect) {
      el<HTMLImageElement>(doc, "photo-set-inspect-img")?.removeAttribute("src");
      return;
    }
    const title = el<HTMLElement>(doc, "photo-set-inspect-title");
    if (title) title.textContent = `取景检查 · ${model.inspect.memberName} · ${model.inspect.variantLabel}`;
    const originalBtn = el<HTMLButtonElement>(doc, "photo-set-inspect-original");
    if (originalBtn) originalBtn.setAttribute("aria-pressed", model.inspect.originalMode ? "true" : "false");
    const note = el<HTMLElement>(doc, "photo-set-inspect-note");
    if (note) note.textContent = model.inspect.note;
    renderInspectState();
  }

  function renderInspectState() {
    const panel = el<HTMLElement>(doc, "photo-set-inspect");
    if (!panel) return;
    const img = el<HTMLImageElement>(doc, "photo-set-inspect-img");
    if (!inspectModel) {
      img?.removeAttribute("src");
      return;
    }
    const placeholder = el<HTMLElement>(doc, "photo-set-inspect-placeholder");
    const frame = el<HTMLElement>(doc, "photo-set-inspect-frame");
    const note = el<HTMLElement>(doc, "photo-set-inspect-note");
    const meta = inspectMeta;
    const state = inspectState;
    const info = statusKind(state ?? undefined);
    const embedded = state?.status === "ready" && state.meta.rawEmbedded;
    const ready = state?.status === "ready";
    const movable = meta ? previewCenterMovable(meta.effectiveWidth, meta.effectiveHeight) : { x: false, y: false };
    const adjustable = ready && !embedded && meta !== null;
    const center = inspectModel.center ?? (meta
      ? clampPreviewCenter(inspectModel.center, meta.effectiveWidth, meta.effectiveHeight)
      : [0.5, 50]);
    if (img && placeholder) {
      if (ready && state.status === "ready") {
        img.src = state.url;
        img.hidden = false;
        placeholder.textContent = "";
        if (inspectModel.originalMode) img.style.objectFit = "contain";
        else img.style.objectFit = "contain";
      } else {
        img.hidden = true;
        img.removeAttribute("src");
        placeholder.textContent = state?.status === "temporary" ? `${info.text}（点击卡片或重试）` : info.text;
      }
    }
    const xSlider = el<HTMLInputElement>(doc, "photo-set-inspect-x");
    const ySlider = el<HTMLInputElement>(doc, "photo-set-inspect-y");
    if (meta && xSlider && ySlider) {
      const w = meta.effectiveWidth;
      const h = meta.effectiveHeight;
      const halfX = w >= h ? (h / w) / 2 : 0.5;
      const halfY = h >= w ? (w / h) / 2 : 0.5;
      const loX = w >= h ? halfX : 0.5;
      const hiX = w >= h ? 1 - halfX : 0.5;
      const loY = h >= w ? halfY : 0.5;
      const hiY = h >= w ? 1 - halfY : 0.5;
      xSlider.min = String(loX);
      xSlider.max = String(hiX);
      ySlider.min = String(loY);
      ySlider.max = String(hiY);
      xSlider.value = String(clampPreviewCenter(center, w, h)[0]);
      ySlider.value = String(clampPreviewCenter(center, w, h)[1]);
      xSlider.disabled = !adjustable || !movable.x;
      ySlider.disabled = !adjustable || !movable.y;
    }
    const resetBtn = el<HTMLButtonElement>(doc, "photo-set-inspect-reset");
    if (resetBtn) resetBtn.disabled = !adjustable || inspectModel.center === null;
    if (frame) {
      const showFrame = Boolean(meta) && !inspectModel.originalMode && ready;
      frame.hidden = !showFrame;
      if (showFrame && meta) {
        const stage = el<HTMLElement>(doc, "photo-set-inspect-stage");
        const sw = stage?.clientWidth || 640;
        const sh = stage?.clientHeight || 320;
        const w = meta.effectiveWidth;
        const h = meta.effectiveHeight;
        const scale = Math.min(sw / w, sh / h);
        const rw = w * scale;
        const rh = h * scale;
        const rx = (sw - rw) / 2;
        const ry = (sh - rh) / 2;
        const side = Math.min(rw, rh);
        const [cx, cy] = clampPreviewCenter(center, w, h);
        const left = w >= h ? rx + cx * rw - side / 2 : rx;
        const top = h > w ? ry + cy * rh - side / 2 : ry;
        frame.style.left = `${Math.max(rx, Math.min(rx + rw - side, left))}px`;
        frame.style.top = `${Math.max(ry, Math.min(ry + rh - side, top))}px`;
        frame.style.width = `${side}px`;
        frame.style.height = `${side}px`;
      }
    }
    if (note && inspectModel) {
      if (!ready || !meta) {
        note.textContent = state?.status === "loading" ? "正在准备预览…" : info.text;
      } else if (embedded) {
        note.textContent = state.meta.limitedReason ?? "当前显示 RAW 内嵌参考；实际版本帧准备好后才能调整取景。";
      } else if (!movable.x && !movable.y) {
        note.textContent = "这张照片在方形框内没有可移动范围，取景固定居中。";
      } else {
        note.textContent = inspectModel.originalMode
          ? "原比例：查看所选版本的完整有效画幅；方形取景只影响组图预览。"
          : "可拖动滑块调整方形取景位置；原比例仅查看完整画幅。";
      }
    }
  }

  function renderVersionsPanel(model: VersionsModel | null) {
    const panel = el<HTMLElement>(doc, "photo-set-versions");
    if (!panel) return;
    if (!model) {
      panel.hidden = true;
      return;
    }
    panel.hidden = false;
    const title = el<HTMLElement>(doc, "photo-set-versions-title");
    if (title) title.textContent = `选择版本 · ${model.memberName}`;
    const note = el<HTMLElement>(doc, "photo-set-versions-note");
    if (note) {
      note.textContent = model.loading
        ? "正在读取版本清单…"
        : model.note ?? (model.reason === "photo_set.member_unverified"
          ? "该旧成员未核验，无法读取版本；可替换该成员。"
          : "");
    }
    const list = el<HTMLElement>(doc, "photo-set-versions-list");
    if (!list) return;
    list.replaceChildren();
    if (model.loading) return;
    const addRow = (variantId: string, name: string, detail: string, selected: boolean, disabled = false) => {
      const row = doc.createElement("div");
      row.className = "ps-versions-list-row";
      row.setAttribute("role", "listitem");
      const label = doc.createElement("span");
      label.textContent = `${name} · ${detail}${selected ? " · 当前引用" : ""}`;
      row.append(label);
      const btn = makeButton(doc, selected ? "已选" : "选用");
      btn.disabled = disabled || selected;
      btn.setAttribute("aria-label", `选用 ${name}`);
      btn.addEventListener("click", () => deps.onChooseVariant(model.memberId, variantId, {
        name,
        token: model.variants.find((v) => v.variantId === variantId)?.revisionToken ?? "",
      }));
      row.append(btn);
      list.append(row);
    };
    addRow("", "原片", "未应用修图", model.variantId === "");
    for (const entry of model.variants) {
      addRow(entry.variantId, entry.name, `r${entry.revision}${entry.current ? " · 当前保存版本" : " · 非当前版"}`, model.variantId === entry.variantId);
    }
  }

  function renderCandidatePanel(model: CandidateDialogState | null) {
    const panel = el<HTMLElement>(doc, "photo-set-candidate-dialog");
    if (!panel) return;
    candidateState = model;
    if (!model) {
      panel.hidden = true;
      return;
    }
    panel.hidden = false;
    const title = el<HTMLElement>(doc, "photo-set-candidate-title");
    if (title) title.textContent = model.title;
    const list = el<HTMLElement>(doc, "photo-set-candidate-list");
    if (!list) return;
    list.replaceChildren();
    const options = [...model.options, ...candidateExternal.filter((ext) => !model.options.some((o) => o.key === ext.key))];
    if (!options.length) {
      const empty = doc.createElement("p");
      empty.className = "dlg-note";
      empty.textContent = "当前选片来源没有可用照片。可用下方按钮从其他目录选择文件。";
      list.append(empty);
      return;
    }
    for (const option of options) {
      const row = doc.createElement("label");
      row.className = "ps-candidate-row";
      row.setAttribute("role", "listitem");
      const input = doc.createElement("input");
      input.type = model.mode === "add" ? "checkbox" : "radio";
      input.name = "ps-candidate-choice";
      input.checked = candidateSelected.has(option.key);
      input.value = option.key;
      input.addEventListener("change", () => {
        if (model.mode === "add") {
          if (input.checked) candidateSelected.add(option.key);
          else candidateSelected.delete(option.key);
        } else {
          candidateSelected.clear();
          candidateSelected.add(option.key);
        }
      });
      const label = doc.createElement("span");
      label.textContent = `${option.name} · ${option.side}${option.source === "external" ? " · 其他目录" : ""}`;
      row.append(input, label);
      list.append(row);
    }
  }

  function renderLayoutPanel(plan: LayoutHandoffPlanReceipt | null) {
    const panel = el<HTMLElement>(doc, "photo-set-layout-panel");
    if (!panel) return;
    layoutPlan = plan;
    if (!plan) {
      panel.hidden = true;
      return;
    }
    panel.hidden = false;
    const list = el<HTMLElement>(doc, "photo-set-layout-list");
    const note = el<HTMLElement>(doc, "photo-set-layout-note");
    const confirm = el<HTMLButtonElement>(doc, "photo-set-layout-confirm");
    const remaining = plan.remaining;
    if (list) {
      list.replaceChildren();
      for (const row of plan.rows) {
        const item = doc.createElement("label");
        item.className = "ps-layout-row";
        item.dataset.importable = String(row.importable);
        item.setAttribute("role", "listitem");
        const input = doc.createElement("input");
        input.type = "checkbox";
        input.dataset.memberId = row.memberId;
        input.disabled = !row.importable || remaining === 0;
        input.checked = layoutRowSelection.has(row.memberId) && row.importable;
        input.addEventListener("change", () => {
          if (input.checked) layoutRowSelection.add(row.memberId);
          else layoutRowSelection.delete(row.memberId);
          updateLayoutSelectionNote();
        });
        const label = doc.createElement("span");
        const variant = row.variantId ? ` · ${row.variantName || "版本"}` : " · 原片";
        const detail = row.importable
          ? (row.usable ? "可用" : `不可用（${reasonLabel(row.reason)}）`)
          : `不可带入（${reasonLabel(row.reason)}）`;
        label.textContent = `#${row.ordinal} ${row.displayName}${variant} · ${detail}`;
        item.append(input, label);
        list.append(item);
      }
    }
    updateLayoutSelectionNote();
    if (confirm) confirm.disabled = layoutSelectedRows().length === 0;
    void note;
    void remaining;
  }

  function reasonLabel(reason: string | null): string {
    if (!reason) return "原因未知";
    if (reason.includes("source.missing")) return "原片缺失";
    if (reason.includes("source.mismatch")) return "原片内容已变化";
    if (reason.includes("source.temporary")) return "暂时无法读取";
    if (reason.includes("variant_missing")) return "所选版本不可用";
    if (reason.includes("unverified")) return "旧成员未核验";
    return reason;
  }

  function layoutSelectedRows(): LayoutHandoffRowWire[] {
    if (!layoutPlan) return [];
    return layoutPlan.rows.filter((row) => row.importable && layoutRowSelection.has(row.memberId));
  }

  function updateLayoutSelectionNote() {
    if (!layoutPlan) return;
    const note = el<HTMLElement>(doc, "photo-set-layout-note");
    const confirm = el<HTMLButtonElement>(doc, "photo-set-layout-confirm");
    const selected = layoutSelectedRows();
    const remaining = layoutPlan.remaining;
    const parts: string[] = [];
    if (remaining !== null) {
      parts.push(`作品待放栏余量 ${remaining} 张`);
    }
    parts.push(`已选 ${selected.length} 张`);
    if (remaining === 0) {
      parts.push("目标作品待放栏已满，无法带入；请先整理作品待放栏。");
    } else if (remaining !== null && selected.length > remaining) {
      parts.push(`已选超过余量 ${selected.length - remaining} 张，请减少到余量以内。`);
    }
    const unverified = layoutPlan.rows.filter((row) => !row.importable).length;
    if (unverified) parts.push(`${unverified} 项无可信内容身份，仅在核对清单保留`);
    if (note) note.textContent = parts.join(" · ");
    if (confirm) {
      confirm.disabled = selected.length === 0 || (remaining !== null && selected.length > remaining);
    }
  }

  // ---- 公开操作 ----

  function openList() {
    if (!listDialog) return;
    releaseCreateThumbs();
    openDialog(listDialog, el<HTMLElement>(doc, "photo-set-name"), () => {
      closeDialog(listDialog, () => deps.onCloseList());
    });
  }
  function closeList() {
    releaseCreateThumbs();
    closeDialog(listDialog, () => deps.onCloseList());
  }
  function setListNote(text: string) {
    const note = el<HTMLElement>(doc, "photo-set-note");
    if (note) note.textContent = text;
  }
  function setCreateNote(text: string) {
    const note = el<HTMLElement>(doc, "photo-set-create-note");
    if (note) note.textContent = text;
  }
  function setEditNote(text: string) {
    const note = el<HTMLElement>(doc, "photo-set-edit-note");
    if (note) note.textContent = text;
  }
  function setDraftState(dirty: boolean) {
    const draftEl = el<HTMLElement>(doc, "photo-set-draft-state");
    if (!draftEl) return;
    draftEl.textContent = dirty
      ? "有未保存的修改"
      : `已保存 · 修订 ${lastEdit?.state.revision ?? 0}`;
  }
  function setCandidateNote(text: string) {
    const note = el<HTMLElement>(doc, "photo-set-candidate-note");
    if (note) note.textContent = text;
  }
  function setVersionsNote(text: string) {
    const note = el<HTMLElement>(doc, "photo-set-versions-note");
    if (note) note.textContent = text;
  }
  function setLayoutNote(text: string) {
    const note = el<HTMLElement>(doc, "photo-set-layout-note");
    if (note) note.textContent = text;
  }

  function openEdit() {
    openDialog(editDialog, el<HTMLElement>(doc, "photo-set-edit-name"), () => handleEditClose());
  }
  function releaseEditMedia() {
    dragState = null;
    clearMediaRoot(grid);
    el<HTMLImageElement>(doc, "photo-set-inspect-img")?.removeAttribute("src");
    lastEdit = null;
  }
  function closeEdit() {
    candidateState = null;
    candidateSelected.clear();
    candidateExternal = [];
    inspectModel = null;
    inspectMeta = null;
    inspectState = null;
    releaseEditMedia();
    closeDialog(editDialog, () => {
      const handler = closeEditHandler;
      closeEditHandler = null;
      handler?.();
    });
  }

  function handleEditClose() {
    if (closeEditHandler) return;
    deps.onCloseEdit();
  }

  function openCandidate(mode: "add" | "replace", memberId: string | null, options: CandidateOption[]) {
    candidateState = {
      mode,
      memberId,
      title: mode === "add" ? "追加照片到组图" : "替换该成员的文件",
      options,
    };
    candidateSelected.clear();
    candidateExternal = [];
    const panel = el<HTMLElement>(doc, "photo-set-candidate-dialog");
    if (panel) panel.hidden = false;
    renderCandidatePanel(candidateState);
    setCandidateNote(mode === "replace"
      ? "选择一份新文件替换当前成员：保留位置与成员 ID，重置该格取景与版本。"
      : "选择一张或多张照片追加到组尾；同一内容身份不会重复加入。");
  }

  function closeCandidate() {
    candidateState = null;
    candidateSelected.clear();
    candidateExternal = [];
    const panel = el<HTMLElement>(doc, "photo-set-candidate-dialog");
    if (panel) panel.hidden = true;
    deps.onCandidateCancel();
  }

  function addCandidateOptions(options: CandidateOption[]) {
    candidateExternal.push(...options);
    if (candidateState) {
      if (candidateState.mode === "add") {
        for (const option of options) candidateSelected.add(option.key);
      } else if (candidateSelected.size === 0 && options.length > 0) {
        candidateSelected.add(options[0].key);
      }
      renderCandidatePanel(candidateState);
    }
  }

  function openVersionsState(model: VersionsModel) {
    const panel = el<HTMLElement>(doc, "photo-set-versions");
    if (panel) panel.hidden = false;
    renderVersionsPanel(model);
  }

  function closeVersionsPanel() {
    const panel = el<HTMLElement>(doc, "photo-set-versions");
    if (panel) panel.hidden = true;
  }

  function openDeleteConfirm() {
    const panel = el<HTMLElement>(doc, "photo-set-delete-panel");
    if (panel) panel.hidden = false;
  }
  function closeDeleteConfirm() {
    const panel = el<HTMLElement>(doc, "photo-set-delete-panel");
    if (panel) panel.hidden = true;
  }
  function openLeave() {
    const panel = el<HTMLElement>(doc, "photo-set-leave-panel");
    if (panel) panel.hidden = false;
  }
  function closeLeave() {
    const panel = el<HTMLElement>(doc, "photo-set-leave-panel");
    if (panel) panel.hidden = true;
  }

  function updateInspect(
    inspect: InspectModel | null,
    inspectStateNext: PreviewState | null,
    inspectMetaNext: PreviewMetaWire | null,
    state?: SetState,
  ) {
    inspectModel = inspect;
    inspectState = inspectStateNext;
    inspectMeta = inspectMetaNext;
    if (lastEdit) {
      lastEdit = {
        ...lastEdit,
        ...(state ? { state } : {}),
        inspect,
        inspectState: inspectStateNext,
        inspectMeta: inspectMetaNext,
      };
    }
    renderInspectState();
  }

  function suspendEdit() {
    releaseEditMedia();
    if (!editDialog) return;
    editDialog.hidden = true;
    deps.closeTopLayer(editDialog);
  }

  function resumeEdit() {
    openDialog(editDialog, el<HTMLElement>(doc, "photo-set-edit-name"), () => handleEditClose());
  }

  function openLayoutPanel(plan: LayoutHandoffPlanReceipt, keepSelection = false) {
    layoutPlan = plan;
    if (!keepSelection) {
      layoutRowSelection = new Set();
      const limit = plan.remaining === null ? plan.importableCount : Math.min(plan.importableCount, plan.remaining);
      let picked = 0;
      for (const row of plan.rows) {
        if (!row.importable) continue;
        if (picked < limit) {
          layoutRowSelection.add(row.memberId);
          picked += 1;
        }
      }
    }
    renderLayoutPanel(plan);
  }

  function closeLayoutPanel() {
    layoutPlan = null;
    layoutRowSelection.clear();
    const panel = el<HTMLElement>(doc, "photo-set-layout-panel");
    if (panel) panel.hidden = true;
  }

  // ---- 事件绑定 ----

  el<HTMLButtonElement>(doc, "photo-set-close")?.addEventListener("click", () => {
    closeList();
  });
  el<HTMLButtonElement>(doc, "photo-set-scope-selected")?.addEventListener("click", () => deps.onCreateScope("selected"));
  el<HTMLButtonElement>(doc, "photo-set-scope-starred")?.addEventListener("click", () => deps.onCreateScope("starred"));
  el<HTMLButtonElement>(doc, "photo-set-create")?.addEventListener("click", () => {
    const name = el<HTMLInputElement>(doc, "photo-set-name")?.value.trim() ?? "";
    if (!name) {
      setListNote("名称不能为空");
      el<HTMLInputElement>(doc, "photo-set-name")?.focus();
      return;
    }
    deps.onCreate(name);
  });
  el<HTMLInputElement>(doc, "photo-set-edit-name")?.addEventListener("input", (event) => {
    deps.onNameChange((event.target as HTMLInputElement).value);
  });
  el<HTMLButtonElement>(doc, "set-preview-square")?.addEventListener("click", () => deps.onPreviewMode("small_square"));
  el<HTMLButtonElement>(doc, "set-preview-original")?.addEventListener("click", () => deps.onPreviewMode("small_original"));
  el<HTMLButtonElement>(doc, "set-preview-pages")?.addEventListener("click", () => deps.onPreviewMode("pages"));
  el<HTMLButtonElement>(doc, "photo-set-edit-prev")?.addEventListener("click", () => deps.onPageStep(-1));
  el<HTMLButtonElement>(doc, "photo-set-edit-next")?.addEventListener("click", () => deps.onPageStep(1));
  for (const button of Array.from(doc.querySelectorAll<HTMLButtonElement>(".set-per-page"))) {
    button.addEventListener("click", () => deps.onPageLayout({ perPage: Number(button.dataset.count) }));
  }
  el<HTMLButtonElement>(doc, "set-aspect")?.addEventListener("click", () => deps.onPageLayout({ cycleAspect: true }));
  el<HTMLButtonElement>(doc, "photo-set-inspect-original")?.addEventListener("click", () => {
    deps.onInspectOriginal(!(inspectModel?.originalMode ?? false));
  });
  el<HTMLButtonElement>(doc, "photo-set-inspect-reset")?.addEventListener("click", () => deps.onInspectReset());
  el<HTMLButtonElement>(doc, "photo-set-inspect-close")?.addEventListener("click", () => deps.onInspectCancel());
  const onSlider = () => {
    const x = Number(el<HTMLInputElement>(doc, "photo-set-inspect-x")?.value ?? 0.5);
    const y = Number(el<HTMLInputElement>(doc, "photo-set-inspect-y")?.value ?? 0.5);
    const center = inspectMeta
      ? clampPreviewCenter([x, y], inspectMeta.effectiveWidth, inspectMeta.effectiveHeight)
      : [x, y] as PreviewCenter;
    deps.onInspectCenter(center);
  };
  el<HTMLInputElement>(doc, "photo-set-inspect-x")?.addEventListener("input", onSlider);
  el<HTMLInputElement>(doc, "photo-set-inspect-y")?.addEventListener("input", onSlider);
  el<HTMLButtonElement>(doc, "photo-set-versions-close")?.addEventListener("click", () => deps.onCloseVersions());
  el<HTMLButtonElement>(doc, "photo-set-candidate-cancel")?.addEventListener("click", () => closeCandidate());
  el<HTMLButtonElement>(doc, "photo-set-candidate-pick")?.addEventListener("click", () => deps.onPickExternalFiles());
  el<HTMLButtonElement>(doc, "photo-set-candidate-confirm")?.addEventListener("click", () => {
    if (!candidateState) return;
    const options = [...candidateState.options, ...candidateExternal];
    const selected = options.filter((option) => candidateSelected.has(option.key));
    if (!selected.length) {
      setCandidateNote("请先选择要加入或替换的文件。");
      return;
    }
    if (candidateState.mode === "replace" && selected.length > 1) {
      setCandidateNote("替换只能选择一张文件。");
      return;
    }
    deps.onCandidateConfirm(selected, { mode: candidateState.mode, memberId: candidateState.memberId });
  });
  el<HTMLButtonElement>(doc, "photo-set-layout-confirm")?.addEventListener("click", () => {
    const rows = layoutSelectedRows();
    if (rows.length) deps.onLayoutConfirm(rows);
  });
  el<HTMLButtonElement>(doc, "photo-set-layout-cancel")?.addEventListener("click", () => {
    closeLayoutPanel();
    deps.onLayoutCancel();
  });
  el<HTMLButtonElement>(doc, "photo-set-save")?.addEventListener("click", () => deps.onSave());
  el<HTMLButtonElement>(doc, "photo-set-sync")?.addEventListener("click", () => deps.onSync());
  el<HTMLButtonElement>(doc, "photo-set-export")?.addEventListener("click", () => deps.onExport());
  el<HTMLButtonElement>(doc, "photo-set-layout")?.addEventListener("click", () => deps.onLayout());
  el<HTMLButtonElement>(doc, "photo-set-edit-close")?.addEventListener("click", () => deps.onCloseEdit());
  el<HTMLButtonElement>(doc, "photo-set-delete")?.addEventListener("click", () => deps.onDeleteRequest());
  el<HTMLButtonElement>(doc, "photo-set-delete-cancel")?.addEventListener("click", () => deps.onDeleteCancel());
  el<HTMLButtonElement>(doc, "photo-set-delete-confirm")?.addEventListener("click", () => deps.onDeleteConfirm());
  el<HTMLButtonElement>(doc, "photo-set-leave-save")?.addEventListener("click", () => deps.onLeaveChoice("save"));
  el<HTMLButtonElement>(doc, "photo-set-leave-discard")?.addEventListener("click", () => deps.onLeaveChoice("discard"));
  el<HTMLButtonElement>(doc, "photo-set-leave-stay")?.addEventListener("click", () => deps.onLeaveChoice("stay"));
  el<HTMLButtonElement>(doc, "photo-set-reload")?.addEventListener("click", () => deps.onReloadConflict());
  el<HTMLButtonElement>(doc, "photo-set-original-create")?.addEventListener("click", () => deps.onOriginalChoice("fromOriginal"));
  el<HTMLButtonElement>(doc, "photo-set-original-versions")?.addEventListener("click", () => deps.onOriginalChoice("versions"));
  el<HTMLButtonElement>(doc, "photo-set-original-cancel")?.addEventListener("click", () => deps.onOriginalChoice("cancel"));

  // 全局 dragend / 失焦清理：取消或越界释放保留原序。
  deps.window?.addEventListener("dragend", () => {
    dragState = null;
    clearDropClasses();
  });
  deps.window?.addEventListener("blur", () => {
    dragState = null;
    clearDropClasses();
  });

  // 供外部在关闭前设置回调（避免在公开方法里重复订阅）。
  closeListHandler = () => {};
  closeEditHandler = null;

  return {
    openList,
    closeList,
    renderList,
    setListNote,
    setCreateNote,
    renderCreate,
    openEdit,
    closeEdit,
    renderEdit,
    setEditNote,
    setDraftState,
    applyPreviewState,
    openVersions: openVersionsState,
    closeVersions: closeVersionsPanel,
    setVersionsNote,
    openCandidate,
    closeCandidate,
    addCandidateOptions,
    setCandidateNote,
    openLayoutPanel,
    closeLayoutPanel,
    setLayoutNote,
    openDeleteConfirm,
    closeDeleteConfirm,
    openLeave,
    closeLeave,
    updateInspect,
    suspendEdit,
    resumeEdit,
    setCloseEditHandler: (handler: (() => void) | null) => { closeEditHandler = handler; },
    currentName: () => activeName,
    candidateSelectedKeys: () => [...candidateSelected],
  };
}

export type PhotoSetView = ReturnType<typeof createPhotoSetView>;

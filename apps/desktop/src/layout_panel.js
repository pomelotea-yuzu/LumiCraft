// V3-23 · 排版面板的调用编排（与视图无关的可测逻辑）。
// 把工作区状态机（layout_workspace.js）与服务的 prod_layout_* 命令桥接：
// 新建空白、打开作品/模板、列表、改版提交、另存模板、视图状态更新。
// 所有命令只传版式意图与稳定 ID，不上传像素；迟到回执由状态机按意图/修订丢弃。

import {
  beginCommit,
  commitRequest,
  createLayoutState,
  nextIntent,
} from "./layout_workspace.js";

/** 建一个排版面板控制器。invoke(name, args) 返回服务命令结果。 */
export function createLayoutPanel({ invoke, status = () => {}, fail = () => {} }) {
  const state = createLayoutState();
  let listCache = { work: [], template: [] };

  async function refreshList(kind) {
    try {
      const result = await invoke("prod_layout_list", { kind });
      listCache[kind] = Array.isArray(result) ? result : [];
      return listCache[kind];
    } catch (error) {
      fail(error);
      return [];
    }
  }

  async function createBlank(width, height, name) {
    const intent = nextIntent(state);
    try {
      const receipt = await invoke("prod_layout_create_blank", {
        width,
        height,
        name,
      });
      // layout_workspace 的 adoptOpen 由调用方按同一意图采纳；这里直接写入等价字段。
      adoptReceipt(intent, receipt);
      status(`已新建排版作品「${name}」`);
      return state.document;
    } catch (error) {
      fail(error);
      return null;
    }
  }

  async function createFromTemplate(templateId, name) {
    const intent = nextIntent(state);
    try {
      const receipt = await invoke("prod_layout_create_from_template", {
        templateId,
        name,
      });
      adoptReceipt(intent, receipt);
      status(`已从模板新建「${name}」`);
      return state.document;
    } catch (error) {
      fail(error);
      return null;
    }
  }

  async function open(assetId) {
    const intent = nextIntent(state);
    try {
      const receipt = await invoke("prod_layout_open", { assetId });
      adoptReceipt(intent, receipt);
      status("已打开排版作品");
      return state.document;
    } catch (error) {
      fail(error);
      return null;
    }
  }

  function adoptReceipt(intent, receipt) {
    if (intent !== state.intent || !receipt) return;
    state.assetId = receipt.assetId || "";
    state.displayName = receipt.displayName || "";
    state.revision = receipt.revision || 0;
    state.document = receipt.document || null;
    state.viewState = receipt.viewState || "";
    state.pending = null;
    state.dirty = false;
    state.intent += 1;
  }

  async function commit(name) {
    const intent = beginCommit(state);
    if (intent === null) return false;
    try {
      const req = commitRequest(state, name);
      const receipt = await invoke("prod_layout_commit", req);
      if (receipt && receipt.revision === state.revision + 1) {
        state.revision = receipt.revision;
        state.pending = null;
        state.dirty = false;
        return true;
      }
      // 修订冲突：作废本次意图，保留草稿供用户重试（不覆盖新画面）。
      state.pending = null;
      fail("排版已由别处更新，请重新打开后再提交");
      return false;
    } catch (error) {
      state.pending = null;
      fail(error);
      return false;
    }
  }

  async function addFrame(name) {
    if (!state.document || !state.assetId) return false;
    try {
      const receipt = await invoke("prod_layout_add_empty_frame", {
        assetId: state.assetId,
        expectedRevision: state.revision,
        name: name || state.displayName,
      });
      // 空框走整份文档提交路径更稳妥：这里仅刷新到新修订。
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      fail(error);
      return false;
    }
  }

  async function saveTemplate(name, options, workId) {
    try {
      const receipt = await invoke("prod_layout_save_template", {
        workId: workId || state.assetId,
        templateId: "",
        name,
        keepBadgeNodes: options?.keepBadgeNodes || [],
        keepNodes: options?.keepNodes || [],
        keepManualOverrides: options?.keepManualOverrides || [],
        fallbackBackground: options?.fallbackBackground ?? null,
      });
      status(`已另存模板「${name}」`);
      await refreshList("template");
      return receipt;
    } catch (error) {
      fail(error);
      return null;
    }
  }

  async function touchView(viewState) {
    if (!state.assetId) return;
    state.viewState = viewState;
    try {
      await invoke("prod_layout_touch_view", {
        assetId: state.assetId,
        viewState,
      });
    } catch (error) {
      fail(error);
    }
  }

  return {
    state,
    listCache: () => listCache,
    refreshList,
    createBlank,
    createFromTemplate,
    open,
    commit,
    addFrame,
    saveTemplate,
    touchView,
  };
}

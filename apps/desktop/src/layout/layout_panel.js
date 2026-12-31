// V3-23 · 排版面板的调用编排（与视图无关的可测逻辑）。
// 把工作区状态机（layout_workspace.js）与服务的 prod_layout_* 命令桥接：
// 新建空白、打开作品/模板、列表、改版提交、另存模板、视图状态更新。
// 所有命令只传版式意图与稳定 ID，不上传像素；迟到回执由状态机按意图/修订丢弃。

import {
  adoptCommit,
  beginCommit,
  commitRequest,
  createLayoutState,
  nextIntent,
  nextNodeId,
} from "./layout_workspace.js";

/** 建一个排版面板控制器。invoke(name, args) 返回服务命令结果。 */
export function createLayoutPanel({ invoke, status = () => {}, fail = () => {}, readCuration = () => null }) {
  const state = createLayoutState();
  let listCache = { work: [], template: [] };
  // V4-19 走查诊断：保留最近一次失败原因，供壳层状态栏透传（不被泛化文案覆盖）。
  let lastFailMessage = "";
  const failWithRecord = (error) => {
    lastFailMessage = typeof error === "string" ? error : String(error?.message ?? error);
    fail(error);
  };

  async function refreshList(kind) {
    try {
      const result = await invoke("prod_layout_list", { kind });
      listCache[kind] = Array.isArray(result) ? result : [];
      return listCache[kind];
    } catch (error) {
      failWithRecord(error);
      return [];
    }
  }

  async function createBlank(width, height, name) {
    const intent = nextIntent(state);
    try {
      const receipt = await invoke("prod_layout_create_blank", {
        req: { width, height, name },
      });
      // layout_workspace 的 adoptOpen 由调用方按同一意图采纳；这里直接写入等价字段。
      adoptReceipt(intent, receipt);
      status(`已新建排版作品「${name}」`);
      return state.document;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  async function createFromTemplate(templateId, name, expectedRevision) {
    const intent = nextIntent(state);
    try {
      const receipt = await invoke("prod_layout_create_from_template", {
        templateId,
        name,
        // V4-20 任务4：卡片展示的已确认修订用于建作；模板已更新时由服务拒绝并刷新。
        expectedRevision: expectedRevision ?? null,
      });
      adoptReceipt(intent, receipt);
      status(`已从模板新建「${name}」`);
      return state.document;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-19 任务2：从随包内置模板新建独立作品（空框版式；示例素材不进新作）。
  async function createBuiltin(templateId, name) {
    const intent = nextIntent(state);
    try {
      const receipt = await invoke("prod_layout_create_builtin", {
        req: { templateId, name },
      });
      adoptReceipt(intent, receipt);
      status(`已从「${receipt?.displayName || name}」开始`);
      return state.document;
    } catch (error) {
      failWithRecord(error);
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
      failWithRecord(error);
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
    state.batchDraft = null;
    state.intent += 1;
  }

  async function commit(name) {
    const intent = beginCommit(state);
    if (intent === null) return false;
    try {
      const req = commitRequest(state, name);
      const receipt = await invoke("prod_layout_commit", { req });
      if (adoptCommit(state, intent, receipt)) return true;
      // 修订冲突或空回执：作废本次意图，保留草稿供重试（不覆盖新画面）。
      if (state.pending?.intent === intent) state.pending = null;
      failWithRecord("排版已由别处更新，请重新打开后再提交");
      return false;
    } catch (error) {
      if (state.pending?.intent === intent) state.pending = null;
      failWithRecord(error);
      return false;
    }
  }

  function cloneDoc(doc) {
    if (typeof structuredClone === "function") return structuredClone(doc);
    return JSON.parse(JSON.stringify(doc));
  }

  // 候选文档确认：不提前改正式文档；仅当回执修订匹配且作品未切换时采纳候选。
  async function commitCandidate(nextDoc, name) {
    if (!state.document || !state.assetId || !nextDoc) return false;
    const assetId = state.assetId;
    const intent = beginCommit(state);
    if (intent === null) return false;
    try {
      const receipt = await invoke("prod_layout_commit", {
        req: {
          assetId,
          expectedRevision: state.pending.revision,
          name: name || state.displayName,
          document: nextDoc,
          viewState: state.viewState,
        },
      });
      if (state.assetId !== assetId || adoptCommit(state, intent, receipt) === false) {
        if (state.pending?.intent === intent) state.pending = null;
        failWithRecord("排版已由别处更新，请重新打开后再提交");
        return false;
      }
      state.document = cloneDoc(nextDoc);
      return true;
    } catch (error) {
      if (state.pending?.intent === intent) state.pending = null;
      failWithRecord(error);
      return false;
    }
  }

  async function addFrame(name) {
    if (!state.document || !state.assetId) return false;
    try {
      const receipt = await invoke("prod_layout_add_empty_frame", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          name: name || state.displayName,
        },
      });
      // 空框走整份文档提交路径更稳妥：这里仅刷新到新修订。
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 取第一个画框节点 ID（供取景/换片走查与单框模板套版）；无画框返回 null。
  function firstFrameId() {
    const walk = (node) => {
      if (!node) return null;
      if (node.kind && typeof node.kind === "object" && "Frame" in node.kind) {
        return node.node_id ?? node.nodeId ?? null;
      }
      for (const child of node.children || []) {
        const found = walk(child);
        if (found !== null) return found;
      }
      return null;
    };
    return walk(state.document?.root);
  }

  // 一步编辑画框：framing（框内取景）与 transform（框外变换）分开的部分更新。
  async function editFrame(nodeId, edit, name) {
    if (!state.document || !state.assetId) return false;
    const target = nodeId ?? firstFrameId();
    if (target === null) {
      failWithRecord("尚无画框可编辑");
      return false;
    }
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_edit_frame", {
        req: {
          assetId,
          expectedRevision: expected,
          nodeId: target,
          edit,
          name: name || state.displayName,
        },
      });
      if (state.assetId !== assetId || state.revision !== expected || !receipt
        || receipt.revision !== expected + 1) {
        failWithRecord("排版已由别处更新，请重新打开后再试");
        if (state.assetId === assetId) {
          await open(assetId).catch(() => {});
        }
        return false;
      }
      await open(assetId);
      return true;
    } catch (error) {
      // V4-19 任务8 · 写入判定失败：恢复最后一次确认文档及画面（重读），
      // 保留原操作可重试；换作品后的迟到回执按资产校验丢弃。
      failWithRecord(error);
      if (state.assetId === assetId) {
        await open(assetId).catch(() => {});
      }
      return false;
    }
  }

  // 换片：把画框绑定整体替换；binding 传 null 表示清空成占位（可撤销）。
  async function replaceBinding(nodeId, binding, name) {
    if (!state.document || !state.assetId) return false;
    const target = nodeId ?? firstFrameId();
    if (target === null) {
      failWithRecord("尚无画框可换片");
      return false;
    }
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_replace_binding", {
        req: {
          assetId,
          expectedRevision: expected,
          nodeId: target,
          binding,
          name: name || state.displayName,
        },
      });
      if (state.assetId !== assetId || state.revision !== expected || !receipt
        || receipt.revision !== expected + 1) {
        failWithRecord("排版已由别处更新，请重新打开后再试");
        return false;
      }
      await open(assetId);
      return true;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 组图套版：把待放栏第 pendingIndex 条放入空框，一步确认。
  async function placePending(pendingIndex, nodeId, binding, name) {
    if (!state.document || !state.assetId) return false;
    const target = nodeId ?? firstFrameId();
    if (target === null) {
      failWithRecord("尚无画框可放入");
      return false;
    }
    try {
      const receipt = await invoke("prod_layout_place_pending", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          pendingIndex,
          nodeId: target,
          binding,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 按内容身份从工作区解析待放栏条目的确切绑定并放入画框（一步确认）。
  async function placePendingByContent(pendingIndex, nodeId, name) {
    if (!state.document || !state.assetId) return false;
    const target = nodeId ?? firstFrameId();
    if (target === null) {
      failWithRecord("尚无画框可放入");
      return false;
    }
    try {
      const receipt = await invoke("prod_layout_place_pending_by_content", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          pendingIndex,
          nodeId: target,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // V4-20 任务6：所选行实际版式预览（PNG 字节；与整幅出片共用求值与编码）。
  async function batchRowPreview(draftId, rowId, longEdge) {
    try {
      return await invoke("prod_layout_batch_row_preview", {
        draftId,
        rowId,
        longEdge: longEdge || 800,
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务6：单行编辑（取景微调/题签覆盖/排除恢复），按期望修订保存。
  async function editBatchRow(draftId, expectedRevision, rowId, edit) {
    try {
      const draft = await invoke("prod_layout_batch_edit_row", {
        req: { draftId, expectedRevision, rowId, edit },
      });
      if (!draft) return null;
      state.batchDraft = draft;
      return draft;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务6：单行来源重试（重新解析确切文件与修法）。
  async function retryBatchRow(draftId, expectedRevision, rowId) {
    try {
      const draft = await invoke("prod_layout_batch_retry_row", {
        draftId,
        expectedRevision,
        rowId,
      });
      if (!draft) return null;
      state.batchDraft = draft;
      return draft;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务6：单行重连原片（字节身份一致才迁移来源并重试）。
  async function relinkBatchRow(draftId, expectedRevision, rowId, candidatePath) {
    try {
      const draft = await invoke("prod_layout_batch_relink_row", {
        draftId,
        expectedRevision,
        rowId,
        candidatePath,
      });
      if (!draft) return null;
      state.batchDraft = draft;
      return draft;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务7：生成作品（事务化；无效行暂缓并保留原因；重复确认查回原作品）。
  async function confirmBatchDraft(draftId, expectedRevision, rowIds, namePrefix) {
    try {
      const report = await invoke("prod_layout_batch_confirm", {
        req: {
          draftId,
          expectedRevision,
          rowIds: Array.isArray(rowIds) ? rowIds : [],
          namePrefix: namePrefix || "套版",
        },
      });
      if (!report) return null;
      if (report.draft) state.batchDraft = report.draft;
      return report;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务7：整批撤回一次创建（另有独立编辑时列出受影响作品并保留整次创建）。
  async function withdrawBatch(draftId, expectedRevision, creationId) {
    try {
      const report = await invoke("prod_layout_batch_withdraw", {
        draftId,
        expectedRevision,
        creationId,
      });
      if (!report) return null;
      if (report.draft) state.batchDraft = report.draft;
      return report;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务5：把选片范围（或当前待放栏＝命名组图确认结果）投影成有序来源条目。
  async function batchSourcePhotos(source) {
    if (source === "pending") {
      const pending = Array.isArray(state.document?.pending) ? state.document.pending : [];
      if (pending.length === 0) {
        failWithRecord("当前作品没有待放照片：先从选片带入或完成组图交接");
        return null;
      }
      // 统一成待放条目契约（camelCase）；核心仍按 snake_case/ camelCase 双收。
      return pending.map((photo) => ({
        contentId: photo.contentId ?? photo.content_id ?? "",
        variantId: photo.variantId ?? photo.variant_id ?? "",
        revision: photo.revision ?? 0,
        displayName: photo.displayName ?? photo.display_name ?? "",
        itemId: photo.itemId ?? photo.item_id ?? "",
        sourcePhotoId: photo.sourcePhotoId ?? photo.source_photo_id ?? "",
        sourceRevision: photo.sourceRevision ?? photo.source_revision ?? photo.revision ?? 0,
        verified: photo.verified !== false,
        unavailableReason: photo.unavailableReason ?? photo.unavailable_reason ?? "",
      }));
    }
    const view = await readCuration();
    if (!view || !Array.isArray(view.entries) || view.entries.length === 0) {
      failWithRecord("选片范围为空，没有可套版的照片");
      return null;
    }
    const selected = view.selectedIds ? new Set(view.selectedIds) : null;
    const chosen = selected && selected.size > 0
      ? view.entries.filter((e) => selected.has(e.photoId))
      : view.entries;
    const photos = chosen.map((e) => {
      const contentId = e.contentId ?? e.content_id ?? "";
      const variantId = e.variantId ?? e.variant_id ?? "";
      const revision = e.revision ?? 0;
      const sourcePhotoId = e.photoId ?? e.photo_id ?? "";
      return {
        contentId,
        variantId,
        revision,
        displayName: e.displayName ?? e.display_name ?? e.name ?? "",
        itemId: e.itemId ?? e.item_id ?? `${sourcePhotoId}:${variantId}:${revision}`,
        sourcePhotoId,
        sourceRevision: revision,
        verified: e.usable === false ? false : true,
        unavailableReason: e.usable === false ? (e.reason ?? "curation.unverified") : "",
      };
    }).filter((p) => p.contentId);
    if (photos.length === 0) {
      failWithRecord("选片条目缺少内容身份，无法套版");
      return null;
    }
    return photos;
  }

  // V4-20 任务5：从单框模板与有序来源建立持久套版草稿（每行按确切文件/修法解析）。
  async function createBatchDraft(templateId, expectedTemplateRevision, options = {}) {
    const source = options?.source === "pending" ? "pending" : "curation";
    try {
      const photos = await batchSourcePhotos(source);
      if (!photos) return null;
      const draft = await invoke("prod_layout_batch_create", {
        req: {
          templateId,
          expectedTemplateRevision,
          scope: source,
          photos,
        },
      });
      if (!draft) return null;
      state.batchDraft = draft;
      status(`已保存套版草稿：${Array.isArray(draft.rows) ? draft.rows.length : 0} 行`);
      return draft;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务5：读取已保存套版草稿（原确认输入原样返回）。
  async function openBatchDraft(draftId) {
    try {
      const draft = await invoke("prod_layout_batch_open", { draftId });
      if (!draft) return null;
      state.batchDraft = draft;
      return draft;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  async function listBatchDrafts() {
    try {
      const drafts = await invoke("prod_layout_batch_list");
      return Array.isArray(drafts) ? drafts : [];
    } catch (error) {
      failWithRecord(error);
      return [];
    }
  }

  async function saveBatchDraft(draft, expectedRevision) {
    try {
      const saved = await invoke("prod_layout_batch_save", {
        draft,
        expectedRevision,
      });
      if (saved) state.batchDraft = saved;
      return saved || null;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  async function deleteBatchDraft(draftId, expectedRevision) {
    try {
      const receipt = await invoke("prod_layout_batch_delete", { draftId, expectedRevision });
      return receipt?.ok === true;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 从选片/组图范围带入待放栏：只写身份投影，一次修订；按确认顺序。
  // readCuration() 返回 { entries, selectedIds }；未勾选时带入全部可见条目。
  async function bringFromCuration(name) {
    if (!state.document || !state.assetId) {
      failWithRecord("先新建或打开一件排版作品");
      return false;
    }
    const view = await readCuration();
    if (!view || !Array.isArray(view.entries) || view.entries.length === 0) {
      failWithRecord("选片范围为空，没有可放入的照片");
      return false;
    }
    const selected = view.selectedIds ? new Set(view.selectedIds) : null;
    const chosen = selected && selected.size > 0
      ? view.entries.filter((e) => selected.has(e.photoId))
      : view.entries;
    // contentId 必须是内容摘要身份（换片核验依赖它），不能用工作区 photoId 兜底。
    // itemId/sourcePhotoId 冻结来源条目身份：同一原片两修法各占一项，换片后可找回。
    const photos = chosen.map((e) => {
      const contentId = e.contentId ?? e.content_id ?? "";
      const variantId = e.variantId ?? e.variant_id ?? "";
      const revision = e.revision ?? 0;
      const sourcePhotoId = e.photoId ?? e.photo_id ?? "";
      return {
        contentId,
        variantId,
        revision,
        displayName: e.displayName ?? e.display_name ?? e.name ?? "",
        itemId: e.itemId ?? e.item_id ?? `${sourcePhotoId}:${variantId}:${revision}`,
        sourcePhotoId,
        sourceRevision: revision,
        verified: e.usable === false ? false : true,
        unavailableReason: e.usable === false ? (e.reason ?? "curation.unverified") : "",
      };
    }).filter((p) => p.contentId);
    if (photos.length === 0) {
      failWithRecord("选片条目缺少内容身份，无法放入");
      return false;
    }
    try {
      const receipt = await invoke("prod_layout_add_pending_batch", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          photos,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        status(`已带入 ${photos.length} 张到待放栏`);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // V4-20 任务3：模板留用选项的请求体（预览与确认共用同一服务端派生入口）。
  function templateReq(name, options, workId) {
    return {
      workId: workId || state.assetId,
      expectedWorkRevision: options?.expectedWorkRevision ?? state.revision,
      templateId: options?.templateId || "",
      expectedTemplateRevision: options?.expectedTemplateRevision ?? 0,
      name,
      keepBadgeNodes: options?.keepBadgeNodes || [],
      keepNodes: options?.keepNodes || [],
      keepManualOverrides: options?.keepManualOverrides || [],
      fallbackBackground: options?.fallbackBackground ?? null,
    };
  }

  // 另存模板前预览清理结果（不写盘）：返回派生清单与作品/目标模板修订供确认面板核对。
  async function previewTemplate(options, workId) {
    try {
      return await invoke("prod_layout_preview_template", {
        req: templateReq(state.displayName || "模板预览", options, workId),
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  async function saveTemplate(name, options, workId) {
    try {
      const receipt = await invoke("prod_layout_save_template", {
        req: templateReq(name, options, workId),
      });
      status(`已另存模板「${name}」`);
      await refreshList("template");
      return receipt;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务4：编辑本机标识节点（位置/尺寸/旋转/显隐/锁定），一步确认。
  async function editBadge(nodeId, edit) {
    if (!state.document || !state.assetId) return false;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_edit_badge", {
        req: { assetId, expectedRevision: expected, nodeId, edit, name: state.displayName },
      });
      if (receipt?.ok !== true || state.assetId !== assetId) return false;
      await open(assetId);
      return true;
    } catch (error) {
      failWithRecord(error);
      if (state.assetId === assetId) await open(assetId).catch(() => {});
      return false;
    }
  }

  // V4-20 任务4：模板重命名（按期望修订追加，身份不变）。
  async function renameTemplate(templateId, expectedRevision, name) {
    try {
      const receipt = await invoke("prod_layout_rename_template", {
        templateId,
        expectedRevision,
        name,
      });
      if (receipt?.ok !== true) return null;
      await refreshList("template");
      return receipt;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务4：个人模板清理后小图（PNG 字节；旧模板从清理后派生场景渲染）。
  async function templateThumbnail(templateId, longEdge) {
    try {
      return await invoke("prod_layout_template_thumbnail", {
        req: { templateId, longEdge: longEdge || 320 },
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务3：旧模板清理预览（只读）——仍含照片引用时给出清理后可复用文档与清单。
  async function previewTemplateCleanup(templateId, expectedRevision) {
    try {
      return await invoke("prod_layout_preview_template_cleanup", {
        templateId,
        expectedRevision,
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务3：确认清理旧模板（按期望修订追加一步）。
  async function cleanTemplate(templateId, expectedRevision, name) {
    try {
      const receipt = await invoke("prod_layout_clean_template", {
        templateId,
        expectedRevision,
        name: name || "",
      });
      await refreshList("template");
      return receipt;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务3：导入本机标识（受管素材）并加入作品，一步确认。
  async function importBadge(sourcePath, transform) {
    if (!state.document || !state.assetId) return null;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_import_badge", {
        req: {
          assetId,
          expectedRevision: expected,
          sourcePath,
          x: Math.round(Number(transform?.x ?? 0)),
          y: Math.round(Number(transform?.y ?? 0)),
          width: Math.max(1, Math.round(Number(transform?.width ?? 240))),
          height: Math.max(1, Math.round(Number(transform?.height ?? 80))),
          name: state.displayName,
        },
      });
      if (receipt?.ok !== true || state.assetId !== assetId) return null;
      await open(assetId);
      return receipt.nodeId ?? null;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务3：本机标识逐个核验（只读）——受管素材是否在位且内容身份一致。
  async function badgeResolution() {
    if (!state.assetId) return [];
    try {
      const rows = await invoke("prod_layout_badge_resolution", { assetId: state.assetId });
      return Array.isArray(rows) ? rows : [];
    } catch (error) {
      failWithRecord(error);
      return [];
    }
  }

  // V4-20 任务3：从原文件恢复同一标识对象（内容身份一致才接回）。
  async function restoreBadge(nodeId, candidatePath) {
    if (!state.assetId) return false;
    try {
      const receipt = await invoke("prod_layout_restore_badge", {
        assetId: state.assetId,
        nodeId,
        candidatePath,
      });
      return receipt?.ok === true;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 首建规则网格：从工作区解析待放栏来源，按确认顺序分格。
  async function buildGrid({ rows, columns, margin, gutter }, name) {
    if (!state.document || !state.assetId) return null;
    try {
      const receipt = await invoke("prod_layout_build_grid_from_source", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          rows: rows || 3,
          columns: columns || 3,
          margin: margin || 0,
          gutter: gutter || 0,
          name: name || state.displayName,
        },
      });
      if (receipt) {
        await open(state.assetId);
        status(`已生成 ${rows || 3}×${columns || 3} 网格`);
      }
      return receipt;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // 重排选中画框：按中心位置落格。nodeIds 与 slotTransforms 一一对应。
  async function rearrange(nodeIds, slotTransforms, name) {
    if (!state.document || !state.assetId) return false;
    try {
      const receipt = await invoke("prod_layout_rearrange", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          nodeIds,
          slotTransforms,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 接纳排版工作票：冻结场景 + 共享对象校验后落盘。
  async function acceptTicket(ticket, available) {
    try {
      const receipt = await invoke("prod_layout_accept_ticket", { req: { ticket, available } });
      return receipt?.ok === true;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 列出未结算工作票（重开续跑入口）。
  async function tickets() {
    try {
      const list = await invoke("prod_layout_tickets");
      return Array.isArray(list) ? list : [];
    } catch (error) {
      failWithRecord(error);
      return [];
    }
  }

  // 推进工作票一行：start/publish/fail/cancel/resume。
  async function advanceTicket(batchId, action, rowId, extra = {}) {
    try {
      const ticket = await invoke("prod_layout_advance_ticket", {
        req: {
          batchId,
          action,
          rowId: rowId ?? null,
          bytes: extra.bytes || 0,
          reason: extra.reason || "",
        },
      });
      return ticket || null;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // 调整切片出片顺序（一步确认）：order 为位置索引排列。
  async function setSliceOrder(order, name) {
    if (!state.document || !state.assetId) return false;
    try {
      const receipt = await invoke("prod_layout_set_slice_order", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          order,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 写入切片设置（一步确认）。
  // V4-20 任务10：应用完整切片设置（裁切、切线、留隙与行列）；改行列须带 renumber 确认。
  async function setSliceSettings(settings, renumber, name) {
    if (!state.document || !state.assetId) return false;
    try {
      const receipt = await invoke("prod_layout_set_slice_settings", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          settings,
          renumber: renumber === true,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // V4-20 任务10：切片预检（只读）——可行返回各片矩形与顺序；冲突返回受影响格/切线位置。
  async function slicePreflight(longEdge, baseName) {
    if (!state.assetId) return null;
    try {
      return await invoke("prod_layout_slice_preflight", {
        assetId: state.assetId,
        longEdge: longEdge || 1600,
        baseName: baseName || "拼图",
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务10：可见跨格前景的覆盖叠加预览（与切片检查共用画布）。
  async function foregroundOverlays() {
    if (!state.assetId) return [];
    try {
      const rows = await invoke("prod_layout_foreground_overlays", { assetId: state.assetId });
      return Array.isArray(rows) ? rows : [];
    } catch (error) {
      failWithRecord(error);
      return [];
    }
  }

  async function setSlices(rows, columns, gutter, name) {
    if (!state.document || !state.assetId) return false;
    try {
      const receipt = await invoke("prod_layout_set_slices", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          rows: rows || 3,
          columns: columns || 3,
          gutter: gutter || 0,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // FIX10：只读检查当前作品/代表性画框的实际画面（与整幅出片同求值，不写档）。
  async function inspectFrame(nodeId, longEdge = 800) {
    if (!state.assetId) return null;
    try {
      return await invoke("prod_layout_inspect_frame", {
        req: {
          assetId: state.assetId,
          nodeId: nodeId ?? null,
          longEdge: Math.max(1, longEdge || 800),
        },
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // 切片出片计划预检（只读）：返回目标尺寸、整数矩形、出片顺序与命名。
  async function slicePlan(longEdge, baseName) {
    if (!state.assetId) return null;
    try {
      return await invoke("prod_layout_slice_plan", {
        assetId: state.assetId,
        longEdge: longEdge || 1600,
        baseName: baseName || "拼图",
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V3-27：整幅出片预检（只读）：返回目标尺寸、实际文件名与冻结引用摘要。
  // V4-20 任务11：出片预检（whole 整幅 / slice 切片）：服务端核对场景、目标矩形、
  // 格式、目录身份与文件名，返回绑定这些内容的确认凭证。
  async function exportPrecheck(targetDir, longEdge, format, baseName, mode) {
    if (!state.assetId) {
      failWithRecord("先新建或打开作品");
      return null;
    }
    try {
      return await invoke("prod_layout_export_precheck", {
        req: {
          assetId: state.assetId,
          targetDir,
          longEdge: longEdge || 1600,
          format: format || "png",
          baseName: baseName || state.displayName || "作品",
          mode: mode === "slice" ? "slice" : "whole",
        },
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V3-27：整幅出片：冻结当前作品、素材与字形后逐行发布，返回最新票。
  // V4-20：带预检确认凭证时按凭证核对内容/目录/文件名（过期由服务拒绝，不覆盖原文件）。
  async function exportWhole(targetDir, longEdge, format, baseName, preflight) {
    if (!state.assetId) {
      failWithRecord("先新建或打开作品");
      return null;
    }
    const req = {
      assetId: state.assetId,
      targetDir,
      longEdge: longEdge || 1600,
      format: format || "png",
      baseName: baseName || state.displayName || "作品",
    };
    if (preflight && typeof preflight === "object" && preflight.preflightKey) {
      req.mode = preflight.mode === "slice" ? "slice" : "whole";
      req.preflightKey = preflight.preflightKey;
      req.fileName = preflight.fileName ?? "";
      req.documentKey = preflight.documentKey ?? "";
      req.directoryKey = preflight.directoryKey ?? "";
      if (preflight.mode === "slice" && Array.isArray(preflight.rows)) {
        req.fileNames = preflight.rows.map((row) => String(row.fileName ?? ""));
      }
    }
    try {
      return await invoke("prod_layout_export_start", { req });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务12：套版草稿逐行出片（按预检凭证冻结每行自己的场景并逐行写出）。
  async function exportBatch(draftId, targetDir, longEdge, format, baseName, preflight) {
    const rows = Array.isArray(preflight?.rows) ? preflight.rows : [];
    try {
      return await invoke("prod_layout_batch_export_start", {
        req: {
          draftId,
          targetDir,
          longEdge: longEdge || 1600,
          format: format || "png",
          baseName: baseName || "套版",
          preflightKey: String(preflight?.preflightKey ?? ""),
          fileNames: rows.map((row) => String(row.fileName ?? "")),
          documentKey: String(preflight?.documentKey ?? ""),
          directoryKey: String(preflight?.directoryKey ?? ""),
        },
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务11：套版草稿逐行出片预检（只读）——实际导出行、编号空位、受阻与命名。
  async function batchExportPreflight(draftId, targetDir, longEdge, format, baseName) {
    try {
      return await invoke("prod_layout_batch_export_preflight", {
        req: {
          draftId,
          targetDir,
          longEdge: longEdge || 1600,
          format: format || "png",
          baseName: baseName || "套版",
        },
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务13：可续停止 / 只读状态核对 / 只补结算 / 解除停止并续跑。
  async function exportStop(batchId) {
    try {
      return await invoke("prod_layout_export_stop", { batchId });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  async function exportStatus(batchId) {
    try {
      return await invoke("prod_layout_export_status", { batchId });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  async function exportReconcile(batchId) {
    try {
      return await invoke("prod_layout_export_reconcile", { batchId });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  async function exportResume(batchId) {
    try {
      return await invoke("prod_layout_export_resume", { batchId });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V3-27：重开后核对并续跑未结算的排版出片票（已发布行只补结算）。
  async function exportContinue(batchId) {
    try {
      return await invoke("prod_layout_export_continue", { batchId });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务8：列出来源框按确切来源修法可用的蒙版候选（主体覆盖 + 离线手绘蒙版），
  // 带覆盖预览、裁后坐标包围盒、初始位置与作品修订/绑定身份；失败返回空清单。
  async function foregroundCandidates(frameId) {
    if (!state.assetId) return null;
    try {
      const result = await invoke("prod_layout_foreground_candidates", {
        assetId: state.assetId,
        frameId,
      });
      if (Array.isArray(result)) {
        // 兼容旧后端：补上当前作品身份，界面按过期核验丢弃。
        return {
          assetId: state.assetId,
          revision: state.revision,
          frameId,
          bindingKey: "",
          candidates: result,
          note: "",
        };
      }
      return result && typeof result === "object" ? result : null;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务8：逐个核验作品里的跨格前景（覆盖对象与映射是否仍可解释）。
  async function foregroundDiagnostics() {
    if (!state.assetId) return [];
    try {
      const rows = await invoke("prod_layout_foreground_diagnostics", { assetId: state.assetId });
      return Array.isArray(rows) ? rows : [];
    } catch (error) {
      failWithRecord(error);
      return [];
    }
  }

  // 从来源框 adopted 覆盖对象生成跨格前景（一步确认）。
  // binding/mask/shadow 由调用方按确切来源修订与已核验覆盖对象组装；
  // expectedRevision 可为候选取得时的作品修订（过期由服务拒绝，不改作品）。
  async function adoptForeground(sourceFrameId, binding, mask, shadow, name, expectedRevision) {
    if (!state.document || !state.assetId) return null;
    try {
      const receipt = await invoke("prod_layout_adopt_foreground", {
        req: {
          assetId: state.assetId,
          expectedRevision: expectedRevision ?? state.revision,
          sourceFrameId,
          binding,
          mask,
          shadow: shadow ?? null,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return receipt;
      }
      return null;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // 独立编辑前景变换（移动/缩放/旋转），一步确认。
  async function editForeground(nodeId, transform, name) {
    if (!state.document || !state.assetId) return false;
    try {
      const receipt = await invoke("prod_layout_edit_foreground", {
        req: {
          assetId: state.assetId,
          expectedRevision: state.revision,
          nodeId,
          edit: transform,
          name: name || state.displayName,
        },
      });
      if (receipt && receipt.revision === state.revision + 1) {
        await open(state.assetId);
        return true;
      }
      return false;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // 调整选中画框层序：一次重排形成一步历史。先构造候选文档，确认成功后才更新正式文档。
  async function moveLayer(sourceId, orderedIds, name) {
    if (!state.document || !state.assetId || !orderedIds) return false;
    const current = state.document.root?.children ?? [];
    const currentIds = current.map((n) => n.node_id ?? n.nodeId);
    if (orderedIds.length !== current.length) return false;
    if (orderedIds.every((id, index) => id === currentIds[index])) return false;
    const next = cloneDoc(state.document);
    const byId = new Map(next.root.children.map((n) => [n.node_id ?? n.nodeId, n]));
    const ordered = orderedIds.map((id) => byId.get(id)).filter(Boolean);
    if (ordered.length !== current.length) return false;
    next.root.children = ordered;
    return commitCandidate(next, name || state.displayName);
  }

  // 撤销／重做一步：服务返回恢复后的完整作品快照；栈空返回 false（按钮应禁用）。
  async function navigate(direction, name) {
    if (!state.document || !state.assetId) return false;
    const assetId = state.assetId;
    const expected = state.revision;
    const intent = nextIntent(state);
    try {
      const receipt = await invoke("prod_layout_navigate", {
        assetId,
        expectedRevision: expected,
        direction,
      });
      if (intent !== state.intent) return false; // 切作品/重开：丢弃迟到回执
      if (state.assetId !== assetId || state.revision !== expected) return false;
      if (!receipt) return false;
      adoptReceipt(intent, receipt);
      status(direction === "undo" ? "已撤销一步" : "已重做一步");
      return true;
    } catch (error) {
      failWithRecord(error);
      return false;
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
      failWithRecord(error);
    }
  }

  // V3-23/2.3 · 文字装配：调 Core Text，返回布局记录；缺字/回退供 UI 提示。
  async function assembleGlyphs({ lines, fontFamily, fontSize, maxWidth }) {
    try {
      const layout = await invoke("prod_layout_glyphs", {
        req: {
          lines,
          fontFamily: fontFamily || "system",
          fontSize: fontSize || 24,
          maxWidth: maxWidth || 640,
        },
      });
      return layout;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  /** 给作品加一个文字层：先装配字形确认无缺字，再改文档并提交一步。 */
  async function addTextLayer({ text, fontFamily, fontSize, x, y, width, height }) {
    if (!state.document || !state.assetId) return null;
    const lines = String(text || "").split("\n");
    const layout = await assembleGlyphs({
      lines,
      fontFamily,
      fontSize,
      maxWidth: width || 640,
    });
    if (!layout) return null;
    // 缺字/装配器不可用时先返回给 UI 提示，不直接落一个错题签。
    if (layout.missingGlyphs > 0) return { ok: false, reason: "missingGlyphs", layout };
    const nodeId = nextNodeId(state.document);
    const next = cloneDoc(state.document);
    next.root.children.push({
      node_id: nodeId,
      name: `文字 ${nodeId}`,
      // 与 Core serde 同形：snake_case 字段 + 大写枚举变体名。
      kind: {
        Text: {
          lines,
          font_family: fontFamily || "system",
          font_weight: 400,
          font_size: fontSize || 24,
          letter_spacing_permille: 0,
          line_height_permille: 1200,
          color: { r: 1, g: 1, b: 1 },
          align: "Left",
          wrap: true,
        },
      },
      transform: {
        x: x || 0,
        y: y || 0,
        width: width || 640,
        height: height || 80,
        angle_millideg: 0,
        flip_h: false,
        flip_v: false,
      },
      visible: true,
      locked: false,
      children: [],
    });
    if (!(await commitCandidate(next, state.displayName))) return null;
    return { ok: true, nodeId, layout };
  }

  // V4-19 任务4/5：待放栏逐条解析诊断（只读）——可否解析与稳定失联原因。
  async function pendingResolution() {
    if (!state.assetId) return [];
    try {
      const rows = await invoke("prod_layout_pending_resolution", { assetId: state.assetId });
      return Array.isArray(rows) ? rows : [];
    } catch (error) {
      failWithRecord(error);
      return [];
    }
  }

  // V4-19 任务5：已放框逐个核验（只读）——缺件原因与来源路径。
  async function frameResolution() {
    if (!state.assetId) return [];
    try {
      const rows = await invoke("prod_layout_frame_resolution", { assetId: state.assetId });
      return Array.isArray(rows) ? rows : [];
    } catch (error) {
      failWithRecord(error);
      return [];
    }
  }

  // V4-19 任务5：核验重连——候选路径字节与内容身份一致才接回（修法不变）。
  async function relinkSource(pendingIndex, nodeId, candidatePath) {
    if (!state.assetId) return false;
    const assetId = state.assetId;
    try {
      const receipt = await invoke("prod_layout_relink_source", {
        req: {
          assetId,
          pendingIndex: pendingIndex ?? null,
          nodeId: nodeId ?? null,
          candidatePath,
        },
      });
      return receipt?.ok === true && state.assetId === assetId;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // V4-19 任务5：显式换片——把待放条目改绑另一张已确认照片（一步确认）。
  async function replacePending(pendingIndex, binding) {
    if (!state.document || !state.assetId) return false;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_replace_pending", {
        req: {
          assetId,
          expectedRevision: expected,
          pendingIndex,
          binding,
          name: state.displayName,
        },
      });
      if (receipt?.ok !== true || state.assetId !== assetId) return false;
      await open(assetId);
      return true;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // V4-19 任务6：「放入照片」自动落位（一次确认）——优先指定空框，
  // 其次对象顺序第一个空框，无空框时错开新建框。指定的框已有内容时
  // 返回 layout.frame_occupied，由界面走预览换片。
  async function placeAuto(pendingIndex, preferredNodeId) {
    if (!state.document || !state.assetId) return null;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const report = await invoke("prod_layout_place_auto", {
        req: {
          assetId,
          expectedRevision: expected,
          pendingIndex: pendingIndex ?? null,
          preferredNodeId: preferredNodeId ?? null,
          name: state.displayName,
        },
      });
      if (state.assetId !== assetId || state.revision !== expected) return null;
      await open(assetId);
      return report;
    } catch (error) {
      // 框已占用原样抛给调用方（走预览换片），其余按失败提示。
      const code = typeof error === "string" ? error : (error?.message ?? "");
      if (code.includes("layout.frame_occupied")) throw error;
      failWithRecord(error);
      return null;
    }
  }

  // V4-19 任务6：指定框预览换片（确认后调用）——保留外框、样式与蒙版。
  async function replaceFrameFromPending(pendingIndex, nodeId) {
    if (!state.document || !state.assetId) return false;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_replace_frame_from_pending", {
        req: {
          assetId,
          expectedRevision: expected,
          pendingIndex,
          nodeId,
          name: state.displayName,
        },
      });
      if (receipt?.ok !== true || state.assetId !== assetId) return false;
      await open(assetId);
      return true;
    } catch (error) {
      failWithRecord(error);
      return false;
    }
  }

  // V4-19 任务9：加入基础装饰形状（默认画布中央，可再拖动改位）。
  async function addShape(kind) {
    if (!state.document || !state.assetId) return null;
    const assetId = state.assetId;
    const expected = state.revision;
    const doc = state.document;
    const cw = doc.canvasWidth ?? doc.canvas_width ?? 1920;
    const ch = doc.canvasHeight ?? doc.canvas_height ?? 1080;
    const width = kind === "line" ? 400 : Math.round(cw / 6);
    const height = kind === "line" ? 4 : Math.round(ch / 8);
    const req = {
      assetId,
      expectedRevision: expected,
      kind,
      x: Math.round((cw - width) / 2),
      y: Math.round((ch - height) / 2),
      width,
      height,
      // 矩形/椭圆默认带填充；线条默认白描边。
      fillColor: kind === "line" ? null : "#ffffff",
      strokeColor: kind === "line" ? "#ffffff" : null,
      strokePermille: kind === "line" ? 40 : 0,
      name: state.displayName,
    };
    try {
      const receipt = await invoke("prod_layout_add_shape", { req });
      if (receipt?.ok !== true || state.assetId !== assetId) return null;
      await open(assetId);
      return receipt.nodeId ?? null;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-19 任务9：编辑文字节点（内容/样式/位置），一次确认。
  async function editText(nodeId, edit) {
    if (!state.document || !state.assetId) return false;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_edit_text", {
        req: { assetId, expectedRevision: expected, nodeId, edit, name: state.displayName },
      });
      if (receipt?.ok !== true || state.assetId !== assetId) return false;
      await open(assetId);
      return true;
    } catch (error) {
      failWithRecord(error);
      if (state.assetId === assetId) await open(assetId).catch(() => {});
      return false;
    }
  }

  // V4-19 任务9：编辑形状节点（外观/位置/显隐），一次确认。
  async function editShape(nodeId, edit) {
    if (!state.document || !state.assetId) return false;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_edit_shape", {
        req: { assetId, expectedRevision: expected, nodeId, edit, name: state.displayName },
      });
      if (receipt?.ok !== true || state.assetId !== assetId) return false;
      await open(assetId);
      return true;
    } catch (error) {
      failWithRecord(error);
      if (state.assetId === assetId) await open(assetId).catch(() => {});
      return false;
    }
  }

  // V4-20 任务2：题签字段解析回执（只读）：从来源框绑定读实际 EXIF，
  // 回执绑定作品/修订/来源框/绑定/请求代次，供界面丢弃迟到或换片后的过期结果。
  async function captionResolve(nodeId, generation) {
    if (!state.assetId) return null;
    try {
      return await invoke("prod_layout_caption_resolve", {
        req: { assetId: state.assetId, nodeId, generation },
      });
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务1：从指定来源画框添加拍摄信息题签（默认字段与默认文字样式），一步确认。
  async function addCaption(sourceFrameId, transform) {
    if (!state.document || !state.assetId) return null;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_add_caption", {
        req: {
          assetId,
          expectedRevision: expected,
          sourceFrameId,
          x: Math.round(Number(transform?.x ?? 0)),
          y: Math.round(Number(transform?.y ?? 0)),
          width: Math.max(1, Math.round(Number(transform?.width ?? 360))),
          height: Math.max(1, Math.round(Number(transform?.height ?? 64))),
          name: state.displayName,
        },
      });
      if (receipt?.ok !== true || state.assetId !== assetId) return null;
      await open(assetId);
      return receipt.nodeId ?? null;
    } catch (error) {
      failWithRecord(error);
      return null;
    }
  }

  // V4-20 任务1：编辑题签节点（来源框/字段/样式/缺失策略/位置），一步确认。
  async function editCaption(nodeId, edit) {
    if (!state.document || !state.assetId) return false;
    const assetId = state.assetId;
    const expected = state.revision;
    try {
      const receipt = await invoke("prod_layout_edit_caption", {
        req: { assetId, expectedRevision: expected, nodeId, edit, name: state.displayName },
      });
      if (receipt?.ok !== true || state.assetId !== assetId) return false;
      await open(assetId);
      return true;
    } catch (error) {
      failWithRecord(error);
      if (state.assetId === assetId) await open(assetId).catch(() => {});
      return false;
    }
  }

  return {
    state,
    lastFail: () => lastFailMessage,
    listCache: () => listCache,
    refreshList,
    createBlank,
    createBuiltin,
    createFromTemplate,
    open,
    commit,
    addFrame,
    firstFrameId,
    editFrame,
    replaceBinding,
    placePending,
    placePendingByContent,
    bringFromCuration,
    saveTemplate,
    previewTemplate,
    previewTemplateCleanup,
    cleanTemplate,
    importBadge,
    badgeResolution,
    restoreBadge,
    editBadge,
    renameTemplate,
    templateThumbnail,
    createBatchDraft,
    openBatchDraft,
    listBatchDrafts,
    saveBatchDraft,
    deleteBatchDraft,
    batchRowPreview,
    editBatchRow,
    retryBatchRow,
    relinkBatchRow,
    confirmBatchDraft,
    withdrawBatch,
    acceptTicket,
    tickets,
    advanceTicket,
    setSliceOrder,
    setSliceSettings,
    slicePreflight,
    foregroundOverlays,
    setSlices,
    slicePlan,
    inspectFrame,
    exportPrecheck,
    exportWhole,
    batchExportPreflight,
    exportBatch,
    exportContinue,
    exportStop,
    exportStatus,
    exportReconcile,
    exportResume,
    foregroundCandidates,
    foregroundDiagnostics,
    adoptForeground,
    editForeground,
    buildGrid,
    rearrange,
    moveLayer,
    navigate,
    touchView,
    assembleGlyphs,
    addTextLayer,
    pendingResolution,
    frameResolution,
    relinkSource,
    replacePending,
    placeAuto,
    replaceFrameFromPending,
    addShape,
    editText,
    editShape,
    addCaption,
    editCaption,
    captionResolve,
  };
}

import { defaultCompareSides, resolveCompareSides, swapCompareSides } from "../shared/compare_sides.js";
import { directJpegFor } from "../culling/pairing_view.js";
import { classifyCullingKey } from "../culling/culling_keys.js";
import { withFrameAck } from "../shared/frame_ack.js";
import { regionForZoom } from "../shared/zoom_view.js";
import {
  directFailureNote, directLeftLabel, directReasonText, directRightLabel,
} from "./direct_source.js";
import {
  clampFraction,
  createSplitCompareState,
  fractionFromPointer,
  setTemporary,
  splitRegions,
} from "../culling/split_compare.js";

export function createComparisonController({
  document, window, invoke, openTopLayer, closeTopLayer, readContext, readHistory,
  displayReqFields, activateGroupPhoto, adoptVariantReceipt, returnFromCompare,
  onViewChange, status, fail, clearError, fix02,
  readMarkLabel, onMarkPhoto, onUndoMarks, onOverlayChange = null,
}) {
  const variantPair = document.getElementById("variant-pair");
  let variantSession = null;
  let variantOutputs = null;
  let compareIntent = [0, 0];
  let compareLeft = null;
  let compareRight = null;
  let photoCompare = null;
  let split = createSplitCompareState();

  // 并排比较帧：4B LE 元数据长度 + JSON + 紧凑 RGBA8，元数据自带会话／侧别／意图。
  // 与画布帧同布局，但归属字段不同，版本独立；绘制前必须逐项复核本次开场归属。
  function decodeCompareFrame(buf, expected) {
    const view = new DataView(buf);
    if (buf.byteLength < 4) throw new Error("frame_truncated_header");
    const metaLen = view.getUint32(0, true);
    if (metaLen === 0 || metaLen > 64 * 1024 || 4 + metaLen >= buf.byteLength) {
      throw new Error("frame_meta_size");
    }
    const meta = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, metaLen)));
    if (meta.version !== 1) throw new Error("frame_version");
    // V3-03/3.3：比较帧也携带目标色彩空间；srgb/display-p3 都合法，未知拒收。
    if (meta.colorSpace !== "srgb" && meta.colorSpace !== "display-p3") {
      throw new Error("frame_color_space");
    }
    if (!meta.width || !meta.height) throw new Error("frame_dimension");
    // 归属门禁：会话、侧别、意图都必须是发起时捕获的同一份，拒绝旧帧与串侧帧。
    if (meta.sessionId !== expected.sessionId) throw new Error("compare_stale_session");
    if (meta.side !== expected.side) throw new Error("compare_wrong_side");
    if (meta.intent !== expected.intent) throw new Error("compare_stale_intent");
    // V3-03/3.4：换屏后旧环境的比较帧即使会话/侧别/意图都对也要丢弃。
    if ((meta.displayGeneration ?? 0) !== (expected.displayGeneration ?? 0)) {
      throw new Error("compare_stale_display");
    }
    const need = meta.width * meta.height * 4;
    if (meta.width > expected.maxWidth || meta.height > expected.maxHeight) {
      throw new Error("frame_exceeds_canvas");
    }
    if (buf.byteLength !== 4 + metaLen + need) throw new Error("frame_pixel_length");
    const rgba = new Uint8ClampedArray(buf, 4 + metaLen, need);
    return { meta, imageData: new ImageData(rgba, meta.width, meta.height) };
  }

  function drawCompareSide(side, canvas, bytes, expected) {
    const { meta, imageData } = decodeCompareFrame(bytes, expected);
    const ratio = window.devicePixelRatio || 1;
    const rect = canvas.getBoundingClientRect();
    canvas.width = Math.max(1, Math.round(rect.width * ratio));
    canvas.height = Math.max(1, Math.round(rect.height * ratio));
    // V3-03/3.4：按帧自带色域建上下文，避免把 P3 像素画进 sRGB 画布被改色。
    const ctx = canvas.getContext("2d", { colorSpace: meta.colorSpace });
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    // 1:1 对设备像素：帧物理尺寸即画布物理尺寸，居中放置仅处理边框取整。
    ctx.putImageData(
      imageData,
      Math.round((canvas.width - meta.width) / 2),
      Math.round((canvas.height - meta.height) / 2),
    );
    // Not an ACK or a render request: the actual pixels passed putImageData.
    fix02("compare-draw", {
      sessionId: meta.sessionId, side: meta.side, intent: meta.intent, planId: meta.planId,
    });
  }

  // V4-08/4.2：按各侧成片边界与当前倍率求取样矩形/呈现尺寸；适窗给画布物理尺寸。
  function sideFrameReq(canvas, output, view, zoom, pan) {
    const ratio = window.devicePixelRatio || 1;
    const rect = canvas.getBoundingClientRect();
    const width = Math.max(1, Math.round(rect.width * ratio));
    const height = Math.max(1, Math.round(rect.height * ratio));
    if (view !== "full100" && view !== "custom") {
      return { mode: "fit", x: 0, y: 0, width, height };
    }
    const z = view === "full100" ? 1 : Math.max(0.01, Number(zoom) || 1);
    const grid = output && output.width > 0 && output.height > 0
      ? output : { width: Math.max(1, width), height: Math.max(1, height) };
    const region = regionForZoom(grid, { width, height }, pan ?? { x: 0, y: 0 }, z);
    if (view === "full100") {
      return { mode: "full100", x: region.x, y: region.y, width: region.width, height: region.height };
    }
    return {
      mode: "scaled", x: region.x, y: region.y,
      width: Math.max(1, Math.round(region.width * z)),
      height: Math.max(1, Math.round(region.height * z)),
      regionWidth: region.width, regionHeight: region.height,
    };
  }

  function readViewForCompare() {
    const ctx = readContext();
    return {
      view: ctx.view === "full100" || ctx.view === "custom" ? ctx.view : "fit",
      zoom: ctx.zoom,
      pan: ctx.pan,
    };
  }

  /** 版本并排取帧：适窗等比完整显示整幅（不裁切，允许画布留边）。 */
  function variantSideFrameReq(canvas) {
    const ratio = window.devicePixelRatio || 1;
    const rect = canvas.getBoundingClientRect();
    const width = Math.max(1, Math.round(rect.width * ratio));
    const height = Math.max(1, Math.round(rect.height * ratio));
    return { mode: "fit", x: 0, y: 0, width, height };
  }

  function readViewForCompare() {
    const ctx = readContext();
    return {
      view: ctx.view === "full100" || ctx.view === "custom" ? ctx.view : "fit",
      zoom: ctx.zoom,
      pan: ctx.pan,
    };
  }

  async function refreshCompareFrames() {
    if (photoCompare) return refreshPhotoCompareFrames();
    const sessionId = variantSession;
    if (!sessionId) return;
    for (const side of [0, 1]) {
      const canvas = document.getElementById(side === 0 ? "variant-left-canvas" : "variant-right-canvas");
      const rect = canvas.getBoundingClientRect();
      const intent = ++compareIntent[side];
      const width = Math.max(1, Math.round(rect.width * (window.devicePixelRatio || 1)));
      const height = Math.max(1, Math.round(rect.height * (window.devicePixelRatio || 1)));
      const requestedDisplay = displayReqFields();
      const frameReq = variantSideFrameReq(canvas);
      try {
        // C31/T08：并排帧与画布帧共用收包即确认接缝，按会话/侧别/意图归还 IPC 租约。
        const bytes = await withFrameAck(
          invoke("prod_variant_compare_frame", {
            req: {
              sessionId,
              side,
              intent,
              ...frameReq,
              ...requestedDisplay,
            },
          }),
          (key) => invoke("prod_frame_ack", { key }),
          `compare:${sessionId}:${side}:${intent}`,
        );
        // IPC 成功后再复核：比较会话未退出/替换，仍可交付本侧帧。
        if (variantSession !== sessionId) continue;
        drawCompareSide(side, canvas, bytes, {
          sessionId,
          side,
          intent,
          maxWidth: width,
          maxHeight: height,
          displayGeneration: requestedDisplay.displayGeneration,
        });
      } catch (error) {
        status(error?.message || String(error));
      }
    }
  }

  /** 用方案列表填充比较两侧下拉；名称缺失时退回 ID。 */
  function populateCompareSelects(variants, sides) {
    const left = document.getElementById("compare-left");
    const right = document.getElementById("compare-right");
    const fill = (select, selected) => {
      select.replaceChildren();
      for (const v of variants) {
        const option = document.createElement("option");
        option.value = v.variantId;
        option.textContent = v.name || v.variantId;
        option.selected = v.variantId === selected;
        select.appendChild(option);
      }
    };
    fill(left, sides.left);
    fill(right, sides.right);
  }

  /** 换侧：交换状态下两侧并重开比较会话。 */
  async function swapVariantCompare() {
    if (!variantSession) return;
    const swapped = swapCompareSides({ left: compareLeft, right: compareRight });
    compareLeft = swapped.left;
    compareRight = swapped.right;
    await invoke("prod_variant_compare_close", { sessionId: variantSession }).catch(() => false);
    variantSession = null;
    await openVariantCompare();
  }

  async function openVariantCompare() {
    if (!readContext().variant) return;
    if (variantSession) {
      await invoke("prod_variant_compare_close", { sessionId: variantSession }).catch(() => false);
      variantSession = null;
    }
    const out = await invoke("prod_variant_list").catch(() => null);
    const variants = out?.variants ?? [];
    const chosen = resolveCompareSides(compareLeft, compareRight);
    if (variants.length < 2 && !chosen) {
      status("还没有第二个版本：先「另存版本」再比较");
      return;
    }
    // 首次打开或选侧失效时，用纯逻辑给出默认两侧并填充下拉。
    const fallback = defaultCompareSides(variants, readContext().variant.variantId);
    const sides = chosen ?? resolveCompareSides(fallback.left, fallback.right);
    if (!sides) {
      status("还没有第二个版本：先「另存版本」再比较");
      return;
    }
    compareLeft = sides.left;
    compareRight = sides.right;
    populateCompareSelects(variants, sides);
    // V4-08/4.3：先推进展示代次并遮蔽原生照片层，再显示对照。
    onOverlayChange?.(true);
    try {
      const open = await invoke("prod_variant_compare_open", {
        leftVariantId: sides.left,
        rightVariantId: sides.right,
      });
      variantSession = open.sessionId;
      variantOutputs = [
        { width: open.left?.oWidth ?? 0, height: open.left?.oHeight ?? 0 },
        { width: open.right?.oWidth ?? 0, height: open.right?.oHeight ?? 0 },
      ];
      compareIntent = [0, 0];
      document.getElementById("variant-left-name").textContent = open.left.name || "版本";
      document.getElementById("variant-right-name").textContent = open.right.name || "版本";
      document.getElementById("compare-view-mode").hidden = true;
      variantPair.dataset.open = "1";
      clearPhotoCompareSideUi();
      openTopLayer(variantPair, document.getElementById("compare-close"),
        () => document.getElementById("compare-close").click());
      document.getElementById("variant-compare").setAttribute("aria-pressed", "true");
      await refreshCompareFrames();
    } catch (error) {
      onOverlayChange?.(false);
      fail(error?.message || String(error));
    }
  }

  async function closeVariantCompare() {
    if (!variantSession) return;
    await invoke("prod_variant_compare_close", { sessionId: variantSession }).catch(() => false);
    variantSession = null;
    variantOutputs = null;
    variantPair.dataset.open = "0";
    closeTopLayer(variantPair);
    onOverlayChange?.(false);
    onViewChange();
    document.getElementById("variant-compare").setAttribute("aria-pressed", "false");
  }

  async function continueVariantCompare(side) {
    if (!variantSession) return;
    try {
      await invoke("prod_variant_compare_continue", { sessionId: variantSession, side });
      await closeVariantCompare();
      await adoptVariantReceipt();
      status(`已切到第 ${side + 1} 侧版本续修`);
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  // ---- C22 D2/D3：同组两张不同照片的并排比较 ----
  // V4-04/2.2：从选片页进入时增加可点击/聚焦的当前侧与同一改标入口；
  // 从修图页「查看直出」或修图版本对照进入时沿用各自键盘职责。
  function photoCompareSideSection(side) {
    return document.getElementById(side === 0 ? "variant-left-side" : "variant-right-side");
  }

  function refreshPhotoCompareMarks() {
    const pc = photoCompare;
    if (!pc) return;
    for (const side of [0, 1]) {
      const info = side === 0 ? pc.left : pc.right;
      const photoId = side === 0 ? pc.leftId : pc.rightId;
      const markEl = document.getElementById(side === 0 ? "variant-left-mark" : "variant-right-mark");
      if (!markEl) continue;
      const show = Boolean(pc.selectionMode) && !info.reason;
      markEl.hidden = !show;
      markEl.textContent = show ? `选片：${readMarkLabel?.(photoId) ?? "未标记"}` : "";
    }
  }

  function syncPhotoCompareSides() {
    const pc = photoCompare;
    if (!pc) return;
    variantPair.dataset.select = pc.selectionMode ? "1" : "0";
    for (const side of [0, 1]) {
      const section = photoCompareSideSection(side);
      if (!section) continue;
      const info = side === 0 ? pc.left : pc.right;
      const name = info.fileName || (side === 0 ? "左侧" : "右侧");
      const active = Boolean(pc.selectionMode) && pc.activeSide === side;
      if (active) section.dataset.active = "1";
      else delete section.dataset.active;
      section.tabIndex = pc.selectionMode && !info.reason ? 0 : -1;
      section.setAttribute(
        "aria-label",
        `${side === 0 ? "左侧" : "右侧"}照片：${name}${info.reason ? "（不可用）" : ""}${active ? "（当前侧）" : ""}`,
      );
    }
    refreshPhotoCompareMarks();
  }

  function clearPhotoCompareSideUi() {
    variantPair.dataset.select = "0";
    for (const side of [0, 1]) {
      const section = photoCompareSideSection(side);
      if (!section) continue;
      delete section.dataset.active;
      section.tabIndex = -1;
    }
    for (const id of ["variant-left-mark", "variant-right-mark"]) {
      const markEl = document.getElementById(id);
      if (!markEl) continue;
      markEl.hidden = true;
      markEl.textContent = "";
    }
  }

  function setPhotoCompareSide(side) {
    const pc = photoCompare;
    if (!pc || !pc.selectionMode) return;
    const info = side === 0 ? pc.left : pc.right;
    if (info.reason) return;
    if (pc.activeSide === side) return;
    pc.activeSide = side;
    syncPhotoCompareSides();
    const photoId = side === 0 ? pc.leftId : pc.rightId;
    status(`当前侧：${info.fileName || photoId} · 选片：${readMarkLabel?.(photoId) ?? "未标记"}`);
  }

  /** 双照片取帧：复用比较帧协议与收包 ACK，左右独立意图，逐侧核会话/侧别/意图。 */
  async function refreshPhotoCompareFrames() {
    const pc = photoCompare;
    if (!pc || pc.failed || !pc.sessionId) return;
    const mode = pc.view === "full100" ? "full100" : "fit";
    for (const side of [0, 1]) {
      const canvas = document.getElementById(side === 0 ? "variant-left-canvas" : "variant-right-canvas");
      const rect = canvas.getBoundingClientRect();
      const intent = ++compareIntent[side];
      const width = Math.max(1, Math.round(rect.width * (window.devicePixelRatio || 1)));
      const height = Math.max(1, Math.round(rect.height * (window.devicePixelRatio || 1)));
      const info = side === 0 ? pc.left : pc.right;
      if (info.reason) continue; // 不可用侧不取帧、不用对侧或旧帧替代。
      const requestedDisplay = displayReqFields();
      try {
        const bytes = await withFrameAck(
          invoke("prod_variant_compare_frame", {
            req: {
              sessionId: pc.sessionId, side, intent, mode, width, height,
              x: pc.origin[side].x, y: pc.origin[side].y,
              ...requestedDisplay,
            },
          }),
          (key) => invoke("prod_frame_ack", { key }),
          `compare:${pc.sessionId}:${side}:${intent}`,
        );
        if (photoCompare !== pc || pc.sessionId !== photoCompare.sessionId) continue;
        drawCompareSide(side, canvas, bytes, {
          sessionId: pc.sessionId, side, intent, maxWidth: width, maxHeight: height,
          displayGeneration: requestedDisplay.displayGeneration,
        });
      } catch (error) {
        // 单侧失败只标该侧，不遮掉另一侧；状态行说明原因。
        const label = info.fileName || "一侧";
        status(`${label}：${error?.message || error}`);
        if (pc.directView) {
          const sideLabel = side === 0 ? "RAW 画面" : "相机直出";
          showDirectBanner(`${sideLabel}暂不可用：${error?.message || error}。可重试或返回修图；当前编辑保持不变。`);
        }
      }
    }
  }

  async function openPhotoCompare(leftId, rightId) {
    const ws = readContext().workspace;
    if (!ws?.workspaceId) return;
    if (variantSession) await closeVariantCompare();
    await closePhotoCompare();
    const selectionMode = Boolean(readContext().gridOpen);
    try {
      const open = await invoke("prod_photo_compare_open", {
        workspaceId: ws.workspaceId, leftPhotoId: leftId, rightPhotoId: rightId,
      });
      if (!open.installed) {
        status("两张照片都不可用，无法比较");
        return;
      }
      await installPhotoCompare(open, {
        workspaceId: ws.workspaceId, leftId, rightId, selectionMode, direct: false,
      });
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  // V4-12：直出查看原因与逐侧来源标签由严格 TS 纯函数投影（服务回执驱动，不猜测）。
  function hideDirectBanner() {
    const banner = document.getElementById("compare-direct-banner");
    if (banner) banner.hidden = true;
    delete variantPair.dataset.directBanner;
  }
  function showDirectBanner(text) {
    const banner = document.getElementById("compare-direct-banner");
    const label = document.getElementById("compare-direct-text");
    if (label) label.textContent = text;
    if (banner) banner.hidden = false;
    variantPair.dataset.directBanner = "1";
  }

  async function installPhotoCompare(open, { workspaceId, leftId, rightId, selectionMode, direct }) {
    photoCompare = {
      sessionId: open.sessionId ?? null,
      workspaceId,
      left: open.left, right: open.right,
      leftId, rightId,
      view: "fit",
      origin: [{ x: 0, y: 0 }, { x: 0, y: 0 }],
      selectionMode,
      directView: Boolean(direct),
      failed: false,
      activeSide: open.left?.reason ? 1 : 0,
    };
    compareIntent = [0, 0];
    if (direct) {
      document.getElementById("variant-left-name").textContent = directLeftLabel(open.left);
      document.getElementById("variant-right-name").textContent = directRightLabel(open.right);
    } else {
      document.getElementById("variant-left-name").textContent =
        `${open.left.fileName || "左"}${open.left.reason ? `（${open.left.reason}）` : ""}`;
      document.getElementById("variant-right-name").textContent =
        `${open.right.fileName || "右"}${open.right.reason ? `（${open.right.reason}）` : ""}`;
    }
    variantPair.dataset.open = "1";
    syncPhotoCompareSides();
    document.getElementById("compare-view-mode").hidden = false;
    // C22 R03：比较查看层先退掉网格的最上层占用，再独占键盘；Esc 只退比较这一层。
    // V4-04/2.2：选片双图打开时聚焦第一张可用照片（当前侧）；修图页沿用聚焦关闭按钮。
    const initial = direct
      ? document.getElementById("compare-close")
      : selectionMode
        ? photoCompareSideSection(photoCompare.activeSide)
        : document.getElementById("compare-close");
    openTopLayer(variantPair, initial,
      () => document.getElementById("compare-close").click());
    if (direct) {
      // 直出侧禁止续修：查看只换画面，不把编辑文件切到 JPEG。
      const chooseRight = document.getElementById("variant-choose-right");
      if (chooseRight) {
        chooseRight.disabled = true;
        chooseRight.title = "查看直出不会切换编辑文件";
      }
      const failedSide = open.right?.reason
        ? { info: open.right, side: "right" }
        : open.left?.reason ? { info: open.left, side: "left" } : null;
      if (failedSide) showDirectBanner(directFailureNote(failedSide.info, failedSide.side));
      else hideDirectBanner();
      status("正在查看相机直出 · 编辑仍在 RAW，按 Esc 返回");
    } else {
      hideDirectBanner();
    }
    if (selectionMode) {
      status("选片双图：点击或聚焦左右侧切换当前侧；1 初选 / 2 精选 / X 淘汰 / D 清除，⌘Z 撤回，Esc 退出");
    }
    if (photoCompare.sessionId) await refreshPhotoCompareFrames();
  }

  async function showDirectFailure(reason) {
    const ctx = readContext();
    if (ctx?.workspace?.workspaceId == null && ctx?.gridOpen) return;
    photoCompare = {
      sessionId: null,
      workspaceId: ctx?.workspace?.workspaceId ?? null,
      left: { fileName: "RAW", reason: null },
      right: { fileName: "相机直出", reason: null },
      leftId: ctx?.photoId ?? "",
      rightId: "",
      view: "fit",
      origin: [{ x: 0, y: 0 }, { x: 0, y: 0 }],
      selectionMode: false,
      directView: true,
      failed: true,
      activeSide: 0,
    };
    compareIntent = [0, 0];
    document.getElementById("variant-left-name").textContent = "RAW 当前修订";
    document.getElementById("variant-right-name").textContent = "相机直出 · 不可用";
    variantPair.dataset.open = "1";
    syncPhotoCompareSides();
    document.getElementById("compare-view-mode").hidden = false;
    const chooseRight = document.getElementById("variant-choose-right");
    if (chooseRight) {
      chooseRight.disabled = true;
      chooseRight.title = "查看直出不会切换编辑文件";
    }
    const initial = document.getElementById("compare-direct-retry")
      ?? document.getElementById("compare-close");
    openTopLayer(variantPair, initial, () => document.getElementById("compare-close").click());
    showDirectBanner(`无法查看相机直出：${directReasonText(reason)}。可重试或返回修图；当前编辑保持不变。`);
    status(`无法查看相机直出：${directReasonText(reason)}`);
  }

  async function closePhotoCompare() {
    const pc = photoCompare;
    if (!pc) return;
    if (pc.sessionId) {
      await invoke("prod_variant_compare_close", { sessionId: pc.sessionId }).catch(() => false);
    }
    photoCompare = null;
    variantPair.dataset.open = "0";
    hideDirectBanner();
    clearPhotoCompareSideUi();
    // 直出查看禁用过「续修」按钮，退出后恢复默认可用态（下一次比较会重设）。
    const chooseRight = document.getElementById("variant-choose-right");
    if (chooseRight) {
      chooseRight.disabled = false;
      chooseRight.removeAttribute("title");
    }
    closeTopLayer(variantPair);
    // 查看层关闭只回网格并聚焦「双图比较」，不切图。
    returnFromCompare();
    onViewChange();
  }

  /**
   * V4-12：临时查看相机直出。服务按当前工作区、已确认配对与两侧文件绑定解析输入：
   * RAW 侧取当前确认修订，JPEG 侧固定为原文件基线（忽略已保存编辑）。配对失效或
   * 单侧失败时在对照层说明原因并可重试/返回，编辑文件保持不变。
   */
  async function viewDirectJpeg() {
    const ctx = readContext();
    const rawId = ctx.photoId;
    if (!rawId || !ctx.sourceId) {
      status("当前照片没有可查看的配对直出");
      return;
    }
    const ws = ctx.workspace;
    if (!ws?.workspaceId) {
      status("当前照片没有可查看的配对直出");
      return;
    }
    if (variantSession) await closeVariantCompare();
    if (photoCompare) await closePhotoCompare();
    try {
      const open = await invoke("prod_photo_compare_direct", {
        workspaceId: ws.workspaceId, rawPhotoId: rawId,
      });
      if (!open?.installed) {
        await showDirectFailure(open?.right?.reason ?? open?.left?.reason ?? "compare.pair_missing");
        return;
      }
      await installPhotoCompare(open, {
        workspaceId: ws.workspaceId,
        leftId: rawId,
        rightId: open.right?.photoId ?? "",
        selectionMode: false,
        direct: true,
      });
    } catch (error) {
      await showDirectFailure(error?.message || String(error));
    }
  }

  /** 更新「看直出」按钮：仅当正在修某个合并对的 RAW 时可用。 */
  function syncViewDirectButton() {
    const btn = document.getElementById("view-direct");
    if (!btn) return;
    const available = Boolean(directJpegFor(readContext().pairs, readContext().photoId)) && Boolean(readContext().sourceId);
    btn.hidden = !available;
    btn.disabled = !available;
  }

  async function switchPhotoCompareView() {
    const pc = photoCompare;
    if (!pc) return;
    pc.view = pc.view === "fit" ? "full100" : "fit";
    status(pc.view === "full100" ? "100%：按本侧原尺寸查看" : "适窗");
    await refreshPhotoCompareFrames();
  }

  /** 续修某侧：消费该会话冻结的组与确切照片身份，走正常切图守门；身份过期不改当前图。 */
  async function continuePhotoCompare(side) {
    const pc = photoCompare;
    if (!pc) return;
    const info = side === 0 ? pc.left : pc.right;
    const photoId = side === 0 ? pc.leftId : pc.rightId;
    if (info.reason || !photoId) {
      status("该侧不可用，不能续修");
      return;
    }
    const ws = readContext().workspace;
    if (ws?.workspaceId !== pc.workspaceId && pc.workspaceId) {
      status("比较来源组已变化，请重新打开比较");
      return;
    }
    try {
      await closePhotoCompare();
      await activateGroupPhoto(photoId);
      status(`已切到 ${info.fileName || photoId} 续修`);
    } catch (error) {
      status(`续修失败：${error?.message || error}`);
    }
  }

  document.getElementById("variant-compare").addEventListener("click", () => {
    if (variantSession) {
      closeVariantCompare().catch((e) => fail(e?.message || String(e)));
    } else {
      openVariantCompare().catch((e) => fail(e?.message || String(e)));
    }
  });

  // ---- V3-03/2.2：同图分割对照（当前 vs 原图/修改前）----
  const splitEl = document.getElementById("split-compare");
  const splitCanvas = document.getElementById("split-canvas");
  const splitDivider = document.getElementById("split-divider");
  const splitStatusEl = document.getElementById("split-status");
  const splitHintEl = document.getElementById("split-hint");
  const splitBaseCanvas = document.getElementById("split-base-canvas");
  const splitCurrentCanvas = document.getElementById("split-current-canvas");
  let splitFrames = [null, null]; // 两侧解码后的 ImageData，仅显示用
  let splitOutputs = null;
  let splitHintTimer = 0;

  function showSplitHint() {
    if (!splitHintEl) return;
    splitHintEl.hidden = false;
    window.clearTimeout(splitHintTimer);
    splitHintTimer = window.setTimeout(() => {
      splitHintTimer = 0;
      splitHintEl.hidden = true;
    }, 5000);
  }

  function hideSplitHint() {
    window.clearTimeout(splitHintTimer);
    splitHintTimer = 0;
    if (splitHintEl) splitHintEl.hidden = true;
  }

  /** 打开/切换分割对照（原图 vs 当前）：先关掉并排比较避免抢帧会话，再开 self 会话。 */
  async function openSplitCompare() {
    if (variantSession) await closeVariantCompare().catch(() => false);
    if (split.sessionId) await invoke("prod_variant_compare_close", { sessionId: split.sessionId }).catch(() => false);
    onOverlayChange?.(true);
    try {
      const open = await invoke("prod_self_compare_open", { base: "original" });
      splitOutputs = [
        { width: open.left?.oWidth ?? 0, height: open.left?.oHeight ?? 0 },
        { width: open.right?.oWidth ?? 0, height: open.right?.oHeight ?? 0 },
      ];
      const wasActive = split.active;
      split = { ...createSplitCompareState("original"), active: true, sessionId: open.sessionId };
      splitEl.hidden = false;
      splitEl.dataset.open = "1";
      document.getElementById("split-compare-open").setAttribute("aria-pressed", "true");
      splitStatusEl.textContent = `${open.left.name} ←→ ${open.right.name}`;
      if (!wasActive) showSplitHint();
      await refreshSplitFrames();
    } catch (error) {
      onOverlayChange?.(false);
      fail(error?.message || String(error));
    }
  }

  /** 取两侧帧并按分界线合成。拖线/临时查看只重合成，不重新取帧、不记步骤。 */
  async function refreshSplitFrames() {
    const sid = split.sessionId;
    if (!sid) return;
    const { view, zoom, pan } = readViewForCompare();
    const rect = splitCanvas.getBoundingClientRect();
    const ratio = window.devicePixelRatio || 1;
    const width = Math.max(1, Math.round(rect.width * ratio));
    const height = Math.max(1, Math.round(rect.height * ratio));
    // V4-08/4.2：同构图时两侧共用冻结的同一取景/倍率/取样矩形；
    // 构图不同（如改构图前）时按各自成片边界分别限位。
    const sameOutput = Boolean(
      splitOutputs?.[0]?.width && splitOutputs?.[1]?.width
      && splitOutputs[0].width === splitOutputs[1].width
      && splitOutputs[0].height === splitOutputs[1].height,
    );
    const sharedReq = sameOutput && splitOutputs
      ? sideFrameReq(splitCanvas, splitOutputs[1], view, zoom, pan)
      : null;
    for (const side of [0, 1]) {
      const intent = (split.intents ??= [0, 0]);
      const seq = ++intent[side];
      const requestedDisplay = displayReqFields();
      const frameReq = sharedReq ?? sideFrameReq(splitCanvas, splitOutputs?.[side], view, zoom, pan);
      try {
        const bytes = await withFrameAck(
          invoke("prod_variant_compare_frame", {
            req: { sessionId: sid, side, intent: seq, ...frameReq, ...requestedDisplay },
          }),
          (key) => invoke("prod_frame_ack", { key }),
          // V4-08/4.3：与服务登记的 compare:<会话>:<侧别>:<意图> 同键归还租约。
          `compare:${sid}:${side}:${seq}`,
        );
        if (split.sessionId !== sid) continue; // 迟到帧丢弃，不覆盖新会话
        const { imageData } = decodeCompareFrame(bytes, {
          sessionId: sid, side, intent: seq, maxWidth: width, maxHeight: height,
          displayGeneration: requestedDisplay.displayGeneration,
        });
        splitFrames[side] = imageData;
      } catch (error) {
        status(error?.message || String(error));
      }
    }
    compositeSplit();
  }

  /** 按 splitRegions 把两侧帧裁切合成到显示画布；分界只影响合成区。 */
  function compositeSplit() {
    if (!splitEl || splitEl.hidden) return;
    const ratio = window.devicePixelRatio || 1;
    const rect = splitCanvas.getBoundingClientRect();
    const w = Math.max(1, Math.round(rect.width * ratio));
    const h = Math.max(1, Math.round(rect.height * ratio));
    if (splitCanvas.width !== w || splitCanvas.height !== h) {
      splitCanvas.width = w; splitCanvas.height = h;
    }
    // V3-03/3.4：分割对照两侧同取景同送显目标，按当前目标色域建上下文。
    const splitColorSpace = displayReqFields().displayTarget;
    const ctx = splitCanvas.getContext("2d", { colorSpace: splitColorSpace });
    ctx.fillStyle = "#000"; ctx.fillRect(0, 0, w, h);
    const regions = splitRegions(split);
    // 两侧同图同取景，帧尺寸一致；各自铺满画布，用 clip 只显示分界线一侧。
    for (const [side, src, region] of [[0, splitFrames[0], regions.base], [1, splitFrames[1], regions.current]]) {
      if (!src) continue;
      const off = side === 0 ? splitBaseCanvas : splitCurrentCanvas;
      if (off.width !== src.width || off.height !== src.height) { off.width = src.width; off.height = src.height; }
      off.getContext("2d", { colorSpace: splitColorSpace }).putImageData(src, 0, 0);
      const x0 = Math.round(region[0] * w);
      const x1 = Math.round(region[1] * w);
      const cw = x1 - x0;
      if (cw <= 0) continue;
      // 帧等比缩放、居中（与 decodeCompareFrame 的 meta 尺寸一致），再裁切到区域。
      const scale = Math.min(w / src.width, h / src.height);
      const dw = src.width * scale;
      const dh = src.height * scale;
      const dx = Math.round((w - dw) / 2);
      const dy = Math.round((h - dh) / 2);
      ctx.save();
      ctx.beginPath();
      ctx.rect(x0, 0, cw, h);
      ctx.clip();
      ctx.drawImage(off, dx, dy, dw, dh);
      ctx.restore();
    }
    const f = split.temporary ? (split.tempSide === "base" ? 1 : 0) : clampFraction(split.fraction);
    splitDivider.style.left = `${f * 100}%`;
    splitDivider.setAttribute("aria-valuenow", String(Math.round(f * 100)));
    splitDivider.hidden = split.temporary;
  }

  async function closeSplitCompare() {
    if (!split.sessionId) return;
    await invoke("prod_variant_compare_close", { sessionId: split.sessionId }).catch(() => false);
    split.sessionId = null;
    splitOutputs = null;
    split.active = false;
    split.temporary = false;
    splitFrames = [null, null];
    splitEl.hidden = true;
    splitEl.dataset.open = "0";
    hideSplitHint();
    document.getElementById("split-compare-open").setAttribute("aria-pressed", "false");
    onOverlayChange?.(false);
  }

  /** V4-08/4.1：临时查看历史步骤（与当前分割对照，只读不改历史与取景）。 */
  async function viewStep(stepId) {
    if (!stepId) return;
    if (variantSession) await closeVariantCompare().catch(() => false);
    if (split.sessionId) await invoke("prod_variant_compare_close", { sessionId: split.sessionId }).catch(() => false);
    onOverlayChange?.(true);
    try {
      const open = await invoke("prod_self_compare_open", { base: `step:${stepId}` });
      splitOutputs = [
        { width: open.left?.oWidth ?? 0, height: open.left?.oHeight ?? 0 },
        { width: open.right?.oWidth ?? 0, height: open.right?.oHeight ?? 0 },
      ];
      split = { ...createSplitCompareState("step"), base: `step:${stepId}`, active: true, sessionId: open.sessionId };
      splitEl.hidden = false;
      splitEl.dataset.open = "1";
      document.getElementById("split-compare-open").setAttribute("aria-pressed", "true");
      splitStatusEl.textContent = `${open.left.name} ←→ ${open.right.name}`;
      showSplitHint();
      await refreshSplitFrames();
    } catch (error) {
      onOverlayChange?.(false);
      status(error?.message || String(error));
    }
  }

  // 分界线拖动：只改 fraction 与合成，不取新帧、不记步骤。
  function setSplitFractionFromX(clientX) {
    const rect = splitCanvas.getBoundingClientRect();
    split = { ...split, fraction: fractionFromPointer(split, clientX, rect.left, rect.width) };
    compositeSplit();
  }
  splitDivider.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    splitDivider.setPointerCapture?.(e.pointerId);
    setSplitFractionFromX(e.clientX);
  });
  splitDivider.addEventListener("pointermove", (e) => {
    if (e.buttons) setSplitFractionFromX(e.clientX);
  });
  splitDivider.addEventListener("keydown", (e) => {
    const step = e.shiftKey ? 0.1 : 0.02;
    if (e.key === "ArrowLeft") { split = { ...split, fraction: clampFraction(split.fraction - step) }; compositeSplit(); e.preventDefault(); }
    if (e.key === "ArrowRight") { split = { ...split, fraction: clampFraction(split.fraction + step) }; compositeSplit(); e.preventDefault(); }
  });

  document.getElementById("split-compare-open").addEventListener("click", () => {
    if (split.active) {
      closeSplitCompare().catch((e) => fail(e?.message || String(e)));
    } else {
      openSplitCompare().catch((e) => fail(e?.message || String(e)));
    }
  });
  document.getElementById("split-close").addEventListener("click", () => {
    closeSplitCompare().catch((e) => fail(e?.message || String(e)));
  });
  // 按住 \ 临时查看当前侧，松开恢复；失焦也退出临时查看（不退出整个对照）。
  function splitTemp(on) {
    if (!split.active) return;
    split = setTemporary(split, on ? "current" : null);
    compositeSplit();
  }
  window.addEventListener("keydown", (e) => {
    if (split.active && (e.key === "\\" || e.code === "Backslash") && !e.repeat
        && !e.isComposing && !e.target?.matches("input, textarea, select, [contenteditable]")) {
      e.preventDefault(); splitTemp(true);
    }

  });
  window.addEventListener("keyup", (e) => {
    if ((e.key === "\\" || e.code === "Backslash")) splitTemp(false);
  });
  window.addEventListener("blur", () => splitTemp(false));
  document.getElementById("variant-choose-left").addEventListener("click", () => {
    if (photoCompare) continuePhotoCompare(0).catch((e) => fail(e?.message || String(e)));
    else continueVariantCompare(0).catch((e) => fail(e?.message || String(e)));
  });
  document.getElementById("variant-choose-right").addEventListener("click", () => {
    if (photoCompare) continuePhotoCompare(1).catch((e) => fail(e?.message || String(e)));
    else continueVariantCompare(1).catch((e) => fail(e?.message || String(e)));
  });
  // V4-04/2.2：选片双图的当前侧可点击/聚焦切换；浮层内共用 1/2/X/D 与 ⌘Z。
  for (const side of [0, 1]) {
    const section = photoCompareSideSection(side);
    if (!section) continue;
    section.addEventListener("click", () => setPhotoCompareSide(side));
    section.addEventListener("focusin", () => setPhotoCompareSide(side));
  }
  variantPair.addEventListener("keydown", (event) => {
    const pc = photoCompare;
    if (!pc || !pc.selectionMode) return;
    if (event.key === "Escape") return; // 顶层 dismiss 处理
    const intent = classifyCullingKey(event);
    if (!intent) return;
    if (intent.kind === "focus") {
      if (intent.direction !== "left" && intent.direction !== "right") return;
      const next = intent.direction === "left" ? 0 : 1;
      const info = next === 0 ? pc.left : pc.right;
      if (info.reason) return;
      event.preventDefault();
      event.stopPropagation();
      setPhotoCompareSide(next);
      photoCompareSideSection(next)?.focus?.({ preventScroll: true });
      return;
    }
    const info = pc.activeSide === 0 ? pc.left : pc.right;
    const photoId = pc.activeSide === 0 ? pc.leftId : pc.rightId;
    if (info.reason || !photoId) return;
    if (intent.kind === "mark") {
      event.preventDefault();
      event.stopPropagation();
      Promise.resolve(onMarkPhoto?.(photoId, intent.flag)).then((outcome) => {
        if (photoCompare !== pc) return;
        refreshPhotoCompareMarks();
        if (!outcome || outcome.kind === "applied") {
          status(`当前侧：${info.fileName || photoId} · 选片：${readMarkLabel?.(photoId) ?? "未标记"}`);
        }
      }).catch(() => {});
      return;
    }
    if (intent.kind === "undo") {
      event.preventDefault();
      event.stopPropagation();
      Promise.resolve(onUndoMarks?.()).then(() => {
        if (photoCompare === pc) refreshPhotoCompareMarks();
      }).catch(() => {});
    }
  });
  document.getElementById("compare-left").addEventListener("change", (e) => {
    compareLeft = e.target.value;
    if (variantSession && !photoCompare) {
      openVariantCompare().catch((e) => fail(e?.message || String(e)));
    }
  });
  document.getElementById("compare-right").addEventListener("change", (e) => {
    compareRight = e.target.value;
    if (variantSession && !photoCompare) {
      openVariantCompare().catch((e) => fail(e?.message || String(e)));
    }
  });
  document.getElementById("compare-swap").addEventListener("click", () => {
    if (photoCompare) return;
    swapVariantCompare().catch((e) => fail(e?.message || String(e)));
  });
  document.getElementById("compare-view-mode").addEventListener("click", () => {
    if (photoCompare) switchPhotoCompareView().catch((e) => fail(e?.message || String(e)));
    else status("版本并排按原始比例完整显示整幅");
  });
  document.getElementById("compare-close").addEventListener("click", () => {
    if (photoCompare) closePhotoCompare().catch((e) => fail(e?.message || String(e)));
    else closeVariantCompare().catch((e) => fail(e?.message || String(e)));
  });
  // V4-12：直出查看失败或单侧不可用时的重试与返回（保留原编辑）。
  document.getElementById("compare-direct-retry")?.addEventListener("click", () => {
    viewDirectJpeg().catch((e) => fail(e?.message || String(e)));
  });
  document.getElementById("compare-direct-return")?.addEventListener("click", () => {
    closePhotoCompare().catch((e) => fail(e?.message || String(e)));
  });

  function reset() {
    const hadOverlay = variantPair.dataset.open === "1" || split.active;
    variantSession = null;
    variantOutputs = null;
    splitOutputs = null;
    photoCompare = null;
    compareLeft = null;
    compareRight = null;
    split = createSplitCompareState();
    splitFrames = [null, null];
    splitEl.hidden = true;
    splitEl.dataset.open = "0";
    hideSplitHint();
    variantPair.dataset.open = "0";
    hideDirectBanner();
    clearPhotoCompareSideUi();
    document.getElementById("variant-compare").setAttribute("aria-pressed", "false");
    document.getElementById("split-compare-open").setAttribute("aria-pressed", "false");
    closeTopLayer(variantPair);
    if (hadOverlay) onOverlayChange?.(false);
  }

  return {
    reset, refreshCompareFrames, refreshSplitFrames, openPhotoCompare, viewDirectJpeg, syncViewDirectButton,
    viewStep,
    get comparing() { return variantPair.dataset.open === "1"; },
    get splitActive() { return split.active; },
  };
}

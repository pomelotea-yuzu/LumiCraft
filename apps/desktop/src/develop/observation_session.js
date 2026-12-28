// FIX10 · 任务26：修图观察点会话（锚点记忆、跨构图投影、原生呈现层代次与 EDR 声明）。
import {
  createObservationMemory,
  observationBinding,
  observationCenter,
  observationReasonText,
  observationSlot,
  reconcileObservation,
  resolveObservation,
  viewFromObservation,
} from "./view_observation.js";
import { viewZoom } from "../shared/viewport_anchor.js";

export function createObservationSession({ state, invoke, status, isDistorted }) {
  const memory = createObservationMemory();
  let editorEdrClaim = { owner: "", generation: -1 };

  function currentObservationContext() {
    return {
      workspaceId: state.workspaceState?.workspaceId ?? "",
      photoId: state.currentPhotoId ?? "",
      sourcePath: state.sourcePath ?? "",
      sourceSha256: state.sourceSha256 ?? "",
      sourceId: state.sourceId ?? "",
      variantId: state.variant?.variantId ?? "",
    };
  }

  /** V4-12/8：交给导出预览的裁后观察点与几何身份；未结算的构图/草稿不交接。 */
  function editorObservationHandoff() {
    const composition = state.geometryReport?.after;
    if (!state.sourceId || !composition) return null;
    const ctx = currentObservationContext();
    const draftOpen = state.tool === "crop" || Boolean(state.cropDraft) || state.checkingFinal;
    return {
      photoId: state.currentPhotoId ?? "",
      bindingSha256: ctx.sourceSha256,
      variantId: ctx.variantId,
      revision: state.revision,
      compositionId: composition.compositionId ?? "",
      crop: [composition.output.width, composition.output.height],
      anchor: draftOpen || !state.viewAnchor
        ? null
        : [state.viewAnchor.x, state.viewAnchor.y],
      draftOpen,
    };
  }

  function editorLayerOwner() {
    return `editor:${state.activationId}:${state.sessionToken}`;
  }

  function currentDisplayGeneration() {
    return state.displayMode.snapshot().generation;
  }

  async function ensureEditorEdrClaim(force = false) {
    if (!state.sourceId) return;
    const owner = editorLayerOwner();
    const generation = currentDisplayGeneration();
    if (!force && editorEdrClaim.owner === owner && editorEdrClaim.generation === generation) return;
    editorEdrClaim = { owner, generation };
    await invoke("prod_edr_claim", { owner, displayGeneration: generation }).catch(() => {});
  }

  function invalidateEditorEdrClaim() {
    editorEdrClaim = { owner: "", generation: -1 };
  }

  function canRememberObservation() {
    return Boolean(state.sourceId && !state.compare && state.tool !== "crop");
  }

  function announceObservation(reason) {
    const text = observationReasonText(reason);
    if (text) status(text);
  }

  function rememberCurrentObservation() {
    if (!canRememberObservation()) return;
    const composition = state.geometryReport?.after;
    if (!composition || !state.viewAnchor) return;
    const ctx = currentObservationContext();
    const key = observationSlot(ctx);
    const saved = memory.remember({
      key,
      binding: observationBinding(ctx),
      anchor: { x: state.viewAnchor.x, y: state.viewAnchor.y },
      compositionId: composition.compositionId ?? "",
      composition,
      distortion: isDistorted?.(state.doc),
    });
    if (saved) state.observationSlot = key;
  }

  function applyObservationToView(vp, composition, cropview) {
    if (!state.viewAnchor) return null;
    const z = viewZoom(state.view, state.zoom);
    const applied = viewFromObservation({
      anchor: state.viewAnchor,
      composition,
      canvas: vp,
      zoom: z,
      mode: cropview ? "cropview" : "output",
    });
    state.pan = applied.pan;
    return applied;
  }

  function reconcileViewForReport(report, vp) {
    if (!state.sourceId || state.compare) return;
    const cropview = state.tool === "crop" && !state.checkingFinal;
    const composition = cropview ? report.cropView : report.after;
    if (!composition) return;
    const mode = cropview ? "cropview" : "output";
    const binding = state.sourceSha256 || "";
    const distortion = cropview ? false : isDistorted?.(state.doc);
    const current = {
      mode,
      composition,
      compositionId: composition.compositionId ?? "",
      distortion,
      binding,
    };
    if (state.pendingObservation && mode === "output") {
      const entry = state.pendingObservation.entry;
      state.pendingObservation = null;
      const resolved = resolveObservation({
        entry,
        binding,
        composition,
        compositionId: current.compositionId,
        distortion,
        mode: "output",
      });
      state.viewAnchor = resolved.anchor;
      if (resolved.reason) announceObservation(resolved.reason);
      if (state.view !== "fit") applyObservationToView(vp, composition, false);
      state.viewGeometry = current;
      rememberCurrentObservation();
      return;
    }
    const previous = state.viewGeometry;
    if (cropview) {
      if (previous?.mode === "cropview") {
        if (previous.compositionId !== current.compositionId && state.viewAnchor) {
          const rec = reconcileObservation({
            anchor: state.viewAnchor, previous, current, mode: "cropview",
          });
          state.viewAnchor = rec.anchor;
          if (rec.reason) announceObservation(rec.reason);
          if (state.view !== "fit") applyObservationToView(vp, composition, true);
        } else if (state.view !== "fit" && state.viewAnchor) {
          applyObservationToView(vp, composition, true);
        }
      }
      state.viewGeometry = current;
      return;
    }
    if (!previous || previous.mode !== "output") {
      state.viewGeometry = current;
      if (state.view !== "fit") {
        if (!state.viewAnchor) state.viewAnchor = observationCenter(composition, "output");
        applyObservationToView(vp, composition, false);
        rememberCurrentObservation();
      } else if (state.viewAnchor) {
        rememberCurrentObservation();
      }
      return;
    }
    const geometryChanged = previous.compositionId !== current.compositionId;
    const distortionChanged = Boolean(previous.distortion) !== Boolean(current.distortion);
    const bindingChanged = Boolean(
      previous.binding && current.binding && previous.binding !== current.binding,
    );
    if (geometryChanged || distortionChanged || bindingChanged) {
      if (state.viewAnchor) {
        const rec = reconcileObservation({
          anchor: state.viewAnchor, previous, current, mode: "output",
        });
        state.viewAnchor = rec.anchor;
        if (rec.changed) {
          if (rec.reason) announceObservation(rec.reason);
          if (state.view !== "fit") applyObservationToView(vp, composition, false);
          rememberCurrentObservation();
        }
      } else if (state.view !== "fit") {
        state.viewAnchor = observationCenter(composition, "output");
        applyObservationToView(vp, composition, false);
        rememberCurrentObservation();
      }
    }
    state.viewGeometry = current;
  }

  return {
    currentObservationContext,
    editorObservationHandoff,
    editorLayerOwner,
    currentDisplayGeneration,
    ensureEditorEdrClaim,
    invalidateEditorEdrClaim,
    canRememberObservation,
    announceObservation,
    rememberCurrentObservation,
    applyObservationToView,
    reconcileViewForReport,
    slot: observationSlot,
    recall: (ctx) => memory.recall(observationSlot(ctx)),
    forget: (key) => memory.forget(key),
  };
}

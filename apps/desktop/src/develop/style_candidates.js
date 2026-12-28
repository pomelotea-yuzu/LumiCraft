// FIX10 · 任务27：风格工具候选（参考匹配与参考取色赋色）及面板/监听/取消清理。
import { createColorAssignment, targetOptions } from "./color_assignment.js";
import { createMatchCandidate } from "./match_candidate.js";
import { matchRows } from "./match_panel.js";

export function createStyleCandidates({
  document,
  state,
  invoke,
  readReferenceSession,
  gestureController,
  requestPreview,
  status,
  fail,
}) {
  const abort = new AbortController();
  const { signal } = abort;
  const on = (el, type, fn, opts) => el?.addEventListener?.(type, fn, { ...(opts ?? {}), signal });

  const matchEls = {
    panel: document.getElementById("match-panel"),
    run: document.getElementById("match-run"),
    results: document.getElementById("match-results"),
    trial: document.getElementById("match-trial"),
    before: document.getElementById("match-before"),
    adopt: document.getElementById("match-adopt"),
    cancel: document.getElementById("match-cancel"),
  };
  const sampleAssignEls = {
    box: document.getElementById("sample-assign"),
    swatch: document.getElementById("sample-swatch"),
    target: document.getElementById("sample-target"),
    trial: document.getElementById("sample-trial"),
    adopt: document.getElementById("sample-adopt"),
    cancel: document.getElementById("sample-cancel"),
  };
  let matchAnalysis = null;
  let matchState = [];
  let matchRequest = 0;
  let colorAssignment = null;
  let matchCandidate = null;

  function syncMatchCandidateUi() {
    if (matchEls.adopt) matchEls.adopt.disabled = !matchCandidate?.canAdopt;
    if (matchEls.before) {
      matchEls.before.disabled = !matchCandidate?.active;
      matchEls.before.setAttribute("aria-pressed", String(Boolean(matchCandidate?.comparing)));
    }
  }

  function clearReferenceMatch() {
    matchRequest += 1;
    matchAnalysis = null;
    matchState = [];
    matchCandidate?.invalidate();
    if (matchEls.panel) matchEls.panel.hidden = true;
    syncMatchCandidateUi();
  }

  function renderMatchRows() {
    if (!matchEls.results) return;
    const frag = document.createDocumentFragment();
    for (const row of matchState) {
      const label = document.createElement("label");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = row.checked;
      box.disabled = !row.available;
      box.dataset.matchKey = row.key;
      const strength = document.createElement("input");
      strength.type = "range";
      strength.min = "0";
      strength.max = "100";
      strength.step = "1";
      strength.value = String(matchCandidate?.strengths?.[row.key] ?? 100);
      strength.disabled = !row.available;
      strength.setAttribute("aria-label", `${row.label}强度`);
      const out = document.createElement("output");
      out.textContent = `${strength.value}%`;
      box.addEventListener("change", () => {
        row.checked = box.checked;
        matchCandidate.setSelected(row.key, box.checked);
        if (matchCandidate.active) void matchCandidate.preview().then(syncMatchCandidateUi);
        else syncMatchCandidateUi();
      });
      strength.addEventListener("input", () => {
        out.textContent = `${strength.value}%`;
        matchCandidate.setStrength(row.key, Number(strength.value));
        syncMatchCandidateUi();
      });
      strength.addEventListener("change", () => {
        if (matchCandidate.active) void matchCandidate.preview().then(syncMatchCandidateUi);
      });
      label.append(box, ` ${row.label}`, strength, out);
      if (row.reason) {
        const hint = document.createElement("span");
        hint.className = "tool-hint";
        hint.textContent = ` ${row.reason}`;
        label.append(hint);
      }
      frag.append(label);
    }
    matchEls.results.replaceChildren(frag);
    syncMatchCandidateUi();
  }

  function syncSampleAssignUi() {
    if (!sampleAssignEls.box) return;
    const s = colorAssignment.sample;
    sampleAssignEls.box.hidden = !s;
    if (!s) return;
    sampleAssignEls.swatch.textContent = `已取色 ${s.r},${s.g},${s.b}（${s.space}${s.converted ? " · 已转换" : ""}）`;
    sampleAssignEls.swatch.style.background = `rgb(${s.r}, ${s.g}, ${s.b})`;
    const options = targetOptions(state.doc?.creative_style);
    sampleAssignEls.target.replaceChildren(
      ...options.map((opt) => {
        const node = document.createElement("option");
        node.value = opt.value;
        node.textContent = opt.label;
        return node;
      }),
    );
    if (!colorAssignment.target || !options.some((o) => o.value === (
      colorAssignment.target.kind === "gradient"
        ? `gradient:${colorAssignment.target.index}` : `duotone:${colorAssignment.target.part}`
    ))) {
      const first = options[0]?.value ?? "";
      colorAssignment.chooseTarget(first);
      sampleAssignEls.target.value = first;
    } else {
      sampleAssignEls.target.value = colorAssignment.target.kind === "gradient"
        ? `gradient:${colorAssignment.target.index}` : `duotone:${colorAssignment.target.part}`;
    }
    sampleAssignEls.trial.disabled = !colorAssignment.canTrial && !colorAssignment.active;
    sampleAssignEls.adopt.disabled = !colorAssignment.canAdopt;
    sampleAssignEls.cancel.disabled = false;
  }

  colorAssignment = createColorAssignment({
    readBaseline: () => ({ revision: state.revision, segment: state.doc?.creative_style ?? null }),
    previewDraft: async (segment) => {
      if (matchCandidate?.active) matchCandidate.invalidate();
      await gestureController.apply([{
        kind: "creativeStyle", clear: false, segmentJson: JSON.stringify(segment),
      }]);
      await requestPreview();
    },
    commitDraft: async () => {
      const result = await gestureController.finish();
      if (result && result.status !== "confirmed" && result.status !== "unchanged") {
        throw new Error(result.reason || `gesture.${result.status}`);
      }
    },
    cancelDraft: async () => { await gestureController.cancel(); await requestPreview(); },
    status: (text) => status(text),
  });

  matchCandidate = createMatchCandidate({
    readBaseline: () => ({
      revision: state.revision,
      segment: state.doc?.creative_style ?? null,
      referenceId: readReferenceSession?.() ?? "",
    }),
    previewDraft: async (segment) => {
      if (colorAssignment.active) colorAssignment.invalidate();
      await gestureController.apply([{
        kind: "creativeStyle", clear: false, segmentJson: JSON.stringify(segment),
      }]);
      await requestPreview();
    },
    commitDraft: async () => {
      const result = await gestureController.finish();
      if (result && result.status !== "confirmed" && result.status !== "unchanged") {
        throw new Error(result.reason || `gesture.${result.status}`);
      }
    },
    cancelDraft: async () => { await gestureController.cancel(); await requestPreview(); },
    status: (text) => status(text),
  });

  function applySample(sample) {
    colorAssignment.setSample(sample, state.revision);
    syncSampleAssignUi();
  }

  function invalidateCandidates() {
    colorAssignment.invalidate();
    matchCandidate.invalidate();
    syncSampleAssignUi();
    syncMatchCandidateUi();
  }

  function onReferenceChanged() {
    clearReferenceMatch();
    colorAssignment.invalidate();
    syncSampleAssignUi();
  }

  on(matchEls.run, "click", async () => {
    const sessionId = readReferenceSession?.();
    if (!sessionId || !state.sourceId) return;
    clearReferenceMatch();
    const request = matchRequest;
    const activation = state.activationId;
    const revision = state.revision;
    try {
      const analysis = await invoke("prod_reference_match_analyze", { req: { sessionId } });
      if (request !== matchRequest || activation !== state.activationId || revision !== state.revision) return;
      matchAnalysis = { analysis, activation, revision };
      matchState = matchRows(analysis);
      matchCandidate.start(analysis);
      if (matchEls.panel) matchEls.panel.hidden = false;
      renderMatchRows();
      status("匹配建议已生成，可逐项勾选、试用强度后采用");
    } catch (error) {
      fail(error?.message || String(error));
      if (matchEls.panel) matchEls.panel.hidden = false;
    }
  });
  on(matchEls.trial, "click", () => {
    void matchCandidate.preview().then(syncMatchCandidateUi).catch((error) => fail(error?.message || String(error)));
  });
  on(matchEls.before, "pointerdown", (event) => {
    event.preventDefault();
    void matchCandidate.compareBefore().then(syncMatchCandidateUi).catch((error) => fail(error?.message || String(error)));
  });
  for (const name of ["pointerup", "pointerleave", "pointercancel"]) {
    on(matchEls.before, name, () => {
      void matchCandidate.releaseCompare().then(syncMatchCandidateUi).catch((error) => fail(error?.message || String(error)));
    });
  }
  on(matchEls.adopt, "click", async () => {
    if (!matchAnalysis) return;
    const { activation, revision } = matchAnalysis;
    if (activation !== state.activationId || revision !== state.revision) {
      clearReferenceMatch();
      status("当前修法已变化，请重新匹配");
      return;
    }
    try {
      await matchCandidate.adopt();
      clearReferenceMatch();
    } catch (error) {
      fail(error?.message || String(error));
    }
  });
  on(matchEls.cancel, "click", clearReferenceMatch);

  on(sampleAssignEls.target, "change", (event) => {
    colorAssignment.chooseTarget(event.target.value);
    syncSampleAssignUi();
  });
  on(sampleAssignEls.trial, "click", () => {
    void colorAssignment.trial().then(syncSampleAssignUi).catch((error) => fail(error?.message || String(error)));
  });
  on(sampleAssignEls.adopt, "click", () => {
    void colorAssignment.adopt().then((ok) => {
      if (ok) colorAssignment.setSample(null, state.revision);
      syncSampleAssignUi();
    }).catch((error) => fail(error?.message || String(error)));
  });
  on(sampleAssignEls.cancel, "click", () => {
    void colorAssignment.cancel().then(syncSampleAssignUi).catch((error) => fail(error?.message || String(error)));
  });

  function dispose() {
    abort.abort();
    colorAssignment?.cancel?.();
    matchCandidate?.invalidate?.();
    if (matchEls.panel) matchEls.panel.hidden = true;
    if (matchEls.results) matchEls.results.replaceChildren();
    if (sampleAssignEls.box) sampleAssignEls.box.hidden = true;
  }

  return {
    applySample,
    syncSampleAssignUi,
    syncMatchCandidateUi,
    clearReferenceMatch,
    invalidateCandidates,
    onReferenceChanged,
    dispose,
  };
}

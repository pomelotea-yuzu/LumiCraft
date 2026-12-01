// C01 原型：任务切换、达标判定与本机运行记录。

import { PARAM_ORDER, cloneValues, neutralValues } from './dials.mjs';

export const PROTO_VERSION = 'c01-0.1.0';
export const COARSE_TOLERANCE = 10;
export const FINE_TOLERANCE = 2;

export const TASKS = [
  {
    id: 'pair-warm',
    dialId: 'tone-temperature',
    photo: 'color',
    prompt: '把照片提亮并暖一点，尽量接近参考。',
    targets: { exposure: 24, temperature: 24 },
  },
  {
    id: 'pair-range',
    dialId: 'highlight-shadow',
    photo: 'light',
    prompt: '让最亮处压暗一点，同时抬亮最暗处，尽量接近参考。',
    targets: { highlights: -20, shadows: 24 },
  },
  {
    id: 'pair-color',
    dialId: 'contrast-vibrance',
    photo: 'color',
    prompt: '让偏淡的色彩稍浓一点，同时把明暗反差放柔，尽量接近参考。',
    targets: { contrast: -20, vibrance: 24 },
  },
];

export function taskById(id) {
  return TASKS.find((task) => task.id === id) ?? null;
}

export function targetParams(task) {
  return PARAM_ORDER.filter((key) => key in task.targets);
}

export function otherParams(task) {
  return PARAM_ORDER.filter((key) => !(key in task.targets));
}

// 粗调每目标 ±10、精调每目标 ±2（含端点），未调的四项必须保持起点值。
export function checkStage(values, task, stage, start = neutralValues()) {
  const tolerance = stage === 'coarse' ? COARSE_TOLERANCE : FINE_TOLERANCE;
  const perTarget = {};
  let targetsOk = true;
  for (const key of targetParams(task)) {
    const deviation = Math.abs(values[key] - task.targets[key]);
    perTarget[key] = { value: values[key], target: task.targets[key], deviation, within: deviation <= tolerance };
    if (!perTarget[key].within) targetsOk = false;
  }
  const untouched = {};
  let untouchedOk = true;
  for (const key of otherParams(task)) {
    const same = values[key] === start[key];
    untouched[key] = { value: values[key], start: start[key], same };
    if (!same) untouchedOk = false;
  }
  return { stage, tolerance, perTarget, untouched, targetsOk, untouchedOk, pass: targetsOk && untouchedOk };
}

export function createRunRecorder() {
  return { runs: [], entries: [], frames: [], seq: 0 };
}

function currentRun(recorder, taskId, mode) {
  return recorder.runs.find((run) => run.taskId === taskId && run.mode === mode) ?? null;
}

// 一次运行 = 一个任务 × 一个模式；切换模式或任务先恢复同一照片与全零六值。
export function startRun(recorder, { taskId, mode, photo }) {
  const task = taskById(taskId);
  if (!task) throw new Error(`unknown task: ${taskId}`);
  const index = recorder.runs.filter((run) => run.taskId === taskId).length + 1;
  const run = {
    taskId,
    mode,
    runIndex: index,
    photo,
    stage: 'coarse',
    start: neutralValues(),
    coarseEnd: null,
    fineEnd: null,
    coarseResult: null,
    fineResult: null,
    coarseOperations: 0,
    fineOperations: 0,
    rework: [],
    note: '',
    startedAt: Date.now(),
  };
  recorder.runs.push(run);
  recorder.current = run;
  return run;
}

export function activeRun(recorder) {
  return recorder.current ?? null;
}

// 同一任务 × 同一模式在成绩记录前重复进入视为同一次运行，避免换图或重试造成重复计数。
export function ensureRun(recorder, { taskId, mode, photo }) {
  const existing = currentRun(recorder, taskId, mode);
  if (existing && !existing.coarseEnd && !existing.fineEnd) {
    existing.stage = 'coarse';
    existing.photo = photo ?? existing.photo;
    existing.start = neutralValues();
    recorder.current = existing;
    return existing;
  }
  return startRun(recorder, { taskId, mode, photo });
}

export function setStage(recorder, stage) {
  const run = activeRun(recorder);
  if (!run) return null;
  run.stage = stage;
  return run;
}

export function commitStage(recorder, values) {
  const run = activeRun(recorder);
  if (!run) return null;
  const snapshot = cloneValues(values);
  const result = checkStage(snapshot, taskById(run.taskId), run.stage, run.start);
  if (run.stage === 'coarse') {
    run.coarseEnd = snapshot;
    run.coarseResult = result;
  } else {
    run.fineEnd = snapshot;
    run.fineResult = result;
  }
  return result;
}

// 松手算一次拖动；独立点击与非重复按键各算一次；同一按住动作的自动重复不加分。
export function noteOperation(recorder, { kind, repeat = false, values, note }) {
  const run = activeRun(recorder);
  if (!run) return null;
  const counted = kind === 'autoRepeat' ? false : true;
  if (counted) {
    if (run.stage === 'coarse') run.coarseOperations += 1;
    else run.fineOperations += 1;
  }
  if (note) run.rework.push({ stage: run.stage, kind, note });
  recorder.entries.push({
    at: Date.now(),
    task: run.taskId,
    mode: run.mode,
    runIndex: run.runIndex,
    stage: run.stage,
    kind,
    repeat,
    counted,
    values: cloneValues(values ?? run.start),
  });
  return run;
}

export function noteRework(recorder, reason) {
  const run = activeRun(recorder);
  if (!run) return;
  run.rework.push({ stage: run.stage, reason });
}

// 帧证据：只记绘制提交，不当作屏幕呈现时间。
export function recordFrame(recorder, { revision, values, hash, phase }) {
  const run = activeRun(recorder);
  recorder.seq += 1;
  const frame = {
    seq: recorder.seq,
    at: Date.now(),
    task: run?.taskId ?? null,
    mode: run?.mode ?? null,
    stage: run?.stage ?? null,
    revision,
    values: cloneValues(values),
    hash,
    phase,
  };
  recorder.frames.push(frame);
  return frame;
}

export function buildManifest({ environment, regions, samples }) {
  return {
    proto: PROTO_VERSION,
    generatedAt: new Date().toISOString(),
    environment,
    samples,
    regions,
    tasks: TASKS.map((task) => ({
      id: task.id,
      dial: task.dialId,
      photo: task.photo,
      prompt: task.prompt,
      targets: task.targets,
      coarseTolerance: COARSE_TOLERANCE,
      fineTolerance: FINE_TOLERANCE,
    })),
  };
}

export function toText(recorder) {
  const lines = recorder.runs.map((run) =>
    JSON.stringify({
      kind: 'run',
      task: run.taskId,
      mode: run.mode,
      runIndex: run.runIndex,
      photo: run.photo,
      coarseEnd: run.coarseEnd,
      fineEnd: run.fineEnd,
      coarsePass: run.coarseResult?.pass ?? null,
      finePass: run.fineResult?.pass ?? null,
      coarseOperations: run.coarseOperations,
      fineOperations: run.fineOperations,
      rework: run.rework,
      note: run.note,
    }),
  );
  for (const entry of recorder.entries) lines.push(JSON.stringify({ kind: 'input', ...entry }));
  for (const frame of recorder.frames) lines.push(JSON.stringify({ kind: 'frame', ...frame }));
  return `${lines.join('\n')}\n`;
}

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  COARSE_TOLERANCE, FINE_TOLERANCE, PROTO_VERSION, TASKS, buildManifest, checkStage,
  commitStage, createRunRecorder, ensureRun, noteOperation, recordFrame,
  setStage, startRun, targetParams, toText,
} from '../src/study.mjs';
import { neutralValues } from '../src/dials.mjs';

test('C01-04 三个双轴任务、照片与数值目标固定', () => {
  assert.deepEqual(TASKS.map((task) => task.id), ['pair-warm', 'pair-range', 'pair-color']);
  assert.deepEqual(TASKS.map((task) => task.photo), ['color', 'light', 'color']);
  assert.deepEqual(TASKS.map((task) => task.dialId), ['tone-temperature', 'highlight-shadow', 'contrast-vibrance']);
  assert.deepEqual(targetParams(TASKS[0]), ['exposure', 'temperature']);
  assert.deepEqual(TASKS[0].targets, { exposure: 24, temperature: 24 });
  assert.deepEqual(TASKS[1].targets, { highlights: -20, shadows: 24 });
  assert.deepEqual(TASKS[2].targets, { contrast: -20, vibrance: 24 });
});

test('C01-04 粗调 ±10、精调 ±2 且其余四项不变', () => {
  const task = TASKS[0];
  const coarseHit = checkStage({ ...neutralValues(), exposure: 15, temperature: 33 }, task, 'coarse');
  assert.equal(coarseHit.tolerance, COARSE_TOLERANCE);
  assert.equal(coarseHit.pass, true);
  const coarseMiss = checkStage({ ...neutralValues(), exposure: 13, temperature: 24 }, task, 'coarse');
  assert.equal(coarseMiss.pass, false);
  assert.equal(coarseMiss.perTarget.exposure.within, false);
  const fineHit = checkStage({ ...neutralValues(), exposure: 22, temperature: 26 }, task, 'fine');
  assert.equal(fineHit.tolerance, FINE_TOLERANCE);
  assert.equal(fineHit.pass, true);
  const fineMiss = checkStage({ ...neutralValues(), exposure: 21, temperature: 24 }, task, 'fine');
  assert.equal(fineMiss.pass, false, '曝光偏差 3 超出 ±2，不得记为达标');
  assert.equal(fineMiss.perTarget.exposure.within, false);
  const touchedOther = checkStage({ ...neutralValues(), exposure: 24, temperature: 24, contrast: 5 }, task, 'fine');
  assert.equal(touchedOther.untouchedOk, false);
  assert.equal(touchedOther.pass, false);
});

test('C01-04 拖动计一次、按键自动重复不加分', () => {
  const recorder = createRunRecorder();
  startRun(recorder, { taskId: 'pair-warm', mode: 'A', photo: 'color' });
  noteOperation(recorder, { kind: 'dialDrag', values: neutralValues() });
  noteOperation(recorder, { kind: 'keyStep', values: neutralValues() });
  noteOperation(recorder, { kind: 'autoRepeat', repeat: true, values: neutralValues() });
  noteOperation(recorder, { kind: 'autoRepeat', repeat: true, values: neutralValues() });
  const run = recorder.current;
  assert.equal(run.coarseOperations, 2, '一次拖动 + 一次非重复按键，两次自动重复不计');
  setStage(recorder, 'fine');
  noteOperation(recorder, { kind: 'sliderDrag', values: neutralValues() });
  assert.equal(run.fineOperations, 1);
  assert.equal(recorder.entries.filter((entry) => entry.kind === 'autoRepeat').every((entry) => entry.counted === false), true);
});

test('C01-04 同一任务模式未记成绩前重跑算同一次运行', () => {
  const recorder = createRunRecorder();
  const first = ensureRun(recorder, { taskId: 'pair-range', mode: 'A', photo: 'light' });
  const again = ensureRun(recorder, { taskId: 'pair-range', mode: 'A', photo: 'light' });
  assert.equal(first, again);
  assert.equal(recorder.runs.length, 1);
  commitStage(recorder, { ...neutralValues(), highlights: -20, shadows: 24 });
  const next = ensureRun(recorder, { taskId: 'pair-range', mode: 'A', photo: 'light' });
  assert.notEqual(next, first);
  assert.equal(next.runIndex, 2);
});

test('C01-05 阶段结果与帧记录进入可复核文本', () => {
  const recorder = createRunRecorder();
  startRun(recorder, { taskId: 'pair-color', mode: 'B', photo: 'color' });
  const coarse = commitStage(recorder, { ...neutralValues(), contrast: -18, vibrance: 30 });
  assert.equal(coarse.pass, true);
  setStage(recorder, 'fine');
  commitStage(recorder, { ...neutralValues(), contrast: -20, vibrance: 24 });
  recordFrame(recorder, { revision: 7, values: neutralValues(), hash: 'deadbeefdeadbeef:40000', phase: 'pre-release' });
  const text = toText(recorder);
  const lines = text.trim().split('\n').map((line) => JSON.parse(line));
  const runLine = lines.find((line) => line.kind === 'run');
  assert.equal(runLine.mode, 'B');
  assert.equal(runLine.finePass, true);
  const frameLine = lines.find((line) => line.kind === 'frame');
  assert.equal(frameLine.phase, 'pre-release');
  assert.equal(frameLine.hash, 'deadbeefdeadbeef:40000');
  assert.equal(runLine.note, '', '卡点与返工原因由开发者本人补写，默认空');
});

test('C01-05 清单不含原片路径与个人身份字段', () => {
  const manifest = buildManifest({
    environment: { proto: PROTO_VERSION, inputDevice: '触控板' },
    regions: { midtone: { x: 0, y: 0, width: 8, height: 8 } },
    samples: { color: { alias: 'color', license: '自有', previewSize: [720, 540] } },
  });
  const text = JSON.stringify(manifest);
  for (const banned of ['datasets/', '/Users/', 'name', 'email']) {
    assert.equal(text.includes(banned), false, `清单含敏感字段 ${banned}`);
  }
  assert.ok(text.includes('"alias":"color"'));
});

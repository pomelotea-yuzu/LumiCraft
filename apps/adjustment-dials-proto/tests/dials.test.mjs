import test from 'node:test';
import assert from 'node:assert/strict';

import {
  DIALS, LAYOUT, PARAM_ORDER, buildControlSpec, beginGesture, cancelGesture,
  cloneValues, commitGesture, createEditor, gestureValues, invalidateDraft,
  isSnapshotCurrent, markerOffset, moveGesture, neutralValues, resetEditor, setSlider, snapshot,
} from '../src/dials.mjs';

const SENTINELS = [-7, 13, -21, 5, 31, -3];

function editorWithPair(dialId, startH, startV) {
  const dial = DIALS.find((item) => item.id === dialId);
  const values = Object.fromEntries(PARAM_ORDER.map((key, index) => [key, SENTINELS[index]]));
  values[dial.horizontal] = startH;
  values[dial.vertical] = startV;
  return { editor: createEditor(values), dial };
}

// 拖动后除该盘两项外的四项必须逐字不变。
function assertOthersUntouched(editor, dial) {
  for (const key of PARAM_ORDER) {
    if (key === dial.horizontal || key === dial.vertical) continue;
    assert.equal(editor.draft[key], SENTINELS[PARAM_ORDER.indexOf(key)], `${key} 不应被该盘改动`);
  }
}

function drag(dialId, startH, startV, dx, dy) {
  const { editor, dial } = editorWithPair(dialId, startH, startV);
  const gesture = beginGesture(editor, dialId, 50, 50);
  moveGesture(editor, gesture, 50 + dx, 50 + dy);
  const pair = { h: editor.draft[dial.horizontal], v: editor.draft[dial.vertical] };
  assertOthersUntouched(editor, dial);
  return { editor, dial, gesture, ...pair };
}

const CASES = [
  { name: '四向单轴（中性起点）', start: [0, 0], moves: [[[13, 0], [10, 0]], [[-13, 0], [-10, 0]], [[0, -13], [0, 10]], [[0, 13], [0, -10]]] },
  { name: '四向单轴（偏心按下）', start: [22, -18], moves: [[[13, 0], [32, -18]], [[-13, 0], [12, -18]], [[0, -13], [22, -8]], [[0, 13], [22, -28]]] },
  { name: '死区与量化', start: [22, -18], moves: [[[3, -3], [22, -18]], [[3.9, -3.9], [22, -18]], [[4, -4], [23, -17]]] },
  { name: '负向斜拖', start: [22, -18], moves: [[[-13, 23], [12, -38]]] },
  { name: '一轴已到端点', start: [100, -18], moves: [[[13, -23], [100, 2]]] },
];

for (const dial of DIALS) {
  test(`C01-01 ${dial.id} 单轴、死区、量化与端点`, () => {
    for (const item of CASES) {
      for (const [move, expected] of item.moves) {
        const result = drag(dial.id, item.start[0], item.start[1], move[0], move[1]);
        assert.deepEqual([result.h, result.v], expected, `${dial.id} · ${item.name} · 位移 ${move}`);
        assert.equal(result.editor.values[dial.horizontal], item.start[0], '未松手不得提交');
        assert.equal(result.editor.values[dial.vertical], item.start[1], '未松手不得提交');
      }
    }
  });

  test(`C01-01 ${dial.id} 斜拖后拖回按下点回到手势起始值`, () => {
    const { editor } = drag(dial.id, 22, -18, 13, -23);
    assert.equal(editor.draft[dial.horizontal], 32);
    assert.equal(editor.draft[dial.vertical], 2);
    moveGesture(editor, editor.gesture, 50, 50);
    assert.deepEqual([editor.draft[dial.horizontal], editor.draft[dial.vertical]], [22, -18]);
    assert.equal(commitGesture(editor, editor.gesture), true);
    assert.deepEqual([editor.values[dial.horizontal], editor.values[dial.vertical]], [22, -18]);
    assertOthersUntouched(editor, dial);
  });

  test(`C01-02 ${dial.id} 按下不改值、pointercancel 后重做`, () => {
    const { editor } = editorWithPair(dial.id, 22, -18);
    const before = cloneValues(editor.draft);
    const gesture = beginGesture(editor, dial.id, 62, 38);
    assert.deepEqual([editor.draft[dial.horizontal], editor.draft[dial.vertical]], [22, -18], '按下不改值');
    moveGesture(editor, gesture, 75, 15);
    assert.deepEqual([editor.draft[dial.horizontal], editor.draft[dial.vertical]], [32, 2]);
    cancelGesture(editor, gesture);
    assert.deepEqual([editor.draft[dial.horizontal], editor.draft[dial.vertical]], [22, -18]);
    assert.equal(commitGesture(editor, gesture), false, '已取消的旧指针松手不改值');
    assert.deepEqual(cloneValues(editor.values), before, '此前已结束的操作不受影响');
    const redo = beginGesture(editor, dial.id, 62, 38);
    moveGesture(editor, redo, 75, 15);
    commitGesture(editor, redo);
    assert.deepEqual([editor.values[dial.horizontal], editor.values[dial.vertical]], [32, 2]);
  });

  test(`C01-02 ${dial.id} 拖动中 Escape 取消、旧指针松手不提交、再拖正常`, () => {
    const { editor } = editorWithPair(dial.id, 22, -18);
    const gesture = beginGesture(editor, dial.id, 40, 70);
    moveGesture(editor, gesture, 53, 47);
    assert.deepEqual([editor.draft[dial.horizontal], editor.draft[dial.vertical]], [32, 2]);
    cancelGesture(editor, gesture);
    assert.deepEqual([editor.draft[dial.horizontal], editor.draft[dial.vertical]], [22, -18], 'Escape 恢复本次起点');
    assert.equal(commitGesture(editor, gesture), false, '原指针松手不得提交旧值');
    const redo = beginGesture(editor, dial.id, 40, 70);
    moveGesture(editor, redo, 53, 47);
    commitGesture(editor, redo);
    assert.deepEqual([editor.values[dial.horizontal], editor.values[dial.vertical]], [32, 2]);
  });
}

test('C01-02 滑块反向映射与圆盘标记联动', () => {
  const dial = DIALS[0];
  const { editor } = editorWithPair(dial.id, 32, 2);
  setSlider(editor, dial.horizontal, -100);
  assert.deepEqual([editor.draft[dial.horizontal], editor.draft[dial.vertical]], [-100, 2]);
  setSlider(editor, dial.vertical, 100);
  assert.deepEqual([editor.draft[dial.horizontal], editor.draft[dial.vertical]], [-100, 100]);
  assert.equal(editor.draft.exposure, 100, '滑块只改单项');
  const offset = markerOffset(-100, 100, LAYOUT.dialDiameter / 2);
  assert.ok(offset.x < 0 && offset.y < 0, '两滑块到端点时标记在圆盘左上边界');
  assert.equal(Math.round(Math.hypot(offset.x, offset.y)), LAYOUT.dialDiameter / 2);
});

test('C01-01 手势映射本身：死区、量化、独立限幅', () => {
  const gesture = { pressX: 0, pressY: 0, start: { horizontal: 22, vertical: -18 }, cancelled: false };
  assert.deepEqual(gestureValues(gesture, 3, -3), { horizontal: 22, vertical: -18 });
  assert.deepEqual(gestureValues(gesture, 3.9, -3.9), { horizontal: 22, vertical: -18 });
  assert.deepEqual(gestureValues(gesture, 4, -4), { horizontal: 23, vertical: -17 });
  assert.deepEqual(gestureValues(gesture, 13, -23), { horizontal: 32, vertical: 2 });
  const capped = { pressX: 0, pressY: 0, start: { horizontal: 100, vertical: -18 }, cancelled: false };
  assert.deepEqual(gestureValues(capped, 13, -23), { horizontal: 100, vertical: 2 });
});

test('C01-02 切任务、换图与取消使旧草稿失效', () => {
  const dial = DIALS[1];
  const { editor } = editorWithPair(dial.id, 0, 0);
  const gesture = beginGesture(editor, dial.id, 10, 10);
  moveGesture(editor, gesture, 23, -13);
  const stale = snapshot(editor);
  assert.equal(isSnapshotCurrent(editor, stale), true);
  resetEditor(editor, neutralValues());
  assert.equal(isSnapshotCurrent(editor, stale), false, '换图后旧草稿序号失效');
  const redo = beginGesture(editor, dial.id, 10, 10);
  moveGesture(editor, redo, 23, -13);
  const fresh = snapshot(editor);
  cancelGesture(editor, redo);
  assert.equal(isSnapshotCurrent(editor, fresh), false, '取消同样作废已排队草稿');
  invalidateDraft(editor);
  assert.equal(isSnapshotCurrent(editor, fresh), false);
});

test('C01-03 A/B 六滑块规格等价，B 无盘面元素', () => {
  const a = buildControlSpec('A');
  const b = buildControlSpec('B');
  assert.equal(a.length, 3);
  assert.equal(b.length, 3);
  for (let i = 0; i < a.length; i += 1) {
    assert.equal(a[i].placeholderHeightPx, b[i].placeholderHeightPx, 'B 保留等高空白');
    assert.equal(a[i].captionHeightPx, b[i].captionHeightPx, 'B 同样占用轴说明槽位，滑块纵向位置不因标签偏移');
    assert.equal(a[i].dialVisible, true);
    assert.equal(b[i].dialVisible, false);
    assert.deepEqual(
      a[i].sliders.map((item) => item.label),
      b[i].sliders.map((item) => item.label),
    );
    for (let j = 0; j < a[i].sliders.length; j += 1) {
      const one = a[i].sliders[j];
      const two = b[i].sliders[j];
      assert.equal(one.param, two.param);
      assert.equal(one.min, two.min);
      assert.equal(one.max, two.max);
      assert.equal(one.step, two.step);
      assert.equal(one.widthPx, two.widthPx);
      assert.equal(one.hitHeightPx, two.hitHeightPx);
      assert.equal(two.axisLabel, '', 'B 不渲染轴标签');
    }
    assert.ok(a[i].axisLabels.horizontal && a[i].endLabels.top, '方向标识仅 A 可见');
    assert.deepEqual(b[i].endLabels, { left: '', right: '', top: '', bottom: '' });
  }
  assert.deepEqual(a.map((item) => item.sliders.map((slider) => slider.param)).flat().sort(), PARAM_ORDER.slice().sort());
});

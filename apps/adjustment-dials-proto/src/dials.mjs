// C01 原型：六值状态、纯手势映射与控件规格。不依赖 DOM，Node 可直接回放。

export const PARAM_ORDER = ['exposure', 'temperature', 'highlights', 'shadows', 'contrast', 'vibrance'];

export const PARAM_LABELS = {
  exposure: '曝光',
  temperature: '色温',
  highlights: '高光',
  shadows: '阴影',
  contrast: '对比度',
  vibrance: '自然饱和度',
};

export const VALUE_MIN = -100;
export const VALUE_MAX = 100;
export const SLIDER_STEP = 1;
export const DEADZONE_PX = 3;

export const LAYOUT = {
  viewportMinWidth: 1120,
  viewportMinHeight: 720,
  canvasWidth: 720,
  canvasHeight: 540,
  railWidth: 328,
  dialDiameter: 100,
  dialPlaceholderHeight: 100,
  axisCaptionHeight: 28,
  sliderWidth: 288,
  sliderHitHeight: 28,
};

export const DIALS = [
  {
    id: 'tone-temperature',
    label: '明暗与冷暖',
    horizontal: 'temperature',
    vertical: 'exposure',
    axisLabels: { horizontal: '色温 · 冷 → 暖', vertical: '曝光 · 暗 → 亮' },
    endLabels: { left: '冷', right: '暖', top: '亮', bottom: '暗' },
  },
  {
    id: 'highlight-shadow',
    label: '高光与阴影',
    horizontal: 'shadows',
    vertical: 'highlights',
    axisLabels: { horizontal: '阴影 · 压暗 → 提亮', vertical: '高光 · 压暗 → 提亮' },
    endLabels: { left: '压暗', right: '提亮', top: '提亮', bottom: '压暗' },
  },
  {
    id: 'contrast-vibrance',
    label: '反差与浓淡',
    horizontal: 'vibrance',
    vertical: 'contrast',
    axisLabels: { horizontal: '自然饱和度 · 淡 → 浓', vertical: '对比度 · 柔 → 强' },
    endLabels: { left: '淡', right: '浓', top: '强', bottom: '柔' },
  },
];

export function neutralValues() {
  return Object.fromEntries(PARAM_ORDER.map((key) => [key, 0]));
}

export function cloneValues(values) {
  return {
    exposure: values.exposure,
    temperature: values.temperature,
    highlights: values.highlights,
    shadows: values.shadows,
    contrast: values.contrast,
    vibrance: values.vibrance,
  };
}

export function clampValue(value) {
  if (!Number.isFinite(value)) return 0;
  return Math.max(VALUE_MIN, Math.min(VALUE_MAX, Math.round(value)));
}

// 屏幕位移换算到轴正方向（右、上为正）后的单轴增量：死区 3px，扣除后每满 1px 进一格。
export function axisDelta(displacement) {
  const magnitude = Math.max(0, Math.abs(displacement) - DEADZONE_PX);
  const steps = Math.floor(magnitude);
  if (steps === 0) return 0;
  return displacement > 0 ? steps : -steps;
}

export function dialFor(id) {
  return DIALS.find((dial) => dial.id === id) ?? null;
}

export function createEditor(initial = neutralValues()) {
  const values = cloneValues(initial);
  return {
    values,
    draft: cloneValues(values),
    revision: 1,
    epoch: 1,
    gesture: null,
  };
}

function bump(editor) {
  editor.revision += 1;
}

// 换图、切任务或取消：作废旧草稿，队列中的旧提交不得画回。
export function invalidateDraft(editor) {
  editor.epoch += 1;
  editor.revision += 1;
}

// 换图、切任务或重置：以给定六值重新作为起点，旧草稿序号自然失效。
export function resetEditor(editor, values = neutralValues()) {
  editor.values = cloneValues(values);
  editor.draft = cloneValues(values);
  editor.gesture = null;
  invalidateDraft(editor);
  return editor;
}

export function frameIsCurrent(editor, revision) {
  return revision === editor.revision;
}

export function snapshot(editor) {
  return { revision: editor.revision, epoch: editor.epoch, values: cloneValues(editor.draft) };
}

export function isSnapshotCurrent(editor, snap) {
  return Boolean(snap) && snap.epoch === editor.epoch && snap.revision === editor.revision;
}

export function beginGesture(editor, dialId, pointerX, pointerY) {
  const dial = dialFor(dialId);
  if (!dial) throw new Error(`unknown dial: ${dialId}`);
  const gesture = {
    dialId,
    pressX: pointerX,
    pressY: pointerY,
    start: {
      horizontal: editor.values[dial.horizontal],
      vertical: editor.values[dial.vertical],
    },
    cancelled: false,
    moved: false,
  };
  editor.gesture = gesture;
  return gesture;
}

export function gestureValues(gesture, pointerX, pointerY) {
  const dx = pointerX - gesture.pressX;
  const dy = -(pointerY - gesture.pressY);
  return {
    horizontal: clampValue(gesture.start.horizontal + axisDelta(dx)),
    vertical: clampValue(gesture.start.vertical + axisDelta(dy)),
  };
}

// 拖动过程中的目标对只写草稿，画布、滑块与标记都从草稿派生。
export function moveGesture(editor, gesture, pointerX, pointerY) {
  if (gesture.cancelled || editor.gesture !== gesture) return editor.draft;
  const next = gestureValues(gesture, pointerX, pointerY);
  const dial = dialFor(gesture.dialId);
  if (next.horizontal !== editor.draft[dial.horizontal] || next.vertical !== editor.draft[dial.vertical]) {
    gesture.moved = true;
  }
  editor.draft[dial.horizontal] = next.horizontal;
  editor.draft[dial.vertical] = next.vertical;
  bump(editor);
  return editor.draft;
}

export function commitGesture(editor, gesture) {
  if (gesture.cancelled || editor.gesture !== gesture) return false;
  editor.values = cloneValues(editor.draft);
  editor.gesture = null;
  bump(editor);
  return true;
}

// 取消：回到本次手势起点，不留半次变更，也不影响此前已结束的操作。
export function cancelGesture(editor, gesture) {
  const dial = dialFor(gesture.dialId);
  gesture.cancelled = true;
  editor.draft[dial.horizontal] = gesture.start.horizontal;
  editor.draft[dial.vertical] = gesture.start.vertical;
  if (editor.gesture === gesture) editor.gesture = null;
  invalidateDraft(editor);
  return editor.draft;
}

// 滑块只改单项。
export function setSlider(editor, param, value) {
  if (!PARAM_ORDER.includes(param)) throw new Error(`unknown param: ${param}`);
  const next = clampValue(value);
  if (editor.draft[param] === next) return false;
  editor.draft[param] = next;
  editor.values[param] = next;
  bump(editor);
  return true;
}

// 方形值域径向映射进圆盘：方向保留，沿射线到方形边界为满刻度，映射到同方向圆边。
export function markerOffset(horizontalValue, verticalValue, radius = LAYOUT.dialDiameter / 2) {
  const nx = horizontalValue / VALUE_MAX;
  const ny = verticalValue / VALUE_MAX;
  const length = Math.hypot(nx, ny);
  if (length === 0) return { x: 0, y: 0 };
  const reach = Math.max(Math.abs(nx), Math.abs(ny)) * radius;
  return { x: (nx / length) * reach, y: (-ny / length) * reach };
}

// A/B 共用控件规格：六滑块位置、尺寸、命中区、步长与标签一致，差异只在盘面是否渲染。
export function buildControlSpec(mode) {
  return DIALS.map((dial) => ({
    dialId: dial.id,
    label: dial.label,
    dialVisible: mode === 'A',
    dialLabel: mode === 'A' ? dial.label : '',
    axisLabels: mode === 'A' ? dial.axisLabels : { horizontal: '', vertical: '' },
    endLabels: mode === 'A' ? dial.endLabels : { left: '', right: '', top: '', bottom: '' },
    placeholderHeightPx: mode === 'A' ? LAYOUT.dialDiameter : LAYOUT.dialPlaceholderHeight,
    captionHeightPx: LAYOUT.axisCaptionHeight,
    sliders: [dial.horizontal, dial.vertical]
      .slice()
      .sort((a, b) => PARAM_ORDER.indexOf(a) - PARAM_ORDER.indexOf(b))
      .map((param) => ({
        param,
        orientation: param === dial.horizontal ? 'horizontal' : 'vertical',
        axisLabel: mode === 'A' ? dial.axisLabels[param === dial.horizontal ? 'horizontal' : 'vertical'] : '',
        label: PARAM_LABELS[param],
        min: VALUE_MIN,
        max: VALUE_MAX,
        step: SLIDER_STEP,
        widthPx: LAYOUT.sliderWidth,
        hitHeightPx: LAYOUT.sliderHitHeight,
      })),
  }));
}

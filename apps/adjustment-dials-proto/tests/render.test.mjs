import test from 'node:test';
import assert from 'node:assert/strict';

import {
  MIXED_VECTOR, ZERO_VECTOR, applyParams, bufferHash, compareBuffers,
  directionReport, lumaOfPixel, regionStats, valuesOf,
} from '../src/render.mjs';
import { PARAM_ORDER, neutralValues } from '../src/dials.mjs';

function solid(width, height, [r, g, b]) {
  const data = new Uint8ClampedArray(width * height * 4);
  for (let i = 0; i < data.length; i += 4) {
    data[i] = r; data[i + 1] = g; data[i + 2] = b; data[i + 3] = 255;
  }
  return { width, height, data };
}

// 合成夹具：四角分别是中间调、亮区、暗区、低饱和近中性区，供方向判据取样。
function fixture() {
  const buf = solid(80, 80, [128, 128, 128]);
  const put = (x, y, w, h, rgb) => {
    for (let j = 0; j < h; j += 1) {
      for (let i = 0; i < w; i += 1) {
        const idx = ((y + j) * buf.width + (x + i)) * 4;
        buf.data[idx] = rgb[0]; buf.data[idx + 1] = rgb[1]; buf.data[idx + 2] = rgb[2];
      }
    }
  };
  put(0, 0, 40, 40, [220, 220, 220]);
  put(40, 40, 40, 40, [30, 30, 30]);
  put(0, 40, 40, 40, [126, 130, 128]);
  put(40, 0, 40, 40, [140, 132, 124]);
  return buf;
}

const REGIONS = {
  midtone: { x: 20, y: 20, width: 20, height: 20 },
  bright: { x: 2, y: 2, width: 30, height: 30 },
  dark: { x: 45, y: 45, width: 30, height: 30 },
  neutral: { x: 2, y: 45, width: 30, height: 30 },
  lowSat: { x: 45, y: 2, width: 30, height: 30 },
};

test('C01-03 全零基线等于源缓冲', () => {
  const src = fixture();
  const out = applyParams(src, neutralValues());
  assert.equal(compareBuffers(src, out).maxDiff, 0);
  assert.equal(bufferHash(src), bufferHash(out));
});

test('C01-03 渲染不改动源缓冲', () => {
  const src = fixture();
  const copy = { ...src, data: src.data.slice() };
  applyParams(src, valuesOf(MIXED_VECTOR));
  assert.deepEqual(Array.from(src.data), Array.from(copy.data));
});

test('C01-03 六项正负输入符合区域判据', () => {
  const rows = directionReport(fixture(), REGIONS);
  assert.equal(rows.length, 12, '六项正反各一次');
  for (const row of rows) {
    assert.equal(row.pass, true, `${row.param} ${row.sign > 0 ? '+' : '-'} 未达标：${JSON.stringify(row)}`);
  }
});

test('C01-03 高光与阴影不越界影响对侧取样区', () => {
  const rows = directionReport(fixture(), REGIONS).filter((row) => row.param === 'highlights' || row.param === 'shadows');
  assert.equal(rows.length, 4);
  for (const row of rows) {
    assert.ok('guardDelta' in row);
    assert.ok(Math.abs(row.guardDelta) <= 1, `${row.param} 对侧变化超过一个码值：${row.guardDelta}`);
  }
});

test('C01-03 亮度使用 .2126R+.7152G+.0722B 的显示码值', () => {
  assert.equal(lumaOfPixel(255, 0, 0), 255 * 0.2126);
  const stats = regionStats(solid(4, 4, [10, 20, 30]), { x: 0, y: 0, width: 4, height: 4 });
  assert.ok(Math.abs(stats.luma - lumaOfPixel(10, 20, 30)) < 1e-9);
  assert.equal(stats.redMinusBlue, -20);
  assert.equal(stats.spread, 20);
});

test('C01-03 两组同图同值的中性与混合向量像素一致', () => {
  const src = fixture();
  for (const vector of [ZERO_VECTOR, MIXED_VECTOR]) {
    const values = valuesOf(vector);
    const first = applyParams(src, values);
    const second = applyParams(src, values);
    const parity = compareBuffers(first, second);
    assert.equal(parity.sameSize, true);
    assert.equal(parity.maxDiff, 0, `${vector} 同值不同次渲染出现差值`);
    assert.equal(parity.diffPixels, 0);
    assert.equal(parity.hashA, parity.hashB);
  }
});

test('C01-03 混合向量按参数顺序装配', () => {
  const values = valuesOf(MIXED_VECTOR);
  assert.deepEqual(Object.keys(values), PARAM_ORDER);
  assert.deepEqual(Object.values(values), MIXED_VECTOR);
});

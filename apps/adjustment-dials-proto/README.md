# C01 圆盘／滑块对照原型

`openspec/changes/2026-12-01-validate-adjustment-dials/` 的隔离本机原型。不是产品入口，不接 `apps/desktop/` 与正式管线，无新增生产依赖。

## 运行

```bash
python3 -m http.server 8765 --bind 127.0.0.1 --directory apps/adjustment-dials-proto
```

同一台 Mac 上用 Safari 打开 `http://127.0.0.1:8765/`，窗口可用区域 ≥ `1120 × 720 CSS px`、缩放 100%。装不下时调整窗口，不隐藏控件、不缩小预览。

服务根目录只有本原型，不含 `datasets/`。照片经页面文件选择器读入内存，不上传、不落盘；原片路径与元数据不写入任何导出记录。

## 机械检查

```bash
node --test apps/adjustment-dials-proto/tests/*.test.mjs
```

覆盖回放表（三盘各一遍：正反单轴、偏心按下、死区与量化、斜拖归位、负向斜拖、单轴饱和、`pointercancel` 与 `Escape` 两条取消、滑块反向映射）、合成夹具的六项 ±30 区域判据、全零基线等于源缓冲、A/B 同图同值逐像素与哈希一致、控件规格等价、任务达标与计次口径。合成夹具只作回放，不代替实图实机检查。

## 文件

- `index.html` — 照片区、三组控件、验证任务与证据按钮。
- `styles.css` — 布局常量对应的样式。
- `src/dials.mjs` — 六值状态、纯手势映射、径向标记、控件规格。
- `src/render.mjs` — 共用像素变换、区域指标、缓冲哈希、方向判据。
- `src/study.mjs` — 三个双轴任务、分阶段容差、运行与帧记录。
- `tests/` — Node 内置测试运行器回放。

## 本机操作顺序

1. 选任务与样片代号（`light`／`color`）→ 选择本地照片 → 点「导出 run-manifest」。
2. 点「布局与滑块等价对照」，A、B 各存一份 `layout-record.json`。
3. 在「取样区域」填五个角色的像素矩形 → 点「六项正反区域判据」→ `direction-report.json`。
4. 点「A/B 同图同值像素对照」→ `pixel-parity.json`（全零与混合向量各一组，容差为零）。
5. 打开「记录松手前提交帧」，用 A 圆盘、A 滑块、B 滑块各连续慢拖约两秒 ≥3 次 → 「导出运行记录」。
6. 实图对照：每任务 A、B 各一次，共六次。粗调看同一画布的视觉参考（A 用圆盘，B 逐项用滑块）→「确认粗调」（`±10`）→ 显示目标数值后两边都用滑块精调 →「完成精调」（`±2`），随手在报告里补一句卡点或返工原因。

导出文件统一保存到 `artifacts/adjustment-dials/`（不入库）。

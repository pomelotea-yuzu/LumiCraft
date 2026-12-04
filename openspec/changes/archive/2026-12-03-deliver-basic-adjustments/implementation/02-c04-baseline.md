# 02 · T02 C04 旧档与同口径基线

日期：2026-12-03。状态：**T02 完成**。固定 C04 构建为 `fa1e05c` 加只观测探针（探针差异见证据目录），两份旧档由真 GUI 写出，像素与性能基线均由该构建实测。C04 的输入合并特性如实登记，未当作通过或夹具无效。

## 1. 固定构建与隔离

| 项 | 值 |
| --- | --- |
| 基线提交 | `fa1e05c`（C04 归档提交） |
| 工作树 | `/Users/yangzhicheng/Developer/project/lumicraft-c04`（detached） |
| 探针差异 | `artifacts/c05-verification/c04-probe.patch`，SHA-256 `8937864d232a9e1d…`（含服务层 harness 与 T06 旧构建门；T02 采样时为 `8b0028…`） |
| 构建入口 | `npm run vendor && touch apps/desktop/src-tauri/build.rs && npm run build:release`（`--no-bundle`） |
| 产物 | `lumicraft-c04/target/release/lumicraft-desktop-proto`，SHA-256 `e5dbe79caf0df727…42e53f29`，15.9 MB |
| 构建日志 | `artifacts/c05-verification/c04-probe-build.log` |
| 数据隔离 | 启动时 `HOME=/tmp/c05-c04-home`（存档落 `…/app.lumicraft.prototype/workspace/`），GUI 与默认数据目录无交叉 |

探针只做观测与视口驱动，不改编辑、渲染或像素路径：

- `production.js`：`c05target`（原始 input 的绝对 `performance.now()`、目标值、序号）、`c05apply`（补丁序号→候选 EV）、`c05commit`（确认回执时刻）、`c05paint`（`putImageData` 成功后的绝对时刻、帧标识）；
- `production.rs`：`c05preview`（预览序号、区域、Rust 单调起止微秒）；放宽前端事件白名单与 detail 长度；
- 测试接缝：`⌘⌥P` 把 100% 视口平移到居中（合成滚轮在 WebKit 下不产生 wheel，实测后改用键盘接缝；只改视口状态并走同一 `requestPreview`）。
- 页面内 `window.onerror` 写状态栏，仅用于定位加载/运行错误。

## 2. 两份 C04 旧档（真写）

GUI 脚本 `~/Developer/tools/uiauto/c05_t02.py`（不入库）；日志 `artifacts/c05-verification/t02-archives-gui.log`。存档数据库经 sqlite backup 拷到 `artifacts/c05-verification/c04-baseline/lumicraft.edits.sqlite3`（SHA-256 `15e6a2d541380533…876da6c6`），行快照在 `archive-rows.json`。

| 项 | 普通图 | RAW |
| --- | --- | --- |
| 源 | `artifacts/c05-fixtures/c05_alpha_canonical_o6.png`（方向 6，半透明锚点） | `datasets/raw-samples/_DSC3073.NEF` |
| 源 SHA-256 | `8b44e3359adce76f…809357bc` | `34d33177dc6e6ca7…f49972c5` |
| 修订 | 6 | 6 |
| 版本组 | engine 0.1.0 / interp 1 / raw_mapping null / codec 2 | engine 0.1.0 / interp 1 / raw_mapping "1" / codec 2 |
| 文档 | EV 0.7；裁剪 `(160,57,154,132)`；局部 EV 0.8 | 色温 0.3、色调 −0.2、EV 0.5；裁剪 `(555,371,4455,2970)`；局部 EV −0.7 |
| `content_key` | `631b429042136164` | `7eed356bef38ce15` |
| `imaging_id` | `10d7310490dac838` | `1055ae395ea35fc6` |
| `plan_id`（Full） | `a41747b64fce6e24` | `6570478afc2eeee6` |

普通图裁剪特意包含源中 `(256..279,120..143)` 的半透明锚点、1/65535 彩边与全透明隐藏色条带。

## 3. 100% 原始 RGBA8 与全尺寸 PNG

服务层 harness：`lumicraft-c04/crates/lumicraft-service/tests/c05_baseline.rs`（只读旧档，不写库；源码副本在 `c04-baseline/c05_baseline.rs`）。命令：

```bash
C05_DATA_DIR=<c04-baseline> C05_SOURCE=<源> C05_OUT_DIR=<out> C05_REGION=x,y,w,h \
  cargo test -p lumicraft-service --test c05_baseline -- --ignored --nocapture
```

| 源 | 区域（裁后坐标） | 全尺寸 PNG | 逐通道最大差 | 证据 |
| --- | --- | --- | --- | --- |
| 普通图 | `(88,56,64,36)`，覆盖半透明锚点与两段彩边 | 154×132 | **0**（含 alpha） | `c04-baseline/ordinary-frame/{frame.rgba,full.png,summary.json}` |
| RAW | `(600,900,120,80)` | 4455×2970 | **0** | `c04-baseline/raw-frame/{frame.rgba,full.png,summary.json}` |

「原始 RGBA8」是服务执行的绘制前帧；PNG 由 `image` 独立解码，二者同坐标零差。不是截图或 Canvas 回读。

## 4. 无导出 EV 基线（B11 同口径）

脚本 `~/Developer/tools/uiauto/c05_t02_perf.py`、分析 `c05_t02_analyze.py`（不入库）；日志 `perf/production.jsonl`、`perf/t02-perf-script.json`、`perf/t02-perf-analysis.json`。每次重跑清空 perf HOME，两类源均从干净无档会话开始，不跑新增效果或并发组。

- 画布：固定 `#stage` 800×500 CSS ⇒ DPR 2 下 **1600×1000 物理像素**（preview 日志逐轮核对 `w=1600,h=1000`）。
- 100%：`⌘⌥P` 居中，普通图区域 `(1056,2284)`、RAW `(1984,1356)`，均实测命中。
- 驱动：48 槽，`t_i=i×(4000/48) ms`；−0.6…+0.6 EV 四段三角波，按下后保持同一滑杆，最后一槽立刻抬起；相邻槽必异值、无夹限。实测投递首末跨度 **3.92 s**（计划 4 s 的 ±10% 内）。
- 滑杆标定：点击映射用于归零；因按下滑块后是抓取相对位移（实测零点差约 2 px），另做三点拖动标定反解 pointer→value；末槽实际落 **−0.5 EV**，与驱动一致。
- 20 轮（2 源 × Fit/100% × 5 轮），全部有匹配的确认修订与终帧。

| 分组 | 延迟 p50 / p95 / max（ms） | 末输入前不同候选帧最小值 | Rust 预览 p50（ms） | 终帧 |
| --- | --- | --- | --- | --- |
| 普通/Fit | 499 / 503 / 503 | 6 | 405–411 | 全部匹配 |
| 普通/100% | 381 / 384 / 384 | 10 | 349–353 | 全部匹配 |
| RAW/Fit | 435 / 441 / 441 | 8 | 309–324 | 全部匹配 |
| RAW/100% | 241 / 264 / 264 | 10 | 226–231 | 全部匹配 |

延迟用同一 JS 单调时钟：末次已处理目标事件 → 相同确认修订、相同最终值的 `putImageData` 成功；中间帧按不同候选 EV 与编辑代次计数。

## 5. 如实登记的 C04 基线特性

- **WebView 合并原始输入**：驱动按 12/s 投递 48 个相邻异值，但 C04 主线程被渲染占用时只处理 11–20 个 `input`（Fit 普通图最明显）。末槽仍被处理并提交（−0.5 EV），但中间原始事件数不足 48；这是被测量的 C04 节拍行为，不是夹具失效，也不是本任务判 C04 通过。C05 的设计（原始事件只更新最新待办、给已接纳候选出帧机会）必须在 B11 达标。
- **未导出、未并发**：本组只测无导出 EV；重叠组与三暖图属 T32/T33。
- 未创建损坏旧档；T06 的损坏变体必须从本目录副本派生，不得用 C05 伪造，也不得用 C04 W07 脚本等待数充作本基线。

## 6. 复跑清单

```bash
# 1) 构建 C04 探针（工作树，见 §1）
# 2) 旧档＋行快照
python3 ~/Developer/tools/uiauto/c05_t02.py
# 3) 100% RGBA8 vs 全尺寸 PNG（§3 两条命令）
# 4) 无导出 EV 回放与汇总
python3 ~/Developer/tools/uiauto/c05_t02_perf.py
python3 ~/Developer/tools/uiauto/c05_t02_analyze.py
```

产物均在 `artifacts/c05-verification/`（不入库）；`c04-probe.patch` 是探针差异的唯一来源。

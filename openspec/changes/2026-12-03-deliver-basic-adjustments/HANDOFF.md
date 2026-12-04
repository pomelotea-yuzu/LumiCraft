# C05 交接（2026-12-03）

日期：2026-12-03。本文件是 `2026-12-03-deliver-basic-adjustments` 的在途交接；恢复时先读 `tasks.md` 的状态行与 T23。

## 1. 现状

- **T01–T24 完成**（T24 含两处缺陷修复）；**T25 进行中**——B04 的服务侧与前端判据已闭环并修掉五处缺陷（单一冻结位、撤销／重做未查冻结、清除键与历史键未锁、`mode:"before"` 挤占取景、进「前」不清草稿），真 GUI 逐项取证未跑，故未勾；**T26–T35、B01–B12 未执行**。
- T25 已做与剩余判据见 `implementation/25-compare-unload.md`（恢复时先读它的 §3）。
- 最近一次全量门禁 `./scripts/check.sh` 全绿（Node 全过、cargo 全过），日志 `artifacts/c05-verification/t25-freeze-gate.log`；对应 Release 已重建（`t25-release-build.log`）。
- 应用当前可继续：普通图 `DSC_0055.JPG` 开着、参数全零、r96（T23 撤销链末端）。RAW 存档为 r72（全零）。
- 本 change 的逐项记录在 `implementation/`（01–24），本轮新增 `24-input-undo.md`。

## 2. 环境要点（先读，能省一天）

- **不要再用 Computer Use 的坐标动作。** 实测 `drag()` 全局不投递（窗口标题栏、原生滑轨、盘面都不动）；坐标点击依赖「应用在前台」，且面板被滚走后固定坐标全部落空。用户已明确允许系统级替代方案。
- **已打通并验证的替代链**（脚本已固化到 `artifacts/c05-verification/tools/`，`artifacts/` 不入库、`/tmp` 易失）：
  - 指针：Swift + CGEvent，`mouse.swift`（`click x y`、`drag x1 y1 x2 y2 [steps] [msPerStep]`，内置激活 `cn.lumicraft.proto`）。
  - 状态：AX API，`axdump.swift`（整树含 frame）、`readstate.swift`（滑块值 + 「已保存 rN」）。
  - 截图：`screencapture -x`（屏幕录制权限已就绪，全屏 3024×1964）。
  - 窗口几何：`wingeom.swift`；前台：`front.swift`。
- **开图不要再碰系统文件面板**：`open --env LUMICRAFT_AUTOOPEN=<原片绝对路径> artifacts/c05-verification/LumiCraft.app`
  让生产页启动即调同一个 `prod_open`（提交 `4c067c6`）。NSOpenPanel 的 Go-to 工作表收不到 CGEvent 键盘，
  `AXValue` 写 `<select>` 也不生效——工具／视图必须「点开菜单再点 AXMenuItem」。
- **启动落在 `index.html`**：进生产页要点「生产服务验证 →」（屏幕坐标约 174,122），或读 AX 树里的 AXLink。
- **外部可复核的落盘**：`ipc` 行现在带 `mode+observe 尺寸@原点 frame 尺寸`；`geometry` 行带 `canvas/mapping/frame`；
  `diag` 行带 `freeze{leave,compare,edit}`。前后对比与 100% 同坐标判据都靠这三行，不靠截图读字。
- **画布拖拽**：`裁剪` 下 (300,250)→(1000,800) 能出修订；`渐变` 下同样的拖拽本轮产生不了草稿（见 `implementation/25-compare-unload.md` §4）。
- **若仍要用 CUA**：坐标必须按窗口截图换算——窗口内容区原点 (116,103)（`inner_position` (116,71) 是含 32pt 标题栏的框架原点），截图 1228×768 = 整窗 1280×800 等比缩放；且必须先 `open` 激活应用、每次批量点击前按实时 AX frame 重算落点。
- **面板会滚**：批量操作必须逐行动态取 AX frame 再点（`t22.swift` 是范例）。
- **WebKit 滑轨端点差一步**：右端可达 4.95 / 0.99，左端可达 −5.0 / −1.0（精确）。精确 ±max 由服务层校验测试负责。
- **`pointerup` 偶发丢失**：值到但修订不落定（曾见 r10 首盘、T22 两处）。生产页「确认快照」可补；T24 需复查该次序。
- **性能主观「卡卡的」**：每帧 ~300–400 ms 串行往返（ipc 300–447 µs 只是封装耗时，渲染 ~300–400 ms），T33 按设计协议量化。

## 3. 重建与运行

```bash
cd apps/desktop && npm run build:release
cd ../.. && cp target/release/lumicraft-desktop-proto \
  artifacts/c05-verification/LumiCraft.app/Contents/MacOS/lumicraft-desktop-proto
pkill -f lumicraft-desktop-proto; sleep 1; open artifacts/c05-verification/LumiCraft.app
# 工具重建（示例）：
swiftc -O artifacts/c05-verification/tools/mouse.swift -o /tmp/mouse
swiftc -O artifacts/c05-verification/tools/t22.swift -o /tmp/t22
```

- 打开照片：CUA 索引点击「打开照片…」+ `super+shift+g` 输入路径；或全程 CGEvent+键盘。
- 日志：`artifacts/tauri-editing-pipeline/logs/production.jsonl`（`diag`／`geometry`／`ipc`／`draw`／`export` 事件）。
- 诊断「诊断」按钮会把窗口原点与盘面矩形写成 `event:"geometry"` 行（提交 `77ee78d`）。

## 4. 本轮关键证据（`artifacts/c05-verification/`）

- T20：`t20-release-build.log`；`t20-ordinary-zero-baseline-r9.png`、`t20-ordinary-after-drag-r4.png`、`t20-ordinary-first-drag-committed.png`、`t20-ordinary-undo-r5.png`、`t20-ordinary-compare-before-fixed.png`、`t20-raw-zero-baseline-r0.png`、`t20-raw-compare-before.png`；导出 `lumicraft-r12.png`（3712×5568）、`lumicraft-r3.png`（5568×3712）。
- T22：`t22-raw-sweep.jsonl`、`t22-ordinary-sweep.jsonl`（逐行 right/left/reset 值与「已保存 rN」）。
- T27 夹具级（提前跑过，未勾）：`t27-reference-run.log`（`c05_reference` 7 项全过；实图差分未做）。
- T23：`t23-disc-linkage.jsonl`；T24：`t24-input-undo.jsonl`、`t24-final.jsonl`、`t24-fix2-gate.log`；工具 `tools/t23.swift`、`t23-run*.py`。

## 5. 已修缺陷与未决观察

- 已修：对比切换回填 `renderGeneration`，否则 before 首帧必被 `stale_edit` 拒绝、画面停在「后」（`3868cd0`）。
- 已修：诊断落盘窗口与盘面几何（`77ee78d`）。
- `pointerup` 丢失已由 T24 修复（900ms idle 落定／确认快照补）；WebKit 滑轨上限差一步（归入 T22 记录，服务层已覆盖）；普通图首盘曾出现「一笔被拆成两笔」的两修订（r3/r4，见 `20-gui.md`），与前台切换相关，T24 复查；`tools/` 脚本建议下一步正式挪进 `scripts/probes/`（当前在本机 artifacts，不入库）。

## 6. 下一步（按 `tasks.md`）

- **T23 已完成**：CGEvent 拖动在 WKWebView 盘面真实生效，三盘 19 项＋滑块＋键盘全过；工具 `t23.swift`／`t23-run.py`／`t23-run2.py` 与证据 `t23-disc-linkage.jsonl` 见 `artifacts/c05-verification/`。两个可复用结论：`leftMouseUp` 前留 900 ms 空闲可稳定落定；**裸 CGEvent 键盘不达，须先 AX 设 `kAXFocusedAttribute` 焦点再发方向键**（`focuskey`）。
- **T24 已完成**：全判据真机取证；修了 `bindSlider`（连发/合成 change/失焦）与 `bindDisc`（lostpointercapture/window blur）两处缺陷，见 `implementation/24-input-undo.md`。
- **T25 剩两件事**（`implementation/25-compare-unload.md` §4）：① 成功换图与退出进程丢草稿（需在 NSOpenPanel 里真的选中另一张图）；② 整图工具草稿取消后回确认视口（键盘 Escape 要先用 `focuskey` 给 DOM 焦点）。写失败一支已用 `LUMICRAFT_VERIFY_FAULT=archive-write` 跑通。
- **画布拖拽必须先算画面矩形**：读 `geometry` 行的 `canvas/frame` 求出画面带，再在带内拖——`main` 的页脚挤压会把画面推到别处，之前渐变「拖不出来」就是这么来的（已把整页改成列弹性布局）。T26 缓存/单次效果；**T27 实图差分**（夹具级已完成）；T28 质感；T29 像素对照；T30 导出接纳；T31 重开与旧版；T32–T35。
- T35 归档前：最终构建上由 T23–T31 全量复验，再合并增量规范、移动 change、更新活动与索引。

## 7. 纪律

- 提交已按授权自主进行；**不 push、不打 tag**；推送需用户明确指示且同时覆盖 gitee 与 origin。
- 不把「未测/受阻」当通过；本 handoff 中所有「完成」都有 `implementation/` 或 `artifacts/` 证据对应。

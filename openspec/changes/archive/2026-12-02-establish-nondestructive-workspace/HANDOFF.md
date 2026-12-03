# C04 交接（HANDOFF）

日期：2026-12-03。用途：C04 已归档，这一页是给 **C05／C06／C07／C09／C10／C11** 接手人的入口。
**读完这一页就能开工**，细节按链接进对应文档；接口清单与未关闭的缺口在
[implementation/11-c05-onwards-handoff.md](implementation/11-c05-onwards-handoff.md)。

## 1. 一句话状态

第 1／2／3 节全部完成并取证：编辑文档 Schema v1 与修订账本、SQLite 存档与保存队列、
裁剪／渐变进入共享成像计划、桌面生产入口接线、窗口退出与快照导出贯通，
以及 **W01–W07 真 GUI 验收矩阵全通过**（[10 验证记录](implementation/10-c04-verification.md)）。
**C04 满足归档判据**，增量规范已并入 `openspec/specs/`。

## 2. 提交与门禁状态

| 项 | 值 |
| --- | --- |
| 关键提交 | `e024f32` Schema v1／账本／存档 · `43cd34d` 裁剪渐变进计划 · `efb9c65` 桌面接线 · `ac51bae`–`3119186` 2.3 贯通 · `b8922ca`–`7cd8922` 真 GUI 修的五处 · `0a21efe` 3.1／3.2 收口 |
| 门禁 | `./scripts/check.sh` 全绿（hygiene／fmt／clippy `-D warnings`／test／node） |
| 测试 | **296 通过、0 失败、22 ignored** + `region.test.js` **17 通过**。22 条 ignored 在 Release 重编后又逐条 `--ignored` 实跑一遍（raw 9／对照 6／夹具 2／管线 1／io lib 3／矩阵 1），未当作通过 |
| 任务勾选 | [tasks.md](tasks.md) 第 1／2／3 节全勾；W01 50/50、W02 10/10、W03 13/13、W04 9/9、W05 10/10、W06 服务层+GUI 交叉、W07 采样 |
| 是否推送 | 仅本机提交；**未经指示不 push、不打 tag**（推送需同时覆盖 `gitee` 与 `origin`） |

## 3. 已核实、后续 change 可以直接依赖的事实

- 修订的**双重标识**：修订号单调递增 + `EditDocument::content_key()` 内容身份。同值重复提交不产生修订；
  撤销／重做各自是新修订；撤销后新提交清空 redo 栈；重开不带历史（W02 真 GUI）。
- 一段真实连续拖动只产生**一个**修订（前端手势 + 松手一次提交），`AXIncrement` 那种逐步 `change` 不算。
- 裁剪**不平移**源坐标里的渐变；重开、扩大裁剪后端点不漂移（W05，逐通道误差 0 + 两次导出逐字节相同）。
- 预览与导出跑同一份 op 列表；100% 裁片与独立解码的无损成片 **RGBA8 逐通道误差 0**（W06）。
- 存档按 **路径 + 内容身份** 命中；同字节数同 mtime 的替换内容不得命中；坏记录／未知 schema 报错且**不被覆盖**（W04）。
- 退出与换图的**权威拦截在 Rust**（`CloseRequested` + `prevent_close()`），前端 `beforeunload` 已删；
  无档或无编辑直接放行，失败可重试、可放弃，放弃不回滚已提交事务（W03）。
- NEF 5568×3712 的实测占用：Work 租约 315.4 MiB、导出编码峰值 24.3 MiB 且落定归零、
  冷开→首页 p50 3007ms（C03 V22 同口径 3307ms）、峰值 RSS 2.23GB。

## 4. 踩过的坑（不写下来一定会重犯）

**产品侧**（真 GUI 才暴露，共七处，详见 10 §4）：另存为默认落点、Esc 未接、Fit 出帧按源尺寸被拒、
覆盖层黑底盖住画布、角标卡在"保存中"、退出对比后控件永久禁用、`CacheStats.bytes` 恒 0。

**自动化侧**（10 §4 末节）：`kCGEventLeftMouseDragged` 才是拖动（`MouseMoved` 会让画布静默失效）；
WebKit 不把 `disabled` 映射到 `AXEnabled`，按钮灰没灰必须功能性判定；NSSavePanel 名称栏不吃程序化绝对路径；
CGEvent 调 `CFRelease` 会把 Python 打成 SIGTRAP；`#diag` 的文本不进 AXStaticText——观测要落盘才可复核。
**判据本身也会错**：W07 的"停手落在最终值"第一版用绝对阈值 + 未标定滑杆，10 轮全误报；
滑杆有两点标定前的 ~1.24× 增益，冷启动口径混入"导航到生产页"就会得出"慢 55%"的假结论。

## 5. 复跑入口

```bash
./scripts/check.sh                                   # 门禁
cargo test -p lumicraft-service --all-targets        # 编辑／存档／注入／矩阵
cargo test -p lumicraft-io --test pipeline_e2e -- --ignored --test-threads=1   # 真 RAW 端到端
python3 fixtures/tools/verify_c03_fixtures.py        # 夹具独立复验
cd ~/Developer/tools/uiauto && python3 c04_w02.py    # 真 GUI 逐条（w01…w05、w07{,b,c}）
```

## 6. 未关闭、交给后续的事

1. **`BudgetKind::IpcCopy` 在生产链路从未被申请**（实测恒 0）——记账缺位，补记账或删除该 kind（11 §7）。
2. 内存归属只到"主进程 + WebContent"两列；平台解码器与 IOSurface 不可归属，发布性能基线留给 C12。
3. 局部工具只有一个 `Option<LinearGradient>`：C07 扩多实例要升 schema 并保证 v1 档仍可读回。
4. 圆盘与滑块的联动换算必须回到同一份 `ParamSpec`，"同一手势"的边界由 C05 定义。
5. ~~归档目录里 C03 的相对链接有 52 处失效~~ —— 已修（2026-12-03）：归档时链接深度整体少一级，
   C03 52 处 + C02 2 处已按目录层级校正，`openspec/` 与 `docs/` 全量校验 0 处失效。
6. 本机环境：`app.lumicraft.prototype-*` 测试备份目录与 C02 原型可再生导出（约 260MB）已清理；
   `artifacts/` 下 C03／C04 的证据日志与截图**保留**，验收结论靠它们复核。

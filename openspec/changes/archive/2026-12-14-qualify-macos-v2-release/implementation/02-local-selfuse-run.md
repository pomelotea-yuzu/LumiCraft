# C24 · 本机自用实机执行记录（2026-12-15）

> 用户授权「完成 C24」后按 D24 本机自用范围执行。全部真 GUI 在同一 canonical
> Release 二进制 `a87f6f34abb9…` 上、隔离 HOME 中完成；证据落在 `artifacts/c24-verification/`。
> 本记录是执行事实，不构成对外发布结论。

## 构建与目标

- 目标环境：本人 Mac，macOS 27.2.1（26B131），arm64，Apple M5 Pro。
- 二进制：`target/release/lumicraft-desktop-proto`，SHA-256 `a87f6f34abb937d5d9e11bcdb2bcf4514e47b7ccb4fda7b741a0720f598e544e`，与 FIX08 已取证二进制字节相同；`git diff 4acbe31 HEAD -- apps crates scripts` 为空（其后仅文档提交），源码与二进制一致。
- 身份登记：`artifacts/c24-verification/release-evidence/build-identity.json`。
- 取证方式：AX/CGEvent 真 GUI，启动提示只注入原片/导出目录/素材路径/备份路径，编辑、确认、出片、备份恢复都走正式命令；不依赖工作树素材或开发开关改变成像。

## 判据 → 证据

| 判据 | 脚本 | 结果 | 要点 |
| --- | --- | --- | --- |
| T02 构建身份 | `gui/probe_ui_tree.py` | 131 控件 dump | 真界面可启动、代表原片经 prod_open 打开 |
| C24-01 单图 | `gui/c24_t03_single.py` | **15/15** | JPEG 编辑确认→档库 EV→冷开恢复 EV→当前 PNG 原尺寸独立解码→原片哈希不变；图层右栏 + 模板落档确认 |
| C24-01 HEIC/TIFF/RAW | `gui/c24_t03_formats.py` | **9/9 ×3** | IMG_1054.HEIC、星轨2.tif、_DSC3505.NEF 各自编辑确认→落档→冷开恢复→PNG 全尺寸独立解码→原片哈希不变 |
| C24-02 | `gui/c24_t04_backup.py` | **15/15** | 保存项目→确认 EV A→建备份→改值 B→整库替换确认→退出→重开读回备份值 A（非 B）与项目；坏备份 `service.backup.rejected` 且现用库不变 |
| C24-05 | `gui/c24_t05_group.py` | **14/14** | 打星/勾选/并排比较/保存项目/冷开接回/按项同步/导出星标仅目标有产物且独立解码/返回画布续修/源片哈希不变 |
| C24-03 | `gui/c24_t06_fault.py` | **10/10** | archive-write 故障→明确 `service.archive.write_failed`→重试入口→不假报成功→故障下重试仍失败→原片不变→导出只带已确认编辑 |
| C24-04 | `gui/c24_t07_perf.py` | **12/12** | RAW 100% EV 拖动 2.57s 响应且末值落档；质感/胶片/颗粒/辉光开关确认；后台出片 PNG 独立解码；默认 Metal 后端集成测试过 |
| T08 门禁 | `./scripts/check.sh` | **all gates ok** | fmt/clippy -D warnings/cargo test/工作树洁净；222 node tests 全绿 |

GUI 记录合计 **93/93**（8 个 case 文件，均同一二进制）。逐条结果见各 `gui/<case>/result.json`。

## 构建期的坑（已修在取证脚本）

- `ev_slider` 用 `AXMaxValue` 的 CF 指针数值判断会使曝光滑杆识别失败：要用 `A.getnum()` 取值再比。
- AXIncrement 只改草稿，编辑确认由 pointerup/change/blur 触发：定位手柄当前值做一次极小 down/up，才会在大图（TIFF/RAW）提交；否则冷开只回到第一个 increment。
- 导出 PNG 异步写：须过滤隐藏的 `.lumicraft-frozen-*` 临时文件，并等文件大小稳定一轮再解码。
- `LUMICRAFT_C29_BACKUP_SAVE/OPEN`、`FIX08_ASSET` 提示要在注入前统一清理，再统一应用，否则 extra 注入被清掉、误弹原生面板。
- 星标导出须先「返回大图」再开导出面板；确认按钮在选范围后变为「导出 1 张」动态文本。
- 同步对话框须勾选「曝光」调整项再「确认」；「同步不含当前照片」，要把另一张设为勾选目标。

## 复用与不重跑

- FIX08 R02 失联→错件→正确重连→冷开→出片：`artifacts/fix08-verification/gui/relink-run/result.json` **18/18**，同一二进制；C24 只做写失败这条未覆盖腿。
- C29 备份内容/冲突矩阵、C30/C31/C32 架构判据、C32 `ui04_retry.rs`/`edit_session.rs` 原票重试与发布交界、C12 20 张原生 Full PNG/未选对照：按 D2 复用，未重跑。
- **RSS 腿（归档后补记，2026-12-15 11:47）**：`ps`/`sandbox-exec` 在 agent 沙箱被拒，用户在本人 Mac 前台、干净窗口以冻结候选 `adaa8f72…` 跑 v1.2 混合串 + verify，得一轮 14/14（峰值 2.197 GiB ≤3.5 GiB、尾/峰 50.45% ≤65%、392 点覆盖批终+10s）；`webRssKiB=null`（禁网无唯一 WebContent 归属，按口径不写零，v1.2 判据不依赖）。证据 `artifacts/c24-verification/rss-frontstage-recheck.md`，run 目录 `artifacts/c33-verification/short-trace/mixed-c24-recheck-20261215-114731/`。C23 历史轮不重打分、不改判。

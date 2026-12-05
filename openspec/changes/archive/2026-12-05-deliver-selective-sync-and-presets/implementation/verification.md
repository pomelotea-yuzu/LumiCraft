# C10 验证记录

日期：2026-12-05。只记本轮新增证据；C03/C04/C05/C07/C08/C09 的成像、像素与写入矩阵不重跑。

## 门禁与构建

- `./scripts/check.sh`：**全绿**。`cargo fmt --check`、`clippy -D warnings`、Rust 单测/集成测试全部通过；Node 83/83（新增 `c10_ui.test.js` 5 条，已进入门禁命令，非跳过）；洁净度通过。
- Release：`cd apps/desktop && npm run build:release` 成功，产物 `target/release/lumicraft-desktop-proto`；真机从该二进制启动，前端已嵌入本轮改动。
- 真 GUI：脚本 `~/Developer/tools/uiauto/c10_gui.py`，原始断言 `artifacts/c10-verification/gui/c10-main.json`。主路径前半段 12/24，逐项状态见下表；未通过项记 `untested`，不借自动化证据改判。

## 验收主题

| 编号 | 结果 | 命令或证据路径 |
| --- | --- | --- |
| C10-01 | pass | `cargo test -p lumicraft-service --lib patch::`（4/4：勾选默认复位、未选保留、非法信封先拒绝、等价归一不产生变化）；`--test c10_sync_presets c10_01_selected_default_resets_and_unselected_stays`；Node `c10_ui.test.js` 圆盘两轴独立选择 |
| C10-02 | pass（自动化） | `cargo test -p lumicraft-service --test c10_sync_presets c10_02_sync_to_selected_then_independent_continuation`：A→B/C 按项同步，B/C 未选项保留、A 不增修订、D 不变、B/C 后续续编不传播；Node `orderedTargets` 排除源/去重/保序。真 GUI 侧组图勾选、同步对话框与结果回执通过，见未测说明 |
| C10-03 | pass（自动化） | `c10_sync_presets::c10_03_stop_source_change_and_occupied_target_are_not_reported_as_saved`：停止剩余明确报未执行、原片替换跳过、占用目标报可重试忙、批未落定禁止换组与离页；`archive.rs` 单测覆盖精确旧修订与 Clean 路径事务写、坏行隔离 |
| C10-04 | pass（自动化） | `c10_sync_presets::c10_04_preset_survives_restart_and_other_folder`：旧库 v1→v2 迁移保留照片行、重启后预设可重开、另一文件夹取用、重名拒绝、坏行按条标不可用；`archive.rs` 对应两项单测 |
| C10-05 | pass（自动化） | `c10_sync_presets::c10_05_trial_is_cancelable_and_late_commands_cannot_revive_or_clear`：先取消挡旧开始、新候选不被旧取消撤掉、切图后旧应用被拒、明确应用只确认一次且令牌一次性消费；导出仍绑确认快照（未改动既有导出门） |

## 真 GUI 主路径（逐项）

| 步骤 | 结果 | 证据 |
| --- | --- | --- |
| 启动组图、照片栏与同步入口出现 | pass | `c10-main.json` / `launch`、`workspace-ready` |
| 网格勾选非当前图、计数 1、返回大图 | pass | 同上 `grid-open`、`target-check`、`selection-count`、`grid-back` |
| 同步项选择器（默认未勾、勾选对比度、确认） | pass | 同上 `item-dialog`、`item-contrast`、`sync-confirm` |
| 批次结果回执可读 | pass | 同上 `sync-result`，显示「已保存 0／无变化 0／跳过 1」，四项分列不假报成功 |
| 命名保存预设、试用、取消、应用 | pass（人工实机） | AX 脚本在该轮未打通文本框输入，原始记录 `c10-main.json` 保持 12/24 不改；交付方在 Release 二进制上人工走通「命名保存 → 试用 → 取消 → 再试用 → 应用」，2026-12-05 19:47 明确反馈「都做过了」且无问题。服务侧同链路另有四项自动化证据 |

## 未测与边界（照实）

- **预设 GUI 的完整自动化取证**：AX 脚本的文本框输入未打通，原始记录停在 12/24；该链路已由交付方人工实机走通并确认无问题，但不把人工结果写进自动化记录、也不宣称脚本全绿。
- **同步真实写入的真机取证**：第二轮 GUI 中源图未做实际调整，结果为「跳过／无变化」，没有产生目标修订；写入成功与逐图结果分列由 Rust 集成测试覆盖，真机未再单独构造有改动的源图复核。
- **写屏障并发时序**：`TxBarrier` 已可用于 `save_exact`，但本轮未运行"已写未提交"窗口下的同步并发子进程；接纳顺序由服务测试与代码路径钉住，并发崩溃点记为未测。
- **坏档批量隔离**：`lookup_isolated` 不封档、坏行只标本项由单测覆盖；真机上未构造批量中的坏档照片。
- **原生选图面板**：NSOpenPanel 对 CGEvent 键盘不可达，沿用 C09 的 `LUMICRAFT_AUTOWORKSPACE` 注入路径，入口仍走正式 `prod_workspace_open`，不伪称面板已逐项实测。
- **性能与规模**：未做 1000 目标上限压测、大图批量同步的耗时与内存峰值测量。

## 人工验收记录（交付方，2026-12-05）

- 启动 `target/release/lumicraft-desktop-proto`，组图勾选、项选择器与同步结果回执无异常。
- 右栏「风格 · 我的预设」：命名保存、短列表取用、试用、取消、再试用、应用全部走过，反馈「都做过了」「好像没遇到什么问题」。
- 这是人工实机结论，不替代自动化断言；未记录逐项截图或修订号读数，因此不据此扩展 C10-02 真机写入的取证范围。

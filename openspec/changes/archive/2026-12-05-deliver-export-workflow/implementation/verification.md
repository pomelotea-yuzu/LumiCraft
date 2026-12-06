# C11 · 判据证据

状态口径：`pass` 有可复核证据；`untested` 未测或证据不足；`blocked` 明确阻塞。
最终门禁：`./scripts/check.sh` → `all gates: ok`（fmt、clippy、cargo test、93 项 Node 用例、洁净度）。

| 判据 | 结果 | 命令／证据路径 |
| --- | --- | --- |
| C11-01 同一面板确认当前／所选／整组 | pass（自动化） | `cargo test -p lumicraft-service --test c11_export_workflow selected_scope_exports_only_confirmed_items`；`node --test apps/desktop/src/export_ui.test.js`；面板标记 `apps/desktop/src/production.html` 的 `export-scope-*` 与 `export_ui.js::scopeIds` |
| C11-01 真实 Release 入口、原生选址、取消／迟到 | blocked（原生选址）／pass（AX 面板） | AX 自动化（`~/Developer/tools/uiauto/c11_export_gui.py`）确认：混合组勾选 3 项含当前图与 RAW → 面板显示「所选 3 张」与第 1 版确认说明；**并抓到真实 bug**：`export_ui.js` 读 `state.workspace` 而实际字段是 `workspaceState`，导致范围恒为空、无法提交，已修 `5b341d0`。原生目录面板的 AXOpen 直接关面板但 Tauri dialog 返回空值（按取消处理，未启动任务），真实目录选择仍需人工；沙箱 `osascript` 另走 Automation 权限被 `-10004` 拒绝，但 AXIsProcessTrusted=true、AX 工具链可用（此前误判已纠正）； 需交付方用同一 Release 二进制实机勾选与原生目录面板；自动化已覆盖迟到令牌与空选拒绝（`export_ui.test.js::late_selection_and_changed_session_cannot_submit`），但真实面板与肉眼计数未取证 |
| C11-02 活跃与非活跃快照不串图 | pass | `cargo test -p lumicraft-service --test c11_export_workflow frozen_snapshots_survive_later_edits_and_selection_changes`（当前草稿、非当前已确认修订、冻结后换料／换勾选／新确认）与 `frozen_source_refuses_replaced_bytes` |
| C11-02 换料／坏档／确证无档分支 | pass | 同上；`archive.rs::frozen_rows` 同只读事务冻结，`lookup_frozen` 区分 `SourceChanged`／`Incompatible`／`Clean`；坏档隔离由 `archive.rs` 既有单测覆盖 |
| C11-03 批量与单张同义、Full/Fit 实际尺寸 | pass | `fit2048_shrinks_large_images_without_upscaling_small`（大图缩小、8×8 不放大）；共用执行器 `EditorService::execute_frozen`（Full 行带 / Fit `execute_plan_with_stages` 后按实际尺寸编码）；成像与编码合同未改，引用 C03/C05 既有像素证据 |
| C11-03 混合组（许可 RAW）独立读回对照 | untested | 需 `datasets/raw-samples/_DSC3073.NEF` 的实机混合组，不新建矩阵；现有 RAW 样例测试仍为 `#[ignore]`，本轮未代签 |
| C11-04 不覆盖、冲突、写入失败与失败项重试 | pass | `existing_target_is_never_overwritten`（旧成片字节不变）；`retry_after_target_conflict_uses_new_directory`（换目录重试、原票不变）；`Staged` 硬链接裁决与 Drop 清临时沿用 C03 证据 |
| C11-04 原片软／硬链接别名、提交前竞争创建 | untested | 别名接纳拒绝走 `same_file`（`execute_frozen`），磁盘别名由 `Staged::publish` 不覆盖裁决；未单独构造软／硬链接与竞争窗口，不把既有 C03 用例冒充本轮证据 |
| C11-05 单工作位、停止、继续编辑、租约归还 | pass | `stop_leaves_unrun_items_and_releases_slot`；`stale_and_empty_requests_are_rejected_and_second_batch_is_busy`（第二批明确忙）；`EditorService::export_finish` 归还批次槽，`Staged`/预算 `BudgetLease` 按 Drop 归还 |
| C11-05 真实 20 张混合组运行计量边界 | untested | 需 Release 实机同一组运行并记录资源峰值口径；如自动化无法归属平台内存，照实记为不可归属，不当作 C12 发布基线 |

## 未测与交接

- T10 复核（2026-12-06 下午）：此前「沙箱不能自动化」的判断有误——历史自动化走 AX 原生 API（`AXIsProcessTrusted()=True`），`osascript` 才走 Automation 权限被拒。改用 AX 工具链后 Release GUI 可见可控，并借真 GUI 抓到范围字段 bug（已修）。原生目录面板选择仍无法由 AX 稳定提交（面板关闭但 dialog 返回空值），这一子项保持 blocked。需要老大在真终端用如下步骤肉眼验收，本轮不代签：
  1. 在真终端运行 `./target/release/lumicraft-desktop-proto`，打开一组 20 张混合图（可用 `artifacts/c09-verification/group/`）。
  2. 勾选其中若干张（含当前图），点「导出」→ 选「所选」→ 选原生文件夹；核对成片数等于勾选项数、未选的不出片、保存状态与导出反馈分离。
  3. 导出期间切图并完成一次新编辑确认，核对导出不中断、结果区按批次可找回。
  4. 点「停止余项」观察未运行项与已发布项区分；制造一个同名成片后重试失败项到替代目录。
- 单张旧入口（`submit_export`／`run_export`／`ExportGate`）保持兼容，既有 C05/V14/V20 证据继续有效；新面板统一走批次入口。
- 批次票在终态后保留于 `retired_batch` 供针对性重试；重试只接受可恢复失败票并先验原片，不做隐式重绑。

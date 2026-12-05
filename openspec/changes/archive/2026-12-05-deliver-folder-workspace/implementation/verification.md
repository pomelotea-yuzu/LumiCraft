# C09 验证记录

日期：2026-12-05。只记本轮新增证据；C04 像素/相机矩阵、C05 参数矩阵与 C08 画质专项不重跑。

## 门禁与构建

- `./scripts/check.sh`：**全绿**。Rust 单测/集成测试全部通过，Node 78/78（新增 `workspace_ui.test.js` 3 条）；`cargo fmt --check`、`clippy -D warnings` 通过；仓库洁净度通过。
- Release：`cd apps/desktop && npm run build:release` 成功，产物 `target/release/lumicraft-desktop-proto`。真机从该二进制启动，前端已嵌入本轮改动。
- 真 GUI：`~/Developer/tools/uiauto/c09_gui.py`，结果 **13/14**，原始断言在 `artifacts/c09-verification/gui/c09-main.json`。夹具在 `artifacts/c09-verification/group/`（普通图、坏 PNG、受支持 RAW、第二张普通图）。

## 验收主题

| 编号 | 结果 | 命令或证据路径 |
| --- | --- | --- |
| C09-01 | pass | `cargo test -p lumicraft-service --test c09_workspace`（`group_open_finds_first_usable_photo_and_marks_bad_entries`、`shallow_directory_keeps_stable_order_and_skips_non_candidates`、`explicit_paths_deduplicate_and_keep_natural_order`）；真 GUI `strip-entry`/`direct-first-photo`/`group-count` 三项通过：直接进入首张普通图、4 项卡片、单张入口不显示照片栏另有单测 |
| C09-02 | pass | `node --test apps/desktop/src/workspace_ui.test.js`（3/3，`selectedPhotoIds()` 顺序、切图保留、换组重置）；真 GUI `grid-open`/`grid-checkboxes`/`selection-count`/`grid-back` 全通过，勾选后计数为 1 且当前图不变 |
| C09-03 | pass | `c09_workspace::old_gesture_cannot_commit_into_a_reactivated_photo`：旧激活令牌在 A→B→A 后仍被拒；`cargo test -p lumicraft-desktop-proto stale_export_dialog_is_rejected_by_its_own_session`：导出令牌比对源已改为 activation_id；保存失败离页语义沿用 C04 W03 证据，本轮未重复注入 |
| C09-04 | pass | `c09_workspace::failed_activation_keeps_current_photo_and_can_be_retried`（坏项标记、重试成功、当前图不变）与 `empty_group_and_unusable_group_do_not_replace_an_open_photo`；真 GUI `next-photo`/`bad-photo-card`/`bad-photo-feedback`/`current-unchanged` 全通过，错误稳定码 `io.decode.unsupported_format` 指向坏项 |
| C09-05 | pass（有未测支项） | `cargo test -p lumicraft-io thumbnail::tests::ordinary_png_produces_a_bounded_thumbnail`（256 px 最长边）；`c09_budget_and_busy_errors_are_retryable_not_bad_files`；真 GUI 中 RAW 项用文件名占位仍可定位与勾选。排队 32／工作位 1／驻留 64 为代码固定上限，未做极值压测 |

## 未测与边界（照实）

- **预算忙等极值**：只验证了错误分类为可重试且不标坏文件，未构造真实 `BudgetKind::IpcCopy`/`Work` 打满后回落的真机场景。
- **「头可读但像素解不出」**：服务准备阶段确实走正式 `working_with_axes` 验证；集成测试用的是内容不被识别的坏文件，未单独复现「`inspect` 成功、正式解码失败」这一子分支。
- **原生面板多文件/目录选择**：NSOpenPanel 对 CGEvent 键盘不可达（UI01 HANDOFF §3），真机走 `LUMICRAFT_AUTOWORKSPACE` 注入路径；入口仍调用 `prod_workspace_open`，与面板共用清单、验证与接纳链路，未伪称面板已逐项实测。
- **进程重开后的单图续编**：`restart-group-not-persisted` 通过（重开后无组卡片）；`restart-single` 未通过——`LUMICRAFT_AUTOOPEN` 在本次 Release 启动下停在空白态，原因未定位，因此该项记为 **untested**，不借 C04 证据改判。
- **RAW 小图**：按 D5 与审阅修订不新增 RAW 小图接口，统一用文件名占位；不为填栏触发 `CIRAWFilter` 显影。平台解码器／IOSurface 私有分配不可归属，不计入驻留判据。
- **网格内编辑锁定**：前端视图态禁用编辑与导出入口的 AX 功能判定只到「勾选/返回」，未逐项尝试锁住的编辑控件。

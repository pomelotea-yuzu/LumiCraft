# C08 · 合并自动化与实机证据（T10／T11）

日期：2026-12-05。范围：C08-01…05 的判据。口径沿用 C06／C07：`ignored` 在默认门禁里
不算通过，受影响的条目用 `--ignored` 专项命令**实跑**并留日志；像素等价只在**同一
二进制上下文**内自比。

## 1. 按验收编号合并的证据（默认门禁内）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| C08-01 修补抹掉小瑕疵 | pass | `cargo test -p lumicraft-core --lib repair::tests`（供体选取、羽化、重叠按存储顺序、透明区不填、alpha 不动、无供体旁路）；`cargo test -p lumicraft-service --test c08_repair_flow a_confirmed_spot_removes_the_defect_and_the_before_view_keeps_it`：合成暗点被邻近背景取代（红通道 20 → 127），「前」还原暗点 |
| C08-01 成片同效 | pass | 同上 `the_exported_png_carries_the_same_repair_as_the_preview`：导出的无损 PNG 在暗点处同样被抹掉 |
| C08-02 位置固定在未裁剪源图 | pass | `apps/desktop/src/repair_tool.test.js`（像素中心口径、源内像素判定、命中检测）；真 GUI `c08_repair_gui.py`：**真实画布指针**点击后，存档里的修补点中心落在暗点那一源像素 `(43.5, 23.5)`，与暗点中心一致 |
| C08-02 移动与半径 | pass | 真 GUI 同脚本：拖动标记后中心从 `43.5` 变为 `53.5` 且产生新修订；右栏半径滑杆把半径从 12 改到 20 |
| C08-02 越界补丁不留部分写入 | pass | `cargo test -p lumicraft-service --lib gesture::tests::invalid_repair_spots_leave_no_partial_write`（中心出域／半径越界／同批一个非法点整批不落）；`c08_repair_flow::an_out_of_domain_spot_is_refused_without_partial_write` |
| C08-03 两轴独立 | pass | `cargo test -p lumicraft-service --test c08_quality_axes`（降噪压噪点、锐化提细节方向相反；复位降噪不动锐化；画质轴不碰基础十四项与局部选区） |
| C08-03 独立复位 | pass | 同上 `denoise_lowers_noise_and_sharpen_raises_detail_independently`；右栏每轴自带 ↺ 复位按钮（Rust 规格生成，`panel.js` 每项一个） |
| C08-03「前」不含画质 | pass | `c08_quality_axes::the_before_view_carries_no_quality_effect` |
| C08-04 共享源阶段与顺序 | pass | `cargo test -p lumicraft-core --lib neighborhood::tests`（降噪／锐化的响应方向、零值不改动、alpha 不动、两轴互不影响）；`cargo test -p lumicraft-core --lib plan::tests`（源阶段顺序：修补 → 降噪 → 去雾 → 清晰度 → 纹理 → 锐化） |
| C08-04 身份分层 | pass | `plan::tests::c08_effects_change_the_imaging_id_but_not_the_develop_key`：修补点与画质轴**改变成像身份**、**不改变显影键**（不触发重新显影） |
| C08-04 预算与取消 | pass | `cargo test -p lumicraft-service --test c08_budget`（执行缓冲在分配前申请 `Work` 租约；最大配置工作集 **3 103 616 B** 且与 core 上界估算逐字节相等；预算只够旧路径时新增 scratch 被拒且不留已占额度；取消后租约回基线、无成片、无 `.lumicraft-` 临时文件） |
| C08-04 一次导出只有一份点决策表 | pass | core `neighborhood::tests::the_decision_table_is_shared_across_blocks_and_bands`；service 导出走 `execute_full_band_with_stages`，各带共用同一 `SourceStages` |
| C08-04 三级中止 | pass | `neighborhood::tests::a_cancelled_source_stage_stops_before_producing_pixels`（块之间与修补候选之间都停手） |
| C08-05 存续与撤销重做 | pass | `c08_repair_flow::a_spot_is_persisted_in_the_document_and_undoable`（进文档、撤销消失、重做回来）；`gesture::tests::repair_spots_are_added_replaced_and_removed_by_id`（按 ID 替换不改顺序） |
| C08-05 旧档迁读 | pass | `cargo test -p lumicraft-core --lib document::tests::c07_documents_migrate_by_adding_empty_spots_and_neutral_detail`（v3 补空点列与中性画质）；`c06_documents_migrate_the_single_gradient_into_one_enabled_region`（v2）；`cargo test -p lumicraft-service --lib archive::tests`（版本配对与封档） |
| 旧档不得偷带新 key | pass | `document::tests` 的版本化白名单（v1 用 C03_KEYS、v2/3 用 C05_KEYS、v4 才含两条画质轴） |
| 线上协议 | pass | `cargo test -p lumicraft-desktop-proto --lib`：`repairSpot`／`repairRemove` 补丁解析与缺字段拒绝；面板规格新增第五组「画质」，基础十四项顺序不变 |
| 前端纯函数进门禁 | pass | `scripts/check.sh` 已纳入 `repair_tool.test.js`（ID 只增不减、像素中心口径、半径钳制、命中检测、补丁形状）；Node **73/73** |

## 2. 受影响的 ignored 专项复跑（全部实跑）

| 套件／用例 | 结果 | 日志 |
| --- | --- | --- |
| `c08_raw_quality::raw_quality_axes_move_in_opposite_directions`（真 RAW） | 1 pass | 本文件 §4 实跑记录 |
| `c08_raw_quality::raw_export_matches_the_hundred_percent_tile_channel_for_channel`（真 RAW） | 1 pass | 同上：100% 取片与全尺寸无损 PNG **逐通道相等**（误差 0） |
| `texture_quantitative` 冻结夹具服务级／真图 | 2 pass | `cargo test -p lumicraft-service --test texture_quantitative -- --ignored` |
| `work_cache_single_effect` 真普通图／真 RAW | 2 pass | `cargo test -p lumicraft-service --test work_cache_single_effect -- --ignored` |
| `point_ops_differential` 真普通图／真 RAW | 2 pass | 同批实跑 |

真 RAW 的两轴读数（`_DSC3073.NEF`，窗口由实跑选出）：噪点窗 `(600,400)` 粗糙度
0.080、细节窗 `(2000,1400)` 粗糙度 12.445；降噪后噪点窗下降、锐化后细节窗上升，
两轴复位各自回到原读数（±0.6 内）。

## 3. 本轮新增的自动化用例

- core：`repair` 9 条、`neighborhood` 4 条（scratch 上界、最大配置工作集、中止、
  决策表复用）、`plan` 1 条（身份分层）、`document` 迁读 2 条。
- service：`c08_budget` 5 条、`c08_repair_flow` 4 条、`c08_quality_axes` 3 条、
  `gesture` 3 条（修补补丁）。
- 桌面 Rust：面板规格 1 条（含画质组），线上协议随既有用例覆盖。
- 前端：`repair_tool.test.js` 7 条。

## 4. 真 GUI（macOS Release，AX + CGEvent 真实指针）

脚本：`~/Developer/tools/uiauto/c08_repair_gui.py`；产物：
`artifacts/c08-verification/gui/`（截图与 `gui-report.json`）。

| 步骤 | 结果 | 判据 |
| --- | --- | --- |
| 打开夹具并切到「修补」 | pass | 右栏出现「修补 · 点」面板，页签「修补」在位 |
| 画布点击落点 | pass | 修补点列表出现 `#1 修补 · 半径 12`，产生一次修订（`已保存 r1`），存档写盘 |
| 落点位置正确 | pass | 存档里的中心 `(43.5, 23.5)` 正是暗点所在源像素 |
| 默认半径 | pass | 新点半径 12（core 的 `DEFAULT_REPAIR_RADIUS`） |
| 拖动标记 | pass | 中心变为 `(53.5, 23.5)`，产生新修订（`r2`） |
| 改半径 | pass | 右栏半径滑杆把半径从 12 改到 20 |
| 删除选中点 | pass | 修补点表清空；再落一点仍可新增（ID 不复用） |
| 「前」对比 | pass | 进入「前」后修补控件被禁用（编辑锁生效），切回「后」恢复 |
| 真实进程重开续编 | pass | 退出应用进程后重开同一张照片，修补点仍在（`#1 修补 · 半径 20`） |
| 真照片上落点 | pass | 换成风景样片 `datasets/proto-photos/DSC_0055.JPG`，修补工具同样能落点（`#1 修补 · 半径 12`） |
| 画质两轴 | pass | 「调整」右栏出现「画质」组：锐化、降噪两轴与独立复位 |

实跑 **20/20 通过**（报告：`artifacts/c08-verification/gui/gui-report.json`，截图同目录）。
脚本在 `~/Developer/tools/uiauto/c08_repair_gui.py`，每次实跑先清掉夹具的旧存档，
保证从零开始。

## 5. 未测与边界（如实记录）

- **C08-01 的风景／人像实拍去瑕疵**：真照片（`DSC_0055.JPG`）上**工具可用**已实跑
  （落点、标记、半径、删除）；但真照片上"去瑕疵"的**主观观感**（接缝、色环、纹理
  涂抹）未做人工肉眼签收——脚本只验交互与坐标，不验观感。
- **C08-02 的旋转／裁剪／非 1 DPR 下的反投**：坐标换算与 C07 局部工具共用同一套
  `geometry.js`（S↔B↔G↔O），core 侧有旋转后的权重场用例；**旋转＋裁剪＋修补点
  叠加的真 GUI 操作未实跑**。
- **C08-05 的真实进程退出重开续编**：已在真 GUI 里跑通（退出应用进程→重开同一张
  照片→修补点仍在）；但**重开后继续编辑并再次落档**未在 GUI 里跑（服务级的续编用例已覆盖）。
- **C08-04 的交错失败（导出接纳后改确认状态、服务上下文失效后放行旧修补确认）**：
  复用 C07 的既有负例腿（`exit_export_injection`），C08 未新增同类用例。
- **io 层的 21 条 ignored** 未重跑：C08 未改 io 的解码与 RAW 后端（只改了快照字段
  `repair_spots`），沿用 C05／C06 证据。

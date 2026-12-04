# 08 · 画布构图工具（T08）

日期：2026-12-04。范围：D1／D3，C06-01／C06-05 的工具入口。不含曲线与混色面板（T09／T10）、
真 GUI 主路径复跑（T12）。

## 做了什么

**一次操作 → 一批补丁，几何只在 Rust 里算**

- 新命令 `prod_compose`：输入前端手里的当前候选（`framing` + `crop`）与一次操作，输出新的
  `(构图角, 裁框)`。纯计算，不动账本——"一次拖动只提交最终候选、角度与为它收回的裁框同批"
  仍然是账本的规则，前端只负责把结果作为**同一批**补丁提交。
  - `rotate`：转向由 `rotate_composition` 决定，裁框走整数转框（宽高互换，四次回原框）；
  - `angle`：目标细转 → `reframe_crop` 重新解框，回零时保留同一框而不是清空；
  - `level`：两点交给 `level_angle`，反向画线结果相同；退化线报 `compose.invalid_line`；
  - `aspect`：按比例锁在当前框内重解（只缩不放、框内居中）；锁不上报 `compose.no_solution`；
  - `reset`：回到零旋转全幅。
- 补丁线上形态新增 `kind = "framing"`（`quarterTurns`／`angleTenths`），与 `crop` 可同批。

**工具条与手势（生产页）**

- 第三行工具条（仅裁剪工具可见）：比例锁（自由／1:1／4:3／3:2／16:9 及竖版）、左转／右转、
  拉水平、角度数值（±45.0°，步长 0.1°）、重置构图、取消。
- 裁框拖拽按**G** 坐标进行（裁框存 G 不存 S），比例锁在拖动时收框（`cropWithAspect`：
  只缩不放、保中心、落回网格、误点拒绝）。
- 拉水平是独立模式：画布上拖一条线，松手时以两点求角；预览中只画虚线，超短线段给出提示
  而不是猜角度。
- 转 90° 时比例锁在同一工具内交换横竖；没有对应竖版时退回自由框并说明。
- 角度值、比例锁与"当前能不能编辑"都从候选文档与服务冻结状态回读（不另存一份权威值）；
  切工具、切「前」、切图都会退出拉水平并清掉未完成的线。
- 取消：按钮与 Esc 都走同一条 `cancelGesture`（整笔丢弃，回到已确认显示）。

**顺手修掉一个几何缺口**

`reframe_crop` 原先拿"起始框的原始宽高"当精确整数比。未裁全幅做细转时起始框是 G 的尺寸
（例如 447×365），整数倍收缩一档就归零，于是"从全幅拉水平"必然无解。现在：调用方给了比例锁
就只认那条锁（锁不上如实拒绝），没给锁时先试起始比例、退一步用"等比缩小 + 向内取整"。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 转向：整数转框、宽高互换、四次回同一构图与同一框 | pass | `cargo test -p lumicraft-desktop-proto rotate_turns_the_frame_and_carries_the_crop_as_integers` |
| 角度：重解裁框仍在源四边形内；回零保留框 | pass | `cargo test -p lumicraft-desktop-proto angle_changes_reframe_the_crop_and_return_to_zero` |
| 拉水平：抵消当前倾斜、反向一致、退化线拒绝 | pass | `cargo test -p lumicraft-desktop-proto level_cancels_the_drawn_slope_and_ignores_direction` |
| 比例锁：只缩不放、框内居中、已合规时原样 | pass | `cargo test -p lumicraft-desktop-proto aspect_refits_the_current_box_without_growing_it` |
| 重置回中性全幅；未知操作明确报错 | pass | `cargo test -p lumicraft-desktop-proto reset_returns_to_the_neutral_full_frame` |
| 未裁全幅细转（粗比）必须有解，显式锁仍只认锁 | pass | `cargo test -p lumicraft-core reframe_from_the_uncropped_frame_survives_a_coarse_ratio` |
| 角度与裁框同批校验、同批落地（账本） | pass | `cargo test -p lumicraft-service framing_and_crop_land_in_the_same_batch_and_atomically` |
| 比例锁收框：只缩不放、保中心、越界夹回、误点拒绝 | pass | `node --test apps/desktop/src/geometry.test.js` |
| 构图结果落成同一批补丁（角度在前、清框写作 clear） | pass | 同上（`composePatches`） |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace 测试／Node 42 条／洁净度） |

## 边界与已知缺口（如实）

- **没有真 GUI 手测**：按钮、拖拽、Esc、撤销／重做在真实窗口里的闭环留给 T12 的 Release 主路径。
  本任务到"纯计算 + 协议 + 纯函数"为止；真窗口里还要核对：转四次回原构图、拉水平后画面随角度
  转正、切图后工具状态清空。
- **角度只有数值输入**，没有滑杆；设计只要求"角度数值"，滑杆属于后续打磨。
- **比例锁不入档**：切工具／重开即回到自由；这是设计 §D1 的约定，不是遗漏。
- **拉水平的手感**：线段短于 8 像素即拒绝，不做"自动取最接近的水平方向"。
- **旋转时 `reframe_crop` 可能换中心**：原中心无解时向图心移动（设计允许），用户会看到框跳一下；
  真 GUI 里若觉得突兀，可在 T12 记录并改为"提示不可转"。
- **斜向拖动仍按轴对齐框**：裁框只有整数半开矩形，没有自由四边形（与文档 schema 一致）。

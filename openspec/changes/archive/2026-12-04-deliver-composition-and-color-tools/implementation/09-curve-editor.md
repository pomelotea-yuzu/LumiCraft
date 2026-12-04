# 09 · 曲线编辑（T09）

日期：2026-12-04。范围：D2／D3，C06-02／C06-05 的右栏入口。不含混色面板（T10）、真 GUI 主路径（T12）。

## 做了什么

**控件（`apps/desktop/src/curve_editor.js`）**

- 通道页签：总通道／R／G／B。切换通道时**从同一份候选文档重新取点**，不沿用上一个通道的数组。
- SVG 曲线图：网格、单位线参考、折线、控制点；点选放大，选中点可拖动。
- 交互与 Rust 约束一一对应（设计 §D2）：2–16 点、x/y 是 0…4096 整数刻度、端点 `x` 固定
  （`y` 可调）、内部 `x` 严格递增（被前后邻点夹住，留 1 刻度）、点间线性。
  - 空白处按下 → 按当前曲线插值出 `y` 加一个点（画面不跳）；已满 16 点或点在端点位置则不造点，
    改为选中最近的点；
  - 拖动 → 实时补丁（不提交）；松手 → 一次确认（一个修订）；
  - 双击点或"删除点" → 删内部点（端点与两点线不删）；
  - 输入框精调 `x`／`y`（端点 `x` 只读），改完即确认；
  - 重置通道（发 `curve: null`）与全部重置（四条 `null` 同批）。
- 图形与读数**只从候选文档回读**（`setDocument`）：拖动中不打断指针，其余时刻（补丁返回、
  确认、撤销／重做、切图）都以文档为准；单位线发 `null` 而不是两点线，和"不设置"同义。

**线上补丁（`apps/desktop/src-tauri/src/production.rs`）**

- 新增 `kind = "curve"`：`channel` 只认 `rgb`／`red`／`green`／`blue`（其他值明确拒绝），
  `curve.points` 是 `{x, y}` 数组，`curve: null` 表示重置该通道。
- 生产页：`syncControlsFrom` 回读曲线、`applyEditLock` 同步禁用（「前」与离页冻结时锁住）、
  确认后按确认文档重画而不是停在拖动时的乐观状态；曲线不另设历史，撤销／重做仍走账本。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 缺省／null 回单位线；存档点能读出；单位线判定正确 | pass | `node --test apps/desktop/src/curve_editor.test.js`（`pointsOf`／`isIdentity`） |
| 加点按当前曲线插值、同 x 不重复、端点位置不放点 | pass | 同上（`addPoint`／`sampleY`） |
| 最多 16 点，到顶不再加 | pass | 同上 |
| 端点 x 不可动；内部点被邻点夹住；y 夹在 0…4096 | pass | 同上（`movePoint`） |
| 端点与两点线不删；删中间点后仍有序 | pass | 同上（`removePoint`） |
| 线上补丁：通道映射、`null` 重置、未知通道拒绝 | pass | `cargo test -p lumicraft-desktop-proto curve_patches_map_the_channel_and_reset_to_null` |
| 曲线只改自己那条通道（账本） | pass | `cargo test -p lumicraft-service curves_and_color_bands_only_touch_their_own_slice` |
| 曲线进成像身份、执行侧按计划取用（T04／T06） | pass | `cargo test -p lumicraft-core plan::tests::curves_and_mix_sit_between_detail_and_local_gradient`、`exec::tests::curves_run_after_point_ops_and_before_local_gain` |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace／Node 50 条／洁净度） |

## 边界与已知缺口（如实）

- **没有真 GUI 手测**：点选、拖动、双击删除、输入框精调在真实窗口里的手感与回读留给 T12。
  本任务到"纯模型 + 协议 + 回读路径"为止。
- **曲线图是折线**：与执行侧同一条分段线性（不做过冲插值），没有 Catmull-Rom 之类的平滑显示；
  要平滑显示会让图形与像素不一致，故不做。
- **键盘精调**只有输入框（数字步进 1），没有"方向键微调选中点"；设计没要求，后续可加。
- **端点 x 锁定的提示**只体现为输入框禁用与拖动夹住，没有额外文案。
- **两条曲线同时拖**不可能：一次只有一个指针，与账本"一个手势一个修订"一致。

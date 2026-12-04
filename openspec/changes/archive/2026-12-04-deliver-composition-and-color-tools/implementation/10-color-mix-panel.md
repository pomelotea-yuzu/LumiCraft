# 10 · 颜色混合面板（T10）

日期：2026-12-04。范围：D2／D3，C06-03／C06-05 的右栏入口。不含真 GUI 主路径（T12）、真样片观感（T11／T12）。

## 做了什么

**控件（`apps/desktop/src/color_mix_panel.js`）**

- 八个具名色域页签（红／橙／黄／绿／青／蓝／紫／洋红），顺序与 `HueBand::ALL` 一致，
  页签 title 标出色相中心，便于辨认；选中色域只是界面状态，不入档。
- 每域三轴：色相 ±30°、饱和度／明度 ±100，整数步长 1。每轴一行：滑块 +
  数字精调框（**显示与手工填写同一个控件**）+ 单轴复位；另有「重置此色域」与「重置整组」。
  T12 真 GUI 反馈后合并了原先分开的 `<output>` 与精调框：两个数字并列会让人以为是两个值。
- 三轴**全部从候选文档回读**（`setDocument`）：切换页签、补丁返回、确认、撤销／重做、
  切图都重新取该域的值，不沿用上一屏控件值。滑块拖动中不回写 `value`，不抢用户的手；
  数字精调的越界输入按文档口径夹住后再显示，不让控件停在文档里没有的值上。
- 纯模型部分（回读、snake/camel 兼容、整数钳制、单轴替换、中性判定）与 DOM 控件同文件导出，
  可直接被 `node:test` 跑。

**线上补丁（`apps/desktop/src-tauri/src/production.rs`）**

- 新增 `kind = "mix"`：`band` 只认八个色域名（其他值明确拒绝），
  `adjust` 是 `{hueShift, saturation, lightness}`，缺省或 `null` 表示重置该色域。
  协议层按 core 的 `BandAdjust::validate()` 早拒越界，不让坏值进账本。
- 转成 T01 已有的 `EditPatch::ColorBand`，只改所属色域；整组重置发八条同批补丁，
  与曲线「全部重置」一样只产生一个修订。
- 数值精调与单轴复位一次确认，滑块沿用 `bindSlider` → `createSliderGesture` →
  `patchQueue`；「前」对比与离页冻结时 `setDisabled` 同步锁住整块面板。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 八域名与色相中心按设计 §D2 | pass | `node --test apps/desktop/src/color_mix_panel.test.js`（`BANDS`／`AXES`） |
| 缺省/null 回中性；存档 snake_case 与线上 camelCase 都读得出 | pass | 同上（`adjustOf`） |
| 色相 ±30、饱和／明度 ±100；越界夹住、小数取整、坏值回零 | pass | 同上（`adjustWithAxis`） |
| 单轴替换不动另两轴与邻色域；切域从文档重取 | pass | 同上 |
| DOM 回读：页签切换、三轴控件值、精调钳制、禁用同步 | pass | 同上（`createColorMixPanel` + 最小 DOM 桩；T12 后加断言：每轴只有数字精调框，无独立 output） |
| 线上补丁：域名映射、三轴、`null` 重置 | pass | `cargo test -p lumicraft-desktop-proto mix_patches_map_the_band_and_reset_to_neutral` |
| 未知色域与越界轴明确拒绝 | pass | `cargo test -p lumicraft-desktop-proto mix_patches_reject_unknown_bands_and_out_of_range_axes` |
| 色域补丁只改自己的一片（账本） | pass | `cargo test -p lumicraft-service curves_and_color_bands_only_touch_their_own_slice` |
| 混合算子与计划／执行接线（T05／T06） | pass | `cargo test -p lumicraft-core mix::tests`、`plan::tests::curves_and_mix_sit_between_detail_and_local_gradient` |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace／Node 56 条／洁净度） |

## 边界与已知缺口（如实）

- **没有真 GUI 手测**：八个页签的手感、滑块／精调与前后对比的实际交互留给 T12；
  本任务到「纯模型 + 线上协议 + DOM 回读路径」为止。
- **没有色环可视化**：具名页签 + 中心角度提示代替色环；选中色域是 UI 状态，
  文档只存八域三轴，重开后默认停在红域。若要把选中色域也持久化，属于数据语义变更。
- **整组重置是八条单域补丁同批**，不是单独的协议 kind；与曲线「全部重置」一致，
  同批全成或全拒，一个修订。
- **前端钳制 + Rust 早拒是两层同语义校验**：范围常量以 core 的 `BandAdjust::validate()`
  为准；改 ±30／±100 等于改存档与观感语义，要走 `engine_version`。
- **数字精调只有输入框步进 1**，没有方向键微调选中色域；设计没要求，后续可加。
- **真样片观感未验**：C06-03 的「蓝天只按蓝色域响应、过渡无跳变」目前由 T05 的合成色块
  与 T10 的协议／回读钉住，真 RAW 留给 T11／T12。

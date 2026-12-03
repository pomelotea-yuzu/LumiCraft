# 20 · T20 真 GUI 贯通第一只盘（完成）

日期：2026-12-03。状态：**完成——普通图与 RAW 均从零值基线完成单笔真实拖动、精调、撤销、对比与 PNG 导出；归档前由 T35 在最终构建复验**。勾选见 `tasks.md`。

## 1. 已完成

- `apps/desktop` 执行 `npm run build:release`（Release 优化，21.69 s），产物 `target/release/lumicraft-desktop-proto`（`artifacts/c05-verification/t20-release-build.log`）。
- 以最小 `.app` 包装（`artifacts/c05-verification/LumiCraft.app`）启动，Computer Use 按 bundle id `cn.lumicraft.proto` 接管；从 C02 页进入 `production.html`。
- 真实文件对话框打开 `datasets/proto-photos/DSC_0055.JPG`（ordinary，3712×5568，方向 6）。
- 生产右栏由 Rust 规格实时生成：AX 树可见四组（基础与光调 4、高光与暗部 4、反差与浓淡 3、质感 3）共 14 个具名滑杆与三个圆盘（明暗与冷暖／高光与阴影／反差与浓淡，均带方向文字与当前值）；状态行显示 `ordinary 3712×5568 | fit seq=1 帧=843×1264 r0`。
- 证据截图：`artifacts/c05-verification/t20-production-ordinary.png`。

## 2. 首轮未完成项（2026-12-03 上午，已由 §3 关闭）

- 连坐标拖动未命中：Computer Use 的坐标拖动（窗口目标截图坐标与屏幕坐标两种解释）均无变化——后查明为 `drag` 不投递（§4）。
- 精调、撤销、对比、PNG 导出与 RAW 同流程：均已在 §3 完成。

## 3. 首盘闭环（2026-12-03 完成）

坐标既定，Computer Use 的 `drag` 不投递、坐标点击可用，连续手势按目标原语改用**人工单笔拖动**；其余步骤由坐标点击/AX 按钮驱动。

### 普通图 `DSC_0055.JPG`（3712×5568，方向 6）

- 基线：校准点击后经撤销、复位两次回到全零（r9，快照 `ece58a4d216e`），截图 `t20-ordinary-zero-baseline-r9.png`。
- 单笔拖动（人工）：向右上，两轴同动，预览帧 seq 27–32 连续 6 帧（每帧 ~400 ms）；目标 曝光 3.60 EV、色温 0.46（盘面读数 46）。**抬指事件未达**（`lastError=null`、修订停在 r9，草稿悬空），以「确认快照」提交为 **r10**，快照 `8644f5bb7996`。此前的两笔首试（r3 中途值 0.35/0.03、r4 终值 1.65/0.17）说明界面确实按「每笔一修订」记账。
- 精调：点击色温滑轨 0.46→0.12，**r11**（恰一修订）。撤销：**r12**，恢复 0.46 且快照回到 `8644f5bb7996`（内容身份守恒）。
- 对比：发现并修复「进入/退出对比丢弃 `renderGeneration` → 首帧必被 `stale_edit` 拒绝、画面停在『后』」的缺陷（`production.js`）；修复后「看『前』」得到 `before seq=2` 帧、控件锁定，退出恢复编辑（截图 `t20-ordinary-compare-before-fixed.png`）。
- 导出：PNG `artifacts/c05-verification/lumicraft-r12.png`，3712×5568，22.5 MB，`event:"export" ms:2894`；r12 快照即 r10 内容。

### RAW `_DSC3073.NEF`（5568×3712，方向 1，CIRAWFilter 显影）

- 基线：首次编辑 **r0**（快照 `f07565fa0a56`），截图 `t20-raw-zero-baseline-r0.png`。
- 单笔拖动（人工）：预览帧 seq 2–12 连续 11 帧（每帧 ~300 ms）；目标 曝光 2.75 EV、色温 0.49（读数 49）；**抬指即提交为 r1**，快照 `8075e34c99c0`——零值到终值恰一修订。
- 精调：色温 0.49→0.12，**r2**；撤销：**r3**，快照回到 `8075e34c99c0`。
- 对比：「看『前』」`before seq=16` 帧，控件锁定；退出恢复。
- 导出：PNG `artifacts/c05-verification/lumicraft-r3.png`，5568×3712，26.5 MB，`event:"export" ms:2493`。

### 遗留观察（转 T24/T33）

- 人工拖动在 Qoder 前台/问答浮层出现后曾丢 `pointerup`，草稿需「确认快照」落定；坐标点击在应用非前台时同样只改动不落定。T24 需在会话层复查该次序，T33 需把「每帧 ~300–400 ms 的串行往返」量化（用户主观感受为「卡卡的」）。
- 日志证据：`production.jsonl` 中上述 seq、快照与 export 行；截图见 `artifacts/c05-verification/t20-*.png`。

## 4. 坐标卡点：已解（2026-12-03 续）

- **窗口几何**：新增 `prod_gui_geometry`（`production.rs`）。Rust 侧 `inner_position`／`inner_size`／`scale_factor` 给出内容区原点，前端 `geometrySnapshot()` 给出三个盘面的视口中心与半径，同一行落盘 `production.jsonl` 的 `event:"geometry"`。实测：窗口内容区原点 (116,103) 屏幕点（`inner_position` 报 (116,71) 是含 32pt 标题栏的框架原点，网页内容需 +32）。
- **盘面屏幕坐标**：AX API（Swift `AXUIElementCopyAttributeValue`，非 CUA 文本树）直接给出 frame：`明暗与冷暖圆盘 pos=(1193,673) size=90x91`，中心 (1238,718.5)，与 DOM 中心 1122+116=1238 / 615.98+103=718.98 完全一致。CUA 的 `getAXState` 文本不打印 frame，是先前“AX 未给出 frame”的根源。
- **CUA 截图坐标映射**：窗口截图 1228×768 = 整窗 1280×800（含标题栏）等比缩放。按 `screen = (116 + sx×1280/1228, 71 + sy×800/768)` 换算后，坐标点击「诊断」命中（新增 diag 行），坐标点击曝光滑轨 75% 处命中（值跳到 3.00 EV、r1、seq=2）。**坐标点击可用，但必须先 `open` 激活应用使其成为前台**；前台是 Qoder 时事件不达。
- **CUA 拖动不可用**：同一环境下 `drag()` 对标题栏（窗口不动）、原生 range 滑轨（值不跟随）、盘面（无 pointermove）均无效果；点击可用而拖动不投递，属 Computer Use 原生运行时的能力边界，不是应用缺陷。为满足 T20「连续真实指针」判据，首盘改用**一次人工拖动**（目标原语明确允许「或一次人工拖动」）。
- 校准点击造成的 r1（曝光 3.00）已撤销并重开同图；当前参数全 0（存档接回第 2 版，历史含校准痕迹）。

## 5. 复跑提示

- 先 `npm run build:release`，再以 `.app` 包装启动（裸二进制不会注册为可接管的 App）；自动化前必须 `open` 该 `.app` 把 LumiCraft 切到前台，否则 CUA 坐标事件不达。
- 打开图后右栏即为 Rust 规格生成；圆盘面的可访问角色是 `slider`，`aria-valuetext` 现已在 `panel.js::setValues` 随文档值同步（Node 用例覆盖）。
- 盘面屏幕中心 = 窗口内容区原点 + DOM 中心（内容区原点 = `inner_position` 加标题栏高度；本机 32pt）。点击「诊断」后 `production.jsonl` 会追加 `event:"diag"` 与 `event:"geometry"` 两行，取后者换算落点。
- 拖动类证据走人工：请用户在「明暗与冷暖」盘面从中心向右上拖一次（提亮并暖一点），随后由自动化完成精调、撤销、对比与 PNG 导出取证。

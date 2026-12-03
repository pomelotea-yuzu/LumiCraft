# 20 · T20 真 GUI 贯通第一只盘（进行中）

日期：2026-12-03。状态：**进行中——Release 已建、生产页实开、规格面板实证；连续真指针与导出待续**。不勾选任务。

## 1. 已完成

- `apps/desktop` 执行 `npm run build:release`（Release 优化，21.69 s），产物 `target/release/lumicraft-desktop-proto`（`artifacts/c05-verification/t20-release-build.log`）。
- 以最小 `.app` 包装（`artifacts/c05-verification/LumiCraft.app`）启动，Computer Use 按 bundle id `cn.lumicraft.proto` 接管；从 C02 页进入 `production.html`。
- 真实文件对话框打开 `datasets/proto-photos/DSC_0055.JPG`（ordinary，3712×5568，方向 6）。
- 生产右栏由 Rust 规格实时生成：AX 树可见四组（基础与光调 4、高光与暗部 4、反差与浓淡 3、质感 3）共 14 个具名滑杆与三个圆盘（明暗与冷暖／高光与阴影／反差与浓淡，均带方向文字与当前值）；状态行显示 `ordinary 3712×5568 | fit seq=1 帧=843×1264 r0`。
- 证据截图：`artifacts/c05-verification/t20-production-ordinary.png`。

## 2. 未完成（因此未勾）

- 对「明暗与冷暖」盘面的一次**连续真实指针**拖动未在 AX 中产生数值变化：Computer Use 的坐标拖动（窗口目标截图坐标与屏幕坐标两种解释）均未命中盘面；需要更精确的窗口原点/元素几何或人工操作完成。
- 继续项：精调、撤销、对比、PNG 导出、RAW（`_DSC3073.NEF`）同流程与成片核对。
- 因此 T20 判据（连续真实指针、目标值、修订与成片对应）尚未满足；本记录只作可复跑的起点，不冒充通过。

## 3. 复跑提示

- 先 `npm run build:release`，再以 `.app` 包装启动（裸二进制不会注册为可接管的 App）。
- 打开图后右栏即为 Rust 规格生成；圆盘面的可访问角色是 `slider`，`aria-valuetext` 现已在 `panel.js::setValues` 随文档值同步（2026-12-03 补，Node 用例覆盖），外部可复核读数不再只停留在创建时。
- 卡点仍在**连续真实指针的坐标命中**：需先取得窗口原点/盘面几何（AX 未给出 frame），或用人工一次拖动作为首盘证据；之后按 T20 判据继续普通图与 RAW、精调/撤销/对比/导出。

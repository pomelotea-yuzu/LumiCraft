# 19 · T19 真实会话失效、前后与视口发布

日期：2026-12-03。状态：**T19 完成（编辑侧接线）**。视口发布与预览取票分离：只有发布命令推进视图代次，预览只认已发布的代次与几何；旧会话／旧视口按 `stale_context` 结算。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `lib.rs` `publish_viewport` | 核对会话、几何（1…16384）与单调意图号；推进视图代次、保存权威视口并更新预览门禁上下文。返回 `PublishedView{intent,generation,viewport}`。 |
| `lib.rs` `request_preview_published` | 预览**不写视图**：所引代次或几何与当前发布不符即 `stale_context`；否则按发布代次、视口、编辑代次组身份取票。旧 `request_preview` 保留给既有测试。 |
| `preview.rs` `publish_view` | 采纳发布代次与视口，旧在途帧随身份失配过期。 |
| `production.rs` | 新命令 `prod_viewport_publish`；`prod_preview` 不再 `set_view_generation`，改走发布取票；对比进出返回 `renderGeneration`。 |
| `production.js` | 每次取票前 `ensurePublishedView()`：视口（含平移）、视图模式或工具变化才发新意图，否则复用；只让最新意图回执写状态；旧回执/旧帧不改画布。平移、缩放、窗口/DPR 均由此路径先发布再取票。 |

## 2. 验证

`crates/lumicraft-service/tests/viewport.rs`（2 条）：

- **单调发布**：意图 1 发布后，逆序再发意图 1 → `Stale("view_intent")`；预览执行完时代次不被改写，意图 2 正常 `+1`。
- **旧视口／旧会话**：发布 A 后再发布 B，用 A 的票据请求 → `Stale("stale_context")`；代次对但几何不同的票据同样拒绝；**同内容重开**后旧发布被拒，新会话从意图 1 重新发布可取票。
- 取消先于 begin／确认次序由 T18 账本用例覆盖（`cancel_intent` 墓碑、`commit_intent` 受控回执、旧入口 `GestureOwned`）。
- 前后对比不写修订、离开失败不解冻对比沿用 C04 流程；进入/退出对比的命令现在回传 `renderGeneration`。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t19-gate.log`）。

## 3. 边界

- 旧物理槽、封包拒绝与 A→B→C 生产交错由 T32 用两条壳／服务屏障复跑；本轮只完成「先发布、后取票」的基本接线（T20 依赖）。
- 真 GUI 的进出「前」、失败留页与视口文案由 T25 复核。

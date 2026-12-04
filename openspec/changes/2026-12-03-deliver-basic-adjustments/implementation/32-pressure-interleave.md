# 32 · T32 资源压力与预览交错（服务层口径）

日期：2026-12-04。状态：**T32 完成（按 2026-12-04 范围决定：只做服务层自动化）**。`pressure_interleave.rs` 两条屏障矩阵全过，`./scripts/check.sh` 全绿。

## 1. 屏障矩阵（`pressure_interleave.rs`）

| 判据 | 场景 ①（阻塞 A，B 后接 C） | 场景 ②（V1 阻塞 A 排队 B，发布 V2 后请求 C） |
| --- | --- | --- |
| B 的终态 | `superseded`（未执行、不上画布） | 迟到 V1 票被拒（`stale_context`）、B 未被执行，迟到结算 `superseded` |
| A | 成功上画布 + Next(C) | `StaleView` 失效结算，不回盖 + Next(C)；封包拒绝（Err 完成）同样只按自身票据结算、不回盖 |
| 旧请求注入 | 小序号/重复序号 → `Stale("seq")` | 迟到 V1 预览 → `Stale("stale_context")`；逆序视口发布 → `Stale("view_intent")`，均不改状态 |
| C | 恰执行一次、按自身票据画出；A 失败不挤占 C | 同左 |

交错中 A 的失败按 `StaleSequence` 丢弃（设计口径：旧错误按票据标识丢弃，只有最新票失败才报 `Failed`），两种终态断言均接受。

## 2. 已有证据的引用（不重复）

- 三暖图 Full/Fit 回收、活跃驱逐、不假释放：`warm_capacity.rs`（T14）。
- `PreviewFrame`/`IpcCopy` 租约与封包边界记账：`frame_accounting.rs`（T15）。
- 视口发布单调性与旧票拒绝：`viewport.rs`（T19）。

## 3. 范围注记

进程级 RSS 观测、真实并发下的各进程驻留差异属应用运行面，按范围决定不做；注入交错不计入 B11 常规负载（T33 依同口径只做服务层）。

# 05 · T08 执行回执闭环（2026-12-14）

## 取证口径

- `lens-exec` 在**实际调用的后端成功返回**且生产者返回有效全 O 结果后发出；核心范围记录完整像素尺寸，用 `planId` 关联冻结配方、绑定输入和目标空间。结果大小另记，不把 Fit 或 100% 裁片的大小冒充核工作量。当前路径执行完整的单个 O 核，没有散景结果缓存命中；纯上游缓存不计作 Metal。零强度或未启用单列 `lens-bypass`；没取到有效核心或出现不支持的多核覆盖单列 `lens-unverified`，都不能算成功 Metal。**预览的逐帧回执只随镜头附件发出**（C23 T08 复测 evfix：无镜头附件的预览不产生 `lens-*` 事件——逐帧 JSON/有界日志写入在 Release 上有每帧约 3–4 ms 的可测开销，会把 EV 确认 p95 抬出锁定值；比较侧与出片侧回执不受影响）。
- 票据身份包括进程内唯一执行号、准入 `taskId`、目标窗、`planId`、修订，加上各交接点自己的票：主画布 `seq/token/viewGeneration/editGeneration`、比较 `sessionId/side/intent/variantId/revisionToken`、批项 `batchId/photoId/attempt/variantId/revisionToken`。`lens-accepted`／`lens-published` 复用**同一份回执**。比较只在实际 `putImageData` 之后发 `compare-draw`，不把收包 ACK、画布标签或截图差异当作画出来。主画布使用已有 FIX02 draw，并补足版本、视图代次和计划标识。
- 生产者结束不等于发布或画出：作废侧只能有生产者记录，不得有 `lens-accepted`；GPU 失败没有核成功；已经成像但被取消的出片没有 `lens-published`。显式重试用新尝试号、准入身份与执行号。证据仍由 `LUMICRAFT_C23_TRACE=1` 门控，有界；不写图像、原片路径或用户方案名称，不改存档、预算、像素或帧协议。

## 定向回归

| 判据 | 结果／命令 |
| --- | --- |
| 同一执行触及真实预览、已发布尝试，区分 CPU／合法旁路 | `cargo test -p lumicraft-service --test c33_lens_receipt`：2/2，包括同一意图号在比较左右两侧各自绑定冻结修订，右侧合法旁路不伪报实际派工。 |
| 后端失败、迟到作废、取消等不发已交付回执 | `cargo test -p lumicraft-service --lib c33_lifecycle_tests`：4/4；取消保留已执行证据但无 Published，退役失败原票第 2 尝试才有发布回执，作废的比较帧无接纳回执及 ACK 租约。 |

## 边界

本页补 T08 执行身份与结果关联，不单凭工程包的边界抽验给 T12/C23/C24 放行。正式混合仍须在同一 A 项时钟窗口内证明三类有效进展，RSS 尾值与比较准确回执按原判据；[04](04-t12-joint-measurement.md) 的性能数字不迁移到另一个候选，R03 与 A 近焦像素锚仍需按原规范处理。

## 同包工程实机

候选二进制 SHA-256 `e9910c59c9730f09001cdb46668c78889e63df440930717b2845b2e623b41c56`，`artifacts/c33-verification/release/identity-t08.json`；同一 `mlib7001`，Apple M5 Pro。新包仍为工程候选，未核准首版发布覆盖，也未记录整机断网。下列产物均相对于 `artifacts/c33-verification/`。

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| 真实预览＋原尺寸发布＋双侧绘制，同一会话 | 3 张生效预览逐帧匹配 `putImageData`；批次 2／尝试 1／r2 从实际 Metal 完成匹配到独立发布。比较会话 #3，两侧各自 intent=1 且同为 r2：左侧「T08 对照」是合法旁路，右侧「默认方案」实际走 Metal，各自按不同修订 token／方案／计划和实际 `compare-draw` 匹配。原尺寸 PNG 4020×6028，SHA-256 `808cfd87…`，与旧包相同。该会话是回执抽验，不额外计墙钟。 | `short-trace/c33_t08_gui.py t08-receipts-r3` → `short-trace/t08-receipts-r3/{paired.json,variants.json,logs/}`；前两轮已取得单项和预览，但驱动分别读错档库列／把 AXCheckBox 误查为 AXButton，均不计比较成功。 |
| 当前候选 Fit／100% 计分，各 5/5 | Fit p95 **788 ms**（767／772／788／766／780）；100% p95 **679 ms**（670／664／679／673／662）。首个 100% 确认帧约 0.73 s，未触发隔离；全部 10 帧均有独立的全 O Metal 完成＋门禁接纳＋实际绘制同身份配对。 | `short-trace/baseline/bokeh-gesture-t08-final/{summary.json,t08-pairs.json,fix02-trace.jsonl,production.jsonl}`，由 `short-trace/c33_gesture_receipts.py` 逐轮复核。 |
| 当前候选 A 原尺寸 PNG，锁定三轮 | GUI 墙钟 **15.4／15.3／15.3 s**（最大 15.4 s，锁值 ≤431.9 s）；同钟 claim→published **4726.94／4730.46／4731.03 ms**。每轮独立确认 4020×6028、方向正确、相对当轮中性 maxdiff 188；三张 PNG 字节相同，均匹配实际 Metal 执行与正式发布。仍是 C23 预锁的远焦，不代 C33-01 近焦纹理窗。 | `short-trace/t08-single-scoring/verified-rounds.json`（`short-trace/c33_single_receipts.py`）及三轮原日志。 |
| 全量门禁 | 原生 fmt／Clippy／Rust／Node／洁净度全部通过，Metal 5/5、Node 217/217。 | `t08-check-native-r2.log`（`CARGO_NET_OFFLINE=true RUST_TEST_THREADS=1 ./scripts/check.sh`） |

混合下一步不要再相减旧 `ObserveLog` 单调原点与 `ProdState.clock_origin`（后者在 service 创建后另取）。需先让人物后端、A 实际发布与交互采用同一 Rust 时序，JS 手势／绘制只按身份关联，RSS 以真实终态定尾；本轮单张会话的并排证据不替代混合会话。

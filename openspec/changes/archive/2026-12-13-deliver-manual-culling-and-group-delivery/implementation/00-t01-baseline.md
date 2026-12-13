# C22 · T01 基线与共用输入锁定（2026-12-13）

## 起始状态

- 基线提交：`4432ca3`（`docs(c22): 定稿手动选片与组图交付提案`）；工作树干净。
- 提案状态：独立双审复核通过（审阅 A 七条、审阅 B 二十一条全部闭合，见 `review.md` / `review-architecture.md`），用户指令「开始c22」为授权实施。
- 实施记录：`openspec/changes/archive/2026-12-13-deliver-manual-culling-and-group-delivery/implementation/`。
- 原始证据、隔离库、成片、构建身份写 `artifacts/c22-verification/`，不留在 `target/`。

## 固定输入（沿用 UI03 已登记混合组，许可复用）

来源：`artifacts/ui03-verification/fixtures/group/`，三张 sha256 已登记于 `artifacts/ui03-verification/gui/run/gui.json`：

| 角色 | 文件 | sha256 | 在本 Change 的用途 |
| --- | --- | --- | --- |
| A（当前/来源） | `A-wave.png` | `8830fb8d…633a95` | C22-01 打星/取消；C22-03 同步来源、星标出片行、非裁边像素见证 |
| B（RAW/目标） | `B-sample.NEF` | `96669d0f…dca4b8` | C22-01 多选入组、直接切图；C22-03 明确同步目标方案与非默认未选字段；不随星标出片 |
| C（续修/第二方案） | `C-tone.png` | `0cf677b9…1802ce7` | C22-04 非当前侧两套可辨方案与当前指针；C22-03 星标出片行、续修后预期修订见证 |

- 长清单（C22-01 滚动 9/16、17 张以上）：用上述合成普通图复制扩清单，末页放一张**可正式解码**的合成 PNG，只对其**缩略图**在受控接缝定点延迟/拒绝，核「文件名＋占位」后正式开图；不用坏原片或 RAW 类型代替占位。
- 同组勾选与星标故意不重合：星标 A/C、勾选 B，验证同步只写 B、出片只出 A/C。
- 合成与景深依赖（C22-04 定向）：分别复用 `crates/lumicraft-service/tests/c19_compositing.rs`、`c21_lens_preview.rs`、`c21_lens_confirm.rs` 的既有合成输入与确认附件接缝，不新增样片。
- 真实 RAW 尺寸沿用 UI03 登记的 5568×3712，只作回归与出片读回，不重新验收 C25 格式。

## 任务时序接缝（R06/R21）

- `crates/lumicraft-service/src/export_probe.rs` 的相位握手为 `#[cfg(test)]`，用于 T10 定向；`ManifestFrozenBeforeInstall`、`FrozenBeforeFinalCancel`、`FrozenAfterSuccess`、`RetryBeforeTake` 均可用。
- 桌面 `prod-export-batch` 事件（accepted/done）可取证，但不是工位暂停器；`c32_trace.rs` 是分析位争用，非批次领取/发布屏障。
- 同构建 Release 的领取前暂停器在 T08 按需补一处「默认关闭、限隔离验证环境、超时自动放行、按原批/次序启用」的接缝（R06/D4），不模拟回执、不冒充 Release 真实回执；单测屏障只用于 T10。

## 停点登记

T01 未发现需要新样片、改动持久化、重做成像／任务框架或超出 13 项任务的情况。A/B/C 的确切方案头、修订见证与续修预期在 T11 主串用一次只读检索核对后回填，不在锁定阶段写入存档。本阶段不改判任何历史证据。

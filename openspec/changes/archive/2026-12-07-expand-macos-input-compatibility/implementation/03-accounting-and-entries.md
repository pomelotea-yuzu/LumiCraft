# 03 · T06–T07 资源记账与入口分流

日期：2026-12-07。状态：**T06／T07 完成**，`./scripts/check.sh` 全绿。

## 1. D4 资源记账（T06）

- **限长读取**（`input.rs`）：`ReadOnlyInput::open` 弃用无界 `read_to_end`，改为按 256 KiB 块读入、超出 `max_bytes` 立即拒绝——读入期间文件增长同样被上限拦住。空文件仍报 `corrupt`，超限报 `MemoryBudget`（既有分类不变）。
- **Source 额度前置**（`session_flow.rs::prepare_source`）：读入前按文件声明长度预占 `Source` 租约——单文件超过硬上限在读字节之前就得到明确拒绝；读完后按实际字节数重新收账（只动记账，不重读文件）。失败路径由租约 `Drop` 自动归还。
- **硬超限与暂时挤占分开**（`budget.rs` + `error.rs`）：新增 `ServiceError::BudgetOverLimit(&'static str)`——单项字节超过分项硬上限（释放其他占用也装不下）→ 不可重试；能装入上限但被现有占用挡住 → 既有 `Budget`（可重试）。`is_retryable` 排除 `BudgetOverLimit`，桌面侧据此不把硬超限当"临时忙"重试或标坏。稳定码 `service.budget.over_limit.<kind>`。
- **Work 预留**：`working_for` 既有"普通图 = f32 工作图 + 8 B/px RGBA16 样本"峰值估算对 HEIC/TIFF 同样成立（HEIC 适配层的位图缓冲同为 8 B/px；TIFF 经 RGBA16 路径），复用 cache `reserve(peak)` + 短期租约 + 缓存条目接管的移交链，不改队列。平台解码器私有消耗不冒充可归属（登记口径不变）。
- **导出冷重读**：沿用 `reopen_and_verify` 与同一 `DEFAULT_MAX_SOURCE_BYTES` 上限，限长读取自动生效。
- 受影响的既有测试期望按 D4 语义更新（`max_frame_bytes: 1` 类夹具从 `Budget` 改判 `BudgetOverLimit`），新增 `single_item_over_hard_limit_is_distinct_from_temporary_squeeze`。

## 2. 入口分流（T07）

- 文件夹候选发现：`CANDIDATE_EXTENSIONS` 增加 `heic`／`heif`（tif/tiff 已在列）。显式多选与单张不看后缀、按内容识别（既有语义）。
- 原生选择器：单张与多选对话框过滤列表补 `heic`／`heif`（`production.js` 两处）。
- 接纳时序：`open`／`open_group`／`activate_photo` 均已按 D1 在正式解码成功（`prepare(verify_decode=true)` → `working_for`）后才发布候选会话；失败可重试的条目标 `workspace.busy` 不标坏、硬超限标记稳定码（既有实现，本次核验无改动）。
- 缩略图：HEIC/TIFF 走 `image` crate 解码失败 → 前端沿用 C09 占位（`requestThumbnails` 失败只留占位）；125 MB 堆栈 TIFF 超缩略图 64 MB 输入上限，必然占位。实测支持边界如照实登记，不冒充小图。

## 3. 门禁

`./scripts/check.sh` 全绿（fmt／clippy `-D warnings`／cargo test／仓库洁净度／node tests）。

# 14 · T14 Work 租约与大图完整交付

日期：2026-12-03。状态：**进行中**（已完成冷解码单幅图与样本租约；Full 分带交付、三质感 scratch、暖图并发待续）。

## 1. 已完成：单幅方向后浮点图与解码样本租约

| 位置 | 内容 |
| --- | --- |
| `lumicraft-io/src/decode.rs` `normalize_with` | 解码 RGBA16 后**直接在转换遍历中按 `canonical_to_stored` 填入方向校正后的唯一浮点图**，不再先建原方向浮点图再 `rotate`；`rotate` 降为单测参照。样本填完后先 `drop(samples)` 再交还浮点图。 |
| `lumicraft-service/src/lib.rs` `working_for` | 普通图按 `w×h×8` 预留存储方向 RGBA16 样本租约，与浮点图租约（`w×h×16`）同时持有到解码结束；缓存腾退按两者之和 `peak` 先行驱逐，样本释放后只留浮点图由缓存条目长期持有。RAW 解码器内部占用不冒充已知工作缓冲。 |

## 2. 取证

`crates/lumicraft-service/tests/cold_delivery.rs`（`#[ignore]`，真实夹具在 `artifacts/c05-fixtures/`）：

- **方向 1／6**：`c05_cold_9000x5000_o1/o6.png` 摘要与清单一致；`effective_size` 均为 9000×5000；6 个地标（四角、半透明、1⁄65535 alpha、白块）的 100% 取片与清单 `rgba8`（中心与四角）逐字节相同。
- **租约相叠**：解码后 `budget.work = 720,000,000`（样本已归还）；`peak_work ≥ 1,080,000,000` 且 ≤ 1,100,000,000（RGBA16 360 MB＋浮点图 720 MB 相叠）；`rejects = 0`；`cache.bytes = 720,000,000`。
- **小预算提前拒绝**：`max_work_bytes = 1,000,000,000` 时 `execute_preview` 返回 `budget/work`，`budget.work = 0`、`peak_work = 360,000,000`（只有样本租约，浮点图租约在分配前被拒）、`rejects > 0`、缓存为空。
- 单测：`normalize_applies_orientation_in_the_single_float_pass`（带 eXIf 方向 6 的 3×2 PNG → 2×3，与 `canonical_to_stored` 逐像素一致）。
- 命令：`cargo test -p lumicraft-service --test cold_delivery -- --ignored --nocapture`（本机约 10.6 s）。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t14-decode-gate.log`）。

## 3. 待续（本任务剩余）

- `Full` 分带交付与 `Staged` 保留统一颜色输出、编码／导出槽租约（方向 1／6 的 PNG/JPEG 冷导出）。
- 三质感全开两块 scratch 峰值与总量 ≤8 MiB，半透明、取消与失败清理。
- 三份 5568×3712 暖图 Full＋Fit 的回收、活跃不假释放与压力拒绝。

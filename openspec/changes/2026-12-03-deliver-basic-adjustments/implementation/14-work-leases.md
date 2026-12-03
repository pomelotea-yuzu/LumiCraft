# 14 · T14 Work 租约与大图完整交付

日期：2026-12-03。状态：**进行中**（已完成冷解码单幅图与样本租约、Full 分带交付与冷导出；三质感 scratch、暖图并发待续）。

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

## 3. 已完成：Full 分带交付与冷导出

| 位置 | 内容 |
| --- | --- |
| `lumicraft-core/src/exec.rs` `execute_full_band` | 按裁后行带执行 Full（含点算子与质感），每带只是一段行，不物化全幅浮点输出副本。 |
| `lumicraft-io/src/output.rs` `PngRowWriter` | 行滤波 + zlib 流式 IDAT（每 64 KiB 一块）直接写底层 `Write`；头块与既有编码相同（IHDR/sRGB/gAMA/cHRM），不驻留整幅 filtered 或整段 IDAT。`PNG_STREAM_BYTES = 256 KiB` 作为 Encode 预留。 |
| `lumicraft-io/src/output.rs` `encode_jpeg_rgb` | 直接编码紧凑 RGB8；JPEG 导出按 3 B／像素预检并预留 Encode，再分带填充，不先建整幅 RGBA8。 |
| `lumicraft-service/src/lib.rs` 导出 | 先编译计划并核对 `plan_id`，再取（或建）工作图；PNG 用 `Staged::write_with` 流式直写临时文件，JPEG 用紧凑 RGB8 编码后单次写入；`Staged::write_with` 保留 `BeforeWrite／DuringWrite／OnSync` 注入语义与原子发布。 |

取证（`cold_delivery.rs` 扩展，`#[ignore]`）：

- 方向 1／6 各导出 PNG 与 JPEG：PNG 183,944 B（30.7 s）、JPEG 1,232,947 B（10.1 s），尺寸均 9000×5000；PNG 六个地标逐字节等于清单 `rgba8`；JPEG 地标按“线性白展平”期望 ±12、APP2 `ICC_PROFILE` 存在；导出后原片 SHA-256 不变。
- 两种方向成片字节数一致：同一校正后图像的输出可复现。
- 预算：PNG 在 Encode 名下仅 256 KiB 流式预留；JPEG 紧凑 RGB 135,000,000 B 与编码结果同持 ≤256 MiB；工作图租约仍 720,000,000 B，`rejects=0`。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t14-full-gate.log`）；注入／发布回归 `exit_export_injection` 4/4、`matrix_e2e` 13/13。
- 产物：`artifacts/c05-verification/t14-cold-cold_o{1,6}.{png,jpg}`（不入 Git）。

## 4. 待续（本任务剩余）

- 三质感全开两块 scratch 峰值与总量 ≤8 MiB，半透明、取消与失败清理。
- 三份 5568×3712 暖图 Full＋Fit 的回收、活跃不假释放与压力拒绝。

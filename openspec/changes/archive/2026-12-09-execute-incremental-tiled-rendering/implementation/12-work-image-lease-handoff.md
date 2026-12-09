# C31 · 实施摘要 12 · 工作图解码前持租并移交（T07 切片，2026-12-09）

## 本段做了什么

- `service/cache.rs`：`WorkCache::insert` 拆成"先驱逐腾额度 → 再租 → 登记"三步；新增 `insert_with_lease()`，接收外部已租好的额度，只驱逐其他驻留项、不为本次二次计费；抽出 `make_room()`／`register()` 复用。
- `service/lib.rs::working_for`：原来"预检租约 drop 后浮点图裸分配、到 insert 才补账"的窗口被消除——工作图租约 `work_lease` 在解码前取得，跨过 `working_with_axes`，解码成功后把**同一租约**移交缓存持有者。原生样本租约独立，转换结束即退。
- `service/cache.rs` 测试：`leased_insert_transfers_without_double_counting` 验证移交不二次计费、驱逐后持有者仍占额、末持有者退出归还一次。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-04 工作图从解码前持租并移交，无先退后租窗口 | `pass`（服务层账本） | `working_for` 改造 + `leased_insert_transfers_without_double_counting` |
| 预算账本进出平衡、末持有者退租 | `pass` | 缓存 13 项测试全绿；`block_cache` 驱逐屏障 |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok` |

## 在途 / 未做

- T07 剩余：执行重开与两种同票重试（在办/终态）仍未接同句柄限读 `read_from`（`reopen_and_verify` 仍走 `ReadOnlyInput::open`）；工作图租约**移交到量化/编码最后读取**（`render` 的线性结果在 `preview_flow` 量化前已掉租）属 T08 链，未做。
- T01 基准、T08 跨层消费回执（提案要求停下确认）、T10 正式入口反例、T12/T13 定向组、T15/T16 归档仍未做。
- 本段不改对外 API、帧格式、像素语义或预算上限；不代签 C23/C32/C24。

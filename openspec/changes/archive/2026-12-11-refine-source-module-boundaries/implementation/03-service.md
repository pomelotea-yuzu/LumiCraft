# T03 · 服务批

## 结果

- `lib.rs`：预设捕获/资源入口迁到 `preset_flow.rs`，帧租约登记/ACK/隔离迁到 `frame_flow.rs`；根保留服务装配、权威状态与其余编排。
- `batch_export.rs`：接纳与冻结、驱动与结果、原票重取与收尾分别迁到 `batch_export/{accept,drive,retry}.rs`；根只留类型、公共辅助与测试，发布点与事务边界未动。
- `archive/variants.rs`：旧档识别、建表、备份验证与版本步进迁到 `variants/migration.rs`；方案/修订/token 的条件写、事务助手与提交后回执仍由原所有者持有。
- `skin.rs` / `makeup.rs`：候选生成与单一 Vision 观测桥留在原模块，服务仲裁迁到 `skin/service.rs` 与 `makeup/service.rs`；供应者版本、坐标、点序、溢出拒绝和非 macOS 口径不变。
- 跨子模块可见性只放宽到 `pub(super)`/`pub(crate)`，无新增公开 API、IPC 或存档格式。

## 判据与证据

- SC-02（定向集成）：`c26_variants` 4/4、`archive_crash` 3/3、`ui03_contracts` 8/8、`c13_lut_retry_freeze` 2/2、`frame_accounting` 5/5、`c15_pixel_parity` 1/1、`c17_makeup_contract` 4/4、`edit_session` 15/15，汇总 `artifacts/refactor-verification/service-t03.log`。
- 帧租约采用**不同额度**证明保留原租：`frame_lease_rehold_keeps_original_lease` 用两份不同长度的封包，断言同 key 再登记后 `ipc_copy` 仍为原值，正确 ACK 只退一次，晚 ACK 不再退租。原测试名与断言同步改名，发现清单一对一映射见 T05。
- 存档成功/失配、提交前后崩溃、撤销冷开与带附件回滚沿用上述夹具；失配不改原头、修订、附件表，也没有过早回执。
- Release 代表链保存重开后出片与独立读回在 T06 合并执行。

## 边界

- 未新增故障注入点或生产开关；真实供应者与系统级发布失败仍按既有 Change 边界，不由本批代签。

# C31 · 实施摘要 19 · T11/T12/T13 覆盖核查（2026-12-09）

## 本段做了什么

按 T15 要求，集中核对 T11（真实资源单次计费）、T12（依赖与像素定向组）、T13（资源与失败定向组）的现有判据覆盖，逐项定位证据，避免重复补测；只把"已覆盖"与"需真机/需专门段"分清，不改产品代码。

## 判据 → 现有证据 → 状态

| 任务 | 判据 | 现有证据 | 状态 |
| --- | --- | --- | --- |
| T11 | LUT 冷读 raw+table 双重计费 | `lut.rs:100/101`（导入）、`320`（prepare 按 asset size）、`384/385`（rebind 双笔）均 `try_acquire(External)` | 已覆盖 |
| T11 | 人物分析代理/样点分配前计费 | `person.rs:655`（proxy lease）、`676`（结果 lease）`External` | 已覆盖 |
| T11 | 外部输入 raw/decode/table 分项计费 | `external.rs:122/139/161` 三笔独立 `External` 租约 | 已覆盖 |
| T12 | 分析结果换内容→身份变、显影键不变 | `br03_tests.rs::br03_01`（374–409 行断言） | 已覆盖 |
| T12 | 分析换绑令暖块失效并消费新蒙版 | `implementation/14` + `analysis_rebind_invalidates_warm_tiles_and_consumes_new_mask` | 已覆盖 |
| T12 | RAW 显影键随白平衡变、对比度不变 | `matrix_e2e.rs::v16_raw_axis_changes_cache_key`（568 行）；真 RAW 轨迹 `c13_lut_usage_trace.rs --ignored` 已本机实跑 2/2（真 NEF + 合成 2×2 LUT，无需 GUI） | 已覆盖（真 RAW 本机实测） |
| T12 | 同目标正式成片独立读回 | `tests.rs`（436–440 行 `image::open` 读回验 alpha/亮度）；块拼接逐位等 `c31_tile_stitch` | 已覆盖 |
| T13 | 驱逐仍持有、末持有者退租 | `block_cache.rs::eviction_reclaims_residency_but_holder_keeps_lease`、`oversized_block_is_not_resident_but_keeps_pixels_and_lease` | 已覆盖 |
| T13 | 迟到/未应答/错归属帧回执 | `frame_ack.test.js`（迟到成功、未应答不早退、ack 失败上报、拒绝路径归还）；`frame_accounting.rs`（lease held until ack、rehold releases previous） | service+JS 已覆盖；进程级隔离/恢复待真机 |
| T13 | 冻结批项取消/失败、发布前取消账本回收 | `exit_export_injection.rs`（494–539 行：无成片、帧/编码/槽位归零、无临时文件）；`implementation/18` 冻结票换源反例 | 已覆盖 |
| T13 | 大图同口径对照 | `implementation/17` T01 基线（几何解析口径） | 已覆盖（几何口径）；运行时读写字节待 T10 正式入口 |

## 剩余边界（不冒充通过）

- 真 RAW 轨迹（`c13_lut_usage_trace.rs` 两条 `#[ignore]`）已本机实跑 2/2：develop_key 在强度手势前后不变、`cache.misses_delta=0`、LUT 展开驻留 125 B、重开保留零强度。证据 `artifacts/c31-verification/t12/raw_lut_trace.json`（本机不入库）。此前"需真机+私有样片"判断有误，已更正。
- 帧进程级隔离/恢复仍需真 GUI 观察旧进程退出（AX 授权可用，`osascript` 权限 -10004 不代表 AX 不可用）。
- T10 正式入口块路径（写出的分带/整图未改）为独立高风险段，见 `implementation/18`。
- T16 规范合并归档须等 T01–T15 全完成；前置层级整理（移除 C30 遗留 `## ADDED Requirements` 等）留待最终归档段一并做，避免提前改动引发返工。
- 不代签 C23/C32/C24。

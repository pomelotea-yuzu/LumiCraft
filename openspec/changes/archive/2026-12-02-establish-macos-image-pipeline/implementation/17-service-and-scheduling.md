# 17 · 第 5 节：普通 Rust 服务、调度与资源（5.1–5.6）

日期：2026-12-02。状态：**6 项任务已实施并有可跑单测**；V14–V17、V21–V22 的正式结论仍由 7.x 填。
落点：新 crate [`lumicraft-service`](../../../../../crates/lumicraft-service/src/lib.rs) 与
[`io::working_with_axes`](../../../../../crates/lumicraft-io/src/decode.rs)。

## 1. 一个偏离及理由

设计稿 §1 把"普通 Rust 服务"放在 `apps/desktop`，但那个 crate 链着 Tauri 且 Linux 门禁跳过它。
若把 5.x 放进去，调度逻辑的可移植 CI 覆盖会消失，也会把"服务不依赖 Tauri 类型"从设计约束
降成口号。因此本切片把服务独立成 `crates/lumicraft-service`：依赖只有 `lumicraft-core` 与
`lumicraft-io`，**没有 Tauri、没有 Apple FFI、没有路径以外的平台 API**。6.x 的桌面壳只调用
它，不复制成像逻辑（`service_entry_does_not_depend_on_tauri_types` 锁住依赖边界）。

## 2. 交付面

| 模块 | 责任 | 关键类型 |
| --- | --- | --- |
| `lib.rs` | 会话、草稿→提交、渲染入口 | `EditorService` / `Session` / `OpenInfo` |
| `error.rs` | `stage + code` 稳定码的合并 | `ServiceError::stable_code` |
| `preview.rs` | 一在途一可替换待处理、五维栅栏 | `PreviewGate` / `PreviewTask` / `PreviewFrame` |
| `export.rs` | 全局单项、冻结快照、取消截止点 | `ExportGate` / `ExportSpec` / `ExportTask` |
| `cache.rs` | 工作图 LRU 与 hit/miss/evict | `WorkCache` / `CacheStats` |
| `budget.rs` | 分项上限、checked 估算、租约归还 | `ResourceBudget` / `BudgetLease` |
| `faults.rs` | 延迟／版本／预算／文件故障注入 | `FaultInjector`（默认全关） |

服务方法全部接 `&self`，状态锁只在取快照／改槽的短临界区里；渲染与编码不持状态锁。
因此导出在后台跑时，草稿、视口和取消仍能推进——这是 6.x 不卡 UI 的前提。

## 3. 逐项证据

| 任务 | 落地 | 测试（均在 `cargo test -p lumicraft-service`） |
| --- | --- | --- |
| 5.1 | `open` → `set_param` → `commit` → `request_preview` → `submit_export`；打开失败不改会话 | `open_preview_commit_export_closed_loop` |
| 5.2 | 一在途一待处理；源／视图／视口／编辑代次／序号五维栅栏；旧帧旧错误不可上画布；失败后恢复 | `one_in_flight_one_replacable_pending`、`stale_frames_and_errors_never_overwrite_the_canvas`、`old_token_cannot_displace_the_running_task`、`newer_intermediate_frame_is_accepted_within_latest_request`、`stale_viewport_and_edit_generation_are_refused` |
| 5.3 | 入场冻结快照；第二项 `Busy`；执行前 `reopen_and_verify`；改草稿／提交新快照不影响旧任务；失败／取消释放忙槽 | `export_freezes_committed_snapshot_and_rejects_second`、`export_reverifies_source_before_execution`、`cancel_before_publish_removes_temp_and_late_cancel_is_too_late` |
| 5.4 | 键 = `imaging_id()`（含源内容、四个版本标记、三个稳定 key）；命中不复制像素；LRU 驱逐；主动驱逐后像素等价；版本切换换身份 | `keys_are_opaque_and_hits_do_not_reallocate`、`eviction_reclaims_bytes_and_keeps_pixels_available`、`oversized_entry_is_skipped_not_degraded`、`cache_hit_eviction_and_version_override` |
| 5.5 | 源／工作图／预览帧／IPC／编码／导出槽分项预算；分配前 checked 估算；租约在成功与失败路径同样归还；拒绝计数可查 | `leases_return_on_success_and_failure_paths`、`work_estimate_rejects_overflow_before_allocation`、`export_slot_is_a_separate_limit`、`tight_budget_fails_before_allocation_then_recovers` |
| 5.6 | 四个延迟点、源解释版本切换、预算覆盖、io 文件故障；默认注入器完全惰性 | `default_injector_is_inert`、`delay_only_fires_at_the_named_point`、`file_faults_leave_no_output_and_next_task_succeeds`、`cancel_before_publish_removes_temp_and_late_cancel_is_too_late` |

24 条服务测试 + io/core 既有测试全部通过；`./scripts/check.sh` 全绿（fmt、clippy `-D warnings`、
test、洁净度）。计数：191 通过 / 0 失败 / 21 ignored（ignored 仍需本机样片或夹具，归 7.x）。

## 4. 必须记住的口径

1. **没有第二条曝光分流。** 3.5 的 `ExposurePlan::compile` 仍决定曝光落在哪一层；新增的
   `working_with_axes` 只是在同一次显影里把 RAW 两轴与已决定的 EV 一起交后端，否则为了加白平衡
   再显影一次就是双调。普通图带非零 RAW 轴会被拒，不静默忽略。
2. **缓存键不含目标几何。** 工作图只由 `imaging_id` 决定；区域、尺寸、DPR 属于 `RenderTarget`。
   本切片**不做计划输出缓存**，所以没有第二套需要区分取样规则与色彩的键。
3. **缓存不豁免重验。** 导出先 `reopen_and_verify` 再考虑缓存；源变化报
   `io.identity.source_changed`，也不会发布成片。
4. **取消截止点仍是 `hard_link` 成功。** 发布前取消清自己的临时文件；发布后迟到取消返回
   `TooLate`，成片保持。任务槽释放后仍记住最近成功发布的任务号，只为识别迟到取消。
5. **预算是进程内计数，不是 RSS 保证。** 预览帧／IPC 租约只覆盖执行期；帧交给 UI 之后的持有期
   由 6.x 的 IPC 层承担，不能把这张表当成整应用峰值承诺。平台解码器与 WebContent 的私有分配
   在 V22 单列观测。
6. **注入默认关闭。** `FaultInjector::none()` 是所有产品调用的默认值；文件故障直接复用 io
   的 `Faults`，重复记录终态仍由 `OutcomeJournal` 的类型保证拒绝。

## 5. 未做与交接边界

- 6.x 才把服务接进 Tauri 壳：原生文件选择、二进制视口帧、面板错误呈现、Release 观测都还没做。
- V16 的"改 RAW 白平衡"路径在本机解析真 NEF 后按同一键验证；本轮单测用普通图 +
  版本切换覆盖键行为，没有平台后端时不假称 RAW 已验。
- V15 的乱序返回、V17 的资源压力与 V21–V22 的 Release 采样要在桌面接线后按矩阵复跑；
  本节的 e2e 单测只证明服务状态机与调度契约，不等于这些验收已通过。

下一步：`6.1` 在桌面壳接最小原生文件选择与生产服务；`6.2` 绑二进制帧与接纳标识；`6.3` 加
Release 分段观测。之后 7.x 才正式填 `verification.md`。

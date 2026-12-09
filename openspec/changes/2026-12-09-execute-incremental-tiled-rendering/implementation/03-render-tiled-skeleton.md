# C31 · 实施摘要 03 · render_tiled 接线骨架（2026-12-09）

## 本段做了什么

- `EditorService` 新增 `block_cache: Mutex<BlockCache>`，驻留上限 `max_work_bytes/8`，与显影 `WorkCache` 分工、共用 `Work` 分项预算（D1）。
- 新增 `EditorService::render_tiled`（T05/T06 接线就绪）：
  - 范围：`Full`／`Region`（成片 O 格）逐块执行与复用；`Fit` 返回 `None` 回退整图（面积平均缩放不能简单按块拼接）。
  - 块键 `target_dependencies`：配方成像身份＋采样格＋构图相位＋块边界＋完整上下游依赖＋局部笔画签名，摘要只作索引。
  - 命中返回共享只读块（租约随最后持有者）；未命中用 `Region` 子计划 `execute_plan_with_stages` 执行并插入缓存；`input_footprint_for` 记足迹。
  - 取消：每块开始前观察，命中前也不绕过；返回 `ServiceError::Cancelled("tiles")`。
- core 新增 `plan_stroke_signature`：按选区/笔画顺序派生 Brush/Person/渐变足迹，增删擦除撤销换绑定都改变签名。
- `target_dependencies` 修正：上游改为完整规范依赖（不再只放短摘要），构图相位独立进键（C31-R06）。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| T05/T06 块执行与整图逐位相等（服务层） | `pass` | `tests.rs::c31_tiled_tests::tiled_full_matches_whole_and_warm_hits`、`tiled_region_matches_whole_window` |
| T05 暖态命中/首次写入 | `pass` | 同上：`stats.inserts>0`、`stats2.hits>=stats1.inserts` |
| T06 Fit 保守回退 | `pass` | `fit_target_falls_back_to_none` |
| T09 取消在块边界生效 | `pass`（骨架层） | `cancel_before_tiles_returns_cancelled` |

门禁：`cargo fmt`、`cargo clippy --workspace --all-targets -D warnings`、`./scripts/check.sh` = `all gates: ok`。

## 关键边界与在途

- **未接正式路径**：`render_tiled` 只有测试消费者，未接到 `render`／`execute_preview`／冻结出片。T02–T06 不勾选，C31-01～04 不据此判定。
- **不能半成品接入**：把 `render_tiled` 直接接到冻结出片会让缓存绕过原片重验（C31-R06）；必须先连同 T07 租约移交、T08 分配前预算、T09 取消贯穿格式适配、T10 正式入口、T11 资源计费，并在冻结 A/B 预热反例下验证，才能接。
- T01 旧路径基准未采；C31-03 结构收益、C31-01 重算统计需接入后对照基准判定。
- 保持像素语义、不改参数 key／色域／顺序／存档；不代签 C23／C32／C24。

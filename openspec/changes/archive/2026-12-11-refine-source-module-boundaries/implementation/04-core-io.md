# T04 · Core/I/O 批

## 结果

- `plan.rs`：目标无关 `ImageRecipe` 的完整实现迁到 `plan/recipe.rs`，有目标 `RenderPlan` 的编译/解析迁到 `plan/target.rs`；类型定义、私有字段、`ImagingConfig` 旧名与 crate 根公开路径留在所有者侧，配方仍只解释一次。
- `exec.rs`：亮度、色度缩放、域内判定与纯邻域取样下沉到 `exec/sampling.rs`；坐标回投、alpha 合成与分带累加仍留在执行段，求值顺序未调。
- `neighborhood.rs` 与 `decode.rs`：同文件 `#[cfg(test)] mod tests` 分别原样迁到 `neighborhood/tests.rs`、`decode/tests.rs`，保留 `rotate` 等 test-only 独立参考、私有依赖与完整用例名。

## 判据与证据

- SC-03（同构建独立参考）：C30/C31/C17 等像素与计划回归在最终全门禁统一复跑，`cargo test --workspace` 全绿；详细结果见 T06。
- 身份与求值：未改 `imaging_id`/`plan_id` 的生成输入、错误先后、`from_recipe` 的单次配方解释与 `exec` 的取样/累加顺序。跨 Release 的独立读回在 T06 单独记录。
- 测试发现：模块拆分前后 libtest 全名逐项对照，只有 `frame_lease_rehold_*` 一个 purposeful 改名（服务批），Core/I/O 无增删；见 T05。

## 边界

- 没有把计划足迹当作执行取证；块读/求值证据仍由既有 C31 测试与 T05 的实际 example 输出承担。

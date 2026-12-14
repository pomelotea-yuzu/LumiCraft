# C33 · 实施索引与状态

> 实时状态，不替代 `tasks.md` 勾选或 `openspec/specs/` 验收。只写已取证部分；未测、受阻照实记。
> 提案已双审定稿（技术／产品两路复核均同意）。

## 结论先行：前置、Metal 核、默认路径与出片/预览/预算/生命周期机制均已取证；仅余 T12 共采、T03 发布形态与 T08/T11 的收口证据

C33 提案把 T03 起的正式实现绑定在 **C23-01／T04 工程交接**上；该交接已于 2026-12-13 晚完成（[门槛表 v1.1](../2026-12-13-validate-real-workload-performance/implementation/05-threshold-table.md)、[阶段 A 交接](../2026-12-13-validate-real-workload-performance/implementation/07-phase-a-handoff.md)），T03 闸门条件满足。R03／R05 维持既有裁决（共享放置暂不处理、冻结现行解释）。三轮实施已实现：平台无关窄接口 + 同语义 Metal 核 + 随包适配层 + 真机同目标对照、默认后端安装、GPU 工作窗预算、出片/预览统一生产者、票据回执与错误分类；2026-12-14 第三轮修复冻结 Fit2048 未接共享生产者的真缺陷，并补齐限长边 JPEG 发布读回、形变限长边与 Region 共同分派证据（[03](03-metal-core-and-conformance.md#4d-t06-限长边缺口修复与出片预览补证2026-12-14-第三轮)）。本机为 Apple M5 Pro、Metal compute 全链路可用；因只有 CommandLineTools，shader 采用内嵌源码运行期编译而非构建时 metallib（[偏差登记](03-metal-core-and-conformance.md#3-环境偏差如实登记与-d1-的字面要求不同)）。**未签 C33-01／02／03、不代签 C23／C24**：正式共采（T12）仍 blocked。

## 任务状态（截至 2026-12-14）

| 任务 | 状态 | 说明 |
| --- | --- | --- |
| T01 核对前置与可用材料 | **完成** | 交接完整性、缺项与停点、A／B 与混合项目可重放性、工时与占机重估见 [01](01-prereq-audit.md)。 |
| T02 冻结 CPU 参考与最小夹具 | **完成（CPU 参照侧）** | 叶算子整图参照 + 非对称跨块夹具 + 语义／放置停点登记，见 [02](02-cpu-reference-and-gaps.md)；3/3 定向测试绿。R03 放置缺口按裁决登记为已知边界（组合验收 untested，不在 Metal 内核补第二套放置）。 |
| T03 接窄执行接口及随包资源 | **完成** | 窄接口、随包 shader、macOS 适配层、生产注入与默认安装已取证；完整 Xcode 27.2 + Metal Toolchain 下构建期预编译 `.metallib` 与 `newLibraryWithData` 装载分支已实现并真机验证（身份 `mlib6841`）；无工具链环境保留源码形态（`src6310`，[4e](03-metal-core-and-conformance.md#4e-t03-metallib-发布形态t08-执行回执与-t11-受控生命周期2026-12-14-第四轮)）。 |
| T04 同语义 Metal 核 | **完成** | 真机对照 5/5：线性 1.8e-7、量化逐点一致、语义锚与合法旁路通过；无半精度/降采样/提前量化。 |
| T05 有界工作窗、准入与持有 | **完成** | 峰值上界公式（checked）、先租后分配、最后持有者退租、硬超限零占用与临时争用恢复 4/4。 |
| T06 出片共享生产者 | **完成** | 原尺寸与限长边均接统一生产者；限长边 JPEG 冻结→发布→独立读回、形变限长边不落旧快路（第三轮修复 `execute_frozen` Fit2048 分支并补证 4/4）。 |
| T07 预览同一生产者 | **完成** | Fit（c21 冷开链 2/2）、形变 Fit 与 Region 未命中均经共同分派（`c33_lens_export` 2 例）；compare 侧经 `self.render → render_with` 同一分支接线。 |
| T08 票据回执 | **部分（不勾）** | 块键绑定 `lens-exec:<身份>`、配方身份恒定、默认入口真实装载执行已取证；`lens-exec` 执行回执（route/target/输出尺寸/真实后端）经门控诊断 `c33LensExec` 导出（`c33_lens_receipt` 1/1）；"至少一条既有计分腿"回执随 T12 共采回填。 |
| T09 取消/失败重取 | **完成（机制）** | 取消经画布/冻结出片阶段传至生产者；后端错误稳定码映射；暂态命令失败/争用可重试、硬配置错不可重试。受控时序回归属 T11。 |
| T10 对照与两档工作单元 | **完成** | 真机 5/5 + 生产者 5/5：线性/量化、语义锚、旁路、halo 失效、两档重拼与核心/前缀/上传计数；A 的正式 PNG 留 T12。 |
| T11 受控生命周期回归 | **完成** | `c33_lifecycle_tests` 3/3：完成后取消不发布且恢复、散景命令失败可见可重试且前项不变、比较渲染中会话作废拒交零 ACK 残留（同时修复 `hold_lease` 先于交付再核的缺陷）。 |
| T12 正式候选与 C23 共采 | **进行中** | 正式候选已构建（bin `d274e065…`，metallib `mlib7001`）；**A 原尺寸 24MP 三轮达标**（15.0 s/轮、maxdiff=188，判据 ≤431.9 s，提速 12.6–28.8×）；Fit/100% 手势组已目击 Fit 5/5 与 100% 首帧 1.7 s 无隔离，完整十轮因驱动脚本静默退出尚未落表；混合串未跑。进展与卡点见 [04](04-t12-joint-measurement.md)。 |
| T13 最终门禁及受影响回归 | **部分（不勾）** | 本轮已跑全量 `./scripts/check.sh` `all gates: ok`；终局复核留待 T12 后。 |
| T14 交付证据与回接 C23 | **未开始** | 依赖 T12 共采结果。 |

## 三项处置决定（2026-12-13，用户授权由实施方裁量）

用户就三个开闸前置回复「你决定」，按红线（未测不冒充通过、不代签、不以放宽边界冒充通过）作如下决定，供后续会话遵循：

1. **C23 闸门 → 曾在 T01／T02 停住，不开 T03。**（2026-12-13 晚更新：C23 T04 已交出[门槛表 v1.1](../2026-12-13-validate-real-workload-performance/implementation/05-threshold-table.md) 与可重放轮，闸门条件满足；T03 仍须实施授权。）当时依据：门槛表 v0.1 未签，由本 change 单方豁免等于用不达标证据冒充验收。
2. **R03 放置缺口 → 暂不处理，登记为已知边界。** 不在 Metal 内核里做第二套放置，不擅自扩大 C33 范围补 C19 共享接缝。C33 组合验收（含非中性照片层）保持 untested，仅冻结不含该缺口的 CPU 参照。需补时另立授权。
3. **R05 语义口径 → 先不定，冻结现行解释作参照。** CPU 参照按现行实现冻结（盘偏移距离、中性引导），不回退到 C21-03、不推进算子版本——后者属改已发布语义，会影响旧档与 C23 像素参照，须专项授权。差异在交接里明说，不靠 CPU／Metal 相等补签。

## 开闸前置与裁决状态（诚实登记）

1. **C23-01／T04 工程交接（已满足，保留记录）**。C23 T04 已于 2026-12-13 晚交出门槛表 v1.1 与[阶段 A 交接](../2026-12-13-validate-real-workload-performance/implementation/07-phase-a-handoff.md)：冷开、EV 四格、24MP 三轮、散景 Fit p95、RSS、混合串均已锁；C23-01 按 D4 不签过仅因散景 **100%** 在 CPU 上帧期限隔离不可得，该行已明确列为 C33 Metal 必验路径。T03+ 只剩 R03／R05 裁决与实施授权。

2. **R03 · 共享照片放置缺口归属未定（组合验收停点）**。代码实证：`compose_stack_on_o_band` 的照片分支按同下标读 `photo_frame[index*4..]`，`layer.transform` 只作用于 `Image` 层（`composition.rs:825-848`）；即存档的非中性照片位移／缩放未被兑现。CPU 与 Metal 用同一段合成会「同错而像素相等」，不能签 C33-01 的绝对放置锚。需要所有者决定：由谁、在哪个 change 补这条 C19 共享接缝（提案要求窄修、不在 GPU 内另做放置）。

3. **R05 · 散景语义合同与现行实现不一致（移植停点）**。两处已在代码实证的差异见 [02](02-cpu-reference-and-gaps.md)：近侧遮挡距离现行用盘偏移 `ox.hypot(oy)`（`lens_blur.rs:513`），C21 设计写子 tap 中心距；引导亮度现行取中性 `Y_s=0.5`（`exec.rs:668`），C21 D3 要求分析实际显影前缀的 SDR 线性亮度。是否把已交付解释定为合同、还是要按 C21-03 修订并推进算子版本，需所有者裁决；不得静默换公式或接受 CPU／Metal 同错。

## 已取得的证据

- 冻结 CPU 参照：`crates/lumicraft-core/tests/c33_cpu_reference.rs`，定向 `cargo test -p lumicraft-core --test c33_cpu_reference` **3/3**（叶算子参照与现行正式路径逐位一致、核锚、近侧遮挡生效）；`cargo clippy -p lumicraft-core --test c33_cpu_reference -- -D warnings` 净。
- 平台无关窄接口：`crates/lumicraft-core/src/lens_exec.rs`，`cargo test -p lumicraft-core --lib lens_exec` **3/3**（默认走 CPU 逐位一致、线程级注入路由与恢复、形状不符显式失败）。
- 真机 CPU↔Metal 同目标对照：`crates/lumicraft-service/tests/c33_metal_conformance.rs`，**5/5**（设备真实装载、线性 1.8e-7、量化逐点一致、语义锚、边界旁路）。
- 默认后端（独立进程）：`c33_default_backend.rs` **1/1**（required 置位、真实身份装载、正式入口执行同目标）；`c33_backend_required.rs` **1/1**（无后端不静默回退）。
- GPU 工作窗预算：`c33_gpu_budget.rs` **4/4**（公式 checked、租约归零、硬超限零占用、争用恢复）。
- 出片/预览统一生产者：`c33_lens_producer.rs` **5/5**（produce 1/裁行 N/重算 0、两档工作单元、halo 失效、拼接逐点一致）；`c33_lens_export.rs` **4/4**（限长边 JPEG 冻结→发布→独立读回、形变限长边冻结与预览不落旧快路、Region 未命中共同分派）。
- 票据回执：`c33_ticket_receipt.rs` **2/2**（执行身份进块键、不进配方）。
- 回归：`fix03_export_exec` 2/2、`c11_export_workflow` 10/10、`c19_compositing` 3/3、C21 五组 19/19；全量门禁 `./scripts/check.sh` **all gates: ok**（fmt + clippy -D warnings + Rust test + 217 node tests + 洁净度）。
- 前置核对、素材清单、代码接缝证据：见 [01](01-prereq-audit.md)、[02](02-cpu-reference-and-gaps.md)；实现与环境偏差见 [03](03-metal-core-and-conformance.md)。

## 尚未授权／未做

- T12 正式候选与 C23 共采 blocked（洁净 Release `.app`、C23 锁表、占机、24MP 样片、完整 Xcode/metallib）；本机只做源码级候选与前置同目标对照，不跑共采、不冒充性能通过。
- T08 计分腿真实装载回执、T11 受控错开时序夹具、T03 构建期 `.metallib` 发布形态：见 [03 §4d 未闭合](03-metal-core-and-conformance.md#4d-t06-限长边缺口修复与出片预览补证2026-12-14-第三轮)。
- shader 为内嵌源码运行期编译，未做 library/pipeline 缓存；首次编译开销未纳入性能口径。
- R03 组合验收 halt（含非中性照片层的组合像素对照 untested）；R05 维持现行语义解释，不以 CPU／Metal 同错补签。
- 不签 C33-01／02／03，不代签 C23／C24。

## 产物与落点

- 本目录只记状态、判据、结论与证据路径。
- 生成的成片／日志进 `artifacts/c33-verification/`（本轮尚无）。
- 真实输入沿用 `datasets/proto-photos/`、`datasets/person-samples/`，不复制进本目录。
- 门禁：`./scripts/check.sh`（本轮已跑全量 `all gates: ok`；T13 终局复核留待 T12 后）。

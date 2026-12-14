# C33 · 实施索引与状态

> 实时状态，不替代 `tasks.md` 勾选或 `openspec/specs/` 验收。只写已取证部分；未测、受阻照实记。
> 提案已双审定稿（技术／产品两路复核均同意）。

## 结论先行：T01／T02 前置 + 一个可本机闭环的 Metal 核核心切片已取证

C33 提案把 T03 起的正式实现绑定在 **C23-01／T04 工程交接**上；该交接已于 2026-12-13 晚完成（[门槛表 v1.1](../2026-12-13-validate-real-workload-performance/implementation/05-threshold-table.md)、[阶段 A 交接](../2026-12-13-validate-real-workload-performance/implementation/07-phase-a-handoff.md)），T03 闸门条件满足。R03／R05 维持既有裁决（共享放置暂不处理、冻结现行解释）。本轮在"完成未完成任务"授权下，实现并验证了**可在本机闭环的核心切片**（见[03](03-metal-core-and-conformance.md)）：平台无关窄接口 + 同语义 Metal 核 + 随包适配层 + 真机 CPU↔Metal 同目标对照（量化层逐点一致、线性 1.8e-7）。本机为 Apple M5 Pro、Metal compute 全链路可用；因只有 CommandLineTools，shader 采用内嵌源码运行期编译而非构建时 metallib（[偏差登记](03-metal-core-and-conformance.md#3-环境偏差如实登记与-d1-的字面要求不同)）。**尚未接入正式默认路径**：未安装 Metal 后端、未做预算/生命周期/共采/GUI，不签 C33-01／02／03、不代签 C23／C24。

## 任务状态（截至 2026-12-13）

| 任务 | 状态 | 说明 |
| --- | --- | --- |
| T01 核对前置与可用材料 | **完成（静态核对）** | 交接完整性、缺项与停点、A／B 与混合项目可重放性、工时与占机重估见 [01](01-prereq-audit.md)。 |
| T02 冻结 CPU 参考与最小夹具 | **完成（CPU 参照侧）** | 叶算子整图参照 + 非对称跨块夹具 + 语义／放置停点登记，见 [02](02-cpu-reference-and-gaps.md)；3/3 定向测试绿。T02 的「共享放置确认归属」部分**未闭合**（R03，需用户裁决）。 |
| T03～T14 正式实现与验收 | **部分未勾选**（见 03） | C23 T04 交接已满足；R03/R05 维持裁决。T03（窄接口+随包资源）、T04（同语义 Metal 核）、T10 同目标对照的核心切片已取证；正式分派/预算/生命周期/共采（T05～T09、T11～T14）未做。`tasks.md` 不勾未闭合项。 |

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
- 真机 CPU↔Metal 同目标对照：`crates/lumicraft-service/tests/c33_metal_conformance.rs`，`cargo test -p lumicraft-service --test c33_metal_conformance` **5/5**（设备真实装载、线性 1.8e-7、量化逐点一致、语义锚、边界旁路）。
- 全量门禁：`./scripts/check.sh` **all gates: ok**（fmt + clippy -D warnings + Rust test + 217 node tests + 洁净度）。
- 前置核对、素材清单、代码接缝证据：见 [01](01-prereq-audit.md)、[02](02-cpu-reference-and-gaps.md)；本轮实现与环境偏差见 [03](03-metal-core-and-conformance.md)。

## 尚未授权／未做

- 未在桌面服务初始化安装 Metal 后端，正式 app 仍走 CPU 参照；未接正式出片/预览分派（T06/T07）。
- 未做预算/生命周期（T05/T09）、票据回执（T08）、C23 共采（T12）、GUI、R03 共享放置接缝。
- shader 为内嵌源码运行期编译（本机无 `metal`/`metallib`），未构建时产出 `.metallib`，未做 library/pipeline 缓存。
- 未改 `tasks.md` 勾选：只在本索引与 [03](03-metal-core-and-conformance.md) 记取证切片；T01/T02 的放置确认（R03）未闭合前不勾，T03+ 一律不勾。不签 C33-01／02／03，不代签 C23／C24。

## 产物与落点

- 本目录只记状态、判据、结论与证据路径。
- 生成的成片／日志进 `artifacts/c33-verification/`（本轮尚无）。
- 真实输入沿用 `datasets/proto-photos/`、`datasets/person-samples/`，不复制进本目录。
- 门禁：`./scripts/check.sh`（本轮只跑定向测试与 clippy，全量门禁留待 T13 授权时一次跑）。

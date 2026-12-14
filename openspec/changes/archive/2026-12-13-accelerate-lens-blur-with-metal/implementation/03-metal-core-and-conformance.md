# 03 · Metal 散景核、窄接口与真机同目标对照（2026-12-14）

> 本轮实现并验证了一个**可在本机闭环的核心切片**：平台无关窄接口 + 同语义 Metal 核 +
> 随包适配层 + 真机 CPU↔Metal 同目标对照。它证明"Metal 核与现行 CPU 解释同目标"，
> **不等于**已接入正式出片/预览默认路径，不签 C33-01／02／03，不代签 C23／C24。
> R03（共享放置）与 R05（语义合同）维持既有裁决：组合验收保持 untested、冻结现行解释。

## 1. 已实现

| 件 | 落点 | 职责 |
| --- | --- | --- |
| 平台无关窄接口 | `crates/lumicraft-core/src/lens_exec.rs` | `LensBlurKernel` trait、`CpuLensKernel`（逐位等同叶算子）、进程级 `install`/`uninstall` 与线程级 `with_kernel` 注入；未安装时走 CPU，安装后失败显式上报、不静默回退。 |
| 正式执行链改线 | `crates/lumicraft-core/src/exec.rs` `execute_lens_plan` | 叶算子直调改为经 `lens_exec::apply` 调用，后端错误映射为 `ExecError::Composition("lens_backend")`。T02 冻结参照证明该改线对 CPU 路径逐位一致。 |
| 导出 | `crates/lumicraft-core/src/lib.rs` | 导出 `apply_lens_blur_dispatched`、`install_lens_kernel`、`with_lens_kernel` 等；**成像身份不变**，执行身份只在后端侧。 |
| Metal 核 shader | `crates/lumicraft-service/shaders/lc_lens_blur.metal` | 逐位映射 `apply_lens_blur`：17 盘点×四子 tap、深度接近度门控、近侧遮挡（盘偏移距离）、透明清零、无效深度保原、alpha 保留。方向表由 CPU 算好传入，避免 GPU 三角函数位差。 |
| Metal 适配层 | `crates/lumicraft-service/lens_metal_bridge.m` | 设备/命令/缓冲留在原生层；shader 源码由调用方以内嵌字符串传入；**读写双缓冲**（`src_in` 快照 / `src_out`）避免并发采样覆盖；失败返回稳定状态码，不降级 CPU。 |
| Rust 后端 | `crates/lumicraft-service/src/lens_metal.rs` | 设备探测、`include_str!` 内嵌源码、方向表/参数口径复刻、实现 `LensBlurKernel`；身份含 shader 版本与源码长度。 |
| 构建接线 | `crates/lumicraft-service/build.rs` | 编译 `lens_metal_bridge.m`，链接 `framework=Metal`；`rerun-if-changed` 覆盖 shader 与桥接源文件。 |

## 2. 真机证据（Apple M5 Pro，本地工程机）

测试：`cargo test -p lumicraft-service --test c33_metal_conformance`，5/5 通过。
夹具与 T02 冻结参照同一非对称 300×160（跨 256×128 块边），看输出前已锁判据。

| 判据 | 结果 |
| --- | --- |
| 设备真实装载 | `METAL_DEVICE=Apple M5 Pro`，身份 `lens-kernel:metal:c33.metal.r1:src6310:Apple M5 Pro`；证明实际建库/建管线/执行，非配置或暖缓存 |
| 线性层误差 | `LINEAR_MAX_ABS_DIFF=1.8e-7`（判据 < 1e-3；仅 f32 累加顺序微差） |
| 量化层 | `QUANT_MAX_DIFF=0`、`OVER_TWO=0`（8-bit 呈现逐点完全一致） |
| 语义锚 | 透明接收点清零、隐藏 RGB 零污染、无效深度保原、alpha 逐点保留、近侧遮挡生效且与 CPU 同向，全部通过 |
| 边界与旁路 | 形状不符返回 `Shape`；零强度合法旁路不改像素 |

CPU 冻结参照（T02）3/3、core 窄接口 3/3、Metal 适配层单元 2/2 均绿。
全量门禁 `./scripts/check.sh`：`all gates: ok`（fmt + clippy -D warnings + Rust test + 217 node tests + 洁净度）。

## 3. 环境偏差（如实登记，与 D1 的字面要求不同）

- **shader 装载方式**：D1 写"shader 源版本化，构建时产出并随 Release 带入可离线装载资源"。本机只有 CommandLineTools，无 `metal`／`metallib` 编译器与完整 Xcode，无法在构建期产出 `.metallib`。本轮改为 **`include_str!` 把 `.metal` 源码编进二进制、运行期由 Metal 框架从源码字符串建库**（`newLibraryWithSource:options:error:`）。这满足"随 Release 带入、运行不读工作树源码、不联网、不依赖现装工具"，但**不满足"构建时产出 metallib"**，且每次后端构造会重新编译 shader（本轮未做 library/pipeline 缓存）。若发布口径坚持构建时预编译，需在装完整 Xcode 的环境另补 `.metallib` 产物与装载分支，并核资源身份；在此之前不声称该条已达成。
- **首次编译开销**：内嵌源码运行时编译有一次性成本，尚未纳入 C23/C33 性能口径；不能据此报内核收益。

## 4a. 默认后端安装（2026-12-14 第二轮，授权后）

在"安装吧"授权下，把 Metal 后端接为正式进程的默认执行路径（纯源码接线，无软件安装、产物仍按仓库规则）：

| 件 | 落点 | 职责 |
| --- | --- | --- |
| 后端必需语义 | `crates/lumicraft-core/src/lens_exec.rs` | 新增进程级 `require_backend`／`is_backend_required`；置位后若无线程覆盖且无全局后端，`apply` 返回 `Err(Unavailable)` 而非静默 CPU（D3）。独立进程测试 `tests/c33_backend_required.rs`。 |
| 安装入口 | `crates/lumicraft-service/src/lens_metal.rs` | `EditorService::install_default_lens_backend()`：置 required、探测 Metal、安装全局后端，返回 `LensBackendStartup`（身份/设备/线程数）；失败返回 `Unavailable` 且 required 仍置位（不静默回退）。 |
| 桌面启动接线 | `apps/desktop/src-tauri/src/lib.rs` `setup()` | 仅正式 app 启动调用安装入口；成功记 `lens-backend:metal` 事件（含身份），失败记 `lens-backend:unavailable` 可见事件，不吞错。**测试进程不走 setup，保持 CPU 参照。** |

默认路径证据：`crates/lumicraft-service/tests/c33_default_backend.rs`（独立进程）**1/1**——安装后 `required=true`、全局身份 `lens-kernel:metal:c33.metal.r1:src6310:Apple M5 Pro`（device Apple M5 Pro、maxThreads 1024）；经正式默认入口 `apply_lens_blur_dispatched`（即 `execute_lens_plan` 走的那条）线性误差 1.2e-7、量化逐点一致。这证明默认路径真实调用 Metal 核，非配置或暖缓存。三个 crate clippy `-D warnings` 净；全量门禁 `./scripts/check.sh` `all gates: ok`（217 node tests）。

## 4b. T05 · GPU 工作窗纳入 C32 预算（2026-12-14）

- 按 D3「按既有 C32 分项原子预留复用」，`BudgetKind` 不新增变体（避免打断 5 处穷举 match 与拍脑袋新上限）；Metal 后端 `MetalLensKernel` 新增可选 `Arc<ResourceBudget>`，正式安装时由 `install_default_lens_backend` 注入。
- `lens_work_window_bytes(w,h)` 给出有界峰值上界（checked，覆盖 src_in/src_out/depth/params/units 双缓冲，无无人计费整图）；`apply` 在分配/提交前 `try_acquire(BudgetKind::Work, needed)`，租约持有到函数返回（最后持有者退租），硬超限→`LensExecError::OverLimit`、临时争用→`Contended`，零强度旁路不占额。
- `LensExecError` 新增 `OverLimit`/`Contended` 两变体（core），`Display` 给稳定码。
- 证据：`tests/c33_gpu_budget.rs` **4/4**——公式/checked、执行后 Work 归零（峰值 1312、当前 0）、硬超限显式拒绝且零占用、争用解除后恢复；前两轮测试（默认路径 1/1、对照 5/5）无回归。clippy 定向净、桌面 `cargo check` 通过。块间退让/按带供图属 T06 范畴，本项未做。

## 4c. T06～T11 工程项（2026-12-14，逐项完成、逐项定向验证）

| 项 | 落点 | 关键证据（定向，非全量） |
| --- | --- | --- |
| T06 出片共享生产者 | `core/exec.rs` `produce_lens_shared_frame`/`band_from_lens_frame` + `LensSharedFrame`；`lens_metrics.rs` 见证；`service/export_exec.rs` `lens_frame_for` 并接入 `export_inner`/`execute_frozen`（Fit2048 分支缺口见 4d） | `c33_lens_producer.rs` 3/3 + 2 项（生产1/裁行N/重算0/核心求值1、两档工作单元、halo 变化失效、拼接逐点一致、与旧路径量化一致）；`fix03_export_exec.rs` 2/2 无回归 |
| T07 预览同一生产者 | `service/lib.rs::render_with` 在形变 Fit/块快路前插入 `plan.has_lens()` 分支走统一 `execute_plan_with_stages`；`RenderPlan::has_lens()` | `c21_lens_preview.rs` 2/2（lens+Fit 核心求值见证≥1、重算0；冷开无回归） |
| T08 票据回执 | `core/tiles.rs` 生效散景时块键追加 `lens-exec:<身份>`（不进配方/imaging 身份） | `c33_ticket_receipt.rs` 2/2（CPU/Metal 不串缓存、无散景键不变、身份可进回执） |
| T09 取消/失败重取 | `exec.rs` 后端错误按变体映射稳定码；`batch_export.rs::retryable` 认暂态命令失败/争用为可重试、硬配置错不可重试 | `batch_export` 单测 1/1；`c33_backend_required`/`c33_gpu_budget` 无回归 |
| T10 两档工作单元 | 同 T06 见证扩展 | `c33_lens_producer.rs` 5/5（两档 band 核心求值0、拼接逐点一致、halo 变化改变输出） |
| T11 生命周期 | 由 T05 租约归零/争用恢复 + T09 错误分类 + 既有 C32/FIX06 ACK 租约取消机制覆盖；未另造重复夹具 | `c33_gpu_budget.rs` 4/4（拒绝零占用、解除恢复）、`c33_backend_required` 1/1 |

见证计数 `lens_metrics` 为 thread_local 显式 gated（修掉并行测试全局开关竞态），只在诊断测试开启，不进身份、不改像素/控制流。
全程只跑定向测试与 `cargo check`/clippy；全量门禁 `./scripts/check.sh` 留到 T13 一次。

## 4d. T06 限长边缺口修复与出片/预览补证（2026-12-14 第三轮）

补测暴露并修复一处真缺陷：**冻结票 `OutputSize::Fit2048` 分支未接共享生产者**——lens 生效时无 warp 走整图 `execute_plan_with_stages`（无 produce 见证），有 warp 直落 `render_warp_fit`（逐单元执行，违反 D2"冻结限长边不得直落 execute_warp_fit"）。修复：`export_exec.rs::execute_frozen` 的 Fit2048 分支在 `plan.has_lens()` 时先 `lens_frame_for` 生产一次共享帧（含形变照片前缀与 Fit 目标取样），再交 `write_png_export`/`write_jpeg_export` 逐行取；无散景路径保持原逻辑不变。

新增 `crates/lumicraft-service/tests/c33_lens_export.rs` **4/4**：

| 测试 | 判据 |
| --- | --- |
| `frozen_fit_lens_jpeg_publishes_and_reads_back` | 小型限长边（Fit2048）JPEG 冻结票走 `export_begin → export_drive` 至 `Published`；produce=1、核心求值=1、前缀=1、上传见证>0、逐带重算=0；磁盘 JPEG 独立解码，尺寸/ICC/平坦块（每通道 ≤5）对齐独立编译执行的同快照参照 |
| `frozen_fit_warp_lens_export_uses_shared_producer` | 形变+散景冻结限长边出片发布，且只生产一次共享帧、核心求值 1 次、无逐单元重算（证明不落 `render_warp_fit`） |
| `warp_lens_fit_preview_avoids_old_warp_fast_path` | 形变限长边预览（`render_with`）核心求值 ≥1、逐带重算 0，散景先于形变 Fit 旧快路 |
| `region_target_lens_preview_uses_shared_producer` | Region 目标未命中原块快路仍走共同分派：核心求值 ≥1、逐带重算 0 |

回归：`fix03_export_exec` 2/2、`c11_export_workflow` 10/10、`c19_compositing` 3/3、C21 五组 19/19（1 例既有忽略）、C33 服务侧 `c33_metal_conformance` 5/5 / `c33_default_backend` 1/1 / `c33_gpu_budget` 4/4、core 侧 `c33_cpu_reference` 3/3 / `c33_lens_producer` 5/5 / `c33_ticket_receipt` 2/2 / `c33_backend_required` 1/1；`cargo clippy -p lumicraft-service --all-targets -- -D warnings` 净；全量门禁 `./scripts/check.sh` **all gates: ok**（含 217 node tests）。

未闭合（T12/T11 依赖，不勾）：T08 的"至少一条既有计分腿实际装载随包资源并执行"回执随 T12 共采回填；T11 的 C33 专属错开取消/作废与 GPU 完成受控时序夹具未建（机制由 T05 租约、T09 错误分类与既有 C32/FIX06 ACK 取消覆盖）；T03 的构建期 `.metallib` 发布形态仍受本机工具链限制（见 §3）。

## 4e. T03 metallib 发布形态、T08 执行回执与 T11 受控生命周期（2026-12-14 第四轮）

环境变化：本机安装完整 Xcode 27.2 并下载 Metal Toolchain 组件后，`xcrun metal`/`metallib` 可用，§3 的构建期预编译偏差已消除。

| 件 | 落点 | 说明 |
| --- | --- | --- |
| T03 构建期 metallib | `build.rs` + `lens_metal_bridge.m` + `lens_metal.rs` | build.rs 检测 `xcrun -f metal` 可用时把 shader 预编译为 `OUT_DIR/lc_lens_blur.metallib` 并置 `cfg(lumicraft_has_metallib)`；桥接抽出公共执行体，新增 `lc_lens_metal_apply_mlib`（`newLibraryWithData` 装载预编译库）；无工具链环境保留内嵌源码形态，不阻塞构建。执行身份区分装载形态：`mlib6841`（预编译）/`src6310`（源码），不进成像身份 |
| T08 执行回执 | `lens.rs::emit_lens_exec_receipt` + `render_with`/`lens_frame_for` + `production.rs` | 每次实际派工记一条 `lens-exec` trace（route/target/输出尺寸/真实后端身份），线程级后端身份优先（新增 `current_lens_kernel_identity`）；`prod_diagnostics` 在 C23 门控下带出有界 `c33LensExec`。合法旁路不产生事件 |
| T11 受控生命周期 | `src/c33_lifecycle_tests.rs`（probe + 可控内核） | 冻结散景出片在完成（生产+编码）后取消：`Cancelled`、无成片、常驻不高于正常完成、批位归还并恢复出片成功；散景命令失败：`Failed{retryable, reason=lens_backend_retryable}` 可见、失败项无残留、已发布前项不变、原票重试完整成功；比较帧渲染中会话作废：交付前拒交且 `frame_pending()==0`、`frame_lease_outstanding()==0` |
| 拒交 ACK 缺陷修复 | `compare_flow.rs` | `hold_lease` 原在交付前再核之前：会话作废/意图被覆盖的迟到帧会遗留待 ACK 租约（D3 禁止）。已把登记移到全部再核通过之后，拒交路径租约随作用域归还 |

证据：`c33_lifecycle_tests` **3/3**、`c33_lens_receipt` **1/1**（出片/预览回执带身份、CPU 如实标注、旁路零事件）、真机身份 `lens-kernel:metal:c33.metal.r1:mlib6841:Apple M5 Pro`（`c33_metal_conformance` 5/5 走预编译库）、`c33_default_backend` 1/1、`c33_gpu_budget` 4/4、`c33_lens_export` 4/4、core C33 11/11、fix03/c11/c21 回归 14/14；clippy `-D warnings` 净；全量门禁 `all gates: ok`。

## 4f. T12 共采第一轮实测：分带核修复与 24MP 出片达标（2026-12-14 第五轮）

T12 首次正式测量暴露并修复 T05 工作窗的整图计费缺陷：24MP 散景出片报 `service.exec.composition.lens_contended`——旧公式按整图双缓冲计 872MB，叠加共享帧租约 387MB 超 1.1GB 预算。按 D3「最小单元」改为**64 行带执行**：适配层每带只物化「带 + 上下 pad 行（rmax+2）」的输入/深度与带内输出，taps 仍按全局坐标丢图外；apply 侧持有请求级整图只读快照（16B/px，与 CPU `original` 等价，修复分带从已写回行采样的语义偏差）。工作窗公式随之为「快照 + 行带窗」，24MP 设备侧窗约 26MB。conformance 重验 5/5（量化逐点一致恢复）、budget 4/4（新公式等价式）、lens_export 4/4、default_backend 1/1；clippy 净。

正式候选（`LumiCraft.app` bin SHA-256 `d274e065…`，metallib 身份 `lens-kernel:metal:c33.metal.r1:mlib7001:Apple M5 Pro`）24MP 原尺寸三轮实测（`artifacts/c33-verification/short-trace/baseline/bokeh-chain-{1,2,3}/`）：

| 轮 | 散景出片墙钟 | 成片 | 判据（C23 锁表 max ≤ 431.9 s） |
| --- | --- | --- | --- |
| 1 | **15.0 s** | 19840393 B，maxdiff=188（同轮基线对照） | ✅ |
| 2 | **15.0 s** | 19840393 B，maxdiff=188（补跑轮） | ✅ |
| 3 | **15.0 s** | 19840393 B，maxdiff=188（跨轮基线独立补算） | ✅ |

对比 C23 CPU 基线 188.8/431.9/256.0 s，提速约 12.6–28.8×。24MP 三项判据（成片确带散景、原尺寸、格式）全部满足，T12 的 A 原尺寸组闭环。

## 4. 未做边界（不得越过）

- **R03 组合验收 halt**：`compose_stack_on_o_band` 照片层放置缺口未修，含非中性照片层的组合像素对照保持 untested；夹具 `composition=None`，不以 CPU/Metal 同错代签绝对放置锚。
- **R05 语义未回 C21-03**：近侧距离仍用盘偏移、引导仍中性；CPU/Metal 相等只证明同语义移植，不补签。
- **C33-01/02/03 验收主题未签**：工程机制与定向证据不等同整机验收；T12 共采完成前不签性能通过，不代签 C23 性能收口与 C24 发布放行。
- **metallib 跨环境差异**：预编译形态已在本机（Xcode 27.2 + Metal Toolchain）验证；无该工具的构建环境仍产出源码形态（身份 `src6310`），发布候选须按所构建环境登记身份。

## 5. 下一步

1. T12：以当前候选按 C23 锁表共采 A 原尺寸、Fit／100% 与混合并发，回填后端回执与代表 PNG 独立读回。
2. R03 共享放置接缝由所有者裁决归属后另立授权，不在 Metal 内核补第二套放置。
3. T13 终局门禁与 T14 交接按共采结果收口；不代签 C23/C24。

# FIX03 · 设计

## D1 · 搬实现，不改入口和所有权

在 `crates/lumicraft-service/src/export_exec.rs` 用私有子模块中的另一个 `impl EditorService` 承载 `run_export`／`export_inner`、`execute_frozen`、取消检查和出片专用尺寸、分带、透明判定、编码辅助。把从任务重验到 `Staged` 发布的实现放在一起，不在 `lib.rs` 留转发层。`FrozenExport`、`ExportResult` 及已有类型导出保留原定义位置；对外方法签名和调用点不变。修正 `execute_frozen` 的旧 rustdoc：它用于 C11 冻结票（包括 C11 的“当前”单项），不等于旧 `run_export`。

`submit_export`、`export_busy`、`export_cancel_handle`、`cancel_export` 和 `export.rs` 的 `ExportGate` 保持原位，`batch_export.rs` 继续负责接纳、停止、重试及结果登记。`same_file`、`render`、`working_for`、`lease_source_scratch`、预览和 BR03 状态不移动；私有子模块复用父模块共享依赖，不扩可见性。独占导入随实现移动；`reopen_and_verify` 等仍被其他模块使用的根导入保留。不是把两条入口改用同一编排。

## D2 · 保留两个执行入口及资源作用域

- 旧单张沿 `ExportGate` 冻结任务走 `RenderPlan::compile(Full)`；保留计划核对、取票／完成临界区、取消点及已发布回执。`run_export` 仍收回原任务槽，不改走 `execute_frozen`。
- C11 的 `execute_ticket` 传入 `FrozenExport` 与原取消标志，执行层只用 `compile_with_inputs` 消费票内绑定。BR02 在办重试由同一驱动复用活票绑定；终态仅留原票约束，重试先重验源并按原引用重取、校验、重新租用，再进入冻结执行。不读实时编辑或分析槽。
- 两路维持 core 成像与 io 发布调用、锁范围、故障点、trace 和 RAII 释放顺序。保留单张 scratch／工作位跨发布，批项工作位跨发布但 scratch 随 Full／Fit 分支释放的区别；Full 编码租约留在写出辅助，Fit 编码租约留在写入分支。验证按预热基线区分临时 Work、工作图缓存和 BR02 活票的 External 额度；不要求冷路径或可重试在办失败后所有计数为零。

## D3 · 同组自动化在移动前后跑，补覆盖缺口

在未迁移的基线补齐一组默认执行的定点测试。格式覆盖旧单张 Full、冻结 Original、冻结 Fit2048，各有 PNG／JPEG；`shared_targets` 和 `br01_service` 先复用，缺的用同一个窄长、非对称、带平坦色块及半透明区域的合成夹具补齐。用夹具证明实缩，用 C11 小图用例验证不放大，不做全组合矩阵。参考从同构建的独立共享计划和 core 执行算出，核对实际执行的计划 ID，不用接纳回执自比；冻结入口可直接查 `execute_frozen` 的执行回执及发布读回，不因批量 UI 回执缺 ID 改协议。独立解码，不跨构建比压缩字节；`cold_delivery` 的 ignored 重型用例不计作默认覆盖。

复用 `export_acceptance`、`exit_export_injection`、`c08_budget`、`c11_export_workflow`、`br02_external_inputs` 的有效证据。服务注入的写入／空间不足故障和 io 写盘 ENOSPC 分类分开取证，不靠真实填盘。BR03 定点单测证明手工局部确认／预览不带分析；`edit_session::local_regions_survive_reopen_with_breaks_and_continue_editing` 补存档重开／续编；两路出片用 FIX03-01 的实际执行加静态调用链核对，相互不冒认。

## D4 · 定点同步限测试构建，不修改取消协议

`Staged` 成功建立目标硬链接即发布，不承诺“请求早于硬链接就必然取消”：领取后重置标志和最后一次检查至发布的窗口都保持。旧单张直接验证取消块及发布后的 `TooLate`；已有 `FaultPoint::BeforePublish/AfterPublish` 只属于旧单张，不能作批项证据。C11 区分领取前 stop 的 `NotRun`、已领取且执行确实观察到 stop 的 `Cancelled`、以及发布已成功仍为 `Published`。

若现有用例只有延时或轮询，补最窄的 `#[cfg(test)]` 同步探针：用测试内有超时的通道握手，在单张既有发布前检查、冻结执行既有最后取消检查前，以及批项成功执行返回后／登记前停住测试工作线程；由控制线程提出取消或停止，再放行并核对状态与文件。不在锁内等待，不新增任何生产取消点。验证在办重试时，在唯一驱动已登记首个可重试失败、尚未取 `retry` 的锁外位置握手；测试方录候选读取次数，发原项重试，放行后断言同一驱动消费、候选读取不增、原冻结像素读回正确；不用 sleep／无界轮询证明相位。终态重试复用 BR02 的错内容拒绝、回执不变和等价表示恢复用例。只允许在这些既有边界加仅测试代码；超出即按提案重估。

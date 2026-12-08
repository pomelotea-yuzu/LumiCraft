# C13 · 本机效果配方：本地 LUT 风格 · 交接

日期：2026-12-08。状态：**T01–T17 全部完成，交付方 macOS Release 真 GUI 主路径通过**。
`C13-01～05` 有定向自动化与真 GUI 证据；全仓门禁 `./scripts/check.sh` 为 `all gates: ok`。
本 Change 不替代 C24 正式安装包放行，也不改判其它 Change 的未测状态。

## 交付内容

- 本机导入单个普通 `.cube`：有界流式解析、单位域单段 3D、规范 `f32` 表与 SHA-256 内容身份；等价文本复用、同名异表另立条目、非法输入分类拒绝。用户本机文件只复制到应用私有对象根，不入库、不随包、不写进产品资料。
- 档库 v3→v4 加 LUT 索引表，旧库先备份、单事务迁移；失联诊断与事务内等价重绑，失败不改指针。文档 schema 5 随实际文档派生，旧方案和修订保持。
- 单 LUT 算子在曲线后、颜色混合前共享执行：有限输入先验、域外整组旁路、sRGB 编解码与三线性查表、线性强度混合；查表/解码/混合各自验有限，失败经共享分派回传，不交付准确帧、不编码失败带、不发布成片。复合风格沿 C30 类型化接缝接入，缺附件即拒绝。
- 方案内至多一个 LUT 槽：意图/候选号/token 归属，末次强度优先，取消不写确认，应用走单图确认与自动保存；零强度保留选择但不绑定、不编步骤。预览、比较两侧、单张与批项出片都从票内冻结绑定编译；在办与终态重试只使用原票或核验等价输入。
- 按项同步与命名预设新增可单独选择的本地 LUT 原子项；v2 补丁只存引用与强度，未选保留（含失联合法槽），显式选中非零引用才验资源，失败拒绝整个目标不部分覆盖。
- 桌面风格面板新增本地 LUT 分区：导入、找选、强度、取消、应用、移除、重绑；只存引用不复制表。

## 证据

- 构建：Release 二进制与摘要 `artifacts/c13-verification/bin/BUILD.sha256`；`./scripts/check.sh` 全绿。
- 真 GUI：`artifacts/c13-verification/smoke-report.json` **16/16**；导入用户本机 64³ `.cube`、找选、试用、强度、取消、应用、重开、切方案、正式导出「当前图」独立读回非中性成片 `(3712,5568)`。
- 真 RAW 轨迹：`artifacts/c13-verification/t14-raw-trace.log` 2/2；显影键跨无槽/非零/手势/归零/重开恒定，手势额外显影 miss 为 0，交 C31。
- 定向：`core/tests/c13_local_lut_pixels.rs` 8/8；`service/tests/c13_local_lut.rs` 15/15 + 1 ignored（需用户提供本机表）；`c13_lut_presets_sync.rs` 3/3；`c13_lut_usage_trace.rs` 2/2 ignored；`c13_composite_witness.rs` 2/2；`c13_lut_retry_freeze.rs` 2/2；两方案 v3 升级与无依赖回归通过。
- 构建与夹具登记：`artifacts/c13-verification/README.md`。

## 支持边界

只承诺已完成并留证的路径：单一用户本机 `.cube` 导入、一个 LUT 槽的试用/确认/重开/移除/重绑、普通图与代表 RAW 的强度轨迹、按项同步与命名预设的 LUT 项、普通图真 GUI 主路径出片。复合风格有类型化接入见证但不交付风格 UI；更多表格式、真供应者、桌面重试按钮、跨构建大规模像素矩阵与正式安装包放行不因此 Change 改判。

## 实现期修复

- LUT 库多持 `Arc<Archive>` 导致关库拿不到工作区锁；close 时先释放。
- 索引 `location` 缺 `local-luts/` 前缀导致对象全被判失联。
- v2 预设读档只认 v1 信封被误判损坏；现接受 v1/v2 并核对信封一致。
- 准备缓存让失联对象在新接纳边界被误判仍可用；接纳路径改强制核验，强度手势复用缓存。
- 存档写入把行 `document_schema` 固定为 4，v5 文档重开损坏；读档也不认 schema 5；现按实际文档派生并接受 LUT schema。
- `prepare_variant` 用裸计划编译，带 LUT 槽在打开/切换/另存准备时漏绑；现按确认文档准备绑定，失联在准备阶段拒绝。

## 接手点

- 规范已并入 [local-lut-style](../../specs/local-lut-style/spec.md) 与 [sync-and-presets](../../specs/sync-and-presets/spec.md)。
- 强度手势与接纳边界分别走 `prepare`/`prepare_verified`，不要合并；失联必须在接纳边界检出。
- 复合风格 UI 属后续 Change；`composite_test.rs` 只作类型化提交见证，产品路径不装配它。

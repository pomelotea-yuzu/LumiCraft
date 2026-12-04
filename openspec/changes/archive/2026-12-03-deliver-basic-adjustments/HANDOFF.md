# C05 交接（归档，2026-12-04）

`2026-12-03-deliver-basic-adjustments` 归档。恢复后续工作（C06+）先读本文件与
`openspec/specs/basic-adjustments/spec.md` 的证据状态注记。

## 1. 交付了什么

- 十四项全局基础调整（key、范围、步长、适用性集中在 `lumicraft-core`），三只圆盘与滑块同规格联动；
- 共享成像计划：普通图白平衡走规范化后颜色步骤、RAW 三轴走显影；`imaging_id`／`develop_key`／`plan_id` 三层身份；
- 三个质感步骤（纹理/清晰度/去雾，源块 256×128 + halo 46）、Work 租约与分带输出、
  `PreviewFrame`/`IpcCopy` 边界记账、视口先发布后收票的预览门禁、导出接纳与执行冻结；
- 存档：engine 0.2.0、旧档迁移与封档、真实 C04 旧档像素等价（含 alpha 逐字节）。

## 2. 证据状态（如实）

- **全过**：T01–T32、T35 的服务层自动化 + 门禁；真 GUI 在 T20–T29 期间完成的首盘手势、
  对比离页、输入撤销、像素对照、重启/切图恢复与逐字节一致。
- **untested（2026-12-04 用户决定砍掉 GUI 层全量取证）**：
  - T33／B11 性能协议（GUI 探针协议，无服务层同口径替代）；
  - T34／B12 首盘 A/B 与 L02 初次使用项（需真实操作者）；
  - T31 的部分 GUI 判据（已证重启/切图恢复与像素一致，其余标未测）。
  B11/B12/L02 **未签收**，C12 发布前必须补，不因归档改判。

## 3. 关键技术事实（接手必读）

- **跨二进制浮点编译差**：应用构建与 cargo 测试构建对同一文档渲染有 1-LSB 级差异
  （质感链全开时 22/3.84M 像素差 1 码值）。像素等价判据必须在同一二进制上下文内自比；
  T29 式「GUI↔服务逐字节一致」不是一般性质。
- AX 自动化教训：`open --env AUTOOPEN` 已失效；NSOpenPanel 目录可用
  `defaults write cn.lumicraft.proto NSNavLastRootDirectory` 预设；type-select 用唯一短前缀；
  AX 滑块值带 1 ULP 偏差（WebKit double 位置值），重建参数须按 step 量化；
  裸 CGEvent 键盘不达，须先 AX 设焦点（`focuskey`）。
- `artifacts/c05-verification/tools/` 有整套 CGEvent+AX 驱动（t22–t31 脚本），不入库。

## 4. 环境与命令

- 门禁：`./scripts/check.sh`（fmt/clippy -D warnings/cargo test/Node 37 条/hygiene）。
- 真样片 ignored 复跑见 `tasks.md` T01 前置表与 `implementation/35-final-rerun-and-archive.md`。
- Release 构建：`cd apps/desktop && npm run build:release`；验证 app 包在
  `artifacts/c05-verification/LumiCraft.app`。

## 5. 版本控制

提交已按授权自主本地 commit；不 push、不打 tag（同 C03/C04 约定）。

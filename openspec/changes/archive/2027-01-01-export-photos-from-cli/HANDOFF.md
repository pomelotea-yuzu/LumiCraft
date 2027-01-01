# V4-23 · CLI 与脚本出片 · 交接

## 已完成

- **终端接口（1.1–1.2）**：统一顶层与子命令解析、帮助与 `--` 字面实参；公共 JSON 信封 `schemaVersion: 1`、`command`、`status`、`result`/`error` 与 `0/1/2/3` 退出码，JSON 模式 stdout 只输出单对象、诊断走 stderr；保留 `version --json` 根级版本字段；`plan` 与 `regress` 结构化结果；`regress` 发布前拒绝与发布后回读/对照失败归因分离，发布成功后即使后续失败仍报告本次实际发布路径与字节数，不认领既有同名文件。
- **只读查询与请求归一化（2.1–2.4）**：新增与可写 `Archive` 分离的 `ReadOnlyArchive`（SQLite `SQLITE_OPEN_READ_ONLY`、WAL 可读、不取工作区独占锁、不建库/不迁移、无业务写入），提供 `archive photos|versions|presets` 分页与稳定 ID、精确选择器与固定令牌读取、档库实例身份绑定（generation + 文件身份）和受管 LUT 只读绑定；`--config` 首版 `schemaVersion: 1` 的严格字段、相对路径基准、终端覆盖、整表输入替换、输出规格与 `--set` 全局值校验；复用桌面 `trial::project_default_preset` 默认预设投影、`style_preflight::merge_effective_lut` 有效合并与逐行适用性/复位/暂停组反馈；复用桌面 `CubeReader/CubeLimits/LutCube` 解析外部 `.cube` 与规范表 SHA-256，先决定 100% 整组替换再核验实际生效 LUT，被覆盖的缺件不阻断。
- **计划、出片与重试（3.1–3.4）**：预检与执行共用 `plan_rows` 行计划（实际输入/确切修订/最终尺寸/目标名/设置来源/有效键/覆盖 LUT/冲突与阻断状态），`--dry-run` 不写文件；从正式桌面路径共用 `snapshot_for_document`、`RenderPlan::compile_with_local_lut`、`working_with_axes`、`execute_plan`、`to_srgb8`、`encode_8bit`、`Staged::stage_in_handle`、`OutcomeJournal` 和 `ResourceBudget`；`DirHandle` 在预检时绑定并于执行时复用同一句柄完成相对暂存与独占发布，链接前核对路径仍指向原目录；批内撞名与已有目标阻断、单项重试保持名称稳定；逐行汇总成功路径/字节数、失败或 `not_attempted` 原因与可重试选择器，成功 + 未完成返回 `partial`（3），有已发布项遇全局阻断优先判部分完成。
- **文档、规范与归档（4.1–4.3）**：新增 [`docs/engineering/cli-usage.md`](../../../docs/engineering/cli-usage.md)（二进制取得、公共约定、退出码、只读查询、预检/导出/重试、配置文件、LUT 与闭环回归示例），并入工程文档索引；规范增量合入 [`cli-regression-command`](../../../openspec/specs/cli-regression-command/spec.md)（合并 FIX10 重复诊断条款）与新建 [`cli-photo-export`](../../../openspec/specs/cli-photo-export/spec.md)，两者均登记在[能力规范索引](../../../openspec/specs/README.md)。

## 验证

- **定向测试**：`cli_args`（既有契约适配）、`cli_envelope`（4 项）、`cli_archive_query`（2 项，业务表逻辑指纹核对无写入）、`cli_export`（7 项：配置覆盖与严格校验、预检冲突、混合批次与单项重试、桌面同规格像素一致性、外部 LUT 整组替换无导入、缺件 LUT 阻断与覆盖、从交付二进制逐条走通文档示例）、`cli_export_publish`（5 项：预检后目录替换、单行源变化、同名并行发布、暂存后目录替换不写替代目录、档库实例身份换代）。
- **桌面与 CLI 一致性**：`saved_revision_preset_delta_and_desktop_consistency` 用同一原片、已保存 `exposure.ev=0.5`、40×20、无损 PNG 分别从 CLI 与 `EditorService::submit_export` 出片，独立解码后 RGBA 逐像素一致。
- **真实混合批次**：`datasets/proto-photos/_DSC3073.NEF` + `DSC_0055.JPG` + 不存在路径，`--long-edge 256`，实际发布 `_DSC3073.png`（45118 B）与 `DSC_0055.png`（59104 B），缺失行返回 `source.unreadable` 且 `retryable: true`，退出码 3，耗时 1.18 s，暂存目录无残留。
- **最终全量门禁**：`./scripts/check.sh` **通过**（hygiene、`cargo fmt --all -- --check`、workspace clippy `-D warnings`、全部 Rust 测试、正式前端构建、197 份 / 1351 项 node 测试，`all gates: ok`；日志 `/tmp/lc-v423-check-final.log`，按仓库规则不入库）。

## 明确限制（如实保留）

- 本 Change 是命令行与脚本交付，未执行桌面安装包 GUI 实机走查、Finder 拖放或系统权限交互；文档示例由交付的 `target/debug/lumicraft` 二进制在隔离临时目录逐条走通，未制作 DMG。
- 发布中断与目录替换用服务级测试模拟意图/句柄/故障点验证，未注入真实进程崩溃或真实并发多进程交错压测；定量 RSS、长时大批量吞吐未测。
- LUT 验证覆盖 2 点 `.cube` 夹具与仓内 `artifacts/v4-13-fixtures/luts-basic/valid-warm.cube` 的 sRGB/sRGB 默认解释，不含广色域 P3 或 HDR 目标 LUT 逐项对照；未逐一核对全部历史 schema 的旧预设投影。
- 只读查询依赖档库业务表逻辑指纹核对“无业务写入”；SQLite 为读取 WAL 可能维护共享内存/检查点侧文件，原始数据库字节可能变化。

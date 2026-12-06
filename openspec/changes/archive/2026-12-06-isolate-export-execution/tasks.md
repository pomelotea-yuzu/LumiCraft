# FIX03 · 实施任务

下列任务只在独立审阅闭环且获实施授权后执行。`D#` 指[设计](design.md)，`FIX03-xx` 指[验收判据](specs/export-workflow/spec.md)。

- [x] **T01｜固定未迁移基线。** 记录提交与定点命令；核实真实调用点、预算作用域和现有用例命中的相位。以默认测试覆盖旧单张 Full、冻结 Original、冻结 Fit2048 各 PNG／JPEG；复用有效夹具，仅补缺口。补有界同步及独立读回所需的最小测试，区分在办和终态重试，在未移动产品实现前跑通。D1–D4 · FIX03-01～04。
- [x] **T02｜搬出服务执行。** 在私有 `export_exec` 中迁移两条执行链及专用辅助，收整导入并纠正 `execute_frozen` rustdoc；保持公开路径／签名、锁与取消检查、故障／trace 点和原租约作用域。非测试代码变更限 service 根文件与新模块；仅测试探针可留在既有调用边界。D1/D2/D4 · FIX03-01～04。
- [x] **T03｜复跑同一组回归。** 复跑 T01，核对独立读回、可比预算基线、故障／取消相位、两类重试。BR03 无分析单测与 `edit_session` 重开证据分开记，再核对两条执行入口的静态调用链和 FIX03-01 实际出片。D2–D4 · FIX03-01～04。
- [x] **T04｜门禁和归档。** 跑 `./scripts/check.sh` 并留一份按判据索引的 `implementation/verification.md`。合并增量前，将 C11 的 `openspec/specs/export-workflow/spec.md` 只做格式归一（补 `## Purpose`、改主规范 `## Requirements`、修正已有 C03-V13 相对链接），严格校验，保留 C11 五条场景且不改正文合同。必验通过后合并四条 FIX03 场景、关闭 Q-007、归档并更新索引；不改判历史 GUI、RAW 或发布验收。依赖 T03。

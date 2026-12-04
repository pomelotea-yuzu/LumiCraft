# 开发流程

## 门禁

```bash
./scripts/check.sh            # fmt + clippy + test + 洁净度
./scripts/check.sh --hygiene  # 只查洁净度
./scripts/check.sh --staged   # 只查暂存内容（pre-commit 调用）
```

非 Darwin 环境（CI 的 Ubuntu job）会跳过 `lumicraft-desktop-proto`，只跑可移植 crates；macOS 跑全 workspace。桌面原型依赖 Tauri/GTK，仅 macOS 构建。

首次克隆后：`git config core.hooksPath .githooks`。

## Change 编写原则

以约定范围内的合格交付为目标，省掉重复读写和取证，不省关键验证。

- **开工前定范围、标准和预算。** 写清这次交付什么、不做什么、哪些检查必须通过，并估计时间和模型开销；用户给了上限就按上限执行。范围太大时，拆成能独立交付和验收的 Change。
- **文档各写一处。** `proposal.md` 写范围，`design.md` 只写影响实施的决策与取舍，增量 spec 写可观察行为，`tasks.md` 写执行顺序并引用判据。接手只读当前任务及其引用；适用的已有证据不重做。
- **预计超支先停。** 说明已做、剩余、卡点和追加成本，由用户决定缩小范围、分批交付还是继续；未经确认不降标准。必验项未通过就不报完成。

## Change 生命周期

按单人可交付的条件写 Change，不预设合作者、外部测试者或记录人员。非作者 Agent 的提案审阅与实机验证分开。

1. **提案**：`openspec/changes/<yyyy-mm-dd>-<english-name>/` 下写 `proposal.md`（问题、范围、不做）、`design.md`（方案与权衡）、`tasks.md`（可勾选任务）、`specs/<capability>/spec.md`（Requirement/Scenario 增量）。
2. **审阅**：作者不得自审；非作者 Agent 在 change 内写 `review.md`，逐条给结论。
3. **回应**：作者修订并在 `review-response.md` 记录每条意见的处理与依据；未采纳要写理由。
4. **实施**：经用户授权后，由执行者负责实施和验证；实施记录写 `implementation/`。
5. **交付与归档**：任务全勾选、门禁通过后，交付可用成果；涉及应用时给出已验证构建的位置与启动方式，附简短结论和已知限制，不附用户验收作业。将增量 spec 并入 `openspec/specs/`，change 移入 `openspec/changes/archive/`，并在 `openspec/changes/README.md` 更新索引。

## 精简验收

- 验收由交付方负责。不要把用户手测、试用、逐项确认或签字写成实施任务或交付前置；需要真实界面验证时，也由交付方实测。
- 确实缺少无法替代的权限、设备或独立参与者时，说明阻塞和替代方案，只请用户决定授权或调整范围，不请用户代测。未测不算通过，单人实测不替代独立参与者实测。
- 新 Change 默认归纳为 3–5 个验收主题，优先覆盖用户主路径和高风险失败；主题数不是用例上限。判据只写一处，任务和交接引用编号，不再展开一份重复矩阵。
- 同一判据优先复用现有自动化或适用的证据。实现中只跑受影响的检查；最终门禁按原要求执行。仅当自动化覆盖不到真实交互或环境差异时，才补对应实机验证。
- `implementation/` 默认一份短摘要，每组一行「判据 → 结果 → 命令或证据路径」；原始日志、截图留在产物目录，不贴全文，不为每个任务另写报告。接手先读任务状态，只按需打开相关证据。
- 在途 Change 也可压缩后续记录，但不取消已定判据、必跑门禁和证据要求；未测或受阻照实记录。

## 状态口径

- `pass`：有可复核证据。
- `untested`：未测或证据不足，不得写成 pass。
- `blocked`：明确阻塞原因。

## 提交

`type(scope): 描述`，类型与作用域用英文、描述用中文；一次提交只做一件事；不 push、不打 tag，除非用户明确要求。

## 文档

- 草案用日期前缀，定稿去日期并更新引用。
- 决策写进 `docs/knowledge/decisions.md`，编号递增，替代关系显式。

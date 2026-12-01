# 开发流程

## 门禁

```bash
./scripts/check.sh            # fmt + clippy + test + 洁净度
./scripts/check.sh --hygiene  # 只查洁净度
./scripts/check.sh --staged   # 只查暂存内容（pre-commit 调用）
```

非 Darwin 环境（CI 的 Ubuntu job）会跳过 `lumicraft-desktop-proto`，只跑可移植 crates；macOS 跑全 workspace。桌面原型依赖 Tauri/GTK，仅 macOS 构建。

首次克隆后：`git config core.hooksPath .githooks`。

## Change 生命周期

按独立开发者的条件写 Change：默认由开发者一人即可实施和验收，不预设合作者、外部测试者或记录人员。若某项结论确实需要额外人员，说明依赖并先向用户确认；不能把单人验证写成多人实测。非作者 Agent 的提案审阅与实机验收分开。

1. **提案**：`openspec/changes/<yyyy-mm-dd>-<english-name>/` 下写 `proposal.md`（问题、范围、不做）、`design.md`（方案与权衡）、`tasks.md`（可勾选任务）、`specs/<capability>/spec.md`（Requirement/Scenario 增量）。
2. **审阅**：作者不得自审；非作者 Agent 在 change 内写 `review.md`，逐条给结论。
3. **回应**：作者修订并在 `review-response.md` 记录每条意见的处理与依据；未采纳要写理由。
4. **实施**：经用户授权后，由用户本人实施或由用户按需指定执行者；实施记录写 `implementation/`。
5. **归档**：任务全勾选、门禁通过后，把增量 spec 并入 `openspec/specs/`，change 移入 `openspec/changes/archive/`，并在 `openspec/changes/README.md` 更新索引。

## 状态口径

- `pass`：有可复核证据。
- `untested`：未测或证据不足，不得写成 pass。
- `blocked`：明确阻塞原因。

## 提交

`type(scope): 描述`，类型与作用域用英文、描述用中文；一次提交只做一件事；不 push、不打 tag，除非用户明确要求。

## 文档

- 草案用日期前缀，定稿去日期并更新引用。
- 决策写进 `docs/knowledge/decisions.md`，编号递增，替代关系显式。

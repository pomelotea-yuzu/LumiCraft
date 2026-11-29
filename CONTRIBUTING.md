# 贡献指南

## 提交前

```bash
./scripts/check.sh
```

门禁包含 `cargo fmt --check`、`cargo clippy -- -D warnings`、`cargo test` 与仓库洁净度检查。

## 变更流程

1. 在 `openspec/changes/<yyyy-mm-dd>-<english-name>/` 新建 change：`proposal.md`、`design.md`、`tasks.md`、`specs/<capability>/spec.md`。
2. 写完不立即提交，交非作者 Agent 审阅，结果写入该 change 的 `review.md`。
3. 作者逐条修订，并在 `review-response.md` 记录处理依据。
4. 双审确认后再提交；完成后把增量 spec 并入 `openspec/specs/`，change 移入 `openspec/changes/archive/`。

详见 [docs/development/workflow.md](docs/development/workflow.md)。

## 代码约定

- 参数 `key` 发布后不改名；语义变化走 `engine_version` 迁移。
- 效果只产出 op，不在效果内部直接操作像素。
- CPU 与 GPU 后端必须对同一 op 列表给出容差内的相同结果。
- 新增依赖需说明许可证与用途；模型必须可授权。
- 不提交第三方产品的任何代码、模型、素材或截图。

## 提交信息

采用 `type(scope): subject`，例如：

```
feat(core): add exposure effect and grade op
fix(cpu): clamp convolution radius
docs(roadmap): mark M0 acceptance criteria
```

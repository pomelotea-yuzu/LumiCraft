# LumiCraft · 接手索引（AGENTS.md）

> 默认中文。已定方向与边界查 `docs/knowledge/decisions.md`；设计草案里的建议不等于已定决定。

## 一句话

LumiCraft 是 Rust + Tauri 的修图应用：以"参数模型 + op 列表 IR + CPU/GPU 双后端"为引擎核心，GUI、MCP、CLI 共用同一套修图能力。

## 权威性

源码 > `openspec/changes/archive/` > `openspec/specs/` > `docs/` > 本文件。

## 必读

- `docs/knowledge/decisions.md` —— 已定决策与仍有效边界。
- `docs/architecture/2026-11-29-engine-layering.md` —— crate 分层、op IR、后端与 mask 抽象。
- `docs/product/2026-11-29-product-scope.md` —— 场景矩阵与优先级（P0/P1/P2）。
- `docs/engineering/2026-11-29-roadmap.md` —— M0–M6 里程碑与验收。
- `docs/development/workflow.md` —— Change 双审、归档与门禁。

## 红线

- 不复制第三方产品的代码、模型权重、素材与文案；只使用自研或明确可授权的内容。
- 参数 `key` 发布后不改名；语义变化走 `engine_version` 迁移。
- 预览与导出必须跑同一份 op 列表，不允许两套算法。
- 未测、受阻不得当作通过；不以放宽边界冒充通过。
- 不引入与 MIT 不兼容的依赖；模型必须可授权。
- 未经明确指示不 push、不打 tag、不改全局 git 配置。

## 门禁

`./scripts/check.sh`（`cargo fmt --check`、`clippy -D warnings`、`cargo test`、仓库洁净度）；只查洁净度用 `./scripts/check.sh --hygiene`。

首次克隆后执行：`git config core.hooksPath .githooks`。

## Change 工作流

新能力先在 `openspec/changes/<yyyy-mm-dd>-<english-name>/` 写 `proposal.md`、`design.md`、`tasks.md` 与 `specs/<capability>/spec.md`；写完不立即提交，由非作者 Agent 在 change 内写 `review.md`，作者修订并在 `review-response.md` 记录依据，双审确认后再提交。完成后把增量 spec 并入 `openspec/specs/`，change 移入 `openspec/changes/archive/`。

## 目录

```
crates/            引擎与工具（core / io / gpu / ai / mcp / cli）
apps/desktop/      Tauri 应用（M5）
assets/            wgsl、luts、presets
fixtures/          合成测试图
datasets/          对照实验样本（不入库）
artifacts/         本机产物（不入库）
docs/              产品、架构、工程、流程、调研索引
openspec/          能力规范与变更提案
i18n/              文案
scripts/           门禁脚本
```

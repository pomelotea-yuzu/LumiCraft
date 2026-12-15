# Contributing

## V3 change workflow

When work on a change begins, write the OpenSpec proposal, design, tasks and delta specs following the [V3 workflow](docs/development/workflow.md). One independent agent reviews the design before implementation. Keep the review and the author's responses together in `review.md`. Consider a second look only if the design changes substantially.

Use targeted checks during individual tasks. Run the full `./scripts/check.sh` once when the whole change is ready. Developers own testing, fixes and retesting. Verify that users can complete the intended task through the normal interface before delivery. Ask for help only with steps that genuinely require the user.

## Code rules

- Parameter keys never change once released; semantic changes go through `engine_version` migrations.
- Effects only produce ops; they never touch pixels directly.
- CPU and GPU backends must produce the same result (within tolerance) for the same op list.
- New dependencies need a license and purpose note; models must be licensable.
- Never commit code, models, assets or screenshots from the original product.

## Commit messages

Use `type(scope): subject`, with an English type/scope and a Chinese subject; for example:

```
feat(core): 添加曝光效果与调色 op
fix(cpu): 修正卷积半径的边界处理
docs(roadmap): 补充 M0 验收标准
```

# Contributing

## Before committing

```bash
./scripts/check.sh
```

The gate runs `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` and repository hygiene checks.

## Change workflow

1. Create `openspec/changes/<yyyy-mm-dd>-<english-name>/` with `proposal.md`, `design.md`, `tasks.md` and `specs/<capability>/spec.md`.
2. Do not commit immediately: a non-author reviews it and writes `review.md` inside the change.
3. The author revises and records the rationale in `review-response.md`.
4. After both reviews, commit; then merge the delta spec into `openspec/specs/` and move the change into `openspec/changes/archive/`.

See [docs/development/workflow.md](docs/development/workflow.md).

## Code rules

- Parameter keys never change once released; semantic changes go through `engine_version` migrations.
- Effects only produce ops; they never touch pixels directly.
- CPU and GPU backends must produce the same result (within tolerance) for the same op list.
- New dependencies need a license and purpose note; models must be licensable.
- Never commit code, models, assets or screenshots from the original product.

## Commit messages

Use `type(scope): subject`, for example:

```
feat(core): add exposure effect and grade op
fix(cpu): clamp convolution radius
docs(roadmap): mark M0 acceptance criteria
```

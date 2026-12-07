# LumiCraft

LumiCraft is designed to be a **lightweight macOS photo editor**: open a photo and start editing, finish a single image, or selectively sync adjustments and deliver a batch. No project setup, account, or model download is required. Edits are saved separately from the originals. The first release is not intended to replace a full professional photography suite.

## Status

The Tauri + Rust desktop prototype has validated viewport preview, background export, and genuine RAW development on tested samples. The production editor has not been released. The experiment does not establish a release support list. See the [prototype instructions](apps/desktop/README.md) and [experiment findings](docs/knowledge/desktop-editing-feasibility.md).

## First-release design

- One local workspace: open a single photo to edit, or open a folder to view, switch between, and select photos for export.
- Rust stores non-destructive edits per photo. Preview and export use the same rendering plan.
- Keep resource use, user effort, and external dependencies low. A full photo library, project management, cloud sync, plugins, and AI are not prerequisites for the first release.

## Development checks

```bash
./scripts/check.sh
```

## Documentation

- [First-release scope and acceptance criteria](docs/product/2026-11-30-launch-scope-and-acceptance.md)
- [macOS launch roadmap](docs/engineering/2026-11-30-macos-launch-roadmap.md)
- [First-release software architecture](docs/architecture/2026-12-01-macos-editor-architecture-v1.md)
- [Decisions](docs/knowledge/decisions.md)
- [Development workflow](docs/development/workflow.md)
- [Repository layout and generated artifacts](docs/development/README.md#目录与文件落点)

## License

MIT, see [LICENSE](LICENSE).

# LumiCraft

A Rust + Tauri photo retouching app. The core is a parameter model, an op-list IR, and CPU/GPU backends: the GUI, MCP server and CLI share the same retouching capability, and preview and export run the same op list.

## Status

Repository skeleton. Only the workspace and three placeholder crates exist; no usable features yet. See [roadmap](docs/engineering/2026-11-29-roadmap.md).

## Design highlights

- Parameters first: a typed `domain.key` table generates both GUI controls and MCP JSON Schema.
- Effects only translate parameters into `Op` lists; they never draw pixels directly.
- Two backends: CPU for reference and fallback, GPU (wgpu/WGSL) for speed, over the same op list.
- Masks are decoupled from pixel work via a unified `MaskProvider`.
- Models are content-addressed; weights are never committed.

## Quick start

```bash
cargo test --workspace
cargo run -p lumicraft-cli -- plan
```

## License

MIT, see [LICENSE](LICENSE).

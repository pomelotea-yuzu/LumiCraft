# LumiCraft

Rust + Tauri 的修图应用。核心是"参数模型 + op 列表 IR + CPU/GPU 双后端"：GUI、MCP 与 CLI 共用同一套修图能力，预览和导出跑同一份 op。

## 状态

仓库骨架阶段。当前只有 workspace 与三个 crate 的占位实现，尚未有可用功能。里程碑见 [docs/engineering/2026-11-29-roadmap.md](docs/engineering/2026-11-29-roadmap.md)。

## 设计要点

- 参数先行：`domain.key` 强类型参数表，GUI 控件与 MCP JSON Schema 同源生成。
- 效果只翻译参数：`Effect` 产出 `Op` 列表，不直接画像素。
- 双后端：CPU 是基准与降级路径，GPU（wgpu/WGSL）追求性能；op 列表一致。
- mask 与像素解耦：关键点、HSV、自适应、AI 分割都通过统一 `MaskProvider` 提供。
- 模型按哈希寻址，权重不入库。

## 快速开始

```bash
cargo test --workspace
cargo run -p lumicraft-cli -- plan
```

## 文档

- [已定决策](docs/knowledge/decisions.md)
- [引擎分层](docs/architecture/2026-11-29-engine-layering.md)
- [场景与优先级](docs/product/2026-11-29-product-scope.md)
- [路线图](docs/engineering/2026-11-29-roadmap.md)
- [开发流程](docs/development/workflow.md)

## 许可

MIT，见 [LICENSE](LICENSE)。

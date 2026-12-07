# LumiCraft

LumiCraft 的首发目标是一款**打开就能修的轻量 macOS 修图软件**：独立修完一张，也能按项同步并交付一组。不用先建项目、登录或下载模型；保存的是编辑，原片不动。它不以替代完整的专业摄影套件为目标。

## 状态

Tauri + Rust 桌面原型已验证视口预览、后台导出和已测样片的真实 RAW 显影；正式编辑器尚未发布。实验组合不等于首发支持清单。见[原型运行方法](apps/desktop/README.md)和[实验结论](docs/knowledge/desktop-editing-feasibility.md)。

## 首版设计

- 一个本地工作区：打开单张直接编辑，打开文件夹也能看大图、切换照片和选择导出范围。
- Rust 保存每张照片的非破坏编辑；预览和导出共用同一份成像计划。
- 先做好运行、操作和依赖三个层面的轻量；完整图库、项目管理、云同步、插件和 AI 不作为首发前置。

## 开发检查

```bash
./scripts/check.sh
```

## 文档

- [首发定位、能力与验收](docs/product/2026-11-30-launch-scope-and-acceptance.md)
- [macOS 首发路线图](docs/engineering/2026-11-30-macos-launch-roadmap.md)
- [首版软件架构](docs/architecture/2026-12-01-macos-editor-architecture-v1.md)
- [已定决策](docs/knowledge/decisions.md)
- [开发流程](docs/development/workflow.md)
- [开发目录、生成产物与清理约定](docs/development/README.md#目录与文件落点)

## 许可

MIT，见 [LICENSE](LICENSE)。

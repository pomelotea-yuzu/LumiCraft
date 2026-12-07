# docs/ · 文档地图

结构参照 `../dsh-cona` 的文档分层。未定稿内容使用 `yyyy-mm-dd-<english-name>.md`，确定后升为无日期定稿并同步更新引用。

## 入口

- [已定决策](knowledge/decisions.md)：当前方向、有效边界与被替代内容。
- [桌面编辑实验结论](knowledge/desktop-editing-feasibility.md)：C02 实测、适用边界与各阶段要补的验证。
- [V1 软件架构](architecture/2026-12-01-macos-editor-architecture-v1.md)：从编辑、渲染到保存与交付，包含 L01–L11 × C01–C12 对照。
- [V2 首版架构与功能](architecture/macos-v2-architecture-and-features.md)：首版定稿，包含十个模块、必做架构与放行条件。
- [V2 Change 清单](engineering/2026-12-06-macos-v2-change-plan.md)：按定稿拆分功能与架构的实施责任、依赖和验收（候选，待审）。
- [首发功能与验收](product/2026-11-30-launch-scope-and-acceptance.md)：macOS 首发范围、工作区与真实修片任务。
- [首发路线图](engineering/2026-11-30-macos-launch-roadmap.md)与 [Change 清单](engineering/2026-11-30-macos-launch-change-plan.md)：M0–M3 的交付顺序与依赖。
- [开发流程](development/workflow.md)：change 双审、归档、门禁与提交规范。
- [调研索引](research/README.md)：公开资料与开源实现的调研结论。

## 目录职责

| 目录 | 内容 |
| --- | --- |
| `knowledge/` | 决策索引与踩坑记录，只写结论，不写过程 |
| `architecture/` | 引擎与工程结构设计 |
| `product/` | 场景、参数、交互与范围 |
| `engineering/` | 路线图、里程碑、质量与性能目标 |
| `development/` | 协作流程、门禁、发布 |
| `research/` | 公开资料、论文与开源实现的调研索引（材料本身不进本仓库） |

## 命名

- 草案：`yyyy-mm-dd-<english-name>.md`。
- 定稿：去掉日期前缀，并更新所有引用。
- `README.md`、模板文件与 OpenSpec 结构名不受日期规则影响。

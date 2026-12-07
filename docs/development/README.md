# development/ · 协作流程

- [workflow.md](workflow.md)：Change 双审、归档、门禁与提交规范。

## 目录与文件落点

新任务开始前先定输入和输出路径。不要在仓库根随手创建 `out-*`、`tmp-*` 或测试日志。

| 目录 | 应放的内容 |
| --- | --- |
| `apps/`、`crates/`、`i18n/` | 应用、引擎和文案源码；不放实机日志、导出的照片或个人数据。 |
| [`docs/`](../README.md)、[`openspec/`](../../openspec/changes/README.md) | 产品／架构／工程文档、规范、变更提案、脱敏验收摘要及证据引用。 |
| `scripts/`、`tools/` | 可复用的开发脚本或工具源码；只用一次的试验脚本和中间文件放系统临时目录。 |
| [`assets/`](../../assets/README.md)、[`fixtures/`](../../fixtures/README.md) | 可公开交付的自研资源源码、合成夹具发生器和期望值；不混入真实原片与私有资源。 |
| [`datasets/`](../../datasets/README.md) | 仅本机使用的授权测试输入。个人 RAW、HEIC、TIFF 等不入库；用户私有滤镜从本机资料目录导入。 |
| [`artifacts/`](../../artifacts/README.md) | 本机生成图、截图、导出、原始日志及有留存价值的安装包；只跟踪目录说明。 |
| `target/` | Cargo 可重建的编译输出，允许不存在。目录结构交给 Cargo，不在这里放长期数据或说明。 |

开发试跑要留证据时，优先沿用已有 Change 的输出目录；新建可用 `artifacts/<短任务名>-verification/`。生成夹具默认写 `artifacts/<短任务名>-fixtures/`。只有短命且不需要引用的中间文件才走系统临时目录。正式应用的用户数据和用户选定的导出目录不属于仓库清理范围。

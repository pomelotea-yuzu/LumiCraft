# assets/ · 自研资源

| 目录 | 内容 | 约定 |
| --- | --- | --- |
| `wgsl/` | 自研着色器 | 按 op 命名，例如 `gaussian.wgsl`、`grade.wgsl` |
| `luts/` | LUT 开发与授权说明 | 自用滤镜从本机资料目录导入；LUT 与其衍生图集不随仓库或安装包分发 |
| `presets/` | 预设套装 | JSON，示例用；用户预设运行时生成，不入库 |

不放入第三方产品的素材、LUT、图标与字体，也不写截图、参考图或生成缓存。自研的测试输入见 [`fixtures/`](../fixtures/README.md)，本机验收输出见 [`artifacts/`](../artifacts/README.md)。

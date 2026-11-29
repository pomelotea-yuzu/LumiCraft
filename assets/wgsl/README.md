# wgsl · 自研着色器

按 op 命名：`gaussian.wgsl`、`median.wgsl`、`grade.wgsl`、`composite.wgsl`、`warp.wgsl`。

约定：

- 与 `Op` 枚举一一对应，一个 op 一个入口点。
- 不照搬第三方着色器；算法语义参考公开资料。
- 每个 shader 附一段使用说明与参数含义（注释即可）。

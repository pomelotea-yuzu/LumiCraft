# 引擎分层（草案）

日期：2026-11-29。状态：草案，尚未通过 change 双审。

## 不变量

1. 一个引擎 crate 承载全部效果，GUI/MCP/CLI 只是适配层。
2. op 列表是唯一事实来源，预览与导出只改精度与尺寸。
3. 参数只存归一化值，滑杆值与内部单位分离。
4. mask 与像素处理解耦。
5. 模型按哈希寻址，权重不入库。

## crate 划分

```
lumicraft-core   参数、op IR、Pipeline、CPU 后端
lumicraft-gpu    wgpu + WGSL
lumicraft-io     解码/编码、ICC、元数据
lumicraft-ai     模型注册与推理（feature 开关）
lumicraft-mcp    stdio MCP server
lumicraft-cli    批处理与对照实验
```

依赖方向单向：`core` 不依赖其他 crate。

## 核心类型

```
ParamKey / ParamValue / ParamSpec / ParamSet
Op { Convolve, Gaussian, Median, Grade, Hsl, Mask, Warp, Composite, Resize }
Effect { fn build_ops(&self, ctx, params) -> Vec<Op> }
Pipeline { steps, build_ops(), run(backend) }
Backend { fn run(&self, ops, input) -> Frame }
```

- `Effect` 无状态，可单测；复杂效果由基础 op 组合，不在后端写特例。
- `Op` 只描述动作，不绑定具体纹理；纹理由命名插槽从 `RenderCtx` 取。

## 后端

- CPU：rayon 按行/块并行，作为基准与降级路径。
- GPU：wgpu + WGSL，每类 op 一个 pipeline。
- 降级：GPU 初始化失败、显存超预算、导出并发过高时切 CPU；结果需在容差内一致。

## mask 与模型

```
trait MaskProvider { fn produce(&self, img, kind) -> Mask }
```

内置关键点、HSV、自适应；`lumicraft-ai` 提供分割/抠图，feature 开关，失败回落内置。

## 渲染与导出

- 预览按视口缩放，缓存键为 `(image_id, param_hash, viewport)`。
- 导出全分辨率，大图按 tile + overlap 切分，overlap 需大于模糊核半径。
- 内部线性色彩空间，导出转目标空间；预览与导出做 SSIM/ΔE 一致性验收。

## 并发与内存

- 预览单线程保延迟；导出线程数可配（默认 4）。
- 纹理池按尺寸分桶，设总预算；超预算先释放中间图，不降级算法。
- UI 线程不做解码与渲染。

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

## 优化方案

目标：在保持 `op 列表是唯一事实来源` 的前提下，把当前偏“约定式”的分层升级为可验证、可缓存、可替换后端的执行图。优化只针对引擎内部结构，不改变 GUI/MCP/CLI 共用引擎的边界。

### 1. 将 Pipeline 固化为不可变执行计划

- `Effect::build_ops` 只产出 `Vec<Op>`，不再持有运行期纹理、mask 或 ROI 状态。
- 新增 `PipelinePlan { ops, resources, policy }`：在渲染前一次性完成 op 排序、资源槽位解析、ROI 推导和缓存键计算。
- `Pipeline::run` 只接收 `PipelinePlan` 与 `Backend`，不在执行过程中修改计划。
- 预览、导出、批处理共享同一份 `PipelinePlan`，仅通过 `ExecutionPolicy` 调整尺寸、精度、tile 和内存预算。

收益：消除 `Effect/Cell` 对象中的隐式状态，预览与导出不会因调用路径不同而产生不同 op 顺序。

### 2. 显式化纹理、mask 与 ROI 生命周期

- 引入 `TextureId`、`MaskId`、`Roi` 和 `ResourceLifetime`，所有 op 通过命名槽位读写资源。
- 每个 op 声明 `reads / writes / preserves`，由计划编译器推导资源生存期和释放点。
- mask 与 ROI 作为独立资源节点生产；参数、图像或 ROI 变化时只失效下游节点。
- 纹理池按 `(尺寸, 格式, 用途)` 分桶，使用引用计数和总预算管理；超预算时优先释放中间图，不改变算法。

收益：多纹理效果不再依赖对象成员变量的隐式绑定顺序，CPU/GPU 后端可使用同一份资源契约。

### 3. 参数类型、单位与版本集中管理

- `ParamSpec` 增加 `unit`、`range`、`default`、`interpolation`、`schema_version`。
- `ParamValue` 区分 UI 归一化值与内部单位值，转换函数集中注册，禁止在 Effect 或后端中直接解释滑杆数值。
- GUI 控件、MCP Schema、预设序列化统一从 `ParamSpec` 生成。
- 参数变化按 `param_hash` 失效；版本迁移通过 `engine_version + param_schema_version` 显式执行。

收益：避免“同一个参数在 UI、预设、算法里各有一套单位”的漂移，便于后续做像素级对照和兼容迁移。

### 4. 统一缓存键与后端执行策略

- 顶层缓存键：`(image_hash, pipeline_hash, param_hash, color_space, policy)`。
- 中间纹理缓存键：`(TextureId, producer_op_hash, roi, precision, backend_capability_version)`。
- `ExecutionPolicy` 明确 `preview/export`、目标精度、tile 大小、overlap、并发数和内存预算。
- GPU 初始化失败、显存不足或并发超限时切 CPU；CPU/GPU 必须对同一 `PipelinePlan` 产生容差内一致的结果。

收益：缓存复用可解释、可测试，预览与导出共享算法而不共享不安全的中间缓冲。

### 5. 建立可观测与可回归的验收机制

- 每个基础 op 保留 CPU 参考实现，GPU 结果与 CPU 做 SSIM/ΔE/最大误差对照。
- 为 mask、ROI、模糊核、高低频合成建立固定合成图和黄金输出。
- 渲染轨迹记录 op 顺序、资源创建/释放、缓存命中和后端降级原因。
- 门禁覆盖：参数 Schema 生成、op 计划确定性、缓存键稳定性、CPU/GPU 一致性和内存预算。

收益：把“结构正确”升级为“可证明行为一致”，后续新增效果或后端时能快速发现回归。

### 6. 控制抽象范围，避免过度设计

- 第一阶段只数据化已确定的 op、资源槽位和参数单位，不引入通用插件系统或动态 shader 编译器。
- 只有出现第二个后端或第三个复杂效果后，才抽象新的扩展点。
- 所有优化以现有 MVP 场景为边界；不为假想需求预留通用框架。

取舍：前期需要投入更多类型设计和测试基础设施，缓存与资源图也会增加实现复杂度；但能显著降低预览导出不一致、后端分叉和参数语义漂移的长期成本。

### 实施顺序

1. 参数单位与 `ParamSpec` 集中化。
2. `PipelinePlan` 与资源槽位显式化。
3. CPU 参考实现与黄金输出。
4. GPU 后端接入同一执行计划。
5. 缓存键、资源池和降级策略。
6. 渲染轨迹与一致性门禁。

### 验收标准

- 同一 `PipelinePlan` 在预览与导出路径中的 op 顺序完全一致。
- 新增一个效果不需要修改后端调度代码，只需组合 op 和声明资源。
- CPU/GPU 对固定合成图的误差在预设容差内。
- 参数、预设、GUI、MCP 使用同一份单位与默认值定义。
- 资源释放后无悬挂引用，内存峰值不超过配置预算。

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

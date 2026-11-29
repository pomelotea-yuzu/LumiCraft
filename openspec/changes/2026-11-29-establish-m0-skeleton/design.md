# 设计：M0 骨架

## 数据流

```
Path → lumicraft-io::decode → Frame
ParamSpec → ParamSet（校验范围）
Pipeline::build_ops → Vec<Op>
CpuBackend::run → Frame
lumicraft-io::encode → Path
```

## 关键选择

- **Frame 先 CPU 友好**：`width/height/data(RGBA8)`；GPU 句柄等 M2 再抽象。
- **曝光用曲线 op**：`Op::Grade { curve: Some("exposure"), strength: ev }`，具体曲线在 M1 用查表实现。
- **对比度单独 op**：避免与曝光耦合，顺序固定为曝光 → 对比。
- **IO 用成熟 crate**：PNG/JPEG 解码编码不自己写；许可证需为 MIT/Apache 兼容。
- **CLI 参数手写解析**：M0 不引入 clap，减少依赖面。

## 错误处理

- 参数越界返回 `EngineError::InvalidParam`，不静默钳制。
- 解码失败返回 `IoError::Decode` 并保留原始路径。
- 未实现的 op 返回 `EngineError::Unsupported`，明确到 op 名称。

## 测试

- 单测：参数范围、op 生成、CLI 参数解析。
- 集成：`fixtures/` 里的小图完成编解码往返，像素差为 0（PNG 无损）。

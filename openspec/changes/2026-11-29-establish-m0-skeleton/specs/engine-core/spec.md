# engine-core 增量规范（M0）

## ADDED Requirements

### Requirement: 参数范围校验

系统 SHALL 在设置参数时校验范围，越界返回 `InvalidParam` 并说明 key 与合法区间，不得静默钳制。

#### Scenario: 曝光越界

- **WHEN** 调用方设置 `exposure.exposure = 9.0`（范围 -5..5）
- **THEN** 返回 `EngineError::InvalidParam`，消息包含 `exposure.exposure` 与范围

#### Scenario: 合法参数

- **WHEN** 设置 `exposure.exposure = 1.5`
- **THEN** 参数集保存该值，`build_ops` 产出包含 `Op::Grade` 的列表

### Requirement: op 列表驱动渲染

系统 SHALL 由 `Pipeline::build_ops` 生成唯一一份 op 列表，预览与导出共用；`Backend` 只消费 op 列表。

#### Scenario: 空管线

- **WHEN** 管线没有任何效果
- **THEN** `build_ops` 返回空列表，`run` 原样返回输入帧

#### Scenario: 未实现的 op

- **WHEN** 后端收到未实现的 op
- **THEN** 返回 `EngineError::Unsupported`，消息包含 op 名称

### Requirement: 编解码往返

系统 SHALL 对 PNG 做无损往返：解码后再编码，像素数据完全一致。

#### Scenario: PNG 往返

- **WHEN** 对 `fixtures/` 中的 PNG 执行解码 → 编码 → 解码
- **THEN** 两次解码得到的帧完全相等

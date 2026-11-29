# 任务：M0 骨架

## 1. 引擎

- [ ] 1.1 `ParamSpec` 范围校验返回明确错误
- [ ] 1.2 `Op::Grade` 的曝光曲线查表实现（线性 + 幂次）
- [ ] 1.3 `Op::Grade` 的对比度实现
- [ ] 1.4 `CpuBackend` 支持 `Grade` 与 `Resize`

## 2. I/O

- [ ] 2.1 PNG 解码/编码
- [ ] 2.2 JPEG 解码/编码（质量参数）
- [ ] 2.3 编解码往返测试（PNG 像素差为 0）

## 3. CLI

- [ ] 3.1 `lumicraft run <in> <out> [--exposure EV] [--contrast N]`
- [ ] 3.2 错误输出包含阶段与原因

## 4. 工程

- [ ] 4.1 `scripts/check.sh` 可跑通
- [ ] 4.2 `.githooks/pre-commit` 接入
- [ ] 4.3 CI 通过（Ubuntu + macOS）
- [ ] 4.4 本 change 双审并归档，增量 spec 并入 `openspec/specs/engine-core/`

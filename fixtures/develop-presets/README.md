# 显影预设最小复现夹具

V3-09 用这些**自造的最小样本**验证 `.lrtemplate` / `.xmp` 显影预设的读入与字段转换。
它们只含公开格式的最小字面量结构，不含任何第三方预设、照片或受保护素材，可入库。

> 限制：这些是按公开格式合成的最小夹具，不是从 Lightroom 真实导出的预设。真实导出文件
> 的处理版本取值、字段正负方向与响应曲线仍需在交付环境补样本核对；核对前只保证本范围
> 内的识别与转换行为，不冒充对不同 Lightroom 版本的完整兼容。

- `warm-develop.xmp`：合法显影预设，`PresetType=Normal` + UUID，含直接兼容（Exposure2012）、
  近似（Contrast2012/Vibrance）与无法转换（CameraProfile）字段。
- `per-photo.xmp`：含同样显影字段但带逐片绑定标记 `RawFileName`，应整份拒绝。
- `warm-develop.lrtemplate`：Lua 字面量表形式的同类预设。
- `no-version.xmp`：缺 `ProcessVersion`，只应放行 Vibrance/Saturation。

# C31 · 实施摘要 08 · 比较帧封包计费（2026-12-09）

## 本段做了什么

- `compare_frame` 的 IPC 租约从"只按 RGBA 像素字节"改为"按完整封包上界 = 像素 + 4B 头 + MAX_META_BYTES"，在分配前覆盖头／元数据／像素（D3、R14）。之前只按像素租，会低估封包实际驻留。

## 核查结论

- `encode_leased`（画布帧）已按完整封包字节（头+JSON+像素）租 `IpcCopy`，符合 D3。
- `preview_flow::execute_preview` 的 `PreviewFrame` 已按交付尺寸先租 `PreviewFrame`，符合 D3。
- LUT 冷读（`lut.rs`）与人物蒙版冷读（`archive/person_mask.rs`）已有 `External` 分项计费，raw 与展开表分别租、覆盖重叠；分析代理（`person.rs`）已计费。T11 的主要资源点既有实现已覆盖。

## 在途 / 未做

- **比较帧租约早退**：`compare_frame` 返回裸 `Vec<u8>`，`_lease` 在函数返回时归还，早于桌面桥接真正消费封包。画布帧用 `FramePacket` 携租约解决了这一点；比较帧要同样处理需改对外返回类型及桌面桥接收包回执（R02 的「不改帧格式但补消费回执」）。本段未改 API，早退仍存在，留待与桌面桥接接线时一并处理——按提案边界，若不能接入可观察的消费回执则先停下确认。
- T01 基准、T12/T13 定向组、T14 Release GUI、T15 交付、T16 归档未做。C31-01～04 不据此判定。

## 证据

- `c26_variants` 4/4、`frame_accounting` 既有测试、`./scripts/check.sh` = `all gates: ok`。

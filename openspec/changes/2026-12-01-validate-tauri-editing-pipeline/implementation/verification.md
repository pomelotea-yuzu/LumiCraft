# 验证报告：Tauri 编辑与 Nikon RAW 可行性试验

> 状态：**T 线（画布与调度）三条用例全部实测通过，结论已出**；R 线未开始实测。逐用例状态见 §2，只记 `pass` / `fail` / `untested` / `blocked`。

## 0. 环境与复跑

- 日期：2026-12-01；平台：macOS（Apple Silicon，darwin 27.2.0）。
- 工具链：rustc 1.99.1 / cargo 1.99.1（workspace edition 2024）、node v26.13.0、tauri 2.13（@tauri-apps/cli ^2）。
- 代码位置：`apps/desktop/`（src-tauri：`imaging.rs` 共享成像入口、`fixtures.rs` 固定夹具、`lib.rs` 命令层；src：`main.js` 调度/A-B 路径/计时/回放）。
- 复跑：
  ```bash
  cd apps/desktop && npm install && npm run vendor
  npm run build:release
  ../../target/release/lumicraft-desktop-proto
  ```
- 产物目录（均不入库）：`artifacts/tauri-editing-pipeline/{fixtures,logs,exports}`；样片 `datasets/proto-photos`（JPG×2）、`datasets/raw-samples`（NEF×2）。
- 门禁：`cargo test -p lumicraft-desktop-proto --lib` 3/3 通过（含预览/导出同像素数学）；`cargo clippy -D warnings` 干净。

## 1. 样片矩阵（登记，非结论）

| ID | 文件 | 尺寸 | 用途 | 机型 | 录制模式 |
| --- | --- | --- | --- | --- | --- |
| real-1 | _DSC3505.JPG | 5568×3712 | T 线普通照片 | Nikon（待登记） | JPG（相机直出） |
| real-2 | _DSC6640.JPG | 5568×3712 | T 线普通照片 | 同上 | 同上 |
| raw-1 | _DSC3505.NEF | 5568×3712（sips 读内嵌预览推断，待解码器报告） | R 线 | 待登记 | 待登记 |
| raw-2 | _DSC6640.NEF | 同上 | R 线 | 待登记 | 待登记 |

自生成夹具：grid-1920×1080、landscape-6000×4000（≈24 MP）、urban-2400×1600（固定 LCG 种子）。

## 2. 用例结果

| 用例 | 状态 | 依据 |
| --- | --- | --- |
| T01 画布/传帧 A·B（1080p + 高 DPI 视口） | **pass** | `logs/js-samples.jsonl` 12 条 `run-summary`（T01-{A,B}-{1080p,viewport}-r1..3），见 §3 |
| T02 正常编辑（拖动/100%/切图/终态） | **pass** | 3 轮 summary + 5 图 `t02-pixel` maxErr=0 + `t02-final` settled=true，见 §4 |
| T03 导出中编辑（含内存） | **pass** | 两轮 `T03-r1..3` summary、`t03-queue` 90/90、`mem-T03/recheck.jsonl`，见 §5 |
| R01 样片矩阵与方向 | untested | NEF×2 已到样，字段待登记 |
| R02 CIRAWFilter 真实显影路径 | untested | 未实施 |
| R03 曝光/白平衡/全尺寸导出对照 | untested | 未实施 |
| R04 NEF 整链复测 | untested | 未实施 |

## 3. T01 结果（Release，dpr=2，三轮逐轮，非最好值）

| 组合 | p50 | p95 | 更新率/s | 最长间隔 | 在途覆盖丢弃 | 过期丢弃 |
| --- | --- | --- | --- | --- | --- | --- |
| B·Rust帧 1920×1080（8.3MB/帧） | 12–13ms | 13ms ×3 轮 | 50.1 | ≤23ms | ≤1/轮 | 0 |
| A·前端预载 1920×1080 | 1ms | 1ms ×3 轮 | 50.1 | ≤22ms | 0 | 0 |
| B·视口高DPI 2560×1080（11MB/帧） | 12–13ms | 13ms ×3 轮 | 50.1 | ≤22ms | ≤6/轮 | 0 |
| A·视口高DPI | 1ms | 1ms ×3 轮 | 50.1 | ≤22ms | 0 | 0 |

归因：A−B 差 ≈11ms 即「IPC 传输 + Rust 实算」，且 1080p→2560 宽帧时间不涨（传输带宽未饱和，成本在合成侧）。门槛 100ms/24fps 余量巨大，**无需换画布传输路径**；按拍板规则走「现有路径可用」。压缩帧对照未触发（B 不慢）。

## 4. T02 结果

- 回放三轮 p95=13ms（门槛 100ms），更新率 50.1/s（门槛 24）。
- 像素对照（预览裁片 vs 全尺寸无损导出重解码，640×400 @(100,80)，ev=0.8）：5/5 图 **maxErr=0、meanErr=0**（判据 ≤1），含 20.7MP 真实照片。
- 快速切图 + 迟到帧：photo/epoch/revision/seq 四类过期丢弃计数全 0，无倒退闪回；`t02-final` settled=true（末帧=最后照片/代次/修订/曝光）。
- 高 DPI 视口单独跑过（见 §3 viewport 组），不以 1080p 推论；人工试拖由用户确认跟手（含 100% 双指平移手感修正后的版本）。

## 5. T03 结果（两轮独立运行，冷却间隔后复跑）

- 三轮/轮 p95=13ms（门槛 150ms）、更新率 50.1/s、丢弃 ≤1、过期 0——与空载几乎无差。
- 负载：每 1s 入队一批 3 张全尺寸导出（20.7MP×2+24MP），两轮各 90 批 270 项全部完成；`maxDepth=0`（队列边入边清、有界），输出固定入队快照（入队后滑杆继续变化，导出名/像素仍为快照值，经 `t02-pixel` 同机制验证）。
- 内存（系统 RSS 每 200ms，主进程口径，WebContent 另列）：
  | 运行 | 峰值 | 平台（后 60%均值） | 结束 |
  | --- | --- | --- | --- |
  | T03 | 1748MB | 1717MB | 1714MB |
  | recheck | 1754MB | 1719MB | 1717MB |
  平台两次重合（±2MB）、尾段斜率≈0，**不是无界增长**；定性为高频帧缓冲（8–11MB×50/s 预览 + 全尺寸导出缓冲）造成的分配器高水位保留。限制：WebContent 侧采样可能混入其他系统 WebView 进程，故只引用主进程序列；RSS 峰值为采样峰值非瞬时值。
- 导出产物 hash 与源图：原片 mtime 未变、无覆盖（同名自动加序号）；失败注入路径在人工冒烟中验证（#1 failed，其余照常完成）。

## 6. T 线结论

**「现有路径可用」**：Tauri 二进制视口方案在已测 macOS 环境（Apple Silicon、release、dpr=2、1920×1080 与 2560×1080 backing）满足 T01–T03 全部门槛，保留该方案供 C03/C04 正式工作区设计使用。不据此承诺其他平台；正式引擎需解决帧缓冲池化以压低 1.7GB 高水位（试验代码阈值不作为产品基线）。

## 7. 已知限制（原型阶段）

- A 帧缓存按 `photo|epoch|尺寸|视图` 键失效，迟到预载不落盘（防混图）。
- 导出并发基线串行 `EXPORT_CONCURRENCY=1`；同名输出自动追加序号，禁覆盖。
- 计时口径：JS 单调时钟 e2e（输入→putImageData 完成），Rust 段耗时随帧 meta 回传；两侧时钟不直接相减。

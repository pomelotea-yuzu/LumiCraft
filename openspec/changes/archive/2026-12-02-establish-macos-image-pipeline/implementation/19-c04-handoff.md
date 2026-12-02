# 19 · C04 接口交接（任务 7.6）

日期：2026-12-02。状态：可交接，**不表示 C03 已支持裁剪／渐变／存档**。
入口：`crates/lumicraft-service`（普通 Rust，无 Tauri 类型）与桌面壳 `apps/desktop/src-tauri/src/production.rs`。
实测口径见 [验证矩阵](verification.md)。

## 1. 调用链与最小例子

```rust
use lumicraft_core::{ParamValue, PixelRegion, RenderTarget};
use lumicraft_service::{EditorService, ExportSpec, OutputFormat, ViewportSignature};

let service = EditorService::new();
let info = service.open(std::path::Path::new("photo.NEF"))?;   // 只读、按内容探测、建立身份
service.set_param("exposure.ev", ParamValue::F32(0.5))?;      // 只写草稿
let snapshot = service.commit()?;                              // 确认快照，导出只认它

let vp = ViewportSignature { width: 1920, height: 1080, dpr_milli: 2000, pan_x: 0, pan_y: 0 };
let decision = service.request_preview(1, vp, RenderTarget::Fit { width: 1920, height: 1080 })?;
// decision = Start(task) 或 Queue(task)：到时执行 task，再把结果交回 complete_preview
let task = match decision { Start(t) | Queue(t) => t };
let frame = service.execute_preview(&task)?;
let completion = service.complete_preview(task.token, Ok(frame)); // 丢弃过期帧／提升 pending

let spec = ExportSpec { snapshot, format: OutputFormat::Png, target: out_dir.join("a.png") };
let task = match service.submit_export(spec)? { Accepted(t) => t, Busy => return };
let report = service.run_export(task.id)?;                      // 可放后台线程
```

桌面页的可跑版本见 `production.js`：原生文件选择 → `prod_open` → `prod_set_params` / `prod_commit`
→ `prod_preview`（二进制帧）→ `prod_export` / `prod_cancel_export` → `prod_diagnostics`。

## 2. 稳定契约

| 项 | 交接内容 |
| --- | --- |
| 源验证时点 | 打开时一次读入并算 SHA-256，探测／身份／解码共用同一份不可变字节；预览可复用会话缓冲；**导出执行前** `reopen_and_verify`，不匹配报 `io.identity.source_changed`；缓存不豁免重验。 |
| 稳定参数 key | `exposure.ev`（f32，EV，[-5,5]，默认 0，两源可用）、`color.temperature`（f32，[-1,1]，默认 0，**仅 RAW**）、`color.tint`（同，**仅 RAW**）。发布后不改名；语义变化 bump `ImageVersions.engine`／`raw_mapping`，不静默复用旧值。 |
| 参数单位 | 色温是 **mired 空间偏移**（正=暖），色调是原生 tint 单位偏移（正=品红）；`filter.exposure` 不是纯线性增益（+1EV 实测 ×2.2171），不要把 RAW EV 与普通图 `2^EV` 当成同观感。 |
| 快照身份 | `ImagingSnapshot::imaging_id()` = 源内容 + 源类型 + 四版本 + 按 key 排序的有效参数；`revision` 不进身份。目标几何（尺寸/区域/DPR/平移）不进快照。 |
| 计划 | `RenderPlan::compile(&snapshot, target)`：`imaging_id` 跨目标恒定，`plan_id` 含目标。100% = `RenderTarget::Region(PixelRegion{x,y,width,height})`，**半开区间**，坐标是方向校正后未裁剪的全尺寸网格；`Fit` 只缩不放。 |
| 草稿／提交 | `set_param` 只改草稿；`commit` 固定快照并递增 revision；导出任务入场即冻结快照、`SourceRef`、路径与输出规格，之后改草稿／切图都不改旧任务。 |
| 安全导出 | 同目录 `create_new → write → sync_all → hard_link → remove_file`；已有目标／软硬链别名报 `io.publish.target_exists`；单项在途，第二项 `service.busy.export`；取消截止点是 `hard_link` 成功，之后返回 `too-late`。 |
| 错误映射 | `ServiceError::stable_code()` 保持 io 的 `io.<stage>.<code>`；服务新增 `service.busy.*`／`service.cancelled.*`／`service.budget.*`／`service.stale.*`／`service.fault.*`。`Display` 不含路径、EXIF 或像素。 |
| 预算 | `BudgetConfig` 分项：源字节、工作图、预览帧、IPC、编码、导出槽；`BudgetLease` 离开作用域归还。进程内计数，不是 RSS 保证。 |
| 帧协议 | `4B LE 长度 + JSON + RGBA8`，`color_space="srgb"`，带 source/view/edit/seq/plan_id/accepted；前端验长度与口径，旧帧与 `accepted=false` 丢弃；全尺寸成片不走 IPC。 |
| 诊断 | `EditorService::trace_events()`／`trace_summary()`／`cache_stats()`／`budget_snapshot()`；桌面 `prod_diagnostics` 带 `MEMORY_BOUNDARY` 与 `IPC_BOUNDARY`。 |

## 3. C04 自己负责的部分

- 工作区存档、文档 schema、保存事务、撤销／自动保存、原片重定位与源变化提示。
- 裁剪后的坐标体系：C03 的 100% 坐标是**未裁剪全尺寸网格**；C04 引入裁剪后必须定义自己的映射，不要把裁剪区域写回 C03 快照。
- 渐变的像素一致性与正式调色 UI；C05 再收敛观感与范围。C03 的三个验证滑杆不是正式调色面板。
- 批量导出／组图（C11）、GPU 后端、其他平台、安装包与发布性能指标（C12）。

## 4. 剩余风险

1. V21／V22 未做 Release GUI 手测与采样，默认预算来自设计估算而非产品承诺；C04 接线后按同一采样卡复测。
2. RAW 显影依赖 Apple 框架；平台解码器版本漂移会改变观感，`RawInfo.decoder_version` 与 `raw_mapping` 版本必须随诊断留存。
3. 扩展高光与负值在工作图里保留，但交付 PNG/JPEG 是 8-bit；质感调校属于 C05，不要靠放宽 C03 输出门槛解决。
4. 缓存只覆盖工作图，不做计划输出缓存；C04 若加帧缓存，键必须另含区域、尺寸、取样与色彩，且不能让命中绕过源核对。

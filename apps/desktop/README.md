# apps/desktop · Tauri 应用

当前为**验证原型**（change `2026-12-01-validate-tauri-editing-pipeline`），仅 macOS，用于验证
Tauri + Rust 实时编辑链路与后续 RAW 接入，不是正式编辑器。

## 运行

```bash
cd apps/desktop
npm install && npm run vendor     # 前端依赖与 @tauri-apps/api 拷贝
npm run build:release             # Release 构建（性能验收口径）
../../target/release/lumicraft-desktop-proto   # 启动 Release 原型
# 或开发调试：npm run dev（debug 构建，性能数据不作数）
```

## 结构

```
src/                无打包器前端：main.js（调度/A-B 帧路径/计时/回放）
  vendor/           @tauri-apps/api 拷贝产物（生成物，不入库）
src-tauri/          Rust：imaging.rs（共享成像入口）、fixtures.rs（固定夹具）、
                    lib.rs（preview/export_batch/report_samples 命令）
scripts/            vendor.mjs、make-icon.mjs（占位图标生成）
```

## 数据与产物（均不入库）

- 真实照片放 `datasets/proto-photos/`（JPG/PNG，自动登记为 `real-*`，EXIF 方向在登记时应用）。
- 自生成夹具与全部导出、trace、采样日志写 `artifacts/tauri-editing-pipeline/`。
- 导出禁止覆盖：同名自动追加序号；预览与导出共用 `imaging::expose_region_to_rgba`。

## 原型约定

- 帧格式：紧凑 sRGB RGBA8（Alpha=255），`tauri::ipc::Response` 携带
  4 字节 LE 元数据长度 + JSON 元数据 + 像素；前端固定 `Uint8ClampedArray → ImageData → putImageData`。
- 调度：每窗口最多一个在途 + 一个可替换待处理预览；帧标记照片/代次/修订/序号。
- 导出并发基线串行（`EXPORT_CONCURRENCY = 1`），支持注入单项失败。

正式化时（M5）按归档结论重写；命令与 MCP 工具同名同参的约定届时生效。

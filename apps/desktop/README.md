# apps/desktop · Tauri 应用

当前为**验证原型**（change `2026-12-01-validate-tauri-editing-pipeline`），仅 macOS，用于验证
Tauri + Rust 实时编辑链路与预先显影的 Nikon RAW 样片，不是正式编辑器。

## 运行

```bash
cd apps/desktop
npm install && npm run vendor     # 前端依赖与 @tauri-apps/api 拷贝
npm run rawdev                    # 仅复跑 RAW 验证时需要构建 Swift 显影桥
npm run build:release             # Release 构建（性能验收口径）
../../target/release/lumicraft-desktop-proto   # 启动，直接进入编辑器工作区
# 或开发调试：npm run dev（debug 构建，性能数据不作数）
```

启动即空白态，用「打开照片…」选图；不带原型页跳转。开发取证开关：

- `LUMICRAFT_AUTOOPEN=<原片绝对路径>` 启动时自动开图（走与面板相同的 `prod_open`）。
- `LUMICRAFT_DEV=1` 显示 C02 原型跳转与诊断按钮；默认隐藏，不与用户主操作同层。

## 结构

```
src/                无打包器前端：main.js（调度/A-B 帧路径/计时/回放）
  vendor/           @tauri-apps/api 拷贝产物（生成物，不入库）
src-tauri/          Rust：imaging.rs（共享成像入口）、fixtures.rs（固定夹具）、
                    lib.rs（preview/export_batch/report_samples 命令）
scripts/            vendor.mjs、make-icon.mjs（仅原型占位，不写正式图标）、build-candidate.sh（从 src-tauri/icons/icon.png 派生）、rawdev.swift（显影桥）
```

## 数据与产物（均不入库）

- 真实照片放 `datasets/proto-photos/`（JPG/PNG，自动登记为 `real-*`，EXIF 方向在登记时应用）。
- 经许可的 RAW 样片放 `datasets/raw-samples/`；原型启动时调用显影桥处理前两张 NEF，再以试验 PNG 登记为 `nef-*`。
- 自生成夹具与全部导出、trace、采样日志写 `artifacts/tauri-editing-pipeline/`。
- 导出禁止覆盖：同名自动追加序号；预览与导出共用 `imaging::expose_region_to_rgba`。

## 原型约定

- 帧格式：紧凑 sRGB RGBA8（Alpha=255），`tauri::ipc::Response` 携带
  4 字节 LE 元数据长度 + JSON 元数据 + 像素；前端固定 `Uint8ClampedArray → ImageData → putImageData`。
- 调度：每窗口最多一个在途 + 一个可替换待处理预览；帧标记照片/代次/修订/序号。
- 导出并发基线串行（`EXPORT_CONCURRENCY = 1`），支持注入单项失败。

正式实现从 M1 的 C03/C04 开始。见[实验结论](../../docs/knowledge/desktop-editing-feasibility.md)和[首版架构](../../docs/architecture/2026-12-01-macos-editor-architecture-v1.md)；原型命令、临时 PNG 和帧封包不作为产品 API。

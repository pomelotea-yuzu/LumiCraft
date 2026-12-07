# C25 · 扩展读片兼容 · 交接

日期：2026-12-07。状态：**已实施并完成交付方实机闭环；T01–T10 全部完成**。`C25-01～04` 均有自动化与真 GUI 证据，门禁全绿。本 Change 只扩展静态 HEIC 与星空堆栈 TIFF，RAW 只做一张既有 NEF 回归；不据此改判 C12 或替代 C24 正式安装包放行。

## 交付内容

- 读片探测按内容分流静态 HEIC、普通 TIFF 与 RAW；相机 Make／EXIF 不再单独构成 RAW 证据。HEIC 在 macOS 适配层用同一主项索引读属性和像素，完成方向、P3→扩展线性 sRGB 的规范化；TIFF 按已锁定的 16-bit uint、无压缩、单主图 RGB 路径保真进入工作图，浮点／多页／语义不明变体明确拒绝。
- 单张、显式多张、文件夹三个原生入口共用同一读片接纳条件；正式工作图成功后才发布会话。目录清单与缩略图不冒充正式帧，无法安全取小图时沿用占位。
- D4 预算接缝补齐限长读、可控副本记账、分配前 `Work` 预留及工作图租约连续移交；硬超限与暂时挤占分开，后者可重试且不标坏。
- T09 暴露并修复单图导出请求为 0 张的真实缺陷：服务单图仍不展示照片栏，但保留一项导出用工作区，回执带组编号与当前图编号，前端导出面板据此冻结确认快照。

## 证据

- T01–T04、T06–T08：见 [implementation/01](implementation/01-t01-samples.md) 至 [implementation/04](implementation/04-directed-automation.md)。
- T09／T10：见 [implementation/06](implementation/06-t09-t10.md)。真 GUI `artifacts/c25-verification/t09-gui.json` **38/38**；三份代表原片均打开、调整、重开、全尺寸独立读回，同构建两份成片逐字节一致；`./scripts/check.sh` **all gates: ok**。
- Release：`target/release/lumicraft-desktop-proto`（2026-12-07 最终重建）。成片归集 `artifacts/c25-verification/t09-exports/`；夹具与本机证据不入库。

## 支持边界

对外只承诺：静态 SDR HEIC（含实测 grid 主项，P3／sRGB）、实测 16-bit uint 无压缩单主图 RGB 堆栈 TIFF（无 ICC 按 sRGB）、既有 NEF 回归。不支持 HDR／Live Photo、HEIF 通用兼容、通用 TIFF／浮点／多页、新增 RAW 机型或录制模式，不在本 Change 验证的组合不因归档改判。

## 接手点

- C26 若做多方案，继续从 `export_ui.js`／`export_controller.js` 的范围模型接入；单图一项工作区已能复用，不要把展示照片栏的职责塞回服务。
- 真实格式的更多变体、导入 GUI、桌面重试按钮接线与跨构建对照仍不在本 Change 内。
- 增量规范已并入 [macos-image-pipeline](../../specs/macos-image-pipeline/spec.md)，并完成 BR01 标题层级纯格式修正。

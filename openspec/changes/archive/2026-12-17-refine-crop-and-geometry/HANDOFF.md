# V3-07 · 裁剪与几何 · 交接

日期：2026-12-17。状态：**几何模型、成像取样、存档兼容、服务求解、正式工具入口与草稿确认完成，全量门禁 `all gates: ok`；正式 Release 真机入口走查 11/11（10 通过 + 1 项如实受限）**。本 Change 不改判其他 Change 的未测状态，不 push、不打 tag。

## 交付内容

- 新增带版本的 `FrameExtras` 构图段：`flip_h/flip_v`、双轴透视 `(u,v)/(1+pu+qv)`、长宽、缩放、位移、裁切/保留空白，全整数千分刻度、统一范围与合法性校验。叠加到固定未裁网格上，`FrameGeometry::{grid_of,new}_extras` 正逆映射与有效四边形随之变换；中性段归一为缺段，旧 `framing+crop` 路径逐字节等价。
- 新段贯通 `ImagingSnapshot`/`ImageRecipe`/`Exec::Composition` 与三步取样路径；透视足迹先与有效四边形求交再反投（审阅 R2）；执行快路、块缓存足迹、quarter-only 取样均改为认扩展段，修掉"扩展段落 1:1 快路致变换丢失/空白变不透明"的实缺陷。PNG 透明、JPEG 白底由取样 alpha 自然派生。
- 存档 schema v15 / engine 标签 0.16.0，`imaging_engine()` 归一到基础语义，显影键与已有显影/位置附件引用稳定（审阅 R4）；新段进内容与成像身份、不进显影键；档库白名单纳入 v15，未知段版本先拒绝。
- 正式「裁剪与几何」工具：翻转、双轴透视、长宽、缩放、位移、空白策略、成片检查、比例与裁框；整次构图作为一份草稿只在「完成」确认一步，取消恢复进工具前取景，离页/撤销/关窗前先落定草稿（审阅 R1）。`prod_compose` 纯几何求解、`CompositionWire.frameExtras` 供前端同一映射、前端 `geometry.js`/`crop_controller.js` 纯逻辑与后端同公式。

## 证据

- 门禁：`./scripts/check.sh` = `all gates: ok`（Rust workspace + clippy -D warnings + fmt + node 353 + hygiene）。
- 核心：`frame_extras` 6 项、`FrameGeometry` V3-07 4 项、exec 方向夹具（水平翻转镜像、分带一致、空白 alpha=0）2 项、plan 身份/版本 3 项、档库往返 1 项，全绿；core 全量 326+ 通过。
- 前端：node 353/353（`geometry` 往返、`crop_controller` 草稿/同批/取消/归一）。
- GUI：`artifacts/v3-07-verification/gui/v3_07_acceptance.py`，Release 二进制 `target/release/lumicraft-desktop-proto`，结果 `result.json` 11/11。正式入口真 JPEG 进工具、控件可见、水平翻转+完成落 schema v15 与 `frame_extras.flip_h=true`、取消后 revision 不变且无 flipV、检查成片切换通过。

## 支持边界与未测

- 透视/长宽/缩放/位移数值框的真机 AX 设值受焦点与输入法限制，记 SKILL-LIMITED；由 core exec 方向夹具（翻转、分带、空白透明）与前端单测覆盖，不冒充真机通过。
- 真 RAW 上逐格实时透视拖动、导出 PNG 透明边/JPEG 白底的像素级回读、跨版本构图对照未逐项真机走查，由成像链路单测与 GUI 入口走查替代并如实标注。
- 自动透视求解、引导线求值与生成式扩图不在本次范围（见 proposal）。

## 接手点

- V3-08 光色工具与查找：`prod_compose` 已稳定的 framing/crop/frameExtras 同批落地契约可继续使用；新段 schema v15 与档库白名单已在 `plan.rs`/`archive.rs` 落位。
- V3-11/17 选区与形变：`grid_to_source`/`source_to_grid` 现在是叠加扩展段后的 S↔G，位置相关编辑仍锚在源网格 S；改构图后笔迹/蒙版跟随由映射保证，新增形变工具须走同一几何。
- 性能：透视取片的分带足迹已统一估算与取样同源；大图连续透视的实时预算未按第五块逐项测量，留待后续 Change 实测。

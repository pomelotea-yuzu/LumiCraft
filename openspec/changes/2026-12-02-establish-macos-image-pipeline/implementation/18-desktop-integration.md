# 18 · 第 6 节：桌面接入与诊断（6.1–6.3）

日期：2026-12-02。状态：**接线完成，单测与门禁通过**；V21／V22 的 Release 手测结论仍由 7.x 填。
落点：`apps/desktop/src-tauri/src/production.rs`、`apps/desktop/src/production.{html,js}`、
`crates/lumicraft-service/src/{frame,trace}.rs`。

## 1. 生产路径与原型路径分开

C02 原型页（`index.html` / `main.js` / `imaging.rs` / `fixtures.rs`）保留为复现资料，顶部加了
指向 `production.html` 的入口；**生产验证页不调用原型的 `Photo` 缓存、夹具或预生成 RAW PNG**。
`prod_open` 直接把用户选定的路径交给 `lumicraft_service::EditorService::open`，
普通图与 RAW 都走同一条 io 规范化／显影链，JS 侧没有曝光、方向或颜色计算。

桌面壳新增依赖 `tauri-plugin-dialog`（`dialog:allow-open` 权限），原生文件选择由前端
`plugin:dialog|open` 触发，只回传路径字符串；Rust 侧失败只回 `stable_code`，不含路径。

## 2. 6.1 最小闭环

| 操作 | 命令 | 行为 |
| --- | --- | --- |
| 打开 | `prod_open` | 会话身份、实际格式、方向后尺寸；失败不改当前会话 |
| 验证参数 | `prod_set_params` | 只写 C03 三个冻结 key，越界／非有限由服务拒绝 |
| 确认快照 | `prod_commit` | 返回 `imagingId`／`revision`／全尺寸 `planId`；未确认时导出被拒 |
| 观察 | `prod_preview` | 适窗 `Fit`、100% `Region(半开区间)`；物理像素框，DPR 只入视口签名 |
| 保存 | `prod_export` | 单张后台任务；第二项返回 `service.busy.export`，不排无界队列 |
| 取消 | `prod_cancel_export` | 截止点前 `pending`，成功后 `too-late` |
| 错误 | 页面红字 + 稳定码 | 下一次成功或打开新图即清除；旧请求的错误不会覆盖当前画面 |

没有工作区存档、撤销、正式调色面板或批量导出——那些属于 C04／C05／C11。

## 3. 6.2 帧协议

`lumicraft-service::frame` 是可移植的纯 Rust 模块（没有 Tauri 依赖），协议：
`4 字节小端元数据长度 + JSON + 紧凑 RGBA8`。元数据带
`version/sourceId/viewGeneration/viewport/editGeneration/seq/planId/宽高/colorSpace/accepted/render_us`。

- Rust 侧编码前校验尺寸与像素长度；前端解码校验头部、长度、版本、`srgb` 口径和帧尺寸不超画布。
- `accepted=false` 的帧由前端丢弃；源、视图代次、编辑代次或序号不合也丢弃。
- 控制消息只有小参数；全尺寸成片由服务直接写盘，从不走 IPC。
- 执行失败也把票交还状态机（否则一次失败会让后续请求永远卡在待处理槽）——这条在接线时
  发现并修掉。`frame::tests` 钉住截断、错长度、错色彩空间与往返。

## 4. 6.3 观测

`lumicraft-service::trace` 记录 `open / identity / cache / decode / raw_develop / execute /
output / encode / publish`，前端只回 `ipc` 与 `draw` 两个时间点。每条事件带 source 短标识、
frame seq、task id、微秒数与脱敏 detail；`prod_diagnostics` 暴露分项计数与按阶段聚合。

两个边界写进诊断 JSON 与日志，不拿计数冒充测量：

- `MEMORY_BOUNDARY`：预算是进程内分项计数；平台解码器与 `WebContent` 的内存不可归属。
- `IPC_BOUNDARY`：JS 的 `performance.now()` 与 Rust 的 `Instant` 不同钟，只能记先后关系，
  不能相减成端到端耗时。

日志默认只写 source 代号、任务号、文件名和稳定码；不写路径、EXIF、像素或原片内容。

## 5. 验证与未做

`cargo test -p lumicraft-service` 29 通过（新增帧协议 3 条、观测 2 条）；
`cargo test -p lumicraft-desktop-proto` 6 通过（新增协议口径 1 条）；
`node --check production.js` 通过；`./scripts/check.sh` 全绿。全仓 **197 通过 / 0 失败 / 21 ignored**。

尚未执行的部分，不应在本节被当成通过：

- V21：本机 Release 从桌面页手选真实 NEF 与普通图、改参数、切适窗／100%、导出后重开成片。
  需要人在 GUI 里点选，本轮只完成接线与编译验证。
- V22：≥5 次冷开、≥20 次暖请求、≥3 轮重叠窗口的原始指标与分位数；7.4 按矩阵复跑。
- V16 的 RAW 白平衡换轴缓存验证同样等真 NEF 手测，不能用普通图替签。

下一步 7.1–7.7：按验证矩阵逐项执行，填 `implementation/verification.md`，交 C04 接口表，
跑严格校验与门禁，确认可移植 CI 侧没有平台依赖扩散后再归档。

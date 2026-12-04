# C06 · 任务

从 T01 开始；T02、T04、T05 可分别推进，T06 汇合三者，桌面从 T07 接入。用[设计](design.md)查实现边界，用[增量规范](specs/composition-and-color-tools/spec.md)查验收判据；任务不另抄判据。

## A · 文档和坐标

- [x] **T01｜定义编辑数据与补丁。** 在 core 增加有类型的构图、曲线和颜色混合字段，统一结构校验、稳定标识和中性归一化；在 service 接入 `EditPatch`／`EditLedger`。**交出：** 默认文档、有效补丁、同批拒绝与规范化测试；不在此任务实现源边界计算或读库迁移。D3 · C06-05。（2026-12-04 完成：schema 2、`Framing`／`Curves`／`ColorMix`、四个新补丁与同批校验见 [implementation/01-document-and-patch.md](implementation/01-document-and-patch.md)；非零细转的 G 与 v1 读回分别留 T02／T03，门禁全绿）
- [x] **T02｜实现构图几何。** 在 core 定义 S/G/O 变换、四分之一转、两点角度、裁框约束和取样范围；提供给存档、执行与桌面共用的尺寸及映射描述。**交出：** 不依赖 GUI 的正逆映射、裁框求解和源范围校验。依赖 T01。D1 · C06-01。（2026-12-04 完成：`geometry.rs` 四层坐标、拉水平、整数转框、`fit_crop`／`reframe_crop` 与文档校验接线见 [implementation/02-composition-geometry.md](implementation/02-composition-geometry.md)；像素级空角与取样判据留 T06，门禁全绿）
- [x] **T03｜接入存档版本与续编。** 在 archive/save 接入 v1/v2 的完整版本组合、先校验后迁移和封档，统一调用 T02 的几何校验；扩展现有旧档和 ledger 测试。**交出：** 合法旧档可编辑，坏档即使重试也不覆盖的回归入口。依赖 T01/T02。D3 · C06-05。（2026-12-04 完成：版本组合表、v1 `LegacyDocument` 迁读、`SchemaMismatch`／`VersionCombination` 封档与写侧不变量见 [implementation/03-archive-versions.md](implementation/03-archive-versions.md)；ignored 真样片只改断言未跑，门禁全绿）

## B · 成像执行

- [x] **T04｜实现曲线算子。** 实现总曲线、分通道点曲线和中性旁路，使用 core 的合成灰阶和扩展值验证其数值行为。**交出：** 可插入共享计划的曲线步骤及专项单测。依赖 T01。D2 · C06-02。（2026-12-04 完成：`color.rs` 传递函数、`curve.rs` 查表算子、`SampleStage` 接进四条采样路径见 [implementation/04-tone-curves.md](implementation/04-tone-curves.md)；计划字段与 `imaging_id` 留 T06，门禁全绿）
- [x] **T05｜实现颜色混合算子。** 接通色域环、三轴计算和低色度衰减，使用 core 的合成色块验证隔离与过渡。**交出：** 可插入共享计划的颜色混合步骤及专项单测。依赖 T01。D2 · C06-03。（2026-12-04 完成：`mix.rs` 八段环、平滑互补权重、按剩余量变动与色度闸门，差值回写保住扩展值；`ColorSteps` 把曲线与混合接进同一条采样链见 [implementation/05-color-mix.md](implementation/05-color-mix.md)；计划字段与 `imaging_id` 留 T06，门禁全绿）
- [x] **T06｜把新编辑接入预览与导出计划。** 在 `ImagingSnapshot`／`RenderPlan` 接上两组颜色和构图，保留零角快路，接入 90° 和细转的取片、缩采样及 PNG 分带；处理透明度、源块足迹和预算租约。**交出：** 同一确认快照可走预览与导出，不依赖桌面生成几何；同一工作图缓存口径保持。依赖 T02/T04/T05。D2/D4 · C06-04。（2026-12-04 完成：快照与计划携带构图／曲线／混合并进 `imaging_id`，零角走 C05 原路径；反投取样器分 90° 整数与细转双线性，Fit 先取样后平均，分带足迹入预算；PNG 有旋转即 RGBA。见 [implementation/06-plan-and-rotation.md](implementation/06-plan-and-rotation.md)；真样片证据留 T11／T12，门禁全绿）

## C · 生产工作区

- [x] **T07｜打通几何回执与视口。** 在生产 IPC 和前端帧门禁同步已确认／候选几何，先有同代尺寸再请求 100% 取片；接好 `CropView`、前后对比和切图失效。**交出：** 新会话首帧、视图切换、旧帧及旧映射拒绝的协议回归。依赖 T02/T03/T06。D1/D3/D4 · C06-04/05。（2026-12-04 完成：`CompositionWire` 回执（G/O/四角/构图身份）＋`request_preview_composed` 同代核对，`FrameMeta` v2 携带构图；前端 `geometry.js` 管映射、`frame_gate` 拒旧构图、切图作废旧尺寸。见 [implementation/07-geometry-receipt.md](implementation/07-geometry-receipt.md)；真 GUI 复核留 T12，门禁全绿）
- [x] **T08｜上线画布构图工具。** 接裁框与比例、左右旋转、两点拉水平、角度数值、重置及取消；适配原有渐变把手。**交出：** 构图草稿、确认和撤销可在现有画布闭环。依赖 T07。D1/D3 · C06-01/05。（2026-12-04 完成：`prod_compose` 把旋转／角度／拉水平／比例／重置解成「构图角+裁框」一对，前端按同批补丁提交；工具条与拉水平手势上线，比例锁在转 90° 时交换横竖。顺手修掉 `reframe_crop` 粗比无解。见 [implementation/08-crop-tool.md](implementation/08-crop-tool.md)；真 GUI 复核留 T12，门禁全绿）
- [x] **T09｜上线曲线编辑。** 在右栏接通道切换、点的增删和精调、重置；图形及点值由同一候选文档驱动。**交出：** 曲线控件与确认值回读，不另设编辑历史。依赖 T04/T07。D2/D3 · C06-02/05。（2026-12-04 完成：`curve_editor.js` 四通道页签、折线图、点增删拖动与数值精调、单通道／全部重置；点值一律从候选文档回读，补丁走 `kind="curve"`。见 [implementation/09-curve-editor.md](implementation/09-curve-editor.md)；真 GUI 复核留 T12，门禁全绿）
- [x] **T10｜上线颜色混合面板。** 在右栏接具名色域、三轴滑块和数值精调、单色域及整组重置，复用现有控件与手势队列。**交出：** 色域切换和控件值从文档回读。依赖 T05/T07。D2/D3 · C06-03/05。（2026-12-04 完成：`color_mix_panel.js` 八域页签与三轴滑块／精调／单轴复位，页签与控件值一律从候选文档回读；线上 `kind="mix"` 单域补丁转 `EditPatch::ColorBand`，整组重置八条同批一个修订。见 [implementation/10-color-mix-panel.md](implementation/10-color-mix-panel.md)；真 GUI 复核留 T12，门禁全绿）

## D · 验证与交付

- [x] **T11｜合并自动化证据。** 复用 `composition_pixels`、`shared_targets`、存档、预算与帧门禁回归；在同一 C06-04 对照中复用 C05 的真 RAW 输入与测试入口，不为两组颜色另采一轮。用已有注入点覆盖预算和取消分支；只补跑受影响的 ignored，将新增前端用例纳入 Node 门禁。依赖 T03/T06/T07–T10。C06-01…05。（2026-12-04 完成：新增真 RAW C06-04 对照与构图＋两组颜色的预算/取消注入用例；15 条受影响 ignored 专项实跑全过，默认门禁 453 passed／Node 56 条。证据汇总见 [implementation/11-automated-evidence.md](implementation/11-automated-evidence.md)；io 层未受影响的 ignored 与 GUI 支路如实不代签）
- [x] **T12｜走一次生产构建主路径。** 交付方在同一 macOS Release 用真实风景走构图与两组调色 → 前后对比／撤销 → 重启同位置续编 → 单图 PNG，只补自动化未覆盖的交互。**交出：** `implementation/verification.md` 每个主题一行「编号 → 结果 → 命令或证据路径」，合并 T11 证据，原始产物留在 `artifacts/`，不另写矩阵或任务报告。依赖 T08–T11。C06-01…05。（2026-12-04 完成：真 RAW 在生产页右转 90°、曲线端点 2900、蓝域饱和度 49；对比禁用、撤销 r4→重做 r5、真进程重启回到 r5；导出 3712×5568 RGBA alpha 全 255。T12 反馈后合并混色读数与精调为同一输入框并重建 Release。逐项证据见 [implementation/verification.md](implementation/verification.md)；系统级拖拽类手势仍未测，如实标注）
- [x] **T13｜门禁、交付与归档。** 全部必验项有证据且 `./scripts/check.sh` 通过后，记录构建位置、启动方式和已知限制；并入增量规范、更新索引和路线图链接并归档。缺环境或证据记 `blocked`／`untested`，不提前勾选，不请用户代测。依赖 T11/T12。（2026-12-04 完成：门禁 453 passed／0 failed／38 ignored、Node 56/56；新增 `composition-and-color-tools` 主规范并合并 `nondestructive-workspace` 两条 Requirement，更新 specs/changes 索引、路线图、AGENTS.md 与 C05 后续入口；change 移入 archive 并写 [HANDOFF.md](HANDOFF.md)。未测项按实登记：系统级拖拽手势、B11/B12/L02、io 层未被影响的 ignored，不因归档改判）

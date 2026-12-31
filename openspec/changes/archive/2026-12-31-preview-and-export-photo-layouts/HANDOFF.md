# V4-19 · 交接（HANDOFF）

日期：2026-12-31。范围与设计见 [proposal](proposal.md)、[design](design.md)；任务逐项勾选见 [tasks](tasks.md)；走查实测见 `artifacts/v4-19-verification/走查结果.md`。

## 交付版本

22 个本地 commit（`88240d78` → 归档提交），未 push、未打 tag。能力块顺序：接线 TS 化 → 首屏示例 → 画布布局 → 来源持久解析 → 失联重连换片 → 自动落位 → 视口与取景 → 动作结算 → 对象编辑 → 场景实像 → 后台预算 → 存档兼容 → 整幅预检 → 有效依赖 → 实机走查修复（7 个 commit，见下）。

核心口径：

- 排版接线整体迁入严格 TS（`layout_scope.ts` 作用域/交接状态机 + `layout_controller.ts` 壳层接线），监听随实例释放；⌘Z 只在排版激活时由控制器接走。
- 首屏三类成片示例（`layout_builtin` 摄影边框/规则拼图/自由排版，稳定 ID、只含空框与边框样式）；随包示例小图由 `fixtures/tools/gen_v4_19_layout_examples.sh` 经 `export_layout_bytes` 正式整幅求值预生成（自制可再分发合成样片 + Core Text 文字），构建系统经 `RUNTIME_ASSETS` 登记；示例素材不进新作。
- 来源解析 `resolve_source_multi` 多候选逐个字节核验、首个通过者胜出（活动工作区已验绑定 → 档库版本身份 → 档库摘要唯一回退），命中即持久登记 photo_source；单放、已放框核验（frame_resolution）、整幅预检依赖检查三处共用。修法按带入时冻结的 `source_revision` 取回（共享确认文档 → 持久历史），修订 0 为原片基线（HDR 源带初始分支）并可重查。
- 失联/同名错件给稳定原因并转界面文案；核验重连按字节核对后整体迁移档库来源行（修法不变、无修订）；显式换片一步确认。
- 放入照片 `place_pending_auto`（指定空框 → 第一个空框 → 错开新建框）与 `replace_frame_from_pending` 预览换片（保留外框/样式/蒙版）。
- 视口与舞台严格 TS（`layout_viewport.ts` + `layout_canvas_stage.ts`）：适窗、连续缩放（锚点不动 0.02–8×）、抓手、设计像素命中、框内取景（进入/完成/取消，中心零值合法）；视口状态防抖存 viewState 不进修订。
- 档库 `commit_layout_step` 等值跳过（内容身份+标题未变幂等返回，无历史）；面板 editFrame 失败统一重读确认画面。
- 核心 `edit_text_node`/`edit_shape_node`/`add_shape` 与可编辑属性面板（留白/圆角/描边/投影、文字内容字号对齐、装饰外观、显隐）。
- 主画布场景实像：`prod_layout_inspect_frame` 整幅求值（与出片同一管线）spawn_blocking 后台执行，序号+作品/修订键防串帧、缺件保帧；整幅 f32 缓冲按 PreviewFrame 分项租约分配前预算；660×320→1600×776 取整目标改像素域容差。
- 整幅预检两步流程（预检区显示尺寸/透明/目录/命名/依赖状态，按作品修订隔离，缺件阻止接纳）；有效依赖规则：仅可见未支持节点阻断、延展背景隐藏来源仍装配+核验、与成像无关的隐藏缺件放行、可见框旧蒙版 fail closed（`mask_unsupported`）。

## 实机走查修复（测试全绿但接线坏，走查抓出）

1. 启动页「新建排版」隐式创建 1920×1080 空白作品 → 改走示例首屏（`190328d6`）。
2. 背景判别对 serde 单元变体字符串抛 TypeError（启动拒绝「bg is not an Object」）→ 非对象先排除（`190328d6`）。
3. 前端 camelCase vs `PendingPhoto` snake_case+`deny_unknown_fields`——带入待放自 V3-27 起从未走通 → 命令边界键名适配 + 单测（`007d7029`）。
4. 单图工作区候选条目无 verified_binding（绑定在 state.binding）→ 候选投影对当前照片回退（`d513c59f`）。
5. 待放解析只查档库 → 刚打开未保存照片误报 source_unverified；且工作区旧路径抢占重连后的档库新路径 → 抽出 `resolve_source_multi` 多候选字节核验（`e3ad9b9f`→`0f019851`），待放/已放框核验/预检依赖三处共用，命中即持久登记来源。
6. 面板 fail 原因被壳层泛化文案覆盖 → `lastFail()` 透传（`67305338`）。

## 验证

- 全量 `./scripts/check.sh` 绿（186 份 node 测试、全部 Rust 门禁 + hygiene），归档前复跑一次。
- 新增 Rust 集成测试：`layout_source_resolve`（10：两处同字节/原片基线/改版/重开单放网格/重连/错件拒绝/显式换片/自动落位/预览换片/等值无历史）、`layout_builtin`（3）、`layout_archive_compat`（1）、`layout_effective_deps`（4）、`layout_export` 取整用例；Tauri 键名适配单测（2）。Node：`layout_scope`/`layout_controller`（23：首屏卡片/对象列表属性/最近作品尾号/保存状态/侧区开关/待放原因与重连续片/实像键与保帧/装饰与编辑/预检两步/视口）与 `layout_viewport`（7）。
- 实机走查（隔离档库 + axlib，见 `artifacts/v4-19-verification/走查结果.md`）：图 51 首屏示例卡、图 52 示例建作品与重开、带入→待放→自动落位（空框→错开新框）、图 54 画布真实照片、图 55 整幅 PNG 1600×1200 回读（两框真实照片、留白纯白）、图 56 预检（尺寸/格式/目录/命名/依赖，缺件阻止接纳实测生效）、缺件保帧提示。

## 限制（如实）

- GUI 手势拖拽（外框移动/缩放/旋转、框内取景拖动）未实机逐项操作——手势状态机与视口数学有 node 测试覆盖，手势模块为既有 V3-24 代码本轮未改语义。
- 940×680 窄窗折叠行为未实机验证（CSS 折叠有 node 测试）。
- 失联重连/显式换片的 GUI 入口未实机点击（服务级重连/错件拒绝有 Rust 集成测试）。
- 任务 9 的中英混排换行边界、字形回退与替代字体未做真字体截屏核对（Core Text 走 `layout_glyphs` 真装配器，示例生成已实际用过一次；测试用假装配器）。
- 任务 11 的首幅/末值耗时、RSS 与分段耗时未测（ps/top 受限）；冷/热缓存与连续拖动定量未做。
- 任务 13 的「同路径替换目录、同名文件出现后回到预检」未专门演练（按作品修订隔离有实现与测试）。
- 任务 14 的「排队后继续编辑、同名字体变更、写出受阻续跑」复用 V4-03 可继续导出队列的既有规范与测试，本轮未重复注入。
- 任务 15 的 1600×900 透明 PNG 未单独导出（实际以模板默认 1600×1200 出片回读两张照片）。
- DMG 制作受沙盒 hdiutil 限制未产出；候选 .app 已产出并完成走查。
- Finder 拖放（规范中 Finder 拖到已有框场景）不在本轮范围，随 V4-05 既有口径。

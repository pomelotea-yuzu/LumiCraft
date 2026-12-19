# V3-15 · 人像肤质、肤色与光影 · 交接

基线 HEAD：a74f5e1（提案+审阅）。交付后 HEAD：见归档提交。全程本地 commit，未 push、未打 tag。

## 交付内容

按内聚能力块分 11 次提交：

1. `1d69618` 按人精修文档段数据地基与事务写入（1.1）
2. `a8ca4fb` 逐人范围绑定、覆盖预览与补擦保护命令（1.2）
3. `ff38c17` 逐人肤质肤色光影成像算子与预览绑定（2.1–2.3）
4. `2961f47` 人像修复供体足迹约束与 fail-closed 求值（2.4）
5. `763f188` 逐人精修面板控制器与快速精修草稿（2.5）
6. `bc1ce5f` 光色肤色保护联合浓淡混色与 fail-closed 依赖（2.6）
7. `56d28b8` 逐人连续拖动草稿与末值手势确认（2.7）
8. `3a3d550`→`d1bd2db` 逐人强度同步补丁与跨图身份隔离（3.1）
9. `b5dd06f` 按人精修版本写入备份恢复与对象保活（3.2）
10. `488cdfa` 逐人精修进入冻结出片与快照范围绑定（3.3）
11. 规范合入与归档（3.5）

## 关键实现口径

- **数据身份**：新增 `portrait: Option<PortraitSegment>` 段，schema v20、engine 0.21.0；条目按稳定 `entry_id` 定位，三人称参数各自开关/复位。旧 `skin` 槽原位保留，同一人物重叠时文档校验拒绝、不同人物可共存。
- **成像**：`PortraitBinding` 持已核对皮肤/保护覆盖，有效权重=皮肤×(1−保护)；顺序在 C15 肤质之后、曲线前，肤质→肤色→光影。肤色保护对自然饱和度+饱和度**联合输出**按权重混一次（非逐步混），其余调整照常。
- **fail-closed**：生效条目缺范围对象、人像修复供体足迹跨出确认范围、保护对象失联均阻止（不静默旁路）。
- **范围对象**：`auto_skin`/冻结覆盖对象按 `object_id` 存档库；`snapshot.range_object_ids()` 收集 portrait 皮肤/保护、肤色保护、供体范围 id，预览与出片共用。
- **手势**：`begin/draft/commit/cancel` 走既有账本，拖动中只改草稿、松手落一步，迟到回执按令牌隔离；切人/离面板取消未完成手势。
- **同步**：`PortraitPatch` 只带三组强度，不含人物 ID/范围/笔迹/保护/瑕疵/取样/肤色保护；v5 信封与预设/试套隔离。
- **出片**：`ImagingSnapshot` 带 portrait 段；`binding_from_document_ranges`/`binding_from_segment_ranges` 从冻结文档+范围纯构造绑定，保证接纳与执行/续跑同一身份。

## 验证

- 全量 `./scripts/check.sh` 绿：hygiene + fmt + `cargo clippy --workspace --all-targets -D warnings` + `cargo test --workspace` + 457 node 测试（check.sh 已加入 `portrait_controller.test.js`）。这是本 Change 收尾唯一一次全量。
- 定向测试：core portrait 成像/身份/冻结绑定、sampled_repair 供体足迹、exec 肤色保护混色、service 范围绑定/保护/手势/同步隔离/持久化备份/出片 fail-closed。
- Release 二进制 `target/release/lumicraft-desktop-proto` 构建成功（28s），前端从 `apps/desktop/src` 加载，修复了构造期 `current()` TDZ 导致的启动错误。
- 真机 GUI：`artifacts/v3-15-verification/gui/` 保留脚本与截图（`portrait-panel.png` 显示人像面板正常渲染）。启动与打开样片通过；AX 自动化在读取工具分类控件时受 WebView 控件可见性限制，未走通逐人精修全链路，3.4 保持未勾，留待用户肉眼验收。

## 规范合入

- 新增 `openspec/specs/portrait-skin-and-light/spec.md`。
- `batch-adjustment-sync` / `global-light-and-color` / `resumable-export-queue` 各追加一条 V3-15 Requirement。
- `openspec/specs/README.md` 更新活动规范列表与三份规范的 V3-15 说明。

## 后续补齐（2026-12-19 同日，HEAD d8b02cc）

归档后按用户要求把三项遗留补齐，提交 `d8b02cc`；全量 `./scripts/check.sh` 重跑绿（466 node + Rust 全测 + clippy + fmt + hygiene）。

- **瑕疵候选自动建议（2.4 补齐）**：core 新增 `blemish.rs` 确定性检测——皮肤覆盖内、保护外，按局部反差+颜色偏离提示暗斑/色沉，面积验证滤噪、NMS 限量、稳定坐标 ID。服务 `suggest_blemishes` 走上游显影代理、绑定条目/源/修订/激活，迟到候选整批丢弃。前端 `blemish_candidates.js` 逐处勾选转 V3-12 取样项并锁本人皮肤 `donor_cover`。测试：core 6 项、服务 4 项、node 6+ 项。
- **原尺寸/单项对照控件（2.5 补齐）**：人像面板新增 `原尺寸检查` 与 `对照肤质/肤色/光影/整人` 按钮。`Observation` 增 4 个对照配方，`observed_document` 临时旁路对应组/整人，不改档库、不进历史。前端 `state.portraitCompare` 只改送显 observe。同组再点取消。
- **交互预览逐人成像（实质 bug 修复）**：发现 `PreviewTask` 从未携带 `PortraitBinding`，交互预览（`request_preview_observed`）根本不显示逐人精修——此前只用 `export_preview` 测，漏了这条路径。已给 `PreviewTask` 加 `portrait` 字段、`PreviewSlot::bind_portrait`、两条请求路径冻结绑定、执行端 render 传入；plan_id 随之含 portrait 身份。

## 已知限制（如实标注）

- **3.4 真机 GUI 逐项走查部分完成**：release 构建成功，真机启动/打开样片/进入人像面板/新增控件全部渲染/按钮可点/无 JS 错误，证据见 `artifacts/v3-15-verification/gui/walkthrough-2026-12-19.md` 与截图。完整「选人→确认范围→建条目→采用→首次保存→重开→出片」需多步向导与原生保存对话框，AX 自动化在此卡住，按「卡住两三轮就找人」规则停止，请用户肉眼验收；服务层 40+ 集成测试已覆盖该链路，非「未实现」。
- **多人合照样片**：素材缺口（非能力问题），单人样片已走通。
- **瑕疵候选检测算法**：保守启发式（局部反差+颜色），不依赖 ML 模型；复杂肤色/光照下的召回由用户手动落点补足。

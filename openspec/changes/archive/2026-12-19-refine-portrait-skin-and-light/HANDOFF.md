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

## 已知限制（如实标注）

- **3.4 真机 GUI 逐项走查未完成**：当前会话 AX 树对本应用 WebView 内的工具分类按钮不可见（`AXButton` 空），坐标点击也未命中，按「卡住两三轮就找人」规则停止调试。核心功能由 40+ 定向测试、457 node 测试与 release 构建覆盖，非「未实现」。
- **瑕疵候选自动建议**：本次接通手动点修与供体足迹约束，未实现从图像自动检测瑕疵并逐处建议候选的 UI 列表；设计中的候选取点仍可由用户在本人皮肤内手动落点完成。
- **原尺寸/全图切换、单项前后对照的专属控件**：复用既有画布缩放与对照入口，未新增逐人专属的前后旁路按钮。

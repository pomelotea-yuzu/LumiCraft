# V4-07 · 交接

## 交付与入口

- 网格入口：`production.html` 合并旧「双图比较／多图比较」为单个「比较所选」（`aria-pressed` 控件，AX 为 `AXCheckBox`）；`src/culling/compare_candidates.ts` 按当前查询与实际匹配成员解析候选（整卡勾选取主匹配成员、仅 JPEG 命中取 JPEG、显式成员勾选优先、隐藏勾选单独计数）；`workspace_view.js` 显示可比较数与不足提示。
- 只读比较备图：`crates/lumicraft-service/src/compare_flow.rs` 新增 `BrowseCompareFrameReq` / `BrowseCompareFrame` / `EditorService::compare_browse_frame`；`render_prepared_view` 抽出共用成像求值，比较会话与无会话浏览比较走同一计划编译与 `self.render`。`prod_curation_compare_frame` 回包 `[4B JSON 长度 LE][元信息][PNG]`。
- 共用复核格：`src/culling/curation_panel.js` 与 `curation_workspace.js` 统一手选比较、单张复核与辅助建议复核；逐格显示实际文件、RAW/JPEG、来源与版本、修订核对状态、取景倍率、参考格与联动状态，提供适窗/100%/换候选/改标/重试/临时查看原片/用这张续修。辅助建议复核保留发起提示焦点、检查轮次与中文理由，切到未检查项清除检查身份、理由和眼部框。
- 格内续修核对：`session_flow.rs::activate_photo_verified` + `prod_workspace_activate_verified` 在离页结算后核对实际文件绑定、所见保存版本与修订 token（即使目标已是当前照片也核对）；`production.js::continueFromCompare` 失败留在比较并解除离页冻结，成功沿用 `adoptOpenInfo`。
- 长列表按需窗口：`src/culling/visible_window.ts` 与 `workspace_view.js` 共用一次性照片索引、网格按行挂载（实测行高校正 + 上下占位）、照片带横向可见窗口（左右占位）；`cards` 改为按 photoId 的 `Map`，跨未挂载行用完整结果序列导航并滚动挂载；`thumbnail_loader.ts` 保持可见优先、并发 2、LRU 64、预算压力暂停预读与迟到回执丢弃。
- 候选安装版：`artifacts/v4-07-verification/installed/LumiCraft.app`（提交 `e3b2c7fc`，arm64 adhoc 签名）；走查与测量证据在 `artifacts/v4-07-verification/gui/`。

## 关键口径与坑

- `aria-pressed` 控件在 AX 中是 `AXCheckBox`，不是 `AXButton`；走查脚本对「比较所选」「100%」「联动」「设为参考」等必须同时匹配 `AXCheckBox`，否则会误判按钮不存在。
- 安装版 `LUMICRAFT_AUTOWORKSPACE` 直接打开目录并进入修图/照片带视图，不是纯浏览网格；自动化须先点「展开选图」并等到「比较所选」出现后再勾选。WebView 的 AX 内容偶发未暴露，需在等待循环中反复 `A.app_frontmost(pid)` 直到出现非菜单角色。
- `compare_browse_frame` 只绑定工作区、绑定代次、实际文件、预期内容身份与适用检查轮次；档库明确 `NoRecord` 才取基线，其余受阻按单格错误返回（`compare.archive.*`），并允许用户显式「临时查看原片」。回执 `original_available` 与 `sample` 决定 100% 是否可用及实际绘制比例，内嵌小图明确标 `embedded_preview` 且不可 100%。
- 比较格续修核对失败不把目标标坏（`expected.is_none()` 才写 `ws.mark_failed`），且 `prod_workspace_activate_verified` 核对返回的 `workspaceId` 与 `bindingGeneration`；前端 `onContinueEdit` 仅在回调返回 `true` 时关闭比较层，避免失败时丢失返回锚点。
- 行/项占位自身与相邻卡片之间也占一个 CSS gap，因此占位高度/宽度须减去 8px/6px 才与 `offsets` 的全长一致；缩略图大小改变或换来源时清空已测行高缓存并按实测行高最多校正 3 轮。
- 辅助理由展开状态保存在 `culling_view.js` 的 `expandedReasons`（按 photoId），滚出再返回重挂卡片时恢复 `aria-expanded` 与焦点；换来源或新检查轮次时作废旧比较帧与检查身份。

## 验证与边界

- 全量 `./scripts/check.sh` 绿（826 项 node 测试、128 份测试文件与全部 Rust 门禁），按 3 个内聚能力块 + 1 个规范合入块本地提交（`3a247e9e`→`e3b2c7fc`），未 push、未打 tag。
- 改动前后同输入对照：`artifacts/v4-07-verification/baseline.json` → `after.json`：400 张全星标 `find` predicate 执行 64,160,000 → 0，160 张滚动挂载 160 → 30–40 卡，隐藏照片带 160 → 0，精选照片带 160 → 4–6 卡，对象 URL 始终 ≤64 且重置全部释放。
- 隔离候选 `.app` 正式入口走查 `v4-07-walkthrough/walkthrough.json` 33/33 通过；`v4-07-measure/measure.json`：160 张混合目录冷/热 UI 就绪 2.91s/2.90s，5 轮比较进出 0.73–0.74s，比较态 AX 节点稳定 72、回网格稳定 319。
- 未覆盖/限制：真实 RAW 与已保存版本逐格 GUI 对照、档库受阻/同源换绑/守门版头变化/目标读失败的 GUI 故障注入；DMG 制作受 `hdiutil` 沙箱限制；`ps`/`top` 被拒导致进程 RSS 未取得；随记 47 的 IPC/Rust 锁/后台解码分段耗时未逐段拆出。详见 [任务](tasks.md#验证与限制如实标注)。

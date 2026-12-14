# FIX08 · 接通图层合成与本机素材重连 · 交接

日期：2026-12-14。状态：**核心能力与三处技术修复已实现并经同一 Release App 真 GUI 主链取证；证据索引见 [implementation/README.md](implementation/README.md)。** 不代签 C24 本机自用总验收；不重跑 C23/C19 完整历史矩阵。

## 已交付

- **正式右栏合成入口**：`production.js` 新增第三模式「图层」，接 `layers_controller.js`（内部 `content.kind` ↔ Rust Serde 外部标记 `Photo/Solid/Image` 在边界转换）。可显隐／透明度／设背景、模板试用确认取消、导入／添加／替换／重新定位素材、诊断；一次层动作即推进确认头并入队保存，冷开续修。合成栈走 `state.doc.composition`，不碰构图回执 `state.composition`。
- **R11 重连条件落库**：`relink_composition_asset_intent` 按异步前捕获的 activation／variant／revision／token 在同一仲裁段核对，锁外验素材，档库 `save_exact_variant_checked` 按确切方案头条件写，成功后一起发布账本／确认镜像／修订／token；过期或写失败不动旧头、不先报成功。桌面 `prod_composition_relink` 四件身份齐全时走此路径。
- **R12 完整成像身份**：`RawLayerAsset` 携宽高／解释／算子／来源，`matches_ref` 逐项核同；摘要、宽高、解释、算子、来源任一不符即拒（同摘要异形状拒）；装配与诊断统一口径。
- **R13 有界读取与计费**：候选一次 `take(len+1)` 有界读到独占暂存，读中增长／缩短拒；压缩／解码／转换／样点在分配前按峰值计入同一预算，工作区租约随函数返回释放，样点租约随票移交。
- **本机素材入口**：`LocalFileCompositionProvider::import_asset` 从原生选择的文件一次读到受管对象、验真、无覆盖发布（同字节幂等），返回只含已验字节的新引用；`prod_composition_import` 命令接通。
- **主链复现并修复两处真 bug**：模板应用未 confirm 导致冷开丢失（命令层补 commit）；内置角标 content_id 双算法冲突导致装配恒判内容不符、导出被拒（`builtin_badge_content_id` 与装配 canonical 布局统一，模板引用它）。

## 证据

- 门禁 `./scripts/check.sh` 全绿（220 node tests）；Release 构建通过，bin sha `9bb36615f8ea…`（`artifacts/fix08-verification/build-identity.json`）。
- 定向：`fix08_composition_relink.rs` 9/9、`layers_controller.test.js` 13/13；既有 C19/C29 合成测试保持通过。
- 真 GUI：`artifacts/fix08-verification/gui/run/result.json` **17/17**，同一 Release + 真实人像 `1CR59352.jpg`：图层入口、模板试用/应用（档库确认文档含合成段）、诊断、冷开恢复、两步导出、独立 PNG 读回。`export_witness`：成片 2075×3112 原尺寸，四角为模板纯色背景 `[0.12,0.14,0.18]→sRGB(97,105,118)`，中心为照片主体，证明换背景＋照片层真实合成，非截图或参考帧。

## 第二轮补验（2026-12-14 晚）

- **R02 失联 GUI 负例腿 18/18**：`artifacts/fix08-verification/gui/fix08_relink_gui.py`。同一 Release + 真实人像 + 本机素材：导入受管→健康出片成功→移走受管对象失联→诊断报 `composition.asset_missing` 且出片明确失败无新成片→错件重连被拒（内容身份不同、档不变）→正确素材重连→冷开恢复→最终出片成功。素材路径用 `LUMICRAFT_FIX08_ASSET{,_INTENT}` boot hint 预置（与 C29/C23 同类，只注入路径、仍走正式 import/relink 命令）。补 `initialStack()`：无栈时第一次「添加图片层」用一层原照片初始化（D1）；按钮在无栈时不再禁用。
- **R03 A/B 并排 2/2**：`crates/lumicraft-service/tests/fix08_compare_ab.rs`。两方案各用红/绿背景合成栈，并排取帧像素可辨、进出不改 A 存档头、不切方案。
- **R01 域内见证 2/2**：`crates/lumicraft-core/tests/fix08_background_isolation.rs`。纯背景见证不随原片调色改变；重叠层重排像素可辨且撤销逐通道还原。
- 真 GUI 冒烟 17/17、定向 9/9+13/13、门禁全绿保持；bin sha 见 `build-identity.json`。

## 第三轮：R03 工具帧接笔（用户授权扩范围，已完成）

- `Observation::EdgeTool` + `FrameMeta` v3（kind/activation/revision/hasLayerTransform）+ 桌面桥填字段 + 前端两道帧版本门 + `strokeFrameFromPaint`→`acceptsEdgeStroke` 落笔守卫；照片层变换时合成帧不接源落点。
- 证据：`fix08_edge_tool.rs` 3/3、frame.rs 工具帧往返/v2 拒绝、`layer_transform.test.js` 5/5、真 GUI `gui/edge-run/result.json` 10/10。
- 顺带修真 bug：首次编辑空档应用模板后右栏层表不刷新（`prod_composition_apply_template` 未回传 document）。
- 帧协议 bump 到 v3：v2 帧在服务端 `decode` 与前端两道门均被拒，无"尽力显示"。

## 第四轮：R01 主体确认与裁切链路（2026-12-14 晚）

- 真 GUI `gui/fix08_r01_probe.py` → `r01-run/result.json` 10/10：真实人像 `picture2.jpg` 本机识别主体→确认→模板主体裁切生效（档库 `subject_cutout: true`）→调色→FIX07 准确帧探针 5 帧带 revision 身份。
- 抓修真 bug：`confirmTemplate` 从预览 wire 回读 `subject_cutout`，但 Rust serde 输出 `subjectCutout`，回读得 undefined→false，致已有确认主体区时模板仍不裁切；改为试用时固定裁切选择（`_subjectCutout`），确认阶段用之，加回归测试。提交 `4acbe31`。
- 四条 GUI 统一 bin `a87f6f34`：R01 10/10、冒烟 17/17、R02 18/18、R03 9/9；门禁 222 node 全绿。
- 未取到：四类见证裁片像素差异、准确帧 vs 独立 PNG 逐通道零差（帧探针抓到的是相同旧帧，见边界 2）。

## 边界与未关闭项（如实保留）

1. **R03 修边工具帧接笔（已授权扩范围并完成）**：新增 `Observation::EdgeTool`（保留全局/局部/调色，去掉 composition 段），`FrameMeta` bump v3 并带 `kind`/`activation`/`revision`/`hasLayerTransform`，桌面桥按观察与照片层变换填字段，前端两道帧版本门 + `strokeFrameFromPaint` 接 `acceptsEdgeStroke` 落笔守卫。原照片层有非中性变换时合成帧不接源落点，只在同修订未叠变换的 c18-tool 帧接笔。顺带修首次编辑空档应用模板后右栏层表不刷新（命令回传 document）。证据：`fix08_edge_tool.rs` 3/3、frame.rs 工具帧往返与 v2 拒绝、`layer_transform.test.js` 5/5、真 GUI `edge-run/result.json` 10/10（变换照片层→画笔→画布落笔→无合成帧拒绝→出片）。
2. **R01 发丝软边/空隙四类见证真 GUI 逐帧 + 零差（blocked）**：本轮把主体确认→模板主体裁切链路在真 GUI 跑通（`gui/r01-run/result.json` 10/10：识别确认主体→模板 `subject_cutout: true`→调色→FIX07 准确帧探针 5 帧带 revision 身份），并抓修一处真 bug（`confirmTemplate` 从 wire 回读 `subject_cutout`，但 Rust serde 用 `subjectCutout`，导致有确认主体区时裁切仍为 false；改为试用时固定选择，回归测试固定 camelCase wire 仍带 true）。但帧探针抓到的 5 帧像素完全相同、revision 停在 1，模板/调色后的新帧未被探针覆盖，**四类见证裁片的像素差异与实际绘制帧 vs 独立解码 PNG 逐通道零差未取到有效证据**；按 C19 替代路径（`artifacts/c19-verification/probe/T01-conclusion.md`：不把受控夹具或截图写成主链通过）保留为 blocked，不冒充。域内见证（背景隔离/重排撤销 2/2）与出片见证（冒烟/R02 背景主体可辨、原尺寸）作为现有证据。
3. **生产真原片全尺寸导出零差**：GUI 用真实人像完成出片见证（背景/主体可辨、原尺寸），未逐像素比对「实际绘制准确帧 vs 独立解码 PNG 同修订 O 裁片 maxdiff=0」；该硬判据由 C19/C31 既有像素测试覆盖，本轮未重跑完整 C19 故障/性能矩阵。
4. **外部图片导入 GUI 腿**：原生 `plugin:dialog|open` 真机选择未跑；D2 导入/幂等/身份核对由定向测试覆盖。显隐／透明度／设背景按钮已接线，未逐一做可见效果裁片取证。
5. 不代签 C24 本机自用总验收；不重跑 C23 性能矩阵与完整备份矩阵。

## 增量规范与后续

- 增量 spec 在 `specs/photo-compositing/spec.md`（本 change 内），待归档时并入 `openspec/specs/photo-compositing/spec.md`。
- 接手点：R03 工具帧接笔已完成；R01 主体确认→模板裁切链路已跑通并修复 cutout 往返 bug。仅余 R01 四类见证裁片逐帧 + 准确帧/独立 PNG 零差：需让 FIX07 帧探针覆盖模板/调色后的新帧（当前只抓到相同旧帧、revision 停在 1），并做羽化修边手势，按 C19 替代路径保留 blocked；不代跑完整故障/性能矩阵。

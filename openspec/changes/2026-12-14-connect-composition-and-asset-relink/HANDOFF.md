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

## 边界与未关闭项（如实保留）

1. **R01 细粒度见证**：主体内部／纯背景／发丝软边／相邻空隙四类见证裁片、重叠层重排撤销重做的可见效果，未在 GUI 逐帧留存；C19 core/service 像素测试与本次装配证据覆盖其语义，本轮未重跑完整手势矩阵。
2. **R02 GUI 负例腿**：失联时正式预览／出片失败→错件→正确重连后再冷开，未在同一 GUI 串逐帧取证；由 `fix08_composition_relink.rs` 定向（过期／错件／条件写／同摘要异形状）与 C29 失联入口 GUI 证据覆盖。
3. **R03 A/B 与修边往返**：`layer_transform.js::acceptsEdgeStroke` 纯函数与单测在，但生产预览帧尚未携带 `kind`/`activation`/`revision`/`hasLayerTransform` 元数据，并排各自合成与「照片层变换后返回修边的工具帧接笔」完整 GUI 往返为 `untested`。
4. **外部图片导入 GUI 腿**：原生 `plugin:dialog|open` 真机选择未跑；D2 导入/幂等/身份核对由定向测试覆盖。显隐／透明度／设背景按钮已接线，未逐一做可见效果裁片取证。
5. 不代签 C24 本机自用总验收；不重跑 C23 性能矩阵与完整备份矩阵。

## 增量规范与后续

- 增量 spec 在 `specs/photo-compositing/spec.md`（本 change 内），待归档时并入 `openspec/specs/photo-compositing/spec.md`。
- 接手点：R03 工具帧接笔需给预览帧回执补 `kind`/身份元数据并在生产.js 的修边落点调用 `acceptsEdgeStroke`；R01/R02 细粒度 GUI 见证可按 C19/C29 脚本扩展本 change 的 GUI 脚本。

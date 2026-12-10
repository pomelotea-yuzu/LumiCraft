# FIX07 · 实施记录（阶段证据）

> 下文保留先前阶段证据。最终候选身份、真机新增证据与未结项，以[续验记录](final-verification.md)为准。

## 构建身份

- 唯一 Release 二进制：`artifacts/fix07-verification/release/lumicraft-desktop-proto`，最终 SHA256 `4c0cad521ee7abb00c3cc3fe941c03236af991ae970a8dab8dbe58f51522a14d`；来源 `git HEAD 34e7a9e` 加本轮未提交改动，最终构建日志 `artifacts/fix07-verification/release-build7.log`，身份 `artifacts/fix07-verification/release/build-identity.json`。本轮所有同包 GUI 证据均来自这一个二进制（app 包只是同一可执行文件的副本）。
- 门禁：`artifacts/fix07-verification/check-final.log`，`all gates: ok`（cargo fmt/clippy/test、仓库洁净度与 node 128/128）。

## T01 · 基线与取证接缝（已执行）

- 两张授权样片：主片 `datasets/person-samples/1CR59352.jpg`，第二片沿用 C15 本机由授权 CR3 转出的 `artifacts/c15-verification/probe/person-b-full.jpg`；不代签 CR3。
- 基线原始候选与看修后结果前预登记的见证：`artifacts/fix07-verification/probe/witnesses.json`（含 SHA256、代理尺寸、人脸框、逐连通域像素数／权重和／边缘强度／方向集中度、正负见证编号）。基线原始字节与叠加在 `baseline-a/`、`baseline-b/`。
- 帧取证接缝：新增默认关闭的 `prod_fix07_probe_config`／`prod_fix07_capture_frame`，仅在 `LUMICRAFT_FIX07_FRAME_PROBE=1` 时开放，字节只写 `LUMICRAFT_FIX07_PROBE_DIR`。发令处冻结身份（`frameKey`、`requestSeq`、原片、方案、修订令牌、Revision、`imagingId`、非草稿、构图身份、`Region/Full100` 与 O 整数矩形），只在 `putImageData` 完成后取有界 RGBA8（≤128×128），随即删除冻结记录。预飞 `artifacts/fix07-verification/gui/probe-smoke/frames/frame-2.json` 证实 `planMode=full100`、`outputRegion.x/y=0`、`roi=(300,570,24,24)`、`nonDraft=true`，身份字段齐全；默认关闭时不写文件。
- 原生选址：`artifacts/fix07-verification/gui/skin-export/gui.json` 中 AXOpen 唯一目录成功；但正式出片未落盘（见 T05 缺口）。

## T02 · Q-016 皮肤帽沿（具名判据 pass）

- 两照基线复现：第二片帽沿两个独立连通域 `comp03`（142 px，权重和 71.73，边缘强度 0.1759，方向集中度 0.1338）与 `comp05`（90 px，39.49，0.2423，0.0227）确有非零有效权重；主片脸／臂／腿正见证与眼唇眉发硬排除已登记。
- 窄修：只在新候选的连通域过滤处加局部边缘强度＋方向一致性，并与唯一人脸框相对位置核对；阈值 0.13／0.35 来自预登记基线。暖色帽沿整片退出，不以色度或连通域大小单独收紧，不改已确认对象、旧出片快照、`develop_key` 与解释版本。后处理新增驻留按 ≤1 字节/代理像素在供应者分配前预付，与候选同寿。
- 修后对照 `screened-b/` vs `baseline-b/`：帽沿 232 px 权重全归零；脸、臂、腿、手等全部正见证逐像素权重和**不变**（例：正见证 comp00 514.873→514.873、comp06 44.135→44.135），主片 `screened-a/` 与基线逐像素一致。叠加图见 `screened-b/skin-coverage.png`。
- 版本隔离：`crates/lumicraft-service/tests/fix07_skin.rs` 2/2——基础版本段加 `|edgescreen.1`，旧 ready 不供新版命中、新版确认消费新候选；旧非中性确认按原 `provider_version` 冷开，档库槽未被改写且准确预览通过；在办／终态原票 A/B 冻结与不能重验不发布继续复用 C15-05 定向夹具（`c15_skin_refinement.rs` 7 passed）。
- 定向单测：`skin.rs::local_edge_screen_drops_only_warm_texture_outside_the_face`；C15 皮肤核心 10 项保持通过。
- 边界：只对两张既有授权样片及其既有衍生件成立；不宣称任意帽子／织物语义分割。

## T03 · Q-013 既有裁框（实现完成，真机部分通过）

- 落点：`apps/desktop/src/geometry.js` 新增 `pointInQuad`／`cropInQuad`／`cropHitTest`／`moveCropRect`／`resizeCropRect`／`cropDragCandidate`／`cropDragShouldCommit`；`production.js` 在按下时定死移动／四角缩放／新建意图，覆盖层画四角手柄，松手末态无效或上下文先失效则整手作废，不确认中途合法草稿。
- 单测：`apps/desktop/src/geometry.test.js` 11/11，含非方形锁比、对角锚定、细转有效源四边形外不确认、合法草稿→退化末态→松手不确认、上下文先失效。
- 真机：`artifacts/fix07-verification/gui/crop/crop.json` 4/4——新建（修订 1，框 144,0,880×557）、移动（修订 2，尺寸不变、位置→284,80）、四角缩放（修订 3，锚点仍为 284,80，尺寸→916×670）、退出裁剪工具后保留确认框，全部通过。末态无效／上下文先失效的拒绝路径由 11 项纯函数与手势接缝单测覆盖。

## T04 · Q-004 编辑侧（实现侧无窄修，真机证据未闭环）

- 现有数字框 `color_mix_panel.js` 对合法精确值不夹限，`color_mix_panel.test.js` 覆盖真实 `change` 回调与越界夹住；`fix06-verification/gui_quality_r3.py` 已有写失败仍保留 `rA`、同进程重试落盘的顺序。
- 本轮真 GUI 已能展开颜色混合面板并选中蓝域，但本机键盘事件无法写入数字精调框（档库修订未推进），因此未取得「rA→真实键入 37→写失败→撤故障→同 rB 重试→冷开」的同包证据，不签该具名判据。发布失败与原票换目录恢复仍归 C24-03。

## T05 · 唯一 Release 具名验收（Q-017 端到端像素链通过，手势未采集）

- 皮肤识别→确认→应用真机通过：`artifacts/fix07-verification/gui/skin-export/gui.json` 中人物与皮肤档库行各 1、`photo_edit` 有确认修订；100% 准确帧与冻结身份由帧探针取得。
- 出片闭环：正式面板、AXOpen 唯一目标目录、实际发布 `person.png` 均通过；`comparison.json` 记录 `frame-7.json`（`revision=2`、`nonDraft=true`、`planMode=full100`、O ROI `(460,590,24,24)`、`imagingId=355b57f5922e91c2`）与独立解码 PNG 逐通道 `maxdiff=0`。截图只作界面证据。
- 过程中定位并修复一个真产品缺陷：单图首存后服务侧回填方案 ID／修订令牌，但开图时前端取得的空身份一直未刷新，出片票被判 `service.stale.variant`。修复为前端在各修订入口刷新权威身份，且服务接纳边界把空串等同“未提供”、仍拒绝显式不匹配身份；`fix07_skin.rs::batch_export_accepts_absent_variant_identity_from_first_save` 锁定。
- 人像 100% 画布手势仍未取证。过程中从源码发现并修复一个真 bug：`production.js` 的肤质指针分支排在通用渐变工具之后，永不可达；已把肤质分支前置并重建运行包。但真机拖拽后档库 `skin.spots` 仍为空、状态区没有「已落点」，手势未进入 `skinController`，故不把 FIX07-02 整条判据记为通过。像素对照见证的是确认对象的默认皮肤效果。

## T06 · 结账（未结账）

- 全量门禁通过；FIX07-01 可记 `pass`，FIX07-02 的“同确认→正式面板→发布→独立 PNG 逐通道零差”已通过但手势子项缺证，FIX07-03 真机缩放缺证，FIX07-04 同包真机未闭环。按任务与审阅边界，不更新台账为通过、不合入增量主 spec、不归档、不代签 C23/C24。
- 下一步：补人像 100% 画布点位／半径／冷暖／减红手势并重跑同确认出片对照；补裁框角缩放的真机坐标取证；补混色数值→写失败→原 rB 重试→冷开。


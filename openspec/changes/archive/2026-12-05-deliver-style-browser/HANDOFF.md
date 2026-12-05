# UI02 归档交接 · 风格面板与扩展浏览

## 已落地

- 右栏在「调整／风格」间切换；快捷区取前 6 个有效项，超过 6 个才出现「浏览全部」。目录来自 C10 真实预设，坏条目保留不可用稳定码且不能试用；没有滤镜占位卡。
- 全览借用当前工作区的画布旁区域：宽窗并列、窄窗上图下网格（CSS 已落，`@media max-width:1060px`），照片条仍是 `#stage-wrap` 的独立区域；进入／退出都强制发布视口并重取预览，退出按原激活恢复面板位置与焦点，焦点目标不可见时回退到右栏模式按钮。
- 参考小图由 `crates/lumicraft-service/src/preset.rs` 用项目合成参考图 + 共享成像计划生成；整份合法补丁作用于普通图，不按参数阶段删键，失败就降级无图。目录投影带内容指纹与真实键，分类从键映射到 C05 右栏分组。
- 前端有界队列在 `apps/desktop/src/style_browser.js`：单工作位、16 待办、128 px、32 界面对象、≤128 KiB 载荷，代次／指纹过滤迟到回包，租约显式归还；不使用额外缓存，也不把 Tauri `Response` 当租约终点。
- 快捷与全览共用 `production.js` 的同一试用控制器：发请求前预留意图，无 token 也能发绑定原激活／上下文的更高取消；换项从预设实际保存的键集合选，去掉的项可再勾回；空选不隐式试全部。服务侧 `trial.rs` 在安装候选时同锁复核身份与水位，应用消费令牌时冻结绑定／确认文档／修订票据。

## 接手先看

- `trial_begin` 仍是两临界区：第一段只读校验并算候选，第二段安装前重验。调试构建提供 `set_trial_barrier` / `set_trial_resume_barrier`（应用侧同名 apply 版本）做确定性屏障；产品路径无屏障。
- 前端 `state.trialIntent` 必须在发请求前推进，`notifyTrialInvalidated` 也必须先推进本地水位再发取消；否则下一次试用意图等于刚接纳的取消意图，会被服务当迟到请求拒绝（本轮真 GUI 暴露并修掉）。
- `prod_preset_thumbnail` 返回 base64 载荷与 token，`prod_preset_thumb_release` 由前端在替换、过滤或关闭时显式调用；服务 `preset_thumbnail_outstanding()` 可核对在途租约。
- `PresetListEntry` 新增 `patch_id/keys/categories`，坏条目三者为空；归档 DB 若手工注入预设，补丁值必须写成 `{"set":{"f32":0.35}}`，直接写数字会被判坏档。
- Release 重建后 GUI 才能反映前端改动：Tauri 把 `production.*` 编进二进制。

## 证据与门禁

- `./scripts/check.sh` 全绿；Rust 与 Node 89 项（新增 6 条 UI02 纯逻辑、4 条服务定向测试）。
- `cargo build --release -p lumicraft-desktop-proto` 通过；`~/Developer/tools/uiauto/ui02_gui.py` 在 Release 上 20/20，原始记录 `artifacts/ui02-verification/gui/ui02-main.json`。
- 详见 `implementation/verification.md`。

## 未测 / 挂账

- 交付方 2026-12-05 21:43 打开同一 Release 二进制肉眼检查后签收：「感觉没问题，归档吧」。此前挂账的窄窗视觉／焦点项据此关闭，但不补造自动化记录。
- 100%＋非零平移与 A→B→A 的专项视口回退未逐项重跑，不冒充专项通过；C10 写屏障并发、批量坏档与原生面板历史未测项不因本轮改判。
- C07 的局部预览性能挂账仍在；UI02 没有改动那条路径。

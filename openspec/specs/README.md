# openspec/specs/ · 能力规范

能力规范按 `<capability>/spec.md` 组织，由归档 change 的增量并入。当前包含：

- [desktop-editing-feasibility](desktop-editing-feasibility/spec.md)：Tauri 画布、预览调度、后台导出与 Nikon RAW 显影的验证口径与实测结论（来自已归档的 `2026-12-01-validate-tauri-editing-pipeline`，仅 macOS 已测组合）。
- [adjustment-dial-validation](adjustment-dial-validation/spec.md)：三只圆盘与六滑块的机械、像素、键盘与本人 A/B 实图验证口径及结论（来自已归档的 `2026-12-01-validate-adjustment-dials`，Safari 27.2 单人实测）。
- [macos-image-pipeline](macos-image-pipeline/spec.md)：只读输入、方向与色彩规范化、RAW 显影、预览／导出共享计划（含 C04 并入的 `imaging_id`／`plan_id` 分界与别名接纳点拒绝）、过期帧与资源约束、安全发布及可验证入口契约（来自已归档的 `2026-12-02-establish-macos-image-pipeline`，V01–V22 全通过；主动检测源变化由 C04、正式调色由 C05 定义并已并入）。
- [basic-adjustments](basic-adjustments/spec.md)：十四项全局基础调整、三盘联动、单次提交历史、成像属性区分与操作成本证据口径（来自已归档的 `2026-12-03-deliver-basic-adjustments`；服务层全过，B11/B12/L02 按 2026-12-04 决定 untested；2026-12-05 追加 FIX01 补录的适窗透明网格契约 FIX01-03）。
- [nondestructive-workspace](nondestructive-workspace/spec.md)：单张工作区能力、编辑提交与修订、自动保存与同位置接续、统一源坐标与成像描述、单图导出与视口任务隔离（来自已归档的 `2026-12-02-establish-nondestructive-workspace`，W01–W07 全通过；GUI 侧预算租约与缓存驻留已实采，`ipcCopy` 记账缺位已由 C05 补齐；C05 并入单张工作区与自动保存接续的 B04/B09 契约；C06 并入构图网格与同构图前后对比、旋转后无损成片口径；C27 并入原片定位变化时只重连经内容核验的旧身份；C29 并入本机一致备份、校验并显式整库恢复、失败回退与原片／私有素材失联接续（`C29-01～03`，GUI 夹具未造两方案／非中性确认值、失联预览／出片组合腿与私有层右栏定位入口为 `untested`，不因并入改判）。
- [composition-and-color-tools](composition-and-color-tools/spec.md)：画布构图、点曲线、八色域颜色混合、共享成像计划与单张编辑闭环（来自已归档的 `2026-12-04-deliver-composition-and-color-tools`；C06-01～05 自动化 + 生产构建主路径有证据，系统级拖拽手势与 B11/B12/L02 为 `untested`）。
- [repair-and-detail](repair-and-detail/spec.md)：原画布小点修补（按 ID 存方向校正后的未裁剪源网格，像素中心口径，半径 3…64，每图至多 32 点）与独立全图锐化／降噪两轴；预览与导出按同一份共享源阶段执行（来自已归档的 `2026-12-05-deliver-repair-and-detail`；C08-01～05 自动化 + 真 RAW 专项 + 真 GUI 20/20 有证据，真照片主观观感与旋转叠加反投未签收）。
- [folder-workspace](folder-workspace/spec.md)：临时文件夹工作区，单张／多张／文件夹入口、当前图与勾选分离、激活代次隔离与有界缩略图（来自已归档的 `2026-12-05-deliver-folder-workspace`；C09-01～05 自动化与真 GUI 13/14 有证据，进程重开单图续编与原生面板多选为 `untested`）。 C22 并入组内星标、星标照片条与不同照片比较；C27 并入显式保存具名项目、冷开恢复有序范围与浏览状态、原片经内容核验重定位。 C28 并入按需只读辅助选片（模糊／过曝／相似／单人闭眼四类可忽略建议、意图与结果版本仲裁）；C28-01 全类质量 `untested`（用户决定不补证）。
- [sync-and-presets](sync-and-presets/spec.md)：C05 基础调整按项补丁、组图同步到所选、本机命名预设、试用与应用分离（来自已归档的 `2026-12-05-deliver-selective-sync-and-presets`；C10-01～05 自动化与门禁有证据，预设 GUI 链路经交付方人工实机走通，写屏障并发窗口为 `untested`）。
- [style-browser](style-browser/spec.md)：右栏「调整／风格」切换、真实「我的预设」快捷与按需全览、按名称与 C05 分组找选、参考小图有界队列，以及快捷与全览共用的试用／取消／应用契约（来自已归档的 `2026-12-05-deliver-style-browser`；UI02-01／03／04 自动化与 Release 真 GUI 20/20 有证据，UI02-02 经交付方肉眼签收）。
- [desktop-editor-shell](desktop-editor-shell/spec.md)：正式启动与空白态、单行顶栏＋大画布＋单右栏的固定区域、同一右栏切换工具、保存与导出分别反馈，以及外观与照片编辑隔离（来自已归档的 `2026-12-04-deliver-desktop-editor-shell` 与 `2026-12-05-backfill-editor-polish-and-fit-grid`；UI01-01～04 真 GUI 与门禁有证据，颜色混合数值提交为 `untested`，FIX01 为事后补录未重跑门禁）。
- [macos-launch-candidate](macos-launch-candidate/spec.md)：macOS V1 发布候选的自包含启动、真实修片、交互与资源基线、写入失败恢复及首盘操作证据口径（来自已归档的 `2026-12-06-qualify-macos-launch`；候选包与 AX 局部冒烟有证据，干净离线首装、RAW 闭环、C12-02～05 真机量测与 L02 为 `blocked/untested`，未冻结支持边界、未发布）。
- [analysis-results](analysis-results/spec.md)：类型化软蒙版结果、S 像素中心采样与共享局部执行的窄编译入口，以及服务侧输入失效／接纳代次仲裁与有界租约（来自已归档的 `2026-12-06-align-analysis-results`；BR03-01～04 全通过，真实供应者、持久化与带蒙版出片留给首个消费 Change）。
- [export-workflow](export-workflow/spec.md)：单张与批量导出的范围确认、冻结快照、共享成像、安全发布、失败定位与批次调度；FIX03 追加出片执行实现迁移后的行为保持约束，C26 收紧正式出片接纳清单与兼容单张凭据（来自已归档的 `2026-12-05-deliver-export-workflow`、`2026-12-06-isolate-export-execution` 与 `2026-12-08-deliver-photo-edit-variants`；C11 五条与 FIX03-01～04 全保留，Release 真 GUI 与 RAW 混合组未测项不改判）。 C22 并入显式导出星标及在办出片的原生退出守门。
- [photo-edit-variants](photo-edit-variants/spec.md)：每图多方案的 v3 存档升级、方案独立编辑与重开、同步和出片确认清单、同图并排比较与续修（来自已归档的 `2026-12-08-deliver-photo-edit-variants`；C26-01～04 定向自动化与正式 macOS Release 真 GUI 均有证据）。

约定：

- 每条 `Requirement` 必须可验证；`Scenario` 用 `WHEN/THEN`。
- 未测状态写 `untested`，不因为并入主 specs 改判。
- 规范与源码冲突时以源码为准，并开 change 修正规范。

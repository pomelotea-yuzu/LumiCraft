# FIX10 · 工程可靠性与源码拆分任务

全部任务由本 Change 交付。分段可以独立提交和复测。跨段依赖按设计中的共享身份、已核验输入和发布状态接线。落地前由独立审阅者检查提案，收尾由开发者从正常入口验收。

## 会话、保存与历史

- [x] 1. 为确认写入、历史、排版、导出和文件发布准备可控时序和故障夹具。保留正式装配调用点，使用隔离数据根，复用已有测试与可授权样片。
- [x] 2. 在服务确认点原子校验档库、照片、版本、激活、基线及对象，生成对应意图回执和保存票。把普通树写入、添层、重连、旧栈转换、换底、范围和手势纳入；验证重复确认、丢回执、切图切版、同一图连续写入与无关草稿并存。
- [x] 3. 在修图会话统一开图、换版和确认头的回执接纳。复现高修订先于低修订、同激活首存回填、旧请求在切换后返回，核对状态、历史、同步与出票实际使用的新身份。
- [x] 4. 修复保存队列过期票覆盖待写、确认状态回退和失败证据丢失。用旧票晚入队、新票在途、失败后重试、断开再开、跨版本及档库维护竞争验证。实际备份持有与权威确认头一致的保存切片。
- [x] 5. 将回到历史、建立和删除保存点、历史投影绑定原版本与步骤；刚确认即可按一致身份建立保存点。区分真实空表和读失败。验证切图、同号步骤、保存点读取失败与撤销。
- [x] 6. 历史按新增步骤和栈位置持久化，从可达位置读回。测长会话写入量与重开，核对旧档、损坏孤立行、损坏可达行、保存点保留、GC 与撤销重做。

## 图层编辑、依赖与成片

- [x] 7. 固定图层操作次序、作用对象和最终回执。用重命名期间改透明度、松手立刻改选、两次添层、导入时重连和跨版迟到验证最终文档、历史步数与重开。
- [x] 8. 修正主图区分、编组、解组、锁定祖先、剪贴和同父背景关联。覆盖非连续选择、变换、显隐、附加片、修改关联和跨组移动，比较实际层序、输出像素与一次撤销。
- [x] 9. 换底草稿按照片、版本、确认修订、主体、背景及范围绑定；只有呈现的最新有效候选可以采用。接通本机主体候选与主动光色匹配，验证切图换版、退出、最新候选失败、阴影背景检查、取消、按项匹配和丢回执。
- [x] 10. 让旧栈转换显式消费原裁切覆盖。修正小图与正式求值的有效依赖、范围网格、内缩与重链接，验证不同画幅素材、嵌套组、转目标和半透明边缘。缺件阻塞并给出节点级诊断，无关隐藏层缺件不影响成片。
- [x] 11. 核对根、组内及层内调整、改变目标和范围、旧图层修复记录和普通修复入口。使用相同输入验证预览、整幅、分带和区域结果及撤销。
- [x] 12. 接通从确切保存版本渲染固定画面；受管素材与画面对象按完整身份原子发布，兼容旧格式。覆盖同画面不同来源、像素相同但宽高与解释不同、并发导入、写入中断、替换、缓存清理、冷开和仅从完整备份恢复。
- [x] 13. 使用同一已确认的配方和依赖装配出片。验证不透明 JPEG 作为源图，因位移、隐藏或蒙版得到透明的 8 位／16 位 PNG，回读 alpha 和像素，覆盖原票重试。验证编组、改层序、改版、非活动源网格、缺件补回、迁移和旧票的在办、重试及冷启动结果。单列同摘要不同源、票带令牌但查不到、冻结来源与当前修订不同的回归。

## 完整备份、恢复、发布和项目重连

- [x] 14. 修正保存点复合键连接，以真实文档和外部依赖类型遍历版本、历史、保存点、排版、同步撤回前态和序列化冻结票。测试只在单一入口可达的对象、受管文件、旧快照、缺件和损坏记录。
- [x] 15. 统一备份清单、去重搬运和恢复重绑。同字节两张原片只复制一次包内像素，恢复保留两个独立照片路径和身份。使用真实库核对版本、编辑、标记、项目成员、精选、组图及原票重试。仅从恢复库、移除旧原片路径，验证照片冻结票、排版框／票的预检和实际求值及同步撤回仍取各自的来源。
- [x] 16. 贯通创建记录、目标卷暂存、发布、补回执、轮换和完整核验。走手动／自动、跨卷目标、缺快照、载荷损坏、中断和重复操作，核对旧库、源目录与现有文件。
- [x] 17. 让发布成功、日志待核对、终态持久化失败及可再运行状态准确可见。验证文件已发布但终态写失败、重启、迁移授权、换目录、授权迁移后在新目标已发布但终态失败并再次重启、结算记录缺失和目标已变化，确认已发布的原文件不会重复写入。
- [x] 18. 让项目重连预检和提交共享规则及结果。复测混合匹配、缺摘要、同名异内容、跨卷、冲突和取消；逐条显示实际迁移项、仍需核验项及失败原因。

## 输入、排版、调度和性能

- [x] 19. 消除图片探测、元数据和受管素材的预算空档。验证尺寸和解码顺序、上下界、截断输入、大元数据、预算拒绝、持有期和释放，保留现有格式和坏文件提示。
- [x] 20. 最近工作、工作区、组图及图层小图用真实额度调度，取消结算所有等待者，按代与身份去重；缩略图复用核验输入。测反复换区、关窗、来自旧代的迟到回执、文件移动、I/O 次数、状态与实际峰值并发。
- [x] 21. 修复排版画框取景和实际 alpha、旋转翻转的圆角描边，修复零值、取消误采用、选框变化、原地点击、回执失败、重排提前变更确认文档。从当前排版入口走查文档操作和代表性画框的只读像素检查，用不同画幅和透明 PNG 对比实际检查画面、成片及重开。
- [x] 22. CLI 验证省略、合法、非法、超范围、多余参数、非有限 EV 及 `--help`、`version --json`，核对退出码、内容和失败路径没有产出。
- [x] 23. 修复全屏缓冲、未活动节点的占用和分带重算。沿原真实 RAW/JPEG 负载追踪显影、成像、回读、IPC、呈现与补清，修复可复现积压。对照适窗、100%、自定、低预算和并行出片的延迟、实际呈现帧、应用帧、整幅求值次数与峰值，记录 TCC 等限制及完成的替代测量。

## 分层拆分

- [ ] 24. 在本任务页按基线盘点登记每个大文件的原路径、职责、迁入模块、验证入口和保留理由。独立识别行数较少但仍跨多职责的模块及超长入口函数，并按下面功能落点拆分。
- [ ] 25. 建立薄桌面入口与显式启动／销毁装配。迁启动、首页、最近工作、窗口菜单、偏好、任务、备份、退出与跨工作区导航，测启动失败和销毁后重建。
- [ ] 26. 拆选片与比较、修图会话、画布、观察和事件分发，移交开图回执、相同手势的持续归属及切图清场。删除原共享中枢中的相应状态、事件和过渡接线。
- [ ] 27. 继续拆人像、风格、修复、局部、图层、光色、构图与模糊等大工具；每个工具持有候选、面板、监听和取消清理。同步与单图调整分开，出片与排版各自管理文档、票据和观察状态。
- [ ] 28. 拆正式 HTML 和 CSS 的壳与工作区，保留入口文件、样式优先级和原生资源。同步迁样例、旧比较、同步、区域逻辑、诊断、版本会话和 Swift helper 的归属、编译与测试。
- [ ] 29. 将 Rust 服务根和 Tauri 生产根收为模块、服务构造和命令装配。继续拆存档、备份恢复与迁移、同步、手势、预览对照、出片、排版、生成流程和预设命令，减少跨模块状态透传并验证现有外部调用。
- [ ] 30. 按设计拆 Core 执行与计划、文档、创意算子、几何与其他成像大文件，以及 IO 探测、解码、RAW、输出和 Metal 原生桥。核对 CPU/GPU/整幅/分带/区域像素、旧配方、原生链接和资源生命周期。
- [ ] 31. 按行为拆大测试、归位功能夹具，显式隔离仅测试的服务入口。移除依赖 `production.js` 文本位置的断言，验证正式 ESM 图、正式 UI 操作、实际 Tauri 契约和库内副作用。
- [ ] 32. 用与基线相同的场域走完整仓复盘。检查每个大文件迁出的职责、拆后模块、循环依赖和正式可达性，用同口径复扫新文件，核对真实状态归属、Rust 模块可见性、原生桥构建输入和保留大文件的单一职责，继续切分仍可分离的组件。核对正式 `production.js` 只启动应用，服务根没有回流业务实现。

## 验证与归档

- [ ] 33. 保留 Intel macOS 与 Gitee 门禁，在 Apple Silicon 正式候选上核对随包工具、启动和 RAW／Metal 代表用例。条件测试记录运行、跳过和未验证。
- [ ] 34. 同一候选从正常入口走通开图、切片切版、预览、手势确认、撤销重做、保存冷开、换底、跨组、排版、备份与仅从副本恢复、实际成片。补走窄窗、断网重开、手柄拖动边缘对齐和旧栈转换。使用不同片和真实 RAW/JPEG 核对叠加性能及像素；双人 RAW 两版联测先核对可用样片；缺真实双人 RAW 时分别跑真实 RAW 和双人样片，真实场景单列未验证。
- [ ] 35. 整合后统一运行一次 `./scripts/check.sh`，按失败项定向修复复测。记录候选提交、实际结果和受限项，合并能力规范，将本 Change 归档并更新索引。

## 基线大文件逐件盘点

以下是设计所用基线的 104 个千行以上文件。分组标题为路径前缀。实施时在对应项补职责、迁入位置、验证入口和剩余理由，再将复扫发现的其他多职责文件一并登记。

### `apps/desktop/src/`

- `production.js` · 13,095 行
- `develop/portrait_workspace.ts` · 5,284 行
- `export/export_controller.ts` · 3,522 行
- `culling/curation_workspace.js` · 2,950 行
- `production.html` · 2,570 行
- `production.css` · 2,397 行
- `develop/adjustment_actions.js` · 2,206 行
- `develop/style_controller.ts` · 2,204 行
- `develop/photo_blur_controller.ts` · 1,619 行
- `develop/layer_tree_panel.ts` · 1,458 行
- `culling/photo_set_view.ts` · 1,417 行
- `develop/layer_tree_controller.ts` · 1,237 行

### `apps/desktop/src-tauri/`

- `src/production/presets.rs` · 1,997 行
- `src/production/edit.rs` · 1,493 行
- `src/production.rs` · 1,435 行
- `src/production/recent.rs` · 1,216 行
- `src/production/portrait.rs` · 1,193 行
- `src/lib.rs` · 1,184 行
- `src/production/tests.rs` · 1,057 行

### `apps/desktop/tests/`

- `develop/portrait_workspace.test.js` · 2,239 行

### `crates/lumicraft-core/`

- `src/exec.rs` · 3,910 行
- `src/creative_style.rs` · 3,811 行
- `src/exec/tests.rs` · 3,344 行
- `src/plan.rs` · 2,497 行
- `src/document.rs` · 2,484 行
- `src/document/tests.rs` · 1,903 行
- `src/photo_layout.rs` · 1,828 行
- `src/local.rs` · 1,774 行
- `src/manual_mask.rs` · 1,767 行
- `src/geometry.rs` · 1,663 行
- `src/plan/tests.rs` · 1,648 行
- `src/plan/recipe.rs` · 1,584 行
- `src/tiles.rs` · 1,544 行
- `src/neighborhood.rs` · 1,508 行
- `src/sampled_repair/eval.rs` · 1,496 行
- `src/plan/target.rs` · 1,472 行
- `src/photo_blur_ops.rs` · 1,393 行
- `src/portrait_features.rs` · 1,388 行
- `src/layer_composition_eval.rs` · 1,358 行
- `src/layer_composition.rs` · 1,299 行
- `src/lut.rs` · 1,243 行
- `src/generative.rs` · 1,233 行
- `src/composition.rs` · 1,216 行
- `src/photo_blur.rs` · 1,206 行
- `src/refine.rs` · 1,072 行
- `src/refine_field.rs` · 1,008 行
- `src/layout_eval.rs` · 1,007 行
- `src/portrait.rs` · 1,007 行

### `crates/lumicraft-io/`

- `src/decode.rs` · 1,595 行
- `src/output.rs` · 1,476 行
- `src/raw/apple.rs` · 1,455 行
- `src/icc.rs` · 1,055 行

### `crates/lumicraft-service/`

- `src/lib.rs` · 8,312 行
- `tests/bundle_restore.rs` · 3,984 行
- `src/preview_metal.rs` · 3,309 行
- `src/sync.rs` · 2,817 行
- `tests/color_chain_metal.rs` · 2,665 行
- `preview_metal_bridge.m` · 2,616 行
- `src/backup/bundle/restore.rs` · 2,354 行
- `src/generative_flow.rs` · 2,275 行
- `src/archive.rs` · 2,128 行
- `src/backup/bundle/migration.rs` · 2,065 行
- `src/layout_flow.rs` · 2,019 行
- `src/gesture/tests.rs` · 1,875 行
- `src/compare_flow.rs` · 1,831 行
- `src/gesture.rs` · 1,818 行
- `src/tests.rs` · 1,810 行
- `src/sync/mask_plan.rs` · 1,668 行
- `src/export_exec.rs` · 1,662 行
- `src/export_queue.rs` · 1,621 行
- `src/depth.rs` · 1,611 行
- `src/export_preflight.rs` · 1,602 行
- `src/batch_export/accept.rs` · 1,571 行
- `tests/photo_set_v409.rs` · 1,541 行
- `src/archive/curation.rs` · 1,524 行
- `src/curation_flow.rs` · 1,504 行
- `tests/warp_end_to_end.rs` · 1,373 行
- `src/photo_set_flow.rs` · 1,362 行
- `src/archive/tests.rs` · 1,349 行
- `src/preview_flow.rs` · 1,339 行
- `src/session_flow.rs` · 1,322 行
- `src/archive/variants.rs` · 1,308 行
- `src/generative_package.rs` · 1,262 行
- `src/auto_mask.rs` · 1,254 行
- `src/layout_export_flow.rs` · 1,252 行
- `src/portrait_range.rs` · 1,230 行
- `src/archive/batch_ops.rs` · 1,215 行
- `src/manual_mask_range.rs` · 1,207 行
- `src/patch.rs` · 1,199 行
- `src/shaping_support.rs` · 1,177 行
- `src/person.rs` · 1,166 行
- `tests/edit_session.rs` · 1,155 行
- `src/portrait_features.rs` · 1,153 行
- `src/culling/rules.rs` · 1,148 行
- `src/batch_export.rs` · 1,131 行
- `tests/portrait_compare_scope.rs` · 1,104 行
- `src/portrait_coverage.rs` · 1,101 行
- `src/archive/layout.rs` · 1,092 行
- `src/preview.rs` · 1,090 行
- `src/warp.rs` · 1,087 行
- `src/skin.rs` · 1,084 行
- `tests/portrait_legacy_and_isolation.rs` · 1,066 行
- `src/save.rs` · 1,045 行
- `tests/person_selection.rs` · 1,031 行

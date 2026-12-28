# LumiCraft 工程审计与改进计划

记录日期 2026-12-28。检查基线为 `461a5da2`，同时观察了实施中的 V4-18 工作区。V4-18 的工作树在检查期间持续更新，本文会标明发生在基线上的问题和已有修订迹象。交付范围以 [V4-18 任务](../../openspec/changes/2026-12-27-refine-photo-layer-composition/tasks.md) 为准，之前已知的图层问题见 [V4-18 独立审阅](../../openspec/changes/2026-12-27-refine-photo-layer-composition/review.md)。

**证据口径**。内存复现指直接执行前端模块，或在内存 SQLite 中执行仓库的表结构与查询。源码确认指调用链、字段或分支能够解释预期后果，真实安装版或带故障的 Rust 服务尚未联测。已有实测引用先前候选的结果。优先级按用户影响排，P1 主要涉及编辑、备份或成片正确性，P2 主要涉及体验、测试与维护成本。

## V4-18 收尾

| 问题 | 证据与验收 |
| --- | --- |
| **P1 · 并行整树提交丢编辑** | 当前 TS 控制器内存复现了重命名未返回时改透明度，第二次整树写入覆盖改名。当前接线仅携带激活代次，状态忙标记也没有串行化两次提交。按原照片、版本、基线修订与意图校验结构动作和回执。复测快速连改、松手立即改选、回执丢失及一次撤销。 [控制器提交](../../apps/desktop/src/develop/layer_tree_controller.ts#L500) · [正式接线](../../apps/desktop/src/develop/layer_tree_panel.ts#L209) · [桌面命令](../../apps/desktop/src-tauri/src/production/layer_tree.rs#L17) |
| **P1 · 换底草稿跨图残留** | 内存复现了切图后，新树也有节点 `2`，上一张照片的换底草稿仍被采用。草稿采用应核对照片、版本、确认修订、主体、背景、范围和已呈现候选。换图、换版、退出、最新候选失败及采用回执丢失都单独核对。 [换底采用](../../apps/desktop/src/develop/layer_tree_controller.ts#L583) |
| **P1 · 编组改变画面** | 基线内存用例中，编组把层序 `[4, 2, 3]` 改为 `[2, 3, 4]`。隐藏且有位移的组解组后，子层重新显示，组的位移丢失。按原叠放顺序编组，解组前核对组变换、显隐和效果。覆盖锁定祖先、剪贴、背景关联、跨组移动和撤销。基线另发现附加照片可能被识别为主图，影响主图定位与删除。 [编组](../../apps/desktop/src/develop/layer_tree_controller.ts#L842) · [主图识别](../../apps/desktop/src/develop/layer_tree_controller.ts#L773) |
| **P1 · 启用蒙版缺件时仍可能生成画面** | 装配无法核验范围时会跳过该蒙版。求值器找不到覆盖时保留原 alpha，关联背景也可能停用，结果仍可能进入出片。素材收集还会访问隐藏层，可能让与输出无关的缺件阻断渲染。按输出实际依赖判断阻塞，并提供节点级缺件诊断。 [蒙版装配](../../crates/lumicraft-service/src/layer_tree.rs#L122) · [素材收集](../../crates/lumicraft-service/src/layer_tree.rs#L358) · [蒙版求值](../../crates/lumicraft-core/src/layer_composition_eval.rs#L193) |
| **P1 · PNG 可能丢失图层透明度** | 流式 PNG 从原片和计划步骤预判 RGB/RGBA。旧栈有 `CompositionLayers` 步骤保护，图层树独立装配，可能产生透明却仍走 RGB。用不透明 JPEG 做源图，通过位移、隐藏或蒙版产生透明，回读 8 位和 16 位 PNG 的 alpha，并覆盖原票重试。 [不透明判定](../../crates/lumicraft-service/src/export_exec.rs#L1335) · [图层树计划](../../crates/lumicraft-core/src/plan/recipe.rs#L675) · [编码通道](../../crates/lumicraft-io/src/output.rs#L622) |
| **P1 · 在办、重试和重启续跑装配不同** | 基线上普通重试把 `layer_tree` 置空，冷启动重建读取档库当前修订，图层蒙版装配又从活动照片取源尺寸与身份。以非活动照片的确认版本出票，改当前照片、层序及版本后，对照首次成片、原票重试和重启续跑。补同身份附件后按原票重试。 [重试](../../crates/lumicraft-service/src/batch_export/retry.rs#L468) · [重启重建](../../crates/lumicraft-service/src/export_queue.rs#L372) · [蒙版源身份](../../crates/lumicraft-service/src/layer_tree.rs#L84) |
| **P1 · 文件型图层素材直接写最终路径** | 普通受管图片写入中断时可能留下半成品。对象名由平铺像素定位，宽高在回读时核对，同样的像素序列配不同宽高也会争用一个路径。使用包含尺寸和解释的内容身份，核验后原子发布。覆盖并发导入、中断后重试与同像素异尺寸。 [素材发布](../../crates/lumicraft-service/src/composition_asset.rs#L136) · [像素身份](../../crates/lumicraft-service/src/compositing.rs#L363) |
| **固定版本快照身份与兼容** | 基线把来源修订放在由像素摘要定位的对象头里，同画面不同修订会发生冲突。当前工作树已开始把照片、版本、修订令牌写到引用，并分离共享对象头。剩余验收包括同画面不同来源、不同尺寸、并发导入、旧对象与冻结票读回、清缓存后重开和从完整备份单独恢复。 [当前快照实现](../../crates/lumicraft-service/src/version_snapshot.rs#L45) · [任务 4、13、14](../../openspec/changes/2026-12-27-refine-photo-layer-composition/tasks.md) |

图层既有能力还需按 V4-18 任务收尾。已记录的缺口包括旧栈转换未把主体覆盖变成显式蒙版，附加片与组的蒙版网格、内缩及重链接精度，调整层目标计算以及背景关联求值顺序与列表不一致。这些都在活动提案覆盖范围内。 [设计与任务](../../openspec/changes/2026-12-27-refine-photo-layer-composition/design.md) · [独立审阅](../../openspec/changes/2026-12-27-refine-photo-layer-composition/review.md)

## 档库、备份和恢复

| 问题 | 证据与验收 |
| --- | --- |
| **P1 · 保存队列可让迟到的旧修订覆盖待写新修订** | 保存负载在会话锁内取出，释放锁后才入队。同一版本中，若 `r11` 先入队、`r10` 迟到，合并只比较已落盘修订，会删掉待写的 `r11`。维护排空也只检查队列、失败与许可，缺少和权威确认头的同一身份核对。用受控时序验证快照、保存状态、切片和备份覆盖最新确认。 [入队边界](../../crates/lumicraft-service/src/lib.rs#L2453) · [合并规则](../../crates/lumicraft-service/src/save.rs#L237) · [维护排空](../../crates/lumicraft-service/src/lib.rs#L6121) |
| **P1 · 回到历史步骤可能跨会话写入** | 服务从档库读出目标，再另取会话锁应用到当时的活动账本。命令未携带激活和基线。应固定原照片、版本与修订，读取后在写入位置复核。回归快速切图、换版、刚确认后立即建立保存点。 [历史服务](../../crates/lumicraft-service/src/history_flow.rs#L354) · [历史命令](../../apps/desktop/src-tauri/src/production/history.rs#L36) |
| **P1 · 保存点归集串到另一版本** | 用真实 SQL 在内存 SQLite 中复现了两个版本都含 `s1` 时，一个保存点匹配两份文档。步骤主键是 `(variant_id, step_id)`，归集连接只使用 `step_id`。验证同号历史跨版本、依赖归属和以后按版本恢复的范围。 [归集查询](../../crates/lumicraft-service/src/backup/bundle/manifest.rs#L375) · [表结构](../../crates/lumicraft-service/src/archive/history.rs#L28) |
| **P1 · 完整备份漏收受管素材与冻结依赖** | 当前版本归集只读取原片绑定，未遍历版本文档。历史和排版通用 `content_id` 会被标记为生成对象，归集阶段不会复制该类库外文件。实际导出队列的 `frozenDocument` 是 JSON 字符串，通用扫描器不会解析字符串，现有测试用了内联对象。用正式文档与票据类型遍历版本、历史、保存点、排版和队列，验证文件型合成素材、版本快照及仅冻结票可达的对象。保存的同步撤回前态也值得纳入同一依赖遍历。 [版本归集](../../crates/lumicraft-service/src/backup/bundle/manifest.rs#L320) · [分类与扫描](../../crates/lumicraft-service/src/backup/bundle/manifest.rs#L647) · [队列格式](../../crates/lumicraft-service/src/archive/batch_ops.rs#L143) · [现有测试](../../crates/lumicraft-service/src/backup/bundle/manifest.rs#L858) |
| **P1 · 重复载荷导致备份发布失败** | 两条不同路径的同字节原片拥有同一个包内落点。归集生成了去重复制计划，发布却遍历逐引用条目，第二次用 `create_new` 写同一落点会失败。将实际发布接到去重计划，核对清单、实际复制次数和两份原始绑定。 [去重计划](../../crates/lumicraft-service/src/backup/bundle/collect.rs#L137) · [发布循环](../../crates/lumicraft-service/src/backup/bundle/package.rs#L442) |
| **P1 · 同字节独立照片恢复重绑冲突** | 恢复把多个旧路径指向同一个新路径，档库却用路径和摘要区分两张照片。用真实表结构及重绑 SQL 在内存 SQLite 中复现了唯一约束失败与事务回滚。包内像素载荷可共享，恢复后的两张照片仍须各自保有绑定、版本与标记。 [恢复映射](../../crates/lumicraft-service/src/backup/bundle/restore.rs#L1182) · [重绑 SQL](../../crates/lumicraft-service/src/backup/bundle/rebind.rs#L125) |
| **P1 · 备份创建记录、暂存与补回执脱节** | 创建记录登记的暂存名与实际发布器生成的名字不同。重开补回执核对清单身份，现有单测即使缺快照文件也能得到 `published`。让一次操作的身份贯穿登记、暂存、发布和核验。测试复制中断、发布后回执丢失、清单有效但载荷缺失或损坏。自动副本轮换也应使用可恢复的校验结果。 [登记与发布](../../crates/lumicraft-service/src/lib.rs#L6291) · [实际暂存](../../crates/lumicraft-service/src/backup/bundle/package.rs#L378) · [补回执测试](../../crates/lumicraft-service/src/backup/bundle/creation.rs#L430) · [轮换判断](../../crates/lumicraft-service/src/backup/rotation.rs#L215) |
| **P2 · 项目重连预检和提交不一致** | 目录预检可把只有相对路径、缺原摘要的成员列为匹配，提交时跳过。混合项目可能显示定位已保存，但被跳过的成员没有迁移。明确区分已核验匹配、需要建立身份和无法重连，并按实际提交结果逐条回显。 [预检与提交](../../crates/lumicraft-service/src/project_flow.rs#L397) · [界面反馈](../../apps/desktop/src/shell/project_dialogs.js#L160) |
| **P2 · 历史全量写入与重开扫描** | 每次保存都序列化并写入当前步和两栈全部步骤。重开解析版本内所有历史行，孤立坏记录也可能导致整个历史栈回退。按新步骤和位置增量写入，按可达 ID 读回。核对长会话写入量、重开耗时、保存点与撤销重做。 [历史写入](../../crates/lumicraft-service/src/archive/history.rs#L107) · [重开读取](../../crates/lumicraft-service/src/archive/history.rs#L289) |

跨卷手动备份已有在目标父目录暂存的代码。旧工程汇总里的跨卷 `rename` 问题需按现实现复测，不能沿用旧诊断作为当前结论。 [目标卷暂存](../../crates/lumicraft-service/src/lib.rs#L6305)

## 出片、输入与性能

| 问题 | 证据与验收 |
| --- | --- |
| **P1 · 导出队列终态写入失败被忽略** | 最终状态更新及清除成功队列的错误可被吞掉。建议共享首次接纳、失败重试和重启恢复的依赖核验，并独立表达文件已发布、队列状态待核对。通过发布后中断、写入失败、迁移后续跑验证原文件不被重复发布。 [写回](../../crates/lumicraft-service/src/export_queue.rs#L130) · [结算入口](../../crates/lumicraft-service/src/export_queue.rs#L1004) |
| **P1 · 图层全屏缓冲与分带整图重算** | 蒙版先按完整成片网格分配。图层求值保留每层整屏 RGBA 缓冲，包括某些隐藏层。没有景深或散景共享帧时，图层分带回退会对每带重算整幅作品。先按实际活跃节点、蒙版和效果计预算，再让分带编码复用完整求值结果或经验证的区域计划。复测适窗、100%、低预算与后台出片并行。 [蒙版分配](../../crates/lumicraft-service/src/layer_tree.rs#L179) · [图层缓冲](../../crates/lumicraft-core/src/layer_composition_eval.rs#L176) · [分带回退](../../crates/lumicraft-core/src/exec.rs#L2109) |
| **P1 · 多效果叠加存在秒级交互延迟** | V4-17 候选的绘制记录中，RAW 柔肤拖动 3 秒没有有效候选帧，确认帧约 5.07 秒。JPEG 柔肤约 0–1 个有效新帧每秒，叠加创意效果后已明显掉速。实屏取证受 TCC 限制。沿用同一 RAW/JPEG、倍率与效果逐层定位显影、成像、回读、传输与绘制，记录有效新帧、首帧、补清与内存峰值。 [实测记录](../../artifacts/v4-17-verification/task16/perf.md#L24) · [规划测量口径](v4-change-plan.md#叠加效果与响应速度) |
| **P1 · 图片探测与解码存在预算空档** | PNG 探测在尺寸检查前复制块数据，ICC 在探测和解码时分别无上限解压。截断的 ICC 声明还有可能触发切片越界。受管图先全解码再检查像素和租预算，解码完成的素材还需结合持有寿命核算。统一先查尺寸、分配预算、解码及验证的顺序，给元数据单设上限。 [PNG 探测](../../crates/lumicraft-io/src/decode.rs#L141) · [ICC 解析](../../crates/lumicraft-io/src/declarations.rs#L194) · [受管素材解码](../../crates/lumicraft-service/src/composition_asset.rs#L116) |
| **P2 · 缩略图核验与解码分两次读源** | 目录和最近工作的小图先核验预期原片身份，再按路径重新打开用于解码，增加 I/O，也丢失了核验与消费同一份输入的保证。复用已核验字节，并把读取并发与解码预算统一纳入计算。 [工作区与最近工作缩略图](../../crates/lumicraft-service/src/session_flow.rs#L998) |
| **V4-19 前置 · 排版取景和透明边缘** | 画框采样未接收框宽高比，适应路径不能正确保持照片比例。旋转或翻转路径跳过圆角与描边，非预乘 RGB 插值会让透明像素中的颜色影响边缘。用横竖框、透明 PNG 和带描边画框建立预览与成片像素用例。 [画框变换](../../crates/lumicraft-core/src/layout_eval.rs#L399) · [取景与采样](../../crates/lumicraft-core/src/layout_eval.rs#L524) |
| **小项 · CLI 非法曝光值回落为零** | `regress` 把省略 EV 和显式提供的非法 EV 合并为零。脚本调用时需要分别检查参数、退出码及输出，作为 V4-23 或 CLI 定向修复项。 [CLI 参数解析](../../crates/lumicraft-cli/src/main.rs#L75) |

## 前端时序与正式验证

| 问题 | 证据与验收 |
| --- | --- |
| **P2 · 最近工作缩略图刷新后永久等待** | 直接执行前端加载器复现了切代清空排队项，却没有结算它们的 Promise。下一代同一条目继续复用旧 Promise。清理时结算被取消请求，合并请求按当前代次与数据身份区分。 [最近工作加载器](../../apps/desktop/src/shell/recent_thumb_loader.ts#L52) |
| **P2 · 换工作区后缩略图真实并发突破上限** | 实际加载器内存用例中，并发设为 2，五次切换累计发出 10 个未完成请求，状态只报告 2。清理可见状态与释放实际执行额度需要独立核对，覆盖换图、换组、关闭和过期回执。 [工作区加载器](../../apps/desktop/src/culling/thumbnail_loader.ts#L123) · [组图预览加载器](../../apps/desktop/src/culling/photo_set_preview_loader.ts#L371) |
| **P2 · 同激活代次的版本身份回退** | 直接执行入口的回执处理，先收到 `r3` 再收到迟到的 `r2` 时，前端令牌退回 `r2`。同步或出片可能因此携带过期身份。统一按激活、版本和请求顺序接纳权威回执。 [版本身份刷新](../../apps/desktop/src/production.js#L1290) |
| **P2 · 门禁绿灯不能覆盖目标安装包** | GitHub 全量门禁运行在 Intel macOS，Gitee Go 只跑洁净度，正式候选当前要求 Apple Silicon。部分 Metal 和本机 RAW 测试因条件缺失直接返回。保留现有门禁，在目标机上增加最小的安装包验证，并显式区分实际运行、跳过与未验证。 [GitHub 门禁](../../.github/workflows/ci.yml#L17) · [Gitee 门禁](../../.workflow/ci.yml) · [候选要求](../../apps/desktop/scripts/build-candidate.sh#L21) · [条件测试](../../crates/lumicraft-service/tests/color_chain_metal.rs#L1918) |
| **P2 · 测试与实际入口的缺口** | 基线图层测试有些只检查迟到回执返回空值，模拟写入已经发生。还有测试按正则要求选片接线出现在 `production.js`。把关键断言放到正式装配、服务命令、最终画面以及重开后的状态。 [图层回执测试](../../apps/desktop/tests/develop/layer_tree_controller.test.js#L393) · [选片接线测试](../../apps/desktop/tests/culling/sample_consistency.test.js#L127) |

## 完全拆散 `production.js`

基线入口为 13,543 行。V4-18 迁出图层面板后的盘点快照仍有 13,025 行、137 个顶层状态字段和 223 处 `addEventListener` 调用。开图回执函数单独访问 67 个顶层状态字段。修改目标是由功能模块持有状态、事件与生命周期，正式入口只触发装配。 [全局状态](../../apps/desktop/src/production.js#L660) · [开图回执](../../apps/desktop/src/production.js#L11689)

最终入口形态示例。

```js
import { startDesktop } from "./shell/start_desktop.js";

await startDesktop({ window, document });
```

| 归属 | 迁移内容 |
| --- | --- |
| `shell/` | 启动、空白态、最近工作、窗口菜单、设置、任务、备份和退出。装配入口显式安排初始化和销毁顺序。 |
| `culling/` | 浏览目录、照片带、标记、选择、比较及选片导航。向修图发送带照片和版本身份的打开请求。 |
| `develop/session/` | 打开照片、切图切版、权威确认文档、草稿、修订、保存与历史。集中核验会话与版本回执，向其他模块暴露窄接口。 |
| `develop/canvas/` | 预览帧、取景、坐标、原生显示层、覆盖以及指针分发。按下时确定工具归属，移动、松手和取消沿同一手势处理。 |
| `develop/tools/` | 构图、光色、范围与蒙版、修复、人像、风格、图层等。工具持有候选、面板、笔迹和监听，复用既有手势结算。 |
| `sync/`、`export/`、`layout/` | 同步负责预查、确认、撤回和重试。出片使用已冻结的数据与观察状态。排版拥有自己的文档、画布与票据。 |

建议第一批迁启动、菜单和诊断装配并覆盖入口行为，第二批迁修图会话，第三批以查看与抓手为切片迁画布，再逐工具迁移。最后移除过渡接线。使用已有[面板生命周期](../../apps/desktop/src/shell/panel_lifecycle.js)和[手势控制器](../../apps/desktop/src/develop/gesture_controller.ts)，让构建、销毁和监听清理可重复验证。每批核对开图、工具切换与效果状态。专项收尾用同一候选走通开图、换片换版、预览、松手确认、撤销、保存后重开和出片。保持当前 ESM 构建的正式入口路径，新迁模块走严格 TypeScript。

Rust 服务的结构整理可单独立项。基线 `lumicraft-service/src/lib.rs` 有 8,308 行，预览、比较、导出各自选择配方编译与附件装配入口。先将冻结依赖与确认修订边界收口，再按保存、预览、出片和备份职责分离。 [预览装配](../../crates/lumicraft-service/src/lib.rs#L2809) · [配方编译入口](../../crates/lumicraft-core/src/plan/target.rs#L283)

## 具体文件归属

| 当前文件 | 建议归属与理由 |
| --- | --- |
| [`src/culling/sample_app.ts`](../../apps/desktop/src/culling/sample_app.ts) | `tests/culling/fixtures/`。正式入口图不可达，当前由样例一致性测试引用，内容是样例数据与内存命令替身。正式卡片保留在选片模块。 |
| [`src/culling/photo_compare.js`](../../apps/desktop/src/culling/photo_compare.js) | `isolated/culling/`。正式入口图不可达，仅其自身测试引用。正式选片比较走 [`curation_compare.js`](../../apps/desktop/src/culling/curation_compare.js)，先核对可迁到实际入口的断言。 |
| [`src/develop/adjustment_actions.js`](../../apps/desktop/src/develop/adjustment_actions.js)、`src/shared/sync_*`、[`src/shell/c10_ui.js`](../../apps/desktop/src/shell/c10_ui.js) | 同步职责收进 `src/sync/`，将仍属单图调整的逻辑交回修图工具，按职责命名原工单文件。 |
| [`src/shared/region.js`](../../apps/desktop/src/shared/region.js#L165) | 坐标与裁剪计算归画布几何，`savePending` 与 `historyEnabled` 归修图会话。 |
| [`src/shared/session_open.js`](../../apps/desktop/src/shared/session_open.js)、[`src/shell/version_workspace.js`](../../apps/desktop/src/shell/version_workspace.js) | 随开图、历史及版本归属迁到 `develop/session/`。 |
| [`src/develop/diagnostics_view.ts`](../../apps/desktop/src/develop/diagnostics_view.ts) | 迁到 `shared/`。修图画布与导出都依赖其诊断解码、警示与标签投影。 |
| [`scripts/glyphs.swift`](../../apps/desktop/scripts/glyphs.swift) | 正式候选会编译并携带 Core Text helper。随打包接线迁到 `src-tauri/native/` 一类的原生运行时源码目录。 [候选构建](../../apps/desktop/scripts/build-candidate.sh#L28) |
| [`lumicraft-service/src/composite_test.rs`](../../crates/lumicraft-service/src/composite_test.rs) | 文档称仅测试启用，模块实际上编译进普通库且暗藏测试提交入口，现有外部集成测试依赖它。整理 Rust 测试时将测试接缝显式归入测试支持，保留集成测试验证能力。访问私有实现的单测可以随所属模块保留，按行为命名。 [服务模块声明](../../crates/lumicraft-service/src/lib.rs#L25) · [集成测试调用者](../../crates/lumicraft-service/tests/composite_witness.rs#L28) |

`production.html`、`production.css`、薄入口 `production.js`、`prototype/`、`isolated/` 和仓库根构建配置已有明确用途。目录调整跟随功能迁移，同一提交内更新导入与测试。 [现有目录约定](../../apps/desktop/README.md#结构)

## 建议交付顺序

1. **完成 V4-18 的正确性验收。** 优先核对编辑意图隔离、图层像素与透明 PNG、冻结票三条路径、素材与旧档。
2. **先做保存、完整备份、恢复和原票续跑专项。** 组合夹具包含两张同字节独立照片、多个版本、历史保存点、受管图片和待续跑任务。在独立数据根核对内容和归属，覆盖写入中断、乱序回执、缺件补回与实际成片。
3. **把 `production.js` 完全拆散作为独立 Change。** 若希望先开始前端整理，启动和壳的纯接线可以提前迁。会话与保存边界的改动和上一专项共用同一套回执与持久化判据。拆完后正式入口只启动应用。
4. **单列性能和目录小清理。** 先收有证据的重复 I/O、预算空档、历史全量写入与重复成像，再按同一负载衡量成像与显示。Apple Silicon 候选验证跟随每轮交付。

## 已验证与限制

- 基线的图层前端测试 23/23 通过。额外内存用例复现了并行写入丢编辑、换底草稿跨图、编组改序与解组失去组状态，附加照片被识别为主图也已在基线控制器中核到。并行写入与跨图草稿在随后观察到的 TS 控制器中复现。
- 最近工作与缩略图相关前端测试 15/15 通过。额外内存用例复现了最近工作请求不结算、换组突破缩略图并发和版本令牌回退。
- 内存 SQLite 使用项目真实表结构和 SQL，复现了保存点跨版本归集，以及同字节原片重绑的唯一约束冲突与回滚。
- 检查结束前的 TypeScript 无输出检查通过。正式 ESM 导入图核对了测试样例与旧比较模块的不可达状态。未重跑 Rust 全量门禁、安装版和故障注入。已有 V4-17 性能只引用原取证，不用于推断 V4-18 候选已达标。

# V4-05 · 实施任务

范围见 [V4-05 规划](../../../docs/engineering/v4-change-plan.md#v4-05-raw-曝光到实际成片)、[需求 11](../../../docs/product/v4-positioning.md#修图工作区)和[工程随记](../../../docs/engineering/v4-issues-and-requirements.md)。在任务下登记实施结果，原始测量和成片回读保留在 `artifacts/v4-05-verification/`。

## 1. 对照基线

- [x] 1.1 准备包含高光、暗部和可定位细节的同批真实 RAW、JPEG，建立可复用的起始修订、效果阶梯、三种倍率和输入序列。在留存 V3 `d4e2dbb` 与修改前 V4 候选用隔离库测首次开图、预热重开、慢拖、反向、松手补清和切图，记录可取得的基线及缺项。（需求 11，随记 43）
  - 实际结果：样片与清单 `artifacts/v4-05-verification/fixture_manifest.json`（`_DSC3073.NEF`/`_DSC3073.JPG`、`DSC_0055.JPG`、`_DSC3505.JPG`；起始修订 r0；效果阶梯 L0–L5；倍率适窗/100%/自定 1.5×；输入序列慢拖/反向/取消/两次手势/松手切图/松手导出）。`scripts/v405_baseline.py` 在隔离 HOME 对 V3 留存安装版与 V4-04 安装版（修改前候选）各测 DSC_0055.JPG 与 _DSC3073.NEF（另加 _DSC3073.JPG）：冷开进入→首帧 401.6/565.2 ms（v3）对 412.7/577.8 ms（v4pre）；预热重开 4.13–4.14 s（应用启动占主体）；慢拖 27 张不同摘要，sent→draw 中位 10 ms（JPEG）/22–23 ms（RAW），帧间隔中位 46–48 ms、p95 92–97 ms，末输入→清晰 63–79 ms；反向 JPEG 17 帧/17–18 ms、RAW 11–12 帧/26–27 ms（源 44 ms p95）；切图 sent→draw 30–31 ms（JPEG→RAW 首帧 126 ms）；应用 RSS 峰值 1.67–2.36 GB。原始数据 `artifacts/v4-05-verification/baseline/*/measurement.json` 与汇总 `baseline/summary.md`。缺项：WebKit 子进程内存无法按 ppid 归属；V3 无 switchDiagnostics；冷开/重开画布尺寸不同。
- [x] 1.2 从正式滑杆将末输入、确认、正确画入关联到同一手势。复用 V4-01 的切换端点，补测后台准入、显影、成像、转换、传输和绘制。用同一输入对照诊断开关的干扰，检查上屏采集能否独立计帧，记录时钟、采集开销和可观察边界。（随记 37、43、47）
  - 实际结果：`scripts/v405_gesture_trace.py` + `scripts/probes/sck_display_probe.swift`，结果 `artifacts/v4-05-verification/gesture-trace/*.json`。同一 intent 关联：26 条 target（0.10→1.35 EV）→27 candidate accepted（0 拒绝）→27 preview sent→27 张不同摘要候选→commit 后 confirmed（seq 30）；末输入 1.35 = 滑块末值 = 档库 `photo_edit` 曝光 1.3500001，修订 1；末输入→清晰 77 ms、松手→确认 1 ms、松手→清晰 33 ms。分项（RAW 中位 ms）：request→response 19.1（render 含准入+缩放 RAW 显影+to_display 18.92、encode 0.14、准备 0.05）、bytesMs 21、paintMs 1、sent→draw 23；JPEG 对应 9.89（render 9.7）/12/1/14；diag stages `to_display` 30 帧最大 2.3 ms，RAW 适窗曝光走 `try_raw_fit_fast` 无 working/execute 阶段。诊断开关干扰：off/C12/DIAGNOSTICS/全开 四组 27 帧、间隔中位 46–48 ms、p95 93–99 ms、松手→清晰 34 ms，差异在噪声内。上屏：ScreenCaptureKit 已授权，画布区 3.2 s 收到 275–298 帧（120 Hz，约半 idle），慢拖期间 52–57 个内容变化帧（每照片帧约 2 次屏幕更新）；displayTime 与 PTS 一致，采样回调晚约 33 ms；start 26–28 ms/stop 4–6 ms；与无采集相比无显著干扰。可观察边界：SCK 无 JS/Rust 共享时钟，不能单独区分照片帧与控件/合成更新。
- [x] 1.3 从正式组件固定回执、本机 WKWebView 和实际安装版取可比的切换样本。对照选片／修图往返、连续换片与展开光色，分别记录面板可操作和正确照片画入，登记在途请求、监听、DOM、内存及空闲状态，定位随使用累积的成本。（随记 47）
  - 实际结果：新增 `scripts/probes/wkwebview_workspace_probe.swift`（正式组件 + 固定回执，`switch/wkwebview-workspace.json`）与 `scripts/v405_switch_samples.py`（安装版，`switch/installed/samples.json`、`switch/installed-lightcolor/samples.json`），复跑旧探针 `switch/wkwebview-fixed-receipts.json`。WKWebView 52 样本（往返 10、连续换片 30、展开光色 12）全 ok，panelReady≤2ms、canvasDrawn≤2ms；window 监听恒 14、DOM 262（修图）↔11（网格）、在途峰值/空闲 0；元素级监听随建栏累积但属已脱离文档的节点（可回收）。安装版：选片→修图首开 photo-switch 面板 11 ms/画面 67 ms，同片返回再进入复用会话（滑块 257–371 ms、回网格 222–239 ms）；连续换片 ×8 面板 3–4 ms、画面 19–136 ms（首次 RAW 136 ms）；展开光色（构图→光色）外部 101–110 ms，构图面板 5–9 ms/画面 22–34 ms，回光色面板端点未配对（null）/画面 20–21 ms（记入 3.x 核对）；276 次资源采样：应用 RSS 峰/空闲 2.45 GB 不回落、CPU 峰 71% 空闲 0%、AX 节点网格 129→修图 256–257 稳定；WebKit 子进程不可归属。缺口：安装版无 JS 内省，以探针与 AX 代理。汇总见 `artifacts/v4-05-verification/section1-summary.md`。

## 2. 末值确认与正常入口

- [x] 2.1 将正式曝光手势接入严格 TS 控制器及实际 Rust 命令契约。验证滑杆及读数即时更新，较慢的 begin/apply 回执不会回拨新输入。覆盖鼠标、键盘、辅助功能单步、数值和复位，维持画布、光色和照片带现有布局与控件生命周期。（需求 11，随记 30、37）
  - 实际结果：共享契约迁为严格 TS（`shared/slider_gesture.ts`、`patch_queue.ts`、`gesture_settle.ts`）；新增 `develop/gesture_controller.ts`（激活身份绑定、一在途一待办合并、末值冲刷、确认/取消、latest 判定）与 `develop/slider_binding.ts`（滑块事件绑定与即时读数/视觉）。`production.js` 的 `bindSlider`/`applyPatches`/`ensureGesture`/`finishGesture`/`cancelGesture` 接到控制器，`state.gesture`/`state.gesturePending` 由控制器同步；面板布局/照片带不变。`tests/develop/gesture_controller.test.js` 14 项 + `slider_binding.test.js` 5 项：慢 begin/apply 回执 `latest=false` 不回写控件、0.8 被最新 1.2 合并；数值/复位 `commit:true` 一次结算；指针/键盘/辅助功能单步/失焦/清理。
- [x] 2.2 把手势确认结算从清晰帧等待中拆出。覆盖反向即松手、重复结束、取消和拖回起点。让第二次松手早于第一次确认回执，并注入已确认回执丢失、账本推进后快照发布失败，按原身份核对实际修订、历史步数和末值。（需求 11，随记 30、37、43）
  - 实际结果：Rust 服务新增 `IntentSettlement`（confirmed/unchanged/cancelled/rejected/unsettled/unknown）按原激活/会话/令牌/意图有界保留，`draft_commit_intent` 返回可判别结算、同身份重试复用与补齐发布不重提历史，新增 `intent_settlement` 与 `prod_gesture_settle_status`，首批非法记 rejected；`crates/lumicraft-service/tests/intent_settlement.rs` 7 项通过（含注入`账本已推进但快照发布失败`后补齐发布、历史仍 1 步、重复失败维持 unsettled、未知身份/激活不符 unknown）。前端 `finish()` 只等结算（`requestClearFrame` 独立请求、不阻塞），重复结束复用同一 promise、只确认一次；反向即松手只确认末值；取消/拖回起点/取消先于 begin；第二次松手早于第一次确认回执时前一笔结算后才登记下一笔；已确认回执丢失按原令牌/意图/激活查询得 confirmed；发布失败按原结算补齐；未明时保留下一笔待处理输入，可判别后继续。`gesture_controller.test.js` 覆盖全部场景。
- [x] 2.3 将确认结算接到照片带切片、版本切换、撤销重做与保存。验证松手立即操作只等待必要的结算和落盘策略，慢终帧或迟到错误不阻塞新画面。覆盖末值拒绝、保存失败后留在原片和重试，以及重开后两次手势各对应一步历史。（需求 11，随记 30、43、47）
  - 实际结果：`production.js` 新增 `mayLeaveWithSettle`（先 `settleBeforeContextChange()` 再 `leaveController.mayLeave`）覆盖退出/换片/选片进入/项目与选片激活；`openPath`、`openWorkspacePaths`、`performGroupActivation` 在调用服务前等结算；`version_workspace.switchVariant` 经 `beforeSwitch` 同入口；撤销/重做/上下文失效沿用两处入口改接 `settleBeforeContextChange`（只等确认结算，不等清晰帧）。未松手拖动在离开前按既有取消规则处理；慢清晰帧或迟到结果不阻塞新画面（控制器在结算后独立请求清晰帧）。保存失败/重试仍走既有 `leaveController`/`saveStatus` 策略；末值拒绝时 `finishGesture` 提示且 `onSettled` 回读确认文档。重开后两次手势各一步历史与保存失败留在原片由 4.1 走查核对（服务层提交/重开沿用既有账本与存档事务）。
- [x] 2.4 给正式单张导出按钮和 `⌘E` 接通同一异步结算入口。验证清晰帧慢或失败仍可核对已确认值，末值被拒或未明时停在预检前，等待中换片作废原导出意图。核对预检后换版要重新核对，已提交的成片按冻结修订写出。（随记 30、37、43）
  - 实际结果：`export_controller.js` 新增 `requestOpenExport` 异步入口，导出按钮与新增的 `⌘E`（输入框、已打开面板、弹窗与网格不接管）共用；`production.js` 的 `guardExportEntry` 记录发起时激活/照片/版本与导出序号，`gestureController.awaitSettleDecision()` 等待可判别确认结算（含取消未松手拖动、按原身份重试未明）；等待中身份变化或新导出请求作废原意图；末值 rejected/unknown/unsettled 停在预检前并给出原因；确认后 `openExportDialog` 才捕获当前修订上下文。清晰帧慢/失败不影响核对已确认值（结算已拆开）。预检后换版重新核对与已提交按冻结修订写出沿用既有 `exportContextStale`/`prod_export_preflight`/`prod_export_begin` 链。`tests/export/export_controller.test.js` 新增 1 项验证按钮与 ⌘E 共用闸口。

## 3. 渲染调度与加速选择

- [ ] 3.1 将正式画布的预览请求和帧接纳提取到有类型的边界。核对适窗、100%、自定倍率和现有观察方式的取景。用正式补丁及取帧命令持续送入快于渲染的有效输入，确认松手前可画多张序号递增的候选。覆盖反向、确认、取消、换片、切版和变更显示环境，核对过期画面、错误和覆盖层回收。（需求 11，随记 30、37、43）
- [ ] 3.2 让 Rust 调度统一持有执行槽、待办替换和完成移交。令旧命令跨过界面截止，在它迟到前登记并替换待办，核对只有最新一项随后执行，各请求和帧 ACK 都能结算。用临时预算不足和真实传输失联的受控场景验证确认值保留、可重试，以及服务实际隔离后的恢复反馈。（随记 30、37、43、47）
- [ ] 3.3 用真实 RAW 在正式取景条件比较现有链路与 Core Image／Metal 的代表性连续处理。核对已显影底图复用、复制及中间资源，走到画布验证颜色、取景和覆盖；涉及原生呈现时从正式 EDR 命令取证，记录采用或保留现有呈现的理由。（随记 37、43）
- [ ] 3.4 按基线修复已经定位的主要可修成像或传输瓶颈。对选用路径验证引擎语义、缓存命中与正确失效、内存压力退回、后台导出并发；用同一输入量化改善或说明观测差异。保留完整效果和 100% 真实细节。（随记 30、43、47）
- [ ] 3.5 用 V4-01 正式构建与测试发现入口核对修改后的滑杆、TS 控制器、画布、Tauri 命令及 Rust 服务连通。迁移仍有效的断言，清理被替代的入口和重复测试，登记有实际调用者的保留路径；核对其他共用滑杆和裁剪草稿不回退。涉及 EDR 时说明隔离控制器断言的处理结果。（需求 11，随记 30、37）

## 4. 候选版走查与交付

- [ ] 4.1 在候选安装版从正式入口用 RAW 和 JPEG 分别慢拖、快速反向、取消、连作两次、松手即切图、撤销重做并保存退出。加测松手立即打开单张导出，核对面板采用的修订。重开核对原片、版本、末值和历史，真实写出并独立回读。在同取景、尺寸和色彩条件比较正式预览及成片的暗部、亮部、颜色和局部位置。（需求 11，随记 37、43）
- [ ] 4.2 复跑分层效果与界面切换采样，单列首次／预热、适窗／100%／指定倍率、后台导出开关及早中晚和空闲资源。逐秒报告有效新照片帧、帧间隔和连续停顿，核对输入到底图变化及松手到清晰画面的延迟；记录达成条件、落后时段、上屏缺口和 V4-08、V4-12–18、V4-25 的复测输入。（随记 43、47）
- [ ] 4.3 用同一份 V4-01–05 候选包完成首包联测。打开含 RAW、JPEG 与同拍配对的文件夹，精选第 1、3 张，从照片带由 1 切到 3，调曝光、撤销、重做、保存退出，从原位置重开后出片并核对文件。另在隔离档库复用或补验恢复迁移期间旧输出目录无新写入。（V4-05 首包联测）
- [ ] 4.4 整合后统一运行一次全量 `./scripts/check.sh`，复用同一构建已有的有效证据，记录候选包、正常入口结果和未测条件。完成后合入能力增量，更新活动和归档索引。（新开发流程）

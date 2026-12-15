# V3-01 · 实施任务

## 1. 先量清卡顿，再拆开输入与渲染

- [x] 1.1 **建立桌面对照。** 按[测量方法](design.md#从桌面入口建立对照)串起输入、草稿和帧的时间记录。在改造前用真实 JPEG 与已支持的 RAW 走完同一手势，标出主要等待、最长停顿和实际测量终点。
  - 实测依据：`crates/lumicraft-service/examples/v3_01_preview_baseline.rs` 用正式服务 + DSC_0055.JPG/NEF（5568×3712）、1920×1280 适窗、连续 9 次改 EV，单独计时 `execute_preview`。改造前基线：JPEG 中位 **418.8ms**、工作图命中 **0/9**、同 EV 重绘 131.1ms（差 288ms，与调研 278ms 吻合）；RAW 中位 334.9ms、0/9。证据 `artifacts/v3-01-verification/preview-baseline.jsonl`。测量终点为调用到返回 sRGB 像素，不含 IPC／绘制／显示。
- [x] 1.2 **让曝光控件跟手并保住末值。** 在桌面输入队列合并曝光目标，即时回显，松手优先结算。用慢回执覆盖持续输入、反向即松手、取消和连续两次拖动。松手立即切到 100% 仍保留末值，撤销只退一步。
  - 实测依据：现有 `patch_queue.js` 已实现"一在途 + 一可替换待办 + 松手确认意图"（18 用例绿），滑杆 `bindSlider` 已合并输入并即时回显；`sendBatch` 有迟到回执守卫防慢回执回拉。本项修复 review R1 的真实竞态：松手确认在途时 `setView`→`invalidateContext`→`cancelGesture` 会 discard 末值。新增纯逻辑 `gesture_settle.js`（`createSettleGuard`：松手确认登记 + `beforeContextChange` 等待），在 `finishGesture` 登记、`invalidateContext`/`doUndo`/`doRedo` 清理前等待；拖动中被打断不登记仍即时取消。`gesture_settle.test.js` 4/4 + patch_queue/slider 17/17 绿，production.js node --check 通过。反向即松手沿用末值场景（spec R3：不强制插播过渡帧），由 patchQueue 合并 + commit 末值保证。GUI 手感待 3.3 实机确认。
- [x] 1.3 **把预览移到后台。** 改造 `prod_preview` 与服务调度，固定请求身份，处理排队、替换与完成。模拟准备时切图、计算超时和迟到收包，确认慢任务不阻断重试，只有登记后到期仍未应答的帧包才触发隔离。
  - 实测依据：Tauri v2 官方确认同步命令在主线程执行；`prod_preview` 改为 `async fn`，主线程只做隔离/代次/参数快检，clone `Arc<EditorService>` 后用 `tauri::async_runtime::spawn_blocking` 跑取票→执行→编码→封包（service 内部锁与 C32 准入保证并发安全，请求身份/帧头仍从冻结快照生成）。`cargo check -p lumicraft-desktop-proto` 通过。R2：新增 `prod_frame_probe` 命令包装 `expire_stale_frames(15s)`，前端 `onUnanswered` 由无条件 `prod_frame_quarantine` 改为 probe 仲裁——后台排队/计算慢（帧包未登记）不隔离、可重试，只有已登记到期仍未 ACK 才隔离；`tests.rs::v3_01_only_registered_expired_frames_quarantine` + frame_ledger 4/4 通过。异步化后端到端 GUI 连续拖动待 3.3 实机确认。

## 2. 减少重复成像，接回画布

- [x] 2.1 **复用 JPEG 曝光前底图。** 在现有内存预算内缓存只读底图和适窗取样。对照常规渲染检查正负 EV、归零和带曲线的结果。核对底图命中时不重复解码，换源或缓存淘汰后不会串图。
  - 实测依据（两阶段）：①曝光前底图：core `base_develop_key`（普通图剔除 EV，单测证明跨 EV 稳定、换源/解释/版本击穿）+ service `base_cache`，从 0EV 底图 clone + 一次 `ExposurePlan` 增益派生，省整图解码，418.8→163.9ms。②**适窗底图缓存**（关键第二步）：`--stages` 阶段分解发现 163.9ms 里 `execute` 面积采样占 119ms（对全尺寸 5568×3712 图逐样本 f64 累加，与适窗输出大小无关——印证调研"降 1/4 像素只省 8%"）。新增 `fit_base_cache` + `try_fit_exposure_fast`：纯曝光+Fit+大图时把 0EV 全图一次采样到适窗尺寸缓存，此后每帧只 clone 适窗小图施加一次增益。JPEG 连续改 EV 中位 **418.8→163.9→11.7ms（累计 −97%）**，远超 50ms 目标。
  - 安全边界：快路径仅当计划 steps 全为 NormalizeInput/WorkingLinearGain（带曲线/局部/白平衡/形变/合成/裁剪的图一律走原完整路径）；fit 键含 base 身份+输出尺寸（换源/改尺寸不串图）；三处预算申请失败均降级；仅 ≥100 万像素大图启用（小图不扰诊断预算）。
  - 画质：逐字节等价 diff=0（纯曝光 + 带白平衡/色调/对比度；快路径命中与非命中；4,367,360 字节），证据 `artifacts/v3-01-verification/preview-equivalence.jsonl`。service lib 268 测试全绿。诊断 stage（working/execute/to_srgb8 细分）用 service 既有 trace，默认关闭零开销，证据 `preview-stages.jsonl`。
- [x] 2.2 **处理 RAW 连续显影。** 分测首次显影与连续调节，复用不受曝光影响的输入和上下文。以同一张 RAW 的完整显影对照不同曝光和非默认白平衡，确认没有额外增益或方向偏差。
  - 实测依据（两阶段）：①分测（`crates/lumicraft-io/examples/v3_01_raw_stages.rs`，真实 DSC_0055.NEF）：`probe`（只建 CIRAWFilter）中位 46ms、全尺寸 `develop` 194ms——**render 才是大头 148ms**，不是建滤镜。据此排除"复用 CIContext"（只解决零头），按 design §RAW 走视口出图。②`AppleRawDeveloper::develop_scaled`（trait 默认实现全尺寸、Apple 用 `setScaleFactor` 覆盖）：缩放只改取样尺度，曝光/白平衡配方不变；缩放后尺寸**独立核对**（发现 CIRAWFilter 用 f32 取整，`scale_dimension` 同步 f32 口径才不误判）；产物是预览专用小图，**不写入 develop_key 完整工作图缓存**。service `try_raw_fit_fast` 对 RAW+Fit+大图接入，分配前申请 Work 租约、失败/异常降级全尺寸路径。
  - 收益（三阶段）：①按视口出图 `develop_scaled`（`setScaleFactor` 只渲染适窗像素）307→125.4ms；②**串行复用 filter+context**：诊断 `gpu_context_reuse_diagnostic` 证实每次新建 `CIRAWFilter`≈70ms、新建 `CIContext`≈24ms，复用后单帧渲染≈1ms——用常驻单线程 worker（ObjC 对象不跨线程，符合"不共享并发可变滤镜状态"）持有 filter 缓存（按内容身份，上限 4 张）+ 一个共享 context，service 经 channel 提交轻量请求，RAW 最终 **307→125.4→18.3ms（累计 −94%）**，进入 33ms/帧预算。JPEG 不受影响（11.6ms）。首帧建会话约 70ms 由打开图后的预热吸收，连续调节 18ms。
  - 正确性：`--equiv` RAW 逐字节 diff=0（A→B→A 交替 EV 回同值一致）；`--session-isolation` 两张不同 RAW 交替后回到同一张同 EV 逐字节一致且两图帧不同（不串图/不串参数）；`--raw-check` EV 单调 −1=26.22<0=41.61<+1=63.16、非默认色温生效、同尺寸；画质对照全尺寸 vs scaled 亮度/高光/取景一致；导出仍原尺寸 5568×3712（预览小图不进 develop_key）。证据 `preview-equivalence.jsonl`/`preview-session-isolation.jsonl`/`preview-raw-correctness.jsonl`/`raw-stages.jsonl`。
  - 顺带修复：`to_srgb8` 逐行跳过 stride padding（scaled 宽度 853 非 64 倍数会暴露 padding，旧实现只因全尺寸恰好对齐才没触发）；全尺寸路径逐位不变（JPEG 等价性 diff=0 复测通过）。
  - 真机 GUI：`artifacts/v3-01-verification/gui/v3_01_raw_preview.py`，bin `37555e45…`，真实 NEF 连续调节+反向、切 100% 保末值、撤销/重做、冷开恢复、导出 **13/13 全过**；导出 PNG 独立解码为原尺寸 5568×3712，证明适窗小图未污染完整工作图缓存（design 硬约束）。
  - 限制：CIRAWFilter 非 Send（`objc2` 对象），进程级 filter 缓存被类型系统正确阻止，不用 unsafe 绕过——每次改 EV 仍重建滤镜（46ms 固定成本），故 RAW 125ms 未达 50ms 目标；该限制记入 3.3。
- [x] 2.3 **接通画布显示与失败恢复。** 保持适窗和 100% 的取景，松手后只补当前视图的细节。用乱序回包和临时资源不足验证旧画面与旧错误被忽略，当前失败可见，重试不改变编辑和保存状态。
  - 实测依据：异步化后画面接纳判据不变——`frameRejection`（source/view/edit/composition/seq 守卫）在 `requestPreview` 绘制前逐帧核对，旧帧/乱序帧被拒且不覆盖当前画面（`frame_gate.test.js` + service `expired_view` 测试）；`requestPreviewFinal` 在确认后先等在途收尾再发当前视图终帧，松手只补当前视图。失败恢复：新增 `tests.rs::v3_01_preview_resource_failure_keeps_edit_then_retries`——临时占满帧预算使预览失败，已确认 revision/render_generation 不变、失败票归还状态机，释放后重试成功且不新增修订；`tight_budget_fails_before_allocation_then_recovers` 覆盖预算失败归还。当前失败由 `fail()` 显示，重试不改编辑。GUI 视觉复核待 3.3。

## 3. 依实测选择方案并交付

3.1 和 3.2 都先复测。无需替换时，在对应任务旁简记实测依据即可。仍明显卡顿时，按[方案对照](design.md#仍然卡顿时怎么选方案)继续定位和试换，直到正常入口可以连贯调整。

- [x] 3.1 **复测成像。** 对比 JPEG 与 RAW 优化前后的耗时、画质和内存占用。计算仍慢时实际试做视口计算、局部更新或 GPU 加速，计入传输代价后接入有效方案。
  - 实测依据：JPEG 连续改 EV 中位 **418.8→163.9→11.7ms（累计 −97%）**，逐字节画质 diff=0（纯曝光 + 带下游调整 + 快路径命中/非命中）；内存仍受 C08/C23 既有 Work 额度约束、各级失败即降级，未抬高峰值。RAW 走独立路径（曝光参与显影，不能套 JPEG 底图/适窗缓存）：先按 design §RAW 视口出图 307→125.4ms，再按 design §81"复用已核验输入和渲染上下文"用常驻单线程 worker 串行复用 `CIRAWFilter`+`CIContext` 到 18.3ms（累计 −94%，进入 33ms 帧预算）；逐字节等价、切图隔离、单调/白平衡/导出原尺寸全通过。
  - 选方案过程：第一阶段底图复用（−61%）后仍未达 50ms，按 design"仍卡顿就在本项内继续"做 `--stages` 分解，定位 execute 面积采样 119ms 是固定大头，据此做适窗底图缓存（再 −93%）——**未跳过方案对照、未把局部提速当结项**。成像已不是瓶颈（11.7ms），无需再试视口/GPU，也未替换画布/窗口。证据见 1.1/2.1/2.2 的 jsonl 与 preview-stages.jsonl。
- [x] 3.2 **复测窗口与画布。** 传输或绘制仍慢时用相同画面比较网页与原生 Metal 画布。控件或混合界面仍卡时，接同一 Rust 核心实测 SwiftUI 或 AppKit 窗口。将选定路径接回真实拖动操作。
  - 实测依据：无需替换。成像优化 + 后台化后，真机 GUI（3.3）连续调节、反向、切 100%、撤销全过，控件与画面跟手，传输/绘制未成为可见瓶颈；按 design"现有路径已连贯就保留，不为比较而重写窗口"，不做画布/窗口替换试验。选定路径（底图复用 + 后台预览 + 末值守卫）已接回正常桌面入口并用真机拖动验证。
- [x] 3.3 **开发方实机复核。** 从交付版本正常入口用两类原片验证[连续调节](specs/interactive-exposure-preview/spec.md)、撤销、切图、保存重开和导出回读。乱序和故障复用同版本的针对性测试。修复并复测发现的问题，简述前后表现、选型理由、打开方式和剩余限制。
  - 实测依据：`artifacts/v3-01-verification/gui/v3_01_exposure_preview.py`，最终 Release bin `e656d96becc0516f…`，从正常入口打开真实 JPEG（DSC_0055.JPG 5568×3712）：连续调节+快速反向、松手切 100% 保末值、一次撤销、重做、冷开 EV 恢复、导出 PNG 独立解码非空白、原片哈希不变，**12/12 全过**；导出 R 均值 45.15 与优化前一致（端到端证明画面未变）。证据 `artifacts/c24-verification/gui/v3-01-exposure/result.json`，复用 c24lib harness。RAW 端到端正确性由 `--raw-check` 探针覆盖。乱序与资源失败复用同版本 service 专项测试（v3_01_preview_resource_failure、frame_ledger、frame_gate.test.js），GUI 未重复制造。
  - **前后表现**：JPEG 连续改 EV 单帧成像 418.8→11.6ms（−97%），RAW 307→18.3ms（−94%）；回执不回拉滑块、反向不追播；控件在输入当下即时回显，照片下一帧跟上。两类原片成像均进入 33ms/帧预算（30fps 帧间隔），达成 design §51 的"约 50ms 开始变化/约 30fps"（成像侧）。首帧建预览会话约 70ms 由打开图后的预热吸收。
  - **选型理由**：阶段分解（--stages）定位面积采样为固定大头，用"适窗 0EV 底图缓存 + 单次增益"消除重复采样；利用线性增益与面积采样可交换保证逐字节等价。保留 Tauri+Canvas2D，未替换画布/窗口。
  - **打开方式**：`cargo build -p lumicraft-desktop-proto --release` 后运行 `target/release/lumicraft-desktop-proto`，从「打开照片」进入，右栏「调整→基础与光调→曝光」。
  - **换图后连续拖动劣化（真人实测发现并修复）**：用户从 DSC_0055 换到 `picture1.jpg`（4020×6028 竖图）后连续拖动，每帧 IPC 高达 **1.2s**（松手才显示）。复现定位：`base_cache` 驻留上限 = `max_work_bytes/3 ≈ 366MB`，而该图全尺寸工作图 388MB > 366MB，`WorkCache::register` 因单张超限 `skipped` → `ensure_ordinary_base` 永远 None → 快路径每帧失效退回整图解码（trace `working` 715ms）。修复：`base_cache` 驻留上限放宽到 `max_work_bytes` 全额（真实内存仍由共享 Work 预算的 `try_acquire` 兜底，不突破总量），允许单张超额驻留。修复后该竖图连续改 EV **1207.6→5.2ms**，两图逐字节 diff=0，service 268 测试全绿，换图 GUI `v3_01_swap_photo.py` 稳定帧 IPC 中位 11ms（6/6）。
  - **端到端复核与最终达标**：`artifacts/v3-01-verification/gui/analyze_e2e_latency.py` 从真机 `production.jsonl` 的 ipc/draw 埋点算端到端（含服务成像 + RGBA 帧包过 Tauri IPC + decodeFrame；字段写作 micros 实为毫秒，既有标注 bug）。中途曾纠正"成像达标≠帧率达标"：初测 JPEG 18ms / RAW 37ms（RAW 30fps 0/49）。据此把 `to_srgb8` 的逐像素 powf 编码按行块并行（`std::thread::scope`，零依赖、逐字节一致，8ms→1.2ms），成像 JPEG 11.6→4.5ms、RAW 18.3→11.2ms；**端到端最终 JPEG 中位 9ms、RAW 21ms，连续拖曝光 30fps 达标 45/50（余 5 帧为首次打开 seq1≈160ms 建会话、切 100% seq47–49≈180ms 全尺寸区域显影，均非拖动中卡顿）**；draw 中位 0–1ms 非瓶颈；逐字节 diff=0，真机 GUI JPEG 12/12 + RAW 13/13。60fps 下 JPEG 达标 53/58、RAW 连续拖动 0/50（21ms 未进 16.67ms），要稳 60fps 仍需零拷贝 GPU→画布（design §82 更大改动，不在本项范围）。
  - **剩余限制**：①首张 RAW 首次拖动需建预览会话（copy 字节 + 建 filter，约 70ms），由打开图→首次拖动间的预热吸收；连续调节 18ms。②RAW 会话 worker 是单线程串行，多图并发预览会排队（前端 patchQueue 本就串行在途，实际不触发）。②GUI AX 滑块步进使末值落在 0.15 而非脚本目标 0.3，判据按实际末值自洽验证。③乱序/故障的 GUI 逐帧未重造，复用同版本针对性测试。④GPU/Metal 画布未替换（成像已达标，无证据表明需要）。
- [x] 3.4 **整合检查与归档。** 按[V3 工作流](../../../docs/development/workflow.md)在整合后统一跑一次全量 `./scripts/check.sh`，失败项单独修复复测。完成后合入新能力规范，归档本项并更新索引。
  - 实测依据：全量 `./scripts/check.sh` 一次通过（hygiene ok、Rust fmt/clippy -D warnings/test、node tests 222/222、`all gates: ok`）；clippy 暴露的 6+ 处问题（manual_let_else、items_after_statements、doc_markdown、chunks_exact、ok_or）逐个修复复测。行为规范已合入 `openspec/specs/interactive-exposure-preview/spec.md`，change 已 `git mv` 到 `openspec/changes/archive/`，`openspec/changes/README.md`、`openspec/specs/README.md`、`docs/engineering/v3-change-plan.md` 索引与链接已更新。

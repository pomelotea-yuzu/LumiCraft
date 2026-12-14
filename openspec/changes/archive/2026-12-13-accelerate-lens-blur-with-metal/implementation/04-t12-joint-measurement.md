# 04 · T12 正式候选与 C23 共采（2026-12-14，未签收）

沿用 [C23 工程门槛 v1.1](../../2026-12-13-validate-real-workload-performance/implementation/05-threshold-table.md)，不调整额度、样片或计分门槛。下列产物相对于 `artifacts/c33-verification/`；未满足或不能同票核对的腿不代签。工程机器为 Mac17,9／Apple M5 Pro／24 GiB／macOS 27.2.1（26B131），原生 `.app`、独立 HOME、默认 Metal，未设置后端实验切换；本轮未独立记录整机断网，也未做首版发布覆盖确认。

## 候选身份

| 用途 | Release 二进制 SHA-256 | 包／证据 |
| --- | --- | --- |
| 分带后初轮共采、复测手势和 B 窗口 | `d274e065289e6274f866f8fbf730a184d60499ab5042ada2d87809b3baf7ad26` | `release/previous-d274e065/LumiCraft.app`，`release/build2.log`；启动和真实执行显示 `lens-kernel:metal:c33.metal.r1:mlib7001:Apple M5 Pro` |
| 出片提前归还输入工作图后的候选 | `6ea70fdd109fdae4193a6918da59483d04ddc885b0047706e0bc1118af485964` | `release/previous-6ea70fdd/LumiCraft.app`，`release/build-encoder-lifetime.log`；不能用旧包时延替它签通过 |

均用 `npm --prefix apps/desktop run tauri -- build --bundles app --target aarch64-apple-darwin --ci -- --locked`。`.metallib` 构建期生成并内嵌进二进制，不是单独的 Resources 文件。新候选源码和 `.metallib` 校验和见 `release/identity-encoder-lifetime.json`。

## 初轮包：实际证据与边界

| 判据 | 结果 | 命令／证据路径 |
| --- | --- | --- |
| A 原尺寸 PNG，预锁最大 GUI 墙钟 ≤431.9 s | 三轮均 **15.0 s**；生产 `export_batch.ms` 为 4901 / 4725 / 4772。独立解码 PNG 4020×6028、方向正确，三份逐字节相同、相对未虚化 maxdiff 188。轮 3 未取得本轮中性图，明确使用轮 2 同素材中性 PNG 对照，不冒充轮 3 中性导出成功。 | `short-trace/baseline/bokeh-chain-{1,2,3}/`；`short-trace/c33_readback_a.py` → `short-trace/a-png-readback.json` |
| A 预登记焦内／离焦纹理窗 | **未签**。C23 三轮用远侧焦点 `(0.4357488,0.6443299)`／焦深 `0.006898585`；C21 预登记见证要求近栈道对焦。近栈道／中景树／远雪窗纹理比为 **0.3801 / 1.0000 / 1.0000**，说明这三轮远焦虚化确有作用，但不是近景应清晰的见证。未临时改焦点、替换预登记窗口或再出片补签。 | `short-trace/a-png-readback.json`；固定窗 `artifacts/c21-verification/probe/witnesses.json` |
| Fit 5 轮真拖、同目标确认帧，p95 ≤2833 ms | **5/5**：775／744／762／777／744 ms，最近秩 p95 **777 ms**。抓当前滑块实际鼠标拖动；以松手 `target` → 同源、同视图、新代次 `preview(seq)` → 同票 `confirmed draw` 配对，另核落盘终值和修订。初始 83，交替 81/83；重新合法点焦与 CPU 参考读数同焦深 `0.5985849`，归一化点位差 `(0.00073025, 0.00018074)` 如实留值。 | `short-trace/baseline/bokeh-gesture-r13/{summary.json,rounds-fit.json,fix02-trace.jsonl,c12-preview.jsonl}`；`short-trace/baseline/gesture-run13.log` |
| 100% 5 轮真拖，必须无隔离且报告 p95 | **5/5**：661／656／661／641／651 ms，p95 **661 ms**；切换后首个 `full100` 确认帧约 **0.74 s**，无 `frame_quarantine`。这条是原来 CPU 未能取得的工程证据；不补签最终包。 | 同目录 `rounds-full100.json`、`production.jsonl`；CPU 缺证见 [C23 v1.1](../../2026-12-13-validate-real-workload-performance/implementation/05-threshold-table.md) |
| B 准确发丝窗口（不出片、不计时） | 同一实际 Fit 光栅中的 `128×96` 窗，帧 #2（r0）对比 #4（r2，焦点 `(0.62023216,0.3302239)`／焦深 `0.19641842`、强度 83）。最大差 26 码值；目测两帧发丝／发隙仍可辨，无可见新增连续亮边、重影或串色。仅是 B 的局部成像见证，不代替 A、绝对放置或 RGB8 同目标 CPU 对照。 | `short-trace/c33_b_window.py`；`short-trace/b-window-r2/{evidence.json,roi-strip.png,frames/}`。默认关闭的帧探针只用于这一腿，返回实际绘制后的固定窗口和票据身份。 |
| T08 实际装载和执行 | 手势同会话 Metal 装载，诊断中 13 条真实 `preview` 完成（Fit／Region）；混合会话另有真实 `export target=full out=4020x6028` 完成。旧 A 三轮只有装载与发布，未写诊断回执。当前回执 `seq/taskId` 为空，不能从按路由的计数反推出所有已接纳帧／Published 项都已按身份覆盖；**T08 保持未完成**。 | `short-trace/c33_collect_receipts.py`；两会话 `lens-receipts.json`／`production.jsonl`；`crates/lumicraft-service/src/lens.rs::emit_lens_exec_receipt` |
| 混合三类并进与比较 | **未过**。4/4 发布，散景 `w1-p1` 首发、claim→published **4577.7 ms**；人物真实分析在该项未发布的快照中已终止。两份独立读回（散景 vs 中性 max 163、风格 vs 中性 max 45、风格 vs B max 59）。但 TIFF 切入遭 `service.budget.work`，三次鼠标动作无局部提交，不能证明三类同窗；B 另存在批终后、旧比较驱动没有拉起另一实际方案，截图差异不算比较帧。RSS App 2,468,880 → 1,817,296 KiB，不满足尾值 ≤峰值一半，且尾段起点是脚本后认批终，不代正式端点。 | `short-trace/mixed-full-r1/{result.json,evidence.json,rss.json,logs/production.jsonl}`、`short-trace/mixed-run1.log` |

## 编码持有期的窄修

- 真实失败诊断：`develop.work_image req=334028800 used=942456320 limit=1100000000`。`334028800 = 5600×3728×16` 正是 TIFF 工作图；同一账本 seq 267/278 的两份 `387720960 = 4020×6028×16`，分别为 A 的源显影工作图和已物化成片，均跨过 seq 320 的拒绝，直至发布前才归还。拒绝发生时 A 已有实际 Metal 出片完成回执、尚未发布；不是 GPU 内核窗口硬超限、也不是三次鼠标没发送。
- `export_exec.rs` 让 PNG／JPEG 行读取显式区分「原始源＋执行阶段」和「已完成散景帧」。共享帧分支保留原来的 PNG 不透明判定，判完即释放自己的源阶段／显影图引用，编码只借成片；只在无其他持有者时真实退租。兼容原尺寸与冻结原尺寸／限长边使用同一行消费，不改配方、后端、预算额度、冻结票、取消检查或发布语义。
- 受控冻结原尺寸 PNG：`cargo test -p lumicraft-service --lib c33_lifecycle_tests::frozen_lens_encoder_only_holds_the_result_frame` 通过。停在编码前关闭夹具缓存驻留，仅一份成片租约、未提前发布；随后正常发布且 Work 归零。这证明修的是已定位的持有期，不证明完整混合负载和 RSS 已过线。

- 源码全量门禁：`CARGO_NET_OFFLINE=true RUST_TEST_THREADS=1 ./scripts/check.sh` 原生全部通过，Metal 对照 5/5、生命周期 4/4、Node 217/217，见 `resume-check-native.log`。早先沙箱轮的 Metal `Unavailable` 不用于签收（`resume-check.log`）。


## 新包复测：TIFF 拒绝消除、单张像素不变，整组仍未过

- 单张补证（只验受影响的原尺寸编码，不充三轮）：24MP 原尺寸 PNG **15.2 s**，发布后独立解码 maxdiff 188（相对中性）；与初轮同焦点／同强度 PNG **SHA-256 完全相同**（`808cfd87…`），同会话带 `route=export`／`mlib7001`／`target=full out=4020x6028` 完成回执。见 `short-trace/encoder-lifetime-spot/bokeh-chain-1/{result.json,logs/production.jsonl}`。
- 同一工程配置、同四张既有样片。散景焦点 `(0.5845842,0.6776725)`、焦深 `0.8523585`、强度 83；焦深同 C23 混合参考。`short-trace/mixed-full-r2/logs/production.jsonl`：A 出片期账本 seq 278 记第二份 A 整图，**seq 279 立即退源**；TIFF 的 samples／工作图在 seq 320/321 成功入账，340 前仍有散景成片持有，交付票 seq 342 终止。`c23RejectSites=[]`、预算拒绝 0、无账本缺段。
- GUI 真机：TIFF 打开成功，三次局部拖动确认 **0→3**，各有真实照片确认帧（seq 5／8／11）；未缓存人物分析完成；A 首发（claim→published **4663.9 ms**），全批 4/4。PNG 读回相对对照 maxdiff **164**（散景 vs 中性）、**45**（风格 vs 中性）、**59**（风格 vs B）。见 `short-trace/mixed-full-r2/{evidence.json,result.json,logs/}`。
- 不代签：应用进程 RSS 峰/尾 **3,105,168/2,110,400 KiB**，尾值 68.0%（锁表 ≤50%，且此轮尾段取脚本确认批终而非候选的精确批终端点）。账本证明 TIFF 打开／交互与交付有重叠，不证明局部实际手势、人物供应者和 A 成像／编码三者满足 D3 同一窗口；普通图 B 切换也晚于批终。后续比较准备未切回 A（仍在 `ordinary.jpg`），未取得实际两侧帧。不得把 `compare_setup` 失败归结为渲染错误。

## 仍需收口

本页是前两版候选的历史测量，T08 后续回执链与新候选另见 [05](05-t08-execution-receipts.md)。

- T08：把真实后端完成／等价命中和帧或发布的同一执行身份接起来，比较按实际侧修订核对；不拿 `lens-backend` 的启动行或无身份的 route 计数替代。
- T12/C33-01：R03 绝对放置锚仍缺；A 的性能取样焦点和质量见证焦点不一致，需明确采用哪一份合法同票参照，不能改锁表或用 CPU／Metal 同错签过。B 的准确窗口已采。
- T12/C33-02/03：新候选只补受出片执行变更影响的计分腿，不混用候选；混合下一轮以真实 A claim→publish 为窗，独立核对 TIFF／人物／有效照片帧、RSS 及比较侧同票回执。若三类不同窗仍不达标，不加延时凑重叠。离线与发布覆盖另按 D4/T14 真实登记。
- T13/T14 随完整证据收口。本页不签 C33-01～03，不代签 C23/C24。

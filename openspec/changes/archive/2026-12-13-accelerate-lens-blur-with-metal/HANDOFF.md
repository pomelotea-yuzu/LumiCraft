# C33 · 交接（2026-12-14，未通过即归档）

**停在 RSS 尾值判据无法满足、按用户决定登记为已知限制的位置。** T01–T11 已勾选；T12–T14 仍未勾。两轮混合串（strip-r1 与 fromvec-r1）各 12 项复核均 11 项成立，唯一失败都是 **App RSS 尾值 > 锁定上限 50%**（62.9% / 63.3%）。这不是 T12 整体通过：最终同包计分、质量及原生门禁仍缺。按用户决定未通过即归档、增量带验收状态说明并入主规范；判据原值不改，不签 C33-01～03，不代签 C23/C24。窄修①已试验证伪并回退、窄修②查证推翻未实施，病根定位在服务账本外的平台解码器侧；见 [07](implementation/07-rss-tail-attribution.md) 与下方「最终处置」。

## 候选与证据

- **工作目录**：`/Users/yangzhicheng/Developer/project/LumiCraft`，不是当前会话原目录 `retouch`。工作树有前几轮尚未提交的实现、测试和文档；本次停点只补证据与交接，未改产品源码、未提交。不要重置或以旧提交替代当前源码。
- **留存的工程 Release**：`artifacts/release-evidence/c33-strip-r1-9c915bde/LumiCraft.app`，主可执行文件 SHA-256 `9c915bde705e88a17d504a39960b068ab258012170fec0e5a5a9d11ee3560642`。从构建包另存并复核 SHA 与包内文件，避免下一次构建覆盖。Apple M5 Pro / macOS 27.2.1，运行回执为 `lens-kernel:metal:c33.metal.r1:mlib7001:Apple M5 Pro`。此包是可复放的**失败候选**，不是最终冻结包；源码随后已有 TIFF Clippy 修正，不能视为同一构建。
- **本轮原始资料**：`artifacts/c33-verification/short-trace/mixed-d3-strip-r1/`。先看 `d3-verdict.json`，再看 `terminal-observed.json`、`rss.json`、`rss-samples.jsonl`、`vmmap-tail.txt`、`offline-probe.json` 与 `logs/`。独立复核以退出码 `1` 如实保留失败，不是脚本中断。

```sh
PYTHONDONTWRITEBYTECODE=1 python3 artifacts/c33-verification/short-trace/c33_verify_d3.py \
  artifacts/c33-verification/short-trace/mixed-d3-strip-r1
```

| 判据 | 已知结果 |
| --- | --- |
| 混合串正式清单、发布与回执 | 4/4，A 首发；A 为同执行号 `52` 的实际 Metal 完成和正式发布。批中成功切 B；预算拒绝 0，账本连续。两份 PNG 有独立读回，比较两侧均实际绘制并匹配各自方案与回执。 |
| 三类真实并进 | A 实际成像/编码区间内，有一次真实局部拖动同时覆盖人物供应者约 280 ms、人物代理约 69 ms，并有实际候选照片帧和确认帧。跨阶段相减只用同源 Rust 时钟，JS 只用于身份和实际绘制配对。 |
| 禁网 | 可连接回环端点在未受限对照中成功，同探针在网络拒绝策略下得到 `EPERM`；验证范围为引擎进程及普通子进程，不声称整机网络关闭。 |
| App RSS | 真批终后继续采样 10 秒，峰/尾 **2,007,456 / 1,262,176 KiB**；峰值满足 **≤3.5 GiB**，尾值上限为该峰的一半 **1,003,728 KiB**，实测多 **258,448 KiB（约 252.4 MiB）**。这只是在本轮峰值下的差额；不能靠抬峰、延尾或改用 physical footprint 达标。 |
| 原生门禁 | `artifacts/c33-verification/striped-tiff-native.log` 首跑停在 Clippy（单字符变量名和 `&Option<T>`）；工作树已修对应源码，未重跑。较早 `mapped-lens-native.log` 为 `all gates: ok`，不覆盖新增 TIFF 路径。 |

## 接手后按这个顺序做

1. **先归因尾段，不重做已经跑通的混合流程。** [06](implementation/06-r03-and-mixed-window.md) 记录 R03 绝对放置锚、滚动 Metal 工作窗与早期并发失败。该页最后的“成片迟租导致 A 拒绝”已被分配前原子预留、随成片移交编码解决。之后的大块浮点图/成像暂存随最后持有者直接退页、无压缩 chunky RGB16 TIFF 单带读取，已把空大块堆驻留从上一候选约 814 MiB 降至约 242.1 MiB；本轮 `vmmap` 另有约 386.5 MiB 在用大块堆。下一步用同轮阶段快照区分仍持有的大块、已空但未退页的堆和平台共享页；先找持有者再做窄修，不把这两个堆数直接相加当作可回收 RSS，也不预判一定是 TIFF 或 Metal。定位入口：`work/storage.rs`、`decode.rs`、服务的 `reclaim_delivery_residency` 与批项终态。不重做 C21 算法，不动 R05、C32 预算上限、资源生命周期或采样口径。
2. **T12：同一 SHA 跑完整计分与质量。** 以 [C23 v1.1 原锁表](../2026-12-13-validate-real-workload-performance/implementation/05-threshold-table.md) 和 [C33-01～03](specs/macos-image-pipeline/spec.md) 为准。用通过混合 RSS 的正式包复跑禁网混合、A Fit/100% 各五轮及原尺寸 PNG 三轮，核末帧、实际执行/发布回执、比较生效侧。性能用锁定远焦；代表 PNG 依规范复用计分轮已发布样本做独立读回与像素核对，A 预登记近焦纹理窗单独取证，不把近焦见证记作计分轮。补 B 一次准确发丝/发隙窗口及小夹具限长边 JPEG 正式冻结、发布和读回；JPEG 像素容差在有损编码前核对，不能只拿编码前测试代签 JPEG 发布。历史 Fit/100% 及三轮 PNG 见 [05](implementation/05-t08-execution-receipts.md)，历史 A 近焦比 97.39%/27.64%/62.71% 及 B 窗只作复测参照，**不迁移为最终候选证据**。
3. **T13：对最终候选源码跑原生 `./scripts/check.sh`**（之前用 `CARGO_NET_OFFLINE=true RUST_TEST_THREADS=1 ./scripts/check.sh`），留存完整日志，覆盖真实 Metal、受影响像素/解码/失败回归；任何源码再改动都重验受影响轮次，不能用旧全绿代签。
4. **T14 后才归档。** 将同包判据、结果、命令/证据路径、离线边界及 C23 工程配置限制正式交接，留存最终包与摘要；三项确实完成后才勾 [tasks.md](tasks.md)，将增量并入 `openspec/specs/`，把 change 移到 `openspec/changes/archive/` 并核对索引。此暂停交接不是 T14 的交付验收，不代替 C23 整机复验或 C24 发布放行。

## 最终处置（2026-12-14，用户决定登记为已知限制）

上方第 1 步的归因已执行完毕，结论见 [07](implementation/07-rss-tail-attribution.md)，**不再按第 1～4 步继续窄修/共采**。

- **两轮实测**：strip-r1 `9c915bde…`（62.9%）与窄修①候选 `a0735355…`（63.3%）各 11/12 项过，唯一失败均为 RSS 尾值 ≤50%；两包均留存在 `artifacts/release-evidence/`，证据在 `artifacts/c33-verification/short-trace/mixed-d3-strip-r1/` 与 `mixed-fromvec-r1/`（后者禁网腿由用户本机 rc=1 生效）。
- **窄修①（from_vec 大缓冲退页）**：实施后定向全绿但实测尾值更差（+9,616 KiB）、`Malloc Large` 386.5M 完全不变、empty 反增 185M——证伪，已**完整回退**，工作树无净产品源码改动。
- **窄修②（调 malloc 归还）未实施**：查 Darwin `malloc.h` 证实 `goal=0` 已是 "maximal pressure relief"（源码注释误导）；批终 `cache.bytes=0`/`budget.work=0` 服务账本已归零；386.5M 常驻块不随改动变化、在服务账本外，diag `memoryScope` 明示"平台解码器与 WebContent 内存不可归属，需 Release 采样单列"。再改服务源码是第三次押错假设，用户决定停止。
- **登记为已知限制**：RSS 尾值达标受阻于平台解码器（ImageIO/CoreGraphics）常驻分配，非 C33 可在本层窄修解决。该限制随本交接移交，由 C23/C24 决定是否接受、单列 Release 取证或调整口径；C33 侧不改判据、不放宽边界。
- **签收状态**：T01–T11 完成，T12–T14 未完成；**不签 C33-01/02/03，不代签 C23/C24**。经用户决定按 C12 先例「未通过即归档」，本 change 已移入 `openspec/changes/archive/`、增量带验收状态说明并入 `macos-image-pipeline` 主 spec；**50% 判据原值不改，归档不等于判据通过，非首版发布证据**。此交接是停止点的如实记录，不是交付验收。

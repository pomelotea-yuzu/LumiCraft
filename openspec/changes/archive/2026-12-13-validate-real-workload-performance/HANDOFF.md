# C23 · 实施归档与验收交接（2026-12-14）

> **处置：用户 2026-12-14 决定接受现状（EV raw-100 单轮尖峰边界）并按「未通过即归档」处置。** 工程测量与交接已完成：C23-01 维持不签；C23-02 混合 RSS 按 v1.2 有效轮语义判过、EV raw-100 维持未通过（冷机确认轮单轮 269>246，其余四轮 215–234 全在锁内；其余三格达标）；C23-03 全部通过；C33-03 已签收。**归档不等于判据通过，不是首版发布证据；不代签 C24 放行。** 判据→证据以 [implementation/08](implementation/08-phase-b.md) 为准，冷机确认轮规则与结果见 [implementation/11](implementation/11-ev-cold-confirm.md)。

## 候选与身份

- **最终候选**：`artifacts/release-evidence/c23b-evfix-adaa8f72/LumiCraft.app`，主可执行 SHA-256 `adaa8f727b8aef697e511424a5389aaebb3f7b5ca1d14a10a4f5305e5ca0987c`（`5d0f138` 源码；包内嵌 `c33.metal.r1`、`DepthSmall.mlmodelc`、`SkySegSmall.mlmodelc`）。
- 历史候选：`c23b-final-9938f22`（`4622ab56…`，暴露 C33 逐帧回执开销，修复后标为历史版本）；反例包 `c23b-evfix2-c65a51a3`（async 预览实验，已证伪回退，不作候选）。
- 门禁：`artifacts/c23-verification/check-b-evfix.log` **all gates: ok**；此后产品源码未再改动。

## 判据 → 结论（摘要；完整表见 08 T12）

| 判据 | 结论 |
| --- | --- |
| C23-01 基线与门槛 | **不签**（D4，维持）：散景 100% CPU 行缺证由 C33 Metal 补齐，C23-01 本身不改判 |
| C23-02 冷开 | **通过**：RAW max 3381≤3650、普通 max 3285≤3415（v12e×3+b11b×2） |
| C23-02 EV 四格 | **未通过（用户接受）**：确认轮 `v12cold2` raw-100 229/269/234/219/215 → p95 **269>246**（单轮尖峰，其余四轮在锁内）；raw Fit 343≤532、普通 100% 370≤376、普通 Fit 416≤430 达标。历史轮（v12fix/v12fix2、失效轮 v12b/v12c、参考轮 v12cold）全登记、不重打分 |
| C23-02 混合 RSS v1.2 | **判过（有效轮语义）**：47.11% 轮全判据 true；66.03% 失败轮与旧候选历史 54.62% 全登记；65% 线位于平台解码器尾值波动带内，交 C24 复核 |
| C23-02 混合结构 | **通过**：切图/双方案/TIFF 局部/复合风格/散景批项/分析叠加每轮全判据 true |
| C23-03 24MP/手势/并发 | **通过**：三轮 16.3 s≤431.9 s；Fit p95 821≤2833；100% 5/5 无隔离 p95 691；Metal 回执与独立读回齐；混合并发结构同上 |
| B11 | 适用组按 C05 相对式达标可复用；**点调色/全质感组保持阻塞**（用户决策 3） |
| 发布覆盖 | **未定**：工程结论只对所测 M5 Pro／macOS 27.2.1 有效（用户决策 4） |
| C33-03 | **已签收**（结构全过；资源分布附波动带边界交 C24 复核） |

## 边界与已知限制（交 C24）

1. **EV raw-100**：锁定 246 ms 仅高于冷机实测中位（229 ms）约 7%；p95=max 使单轮 269 ms 尖峰决定整组。已按原值如实判失败，用户接受；不复测刷值、不改门槛。
2. **混合 RSS 尾值**：65% 线位于平台解码器（ImageIO/CoreGraphics）尾值波动带内（服务账本外，C33 归档已登记）；有效轮语义与全部轮次登记见 [10](implementation/10-threshold-v1.2.md)。
3. **B11 点调色/全质感组**：无同候选驱动、历史 B11 未签收，保持阻塞，不以部分分组代签。
4. 本机工程口径不定义首版支持下限。

## 恢复入口

- 门槛：[05](implementation/05-threshold-table.md)（v1.1 原锁）与 [10](implementation/10-threshold-v1.2.md)（v1.2 单行修订 + 有效轮语义）。
- 执行与复现：[09](implementation/09-frontstage-runbook.md)；冷机确认轮：[11](implementation/11-ev-cold-confirm.md)。
- 阶段 A：[07](implementation/07-phase-a-handoff.md)；Q-009 归因与修复：[03](implementation/03-q009-localization.md)。
- 原始数据：`artifacts/c23-verification/` 与 `artifacts/c33-verification/`；保留包见 `artifacts/release-evidence/`。

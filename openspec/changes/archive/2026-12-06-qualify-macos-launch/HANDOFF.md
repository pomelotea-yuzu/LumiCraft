# C12 · 交接（按用户决定，未通过即归档）

归档日期：2026-12-06。归档提交：`0c9bb2d`（本地，未 push）。候选包身份提交：`e6dfd53`。
**本归档不表示 C12-01～05 通过，不冻结支持边界，不授权对外发布。** 必验缺口见 `implementation/verification.md`；未测／受阻不因归档改判。

## 已交付

- 代码与门禁：正式启动不再加载原型夹具／调用 `rawdev`，日志与导出落系统 `app_data_dir()`，失败即启动失败、无仓库回退；存档接库错误回稳定码并在真界面显示；Full PNG 流式写行的底层 ENOSPC 归为 `io.publish.*` 以保留原票重试；`LUMICRAFT_C12_TRACE=1` 才写逐帧／逐批同钟日志。`./scripts/check.sh` 全绿。
- 构建：真终端从干净提交产出 arm64 内部候选 `target/aarch64-apple-darwin/release/bundle/dmg/LumiCraft_0.1.0_aarch64.dmg`，SHA-256 `dfd6ebcac733b18d4a61e0ef8a380d3af8b3b021c2e6783b8e931eeae613dcbc`；身份 `artifacts/c12-verification/build-identity.json`（ad-hoc、未公证、未发布）。构建入口 `apps/desktop/scripts/build-candidate.sh`；脚本已修正为优先使用 workspace 根 `target`。
- 输入核实：许可 NEF 的 Nikon MakerNote `0x0093=3`（Lossless compressed）可由 `tools/nef_compression.py` 复跑，SHA 与 C03 登记一致；B11 C04 原始基线与探针可取。
- 真 GUI：按 C11 的 AX/CGEvent 路径，Release 二进制与 DMG 内应用各跑一遍冒烟，均 8/8 PASS，证据 `artifacts/c12-verification/c12-smoke.json`、`c12-candidate-smoke-result.json`。覆盖默认空白态、数据域、观测默认关闭、同钟帧、第二进程占锁提示。

## 缺口与状态

| 判据 | 归档时状态 | 去向 |
|---|---|---|
| C12-01 干净离线安装、未预热 RAW 闭环、旧库原值读回 | `blocked` | 新 macOS 用户账户／VM 安装候选，断网后走真显影→保存→重开→全尺寸导出；同隔离域放旧档一致副本。 |
| C12-02 三任务、原生选 20 张、Q-003/L06、非当前 RAW 读回 | `untested` | 用同一候选在干净环境完成；C11 既有自动化仅复用匹配断言。 |
| C12-03 冷开／Fit／100%／批导重叠、B11 与 RSS 尾段 | `blocked` | 原始 C04 基线可复用；候选侧点调色／全质感与真实 PNG 重叠需按原协议补采。 |
| C12-04 真实 ENOSPC、原票重试、中断边界 | `blocked` | 隔离限额卷实打 Full PNG 写行／收尾；保存／发布边界复用既有自动化。 |
| C12-05 B12 四对与 L02 | `untested`／L02 `blocked` | 同候选按原协议做四对；L02 需独立初次使用者，否则单列 `blocked`。 |

## 兼容与边界

- 未改参数 `key`，未改 engine_version/文档格式；bundle identifier 仍为 `app.lumicraft.prototype`，仅显示名改为 LumiCraft。数据落点由工作树回退改为系统应用数据域，曾写过工作树回退位置的数据不自动合库。
- 预览与导出继续共用同一 op 列表；观测开关默认关闭、只写日志，不改成像、写档或调度。
- 增量规范 `macos-launch-candidate` 并入主 specs，仅描述目标能力；证据状态以 `implementation/verification.md` 为准。

## 复跑入口

```bash
# 真终端，干净提交
cd apps/desktop && npm run build:candidate
# 本机 AX 冒烟（工具在 ~/Developer/tools/uiauto/）
C12_BIN=<候选.app/Contents/MacOS/lumicraft-desktop-proto> \
C12_HOME=/tmp/c12-clean-home \
C12_RESULTS=<repo>/artifacts/c12-verification \
python3 ~/Developer/tools/uiauto/c12_smoke.py
```

下一步若继续：先在干净账户完成 C12-01，再按同一候选补 C12-02～05；任何新增产物都要重新登记身份并定点复跑受影响场景。

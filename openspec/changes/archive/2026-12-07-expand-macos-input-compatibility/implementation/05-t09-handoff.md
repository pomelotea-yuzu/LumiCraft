# 05 · T09 交接（会话中断，换对话续做）

日期：2026-12-07。状态：**T01–T08 已完成并全绿，T09 进行到一半**。本文件供下一会话直接接手。

## 已完成（全部可复验）

- T01–T04、T06–T08 已在 tasks.md 勾选；实施记录见本目录 01–04 号文件。
- `./scripts/check.sh` 全绿（2026-12-07）。
- 自动化证据：`cargo test -p lumicraft-io --test c25_inputs_e2e --test c25_fixtures_e2e -- --ignored`（4+7 全过；夹具生成命令见 04 号文件）。
- Release 二进制已构建：`target/release/lumicraft-desktop-proto`（2026-12-07 20:16，含全部 C25 代码与空白态提示文案）。

## T09 现状

脚本：`~/Developer/tools/uiauto/c25_t09.py`（v3，不入库）。证据：`artifacts/c25-verification/t09-gui.json`（当前是失败快照）。

脚本方案：每流程独立沙盒 CWD（`/tmp/c25-t09/{heic,tiff,nef}`，原片为 datasets 副本且 SHA-256 已核对），GUI 流程 = 原生入口打开 → AX 调曝光滑杆（松手即确认）→ 导出 PNG → 退出 → `LUMICRAFT_AUTOOPEN` 重开 → 验证 EV 恢复 → 再导出 → 两份逐字节对照 + PNG 尺寸独立读回。

### 已实测确认的关键事实

1. **真 GUI 无「确认快照」按钮**（UI01 D3：滑块松手统一走 patchQueue.finish()）；AXIncrement 会触发 change → 确认。曝光滑杆定位：AX 树里唯一 min=-5/max=5 的 AXSlider（真机探针验证）。
2. **HEIC 单张流程已跑通到出片前**：面板 AXOpen 文件行成功、会话就绪、EV 调到 0.45。
3. **卡点 = NSOpenPanel 起始目录不可控**：面板列视图稳定显示**真实用户主目录**（Desktop/Developer/...，与 HOME env、app CWD 无关）；CWD 内容（/tmp/c25-t09/...）只在部分时机可见——HEIC 首流程文件行出现过，nef 流程完全找不到，export 目标目录行找不到（目录是启动后新建的，面板清单不刷新）。
4. 文件夹流程「Open 选当前目录」选到的是面板当前目录（真实主目录），不是 CWD → 组为空 → 无卡片。

### 续做建议（按优先级）

1. **让面板看到目标目录**：两个方向任选——
   - a) 面板列视图逐级 AXOpen 导航（`Desktop → Developer → project → LumiCraft → ...` 行都在可见列表里，实测 'datasets'→'heic-samples' 曾成功）；导出目标直接用 `datasets/...` 下已有目录或 LumiCraft 根下临时目录，避免"启动后新建目录不刷新"问题（先建目录再启动 app）。
   - b) 把导出/输入文件放到面板可见的真实主目录路径下（如 `~/Pictures/lumicraft-c25-t09/`，用完删除）。
2. **导出**：面板目录模式按 Open 选当前目录即可，无需选到子目录；导出后在 CWD、HOME、真实主目录三个候选里找新增 PNG。成片最后归集 `artifacts/c25-verification/t09-exports/`。
3. **文件夹流程**：卡片按钮标题含文件名（c09 先例 `打开 01-wave.png`）；125MB TIFF 首次解码慢，发现等待给到 240s。
4. **T09 通过判据**（tasks.md）：三入口各一次，每份原片打开/调整/重开/全尺寸读回；EV 恢复 + 两份成片逐字节一致 + 尺寸=登记尺寸。自动化已覆盖的失败分支不在 GUI 重做。
5. T09 过后 T10：门禁已绿；写短证据摘要 + 实测支持边界（HEIC：P3/sRGB SDR 单主项含 grid；TIFF：仅 16-bit uint 无压缩 RGB 单主图，无 ICC 按 sRGB；缩略图占位；浮点/多页拒绝）+ Release 位置与启动方式；归档前先做主 spec BR01 标题层级修正，再合并增量、更新索引。

## 环境注意

- 本机产物：`artifacts/c25-verification/`（不入库）；`/tmp/c25-t09/`（临时，可删）。
- AX/CGEvent 工具：`~/Developer/tools/uiauto/axlib.py`；脚本目录同层（c09/c11 是流程先例）。
- `pkill` 在沙盒内偶发 "Cannot get process list"，用 `/usr/bin/pkill` 并重试。

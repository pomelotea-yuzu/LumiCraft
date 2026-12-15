# C24 · V2 本机自用收尾 · 交接（2026-12-15）

> 状态：**本机自用五组判据 T02–T08 已在同一 canonical Release 二进制上执行，GUI 93/93、门禁全绿；C24-04 遗留的 RSS 腿已由用户本人 Mac 前台复核取得一轮 v1.2 达标证据（14/14）。** 只记本人 Mac（macOS 27.2.1 / arm64 / Apple M5 Pro）本地构建的完成状态，不构成对外发布结论。旧失败、未测与阻塞项按 D4 原样保留，不代签 C23/C28/B11，不重跑历史全矩阵。执行事实见 [implementation/02](implementation/02-local-selfuse-run.md)，逐条证据见 `artifacts/c24-verification/`。

## 身份与构建

- 二进制：`target/release/lumicraft-desktop-proto`，SHA-256 `a87f6f34abb937d5d9e11bcdb2bcf4514e47b7ccb4fda7b741a0720f598e544e`；与 FIX08 已取证二进制字节相同，`4acbe31` 后源码无改动（仅文档提交），源码与二进制一致。
- 目标：本人 Mac，macOS 27.2.1（26B131），arm64 Apple M5 Pro。身份登记 `artifacts/c24-verification/release-evidence/build-identity.json`。
- 门禁 `./scripts/check.sh`：**all gates ok**（fmt / clippy -D warnings / cargo test / 工作树洁净），222 node tests 全绿。

## 场景 → 构建／证据 → 结果

| 场景 | 证据 | 结果 |
| --- | --- | --- |
| C24-01 单图编辑/重开/出片 | `gui/c24_t03_single.py` 15/15；`gui/c24_t03_formats.py` HEIC/TIFF/NEF 各 9/9 | **通过**：JPEG/HEIC/高位深 TIFF/真显影 NEF 走正式入口编辑确认、冷开恢复、原尺寸 PNG 独立解码、原片哈希不变；图层右栏与模板确认落档同闭环验证 |
| C24-02 旧档与备份恢复 | `gui/c24_t04_backup.py` 15/15 | **通过**：保存项目、确认 EV A、建备份、改值 B、整库替换确认、退出重开读回备份值 A（非 B）与项目；坏备份 `service.backup.rejected` 且现用库不变 |
| C24-03 失联与写失败 | `gui/c24_t06_fault.py` 10/10 + FIX08 `relink-run` 18/18（同一二进制） | **通过（本机可覆盖腿）**：写失败明确码/重试入口/不假报成功/原片不变；失联→错件→正确重连→冷开→出片复用 FIX08；发布交界原票重试复用 C32 服务级 |
| C24-04 主链、架构与性能边界 | `gui/c24_t07_perf.py` 12/12 + `t07-default-backend.log` + C30/C31/C32 证据 | **通过（本机口径）**：RAW 100% 拖动无阻断、末值落档；质感/胶片/颗粒/辉光确认；后台出片独立解码；默认 Metal 身份 `lens-kernel:metal:c33.metal.r1`（Apple M5 Pro，CPU↔Metal maxdiff 1.2e-7）；§3.1/L25–L27 复用同引擎证据 |
| C24-05 组图接续/同步/交付 | `gui/c24_t05_group.py` 14/14 | **通过**：打星/勾选独立、并排比较、项目冷开接回、按项同步、导出星标仅目标有产物并独立解码、未选无产物、返回画布续修、源片哈希不变 |

## 已知限制与边界（原样保留，不冒充通过）

1. **C23-02 RAW 100% EV `269 > 246 ms` 未通过**：用户已决定接受。本机 100% 拖动 2.57s 响应、确认末值落档，无可复现的实际使用阻断，按 D4 作已知性能限制保留；不重开 C23、不刷轮、不改门槛。
2. **RSS 尾/峰采样（已由用户本机前台复核）**：因 `ps`/`sandbox-exec` 在 agent 沙箱被拒，用户在本人 Mac 前台、干净窗口以冻结候选 `adaa8f72…` 跑 v1.2 混合串，取得**一轮有效且双项达标**（14/14 checks；峰值 2.197 GiB ≤ 3.5 GiB，尾/峰 50.45% ≤ 65%，392 点覆盖批终 +10 s），见 `artifacts/c24-verification/rss-frontstage-recheck.md`。按 C23 v1.2「任一有效轮双项达标即过」该腿达标；但 C23 历史轮（47.11% 过 / 66.03% 败 / 54.62% 异候选）原样保留，不重打分、不改写 C23-02 归档结论、不推广到其它机型。该轮 `webRssKiB=null`（禁网下 WebContent 无唯一归属，按口径不写零），v1.2 判据只核 App RSS，不依赖该项。
3. **B11 点调色/全质感组、C28-01 模糊/过曝/相似、C12 独立新手（L02）** 等旧状态按 D4 原样保留，不因本次抽检改签。
4. **FIX08 R01 四类见证裁片逐帧 + 准确帧/独立 PNG 零差**：维持 blocked（C19 替代路径），冷开主体裁切链路与出片见证已过，零差硬判据由 C19/C31 既有像素测试覆盖，本次不重跑、不代签。
5. **写失败原票同会话重试成功后半腿**：故障注入在进程启动时一次性生效，同会话重试仍失败已在 GUI 验证；重试成功后半腿由 `ui04_retry.rs`/`edit_session.rs` 服务级覆盖，未在本机 GUI 单列。
6. 只记本机自用完成。其他机型、最低支持档、签名公证、独立新手测试不适用：既不记通过，也不产生对外支持或发布结论。

## 归档与后续补记

增量规范已并入 `openspec/specs/macos-launch-candidate/spec.md`，change 已移入 `archive/`，索引（README/AGENTS）已更新，本地提交 `5fd0e12`（未 push）。RSS 前台复核证据为归档后补记，登记于 `artifacts/c24-verification/rss-frontstage-recheck.md`，仅更新本交接的边界状态，不改判据、不重打分。

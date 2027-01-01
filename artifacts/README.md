# artifacts/ · 本机产物与验收证据

Git 只跟踪这份目录说明，其余文件都是本机产物。不要强制添加到 Git，也不要拿本目录作为产品运行或 CI 的必需输入。

| 路径 | 放什么 |
| --- | --- |
| `artifacts/<任务>-verification/` | 实机截图、原始日志、性能数据、导出成片和用于复核的记录。优先沿用对应 Change 的已登记路径。 |
| `artifacts/<任务>-fixtures/` | 可重新生成的测试图片；生成脚本和独立期望值留在 [`fixtures/`](../fixtures/README.md)。 |
| `artifacts/release-evidence/<版本或构建身份>/` | 需要跨构建保留的候选包与验收二进制；登记原路径、构建身份和 SHA-256。本机索引为 `release-evidence/README.md`（不入库，干净检出时未必存在）。 |

- 放入生成物和验收输出，不把它当成原片或私有滤镜库。实测用的授权输入见 [`datasets/`](../datasets/README.md)。
- V3 Change 无需另建实施记录或证据清单。需要引用本机产物时，避免写入个人路径和私人内容。
- **清理先找引用。** 允许清理确认可重新生成且不被当前验收依赖的输出、失败的临时文件和空目录；不要整目录删除。移走有引用的证据时要提供新位置或保留本机索引，不用新产物冒充旧证据。
- `target/` 不作长期留存。跑构建清理前先把必要的安装包／二进制另存到这里并复核摘要；原始样片、应用数据与本目录的验收证据不随 `cargo clean` 清理。

## 2026-12-22 本机清理记录

按用户确认清理重复构建与中间产物，目录体积由 **11G 降至 6.4G**（释放约 4.6G）。被清理的均为可重建或重复的验收中间输出：

- 零引用目录：`ui05-polish-verification`、`ui05-redo-verification`、`br01-br01-raw`、`br01-baseline-raw`、`fix05-t07-stage`、`br01-candidate-out`、`v3-11-verification`、`fix05-fixtures`、`ui04-release-build.log`，以及全部空目录。
- `v3-27-verification/builds/` 10 个重复构建目录（最终 DMG 与二进制已按摘要登记在 `release-evidence/`）；`v3-27-verification/install-{178b46a,9e87bbb,f0c77fd}` 三个旧安装副本，保留 `install-d4e2dbb/gui/`、`installed/`、`gui/`、`logs/`。
- `c33-verification/short-trace/baseline/`；`fix09-verification/gui/` 下 65 个运行子目录（首轮保留的顶层日志与 `verify.py` 在第二轮归档目录清理中一并清除）。

**引用影响**：归档 Change 文档中指向上述路径的记录为历史路径；V3-27 候选包以 `release-evidence/README.md` 登记副本为准；`v3-27-verification/gui/v3_27_run_final.sh` 内指向 `install-178b46a` 的路径已失效，重跑需改用 `install-d4e2dbb` 或重新构建。`release-evidence/`、代码测试直接读取的夹具、当前 V4 走查文档引用均保持完整。

### 第二轮 · 归档旧验证目录（2026-12-22）

按用户确认继续清理，体积由 **6.4G 降至 3.9G**（本轮约 2.5G，两轮累计释放约 7.1G）：

- 48 个仅被归档 Change 文档提及的旧验证目录（`c23`/`c24`/`c33`/`c25`/`c26`…`v3-17` 等），以及 `c21-verification/release`、`c18-verification/probe` 之外的文件；`v3-27-verification/install-d4e2dbb/Applications`（87M，构建已在 `release-evidence/` 登记）。
- **保留**：`c21-verification/probe`（73M）与 `c18-verification/probe`（93M）是 `scripts/build_depth_model.sh`、`scripts/build_sky_model.sh` 的模型原件来源；`v3-27-verification/install-d4e2dbb/gui/mixed-load-extended/` 下的 `published-{1..4}` 导出成片与 `inputs` 输入样片（关联 `measurements.json`）；`v4-ui-walkthrough-verification`、`tauri-editing-pipeline`、代码测试夹具与 `release-evidence/` 全量。

**引用影响**：归档 Change 文档中指向上述已清目录的路径（含 FIX09 `delivery-set.log`、C23/C24/C33 性能 trace、V3-17 走查证据）均为历史路径；当前代码、测试、V4 文档与模型构建脚本不依赖这些路径。

### 第三轮 · 可重建测试输出（2026-12-22）

体积由 **3.9G 降至 3.5G**（约 399M）。仅清测试重跑即可生成的输出，不触碰输入夹具、实测成片与索引：`c03-probe/full-rgba.raw` 等探针中间件（79M，保留 `sample-register.txt`）、`v3-18-verification/real`（220M，`#[ignore]` 走查输出，源在 `datasets/proto-photos`，保留 `follow-up/`）、`c05-verification` 的 `t29`/`t31`/`t28-shots`/`c04-baseline` 与 `t20-*`/`t25-*`/`lumicraft-r*.png`（约 100M，保留 `t31-photos`、`tools` 与验收日志）。

剩余 3.5G 基本为硬约束：`release-evidence` 1.6G、V4 走查 205M、测试输入夹具与模型原件来源、当前工程文档引用；进一步清理需舍弃混合负载 4 轮成片中的 3 轮或 `release-evidence` 旧候选并改索引。

## 2026-12-23 本机清理记录（V4）

按用户确认清理重复构建与重复输入拷贝，`artifacts/` 体积由 **8.3G 降至 5.6G**（释放约 2.7G）：

- `v4-01-verification/builds/` 15 个构建中的 14 个仅含 `stage/` 的中间/失败构建；保留被归档 tasks、`HANDOFF.md` 与 `isolated-run.json` 引用的 `20261223-120737-e19be51`。
- `v4-03-verification/builds/20261223-151746-036c3dd`（仅 stage、无引用）；`v4-04-verification/builds/` 全部 4 个未引用重复构建（保留 `installed/LumiCraft.app`、`gui/` 与日志）；`v4-05-verification/builds/20261223-183830-1bed531e`（无引用）。保留 `v4-02` 的 `86bf886`、`v4-05` 的 `39fd2369`（section4-summary/归档）与 `d915ead9`（V4-5.5 baseline/coverage）以及 v4-5.5 的 `f7cd825b`、`7aa1f613`（当前任务引用）。
- 所有保留候选构建内的重复 `stage/` 与 `app-icon.iconset/`；DMG、`app/`、`build-identity.json`、`tauri.candidate.json` 保留。
- 重复原片/夹具拷贝：`v4-05-verification` 的 `first-package/fixture`、`section4/fixture`、`section4-gpu/fixture`、两处 GUI walkthrough `fixture`（5×42.9M）；`v4-5.5-verification/probes/input-display/{off,c12,diag,all}/fixture` 与 `probes/native-layer/fixture`（5×22.4M）。权威输入副本保留在 `artifacts/v4-05-verification/fixtures/`。
- 清理空目录 145 个。

**引用影响**：被删路径当前文档与脚本无引用；历史重跑脚本需从 `artifacts/v4-05-verification/fixtures/` 重新复制输入；`release-evidence/`、`datasets/`、各走查导出成片、结果 JSON 与 `v4-5.5-verification` 摘要/探针结果保持完整。

## 2027-01-01 本机清理记录（深度清理 · 安全档）

按用户确认清理零引用重复构建与重复拷贝，`artifacts/` 由 **10G 降至 9.4G**（释放约 1.0G）；另 `cargo clean` 删除 `target/` 的 374895 个可重建文件（63.4GiB）。

- `v3-27-verification/builds/` 9 个仅含 `stage/` 的重复构建（482M；最终候选已登记在 `release-evidence/`）与 `v4-21-verification/builds/20270101-201500-f15722c8`（53.6M，stage-only）。
- `v4-21-verification/{gui-a,gui-b,gui-cache}/LumiCraft.app` 三份重复拷贝（288M），与保留的 `v4-21-verification/LumiCraft.app` 二进制 SHA-256 一致。
- 9 份零引用 `_DSC3073.NEF` 重复拷贝（202M）；权威副本保留在 `v4-05-verification/fixtures/`（Rust example 引用）、`c05-verification/t31-photos/`（集成测试引用）与 `v3-27-verification/install-d4e2dbb/gui/mixed-load-extended/inputs/`（关联 `measurements.json`）。
- 清理空目录 39 个；`git gc` 整理松散对象。

**引用影响**：`v4-21-verification/walkthrough*.py` 中指向 `gui-a`/`gui-b`/`gui-cache` 下 `LumiCraft.app` 的重跑脚本需先从 `v4-21-verification/LumiCraft.app` 复制；v4-04/08/12/13 的 GUI 重跑脚本需从上述权威副本重新复制 `_DSC3073.NEF`。归档文档中指向已清 stage 构建的路径为历史路径。`release-evidence/`、`datasets/`、V4-19~V4-22 走查日志与结果、`v4-18-verification/builds/20261228-013052-94752d88/app`、`apps/desktop/build` 与 `src-tauri/resources`、`c18/c21-verification/probe` 均保持完整。

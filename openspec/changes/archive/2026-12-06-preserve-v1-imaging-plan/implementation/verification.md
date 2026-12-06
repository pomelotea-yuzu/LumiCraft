# BR01 · 判据证据

状态口径：`pass` 有可复核证据；`untested` 未测或证据不足；`blocked` 明确阻塞。本文是 BR01 唯一验证记录；证据路径除 `~/…` 外均为仓库根相对路径，`artifacts/` 不入库。

记录时间：2026-12-06。代码基线：`36ea1b5`（BR01 提案与双审提交）→ 本轮实现（本地提交前）。全量门禁 `./scripts/check.sh`：`hygiene / fmt / clippy / cargo test / 93 项 Node 用例 / all gates: ok`。

## 基准、隔离与产物身份（T01）

| 项 | 结论 | 证据 |
|---|---|---|
| C12 候选包 | **pass（身份核验）**：`target/aarch64-apple-darwin/release/bundle/dmg/LumiCraft_0.1.0_aarch64.dmg` 5,750,689 B，SHA-256 `dfd6ebcac733b18d4a61e0ef8a380d3af8b3b021c2e6783b8e931eeae613dcbc`，与 C12 登记一致；源码身份 `e6dfd53`、arm64、adhoc、未公证未发布。已提取到 `artifacts/br01-verification/candidate-LumiCraft.app`。 | `artifacts/c12-verification/build-identity.json`；`shasum -a 256` 与 `hdiutil attach` 记录 |
| 候选包直接出片 | **blocked（既有缺陷，已另案修复）**：候选正式界面导出报 `invalid args req … string "all", expected internally tagged enum`；根因是 `export_ui.js` 把 `ExportScope` 发成裸字符串。用户授权后按独立 FIX 提交 `36ea1b5` 修复前端形状并补 Rust serde 往返断言，登记 Q-006。 | `artifacts/br01-verification/candidate-ordinary.json`；`docs/engineering/quality-backlog.md` Q-006 |
| 可比的 BR01 前 Release | **pass（等配置重建，不冒认原包）**：从 `36ea1b5`（BR01 提案提交 + scope 修复）重建 `aarch64-apple-darwin` Release，二进制 SHA-256 `71d3c0a3d3500ba7837d70d5ac33839c1c0c907507029d800e714b8d699c63c3`，保存于 `artifacts/br01-verification/baseline-bin/lumicraft-desktop-proto`。两侧带同一 FIX，差异只在 BR01 成像编排。 | `apps/desktop/scripts/build-candidate.sh` / `npm run build:release` |
| BR01 Release | **pass**：`target/release/lumicraft-desktop-proto`，SHA-256 `3c5770f0deac409bdd39977b5c38cf3a9ea2ea5d1eeff812e8a411e55eb41461`。 | `npm run build:release` |
| 数据根与源绑定 | **pass**：确认正式应用接 `~/Library/Application Support/app.lumicraft.prototype/workspace/`；WAL 使用 `sqlite3 backup` 做一致副本到两份隔离 HOME，摘要均为 `36fd8634a6628bbbaaeaa7d0dc85fb3e12446e958a798938595ab980cfd33615`；13 条编辑行的 `source_path` 均存在且 SHA-256 与记录一致。旧编辑与预设同库，未合库。 | `artifacts/br01-verification/home-{candidate,br01}.json`；`python3` 备份与逐行核对 |
| 代表输入 | **pass**：普通图 `artifacts/c08-verification/c08-dot.png`（schema 4 / r12，含非默认构图、局部、修补）；真 RAW `artifacts/c06-verification/t12-photos/T12_landscape.NEF`（schema 2 / r4）与同组另两张。原片摘要分别 `34f2acef…` 与 `34d33177…`。 | `artifacts/br01-verification/{baseline,br01}-{ordinary,raw}.json` |

## 逐判据

| 判据 | 状态 | 命令／证据路径 |
|---|---|---|
| BR01-01 旧档重开并继续编辑 | **pass** | 隔离副本上的 `BR01_LEGACY_DB=… BR01_LEGACY_SOURCE=… cargo test -p lumicraft-service --test br01_legacy -- --ignored`：读出原修订、继续确认两次、按项应用旧预设 `Test1`、关闭重开读回最后确认值；编辑行数、源摘要、schema 与成像版本不变，修订只推进两次。GUI 侧两份构建均从正式入口打开 r12 旧档并出片，编辑行前后不变：`artifacts/br01-verification/{baseline,br01}-ordinary.json`。 |
| BR01-02 旧新成像同目标对照 | **pass** | 同构建：`fixtures/expected/br01_composite_reference.json` 由 `36ea1b5` 源码的临时示例 `examples/br01_dump.rs` 冻结（组合夹具启用修补、邻域、曲线／混色、局部、裁框与透明边）；`cargo test -p lumicraft-core --test br01_reference` 对 Full、缩小 Fit、非零偏移 Region 逐样本 `assert_eq!`，三层身份与阶段序列同断言。跨构建：两份 Release 正式界面各导出普通图 1 张与真 RAW 组 3 张，独立读回尺寸／模式／色彩标记一致，RGB 每通道最大差 **0**，alpha 精确一致：`artifacts/br01-verification/cross-build-png-check.json`。真 RAW 专项 `C05_RAW=… cargo test -p lumicraft-service --test shared_targets -- --ignored` 2/2 通过。 |
| BR01-03 目标变化与上游失效分开 | **pass** | `cargo test -p lumicraft-service --test shared_targets`：DPR／视口代次变化后 `plan_id` 不变、换目标只换 `plan_id`、修订不变；`cargo test -p lumicraft-service --test br01_service`：非中性试用帧逐像素等于独立候选参考且确认值／修订不动；确实缩小的 Fit2048（2100×1400→2048×1365）批导接纳后改稿并确认，独立读回 PNG 与接纳快照逐字节相同。另有 `cargo test -p lumicraft-core --test br01_reference`：同像素尺寸的不同 `RenderTarget` 身份不同。 |
| BR01-04 扩展步骤确实经过共享入口 | **pass** | `cargo test -p lumicraft-core --lib synthetic_probe`：仅测试可构造的 `SyntheticProbe` 经正常 `RenderPlan::compile_with_probe` 进入步骤表，位于曲线与混色之间；独立像素期望覆盖 Full 源块路径、实际缩小 Fit、非零偏移 Region、两带 Full 拼接与「原有颜色算子全中性的快路」；错序对照与身份不变断言同时通过；生产构建无该变体、无产品开关与存档字段。 |

全量门禁见首段；`./scripts/check.sh` 末行 `all gates: ok`。`cargo fmt --all` 后复跑通过。

## 接缝位置与接手方式

- 编译入口仍是 `RenderPlan::compile(snapshot, target)`（`crates/lumicraft-core/src/plan.rs`）：先校验目标，再 `ImagingConfig::of(snapshot)` 一次解释快照；`imaging_id` / `develop_key` / `plan_id` 仍从 `snapshot.canonical()` 派生，不受内部结构影响。
- `ImagingConfig` 是 `pub(crate)`，持有有序步骤、显影带值输入与键、白平衡/光调/反差/浓淡、邻域、曲线、混色、构图角、裁框、局部选区与修补点。执行侧只经 `RenderPlan::config()` 取值：`exec.rs` 的 `PointOps` / `SampleStage` / `Composition`、`neighborhood.rs` 的 `SourceStages::of_config`；服务侧 `frame_is_opaque`、`lease_source_scratch`、`working_for` 分别改用 `plan.framing()/crop()`、`plan.repair_spots()`、`plan.develop_key()`。
- 目标只决定取样、区域、块／带和临时量。工作图到手后，`LocalOps::compile` 与 `RepairResolver` 仍按实际工作图绑定；Full 逐带导出复用一份修补决策。
- 后续 BR02／C13 从 `ImagingConfig` 的编译段接收已校验输入，并在 `SampleStage` 的色彩分派加消费者；BR03／C14 从 `config.local_regions` 与 `Composition` 复用源网格坐标。
- 构建与启动：`cd apps/desktop && npm run build:release` → `target/release/lumicraft-desktop-proto`；GUI 取证脚本 `~/Developer/tools/uiauto/br01_baseline.py`，参数化 `--bin/--home/--workspace/--scope/--outdir/--results`。

## 已知限制

- 原 C12 DMG 因 Q-006 不能完成正式出片，故跨构建 PNG 对照用的是「BR01 前同配置 Release 重建 + 同一 FIX」，不是原 DMG 字节；两侧二进制摘要已登记，不冒认原包。
- 合成步骤只在 `cfg(test)` 存在，证明接缝可用，不是新产品效果；生产配置与旧档无法启用。
- C12 的干净离线首装、发布资格、B11/B12/L02 与性能量测维持原状态，本轮不补做、不改判。
- 未请老大代测；GUI 走查由交付方用真实按钮与原生目录面板完成。两份隔离数据根保持原样，所有写操作落在临时副本或导出目录。

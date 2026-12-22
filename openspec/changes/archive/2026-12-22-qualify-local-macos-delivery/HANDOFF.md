# V3-27 · 本机安装与整体验证 · 交接（2026-12-22）

本文件记录接手时的历史状态。最终包、实际验收与仍受限的项目见 [tasks.md](tasks.md)。

状态：**核心实现已完成并提交；安装版上已完成主要走查（整幅排版出片、启动门槛、完整备份跨位置恢复与迁移队列、照片修图/出片/重开）；剩余走查与收尾未完成。**

> ⚠️ **恢复后第一件事：尚未在 V3-27 全部改动后重跑全量 `./scripts/check.sh`。** 已按改动块跑了 clippy/fmt 与定向 Rust/Node 测试，但全量门禁（含工作区所有测试）未整体复跑；新加 `layout_confirmed_document` 表已补进备份 schema 白名单与 fixture，但其他全量测试如触碰表清单/迁移需以实际失败为准修补。

## 当前提交（本地，未 push / 未打 tag）

从 `10975ea`（提案与审阅）之后：

| 提交 | 内容 |
| --- | --- |
| `be23163` | 候选构建脚本改造：每次构建独立输出到 `artifacts/v3-27-verification/builds/<时间>-<提交>`；先预检输入；图标与随包资源（模型目录 + 编译 glyphs）在输出区准备；从生成的包读取版本/Bundle ID/架构/签名/资源构成/辅助程序探针/DMG 摘要 |
| `a4b07bf` | 候选配置 `macOS.signingIdentity: "-"`，包级 ad-hoc 签名（`codesignVerified: true`、Identifier=app.lumicraft.prototype） |
| `4e01b20` | 启动门槛：`ProdState` 统一 `BootGate`（`run_boot_checks`），升级/恢复裁决受阻时 `ensure_archive` 不接库；启动页提示 + 「重试启动检查」+ 备份恢复入口提示；`prod_boot_status/prod_boot_retry`；3 个桌面单测 |
| `5877153` | **排版整幅出片**：`glyphs.swift --raster` 覆盖率光栅；服务 `layout_glyphs` 光栅 API 与 Core Text 路径解析（随包优先，开发目录仅 `LUMICRAFT_DEV=1`）；`preview_flow::render_document_linear`；新模块 `layout_export_flow.rs`（冻结/预检、真实画框渲染+文字光栅+形状、逐行发布摘要 `sha256`、无覆盖发布、重开核对补结算/续跑）；`LayoutTicketRow.sha256`；修复 `imaging_deps` 超长缺陷（改用 `plan::digest`）；桌面 `prod_layout_export_precheck/start/continue`、前端「整幅出片…」与「核对并续跑」 |
| `440d688` | **完整备份跨位置恢复与迁移队列**：修复原片归集（`collect.rs`）；`apply.rs` 无覆盖发布/冲突检测/重命名；`migration.rs` 迁移暂停状态（逐批逐行、重开刷新核对）；`queue_migration` 新增 `VerifiedPublished`（有旧尝试+匹配成片→归入已完成）；`bundle_confirm_at`（候选重绑定→归属登记→发布核验→迁移暂停→共享 op_id 切库→失败回收）；启动归属裁决接入 `resolve_restore_on_boot`；`bundle_migration_status/confirm`；桌面命令/前端核对列表与目标确认；原片携带改为显式勾选（去原生 confirm） |
| `698a1c0` | 排版操作不再把「换片/放入待放栏/组图带入」等动作名写成作品名 |
| `1443529` | 修复启动页门槛提示未受阻时仍显示（`.blank-gate[hidden]`） |
| `5b9c8ff` | 完整备份界面显式「携带关联原片」勾选与 `v326BundlePublish/Open/OriginalsDir/MigrationDir` 自动化提示 |
| `65721cd` | **排版冻结绑定保存共享确认文档**：新表 `layout_confirmed_document`（随 `LAYOUT_SCHEMA_SQL` 幂等创建，已加入备份 schema 白名单与 fixture）；`layout_freeze_current_source`/`layout_place_pending_by_content` 保存确认文档并 `ensure_source_binding` 登记未编辑来源路径；`layout_export_flow` 优先读共享确认文档 |
| `dc531f9` | `prod_bundle_migration_confirm` 先 `ensure_archive()` 再确认（修复启动页未开图时迁移确认报 `archive.detached`） |

## 验证证据（本机产物，不入库）

- **最新候选包（最后构建）**：`artifacts/v3-27-verification/builds/20261222-155232-dc531f9/`（DMG、`app/`、`build-identity.json`；`codesignVerified: true`，包内 `Contents/Resources/resources/glyphs` 探针通过）。当前 `artifacts/v3-27-verification/installed/LumiCraft.app` 已更新为该构建。
- **服务/桌面定向测试**：
  - `cargo test -p lumicraft-service --offline --test v327_layout_export` → 4 通过（整幅出片+重开补结算/续跑+冲突不覆盖+不支持节点 fail closed+未编辑来源基线）。
  - `cargo test -p lumicraft-service --offline --test v327_bundle_restore` → 2 通过（携带原片/LUT 的完整备份→换数据根恢复→断开旧路径与备份包→重绑定可续修、恢复排版可出片、混合队列 4 类→确认目标实际续跑；无效备份保留旧库）。
  - `cargo test -p lumicraft-service --offline --lib backup::bundle` 46 通过（含 `photo_queue_batch_classifies_into_pause_state`）；`layout` 73 通过；桌面 `boot_` 3 通过；Node `bundle_controller.test.js` 12、`layout_panel.test.js` 34 通过。
- **安装版真 GUI 走查脚本与结果**（`artifacts/v3-27-verification/gui/`，公共库 `v327lib.py`）：
  - `v3_27_core_walk.py` → `core-walk/result.json` **27/27**：隔离 HOME、`devEntry:false`、打开真实 JPEG、曝光滑杆落盘、成片 PNG 导出并独立解码（5568×3712）、排版新建/加框/绑当前照片/加文字（用随包 glyphs，未注入环境变量）/整幅出片（1600×900 PNG 解码）/退出重开排版作品与修法保留。（跑在构建 `5b9c8ff` 上）
  - `v3_27_layout_resume.py` → `layout-resume/result.json` **15/15**：只读目标目录导致整幅出片失败（行留预期摘要与原因）→ 退出重开 →「核对并续跑」→ 实际发布 PNG、ticket `published`/`attempt=2`。（跑在构建 `65721cd` 上）
  - `v3_27_boot_gate.py` → `boot-gate-upgrade/result.json` 11/11、`boot-gate-repair/result.json` 8/8：不可解释旧库升级受阻（启动页横幅+重试仍受阻，正式入口打开照片后旧库字节不变、队列不建、编辑不落库）；损坏 `.c29-restore` 不可判阻写 → 修复后重试通过 → 重开正常接库。（跑在构建 `5b9c8ff`/`65721cd` 上）
  - `v3_27_backup_restore.py` → `backup-restore*/result.json`（源端与目标端各段）：携带原片的完整备份发布（manifest 有 `payload/original-*`）→ 新数据根预检（确认前删除备份包且旧原片目录已改名）→ 自动重启恢复 → 原片落到指定 Finder 目录且摘要一致、迁移暂停文件 4 行分类为 `sourceCompleted/verifiedPublished/needsReconcile/resumable` → 重开恢复照片保留修法、恢复排版整幅出片成功（1600×900）→ 启动页「核对恢复后的队列」→ 确认新目标：既有同名文件不被覆盖，可续行写出 `续跑-1.png`（1600×900），旧成片保留，ticket 终态 `published/published/needsReconcile/published`，批次标记已确认。（跑在构建 `dc531f9` 上，全通过）
  - 离线探针（`probe-models-offline`、`probe-auto3`，`sandbox-exec` 禁网）：断网启动安装版；「本机模型」页显示系统 Vision 闭眼提示、随包 1 版天空（2.5 MB）、随包深度（47.6 MB）均「已就绪」；「局部→选择天空→识别天空→预览选区→应用选区」离线完成并写入文档 `manual_masks`（名「天空」、selection `sky`）。

## 剩余任务（按 `tasks.md`）

1. **5.1 全量门禁（最优先）**：`./scripts/check.sh`。如失败，多为新增表/行为引起的历史测试夹具（已有经验：`backup/schema.rs`、`backup/bundle/restore.rs` 的 fixture DDL 需带 `layout_confirmed_document`；其他全量测试按实际报错修）。通过后在本机最新提交上重新构建一次最终候选 DMG（脚本要求工作树洁净：先提交修复），把要长期留存的 DMG/App/identity 复制到 `artifacts/release-evidence/<身份>/` 并在其 `README.md` 登记 SHA-256。
2. **重跑安装版脚本**：`v3_27_core_walk.py`、`v3_27_layout_resume.py`、`v3_27_boot_gate.py`、`v3_27_backup_restore.py` 在**最终构建**上重跑（当前脚本结果来自 `5b9c8ff`/`65721cd`/`dc531f9`；`installed/LumiCraft.app` 已是 `dc531f9`，重建最终包后需重新 `cp -R <build>/app artifacts/v3-27-verification/installed/LumiCraft.app`）。
3. **1.2/1.3 正式记录**：`python3 artifacts/v3-27-verification/gui/v3_27_install_models.py`（已写好未跑）。它用 LaunchServices `open -na installed/LumiCraft.app --env HOME=...` 做启动服务/等效 Finder 首开、退出/重开保留修改；用 `sandbox-exec` 断网验证首开、照片出片、排版整幅出片（随包 glyphs）、模型页、离线天空识别采用与重开。跑通后勾选 1.2/1.3；若有脚本适配问题（AX 抓取/按钮名），按 `probe-*` 里已验证的选择器修。
4. **2.1 旧版升级**：用留存旧包 `artifacts/release-evidence/fix09-delivery/LumiCraft.app`（较早 schema，预计 `user_version < 15`）在隔离 HOME 走 UI 保存照片修法与组图（或直接复用该包旧库），记录旧包与档库版本；退出并替换为最终安装版同一 HOME 重开：核对 `session.jsonl` 的 `archive-upgrade-boot upgraded:true`、应用数据根 `pre-upgrade/*.lcbackup` 存在、旧修法可续修并出片。写脚本 `v3_27_upgrade_old_app.py` 再跑。
5. **3.1 选片/组图**：可把 `artifacts/v3-06-verification/gui/v3_06_acceptance.py` 的步骤搬到 `v3_27lib`（用 `installed/LumiCraft.app` + 隔离 HOME + `LUMICRAFT_AUTOBROWSE` 指向含真实 RAW+JPEG 配对与多 JPG 的目录），核对配对、标记、筛选、命名组图、成员进修图返回。
6. **3.2 的 RAW 与组图多张**：在安装版新增一条 RAW（`_DSC3073.NEF` 或 ARW）编辑→出片→解码核对的走查；组图命名组图批量出片顺序核对。
7. **3.3 / 3.4 / 3.5 代表性链路**：在安装版上复测 V3-16/17 人像与液化、V3-20/21 参考调色/创意风格/景深/动态模糊入口与一次确认→重开→出片，V3-19 HDR 入口（SDR/HDR 按钮、PQ HEIC 与 SDR 成片回读）。已有历史证据（`artifacts/v3-15..v3-21-verification/`）可作适用版本证据引用，但本任务要求同包复测；至少做入口可见 + 一项代表性操作 + 重开检查，未做项如实写限制。
8. **3.7 切片路径**：当前排版整幅出片已通；切片出片仅预检，执行未接（设计允许按实际可用范围验证并记录限制）。
9. **4.1 其余**：照片队列后台中断/失败/保存失败重试可在安装版用现有故障注入或复用既有 V3-10 测试证据；当前仅整幅排版出片的中断重开已 GUI 验证。
10. **4.2 两轮性能采样**：按设计 §4 固定场景（选片滚动切图→JPEG/RAW 调整→多图排版，后台交错分析与出片），预热+两轮+两次闲置采样，记录 UI 首屏/更新耗时、后台进度、RSS/WebView/图形/磁盘分项；可复用 `artifacts/c23-verification/`、`c33-verification/` 的采样脚本与已有同场景结果，无法测的图形独占值注明边界。
11. **4.3 生成式状态**：检查随包默认关闭、缺凭据/断网时的界面状态与已有采用作品离线重开/出片（可加 GUI 探针打开「生成式处理…」看停用与提示；真实服务往返按是否有凭据决定并单列受限）。
12. **文档收尾**：`tasks.md` 最终勾选与限制记录；将 V3-26 与 V3-27 的规范增量合入 `openspec/specs/`（V3-26 变更目录目前仍在活动提案，最终需随 V3-27 一并归档到 `openspec/changes/archive/` 并更新 `openspec/changes/README.md`、`docs/README.md` 及各索引）；按流程交付说明简述做成了什么/验证了什么/限制。

## 已知限制与设计取舍（交接必读）

- **排版出片覆盖**：支持画框（照片绑定，含确认文档/历史回退/未编辑基线）、文字（Core Text 覆盖率光栅）、形状（服务内近似光栅）、画布背景/边框/取景/旋转（共享 `compose_layout`）；**题签（Caption）与跨格前景（Foreground）节点在冻结预检明确拒绝**（`layout_export.unsupported_caption` / `layout_export.unsupported_foreground`），未静默跳过。切片行执行未接，只有预检计划。
- **共享确认文档**：`layout_confirmed_document` 随 `LAYOUT_SCHEMA_SQL` 幂等建表（未升 archive user_version=15）；备份白名单与 fixture 已含它。旧库首次打开自动补表；V3-23 之前无此表的旧作品绑定仍走原 `frozen_rows/lookup_frozen_variant + 历史步骤` 回退。
- **恢复偏好应用**：V3-26 遗留——完整备份可携带 `preferences.json`，但 `bundle_confirm_at` 尚未把偏好落给界面/单独命令应用（不阻断 V3-27 列出的任务，但 V3-26 规范有该场景，收尾时如实标注或补一条单命令入口）。
- **照片导出队列迁移续跑**：分类/暂停/补结算与状态更新已实现并有单测；实际 `export_continue` 调度在集成测试中未端到端跑像素（GUI 走查的是排版队列可续行；照片队列续跑依赖既有 V3-10/26 续跑测试）。缺件重连（定位失踪原片/素材）沿用既有 V3-05/26 路径，未在安装版重走。
- **GUI 自动化注意**：WebKit 的 AX 树需应用为前台且首次辅助功能请求后约 10 秒才构建；`v327lib.py` 的 `wait_ui()`/`activate()` 已处理。从文件菜单在「排版工作区已打开作品」状态下打开备份对话框后，WebKit AX 树会长时间不可读（实测 41 节点无按钮）；脚本绕过方式是先退出/在启动页用「备份与恢复…」进入。原生文件面板仍无法用 CGEvent 驱动，全部走既有 `LUMICRAFT_*` 自动化路径提示（提示只注入路径/环境，业务命令不改）。
- **构建脚本**：cargo 缓存使用 `target/candidate-build`（可 `LUMICRAFT_CANDIDATE_TARGET_DIR` 覆盖），每次输出独立到 `artifacts/v3-27-verification/builds/<时间>-<短提交>/`；构建要求干净工作树，生成物（图标/资源/glyphs）只在输出区。`app` 目录不带 `.app` 后缀，做 LaunchServices/`open` 前需复制为 `LumiCraft.app`（`installed/` 已如此）。
- **未验证/未跑**：`v3_27_install_models.py` 整套脚本尚未执行（其步骤对应的探针已分别验证）；`./scripts/check.sh` 未在最新提交上整体运行；2.1、3.1、3.2(RAW/组图)、3.3–3.5、4.1(照片队列/保存失败)、4.2、4.3 未在本包完成；无签名公证/大众分发按要求不在范围。

## 关键命令

```bash
# 全量门禁（先做）
./scripts/check.sh

# 定向测试（已过）
cargo test -p lumicraft-service --offline --test v327_layout_export
cargo test -p lumicraft-service --offline --test v327_bundle_restore
cargo test -p lumicraft-service --offline --lib backup::bundle
cargo test -p lumicraft-desktop-proto --offline boot_

# 重新构建候选（需干净工作树，先提交）
bash apps/desktop/scripts/build-candidate.sh
# 更新安装副本（把 <build> 换成新输出目录）
rm -rf artifacts/v3-27-verification/installed/LumiCraft.app && cp -R artifacts/v3-27-verification/builds/<build>/app artifacts/v3-27-verification/installed/LumiCraft.app

# 安装版走查脚本
python3 artifacts/v3-27-verification/gui/v3_27_core_walk.py
python3 artifacts/v3-27-verification/gui/v3_27_layout_resume.py
python3 artifacts/v3-27-verification/gui/v3_27_boot_gate.py
python3 artifacts/v3-27-verification/gui/v3_27_backup_restore.py
python3 artifacts/v3-27-verification/gui/v3_27_install_models.py   # 尚未执行
```

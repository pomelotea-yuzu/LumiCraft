# V4-20 · 个人模板与切片输出 · 交接

日期：2027-01-01。范围与设计见 [proposal](proposal.md)、[design](design.md)；任务逐项勾选见 [tasks](tasks.md)；能力规范增量已合入 `openspec/specs/` 三项；实机走查见 `artifacts/v4-20-verification/走查结果.md`。

## 交付概要

24 个本地 commit（`5b8db7c8` → 归档提交），未 push、未打 tag。按内聚能力块交付：题签与 EXIF → 模板派生与标识 → 套版草稿与逐行设置 → 事务生成与撤回 → 前景候选/共享场景 → 切片设置与叠加 → 预检凭证/冻结写出 → 按尝试条件的可续停止与核对 → 完整副本与旧票 → 实机走查修复与归档。

- **题签**：`CaptionStyle` / `CaptionMissingPolicy`（旧档缺省兼容），从来源框核验绑定读有界文件头 EXIF（重开无活动工作区可读），字段已核验/确认缺失/读取失败/等待，回执绑定作品/修订/题签/来源框/绑定/代次；题签与普通文字字形覆盖按目标尺度冻结进场景，续跑不依赖运行时字体。
- **个人模板与标识**：应用内隐私清单（替代原生 prompt/confirm），逐项留用文字/标识/题签手动覆盖，按修订保存/更新/重命名与旧模板清理；延展背景槽与空槽底色；本机标识受管导入、核验、失联恢复；首屏个人模板卡与清理后小图。
- **逐张套版**：单框模板校验与持久草稿（模板快照、稳定行 ID、来源定位）；行清单与单行取景/题签/排除恢复/重试重连；两笔事务确认生成作品与整批撤回，丢回执查回、已有独立编辑阻止撤回。
- **跨格前景与切片**：按确切修法列出主体覆盖与离线手绘蒙版候选、覆盖预览与显式采用；共享场景前景像素、透明边、轮廓投影与独立层序；切片切线/裁切/留隙/手动顺序、画布叠加与主体覆盖检查、冲突定位。
- **出片与恢复**：整幅/切片/套版逐行预检与目录/内容凭证；切片共享整幅场景逐片提取，套版按行多场景；按尝试条件的可续停止、发布意图与同目录独占暂存、丢失回执补结算、同名占用（含同字节）与同路径换目录保护；完整副本携带多场景票、套版草稿、受管标识与旧整幅票，迁移后旧目录写保护与新目标核验。

## 验证

- 全量 `./scripts/check.sh` 绿：186 份 node 测试（1297 项）+ 全部 Rust 门禁（格式/clippy `-D warnings`/单元与集成测试）。
- 定向集成：`layout_caption_props/export`、`layout_template_revision`、`layout_batch_draft/rows/confirm`、`layout_foreground_mask/render`、`layout_slice_edit`、`layout_export_preflight`、`layout_slice_batch_export`、`layout_ticket_resume`、`layout_bundle_v420`、`bundle_restore` 全套。
- 候选 `.app` 正式入口实机走查（隔离档库 + axlib）：隐私清单、个人模板卡新建独立作品、正式选片按序导出回归、3×3 跨格作品与切片清单、9/9 实际切片预检与接纳出片（PNG 回读尺寸逐项一致）、968×690 窄窗；走查修复 5 处接线/样式问题（原生弹窗无响应、Root 字符串变体 TypeError、undefined `--surface-2`、模板卡小图重叠、内联重命名）。

## 未测与限制（如实）

- 命名组图模态输入组名受阻（模态 WebView AX 未暴露、HID/`osascript` -10004）；组图交接后的套版草稿逐行微调/排除恢复/生成/逐行导出/撤回由服务集成与 130 项前端测试覆盖。
- 任务面板在途停止/续跑的 GUI 点击未构造在途票实机操作；由 `layout_ticket_resume` 与 `layout_controller.test.js` 覆盖。
- 真实 RAW 样片题签端到端、真实多人合照、Finder 拖放、GUI 手势拖拽逐项、定量耗时/RSS/DMG 未测；旧多框拼图／自由排版 GUI 抽查沿用 V4-19 结果。
- `artifacts/v4-20-verification/走查结果.md` 与 `tasks.md` 逐项记录实际范围与限制。

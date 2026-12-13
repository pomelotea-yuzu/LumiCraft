# C22 · 手动选片与组图交付入口 · 交接

**状态（2026-12-13）**：已归档。T01–T13 已实施，修复版同一 Release 的 T11 主串 15/15、T12 原生退出 2/2，修复后全量门禁通过。增量并入文件夹工作区与导出主规范；不代签 C23/C24。

## 交付内容

- **C22-01 开修与星标**：`OpenSource`（手选多张打星、目录/单张不打星）落到 `Workspace.stars` + `star_generation`；照片条只投影星标、零星标只留展开入口；网格 9/16 密度、只看星标、滚动、打星/取消；勾选与同步入口不依赖星标；焦点按 R02 回退。
- **C22-04 双图比较**：`compare_open_photos` 按组内 photoId 定位两张不同照片，逐侧独立源 + 严格当前指针读档 + 合成/景深完整绑定（R11/R12）；开场代次先定序、侧别独立意图（R13）；取帧走既有 ACK/隔离（R14）；前端双图选取模式、适窗/100%、Esc 单层、选一侧续修守门。C26 同图方案比较未回归。
- **C22-03 星标出片**：`ExportScope::Stars`，面板显式「导出星标」；请求只声明范围种类，服务同快照钉住星标代次并按确切原片/方案冻结（R15）；准备时不可读的非当前行保留稳定原因不成失败整单，冻结时原可用行身份变化整单重确认（R16）；混合清单三类计数与不承诺文案。
- **C22-05 退出守门**：统一退出意图状态机（代次、终结类型、任务/保存两门、留下/最终关闭仲裁、工作区锁释放才回入原生）；停止与领取同界仲裁（R05/R19）、持久意图后链接前发布门（R20）、两个原生入口（关窗 CloseRequested、应用 ExitRequested）；默认关闭的领取前验证接缝 `LUMICRAFT_C22_TRACE=1`（R06/R21）。

## 验证

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C22-01 | pass | `c22_manual_culling` 星标来源/代次测试；workspace_ui node 测试；T11 GUI `gui.json` |
| C22-03 | pass | `c22_manual_culling` 星标清单代次/范围种类；export_ui node 测试；T11 GUI 星标清单与 A/C 成片读回 |
| C22-04 | pass（定向+主串） | `c22_04_compare_two_photos…`、photo_compare node 测试、C26 4/4 未回归；T11 GUI 双图比较 |
| C22-05 | pass（定向 + 真 GUI 两腿） | 修复版 `c22_manual_culling` 7/7、退出控制器 4/4；⌘Q 等待、关窗停止分别核对批次落定、保存门与实际退出，见[同构建证据](implementation/02-release-gui.md) |
| 全量门禁 | pass | `./scripts/check.sh` all gates ok，205 node tests |

## 已修真缺陷

1. 比较查看层未退网格的顶层占用，Esc 落在网格而非比较层 → `production.js::openPhotoCompare` 先 `closeTopLayer`。
2. 星标/筛选/密度/双图比较控件带 `aria-pressed`，AX 暴露为 `AXCheckBox`；测试脚本选择器适配（非产品缺陷）。
3. C-tone 夹具含非法 EXIF orientation=0 导致出片 fail closed → 夹具去坏标签（非产品行为改动）。

## 边界与未测（如实保留）

- T11 的 15/15 只统计实际记录的步骤。该 Release 串没有单独记录 17 张末页／占位、原生多选实拍、双图 100% 后选侧续修、同步后方案像素见证；这些实机细项不记为通过，定向支持和已有覆盖见各自记录。同组导出两张 PNG 有独立尺寸读回，不等于方案像素对照。
- Compare 的慢开场/晚回、迟到 ACK 与真未应答隔离、混合清单逐项不可用、发布故障矩阵由既有 C31/C32/C11 契约与定向测试承担，不重跑全套矩阵。
- C23 性能、C24 干净离线首装与首版放行不在本 Change 内。

## 证据索引

- `implementation/00-t01-baseline.md`、`01-directed-verification.md`、`02-release-gui.md`
- 启动已验证的本机 Release：在仓库根运行 `./artifacts/c22-verification/exit-fix/bin/lumicraft-desktop-proto`。构建摘要、隔离运行与原始日志路径见 [02-release-gui.md](implementation/02-release-gui.md)；这不是 C24 的正式发布包。
- 未 push；按工作流提交后由用户手动同步双远程。

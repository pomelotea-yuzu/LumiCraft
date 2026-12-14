# FIX08 · 接通图层合成与本机素材重连

**状态：提案已修订，[产品](review.md)与[技术](review-technical.md)均复审确认；已实施，见[交接](HANDOFF.md)与[证据索引](implementation/README.md)。** 见[作者回应](review-response.md)。

## 为什么做

[C19](../archive/2026-12-12-deliver-background-layers-and-templates/HANDOFF.md) 的合成引擎、存档、出票和桌面控制器已交付，但控制器没有接到正式右栏；[C29](../archive/2026-12-13-deliver-local-backup-and-restore/HANDOFF.md) 有正式本机素材 provider 和同内容重定位，用户仍无法从图层入口选择素材或定位失联层。两者是同一个自用工作流缺的入口，合成一个 FIX，完成后交 [C24](../2026-12-14-qualify-macos-v2-release/proposal.md) 做本机收尾。

## 交付范围

- **从界面修完一张**：在现有单右栏接通照片层、已确认主体、纯色／本机图片背景、已有图层操作与「照片卡片」模板；编辑能撤销、冷开续修，预览与正式导出走同一确认配方。
- **本机素材可选、失联可接**：从原生文件选择导入／替换图片；失联层显示原因，重新定位只接同内容，异内容必须从「替换素材」走显式编辑。复用受管资源与存档路径，不写来源图片。
- **在本人 Mac 真跑一条主链**：接好入口后用真实主体和本机素材，验证换背景、图层／模板、保存冷开、拒绝错件、正确重连和独立读回同修订成片。沿用 [C19 原判据](../../specs/photo-compositing/spec.md) 与 [C29-03 的定位语义](../archive/2026-12-13-deliver-local-backup-and-restore/specs/nondestructive-workspace/spec.md#scenario-c29-03-原片与私有素材搬移后能重连错件不接)；只补本轮触及的断言，不把历史未测改签。

**不做**：新模板／素材库、扩格式、重做主体模型或合成内核、重做备份与队列、RAW 性能、B11／C28 等质量矩阵、对外安装包、签名公证或跨机型覆盖。只有本链实际复现且可归因的接线、身份、输入边界问题在本轮修。

**预算与停点**：约 2–4 个工作日；先用半天核正式入口、图片引用和同构建像素取证能否复用。若必须改存档语义、共享引擎或扩大素材支持，先记录卡点和追加成本，不边修边扩。提案提交不等于实施授权。判据见 [FIX08-01～03](specs/photo-compositing/spec.md)，执行见[任务表](tasks.md)。

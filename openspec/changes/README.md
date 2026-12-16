# LumiCraft V3 · Change 索引

只收录 V3 的 Change。按[开发流程](../../docs/development/workflow.md)在轮到具体需求时编写提案。

## 活动提案

- [V3-02 · 版本、保存与升级保护](2026-12-16-protect-photo-versions-and-saves/proposal.md) · 待实施。查看[设计](2026-12-16-protect-photo-versions-and-saves/design.md)、[实施任务](2026-12-16-protect-photo-versions-and-saves/tasks.md)和[独立审阅](2026-12-16-protect-photo-versions-and-saves/review.md)。

## 已归档

- [V3-01 · 让曝光预览跟上滑杆](archive/2026-12-15-improve-interactive-exposure-preview/proposal.md) · 已交付：曝光前底图复用 + 适窗底图缓存（JPEG 连续改 EV 418.8→11.6ms，−97%）+ RAW 视口出图 + 单线程复用 filter/context（307→18.3ms，−94%）+ 预览后台化 + 松手末值守卫，逐字节等价、切图隔离，真机 GUI JPEG 12/12 + RAW 13/13、门禁全绿；sRGB 编码并行化后端到端 JPEG 9ms / RAW 21ms，**连续拖曝光 30fps 达标**（长尾仅首帧建会话与切 100%）。行为规范已汇入[能力规范](../specs/interactive-exposure-preview/spec.md)。首帧建会话/单线程串行等限制记于[任务](archive/2026-12-15-improve-interactive-exposure-preview/tasks.md)。

# FIX01 · 既有证据索引（补录）

补录日期 2026-12-05；仅检查原提交与归档说明，**未重跑历史产品门禁、实机或像素专项**。下列 `pass` 均指所引归档报告的当时范围；`artifacts/ui01-verification/` 当时在本工作区缺失，不声称复看了原始截图或日志（2026-12-21 补注：该目录已恢复至仓库根 `artifacts/ui01-verification/`，原始截图与归因脚本现可直接查阅；补录时未复看的事实不变）。

| 判据 | 历史证据／保留范围 | 来源 |
|---|---|---|
| FIX01-01 | 亮／暗切换、重启记忆、画布背景和简化状态区：历史实机报告 `pass`。是否写照片由 `c6d98b5` 的偏好写入路径支持，未另有修订号实采 | [UI01 验证](../../2026-12-04-deliver-desktop-editor-shell/implementation/verification.md)「外观」；`git show c6d98b5 -- apps/desktop/src/production.js` |
| FIX01-02 | 调整组和圆盘现用路径有既有实机记录；控件顺序、圆盘和滑块手势复用当时 Node 用例。颜色混合数值提交、单独键盘焦点实采仍为 `untested`，不以此补录改判 | [UI01 验证](../../2026-12-04-deliver-desktop-editor-shell/implementation/verification.md) UI01-03、门禁与未测项 |
| FIX01-03 | 直裁及 90° 旋转两条邻域 Fit 回归均为不透明合成输入；透明面积权重参考仅为普通 Fit。源码静态核对未强置 alpha；邻域或旋转叠加透明边界未有专项通过证据。清晰度正负真 RAW 仅有适窗 GUI 外观报告，无逐像素差分 | [`8294b39` 的单测与改动](../../2026-12-04-deliver-desktop-editor-shell/implementation/08-handoff-grid-artifact.md) §8、[UI01 验证](../../2026-12-04-deliver-desktop-editor-shell/implementation/verification.md) 网格行 |

# FIX07 · 交接（2026-12-10）

FIX07 已完成并归档，T01–T06 全部完成。Q-013／016／017 关闭，Q-004 只收口编辑侧。四条具名判据和唯一最终候选的证据见[最终验收](implementation/final-verification.md)。

- 构图：直接拖动已有框，支持自由与非方形锁比边角缩放；真实手势、撤销／重做、细转边界和退出工具后的准确成像已验。
- 人像：窄修两照帽沿误检；确认、落点、移动、调半径及独立肤色调整均可续修。100% 实绘帧与同确认正式 PNG 的 11,200 个 ROI 像素逐通道零差。
- 混色：真实键入精确值 37、定向写失败后重试原修订、原生面板冷开同一方案；冷开回显 37 且准确 ROI 与原确认逐通道零差。
- 已并入 `composition-and-color-tools`、`portrait-skin-refinement` 和 `desktop-editor-shell` 主规范。全量门禁通过（Node 129/129）；没有改判 FIX06、C15 或其他历史记录。

唯一最终本机验收候选：`artifacts/fix07-verification/release-r12/LumiCraft.app`（详见验收记录 SHA-256）。未签名发布，不代签 C23／C24。Q-004 的真实发布失败与原票换目录恢复仍由 C24-03 验收。

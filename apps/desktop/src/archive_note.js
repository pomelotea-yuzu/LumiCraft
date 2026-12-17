// V3-04/1.3（审阅 R1）：打开回执里的存档查档结论文案。
//
// 原片可读但所选配方无法还原（Incompatible）或原片已变化（SourceChanged）时，
// 必须明确告知"没有自动切版、没有写入空白版本"，并引导用户可在同一原片上
// 选择另一版或从原片按现有配置另建——冷启动也走这里，不要求故障版本先出帧。
//
// 纯逻辑、无 DOM/Tauri 依赖，便于单测钉住引导文案。

/**
 * @param {{ kind?: string, revision?: number, reason?: string, attachError?: string }} archive
 * @returns {string}
 */
export function archiveNoteText(archive) {
  const note = archive?.kind ?? "detached";
  if (archive?.attachError && note === "detached") {
    return `存档不可用（${archive.attachError}）：本次编辑不会写入`;
  }
  switch (note) {
    case "restored":
      return `已接回第 ${archive.revision} 版编辑`;
    case "fresh":
      return "首次编辑这张照片";
    case "source-changed":
      return "原片已变化：未按旧记录加载；可在本片其他方案间切换或从原片另建";
    case "incompatible":
      return `存档不可用：${archive.reason}；可在本片其他方案间切换或从原片另建`;
    case "detached":
      return "未接入存档";
    default:
      return "未接入存档";
  }
}

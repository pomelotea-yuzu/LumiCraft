// V4-06/3.4 · 桌面壳正式中文词表（由正式入口导入，覆盖首屏、最近工作、设置与重连）。
// Rust 只提供可映射的稳定原因与对象字段；未识别的错误由界面给出操作上下文与可执行下一步。

export const ZH = {
  brand: {
    name: "LumiCraft",
    titleEmpty: "打开照片开始工作",
    titleHasRecent: "从最近工作继续，或打开新照片",
    formats: "支持 JPEG、PNG、HEIC、TIFF、WebP、AVIF 和常见 RAW 格式",
  },
  actions: {
    openPhoto: "打开照片…",
    openFolder: "打开文件夹…",
    newLayout: "新建排版…",
    settings: "设置…",
    openGroup: "打开多张…",
    openProject: "打开项目…",
    reconnect: "重连原片…",
    recentSaved: "最近保存…",
    backup: "备份与恢复…",
    bootRetry: "重试启动检查",
  },
  recent: {
    heading: "最近工作",
    empty: "还没有最近工作。打开照片、文件夹或新建排版后会显示在这里。",
    retry: "重试读取",
    remove: "从最近工作移除",
    more: "更多操作",
    relocate: "重新定位",
    openOriginal: "打开原片",
    continueEdit: "继续修图",
    continueSaved: "继续已保存版本",
    continueFolder: "回到文件夹",
    continueSet: "继续组图",
    continueLayout: "继续排版",
    thumbnailAlt: "原片预览",
    legacyPathNote: "旧记录只有原片路径，将从「打开原片」核验",
    unverifiedNote: "旧记录尚未核验原片内容",
    variantLine: "已保存",
    revision: "修订",
    timeUnknown: "时间未知",
    justNow: "刚刚",
    minutesAgo: "分钟前",
    hoursAgo: "小时前",
    daysAgo: "天前",
  },
  types: {
    photo: "照片",
    folder: "文件夹",
    set: "命名组图",
    layout: "排版作品",
  },
  errors: {
    localReadFailed: "本机最近记录暂时无法读取，原文件已保留以便诊断",
    localWriteFailed: "本机最近记录写入失败，本次会话仍可继续",
    archiveReadFailed: "档库暂时无法读取，已显示可用的本机记录",
    genericReadFailed: "部分记录暂时无法读取",
    nextStep: "可重试读取，或从文件菜单打开照片与项目",
    openFailed: "无法继续",
    openFailedNext: "当前会话仍可编辑和保存，可刷新卡片或选择可用版本",
    variantUpdated: "该版本已有新的保存修订，已刷新卡片；可选择最新版本继续，当前会话仍可编辑和保存",
    removeFailed: "移除最近工作失败",
    removeDone: "原片与编辑仍可从文件菜单打开",
    bootStageRestore: "恢复裁决",
    bootStageUpgrade: "档库升级",
    bootStageData: "数据目录",
    bootReason: "启动检查未通过",
    bootNext: "旧档库与队列保持原样，本次未接库；可重试启动检查，或在「备份与恢复」中从已验证副本恢复。",
  },
  relocate: {
    photoDifferent: "将按原内容核验并把档库中的原版本与历史一起接到新位置；本机引用同步更新。",
    photoSyncOnly: "档库已接回新位置，本次只补写本机最近记录，原版本与历史不变。",
    photoLocalOnly: "仅更新本机打开记录的原片位置，不涉及档库编辑。",
    photoConfirmTitle: "已核验新位置",
    photoConfirmNext: "确认继续吗？",
    photoUpdated: "已重新定位并接回原版本",
    photoLocalUpdated: "已更新原片位置",
    contentMismatch: "所选文件内容与原片不一致，已保留原引用，可重新选择或稍后重试",
    occupied: "该位置已被其他已存编辑占用，已保留原引用，可重新选择或稍后重试",
    staleLocal: "档库已指向另一个新位置，请从刷新后的卡片继续",
    verifyFailed: "候选内容或档库来源核验未通过，已保留原引用，可重新选择或稍后重试",
    folderNoMembers: "该目录旧记录缺少成员指纹，无法核验同一目录；请改用「打开文件夹…」直接浏览新位置",
    folderConfirmNext: "确认更新浏览入口吗？",
    folderImpact: "本次只更新最近工作的浏览入口，不迁移目录内旧编辑、标记、配对或项目引用；如需接回旧档案，请在文件菜单使用「重连原片…」。",
    folderRecheckFailed: "确认前复核发现候选目录成员已变化，已拒绝提交并保留原浏览入口",
    folderUpdated: "浏览入口已更新；如需接回旧编辑、标记或项目引用，请使用文件菜单的「重连原片…」",
    folderRejected: "未更新浏览入口：仅部分成员一致，保留原入口，可另行打开新目录",
    folderFailed: "目录重连未完成，原浏览入口保留",
  },
  settings: {
    title: "设置",
    appearance: "外观",
    light: "浅色",
    dark: "深色",
    system: "跟随系统",
    appearanceHelp: "跟随系统时，界面随 macOS 外观变化；选择浅色或深色则始终使用所选外观。",
    culling: "选片",
    autoAdvance: "打标后自动前进",
    thumbSize: "缩略图大小",
    shortcuts: "快捷键",
    shortcutsHelp: "常用浏览与选片键位固定可用；工具定位键可在这里修改或清除。",
    shortcutApply: "应用",
    shortcutClear: "清除",
    shortcutPlaceholder: "如 ⌥1",
    shortcutEmpty: "请选择工具并输入快捷键组合，如 ⌥1",
    shortcutConflict: "该组合已被系统或另一工具占用，请先清除原绑定或换一个组合",
    shortcutInvalid: "快捷键无效，请输入带 ⌘ / ⌥ / ⇧ 的组合",
    shortcutCleared: "已清除该工具的定位快捷键",
    workspace: "工作区",
    workspaceHelp: "常用工具固定在工具查找表中，便于快速定位。",
    favoritesEmpty: "暂无固定工具；可在工具查找表（⌘K）中固定常用项。",
    unfavorite: "解除固定",
    storageWarning: "本机存储不可用，本次修改已生效，但下次启动可能恢复旧值",
  },
  shortcutRows: [
    ["1 / 2 / X / D", "初选 / 精选 / 淘汰 / 清除"],
    ["⌘Z", "撤回上次改标"],
    ["← / →", "前后浏览"],
    ["⌘K", "工具查找"],
  ] as Array<[string, string]>,
} as const;

export function typeLabelZh(kind: string): string {
  if (kind === "folder") return ZH.types.folder;
  if (kind === "set") return ZH.types.set;
  if (kind === "layout") return ZH.types.layout;
  return ZH.types.photo;
}

export function recentErrorZh(code: string | null): string {
  if (!code) return "";
  if (code === "recent.read_failed") return ZH.errors.localReadFailed;
  if (code === "recent.write_failed") return ZH.errors.localWriteFailed;
  if (code.startsWith("archive.") || code.includes("blocked")) return ZH.errors.archiveReadFailed;
  return `${ZH.errors.genericReadFailed}（${code}）`;
}

/** 未识别错误统一给操作上下文与可执行下一步，不把原始稳定码裸奔给用户。 */
export function errorContextZh(code: string, context: string): string {
  if (code.includes("variant_updated")) return ZH.errors.variantUpdated;
  if (code.includes("content_mismatch")) return ZH.relocate.contentMismatch;
  if (code.includes("occupied")) return ZH.relocate.occupied;
  if (code.includes("stale_local")) return ZH.relocate.staleLocal;
  if (code.includes("relocate.verify") || code.includes("relocate.source")) return ZH.relocate.verifyFailed;
  return `${context}：${code}。${ZH.errors.nextStep}`;
}

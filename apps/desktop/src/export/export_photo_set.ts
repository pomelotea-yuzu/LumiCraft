// V4-11/3 · 命名组图导出清单与请求投影（严格 TS，纯函数，可单测）。
// 按组 ID 与组修订从档库读取全组与手动顺序；成员级版本、原片成员和缺件由服务逐行核对。

import type { ExportManifestView } from "./export_ui.js";

export interface PhotoSetCapture {
  setId: string;
  revision: number;
  displayName?: string;
}

export interface PhotoSetManifestView extends ExportManifestView {
  source?: string;
  photoSetId?: string | null;
  photoSetRevision?: number | null;
  photoSetName?: string | null;
}

export function buildPhotoSetManifestRequest(
  photoSet: PhotoSetCapture,
  intent: number,
): Record<string, unknown> {
  return {
    workspaceId: "",
    currentPhotoId: "",
    activationId: 0,
    scope: {
      scope: "photoSet",
      set_id: photoSet.setId,
      revision: photoSet.revision,
    },
    intent,
  };
}

export function photoSetManifestStale(
  manifest: PhotoSetManifestView | null,
  photoSet: PhotoSetCapture,
): boolean {
  if (!manifest || manifest.source !== "photoSet") return true;
  if (manifest.photoSetId !== photoSet.setId) return true;
  return manifest.photoSetRevision !== photoSet.revision;
}

export function buildPhotoSetExportRequest(
  manifest: PhotoSetManifestView,
  photoSet: PhotoSetCapture,
  format: string,
  size: unknown,
  directory: string | null | undefined,
  options?: { naming?: unknown; privacy?: unknown } | null,
): Record<string, unknown> {
  return {
    workspaceId: manifest.workspaceId ?? "",
    currentPhotoId: "",
    activationId: 0,
    baseRevision: 0,
    variantId: null,
    baseRevisionToken: null,
    manifestId: manifest.manifestId,
    targetVariants: [],
    format,
    size,
    targetDir: directory,
    scope: {
      scope: "photoSet",
      set_id: photoSet.setId,
      revision: photoSet.revision,
    },
    ...(options?.naming ? { naming: options.naming } : {}),
    ...(options?.privacy ? { privacy: options.privacy } : {}),
  };
}

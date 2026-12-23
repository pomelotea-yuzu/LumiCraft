// V3-11 · 手动蒙版段的右栏控制器。只发段替换意图与确认，不承载像素。
// 段由 manual_mask_tools.js 的纯函数构造；命令与确认走与旧局部区相同的一套账本。

import {
  emptySegment,
  segmentIsEmpty,
  maskHasSource,
  createMask,
  allocateMaskId,
  allocateComponentId,
  linearComponent,
  radialComponent,
  lassoComponent,
  duplicateMask,
  removeMask,
  updateMask,
} from "../../src/develop/manual_mask_tools.js";

/** 从文档读蒙版段（缺段时空段）。 */
export function segmentFromDocument(doc) {
  return doc?.manual_masks ?? emptySegment();
}

/** 段是否已生效（至少有一个有来源、会实际影响成像的蒙版）。 */
export function hasEffectiveMasks(segment) {
  return (segment?.masks ?? []).some((mask) => maskHasSource(mask));
}

/** 新建蒙版并选中：返回新段与新 ID。 */
export function addMask(segment, name) {
  const id = allocateMaskId(segment?.masks, 0);
  const masks = [...(segment?.masks ?? []), createMask(id, name)];
  return { segment: { version: 1, masks }, id };
}

/** 给蒙版添加一个组件（按 kind 构造），返回新段。 */
export function addComponent(segment, maskId, spec) {
  return updateMask(segment, maskId, (mask) => {
    const id = allocateComponentId(mask, 0);
    let component;
    if (spec.kind === "linear") component = linearComponent(id, spec.start, spec.end);
    else if (spec.kind === "radial")
      component = radialComponent(id, spec.center, spec.radiusX, spec.radiusY, spec.feather);
    else if (spec.kind === "lasso") component = lassoComponent(id, spec.points, spec.feather);
    else component = { id, enabled: true, blend: "add", inverted: false, geometry: spec };
    mask.components = [...(mask.components ?? []), component];
    return mask;
  });
}

export function createManualMaskController({ invoke, document, commit, status, clearError, fail }) {
  const controller = {
    /** 当前段（每次操作后由调用方从文档重读）。 */
    current() {
      return segmentFromDocument(document());
    },

    /** 提交整段（草稿），随后由调用方 commit 成修订。 */
    async setSegment(segment) {
      try {
        const payload = segmentIsEmpty(segment) ? null : JSON.stringify(segment);
        await invoke("prod_set_manual_masks", { segmentJson: payload });
        status(segmentIsEmpty(segment) ? "已清除蒙版" : "蒙版已更新");
        clearError?.();
        return true;
      } catch (error) {
        fail?.(error?.message || String(error));
        return false;
      }
    },

    /** 新建蒙版并提交。 */
    async newMask(name) {
      const { segment, id } = addMask(this.current(), name);
      const ok = await this.setSegment(segment);
      return ok ? id : null;
    },

    /** 删除蒙版并提交。 */
    async deleteMask(maskId) {
      return this.setSegment(removeMask(this.current(), maskId));
    },

    /** 复制蒙版并提交。 */
    async duplicate(maskId) {
      return this.setSegment(duplicateMask(this.current(), maskId));
    },

    /** 应用一个变更函数并提交。 */
    async mutate(fn) {
      return this.setSegment(fn(this.current()));
    },
  };
  return controller;
}

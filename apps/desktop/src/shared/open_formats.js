// V3-04/1.2：一份"打开照片"候选格式，供单张打开、组图、重定位、重连共用。
// 后缀只影响文件选择器；真正的类型判定一律按内容（见 probe.rs），这里不参与判定。
// 与已有多选/文件夹入口的同名列表保持一致，避免单张入口漏掉常用相机 RAW。

export const PHOTO_OPEN_EXTENSIONS = Object.freeze([
  "png", "jpg", "jpeg", "heic", "heif",
  "tif", "tiff",
  "webp", "avif",
  "nef", "cr2", "cr3", "arw", "raf", "orf", "rw2", "dng", "nrw",
]);

/** 供 tauri dialog `open` 的 filters 使用；每次返回新对象，避免调用方改到共享常量。 */
export function photoDialogFilter() {
  return [{ name: "照片", extensions: [...PHOTO_OPEN_EXTENSIONS] }];
}

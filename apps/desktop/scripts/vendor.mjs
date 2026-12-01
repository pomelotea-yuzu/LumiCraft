// 把 @tauri-apps/api 的 ESM 文件拷进 frontendDist，供无打包器的原型直接 import。
import { cp, mkdir, rm } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const dst = join(here, "..", "src", "vendor", "@tauri-apps", "api");
await rm(dst, { recursive: true, force: true });
await mkdir(dst, { recursive: true });
await cp(join(here, "..", "node_modules", "@tauri-apps", "api"), dst, {
  recursive: true,
  filter: (src) => !src.endsWith("package.json") || true,
});
console.log("vendored @tauri-apps/api ->", dst);

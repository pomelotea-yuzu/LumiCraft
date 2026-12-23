#!/usr/bin/env node
// V4-01 · 将本轮成功构建的正式输出路径写成 Tauri 配置覆写。
// 用法：node scripts/write-tauri-config.mjs <构建输出目录> <配置文件名>
import { readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

const [outArg, nameArg] = process.argv.slice(2);
if (!outArg || !nameArg) {
  console.error("write-tauri-config: 用法 node scripts/write-tauri-config.mjs <out> <name.json>");
  process.exit(1);
}
const out = resolve(outArg);
const manifest = JSON.parse(await readFile(join(out, "manifest.json"), "utf8"));
if (!manifest.outputs?.length) {
  console.error("write-tauri-config: 本轮清单为空，拒绝交付");
  process.exit(1);
}
const frontendDist = join(out, "frontend");
const target = join(out, nameArg);
await writeFile(target, JSON.stringify({ build: { frontendDist } }, null, 2) + "\n");
console.log(`write-tauri-config: ${target} -> ${frontendDist}`);

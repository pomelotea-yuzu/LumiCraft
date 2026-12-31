#!/usr/bin/env node
// V4-01 · 统一桌面前端构建入口。
//
// 用法：node scripts/build-frontend.mjs --out <目录> [--mode dev|release]
//
// 输出布局（<out> 为本次独占目录，构建先在暂存区完成，成功后原子替换）：
//   <out>/frontend/        正式运行产物，可直接交给 Tauri frontendDist
//   <out>/tests/           测试树，import 相对指向 ../frontend/
//   <out>/package.json     Node ESM 声明（位于正式产物目录之外）
//   <out>/manifest.json    输入/输出清单与校验摘要
//
// 构建不写源码目录；任何类型错误、无法解析或越出输入根的本地引用都会失败退出，
// 且已有的 <out> 保持不变。

import { cp, mkdir, readFile, readdir, rename, rm, stat, writeFile } from "node:fs/promises";
import { existsSync, readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const HERE = dirname(fileURLToPath(import.meta.url));
const DESKTOP = resolve(HERE, "..");
const REPO = resolve(DESKTOP, "../..");
const SRC = join(DESKTOP, "src");
const TESTS = join(DESKTOP, "tests");
const ENTRY_HTML = "production.html";
const ENTRY_JS = "production.js";
const APPROVED_STATIC = ["production.html", "production.css"];
// 运行时才决定的资源路径：V4-19 随包排版示例小图（经正式整幅求值预先生成，
// 复现入口 fixtures/tools/gen_v4_19_layout_examples.sh）。
const RUNTIME_ASSETS = [
  "assets/layout-examples/photo-border.jpg",
  "assets/layout-examples/photo-grid.jpg",
  "assets/layout-examples/free-canvas.jpg",
];
const SDK_SPECIFIERS = new Map([
  ["@tauri-apps/api/core", "vendor/@tauri-apps/api/core.js"],
  ["@tauri-apps/api/event", "vendor/@tauri-apps/api/event.js"],
]);
const SDK_NOTICES = ["LICENSE-APACHE-2.0", "LICENSE-MIT"];

function die(...parts) {
  console.error("build-frontend:", ...parts);
  process.exit(1);
}

function parseArgs(argv) {
  const args = { out: null, mode: "release" };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--out") args.out = argv[++i];
    else if (argv[i] === "--mode") args.mode = argv[++i];
    else die("未知参数", argv[i]);
  }
  if (!args.out) die("缺少 --out <目录>");
  if (!["dev", "release"].includes(args.mode)) die("--mode 只能是 dev 或 release");
  return args;
}

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

async function walkFiles(root) {
  const out = [];
  async function go(dir) {
    for (const ent of await readdir(dir, { withFileTypes: true })) {
      const full = join(dir, ent.name);
      if (ent.isDirectory()) await go(full);
      else if (ent.isFile()) out.push(relative(root, full).split(sep).join("/"));
    }
  }
  await go(root);
  return out.sort();
}

function inside(root, path) {
  const rel = relative(root, path);
  return rel === "" || (!rel.startsWith("..") && !isAbsolute(rel));
}

async function checkDependencies() {
  const pkg = JSON.parse(await readFile(join(DESKTOP, "package.json"), "utf8"));
  const lock = JSON.parse(await readFile(join(DESKTOP, "package-lock.json"), "utf8"));
  const required = ["typescript", "@tauri-apps/api"];
  const missing = [];
  const versions = {};
  for (const name of required) {
    const locked = lock.packages?.[`node_modules/${name}`]?.version;
    const installed = JSON.parse(await readFile(join(DESKTOP, "node_modules", name, "package.json"), "utf8").catch(() => "{}")).version;
    if (!locked || !installed || locked !== installed) missing.push(`${name}（锁定 ${locked ?? "无"}，已安装 ${installed ?? "无"}）`);
    else versions[name] = installed;
  }
  if (pkg.devDependencies?.typescript !== versions.typescript) {
    missing.push(`typescript 未锁定精确版本（package.json=${pkg.devDependencies?.typescript}）`);
  }
  if (missing.length) die("依赖未就绪，请先在 apps/desktop 运行 npm ci；", missing.join("；"));
  return versions;
}

function loadCompilerConfig(mode) {
  const configPath = join(DESKTOP, "tsconfig.json");
  const read = ts.readConfigFile(configPath, ts.sys.readFile);
  if (read.error) die("tsconfig 读取失败：", ts.flattenDiagnosticMessageText(read.error.messageText, " "));
  const parsed = ts.parseJsonConfigFileContent(read.config, ts.sys, DESKTOP);
  if (parsed.errors.length) die("tsconfig 解析失败：", parsed.errors.map((e) => ts.flattenDiagnosticMessageText(e.messageText, " ")).join("；"));
  const options = { ...parsed.options, sourceMap: mode === "dev", noEmitOnError: true };
  return { options, rootNames: parsed.fileNames };
}

function compiledRel(srcRel) {
  return srcRel.replace(/\.ts$/, ".js");
}

// TS 6 的 preProcessFile 把静态与动态导入都放在 importedFiles 中，
// 用引用位置前的内容区分字面量动态 import(...)。
function importSpecs(content) {
  const pre = ts.preProcessFile(content, true, true);
  return (pre.importedFiles || []).map((s) => ({
    spec: s.fileName,
    dynamic: /import\(\s*['"`]$/.test(content.slice(Math.max(0, s.pos - 12), s.pos)),
  }));
}

// 使用 TypeScript 编译器自己的预处理与模块解析，收集可达模块并校验每个引用。
function resolveGraph(entryRel, options, host) {
  const visited = new Set();
  const edges = [];
  const queue = [entryRel];
  const sdkUsed = new Set();
  while (queue.length) {
    const rel = queue.shift();
    if (visited.has(rel)) continue;
    visited.add(rel);
    const full = join(SRC, rel);
    const content = requireText(full);
    const specs = importSpecs(content);
    for (const { spec, dynamic } of specs) {
      if (SDK_SPECIFIERS.has(spec)) {
        sdkUsed.add(spec);
        edges.push({ from: rel, to: SDK_SPECIFIERS.get(spec), dynamic, kind: "sdk" });
        continue;
      }
      if (spec.startsWith(".")) {
        const target = resolve(dirname(full), spec);
        if (!inside(SRC, target)) die("本地引用越出批准输入根：", `${rel} -> ${spec}`);
        const resolved = ts.resolveModuleName(spec, full, options, host).resolvedModule?.resolvedFileName;
        if (!resolved || !inside(SRC, resolved)) die("无法解析本地引用：", `${rel} -> ${spec}`);
        const targetRel = relative(SRC, resolved).split(sep).join("/");
        edges.push({ from: rel, to: compiledRel(targetRel), dynamic, kind: "local" });
        queue.push(targetRel);
      } else {
        die("未批准的模块引用：", `${rel} -> ${spec}`);
      }
    }
  }
  return { modules: [...visited].sort(), edges, sdkUsed: [...sdkUsed].sort() };
}

function requireText(path) {
  return readFileSync(path, "utf8");
}

async function prepareSdkGraph(stagingFrontend) {
  const apiDir = join(DESKTOP, "node_modules/@tauri-apps/api");
  const seen = new Set();
  const queue = ["core.js", "event.js"];
  while (queue.length) {
    const rel = queue.shift();
    if (seen.has(rel)) continue;
    seen.add(rel);
    const full = join(apiDir, rel);
    const content = await readFile(full, "utf8");
    for (const { spec } of importSpecs(content)) {
      if (!spec.startsWith(".")) die("官方 SDK 存在未批准依赖：", `${rel} -> ${spec}`);
      const target = relative(apiDir, resolve(dirname(full), spec)).split(sep).join("/");
      if (!inside(apiDir, resolve(dirname(full), spec))) die("官方 SDK 依赖越界：", `${rel} -> ${spec}`);
      queue.push(target);
    }
  }
  const dst = join(stagingFrontend, "vendor/@tauri-apps/api");
  await mkdir(dst, { recursive: true });
  const files = [...seen, ...SDK_NOTICES].sort();
  for (const rel of files) {
    const full = join(apiDir, rel);
    if (!(await stat(full)).isFile()) die("官方 SDK 文件缺失：", full);
    const target = join(dst, rel);
    await mkdir(dirname(target), { recursive: true });
    await writeFile(target, await readFile(full));
  }
  return files.map((rel) => `vendor/@tauri-apps/api/${rel}`);
}

function rewriteSdkSpecifiers(content, fileRel) {
  let out = content;
  for (const [spec, target] of SDK_SPECIFIERS) {
    const rel = relative(dirname(fileRel), target).split(sep).join("/");
    const withDot = rel.startsWith(".") ? rel : `./${rel}`;
    out = out.replaceAll(`"${spec}"`, `"${withDot}"`).replaceAll(`'${spec}'`, `'${withDot}'`);
  }
  return out;
}


// 正式 HTML/CSS 由入口文件中的 include 指令确定性装配；只允许 templates/ 与 styles/ 片段。
async function assembleStaticEntry(rel, included) {
  const entryPath = join(SRC, rel);
  const text = await readFile(entryPath, "utf8");
  const pattern = rel.endsWith(".html")
    ? /^[ \t]*<!--@include ([^>\s]+)-->\r?\n/gm
    : /^[ \t]*\/\*@include ([^*\s]+)\*\/\r?\n/gm;
  const matches = [...text.matchAll(pattern)];
  if (!matches.length) return text;
  let out = "";
  let cursor = 0;
  for (const match of matches) {
    out += text.slice(cursor, match.index);
    const relInclude = match[1];
    const allowed = rel.endsWith(".html") ? relInclude.startsWith("templates/") : relInclude.startsWith("styles/");
    if (!allowed) die("未批准的模板引用：", `${rel} -> ${relInclude}`);
    const target = join(SRC, relInclude);
    if (!inside(SRC, target)) die("模板引用越出输入根：", `${rel} -> ${relInclude}`);
    if (!existsSync(target)) die("模板片段缺失：", `${rel} -> ${relInclude}`);
    const content = await readFile(target, "utf8");
    if (!content.endsWith("\n")) die("模板片段缺少末尾换行：", relInclude);
    out += content;
    included.add(relInclude);
    cursor = match.index + match[0].length;
  }
  out += text.slice(cursor);
  return out;
}

function checkHtmlAndCss(frontendDir) {
  const reports = [];
  for (const rel of APPROVED_STATIC) {
    const content = requireText(join(frontendDir, rel));
    const refs = rel.endsWith(".html")
      ? [...content.matchAll(/\b(?:src|href)\s*=\s*["']([^"']+)["']/g)].map((m) => m[1])
      : [...content.matchAll(/url\(\s*["']?([^"')\s]+)["']?\s*\)/g)].map((m) => m[1]);
    for (const ref of refs) {
      if (/^(https?:|data:|#|mailto:)/.test(ref)) continue;
      const target = resolve(dirname(join(frontendDir, rel)), ref);
      if (!inside(frontendDir, target)) die("静态资源越出正式产物根：", `${rel} -> ${ref}`);
      if (!existsSync(target)) die("静态资源引用无效：", `${rel} -> ${ref}`);
      reports.push({ from: rel, to: relative(frontendDir, target).split(sep).join("/"), kind: "static" });
    }
  }
  for (const rel of RUNTIME_ASSETS) {
    if (!existsSync(join(frontendDir, rel))) die("运行时登记资源缺失：", rel);
    reports.push({ from: "runtime-assets", to: rel, kind: "runtime" });
  }
  return reports;
}

async function copyTestTree(staging, formalModules) {
  const formalSet = new Set(formalModules);
  const testsRoot = join(staging, "tests");
  const testFiles = (await walkFiles(TESTS)).filter((f) => f.endsWith(".test.js"));
  if (!testFiles.length) die("未发现任何测试文件");
  // 队列项：{ from: 绝对源路径, destRel: 测试树内相对路径 }
  const queue = testFiles.map((f) => ({ from: join(TESTS, f), destRel: f }));
  const copied = new Map();
  const readSource = (item) => readFile(item.from, "utf8");
  const resolveTarget = (item, spec) => {
    const target = resolve(dirname(item.from), spec);
    const resolved = ts.resolveModuleName(spec, item.from, { moduleResolution: ts.ModuleResolutionKind.Bundler }, ts.sys).resolvedModule?.resolvedFileName;
    return resolved ?? target;
  };
  while (queue.length) {
    const item = queue.shift();
    if (copied.has(item.destRel)) continue;
    copied.set(item.destRel, item);
    for (const { spec } of importSpecs(await readSource(item))) {
      if (!spec.startsWith(".")) continue;
      const target = resolveTarget(item, spec);
      if (inside(TESTS, target)) {
        queue.push({ from: target, destRel: relative(TESTS, target).split(sep).join("/") });
      } else if (inside(SRC, target)) {
        const srcRel = relative(SRC, target).split(sep).join("/");
        if (!formalSet.has(compiledRel(srcRel))) {
          queue.push({ from: target, destRel: `_src/${srcRel}` });
        }
      } else {
        die("测试引用越出批准输入根：", `${item.destRel} -> ${spec}`);
      }
    }
  }
  for (const [destRel, item] of [...copied.entries()].sort(([a], [b]) => a.localeCompare(b))) {
    const dst = join(testsRoot, destRel);
    await mkdir(dirname(dst), { recursive: true });
    const content = await readSource(item);
    const specs = [...new Set(importSpecs(content).map((s) => s.spec))];
    let out = content;
    // 页面结构测试读取本轮正式 HTML/CSS，而非测试目录内的拷贝。
    out = out.replace(/new URL\((["'])(\.?\.?\/[^"']+)\1,\s*import\.meta\.url\)/g, (match, q, spec) => {
      const name = basename(spec);
      if (!APPROVED_STATIC.includes(name)) return match;
      const relPath = relative(dirname(dst), join(staging, "frontend", name)).split(sep).join("/");
      return `new URL(${q}${relPath.startsWith(".") ? relPath : `./${relPath}`}${q}, import.meta.url)`;
    });
    for (const spec of specs) {
      if (!spec.startsWith(".")) continue;
      const target = resolveTarget(item, spec);
      let relPath = spec;
      if (inside(TESTS, target)) {
        // 测试树内部模块保持原有相对关系
      } else if (inside(SRC, target)) {
        const srcRel = relative(SRC, target).split(sep).join("/");
        relPath = formalSet.has(compiledRel(srcRel))
          ? relative(dirname(dst), join(staging, "frontend", compiledRel(srcRel))).split(sep).join("/")
          : relative(dirname(dst), join(testsRoot, "_src", srcRel)).split(sep).join("/");
        if (!relPath.startsWith(".")) relPath = `./${relPath}`;
      }
      out = out.replaceAll(`"${spec}"`, `"${relPath}"`).replaceAll(`'${spec}'`, `'${relPath}'`);
    }
    await writeFile(dst, out);
  }
  await writeFile(join(staging, "package.json"), JSON.stringify({ name: "lumicraft-desktop-tests", private: true, type: "module" }, null, 2) + "\n");
  return [...copied.keys()].sort();
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const versions = await checkDependencies();
  const outDir = resolve(DESKTOP, args.out);
  const staging = resolve(dirname(outDir), `.${basename(outDir)}.staging-${process.pid}`);
  await rm(staging, { recursive: true, force: true });
  await mkdir(staging, { recursive: true });
  try {
    const { options, rootNames } = loadCompilerConfig(args.mode);
    const compiledRoot = join(staging, "compiled");
    const emitOptions = { ...options, outDir: compiledRoot };
    const host = ts.createCompilerHost(emitOptions);
    const program = ts.createProgram(rootNames, emitOptions, host);
    const diagnostics = ts.getPreEmitDiagnostics(program);
    if (diagnostics.length) {
      const lines = diagnostics.slice(0, 30).map((d) => {
        const pos = d.file ? `${relative(DESKTOP, d.file.fileName)}:${d.file.getLineAndCharacterOfPosition(d.start).line + 1}` : "global";
        return `${pos}: TS${d.code} ${ts.flattenDiagnosticMessageText(d.messageText, " ")}`;
      });
      die("类型/语法检查失败：\n  " + lines.join("\n  "));
    }
    const emit = program.emit();
    if (emit.emitSkipped || emit.diagnostics.length) {
      die("编译输出失败：", emit.diagnostics.map((d) => ts.flattenDiagnosticMessageText(d.messageText, " ")).join("；"));
    }
    const graph = resolveGraph(ENTRY_JS, options, host);
    const frontend = join(staging, "frontend");
    await mkdir(frontend, { recursive: true });
    for (const rel of graph.modules) {
      const target = compiledRel(rel);
      const src = join(compiledRoot, target);
      const dst = join(frontend, target);
      if (!existsSync(src)) die("编译器输出缺失：", target);
      await mkdir(dirname(dst), { recursive: true });
      const content = rewriteSdkSpecifiers(await readFile(src, "utf8"), target);
      await writeFile(dst, content);
      if (args.mode === "dev") {
        const map = src + ".map";
        if (existsSync(map)) await cp(map, dst + ".map");
      }
    }
    const includedStatic = new Set();
    for (const rel of APPROVED_STATIC) {
      const src = join(SRC, rel);
      if (!existsSync(src)) die("批准静态文件缺失：", rel);
      const assembled = await assembleStaticEntry(rel, includedStatic);
      await writeFile(join(frontend, rel), assembled);
    }
    for (const rel of RUNTIME_ASSETS) {
      const src = join(SRC, rel);
      if (!existsSync(src)) die("运行时登记资源缺失：", rel);
      const dst = join(frontend, rel);
      await mkdir(dirname(dst), { recursive: true });
      await cp(src, dst);
    }
    const sdkFiles = await prepareSdkGraph(frontend);
    const references = checkHtmlAndCss(frontend);
    const testFiles = await copyTestTree(staging, graph.modules.map(compiledRel));

    const frontendFiles = await walkFiles(frontend);
    const inputFiles = [...graph.modules, ...APPROVED_STATIC, ...includedStatic].sort();
    const digest = async (p) => sha256(await readFile(p));
    const manifest = {
      format: 1,
      change: "V4-01",
      mode: args.mode,
      entry: { html: ENTRY_HTML, js: ENTRY_JS },
      versions,
      compiledAt: new Date().toISOString(),
      inputs: await Promise.all(inputFiles.map(async (rel) => ({ path: `src/${rel}`, sha256: await digest(join(SRC, rel)) }))),
      outputs: await Promise.all(frontendFiles.map(async (rel) => ({ path: `frontend/${rel}`, sha256: await digest(join(frontend, rel)) }))),
      sdk: { package: "@tauri-apps/api", version: versions["@tauri-apps/api"], files: sdkFiles },
      references,
      dynamicImports: graph.edges.filter((e) => e.dynamic),
      runtimeAssets: RUNTIME_ASSETS,
      tests: testFiles,
    };
    await writeFile(join(staging, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
    await mkdir(dirname(outDir), { recursive: true });
    // 先交换旧目录再放置新产物：交换失败时旧产物不动，新产物也不会半覆盖。
    // 清理旧目录尽力而为，若被环境安全守卫拦截则保留在忽略的 build/ 下并提示。
    let prev = null;
    if (existsSync(outDir)) {
      prev = resolve(dirname(outDir), `.${basename(outDir)}.prev-${process.pid}`);
      await rm(prev, { recursive: true, force: true }).catch(() => {});
      await rename(outDir, prev);
    }
    try {
      await rename(staging, outDir);
    } catch (err) {
      if (prev) await rename(prev, outDir);
      throw err;
    }
    if (prev) {
      await rm(prev, { recursive: true, force: true }).catch(() => {
        console.log(`build-frontend: 旧输出保留于 ${prev}（可手工清理）`);
      });
    }
    console.log(`build-frontend: ok (${manifest.outputs.length} 正式文件, ${graph.modules.length} 可达模块, ${testFiles.length} 测试文件, ${manifest.references.length} 引用核对)`);
  } catch (err) {
    await rm(staging, { recursive: true, force: true }).catch(() => {});
    throw err;
  }
}

main().catch((err) => die(err?.stack ?? String(err)));

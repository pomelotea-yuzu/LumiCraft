import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { basename, join } from 'node:path';

const [input, outDir = '.'] = process.argv.slice(2);
if (!input) {
  console.error('用法: node apps/adjustment-dials-proto/tools/split-evidence.mjs <bundle.json> [输出目录]');
  process.exit(2);
}

const bundle = JSON.parse(await readFile(input, 'utf8'));
if (!bundle.files || typeof bundle.files !== 'object' || Array.isArray(bundle.files)) {
  console.error('不是 C01 证据包：缺少 files 对象');
  process.exit(2);
}

await mkdir(outDir, { recursive: true });
const names = Object.keys(bundle.files);
for (const name of names) {
  if (basename(name) !== name || name.startsWith('.')) {
    console.error(`拒绝不安全的文件名: ${name}`);
    process.exit(2);
  }
  if (typeof bundle.files[name] !== 'string') {
    console.error(`内容不是文本: ${name}`);
    process.exit(2);
  }
  await writeFile(join(outDir, name), bundle.files[name]);
}
console.log(`已拆出 ${names.length} 件到 ${outDir}: ${names.join('、')}`);

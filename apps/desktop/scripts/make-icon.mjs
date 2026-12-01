// 生成占位应用图标（512×512 RGBA PNG），仅供原型构建使用。
import { mkdirSync, writeFileSync } from "node:fs";
import { deflateSync, crc32 } from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const size = 512;
const raw = Buffer.alloc((size * 4 + 1) * size);
for (let y = 0; y < size; y += 1) {
  raw[y * (size * 4 + 1)] = 0; // filter: none
  for (let x = 0; x < size; x += 1) {
    const o = y * (size * 4 + 1) + 1 + x * 4;
    const t = (x + y) % 256;
    raw[o] = 40 + t / 2;
    raw[o + 1] = 90 + t / 3;
    raw[o + 2] = 160;
    raw[o + 3] = 255;
  }
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const td = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(td) >>> 0);
  return Buffer.concat([len, td, crc]);
}

const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(size, 0);
ihdr.writeUInt32BE(size, 4);
ihdr[8] = 8; // bit depth
ihdr[9] = 6; // RGBA
const png = Buffer.concat([
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  chunk("IHDR", ihdr),
  chunk("IDAT", deflateSync(raw)),
  chunk("IEND", Buffer.alloc(0)),
]);

const here = dirname(fileURLToPath(import.meta.url));
const dir = join(here, "..", "src-tauri", "icons");
mkdirSync(dir, { recursive: true });
writeFileSync(join(dir, "icon.png"), png);
console.log("icon written:", join(dir, "icon.png"));

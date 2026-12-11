// 从 icons/strokeflow.svg 导出 Windows 需要的 PNG 与 .ico。
// 用的是本机全局安装的 sharp（npm i -g sharp），不给仓库加依赖。
// 用法：node icons/export-icons.cjs
const fs = require('fs');
const path = require('path');
const sharp = require('sharp');

const SIZES = [16, 32, 48, 64, 128, 256];
const SMALL_SIZES = [16, 24, 32];

(async () => {
  fs.mkdirSync(path.join(__dirname, 'png'), { recursive: true });
  const frames = await rasterize('strokeflow.svg', SIZES, 'strokeflow');
  const smallFrames = await rasterize('strokeflow-small.svg', SMALL_SIZES, 'strokeflow-small');
  fs.writeFileSync(path.join(__dirname, 'favicon.ico'), packIco(smallFrames));
  const ico = packIco(frames);
  const win = path.join(__dirname, '..', 'strokeflow-win', 'icons');
  const settings = path.join(__dirname, '..', 'strokeflow-settings', 'icons');
  fs.mkdirSync(win, { recursive: true });
  fs.writeFileSync(path.join(win, 'tray.ico'), packIco(smallFrames));
  fs.writeFileSync(path.join(win, 'strokeflow.ico'), ico);
  fs.writeFileSync(path.join(settings, 'icon.ico'), ico);
  fs.copyFileSync(path.join(__dirname, 'png', 'strokeflow-256.png'), path.join(settings, 'icon.png'));
  console.log(`已导出 ${SIZES.join('/')} 的 PNG 与 .ico，以及 ${SMALL_SIZES.join('/')} 的简化版 PNG 与 favicon.ico`);
})();

// 按目标尺寸直接栅格化矢量，小尺寸下的笔画不会被缩放糊掉
async function rasterize(file, sizes, prefix) {
  const svg = fs.readFileSync(path.join(__dirname, file));
  const frames = [];
  for (const size of sizes) {
    const png = await sharp(svg, { density: (72 * size) / 256 }).png().toBuffer();
    frames.push({ size, png });
    fs.writeFileSync(path.join(__dirname, 'png', `${prefix}-${size}.png`), png);
  }
  return frames;
}

// ICO 容器：每一帧直接存 PNG（Windows Vista 起的 .ico 支持），不重复编码。
function packIco(frames) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(frames.length, 4);
  const entries = [];
  let offset = 6 + 16 * frames.length;
  for (const { size, png } of frames) {
    const entry = Buffer.alloc(16);
    entry.writeUInt8(size === 256 ? 0 : size, 0);
    entry.writeUInt8(size === 256 ? 0 : size, 1);
    entry.writeUInt16LE(1, 4);
    entry.writeUInt16LE(32, 6);
    entry.writeUInt32LE(png.length, 8);
    entry.writeUInt32LE(offset, 12);
    offset += png.length;
    entries.push(entry);
  }
  return Buffer.concat([header, ...entries, ...frames.map((frame) => frame.png)]);
}

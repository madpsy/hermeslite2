// The server app's icons (server/crates/tray/assets), from the page's own drawing (web/public/icons/icon.svg),
// rendered by Chrome (headless), sized by sips, and committed: run this on a Mac after changing the drawing.
//
//   node icons.mjs [path to Chrome]
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const chrome = process.argv[2] ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const top = join(import.meta.dirname, '..');
const out = join(top, 'server', 'crates', 'tray', 'assets');
const drawing = readFileSync(join(top, 'web', 'public', 'icons', 'icon.svg'), 'utf8');
const dir = mkdtempSync(join(tmpdir(), 'hl2trx-icon-'));

/** The drawing at 1024 pixels, in a file. */
function render(name, svg) {
  writeFileSync(join(dir, 'i.svg'), svg);
  writeFileSync(join(dir, 'i.html'), '<!DOCTYPE html><body style="margin:0;background:transparent"><img src="i.svg" width="1024" height="1024" style="display:block"></body>');
  execFileSync(chrome, ['--headless=new', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1', '--default-background-color=00000000', '--window-size=1024,1024', `--screenshot=${join(dir, name)}`, `file://${join(dir, 'i.html')}`], { stdio: 'ignore' });
}
function sized(name, size, to = join(dir, `${size}.png`)) {
  execFileSync('sips', ['-z', size, size, join(dir, name), '--out', to], { stdio: 'ignore' });
  return readFileSync(to);
}

try {
  render('full.png', drawing);
  sized('full.png', 32, join(out, 'tray.png'));
  // The menu bar's: the drawing without its tile, in one colour (macOS gives it its own), as large as it goes.
  const shape = drawing
    .replace(/<defs>.*?<\/defs>/s, '')
    .replace(/<rect [^>]*\/>/, '')
    .replace(/(stroke|fill)="#[0-9a-f]+"/g, '$1="#000"')
    .replace('viewBox="0 0 32 32"', 'viewBox="3.6 3.3 24.8 24.8"');
  if (/url\(|<rect/.test(shape) || !shape.includes('3.6 3.3')) throw new Error('the drawing has changed: look at what is taken out of it here');
  render('shape.png', shape);
  sized('shape.png', 44, join(out, 'menu-bar.png'));
  // Windows' .ico: PNGs, each size of its own
  const sizes = [16, 20, 24, 32, 40, 48, 64, 256];
  const pngs = sizes.map((s) => sized('full.png', s));
  const head = Buffer.alloc(6 + 16 * sizes.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(sizes.length, 4);
  let at = head.length;
  sizes.forEach((s, i) => {
    const e = 6 + 16 * i;
    head[e] = head[e + 1] = s % 256;
    head.writeUInt16LE(1, e + 4);
    head.writeUInt16LE(32, e + 6);
    head.writeUInt32LE(pngs[i].length, e + 8);
    head.writeUInt32LE(at, e + 12);
    at += pngs[i].length;
  });
  writeFileSync(join(out, 'hl2trx.ico'), Buffer.concat([head, ...pngs]));
} finally {
  rmSync(dir, { recursive: true, force: true });
}

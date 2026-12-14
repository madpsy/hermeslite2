// The logo, and every icon a browser or phone asks for, drawn here and written to public/ (they're committed: run this
// after changing the drawing). An antenna: the waves it hears on the left (receive, cyan), the ones it sends on the
// right (transmit, red). The same drawing everywhere: PNGs are rendered from it by Chrome (headless), and favicon.ico
// holds them as PNGs.
//
//   node scripts/icons.mjs [path to Chrome]
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const pub = join(dirname(fileURLToPath(import.meta.url)), '..', 'public');
const chrome =
  process.argv[2] ??
  { darwin: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', win32: 'C:/Program Files/Google/Chrome/Application/chrome.exe' }[process.platform] ??
  'google-chrome';

const RX = '#5cc8e0';
const TX = '#f2555a';
const MAST = '#e6e9ec';
const BG = '<linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#1c2126"/><stop offset="1" stop-color="#0b0d0f"/></linearGradient>';

/** An arc of radius `r` about (cx, cy), ±45° either side of the horizontal, on the left (-1) or the right (1). */
function arc(cx, cy, r, side, deg = 45) {
  const a = (deg * Math.PI) / 180;
  const x = (cx + side * r * Math.cos(a)).toFixed(2);
  return `M${x} ${(cy - r * Math.sin(a)).toFixed(2)} A${r} ${r} 0 0 ${side > 0 ? 1 : 0} ${x} ${(cy + r * Math.sin(a)).toFixed(2)}`;
}

// The logo, one drawing at every size (on a 32 square): two waves a side, the mast, its feed and its foot. Its lines
// are heavy enough to hold at 16 pixels, in a browser's tab.
const antenna = `<g fill="none" stroke-width="2.3" stroke-linecap="round">
<path d="${arc(16, 12.5, 6, -1)} ${arc(16, 12.5, 10.5, -1)}" stroke="${RX}"/>
<path d="${arc(16, 12.5, 6, 1)} ${arc(16, 12.5, 10.5, 1)}" stroke="${TX}"/>
<path d="M16 15 L16 26 M11.5 26 L20.5 26" stroke="${MAST}"/>
</g><circle cx="16" cy="12.5" r="2.4" fill="${MAST}"/>`;

const svg = (body) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs>${BG}</defs>${body}</svg>\n`;

// On a rounded tile (the corners clear): the favicon, the top bar's, and the icon a desktop shows.
const icon = svg(`<rect x="0.25" y="0.25" width="31.5" height="31.5" rx="7" fill="url(#bg)" stroke="#2a3036" stroke-width="0.5"/>${antenna}`);
// To the edges, for a phone to cut to its own shape: Apple's (it rounds the corners itself), and Android's maskable
// one (anything inside the middle 80% circle is kept, so the drawing is scaled into it).
const full = svg(`<rect width="32" height="32" fill="url(#bg)"/>${antenna}`);
const maskable = svg(`<rect width="32" height="32" fill="url(#bg)"/><g transform="translate(16 16) scale(0.8) translate(-16 -16)">${antenna}</g>`);

mkdirSync(join(pub, 'icons'), { recursive: true });
writeFileSync(join(pub, 'favicon.svg'), icon);
writeFileSync(join(pub, 'icons', 'icon.svg'), icon);
writeFileSync(join(pub, 'icons', 'maskable.svg'), maskable);

/** `src` (SVG text) as a `size`-pixel PNG, its background clear. */
function png(src, size) {
  const dir = mkdtempSync(join(tmpdir(), 'hl2trx-icon-'));
  try {
    writeFileSync(join(dir, 'i.svg'), src);
    writeFileSync(join(dir, 'i.html'), `<!DOCTYPE html><html><body style="margin:0;background:transparent"><img src="i.svg" width="${size}" height="${size}" style="display:block"></body></html>`);
    execFileSync(chrome, [
      '--headless=new',
      '--disable-gpu',
      '--hide-scrollbars',
      '--force-device-scale-factor=1',
      '--default-background-color=00000000',
      `--window-size=${size},${size}`,
      `--screenshot=${join(dir, 'i.png')}`,
      `file://${join(dir, 'i.html')}`,
    ], { stdio: 'ignore' });
    return readFileSync(join(dir, 'i.png'));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const out = (name, src, size) => {
  const b = png(src, size);
  writeFileSync(join(pub, name), b);
  return b;
};
out('icons/icon-192.png', icon, 192);
out('icons/icon-512.png', icon, 512);
out('icons/maskable-192.png', maskable, 192);
out('icons/maskable-512.png', maskable, 512);
out('apple-touch-icon.png', full, 180);

// favicon.ico: 16, 32 and 48 pixels, each a PNG (as every browser since 2007 reads them).
const ico = [16, 32, 48].map((s) => [s, png(icon, s)]);
const head = Buffer.alloc(6 + 16 * ico.length);
head.writeUInt16LE(0, 0);
head.writeUInt16LE(1, 2);
head.writeUInt16LE(ico.length, 4);
let at = head.length;
ico.forEach(([s, b], i) => {
  const e = 6 + 16 * i;
  head.writeUInt8(s, e);
  head.writeUInt8(s, e + 1);
  head.writeUInt16LE(1, e + 4);
  head.writeUInt16LE(32, e + 6);
  head.writeUInt32LE(b.length, e + 8);
  head.writeUInt32LE(at, e + 12);
  at += b.length;
});
writeFileSync(join(pub, 'favicon.ico'), Buffer.concat([head, ...ico.map(([, b]) => b)]));
console.log('icons written to', pub);

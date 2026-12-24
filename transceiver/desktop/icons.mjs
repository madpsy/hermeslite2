// The app's icons, from the page's own drawing (web/public/icons/icon.svg), rendered by Chrome (headless) and
// committed: run this after changing the drawing. Apple's icons have their tile at 824 of 1024 pixels, with a shadow.
//
//   node icons.mjs [path to Chrome]
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const here = import.meta.dirname;
const chrome =
  process.argv[2] ??
  { darwin: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', win32: 'C:/Program Files/Google/Chrome/Application/chrome.exe' }[process.platform] ??
  'google-chrome';
const drawing = join(here, '..', 'web', 'public', 'icons', 'icon.svg');
copyFileSync(drawing, join(here, 'assets', 'icon.svg'));

function png(name, tile, more = '') {
  const dir = mkdtempSync(join(tmpdir(), 'hl2trx-icon-'));
  try {
    writeFileSync(join(dir, 'i.svg'), readFileSync(drawing));
    const at = (1024 - tile) / 2;
    writeFileSync(join(dir, 'i.html'), `<!DOCTYPE html><html><body style="margin:0;background:transparent"><img src="i.svg" width="${tile}" height="${tile}" style="position:absolute;left:${at}px;top:${at}px;${more}"></body></html>`);
    execFileSync(chrome, ['--headless=new', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1', '--default-background-color=00000000', '--window-size=1024,1024', `--screenshot=${join(here, 'assets', name)}`, `file://${join(dir, 'i.html')}`], { stdio: 'ignore' });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
png('icon.png', 1024);
png('icon-mac.png', 824, 'filter:drop-shadow(0 10px 12px rgba(0,0,0,0.3))');

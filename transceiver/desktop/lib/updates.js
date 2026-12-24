'use strict';
// A newer version of this app: the newest release says which it has (desktop.json). The app has its own version, which
// changes only when the app does (the pages come from the server, always its own).

const BASE = 'https://github.com/madpsy/hermeslite2/releases/download/latest';
const PAGE = 'https://github.com/madpsy/hermeslite2/releases/latest';

/** Whether version `a` is newer than `b` ("1.10.0" than "1.9.3"); false for what isn't a version. */
function newer(a, b) {
  const p = (v) => /^v?(\d+)\.(\d+)\.(\d+)$/.exec(String(v ?? '').trim())?.slice(1).map(Number);
  const [x, y] = [p(a), p(b)];
  if (!x || !y) return false;
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] > y[i];
  return false;
}

/** The file for this computer, as installed here (`deb`: from the package). */
function asset(platform = process.platform, arch = process.arch, deb = false) {
  if (platform === 'darwin') return `hl2trx-client-macos-${arch === 'arm64' ? 'arm64' : 'x86_64'}.dmg`;
  if (platform === 'win32') return 'hl2trx-client-windows-x86_64.exe';
  if (platform === 'linux' && (arch === 'x64' || arch === 'arm64')) return `hl2trx-client-linux-${arch === 'arm64' ? 'arm64' : 'x86_64'}.${deb ? 'deb' : 'AppImage'}`;
  return null;
}

/** { version, url } when there's a newer one, else null; null too when it can't be found out (asked again later). */
async function check(current, fetch, deb = false, arch = process.arch) {
  try {
    const r = await fetch(`${BASE}/desktop.json`, { cache: 'no-store', signal: AbortSignal.timeout(15_000) });
    if (!r.ok) return null;
    const v = (await r.json())?.version;
    if (!newer(v, current)) return null;
    const a = asset(process.platform, arch, deb);
    return { version: String(v).replace(/^v/, ''), url: a ? `${BASE}/${a}` : PAGE };
  } catch {
    return null;
  }
}

/** The Intel version on a Mac with Apple silicon runs translated, several times slower: where the right one is, else null. */
const translated = (yes) => (yes ? { url: `${BASE}/${asset('darwin', 'arm64')}` } : null);

module.exports = { newer, asset, check, translated, BASE, PAGE };

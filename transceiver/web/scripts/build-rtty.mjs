// The RTTY receiver: the server workspace's rttywasm crate (the rtty crate's receiver behind a C ABI), built to
// WebAssembly with cargo (the wasm32-unknown-unknown target: `rustup target add wasm32-unknown-unknown`) into
// public/rtty/rtty.wasm, git-ignored, which the build carries into dist/. Run before a build (npm's prebuild and
// predev do); cargo builds only what changed.
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const web = join(dirname(fileURLToPath(import.meta.url)), '..');
const server = join(web, '..', 'server');
const out = join(web, 'public', 'rtty');
const built = join(server, 'target', 'wasm32-unknown-unknown', 'release', 'rttywasm.wasm');

function cargo() {
  for (const c of ['cargo', join(homedir(), '.cargo', 'bin', 'cargo')]) {
    try {
      execFileSync(c, ['--version'], { stdio: 'ignore' });
      return c;
    } catch {
      /* the next */
    }
  }
  return null;
}

const c = cargo();
if (!c) {
  console.error('build-rtty: cargo is needed to build the RTTY receiver (https://rustup.rs)');
  process.exit(1);
}
execFileSync(c, ['build', '--release', '--target', 'wasm32-unknown-unknown', '-p', 'rttywasm'], {
  cwd: server,
  stdio: ['ignore', 'inherit', 'inherit'],
  env: { ...process.env, CARGO_PROFILE_RELEASE_DEBUG: 'false', CARGO_PROFILE_RELEASE_STRIP: 'symbols' },
});
if (!existsSync(built)) {
  console.error(`build-rtty: no ${built}`);
  process.exit(1);
}
mkdirSync(out, { recursive: true });
copyFileSync(built, join(out, 'rtty.wasm'));

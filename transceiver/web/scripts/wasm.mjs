// A receiver of the server workspace's built to WebAssembly: its `<name>wasm` crate (the receiver behind a C ABI), with
// cargo (the wasm32-unknown-unknown target: `rustup target add wasm32-unknown-unknown`), into public/<name>/<name>.wasm,
// git-ignored, which the build carries into dist/. Run before a build (npm's prebuild and predev do); cargo builds only
// what changed.
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const web = join(dirname(fileURLToPath(import.meta.url)), '..');
const server = join(web, '..', 'server');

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

/** `simd`: with WebAssembly's 128-bit vectors (every browser has them since 2023). */
export function buildWasm(name, { simd = false } = {}) {
  const c = cargo();
  if (!c) {
    console.error(`build-${name}: cargo is needed to build the ${name.toUpperCase()} receiver (https://rustup.rs)`);
    process.exit(1);
  }
  execFileSync(c, ['build', '--release', '--target', 'wasm32-unknown-unknown', '-p', `${name}wasm`], {
    cwd: server,
    stdio: ['ignore', 'inherit', 'inherit'],
    env: { ...process.env, CARGO_PROFILE_RELEASE_DEBUG: 'false', CARGO_PROFILE_RELEASE_STRIP: 'symbols', ...(simd && { CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS: '-C target-feature=+simd128' }) },
  });
  const built = join(server, 'target', 'wasm32-unknown-unknown', 'release', `${name}wasm.wasm`);
  if (!existsSync(built)) {
    console.error(`build-${name}: no ${built}`);
    process.exit(1);
  }
  const out = join(web, 'public', name);
  mkdirSync(out, { recursive: true });
  copyFileSync(built, join(out, `${name}.wasm`));
}

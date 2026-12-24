// The FT2 receiver (web/ft2: Decodium's, built to WebAssembly) into public/ft2/, git-ignored, which the build carries
// into dist/ and so into the server's binary. What's built is kept in the repository, so a build of the page needs no
// Emscripten; checked here to be the files these sums were taken of. Run before a build (npm's prebuild and predev
// do). After web/ft2/build.sh, put the sums it prints here and run the tests.
import { createHash } from 'node:crypto';
import { copyFileSync, mkdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const SHA256 = {
  'ft2.mjs': '2c12083402bec95aad00c43df0dc8717103f40f3351a9b8372f006f28c820633',
  'ft2.wasm': '55a903995e3478cabf9583b32deecd4d89ae2688c88b441f8aebd52994a851f1',
};

const web = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(web, 'public', 'ft2');
mkdirSync(out, { recursive: true });
for (const [name, want] of Object.entries(SHA256)) {
  const from = join(web, 'ft2', name);
  if (createHash('sha256').update(readFileSync(from)).digest('hex') !== want) {
    console.error(`build-ft2: ${from} is not the file its SHA-256 sum in scripts/build-ft2.mjs is of`);
    process.exit(1);
  }
  copyFileSync(from, join(out, name));
}
copyFileSync(join(web, 'ft2', 'src', 'COPYING'), join(out, 'ft2.LICENSE'));

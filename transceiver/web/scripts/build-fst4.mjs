// The FST4 and FST4W decoders (web/fst4/: WSJT-X's, built to WebAssembly by its build.sh and kept there), checked
// against their SHA-256 sums and copied into public/fst4/, git-ignored, which the build carries into dist/, and the
// server's binary dist/. Run before a build (npm's prebuild and predev do).
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const FILES = {
  'fst4.mjs': '65069bba9a22454ed78a72f0aac303900845bfa2d5001719fbc33451371ede62',
  'fst4.wasm': 'a0f4b8993a24a62675fbdf12f49b246578c8b04d2010b0bbf588f6bf5c142cf3',
  LICENSE: '3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986',
};
const web = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(web, 'public', 'fst4');
mkdirSync(out, { recursive: true });
for (const [name, want] of Object.entries(FILES)) {
  const data = readFileSync(join(web, 'fst4', name));
  const got = createHash('sha256').update(data).digest('hex');
  if (got !== want) {
    console.error(`build-fst4: fst4/${name} is ${got}, expected ${want}: build it again (fst4/build.sh), and put its sum here`);
    process.exit(1);
  }
  writeFileSync(join(out, name), data);
}

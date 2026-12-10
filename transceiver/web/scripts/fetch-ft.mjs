// The decoders: WSJT-X's jt9 (FT8 / FT4) and wsprd (WSPR), built to WebAssembly (GPL-3.0-or-later), from the
// ubersdr_wsprd release, each checked against its SHA-256 and unpacked into public/ft/ and public/wspr/; and the
// CW neural network's reader (WebAssembly) and its model, from UberSDR's tree at a pinned commit (its static/v2/cwnn/,
// from ubersdr-skimmer), each file checked, into public/cwnn/. All git-ignored; the build carries them into dist/,
// and the server's binary carries dist/: nothing is fetched from elsewhere when it runs. Run before a build (npm's
// prebuild does); does nothing for what's already there at its pinned version.
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, copyFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const VERSION = 'v2026.11.27';
const PACKAGES = [
  {
    name: 'FT decoder',
    tgz: 'jt9-wasm.tgz',
    sha256: 'a656c2d96dff7d066ce42eef2f849d990f4b0c1e5f4d553e041236941fcfa501',
    dir: 'ft',
    files: ['ft.mjs', 'ft.wasm', 'LICENSE'],
  },
  {
    name: 'WSPR decoder',
    tgz: 'wsprd-wasm.tgz',
    sha256: 'cafadd13fe7e62b80aa1a94d77eaf866bcb952a81d69c34697529216023f792d',
    dir: 'wspr',
    files: ['wspr.mjs', 'wspr.wasm', 'LICENSE'],
  },
];

/** Single files, each with its SHA-256: the CW reader. */
const CW = {
  name: 'CW reader',
  commit: '67a9db0b1a7824b419b46c2e6804ec80cf509ebc',
  base: 'https://raw.githubusercontent.com/madpsy/ka9q_ubersdr/{commit}/static/v2/cwnn/',
  dir: 'cwnn',
  files: {
    'cwnn.mjs': 'f2627739be6fd947048d21f78da369d6e8901d349e9783bce7a9f2c3383355d1',
    'cwnn.wasm': '9df001928eeb2359b4fa2dfcb1f4390232776998683f0311143f6a307e27368c',
    'cw-nn-wide.onnx': 'cd5ee38106348ad86a8f2d40ef1ce7dccea0d7f7fbfd0f2dee0fd1a8a28773ae',
  },
};

const pub = join(dirname(fileURLToPath(import.meta.url)), '..', 'public');
for (const p of PACKAGES) {
  const out = join(pub, p.dir);
  const stamp = join(out, 'VERSION');
  if (existsSync(stamp) && readFileSync(stamp, 'utf8').trim() === VERSION && p.files.every((f) => existsSync(join(out, f)))) continue;
  const url = `https://github.com/madpsy/ubersdr_wsprd/releases/download/${VERSION}/${p.tgz}`;
  const res = await fetch(url);
  if (!res.ok) throw new Error(`${url}: ${res.status}`);
  const tgz = Buffer.from(await res.arrayBuffer());
  const sum = createHash('sha256').update(tgz).digest('hex');
  if (sum !== p.sha256) throw new Error(`${p.tgz}: SHA-256 ${sum}, expected ${p.sha256}`);
  const tmp = mkdtempSync(join(tmpdir(), 'decoder-wasm-'));
  try {
    writeFileSync(join(tmp, 'p.tgz'), tgz);
    execFileSync('tar', ['-xzf', join(tmp, 'p.tgz'), '-C', tmp, ...p.files.map((f) => `package/${f}`)]);
    mkdirSync(out, { recursive: true });
    for (const f of p.files) copyFileSync(join(tmp, 'package', f), join(out, f));
    writeFileSync(stamp, `${VERSION}\n`);
    console.log(`${p.name} ${VERSION} in public/${p.dir}/`);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

{
  const out = join(pub, CW.dir);
  const sha = (b) => createHash('sha256').update(b).digest('hex');
  const have = (f) => existsSync(join(out, f)) && sha(readFileSync(join(out, f))) === CW.files[f];
  const want = Object.keys(CW.files).filter((f) => !have(f));
  if (want.length) {
    mkdirSync(out, { recursive: true });
    for (const f of want) {
      const url = CW.base.replace('{commit}', CW.commit) + f;
      const res = await fetch(url);
      if (!res.ok) throw new Error(`${url}: ${res.status}`);
      const b = Buffer.from(await res.arrayBuffer());
      if (sha(b) !== CW.files[f]) throw new Error(`${f}: SHA-256 ${sha(b)}, expected ${CW.files[f]}`);
      writeFileSync(join(out, f), b);
    }
    writeFileSync(join(out, 'VERSION'), `${CW.commit}\n`);
    console.log(`${CW.name} (${want.join(', ')}) in public/${CW.dir}/`);
  }
  // (the model's licence, MIT, kept here: UberSDR's tree doesn't carry it beside the model)
  copyFileSync(join(dirname(fileURLToPath(import.meta.url)), 'cw-nn.LICENSE'), join(out, 'LICENSE'));
}

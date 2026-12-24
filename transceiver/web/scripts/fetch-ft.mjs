// The decoders: WSJT-X's jt9 (FT8 / FT4), wsprd (WSPR) and JTTY receiver (rjtty's receive context), built to
// WebAssembly (GPL-3.0-or-later), from the wsprd release (the receiver project's), each checked against its SHA-256
// and unpacked into public/ft/, public/wspr/ and public/jtty/; and the
// CW neural network's reader (WebAssembly) and its model, from the receiver project's tree at a pinned commit (its static/v2/cwnn/,
// from its skimmer), each file checked, into public/cwnn/; and, from the same tree (its static/v2/whisper/), the
// speech recogniser, whisper.cpp in the receiver project's session, into public/whisper/, with our build of it on several threads
// (web/whisper/) beside it; and the RADE and JS8 receivers, ours (web/rade/, web/js8/), into public/rade/ and public/js8/. All git-ignored; the build carries them into dist/, and the server's binary carries dist/:
// nothing is fetched from elsewhere when it runs. Run before a build (npm's prebuild does); does nothing for what's
// already there at its pinned version.
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, copyFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const VERSION = 'v2026.12.18';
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
  {
    name: 'JTTY decoder',
    tgz: 'jtty-wasm.tgz',
    sha256: 'f5a787208117fd1d276270fbe9d146b9babcc8c11623ead96cee3f8273374123',
    dir: 'jtty',
    files: ['jtty.mjs', 'jtty.wasm', 'LICENSE'],
  },
];

/** Single files, each with its SHA-256: the CW reader, and the speech recogniser. */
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
  licence: 'cw-nn.LICENSE',
};

/** The speech recogniser (Whisper; its models aren't here: the server downloads them on first use, whisper.rs). Its
 * version in the page is engine/transcribe/wasm.ts's MODULE_VERSION: the start of the .wasm's SHA-256. */
const WHISPER = {
  name: 'Speech recogniser',
  commit: '5c56fbae79f8d1068b6af178a688cbadfc019b24',
  base: 'https://raw.githubusercontent.com/madpsy/ka9q_ubersdr/{commit}/static/v2/whisper/',
  dir: 'whisper',
  files: {
    'whisper-stt.js': '64153bc81d535f0aef174912633c16fd9695f033d4f7255417bbd9942f6f4241',
    'whisper-stt.wasm': '99a4bd8ae34e948b3c1e6eb8ebe11d38d7818690e8fcdee9a342991797967b82',
  },
  licence: 'whisper.LICENSE',
  /** Ours, kept in web/whisper/ (its build.sh made them; wasm.ts's MT_VERSION is the .wasm's). */
  own: {
    'whisper-stt-mt.js': '3d4ca2d518bd3aed75b1f6c7e5846adf9f6d94e9be56af5bb3b210d04ce59fc9',
    'whisper-stt-mt.wasm': '7f5a82368ceb8a53335fcfbd6becd5221528294f15d87ec5f4707eed584111a1',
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

for (const set of [CW, WHISPER]) {
  const out = join(pub, set.dir);
  const sha = (b) => createHash('sha256').update(b).digest('hex');
  const have = (f) => existsSync(join(out, f)) && sha(readFileSync(join(out, f))) === set.files[f];
  const want = Object.keys(set.files).filter((f) => !have(f));
  if (want.length) {
    mkdirSync(out, { recursive: true });
    for (const f of want) {
      const url = set.base.replace('{commit}', set.commit) + f;
      const res = await fetch(url);
      if (!res.ok) throw new Error(`${url}: ${res.status}`);
      const b = Buffer.from(await res.arrayBuffer());
      if (sha(b) !== set.files[f]) throw new Error(`${f}: SHA-256 ${sha(b)}, expected ${set.files[f]}`);
      writeFileSync(join(out, f), b);
    }
    writeFileSync(join(out, 'VERSION'), `${set.commit}\n`);
    console.log(`${set.name} (${want.join(', ')}) in public/${set.dir}/`);
  }
  for (const [f, sum] of Object.entries(set.own ?? {})) {
    const from = join(dirname(fileURLToPath(import.meta.url)), '..', set.dir, f);
    if (sha(readFileSync(from)) !== sum) throw new Error(`${f} isn't the one pinned here (web/${set.dir}/build.sh)`);
    copyFileSync(from, join(out, f));
  }
  // (the licence, MIT, kept here: the receiver project's tree doesn't carry it beside the files)
  copyFileSync(join(dirname(fileURLToPath(import.meta.url)), set.licence), join(out, 'LICENSE'));
}

// The RADE receivers, V1's and V2's, and the JS8 one: ours, kept in web/rade/ and web/js8/ (their build.sh made them),
// with their licences.
for (const [dir, files] of Object.entries({
  rade: {
    'rade.mjs': '1c3c067022d332c8f877aa1d729768f6b571f9553b75676b75344c2753b4b6c1',
    'rade.wasm': '962290d44c4521d548c7336b7d122aa603a52230b0edb3481342f77e5a33ec06',
    'rade2.mjs': '29b145fff23eddd2a2f98d9b0e92f09158d0577d8dca71b3547feb74d5f78076',
    'rade2.wasm': '22a5207720db5c25f4e0470488780d3e7113fb5c74439f3158ef4fac8261a35c',
  },
  js8: {
    'js8.mjs': '914a3164d040924cabed7d732368ef66f8cbd9ebcb9583c9cd790b573f8faadf',
    'js8.wasm': '781f467d889633711f8bd5ff4d363dd3a143ed5d2584311fd08bd66b73825dbe',
  },
})) {
  const sha = (b) => createHash('sha256').update(b).digest('hex');
  const from = join(dirname(fileURLToPath(import.meta.url)), '..', dir);
  const out = join(pub, dir);
  mkdirSync(out, { recursive: true });
  for (const [f, sum] of Object.entries(files)) {
    if (sha(readFileSync(join(from, f))) !== sum) throw new Error(`${f} isn't the one pinned here (web/${dir}/build.sh)`);
    copyFileSync(join(from, f), join(out, f));
  }
  copyFileSync(join(from, 'LICENSE'), join(out, 'LICENSE'));
}

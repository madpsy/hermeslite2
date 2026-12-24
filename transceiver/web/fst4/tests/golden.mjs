// golden.json, which src/engine/decoders/fst4wasm.test.ts holds the decoders to: what WSJT-X's own jt9 makes of the
// cases in it. The cases are written there by hand, and each message's tones (the encoder's, crates/fst4, which are
// WSJT-X's); this makes the files, and reads what jt9 wrote:
//
//   node golden.mjs make DIR     the WAV files, and run.sh: jt9 (WSJT-X 567ad29ce's, on the PATH) on each
//                                (its "b": no call)
//   node golden.mjs read DIR     golden.json's `jt9` lines from the fst4_decodes.dat files it left
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { audio } from './audio.mjs';

const [, , what, dir] = process.argv;
const at = new URL('golden.json', import.meta.url);
const golden = JSON.parse(readFileSync(at, 'utf8'));

if (what === 'make') {
  const run = [];
  golden.sets.forEach((s, i) => {
    const d = join(dir, String(i));
    mkdirSync(d, { recursive: true });
    s.periods.forEach((p, k) => {
      const x = audio({ period: s.period, seed: p.seed, signals: p.signals.map((g) => ({ ...g, tones: golden.tones[g.text] })) });
      p.sha256 = createHash('sha256').update(new Uint8Array(x.buffer)).digest('hex');
      const h = Buffer.alloc(44);
      h.write('RIFF', 0), h.writeUInt32LE(36 + x.length * 2, 4), h.write('WAVEfmt ', 8), h.writeUInt32LE(16, 16), h.writeUInt16LE(1, 20), h.writeUInt16LE(1, 22);
      h.writeUInt32LE(12000, 24), h.writeUInt32LE(24000, 28), h.writeUInt16LE(2, 32), h.writeUInt16LE(16, 34), h.write('data', 36), h.writeUInt32LE(x.length * 2, 40);
      writeFileSync(join(d, `00000${k}.wav`), Buffer.concat([h, Buffer.from(x.buffer)]));
    });
    const mode = s.kind === 'fst4w' ? `-W -f ${s.rx} -F ${s.tol} -L ${s.rx - s.tol} -H ${s.rx + s.tol}` : `-7 -f ${s.rx} -F 20 -L ${s.lo} -H ${s.hi} -Q ${s.progress}`;
    run.push(`(cd ${i} && rm -f fst4_decodes.dat && touch decdata && jt9 -p ${s.period} ${mode} -X 768 -d ${s.depth} -a . -t . -c ${s.mine || 'b'} -x ${s.theirs || 'b'} *.wav)`);
  });
  writeFileSync(join(dir, 'run.sh'), `cd "$(dirname "$0")"\n${run.join('\n')}\n`);
} else if (what === 'read') {
  golden.sets.forEach((s, i) => {
    let dat = '';
    try {
      dat = readFileSync(join(dir, String(i), 'fst4_decodes.dat'), 'utf8');
    } catch {
      /* (nothing decoded) */
    }
    // (the time, WSJT-X's figures, the Doppler spread it wasn't asked for, the message)
    s.periods.forEach((p, k) => (p.jt9 = dat.split('\n').filter((l) => l.startsWith(`00000${k}`)).map((l) => l.trimEnd().slice(6))));
  });
} else process.exit(2);
writeFileSync(at, `${JSON.stringify(golden, null, 1).replace(/\n {5,}/g, ' ')}\n`);

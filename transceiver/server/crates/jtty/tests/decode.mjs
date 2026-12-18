// The JTTY decoder (the page's jtty.wasm) over 12 kHz float samples: node decode.mjs <jtty.mjs> <samples.f32>
// [f0] [ftol]. Prints each message it ends with as JSON lines {freq, start, snr, state, text}.
import { readFileSync } from 'node:fs';

const [mjs, file, f0 = '1500', ftol = '20'] = process.argv.slice(2);
const { default: createJtty } = await import(mjs);
const M = await createJtty();
const b = readFileSync(file);
const x = new Float32Array(b.buffer, b.byteOffset, b.length / 4);
const d = new M.JttyDecoder({ nsps: 384, nfa: 200, nfb: 2800, f0: Number(f0), ftol: Number(ftol) });
const seen = new Map();
const take = (list) => {
  for (const m of list) seen.set(m.id, m);
};
for (let i = 0; i < x.length; i += 6000) take(d.push(x.subarray(i, Math.min(x.length, i + 6000))));
take(d.end());
d.delete();
for (const m of [...seen.values()].sort((a, b) => a.start - b.start)) {
  console.log(JSON.stringify({ freq: m.freq, start: m.start, snr: m.snr, state: m.state, text: m.text }));
}

// A minute of a made-up band, for the receiver's test (src/engine/decoders/js8wasm.test.ts): stations with
// invented callsigns at four speeds, in noise, 12 kHz. The frames are the server's encoder's (crates/js8).
// Every sample is worked out here, the same each time, so what the original decoder makes of it (golden.txt, from
// ../check.sh) can be compared with.
//   node band.mjs OUT.wav     to a file, for that

/** Each frame: its period's start (s), submode, how late it starts (s), lowest tone (Hz), dB in 2500 Hz, type bits,
 * characters. */
export const FRAMES = [
  // G4ABC to VK3ABC, with a checksum, at Normal: "MSG MEET ON 40M AT 1900Z"
  [0, 0, 0.1, 1140, -17, 1, 'VijAqwgN+Ca0'],
  [15, 0, 0.1, 1140, -17, 0, '-X9bt2dQGTWV'],
  [30, 0, 0.1, 1140, -17, 2, 'xb5AjSYkoF++'],
  // F/G4ABC to DL1ABC, at Fast, a period of it lost: "STATUS IN THE SHACK TILL 20Z"
  [0, 1, 0.3, 860, -14.5, 1, '9-QiyH4tu++u'],
  [10, 1, 0.3, 860, -14.5, 0, 'HhC3gwiLO+K8'],
  [30, 1, 0.3, 860, -14.5, 6, 'k2Mf++++++++'],
  // F/G4ABC to W9XYZ, at JS8 40 (Turbo), twice: "SNR -07"
  [6, 2, 0.3, 1700, -11, 1, '9-QiyH4tuiD0'],
  [12, 2, 0.3, 1700, -11, 2, 'J+8PChtXO+cG'],
  [42, 2, 0.3, 1700, -11, 1, '9-QiyH4tuiD0'],
  [48, 2, 0.3, 1700, -11, 2, 'J+8PChtXO+cG'],
  // W9XYZ's heartbeat, at Slow; and G4ABC over it, stronger: "K1ABC SNR?"
  [0, 4, 0.2, 2122, -16, 3, '3+8PChtXO++u'],
  [0, 4, -0.1, 2106, 0, 3, 'VijAq-uOHm00'],
  // and at Normal, 21 dB apart and all but on the same frequency: K1ABC's "NO" to VK3ABC, G4ABC's "RR" to K1ABC
  [30, 0, 0.0, 500, 6, 3, 'Vk64SQgN+De0'],
  [30, 0, 0.3, 504, -15, 3, 'VijAq-uOHnK0'],
];

export const HZ = 12_000;
const NOISE = 600;
const NSPS = { 0: 1920, 1: 1200, 2: 600, 4: 3840 };
const START = { 0: 0.5, 1: 0.2, 2: 0.1, 4: 0.5 };

/** The minute, as the server's audio is (±32767). `tones(submode, kind, frame)`: a frame's 79. */
export function band(tones) {
  const x = new Float64Array(60 * HZ);
  for (const [at0, submode, late, hz, db, kind, frame] of FRAMES) {
    const t = tones(submode, kind, frame);
    const n = NSPS[submode];
    const level = Math.sqrt((2 * 10 ** (db / 10) * NOISE * NOISE * 2500) / (HZ / 2));
    const start = Math.round((at0 + START[submode] + late) * HZ);
    let ph = 0;
    for (let i = 0; i < 79 * n; i++) {
      const at = start + i;
      if (at < 0 || at >= x.length) continue;
      ph += (2 * Math.PI * (hz + (t[Math.floor(i / n)] * HZ) / n)) / HZ;
      x[at] += level * Math.sin(ph);
    }
  }
  // (noise: xorshift, Box and Muller's)
  let s = 0x2545f491;
  const r = () => {
    s ^= s << 13;
    s ^= s >>> 17;
    s ^= s << 5;
    return (s >>> 0) / 4294967296;
  };
  return Int16Array.from(x, (v) => Math.max(-32768, Math.min(32767, Math.round(v + NOISE * Math.sqrt(-2 * Math.log(1 - r())) * Math.cos(2 * Math.PI * r())))));
}

// (run by itself: the WAV)
if (typeof process !== 'undefined' && process.argv[1]?.endsWith('band.mjs') && process.argv[2]) {
  const { writeFileSync } = await import('node:fs');
  const m = await (await import('../js8.mjs')).default();
  const x = band((submode, kind, frame) => m.HEAPU8.slice(...((p) => [p, p + 79])(m.ccall('hl2js8_encode', 'number', ['number', 'number', 'string'], [submode, kind, frame]))));
  const h = Buffer.alloc(44);
  h.write('RIFF', 0), h.writeUInt32LE(36 + x.length * 2, 4), h.write('WAVEfmt ', 8), h.writeUInt32LE(16, 16), h.writeUInt16LE(1, 20), h.writeUInt16LE(1, 22);
  h.writeUInt32LE(HZ, 24), h.writeUInt32LE(HZ * 2, 28), h.writeUInt16LE(2, 32), h.writeUInt16LE(16, 34), h.write('data', 36), h.writeUInt32LE(x.length * 2, 40);
  writeFileSync(process.argv[2], Buffer.concat([h, Buffer.from(x.buffer)]));
}

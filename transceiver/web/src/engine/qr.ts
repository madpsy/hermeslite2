// A QR code (ISO/IEC 18004) of a short text, as its squares: bytes, error correction M (it's read with an eighth of it
// unreadable), versions 1 to 10 (up to 213 bytes: an address with a code in it is some 60 to 100).

/** Per version, level M: error-correction codewords a block, then its blocks as [count, data codewords each]. */
const M: [ec: number, blocks: [n: number, data: number][]][] = [
  [10, [[1, 16]]],
  [16, [[1, 28]]],
  [26, [[1, 44]]],
  [18, [[2, 32]]],
  [24, [[2, 43]]],
  [16, [[4, 27]]],
  [18, [[4, 31]]],
  [22, [[2, 38], [2, 39]]],
  [22, [[3, 36], [2, 37]]],
  [26, [[4, 43], [1, 44]]],
];
/** Where the alignment patterns' middles are, along each side. */
const ALIGN = [[], [6, 18], [6, 22], [6, 26], [6, 30], [6, 34], [6, 22, 38], [6, 24, 42], [6, 26, 46], [6, 28, 50]];

// GF(256), modulo x^8 + x^4 + x^3 + x^2 + 1.
const EXP = new Uint8Array(512);
const LOG = new Uint8Array(256);
for (let i = 0, x = 1; i < 255; i++) {
  EXP[i] = EXP[i + 255] = x;
  LOG[x] = i;
  x = (x << 1) ^ (x & 0x80 ? 0x11d : 0);
}

/** `n` error-correction codewords for `data` (Reed-Solomon: the remainder by the generator polynomial). */
export function correction(data: readonly number[], n: number): number[] {
  let g = [1];
  for (let i = 0; i < n; i++) {
    const next = new Array<number>(g.length + 1).fill(0);
    g.forEach((c, k) => {
      next[k]! ^= c;
      if (c) next[k + 1]! ^= EXP[LOG[c]! + i]!;
    });
    g = next;
  }
  const r = [...data, ...new Array<number>(n).fill(0)];
  for (let i = 0; i < data.length; i++) {
    const c = r[i]!;
    if (c) for (let k = 0; k <= n; k++) if (g[k]) r[i + k]! ^= EXP[LOG[g[k]!]! + LOG[c]!]!;
  }
  return r.slice(data.length);
}

/** `value`, its `bits` bits, and the remainder by `poly` after them (BCH: the format's and version's own check). */
function bch(value: number, poly: number): number {
  const top = 31 - Math.clz32(poly);
  let r = value << top;
  for (let b = 31 - Math.clz32(r || 1); b >= top; b = 31 - Math.clz32(r || 1)) r ^= poly << (b - top);
  return (value << top) | r;
}

const MASKS: ((r: number, c: number) => boolean)[] = [
  (r, c) => (r + c) % 2 === 0,
  (r) => r % 2 === 0,
  (_, c) => c % 3 === 0,
  (r, c) => (r + c) % 3 === 0,
  (r, c) => ((r >> 1) + Math.floor(c / 3)) % 2 === 0,
  (r, c) => ((r * c) % 2) + ((r * c) % 3) === 0,
  (r, c) => (((r * c) % 2) + ((r * c) % 3)) % 2 === 0,
  (r, c) => (((r + c) % 2) + ((r * c) % 3)) % 2 === 0,
];

/** How hard a symbol is to read (the standard's four rules): the mask with the least is used. */
function penalty(q: boolean[][]): number {
  const n = q.length;
  let sum = 0;
  const line = (at: (i: number) => boolean) => {
    let run = 1;
    for (let i = 1; i <= n; i++) {
      if (i < n && at(i) === at(i - 1)) run++;
      else {
        if (run >= 5) sum += run - 2;
        run = 1;
      }
    }
    // (dark 1:1:3:1:1, like a corner's, with four light on either side)
    for (let i = 0; i + 11 <= n; i++) {
      let w = 0;
      for (let k = 0; k < 11; k++) w = (w << 1) | (at(i + k) ? 1 : 0);
      if (w === 0b10111010000 || w === 0b00001011101) sum += 40;
    }
  };
  for (let i = 0; i < n; i++) {
    line((k) => q[i]![k]!);
    line((k) => q[k]![i]!);
  }
  let dark = 0;
  for (let r = 0; r < n; r++)
    for (let c = 0; c < n; c++) {
      if (q[r]![c]) dark++;
      if (r && c && q[r]![c] === q[r - 1]![c] && q[r]![c] === q[r]![c - 1] && q[r]![c] === q[r - 1]![c - 1]) sum += 3;
    }
  return sum + 10 * Math.floor(Math.abs((dark * 20) / (n * n) - 10));
}

/** The squares (true: dark), row by row, without the light margin; null: too long. `mask`: one of the 8, else the best. */
export function qr(text: string, mask?: number): boolean[][] | null {
  const bytes = [...new TextEncoder().encode(text)];
  const room = (v: number) => M[v - 1]![1].reduce((s, [n, d]) => s + n * d, 0);
  let v = 1;
  // (its kind, 4 bits, and length, 8 or from version 10 on 16)
  while (v <= M.length && 4 + (v < 10 ? 8 : 16) + 8 * bytes.length > 8 * room(v)) v++;
  if (v > M.length) return null;

  // The codewords: the text, an end, and padding; in blocks, each with its correction; then taken in turn.
  const bits: number[] = [];
  const put = (x: number, n: number) => {
    for (let i = n - 1; i >= 0; i--) bits.push((x >> i) & 1);
  };
  put(0b0100, 4);
  put(bytes.length, v < 10 ? 8 : 16);
  for (const b of bytes) put(b, 8);
  put(0, Math.min(4, 8 * room(v) - bits.length));
  while (bits.length % 8) bits.push(0);
  const words: number[] = [];
  for (let i = 0; i < bits.length; i += 8) words.push(bits.slice(i, i + 8).reduce((s, b) => 2 * s + b, 0));
  for (let pad = 0xec; words.length < room(v); pad ^= 0xec ^ 0x11) words.push(pad);
  const [ec, sizes] = M[v - 1]!;
  const blocks = sizes.flatMap(([n, d]) => Array.from({ length: n }, () => words.splice(0, d)));
  const checks = blocks.map((b) => correction(b, ec));
  const inTurn = (l: number[][]) => Array.from({ length: Math.max(...l.map((b) => b.length)) }, (_, i) => l.flatMap((b) => (i < b.length ? [b[i]!] : []))).flat();
  const all = [...inTurn(blocks), ...inTurn(checks)];

  // The fixed parts.
  const n = 17 + 4 * v;
  const q = Array.from({ length: n }, () => new Array<boolean>(n).fill(false));
  const fixed = Array.from({ length: n }, () => new Array<boolean>(n).fill(false));
  const set = (r: number, c: number, on: boolean) => {
    if (r < 0 || c < 0 || r >= n || c >= n) return;
    q[r]![c] = on;
    fixed[r]![c] = true;
  };
  for (let i = 0; i < n; i++) {
    set(6, i, i % 2 === 0);
    set(i, 6, i % 2 === 0);
  }
  const square = (r: number, c: number, half: number, on: (d: number) => boolean) => {
    for (let y = -half; y <= half; y++) for (let x = -half; x <= half; x++) set(r + y, c + x, on(Math.max(Math.abs(x), Math.abs(y))));
  };
  for (const [r, c] of [[3, 3], [3, n - 4], [n - 4, 3]] as const) square(r, c, 4, (d) => d !== 2 && d !== 4);
  const at = ALIGN[v - 1]!;
  const last = at.length - 1;
  at.forEach((r, i) => at.forEach((c, k) => (i === 0 && (k === 0 || k === last)) || (i === last && k === 0) || square(r, c, 2, (d) => d !== 1)));
  if (v >= 7) {
    const w = bch(v, 0x1f25);
    for (let i = 0; i < 18; i++) {
      const on = ((w >> i) & 1) === 1;
      set(Math.floor(i / 3), n - 11 + (i % 3), on);
      set(n - 11 + (i % 3), Math.floor(i / 3), on);
    }
  }
  /** The level (M: 00) and mask, twice. */
  const format = (m: number) => {
    const w = bch(m, 0x537) ^ 0x5412;
    const on = (i: number) => ((w >> i) & 1) === 1;
    for (let i = 0; i < 6; i++) set(i, 8, on(i));
    set(7, 8, on(6));
    set(8, 8, on(7));
    set(8, 7, on(8));
    for (let i = 9; i < 15; i++) set(8, 14 - i, on(i));
    for (let i = 0; i < 8; i++) set(8, n - 1 - i, on(i));
    for (let i = 8; i < 15; i++) set(n - 15 + i, 8, on(i));
    set(n - 8, 8, true);
  };
  format(0);

  // The codewords, up and down in pairs of columns from the right, round the fixed parts.
  let i = 0;
  let up = true;
  for (let right = n - 1; right > 0; right -= 2) {
    if (right === 6) right = 5;
    for (let k = 0; k < n; k++) {
      const r = up ? n - 1 - k : k;
      for (const c of [right, right - 1]) {
        if (fixed[r]![c]) continue;
        q[r]![c] = i < 8 * all.length && ((all[i >> 3]! >> (7 - (i & 7))) & 1) === 1;
        i++;
      }
    }
    up = !up;
  }

  const flip = (m: number) => q.forEach((row, r) => row.forEach((_, c) => !fixed[r]![c] && MASKS[m]!(r, c) && (row[c] = !row[c])));
  let best = mask ?? 0;
  if (mask === undefined) {
    let least = Infinity;
    for (let m = 0; m < 8; m++) {
      flip(m);
      format(m);
      const p = penalty(q);
      if (p < least) [least, best] = [p, m];
      flip(m);
    }
  }
  flip(best);
  format(best);
  return q;
}

/** The dark squares as an SVG path, a unit each, `margin` from the edge (4: the least a reader is promised). */
export function qrPath(q: boolean[][], margin = 4): string {
  let d = '';
  q.forEach((row, r) => {
    for (let c = 0; c < row.length; c++) {
      if (!row[c]) continue;
      const from = c;
      while (row[c + 1]) c++;
      d += `M${from + margin} ${r + margin}h${c + 1 - from}v1h${from - c - 1}z`;
    }
  });
  return d;
}

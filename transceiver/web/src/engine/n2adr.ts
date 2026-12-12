// The N2ADR filter board's filters, from its schematic's part values (Hermes-Lite2 hardware/companions/n2adr): each
// a 5th-order ladder between 50 Ω ends, its response worked out with ideal parts (the relays and the parts'
// losses left out: a few tenths of a dB in the pass band). The receive high-pass (pin 7) and the six low-passes
// (pins 1–6).

type Part = { shunt: boolean; z: (w: number) => [number, number] };

const p = 1e-12;
const n = 1e-9;
const u = 1e-6;

// Impedances as [re, im].
const cap = (c: number) => (w: number): [number, number] => [0, -1 / (w * c)];
const ind = (l: number) => (w: number): [number, number] => [0, w * l];
/** An inductor with a capacitor across it (the elliptic sections' series arms). */
const tank = (l: number, c: number) => (w: number): [number, number] => {
  // 1 / (1/(jwL) + jwC) = j / (1/(wL) - wC)
  const d = 1 / (w * l) - w * c;
  return [0, 1 / d];
};

const series = (z: Part['z']): Part => ({ shunt: false, z });
const shunt = (z: Part['z']): Part => ({ shunt: true, z });

/** The high-pass: series capacitors, shunt inductors. */
const HPF: Part[] = [series(cap(1500 * p)), shunt(ind(1.8 * u)), series(cap(680 * p)), shunt(ind(1.8 * u)), series(cap(1500 * p))];

/** The low-passes by pin: shunt capacitors, series inductors (60/40 and 30/20 elliptic). */
const LPF: Record<number, Part[]> = {
  0x01: [shunt(cap(1800 * p)), series(ind(3.9 * u)), shunt(cap(3300 * p)), series(ind(3.9 * u)), shunt(cap(1800 * p))],
  0x02: [shunt(cap(1000 * p)), series(ind(1.8 * u)), shunt(cap(1800 * p)), series(ind(1.8 * u)), shunt(cap(1000 * p))],
  0x04: [shunt(cap(270 * p)), series(tank(1000 * n, 100 * p)), shunt(cap(560 * p)), series(tank(680 * n, 270 * p)), shunt(cap(220 * p))],
  0x08: [shunt(cap(150 * p)), series(tank(560 * n, 39 * p)), shunt(cap(270 * p)), series(tank(270 * n, 220 * p)), shunt(cap(68 * p))],
  0x10: [shunt(cap(180 * p)), series(ind(390 * n)), shunt(cap(330 * p)), series(ind(390 * n)), shunt(cap(180 * p))],
  0x20: [shunt(cap(150 * p)), series(ind(220 * n)), shunt(cap(330 * p)), series(ind(220 * n)), shunt(cap(150 * p))],
};

type C = [number, number];
const add = (a: C, b: C): C => [a[0] + b[0], a[1] + b[1]];
const mul = (a: C, b: C): C => [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]];
const inv = (a: C): C => {
  const d = a[0] * a[0] + a[1] * a[1];
  return [a[0] / d, -a[1] / d];
};

/** One ladder's gain at `hz`, dB (its ABCD matrix between 50 Ω ends: S21 = 2 / (A + B/R + C·R + D)). */
function ladderDb(parts: Part[], hz: number): number {
  const w = 2 * Math.PI * hz;
  let A: C = [1, 0];
  let B: C = [0, 0];
  let Cc: C = [0, 0];
  let D: C = [1, 0];
  for (const e of parts) {
    const z = e.z(w);
    if (e.shunt) {
      // × [[1, 0], [1/z, 1]]
      const y = inv(z);
      A = add(A, mul(B, y));
      Cc = add(Cc, mul(D, y));
    } else {
      // × [[1, z], [0, 1]]
      B = add(B, mul(A, z));
      D = add(D, mul(Cc, z));
    }
  }
  const R = 50;
  const den = add(add(A, [B[0] / R, B[1] / R]), add([Cc[0] * R, Cc[1] * R], D));
  const s21 = mul([2, 0], inv(den));
  return 20 * Math.log10(Math.hypot(s21[0], s21[1]));
}

/** A receive code's filters' gain at `hz`, dB (0: no filter in). */
export function gainDb(code: number, hz: number): number {
  let g = 0;
  if (code & 0x40) g += ladderDb(HPF, hz);
  for (const [pin, parts] of Object.entries(LPF)) if (code & Number(pin)) g += ladderDb(parts, hz);
  return g;
}

/** Where a filter's response first falls 3 dB from its pass band (high-pass: from above; low-pass: from below), Hz. */
export function cornerHz(code: number): number {
  const lowPass = !(code & 0x40);
  let lo = 0.3e6;
  let hi = 100e6;
  for (let i = 0; i < 60; i++) {
    const m = Math.sqrt(lo * hi);
    const down = gainDb(code, m) < -3;
    if (lowPass === down) hi = m;
    else lo = m;
  }
  return (lo + hi) / 2;
}

/** The filters' gain over a range: the least and the most they pass, dB. */
export function gainOver(code: number, lo: number, hi: number): { min: number; max: number } {
  let min = Infinity;
  let max = -Infinity;
  for (let i = 0; i <= 20; i++) {
    const g = gainDb(code, lo + ((hi - lo) * i) / 20);
    min = Math.min(min, g);
    max = Math.max(max, g);
  }
  return { min, max };
}

/** Within this of nothing, the filters pass a band whole, dB. */
export const WHOLE_DB = 1;

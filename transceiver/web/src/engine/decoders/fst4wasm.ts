// The FST4 and FST4W decoders (web/fst4/, WSJT-X's in C++, built to WebAssembly; GPL-3.0-or-later) as a class: one for
// each decoder in use, which carries what it has heard from period to period (hashed calls; FST4W's stations), as
// WSJT-X's does. Used by fst4worker.ts, and by the tests as it is.

export interface Fst4Module {
  HEAPF32: Float32Array;
  HEAPU8: Uint8Array;
  _fst4_new(): number;
  _fst4_free(h: number): void;
  _fst4_samples(h: number, n: number): number;
  _fst4_text(h: number, n: number): number;
  _fst4_out(h: number): number;
  _fst4_decode(h: number, period: number, depth: number, lo: number, hi: number, rx: number, progress: number): number;
  _fst4w_decode(h: number, period: number, depth: number, rx: number, tol: number): number;
  _fst4w_save(h: number): number;
  _fst4w_load(h: number): number;
}

/** A period to decode. */
export type Fst4Ask = {
  /** s. */
  period: number;
  /** 1–3. */
  depth: number;
  /** The frequency looked at first, Hz (FST4W: the middle of what's searched). */
  rx: number;
  /** This station's call ('': none). */
  mine: string;
} & (
  | {
      kind: 'fst4';
      /** The lowest tones looked for, Hz. */
      lo: number;
      hi: number;
      /** How far the QSO has got, 0 (calling CQ) to 5 (73), and the other station's call: what's tried a priori. */
      progress: number;
      theirs: string;
    }
  | { kind: 'fst4w'; /** Hz either side of `rx`, 100 at most. */ tol: number }
);

export interface Fst4Raw {
  snr: number;
  /** s, from the signal's nominal start. */
  dt: number;
  /** The lowest tone, Hz above the dial. */
  freq: number;
  /** The a priori knowledge it took (WSJT-X's a1 to a6), 0 for none. */
  ap: number;
  message: string;
  /** WSJT-X's own figures for the decode (the tests'). */
  figures: string;
}

export class Fst4Decoder {
  private h: number;
  constructor(private readonly m: Fst4Module) {
    this.h = m._fst4_new();
  }

  private text(s: string): void {
    const b = new TextEncoder().encode(s);
    const at = this.m._fst4_text(this.h, b.length);
    this.m.HEAPU8.set(b, at);
  }

  private out(n: number): string {
    const at = this.m._fst4_out(this.h);
    return new TextDecoder().decode(this.m.HEAPU8.slice(at, at + n));
  }

  /** `samples`: the period's, from its start (12 kHz, full scale 1; what's missing at its end is silence). */
  decode(samples: Float32Array, o: Fst4Ask): Fst4Raw[] {
    const at = this.m._fst4_samples(this.h, samples.length);
    this.m.HEAPF32.set(samples, at / 4);
    this.text(o.kind === 'fst4' ? `${o.mine}\n${o.theirs}` : o.mine);
    const n =
      o.kind === 'fst4'
        ? this.m._fst4_decode(this.h, o.period, o.depth, o.lo, o.hi, o.rx, o.progress)
        : this.m._fst4w_decode(this.h, o.period, o.depth, o.rx, o.tol);
    return this.out(n)
      .split('\n')
      .filter(Boolean)
      .map((l) => {
        const f = l.split('|');
        return { snr: Number(f[0]), dt: Number(f[1]), freq: Number(f[2]), ap: Number(f[3]), message: f[4]!, figures: f[5]! };
      });
  }

  /** What FST4W's decoder has heard, for another one to go on from. */
  save(): string {
    return this.out(this.m._fst4w_save(this.h));
  }

  load(s: string): boolean {
    this.text(s);
    return this.m._fst4w_load(this.h) === 1;
  }

  free(): void {
    if (this.h) this.m._fst4_free(this.h);
    this.h = 0;
  }
}

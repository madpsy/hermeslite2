// The SuperFox decoder's module (public/sfox/sfox.wasm: the server tree's sfox crate, built by scripts/build-sfox.mjs;
// its C ABI in the crate's src/abi.rs), as the worker uses it: a decoder is a handle that remembers the calls it has
// heard, for the hashes that stand for them.

interface Exports {
  memory: WebAssembly.Memory;
  sfox_new(): number;
  sfox_free(h: number): void;
  sfox_input(h: number, n: number): number;
  sfox_call(h: number, n: number): number;
  sfox_learn(h: number): void;
  sfox_decode(h: number, tolerance: number): number;
  sfox_text(h: number): number;
  sfox_numbers(h: number): number;
}

/** What a period's SuperFox said. */
export interface Frame {
  /** Its call; "<...>" when only a hash of it is known. */
  fox: string;
  /** cq, to a hound (its report, or RR73), or a line of free text. */
  messages: { kind: 'cq' | 'hound' | 'text'; text: string }[];
  snr: number;
  /** Where its nominal 750 Hz was, Hz. */
  freq: number;
  dt: number;
  /** Its digital signature, as sent (0: none). Not checked: only WSJT-X's own service can say whether it's right. */
  signature: number;
}

/** How far the Fox may be from 750 Hz (WSJT-X's own F Tol for it). */
export const TOLERANCE_HZ = 50;
const KINDS = { C: 'cq', H: 'hound', T: 'text' } as const;

export class SfoxModule {
  private constructor(private readonly ex: Exports) {}

  static async load(bytes: ArrayBuffer): Promise<SfoxModule> {
    const w = await WebAssembly.instantiate(bytes, {});
    return new SfoxModule(w.instance.exports as unknown as Exports);
  }

  open(): number {
    return this.ex.sfox_new();
  }

  close(h: number): void {
    this.ex.sfox_free(h);
  }

  /** A period (12 kHz from its start), knowing `calls`; null: no SuperFox in it. */
  decode(h: number, x: Float32Array, calls: string[]): Frame | null {
    const { ex } = this;
    for (const c of calls) {
      const b = new TextEncoder().encode(c);
      // (the buffer taken before the memory's looked at: it may have grown)
      const at = ex.sfox_call(h, b.length);
      new Uint8Array(ex.memory.buffer, at, b.length).set(b);
      ex.sfox_learn(h);
    }
    const at = ex.sfox_input(h, x.length);
    new Float32Array(ex.memory.buffer, at, x.length).set(x);
    if (!ex.sfox_decode(h, TOLERANCE_HZ)) return null;
    const [snr, freq, dt, signature, length] = new Float64Array(ex.memory.buffer, ex.sfox_numbers(h), 5);
    const [fox, ...lines] = new TextDecoder().decode(new Uint8Array(ex.memory.buffer, ex.sfox_text(h), length!)).split('\n');
    return {
      fox: fox!,
      messages: lines.map((l) => ({ kind: KINDS[l[0] as keyof typeof KINDS], text: l.slice(2) })),
      snr: Math.round(snr!),
      freq: Math.round(freq!),
      dt: dt!,
      signature: signature!,
    };
  }

  /** The module's memory, bytes. */
  get memory(): number {
    return this.ex.memory.buffer.byteLength;
  }
}

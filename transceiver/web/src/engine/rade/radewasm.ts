// The RADE receivers (web/rade: the pinned rade_c's receivers and speech decoder, FreeDV's callsign decoding, built
// to WebAssembly; public/rade/ in the page): V1's module rade.mjs, V2's rade2.mjs, the same functions. 8 kHz samples
// of the receiver's audio in, speech out, decoded as FreeDV's programs decode it: at 48 kHz, its top octave made by
// Opus's bandwidth extension as FreeDV does, or with that off, the decoder's own 16 kHz.

/** What rade.mjs's factory resolves to: hl2rade_rx.c's functions and the module's memory. */
export interface RadeModule {
  HEAPF32: Float32Array;
  UTF8ToString(ptr: number): string;
  _hl2rade_rx_open(): number;
  _hl2rade_rx_close(rx: number): void;
  _hl2rade_rx_in(rx: number): number;
  _hl2rade_rx_out(rx: number): number;
  _hl2rade_rx_in_max(): number;
  _hl2rade_rx_nin(rx: number): number;
  _hl2rade_rx_process(rx: number, n: number): number;
  _hl2rade_rx_sync(rx: number): number;
  _hl2rade_rx_snr(rx: number): number;
  _hl2rade_rx_freq_offset(rx: number): number;
  _hl2rade_rx_eoos(rx: number): number;
  _hl2rade_rx_calls(rx: number): number;
  _hl2rade_rx_callsign(rx: number): number;
  _hl2rade_rx_reset(rx: number): void;
  _hl2rade_rx_set_bwe(rx: number, on: number): void;
  _hl2rade_rx_out_rate(rx: number): number;
  /** V2's module's alone. */
  _hl2rade_rx_mistune?(rx: number): number;
  _hl2rade_rx_clock_ppm?(rx: number): number;
}

/** Which RADE: V1's module or V2's (they don't receive each other). */
export type RadeVersion = 1 | 2;

/** A version's module file (its .wasm beside it). */
export function moduleFile(v: RadeVersion): string {
  return v === 2 ? 'rade2.mjs' : 'rade.mjs';
}

/** rade.mjs's default export. */
export type RadeFactory = (options: { locateFile?: (file: string) => string }) => Promise<RadeModule>;

/** Samples in a second, in. */
export const RADE_IN_RATE = 8000;

/** One receiver (one radio receiver's audio). close() frees it. */
export class RadeRx {
  private readonly rx: number;
  private readonly inMax: number;

  constructor(private readonly m: RadeModule) {
    this.rx = m._hl2rade_rx_open();
    if (!this.rx) throw new Error('RADE: no memory for a receiver');
    this.inMax = m._hl2rade_rx_in_max();
  }

  /** Samples (8 kHz, full scale 1) in: the speech they complete (at outRate, full scale 1), perhaps none. */
  process(samples: Float32Array): Float32Array {
    const parts: Float32Array[] = [];
    let total = 0;
    for (let at = 0; at < samples.length; at += this.inMax) {
      const chunk = samples.subarray(at, Math.min(samples.length, at + this.inMax));
      // (the module's memory can grow during a call: its views are read afresh each time)
      this.m.HEAPF32.set(chunk, this.m._hl2rade_rx_in(this.rx) >> 2);
      const n = this.m._hl2rade_rx_process(this.rx, chunk.length);
      if (n > 0) {
        const p = this.m._hl2rade_rx_out(this.rx) >> 2;
        parts.push(this.m.HEAPF32.slice(p, p + n));
        total += n;
      }
    }
    const [only] = parts;
    if (parts.length === 1 && only) return only;
    const out = new Float32Array(total);
    let o = 0;
    for (const p of parts) {
      out.set(p, o);
      o += p.length;
    }
    return out;
  }

  /** Samples the next modem frame needs, less those already in hand: feeding exactly this many decodes one. */
  get nin(): number {
    return this.m._hl2rade_rx_nin(this.rx);
  }
  /** Locked to a signal. */
  get sync(): boolean {
    return this.m._hl2rade_rx_sync(this.rx) !== 0;
  }
  /** Its SNR in 3 kHz (dB), while locked. */
  get snr(): number {
    return this.m._hl2rade_rx_snr(this.rx);
  }
  /** How far it is from where it should be (Hz; the dial is that much low), while locked. */
  get freqOffset(): number {
    return this.m._hl2rade_rx_freq_offset(this.rx);
  }
  /** V2: which way the signal is off by a carrier or more, which it can't follow (+1 too high: tune up, −1 too low:
   * tune down; 0 neither, not known, or V1). */
  get mistune(): number {
    return this.m._hl2rade_rx_mistune?.(this.rx) ?? 0;
  }
  /** V2: the transmitter's sample clock against ours, ppm (NaN in V1). */
  get clockPpm(): number {
    return this.m._hl2rade_rx_clock_ppm?.(this.rx) ?? NaN;
  }
  /** End-of-over frames seen so far. */
  get eoos(): number {
    return this.m._hl2rade_rx_eoos(this.rx);
  }
  /** Callsigns read so far (their check passed): V1's from end-of-over frames, V2's from the stream. */
  get calls(): number {
    return this.m._hl2rade_rx_calls(this.rx);
  }
  /** The last callsign read ('' none yet). */
  get callsign(): string {
    return this.m.UTF8ToString(this.m._hl2rade_rx_callsign(this.rx));
  }
  /** The speech's samples in a second: 48 kHz with the bandwidth extension, 16 kHz without. */
  get outRate(): number {
    return this.m._hl2rade_rx_out_rate(this.rx);
  }
  /** The bandwidth extension (on to begin with, as FreeDV has it): off spares its work on a slow device. */
  set bwe(on: boolean) {
    this.m._hl2rade_rx_set_bwe(this.rx, on ? 1 : 0);
  }

  /** Back to looking for a signal (the receiver was retuned). */
  reset(): void {
    this.m._hl2rade_rx_reset(this.rx);
  }

  close(): void {
    this.m._hl2rade_rx_close(this.rx);
  }
}

// The RADE V1 receiver (web/rade: the pinned rade_c's receiver and speech decoder, FreeDV's callsign decoding, built
// to WebAssembly; public/rade/ in the page): 8 kHz samples of the receiver's audio in, speech out, decoded as
// FreeDV's programs decode it: at 48 kHz, its top octave made by Opus's bandwidth extension as FreeDV does, or with
// that off, the decoder's own 16 kHz.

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
  /** End-of-over frames seen so far. */
  get eoos(): number {
    return this.m._hl2rade_rx_eoos(this.rx);
  }
  /** Callsigns read from them so far (their check passed). */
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

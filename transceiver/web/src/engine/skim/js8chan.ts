// The skimmer's JS8 decoder on one band: JS8Call's receiver (web/js8), as the decoder window has it (js8worker.ts),
// one module for the worker's bands and a receiver each. It decodes at each speed's own times as the audio goes by, so
// it's given a piece as if it were coming in.

import type { News } from '../js8';

export interface Js8Module {
  HEAP16: Int16Array;
  UTF8ToString(p: number): string;
  ccall(name: string, ret: string | null, types: string[], args: unknown[]): number;
  _hl2js8_prepare(set: number): number;
  _hl2js8_open(): number;
  _hl2js8_close(h: number): void;
  _hl2js8_listen(h: number, set: number): void;
  _hl2js8_in(h: number, n: number): number;
  _hl2js8_push(h: number, n: number, utc: number, dial: number): void;
  _hl2js8_take(h: number): number;
}

export interface Js8ChanOpts {
  /** The speeds listened to (js8.ts's setOf). */
  set: number;
  /** This station: what's addressed to it goes by them. */
  me: { call: string; grid: string };
}

/** 100 ms at a time. */
const STEP = 1200;

export class Js8Chan {
  private readonly h: number;
  private as = '';

  constructor(
    private readonly mod: Js8Module,
    private readonly dial: number,
  ) {
    this.h = mod._hl2js8_open();
  }

  /** The next piece of audio, its first sample at `utcMs`: what came of it. */
  decode(x: Float32Array, utcMs: number, opts: Js8ChanOpts): News {
    const { mod, h } = this;
    const as = JSON.stringify(opts);
    if (as !== this.as) {
      if (mod._hl2js8_prepare(opts.set) !== 0) throw new Error('not enough memory');
      mod._hl2js8_listen(h, opts.set);
      mod.ccall('hl2js8_station', null, ['number', 'string', 'string', 'string'], [h, opts.me.call, opts.me.grid, '']);
      this.as = as;
    }
    for (let i = 0; i < x.length; i += STEP) {
      const n = Math.min(STEP, x.length - i);
      const at = mod._hl2js8_in(h, n) >> 1;
      const to = mod.HEAP16;
      for (let k = 0; k < n; k++) to[at + k] = Math.max(-32768, Math.min(32767, Math.round(x[i + k]! * 32768)));
      mod._hl2js8_push(h, n, utcMs + i / 12, this.dial);
    }
    return JSON.parse(mod.UTF8ToString(mod._hl2js8_take(h))) as News;
  }

  close(): void {
    this.mod._hl2js8_close(this.h);
  }
}

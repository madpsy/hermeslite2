// FT8, FT4, FT2 and FST4 decodes kept in files on the server, as WSJT-X keeps them: ALL.TXT, split by month (the server writes it
// from the cycles the page hands it for spotting, reporting.ts, and from what it sends), and each period's audio as a
// WAV, which the page has and gives it here: cut from the audio the decoder hears, whole (the decoder's own stops at its
// decode point). Off until asked for (the setting is the session's, prefs.ts `ftFiles`,
// and the server reads it there).

import * as P from './prefs';
import { baseCallsign } from './ftseq';
import type { FtInstance } from './decoders/ft';
import { Cutter, type Period } from './decoders/periods';
import { PERIOD_MS, type FtMode } from './decoders/spec';

/** What the files are now, as the server says. */
export interface Files {
  dir: string;
  all: { name: string; bytes: number }[];
  wav: { files: number; bytes: number; limit: number; last: { path: string; bytes: number }[] };
  /** Why the last write failed ("": it didn't). */
  error: string;
}

/** A day of every period's audio on one receiver, bytes (12 kHz, 16 bits: the same in every mode). */
export const DAY_BYTES = 86_400 * 24_000;

/** The saved session's id (App.tsx says; null: none). */
let sessionId: () => string | null = () => null;
export function setSession(f: typeof sessionId): void {
  sessionId = f;
}

export const base = (): string | null => {
  const id = sessionId();
  return id === null ? null : `/api/sessions/${encodeURIComponent(id)}/ft-files`;
};

async function call(path: string, init?: RequestInit): Promise<Response> {
  const b = base();
  if (!b) throw new Error('no session');
  const r = await fetch(b + path, { cache: 'no-store', ...init });
  if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? `the server said ${r.status}`);
  return r;
}

export const status = async (): Promise<Files> => (await call('')).json() as Promise<Files>;
export const clearAudio = async (): Promise<Files> => (await call('/wav', { method: 'DELETE' })).json() as Promise<Files>;

/** 16-bit samples, little endian, as a WAV has them. */
export function pcm16(x: Float32Array): ArrayBuffer {
  const v = new DataView(new ArrayBuffer(x.length * 2));
  for (let i = 0; i < x.length; i++) v.setInt16(2 * i, Math.max(-32768, Math.min(32767, Math.round((x[i] || 0) * 32768))), true);
  return v.buffer;
}

/** The last failure to keep a period's audio ("": none), for the files' panel. */
export let failed = '';

async function send(p: Period, dialHz: number, mode: FtMode, dx: { call: string; grid: string }): Promise<void> {
  const q = new URLSearchParams({ period: String(p.startMs), mode: mode.toUpperCase(), dial: String(Math.round(dialHz)) });
  if (dx.call) q.set('dx', baseCallsign(dx.call));
  if (dx.grid) q.set('dxgrid', dx.grid);
  try {
    await call(`/wav?${q}`, { method: 'POST', headers: { 'content-type': 'application/octet-stream' }, body: pcm16(p.samples) });
    failed = '';
  } catch (e) {
    // (not again: the next period's coming)
    failed = String((e as Error)?.message ?? e);
  }
}

const besides = new WeakMap<object, (periodMs: number) => void>();

/** Another decoder on the same audio (a SuperFox's) read something in a period: it's one with a decode. */
export function heardBeside(inst: object | undefined, periodMs: number): void {
  if (inst) besides.get(inst)?.(periodMs);
}

/** A period with less of its audio than this isn't kept. */
const MIN_WHOLE = 0.9;

/** A decoder's periods kept as the setting says: every one, or those that gave a decode (known a little before the
 *  period's end, or after it when decoding is slow). `dial`: the receiver's, Hz (a period it moved in isn't kept: no
 *  longer one signal). `dx`: the station in hand, for the file's description. */
export function follow(inst: Pick<FtInstance, 'onAudio' | 'onDecodes' | 'mode' | 'get'>, dial: () => number, dx: () => { call: string; grid: string }): () => void {
  let cut: Cutter | null = null;
  let mode: FtMode = inst.mode;
  let dialHz = NaN;
  let waiting: { p: Period; dialHz: number; mode: FtMode } | null = null;
  /** Periods that gave a decode, the last few (FT2 tells of one more than once, and of two in turn). */
  const gave = new Set<number>();
  let beside = NaN;
  const whole = (p: Period) => {
    const { wav } = P.get('ftFiles');
    waiting = null;
    if (wav === 'all' || (wav === 'decodes' && (beside === p.startMs || gave.has(p.startMs)))) void send(p, dialHz, mode, dx());
    else if (wav === 'decodes') waiting = { p, dialHz, mode };
  };
  const heard = (n: number, periodMs: number) => {
    const w = waiting;
    if (w?.p.startMs !== periodMs || !n) return;
    waiting = null;
    if (P.get('ftFiles').wav === 'decodes') void send(w.p, w.dialHz, w.mode, dx());
  };
  besides.set(inst, (periodMs) => {
    beside = periodMs;
    heard(1, periodMs);
  });
  const offs = [
    inst.onAudio((x, utcMs) => {
      if (P.get('ftFiles').wav === 'off') return void (cut = waiting = null);
      const d = dial();
      if (!cut || inst.mode !== mode || d !== dialHz) {
        mode = inst.mode;
        dialHz = d;
        cut = new Cutter(PERIOD_MS[mode], 12000, whole, undefined, 1, MIN_WHOLE);
      }
      // (audio the server didn't time comes stamped with this browser's clock as it arrives: counted, as the decoder does)
      cut.push(x, inst.get().stamped ? utcMs : NaN, false, Date.now());
    }),
    inst.onDecodes((d, periodMs) => {
      if (d.length) gave.add(periodMs);
      for (const k of gave) if (k < periodMs - 4 * PERIOD_MS[inst.mode]) gave.delete(k);
      heard(d.length, periodMs);
    }),
  ];
  return () => (offs.forEach((f) => f()), void besides.delete(inst));
}

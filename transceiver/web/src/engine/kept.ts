// What this browser had on each radio: its receivers in full (every setting the server holds for them), their
// place in the mix, their locks, which one was selected and which one transmits. Saved as it changes, restored
// when the page binds that radio again with no receivers of its own (a reload, a new window, a server restart).

import { clean as cleanDecoder, type DecoderSpec } from './decoders/spec';
import { clean as cleanStt, type SttSpec } from './transcribe/spec';
import { fromBinary, toBinary } from '@bufbuild/protobuf';
import { type ReceiverParams, ReceiverParamsSchema } from '../wire/gen/control_pb';
import { STRIP, type Strip } from './mixer';

export interface SavedRx {
  /** The receiver's parameters, as the server last reported them (protobuf, base64). */
  params: string;
  strip: Strip;
  locked: boolean;
  /** Its decoder, if it had one. */
  decoder?: DecoderSpec;
  /** Its transcription, if it had one. */
  stt?: SttSpec;
}

export interface Saved {
  receivers: SavedRx[];
  /** Indexes into `receivers` (−1: none). */
  selected: number;
  tx: number;
  /** Dual watch: B follows A at this offset (indexes into `receivers`). */
  track: { a: number; b: number; offset: number } | null;
  /** The radio's RF gain: the AGC, or a fixed gain (dB). */
  gain: { agc: boolean; db: number } | null;
  at: number;
}

/** What a snapshot is taken of (the store's fields). */
export interface Now {
  receivers: Record<number, { params?: ReceiverParams; ubersdr?: unknown; kiwi?: unknown; radioRx?: unknown; usbRx?: unknown }>;
  mix: Record<number, Strip>;
  locked: Record<number, true>;
  selectedRx: number | null;
  txRx: number | null;
  track: { a: number; b: number; offset: number } | null;
  rxGain: { mode: number; gainDb: number } | null;
  decoders?: Record<number, DecoderSpec>;
  transcribe?: Record<number, SttSpec>;
}

/** GainMode's AGC value (control.proto). */
const AGC = 1;

interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
}

export const MAX = 16;

/** A radio's key in what's kept: its MAC. */
export const macKey = (m: Uint8Array) => Array.from(m, (b) => b.toString(16).padStart(2, '0')).join(':');
const key = (radio: string) => `hl2trx.rxs.${radio}`;

const b64 = (b: Uint8Array) => btoa(String.fromCharCode(...b));
const unb64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

/** The station now: receivers in id order (the order their letters go in). */
export function snapshot(now: Now, at: number): Saved {
  const { receivers, mix, locked, selectedRx: selected, txRx: tx, track, rxGain, decoders = {}, transcribe = {} } = now;
  const ids = Object.keys(receivers)
    .map(Number)
    // (a receiver on an UberSDR instance, a KiwiSDR (Offload) box, another HL2 or a USB SDR isn't the radio's: kept
    // on its own, engine/ubersdr.ts, engine/kiwi.ts, engine/hl2rx.ts and engine/usbsdr.ts)
    .filter((id) => receivers[id]?.params && !receivers[id]?.ubersdr && !receivers[id]?.kiwi && !receivers[id]?.radioRx && !receivers[id]?.usbRx)
    .sort((a, b) => a - b)
    .slice(0, MAX);
  return {
    receivers: ids.map((id) => ({
      params: b64(toBinary(ReceiverParamsSchema, receivers[id]!.params!)),
      strip: { ...(mix[id] ?? STRIP) },
      locked: !!locked[id],
      ...(decoders[id] ? { decoder: decoders[id] } : {}),
      ...(transcribe[id] ? { stt: transcribe[id] } : {}),
    })),
    selected: selected === null ? -1 : ids.indexOf(selected),
    tx: tx === null ? -1 : ids.indexOf(tx),
    track: track && ids.includes(track.a) && ids.includes(track.b) ? { a: ids.indexOf(track.a), b: ids.indexOf(track.b), offset: track.offset } : null,
    // (under the AGC its gain moves all the time and isn't restored: not kept, so it doesn't count as a change)
    gain: rxGain ? { agc: rxGain.mode === AGC, db: rxGain.mode === AGC ? 0 : rxGain.gainDb } : null,
    at,
  };
}

/** A saved receiver's parameters, if they still make sense (a frequency in range). */
export function paramsOf(r: SavedRx): ReceiverParams | null {
  try {
    const p = fromBinary(ReceiverParamsSchema, unb64(r.params));
    const mhz = Number(p.freqMhz ?? 0n);
    return mhz > 0 && mhz < 62e9 && p.mode !== undefined ? p : null;
  } catch {
    return null;
  }
}

function cleanStrip(v: unknown): Strip {
  const s = (v ?? {}) as Partial<Strip>;
  const n = (x: unknown, lo: number, hi: number, d: number) => (typeof x === 'number' && Number.isFinite(x) ? Math.max(lo, Math.min(hi, x)) : d);
  return { level: n(s.level, 0, 1.5, STRIP.level), pan: n(s.pan, -1, 1, 0), mute: s.mute === true, solo: s.solo === true };
}

export function load(s: Store, radio: string): Saved | null {
  try {
    const v = JSON.parse(s.getItem(key(radio)) ?? 'null') as Partial<Saved> | null;
    if (!v || !Array.isArray(v.receivers)) return null;
    const receivers = v.receivers
      .filter((r): r is SavedRx => !!r && typeof r.params === 'string')
      .slice(0, MAX)
      .map((r) => {
        const decoder = cleanDecoder(r.decoder);
        const stt = cleanStt(r.stt);
        return { params: r.params, strip: cleanStrip(r.strip), locked: r.locked === true, ...(decoder ? { decoder } : {}), ...(stt ? { stt } : {}) };
      })
      .filter((r) => paramsOf(r) !== null);
    if (!receivers.length) return null;
    const idx = (i: unknown) => (Number.isInteger(i) && (i as number) >= 0 && (i as number) < receivers.length ? (i as number) : -1);
    const t = v.track as Saved['track'];
    const track = t && idx(t.a) >= 0 && idx(t.b) >= 0 && Number.isFinite(t.offset) ? { a: t.a, b: t.b, offset: t.offset } : null;
    const g = v.gain as Saved['gain'];
    const gain = g && typeof g.agc === 'boolean' && Number.isFinite(g.db) ? { agc: g.agc, db: Math.max(-12, Math.min(48, g.db)) } : null;
    return { receivers, selected: idx(v.selected), tx: idx(v.tx), track, gain, at: Number.isFinite(v.at) ? (v.at as number) : 0 };
  } catch {
    return null;
  }
}

export function save(s: Store, radio: string, v: Saved): void {
  if (v.receivers.length) s.setItem(key(radio), JSON.stringify(v));
}

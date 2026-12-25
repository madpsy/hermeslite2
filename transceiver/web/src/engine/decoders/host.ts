// The decoders running in this page: one instance per receiver that has a decoder (the store's `decoders`), fed
// that receiver's audio from rxtap (played or not, in any window). Instances live here, in the main window, whether
// or not their windows are open; a window reads its instance through `instance(rx)`.

import * as rxtap from '../rxtap';
import { FtInstance } from './ft';
import { Fst4Instance, Fst4wInstance } from './fst4';
import { Ft2Instance } from './ft2';
import { WsprInstance } from './wspr';
import { CwInstance } from './cw';
import { RttyInstance } from './rtty';
import { PskInstance } from './psk';
import type { TextEnv } from './keyboard';
import { SstvInstance, type SstvEnv } from './sstv';
import { JttyInstance, type JttyEnv } from './jtty';
import { Js8Instance, type Js8Env } from './js8';
import { PacketInstance, type PacketEnv } from './packet';
import { isFst4, MODE_NAME, type DecoderSpec } from './spec';
import * as reporting from '../reporting';
import * as ftfiles from '../ftfiles';

let notice: (text: string) => void = () => {};
/** Where a decoder that's falling behind is said (the page's notices). */
export function onNotice(f: (text: string) => void): void {
  notice = f;
}

/** Receivers whose FT cycles aren't spotted for now (a Hound's: it isn't watching the band). */
const quiet = new Set<number>();
export function setNoSpots(rx: number, on: boolean): void {
  if (on) quiet.add(rx);
  else quiet.delete(rx);
}

let dxInHand: (rx: number) => { call: string; grid: string } = () => ({ call: '', grid: '' });
/** Whom a receiver's FT decoder is working, for its audio files' description (the QSO driver says). */
export function setDxInHand(f: typeof dxInHand): void {
  dxInHand = f;
}

/** An FT window's decoder: FT8 and FT4's, FT2's or FST4's. */
export type FtLike = FtInstance | Ft2Instance | Fst4Instance;
const isFt = (i: unknown): i is FtLike => i instanceof FtInstance || i instanceof Ft2Instance || i instanceof Fst4Instance;
/** Which decoder a spec has: a change of it is a new instance. */
const engineOf = (s: DecoderSpec): string => (s.kind !== 'ft' ? s.kind : isFst4(s.opts.mode) ? 'fst4' : s.opts.mode === 'ft2' ? 'ft2' : 'ft');

interface Live {
  spec: DecoderSpec;
  inst: FtLike | Fst4wInstance | WsprInstance | CwInstance | RttyInstance | SstvInstance | JttyInstance | PskInstance | Js8Instance | PacketInstance;
  off: () => void;
}

const live = new Map<number, Live>();
const watchers = new Set<() => void>();

/** The receiver's FT decoder (FT8, FT4, FT2 or FST4), if it has one. */
export function instance(rx: number): FtLike | undefined {
  const i = live.get(rx)?.inst;
  return isFt(i) ? i : undefined;
}

/** Every FT decoder, by receiver. */
export function ftInstances(): [number, FtLike][] {
  const out: [number, FtLike][] = [];
  for (const [rx, l] of live) if (isFt(l.inst)) out.push([rx, l.inst]);
  return out;
}

/** Every FST4W decoder, by receiver. */
export function fst4wInstances(): [number, Fst4wInstance][] {
  const out: [number, Fst4wInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof Fst4wInstance) out.push([rx, l.inst]);
  return out;
}

/** The receiver's FST4W decoder, if it has one. */
export function fst4wInstance(rx: number): Fst4wInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof Fst4wInstance ? i : undefined;
}

/** Every WSPR decoder, by receiver. */
export function wsprInstances(): [number, WsprInstance][] {
  const out: [number, WsprInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof WsprInstance) out.push([rx, l.inst]);
  return out;
}

/** The receiver's WSPR decoder, if it has one. */
export function wsprInstance(rx: number): WsprInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof WsprInstance ? i : undefined;
}

/** The receiver's CW decoder, if it has one. */
export function cwInstance(rx: number): CwInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof CwInstance ? i : undefined;
}

/** The CW and RTTY decoders, by receiver. */
export function textInstances(): [number, CwInstance | RttyInstance][] {
  const out: [number, CwInstance | RttyInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof CwInstance || l.inst instanceof RttyInstance) out.push([rx, l.inst]);
  return out;
}

/** Every PSK decoder, by receiver. */
export function pskInstances(): [number, PskInstance][] {
  const out: [number, PskInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof PskInstance) out.push([rx, l.inst]);
  return out;
}

/** The receiver's PSK decoder, if it has one. */
export function pskInstance(rx: number): PskInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof PskInstance ? i : undefined;
}

/** Every RTTY decoder, by receiver. */
export function rttyInstances(): [number, RttyInstance][] {
  const out: [number, RttyInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof RttyInstance) out.push([rx, l.inst]);
  return out;
}

/** The receiver's RTTY decoder, if it has one. */
export function rttyInstance(rx: number): RttyInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof RttyInstance ? i : undefined;
}

/** The receiver's JTTY decoder, if it has one. */
/** Every JTTY decoder, by receiver. */
export function jttyInstances(): [number, JttyInstance][] {
  const out: [number, JttyInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof JttyInstance) out.push([rx, l.inst]);
  return out;
}

export function jttyInstance(rx: number): JttyInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof JttyInstance ? i : undefined;
}

/** What a JTTY decoder sends as (its source, level, the Tx box's context): the page's, given by App. */
let jttyEnv: ((rx: number) => JttyEnv) | null = null;
export function setJttyEnv(f: (rx: number) => JttyEnv): void {
  jttyEnv = f;
}

/** Every JS8 decoder, by receiver. */
export function js8Instances(): [number, Js8Instance][] {
  const out: [number, Js8Instance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof Js8Instance) out.push([rx, l.inst]);
  return out;
}

/** The receiver's JS8 decoder, if it has one. */
export function js8Instance(rx: number): Js8Instance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof Js8Instance ? i : undefined;
}

/** What a JS8 decoder sends as, and what it answers with: the page's, given by App. */
let js8Env: ((rx: number) => Js8Env) | null = null;
export function setJs8Env(f: (rx: number) => Js8Env): void {
  js8Env = f;
}

/** The receiver's packet decoder, if it has one. */
export function packetInstance(rx: number): PacketInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof PacketInstance ? i : undefined;
}

/** What a packet decoder is on, and sends as: the page's, given by App. */
let packetEnv: ((rx: number) => PacketEnv) | null = null;
export function setPacketEnv(f: (rx: number) => PacketEnv): void {
  packetEnv = f;
}

/** The receiver's SSTV decoder, if it has one. */
export function sstvInstance(rx: number): SstvInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof SstvInstance ? i : undefined;
}

/** What an SSTV decoder sends as (its source, level, callsign, sideband): the page's, given by App. */
let sstvEnv: (rx: number) => SstvEnv = () => ({ source: () => 'SSTV', levelDb: () => 0, call: () => '', lsb: () => false });
export function setSstvEnv(f: typeof sstvEnv): void {
  sstvEnv = f;
}

/** What an RTTY decoder sends as (its source, its level): the page's, given by App. */
let rttyEnv: (rx: number) => TextEnv = () => ({ source: () => 'RTTY', levelDb: () => 0 });
export function setRttyEnv(f: typeof rttyEnv): void {
  rttyEnv = f;
}

/** What a PSK decoder sends as: the page's, given by App. */
let pskEnv: (rx: number) => TextEnv = () => ({ source: () => 'PSK', levelDb: () => 0 });
export function setPskEnv(f: typeof pskEnv): void {
  pskEnv = f;
}

/** Instances came or went. */
export function onChange(fn: () => void): () => void {
  watchers.add(fn);
  return () => watchers.delete(fn);
}

/** A decoder's own choice of where its spots go (its spec as it is now). */
export function choice(rx: number): { psk: boolean; wsprnet: boolean } {
  const s = live.get(rx)?.spec;
  return { psk: !s?.noPsk, wsprnet: !s?.noWsprnet };
}

/** Bring the instances in line with the store's decoders. `dial(rx)`: the receiver's dial now, Hz. */
export function sync(specs: Record<number, DecoderSpec>, dial: (rx: number) => number): void {
  let changed = false;
  for (const [rx, l] of live) {
    const s = specs[rx];
    if (s && engineOf(s) === engineOf(l.spec)) continue;
    l.off();
    l.inst.stop();
    live.delete(rx);
    changed = true;
  }
  for (const [k, spec] of Object.entries(specs)) {
    const rx = Number(k);
    const l = live.get(rx);
    if (l) {
      if (l.spec !== spec) {
        if (isFt(l.inst) && spec.kind === 'ft') l.inst.setSpec(spec);
        else if (l.inst instanceof Fst4wInstance && spec.kind === 'fst4w') l.inst.setSpec(spec);
        else if (l.inst instanceof WsprInstance && spec.kind === 'wspr') l.inst.setSpec(spec);
        else if (l.inst instanceof CwInstance && spec.kind === 'cw') l.inst.setSpec(spec);
        else if (l.inst instanceof RttyInstance && spec.kind === 'rtty') l.inst.setSpec(spec);
        else if (l.inst instanceof SstvInstance && spec.kind === 'sstv') l.inst.setSpec(spec);
        else if (l.inst instanceof JttyInstance && spec.kind === 'jtty') l.inst.setSpec(spec);
        else if (l.inst instanceof PskInstance && spec.kind === 'psk') l.inst.setSpec(spec);
        else if (l.inst instanceof Js8Instance && spec.kind === 'js8') l.inst.setSpec(spec);
        else if (l.inst instanceof PacketInstance && spec.kind === 'packet') l.inst.setSpec(spec);
        l.spec = spec;
      }
      continue;
    }
    const inst =
      spec.kind === 'wspr'
        ? new WsprInstance(rx, spec, () => dial(rx))
        : spec.kind === 'cw'
          ? new CwInstance(rx, spec, () => dial(rx))
          : spec.kind === 'rtty'
            ? new RttyInstance(rx, spec, () => dial(rx), rttyEnv(rx))
            : spec.kind === 'sstv'
              ? new SstvInstance(rx, spec, () => dial(rx), sstvEnv(rx))
              : spec.kind === 'jtty'
                ? new JttyInstance(rx, spec, () => dial(rx), jttyEnv!(rx), () => choice(rx).psk)
                : spec.kind === 'psk'
                  ? new PskInstance(rx, spec, () => dial(rx), pskEnv(rx))
                  : spec.kind === 'js8'
                  ? new Js8Instance(rx, spec, () => dial(rx), js8Env!(rx), () => choice(rx).psk)
                  : spec.kind === 'packet'
                  ? new PacketInstance(rx, spec, () => dial(rx), packetEnv!(rx))
                  : spec.kind === 'fst4w'
                    ? new Fst4wInstance(rx, spec, () => dial(rx))
                    : engineOf(spec) === 'fst4'
                      ? new Fst4Instance(rx, spec, () => dial(rx))
                      : engineOf(spec) === 'ft2'
                        ? new Ft2Instance(rx, spec, () => dial(rx))
                        : new FtInstance(rx, spec, () => dial(rx));
    if (isFt(inst) || inst instanceof WsprInstance || inst instanceof Fst4wInstance) {
      // (said once each time it starts falling behind: its window may be closed or covered)
      let was = 'ok';
      inst.subscribe(() => {
        const { level } = inst.get().pace;
        if (level === 'behind' && was !== 'behind')
          notice(`The ${isFt(inst) ? MODE_NAME[inst.mode] : inst instanceof WsprInstance ? 'WSPR' : 'FST4W'} decoder isn't keeping up: some cycles may go undecoded. Try a lower depth.`);
        was = level;
      });
    }
    if (inst instanceof Js8Instance) {
      let was = false;
      inst.subscribe(() => {
        const { behind } = inst.get();
        if (behind && !was) notice('The JS8 decoder isn’t keeping up: some of what’s sent goes unread. Listen to fewer speeds.');
        was = behind;
      });
    }
    const offTap = rxtap.listen(rx, (data, channels, _rate, disc, utc) => inst.feed(data, channels, utc, disc));
    // (each cycle decoded, to the server for PSK Reporter and WSPRnet)
    const offSpots =
      isFt(inst)
        ? inst.onDecodes((d, periodMs) => {
            const first = d[0];
            if (!first) return;
            reporting.cycle({
              mode: MODE_NAME[first.mode] as 'FT8' | 'FT4' | 'FT2' | 'FST4',
              receiverId: rx,
              dialHz: first.dialHz,
              periodMs,
              ft: d.map((x) => ({ snr: Math.round(x.snr), dt: x.dt, freq: x.freq, message: x.message, lowConfidence: x.lowConfidence, ap: x.ap })), // (an int32 on the wire, as jt9 prints it)
              wspr: [],
              ...choice(rx),
              ...(quiet.has(rx) ? { psk: false } : {}),
            });
          })
        : inst instanceof WsprInstance
          ? inst.onDecodes((d, periodMs) => {
              const lines = d.flatMap((x) => (x.line ? [x.line] : []));
              const first = d[0];
              if (!first || lines.length === 0) return;
              reporting.cycle({ mode: 'WSPR', receiverId: rx, dialHz: first.dialHz, periodMs, ft: [], wspr: lines, ...choice(rx) });
            })
          : inst instanceof Fst4wInstance
            ? inst.onDecodes((d, periodMs) => {
                const first = d[0];
                if (!first) return;
                reporting.cycle({
                  mode: `FST4W-${first.period}`,
                  receiverId: rx,
                  dialHz: first.dialHz,
                  periodMs,
                  ft: d.map((x) => ({ snr: x.snr, dt: x.dt, freq: x.freq, message: x.message, lowConfidence: false })),
                  wspr: [],
                  ...choice(rx),
                });
              })
            : () => {};
    // (its periods' audio to the server, if they're kept in files)
    const offFiles = isFt(inst) ? ftfiles.follow(inst, () => dial(rx), () => dxInHand(rx)) : () => {};
    const off = () => {
      offTap();
      offFiles();
      offSpots();
    };
    live.set(rx, { spec, inst, off });
    changed = true;
  }
  if (changed) for (const f of watchers) f();
}

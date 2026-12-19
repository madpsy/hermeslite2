// The decoders running in this page: one instance per receiver that has a decoder (the store's `decoders`), fed
// that receiver's audio from rxtap (played or not, in any window). Instances live here, in the main window, whether
// or not their windows are open; a window reads its instance through `instance(rx)`.

import * as rxtap from '../rxtap';
import { FtInstance } from './ft';
import { WsprInstance } from './wspr';
import { CwInstance } from './cw';
import { RttyInstance } from './rtty';
import { SstvInstance, type SstvEnv } from './sstv';
import { JttyInstance, type JttyEnv } from './jtty';
import { MODE_NAME, type DecoderSpec } from './spec';
import * as reporting from '../reporting';

let notice: (text: string) => void = () => {};
/** Where a decoder that's falling behind is said (the page's notices). */
export function onNotice(f: (text: string) => void): void {
  notice = f;
}

interface Live {
  spec: DecoderSpec;
  inst: FtInstance | WsprInstance | CwInstance | RttyInstance | SstvInstance | JttyInstance;
  off: () => void;
}

const live = new Map<number, Live>();
const watchers = new Set<() => void>();

/** The receiver's FT decoder, if it has one. */
export function instance(rx: number): FtInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof FtInstance ? i : undefined;
}

/** Every FT decoder, by receiver. */
export function ftInstances(): [number, FtInstance][] {
  const out: [number, FtInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof FtInstance) out.push([rx, l.inst]);
  return out;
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

/** The receiver's RTTY decoder, if it has one. */
/** The CW and RTTY decoders, by receiver. */
export function textInstances(): [number, CwInstance | RttyInstance][] {
  const out: [number, CwInstance | RttyInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof CwInstance || l.inst instanceof RttyInstance) out.push([rx, l.inst]);
  return out;
}

/** Every RTTY decoder, by receiver. */
export function rttyInstances(): [number, RttyInstance][] {
  const out: [number, RttyInstance][] = [];
  for (const [rx, l] of live) if (l.inst instanceof RttyInstance) out.push([rx, l.inst]);
  return out;
}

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
let rttyEnv: (rx: number) => { source: () => string; levelDb: () => number } = () => ({ source: () => 'RTTY', levelDb: () => 0 });
export function setRttyEnv(f: typeof rttyEnv): void {
  rttyEnv = f;
}

/** Instances came or went. */
export function onChange(fn: () => void): () => void {
  watchers.add(fn);
  return () => watchers.delete(fn);
}

/** A decoder's own choice of where its spots go (its spec as it is now). */
function choice(rx: number): { psk: boolean; wsprnet: boolean } {
  const s = live.get(rx)?.spec;
  return { psk: !s?.noPsk, wsprnet: !s?.noWsprnet };
}

/** Bring the instances in line with the store's decoders. `dial(rx)`: the receiver's dial now, Hz. */
export function sync(specs: Record<number, DecoderSpec>, dial: (rx: number) => number): void {
  let changed = false;
  for (const [rx, l] of live) {
    const s = specs[rx];
    if (s && s.kind === l.spec.kind) continue;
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
        if (l.inst instanceof FtInstance && spec.kind === 'ft') l.inst.setSpec(spec);
        else if (l.inst instanceof WsprInstance && spec.kind === 'wspr') l.inst.setSpec(spec);
        else if (l.inst instanceof CwInstance && spec.kind === 'cw') l.inst.setSpec(spec);
        else if (l.inst instanceof RttyInstance && spec.kind === 'rtty') l.inst.setSpec(spec);
        else if (l.inst instanceof SstvInstance && spec.kind === 'sstv') l.inst.setSpec(spec);
        else if (l.inst instanceof JttyInstance && spec.kind === 'jtty') l.inst.setSpec(spec);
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
                : new FtInstance(rx, spec, () => dial(rx));
    if (inst instanceof FtInstance || inst instanceof WsprInstance) {
      // (said once each time it starts falling behind: its window may be closed or covered)
      let was = 'ok';
      inst.subscribe(() => {
        const { level } = inst.get().pace;
        if (level === 'behind' && was !== 'behind')
          notice(`The ${inst instanceof FtInstance ? MODE_NAME[inst.mode] : 'WSPR'} decoder isn't keeping up: some cycles may go undecoded. Try a lower depth.`);
        was = level;
      });
    }
    const offTap = rxtap.listen(rx, (data, channels, _rate, disc, utc) => inst.feed(data, channels, utc, disc));
    // (each cycle decoded, to the server for PSK Reporter and WSPRnet)
    const offSpots =
      inst instanceof FtInstance
        ? inst.onDecodes((d, periodMs) => {
            const first = d[0];
            if (!first) return;
            reporting.cycle({
              mode: MODE_NAME[first.mode] as 'FT8' | 'FT4',
              receiverId: rx,
              dialHz: first.dialHz,
              periodMs,
              ft: d.map((x) => ({ snr: Math.round(x.snr), dt: x.dt, freq: x.freq, message: x.message, lowConfidence: x.lowConfidence })), // (an int32 on the wire, as jt9 prints it)
              wspr: [],
              ...choice(rx),
            });
          })
        : inst instanceof WsprInstance
          ? inst.onDecodes((d, periodMs) => {
              const lines = d.flatMap((x) => (x.line ? [x.line] : []));
              const first = d[0];
              if (!first || lines.length === 0) return;
              reporting.cycle({ mode: 'WSPR', receiverId: rx, dialHz: first.dialHz, periodMs, ft: [], wspr: lines, ...choice(rx) });
            })
          : () => {};
    const off = () => {
      offTap();
      offSpots();
    };
    live.set(rx, { spec, inst, off });
    changed = true;
  }
  if (changed) for (const f of watchers) f();
}

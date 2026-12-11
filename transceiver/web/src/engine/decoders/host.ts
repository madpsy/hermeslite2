// The decoders running in this page: one instance per receiver that has a decoder (the store's `decoders`), fed
// that receiver's audio from rxtap (played or not, in any window). Instances live here, in the main window, whether
// or not their windows are open; a window reads its instance through `instance(rx)`.

import * as rxtap from '../rxtap';
import { FtInstance } from './ft';
import { WsprInstance } from './wspr';
import { CwInstance } from './cw';
import { RttyInstance } from './rtty';
import type { DecoderSpec } from './spec';

interface Live {
  spec: DecoderSpec;
  inst: FtInstance | WsprInstance | CwInstance | RttyInstance;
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
export function rttyInstance(rx: number): RttyInstance | undefined {
  const i = live.get(rx)?.inst;
  return i instanceof RttyInstance ? i : undefined;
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
            : new FtInstance(rx, spec, () => dial(rx));
    const off = rxtap.listen(rx, (data, channels, _rate, disc, utc) => inst.feed(data, channels, utc, disc));
    live.set(rx, { spec, inst, off });
    changed = true;
  }
  if (changed) for (const f of watchers) f();
}

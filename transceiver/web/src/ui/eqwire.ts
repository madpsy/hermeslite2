// The EQ's bands to and from the wire.
import { EqKind, type EqBandSetting } from '../wire/gen/control_pb';
import type { Band, Kind } from '../engine/eq';

const KINDS: [EqKind, Kind][] = [
  [EqKind.EQ_PEAK, 'peak'],
  [EqKind.EQ_LOW_SHELF, 'lowShelf'],
  [EqKind.EQ_HIGH_SHELF, 'highShelf'],
];

export function fromWire(b: EqBandSetting[] | undefined): Band[] {
  return (b ?? []).map((x) => ({ kind: KINDS.find(([k]) => k === x.kind)?.[1] ?? 'peak', freq: x.freqHz, gain: x.gainDb, q: x.q }));
}

export function toWire(b: Band[]): { freqHz: number; gainDb: number; q: number; kind: EqKind }[] {
  return b.map((x) => ({ freqHz: x.freq, gainDb: x.gain, q: x.q, kind: KINDS.find(([, k]) => k === x.kind)![0] }));
}

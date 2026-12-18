// A receiver's filter edge dragged on a pane: its new edges (offsets from the carrier, Hz, signed: below is negative).
// CW, AM, SAM and FM are centred on the carrier, so either edge sets the width, both moving; USB's passband stays
// above the carrier and LSB's below, an edge never crossing it or the other edge. Each mode's width is kept to what
// it can use. RADE's is USB's, out to 4 kHz (what the server allows it).

import { Mode } from '../wire/gen/control_pb';

/** Least and most width a centred mode's filter may be dragged to, Hz. */
const CENTRED: Partial<Record<Mode, [number, number]>> = {
  [Mode.CWU]: [50, 3000],
  [Mode.CWL]: [50, 3000],
  [Mode.AM]: [2000, 24000],
  [Mode.SAM]: [2000, 24000],
  [Mode.FM]: [4000, 32000],
};
/** SSB: the far edge at most this far from the carrier; the edges at least MIN_GAP apart. */
const SSB_MAX = 10_000;
const RADE_MAX = 4_000;
const MIN_GAP = 50;

export function isCentred(mode: Mode | undefined): boolean {
  return mode !== undefined && CENTRED[mode] !== undefined;
}

/** The edges after the `which` edge is dragged to `d` Hz from the carrier (10 Hz steps; 5 Hz a side for a centred
 * mode's, so its width moves 10 Hz at a time). */
export function dragEdge(mode: Mode | undefined, lo: number, hi: number, which: 'lo' | 'hi', d: number): [number, number] {
  const c = mode !== undefined ? CENTRED[mode] : undefined;
  if (c) {
    const half = Math.max(c[0] / 2, Math.min(c[1] / 2, Math.round(Math.abs(d) / 5) * 5));
    return [-half, half];
  }
  const s = Math.round(d / 10) * 10;
  // (RADE: on the side its passband is, as FreeDV's sideband puts it: engine/rade/sideband.ts)
  const radeLsb = mode === Mode.RADE && hi <= 0;
  if (mode === Mode.USB || (mode === Mode.RADE && !radeLsb)) {
    const max = mode === Mode.RADE ? RADE_MAX : SSB_MAX;
    return which === 'lo' ? [Math.max(0, Math.min(s, hi - MIN_GAP)), hi] : [lo, Math.min(max, Math.max(s, lo + MIN_GAP))];
  }
  if (mode === Mode.LSB || radeLsb) {
    const max = radeLsb ? RADE_MAX : SSB_MAX;
    return which === 'lo' ? [Math.max(-max, Math.min(s, hi - MIN_GAP)), hi] : [lo, Math.min(0, Math.max(s, lo + MIN_GAP))];
  }
  return which === 'lo' ? [Math.min(s, hi - MIN_GAP), hi] : [lo, Math.max(s, lo + MIN_GAP)];
}

/** The passband heard: the adaptive filter's while it runs (SSB; the server's state), else the operator's. */
export function applied(r: { params?: { mode?: Mode; lowHz?: number; highHz?: number } }, a?: { lowHz: number; highHz: number }): [number, number] {
  const m = r.params?.mode;
  if (a && (m === Mode.USB || m === Mode.LSB)) return [a.lowHz, a.highHz];
  return [r.params?.lowHz ?? 0, r.params?.highHz ?? 0];
}

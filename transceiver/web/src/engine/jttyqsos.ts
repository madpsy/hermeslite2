// JTTY's messages for the QSO window (FtQsos.tsx), as the FT decodes it reads: a message's structure in FT's words,
// its own text shown. The structure is what WSJT-X's JTTY spot rule reads (ReceiveResultController: CQ, DE or a
// standard call first, the sender's standard call second, a grid third), and "TO DE FROM": "CQ M9PSY IO86" places
// M9PSY; "K1ABC M9PSY ..." and "K1ABC DE M9PSY ..." are a QSO between them, M9PSY sending, its stage from what follows
// (a report: 599, 5NN; done: 73, SK). Free text names no one: left out. A message still coming in counts only by its
// words already finished (one followed by more), so a call half received is never taken for another.

import type { FtDecode } from './decoders/ft';
import type { JttyMsg } from './decoders/jtty';
import { GRID, isStandardCall, simplified } from './jtty';

/** The words of a message that are finished: all, once it's complete; else all but a last one still coming. */
export function finishedWords(text: string, complete: boolean): string[] {
  const t = simplified(text);
  const f = t.split(' ').filter(Boolean);
  return complete || /\s$/.test(text) ? f : f.slice(0, -1);
}

/** A message's structure as an FT message ("CQ FROM GRID", "TO FROM GRID", "TO FROM -10", "TO FROM 73"), or null. */
export function ftShape(text: string, complete: boolean): string | null {
  const f = finishedWords(text, complete).map((w) => w.toUpperCase());
  if (f.length < 2) return null;
  let to: string;
  let rest: string[];
  if (f[0] === 'CQ' || f[0] === 'DE') {
    to = 'CQ';
    rest = f.slice(1);
  } else if (isStandardCall(f[0]!)) {
    to = f[0]!;
    rest = f[1] === 'DE' ? f.slice(2) : f.slice(1);
  } else return null;
  const from = rest[0];
  if (!from || !isStandardCall(from) || from === to) return null;
  const after = rest.slice(1);
  if (after[0] && GRID.test(after[0])) return `${to} ${from} ${after[0]}`;
  if (to === 'CQ') return `CQ ${from}`;
  if (after.some((w) => w === '73' || w === 'SK')) return `${to} ${from} 73`;
  if (after.some((w) => w === '599' || w === '5NN')) return `${to} ${from} -10`;
  return `${to} ${from}`;
}

/** A JTTY decoder's messages as FT decodes, in the order heard (ours left out: the decoders don't hear themselves). */
export function asFt(msgs: readonly JttyMsg[]): FtDecode[] {
  const out: FtDecode[] = [];
  for (const m of msgs) {
    if (m.tx) continue;
    const shape = ftShape(m.text, m.state !== 'growing');
    if (!shape) continue;
    out.push({ id: out.length, periodMs: Math.round(m.startMs), mode: 'ft8', jtty: true, snr: m.snr, dt: 0, freq: m.freq, dialHz: m.dialHz, message: shape, shown: m.text, lowConfidence: false, ap: 0 });
  }
  return out;
}

// RTTY's overs for the QSO window (FtQsos.tsx), as the FT decodes it reads: an over's structure in FT's words, its own
// text shown. RTTY says who's calling whom its own way: "CQ CQ DE M9PSY M9PSY K", "CQ TEST M9PSY M9PSY" (a CQ, its
// CQs, TEST, DX and DE, then the caller) places M9PSY; "K1ABC K1ABC DE M9PSY M9PSY KN" is a QSO between them, M9PSY
// sending, its stage from what follows in the over (a report: 599, 5NN; done: 73, SK). A grid counts straight after
// the sender's call, or after LOC, LOCATOR or GRID. The first of these in an over is the over's; an over with none
// (free text, a contest exchange that names one call only) names no one: left out. A word sent twice running counts
// once. The over still coming in counts only by its words already finished, so a call half received is never taken
// for another.

import type { FtDecode } from './decoders/ft';
import type { RttyLine } from './decoders/rtty';
import { GRID, isStandardCall } from './jtty';
import { finishedWords } from './jttyqsos';

/** What a CQ may have between it and the caller's call. */
const CQ_WORDS = new Set(['CQ', 'TEST', 'DX', 'DE', 'CONTEST']);
/** What says a grid follows. */
const GRID_WORDS = new Set(['LOC', 'LOCATOR', 'GRID']);
/** An over's text as shown: from where it names its stations, this long at most. */
const SHOWN_CHARS = 80;

/** Words as RTTY sends them: upper case, punctuation around them off, a word sent twice running once. */
function words(text: string, complete: boolean): string[] {
  const out: string[] = [];
  for (const raw of finishedWords(text, complete)) {
    const w = raw.toUpperCase().replace(/^[^A-Z0-9/]+|[^A-Z0-9/]+$/g, '');
    if (w && w !== out.at(-1)) out.push(w);
  }
  return out;
}

/** The over's structure as an FT message ("CQ FROM GRID", "TO FROM GRID", "TO FROM -10", "TO FROM 73"), and the
 * word it starts at; or null. */
export function rttyShape(text: string, complete: boolean): { shape: string; at: number } | null {
  const f = words(text, complete);
  for (let i = 0; i < f.length; i++) {
    let to: string;
    let j: number;
    if (f[i] === 'CQ') {
      j = i + 1;
      while (j < f.length && CQ_WORDS.has(f[j]!)) j++;
      to = 'CQ';
    } else if (isStandardCall(f[i]!) && f[i + 1] === 'DE') {
      to = f[i]!;
      j = i + 2;
    } else continue;
    const from = f[j];
    if (!from || !isStandardCall(from) || from === to) continue;
    const after = f.slice(j + 1);
    const g = GRID.test(after[0] ?? '') ? after[0] : after.find((w, k) => k > 0 && GRID_WORDS.has(after[k - 1]!) && GRID.test(w));
    if (g) return { shape: `${to} ${from} ${g}`, at: i };
    if (to === 'CQ') return { shape: `CQ ${from}`, at: i };
    if (after.some((w) => w === '73' || w === 'SK')) return { shape: `${to} ${from} 73`, at: i };
    if (after.some((w) => w === '599' || w === '5NN')) return { shape: `${to} ${from} -10`, at: i };
    return { shape: `${to} ${from}`, at: i };
  }
  return null;
}

/** The over's text from its `at`th word (as `rttyShape` counts them), on one line and no longer than SHOWN_CHARS. */
export function shownFrom(text: string, at: number): string {
  const f = text.trim().split(/\s+/);
  // (a word sent twice running was one: count them the same way)
  let k = 0;
  let n = 0;
  let prev = '';
  for (; k < f.length; k++) {
    const w = f[k]!.toUpperCase().replace(/^[^A-Z0-9/]+|[^A-Z0-9/]+$/g, '');
    if (!w || w === prev) continue;
    if (n === at) break;
    prev = w;
    n++;
  }
  const s = f.slice(k).join(' ');
  return s.length > SHOWN_CHARS ? `${s.slice(0, SHOWN_CHARS - 1)}…` : s;
}

/** An RTTY decoder's overs as FT decodes, in the order heard (ours left out: the decoder doesn't hear itself). The
 * last over read is still coming in unless another follows it. */
export function asFt(lines: readonly RttyLine[]): FtDecode[] {
  const out: FtDecode[] = [];
  let lastRead = -1;
  for (let i = lines.length - 1; i >= 0; i--) if (!lines[i]!.tx) { lastRead = i; break; }
  lines.forEach((l, i) => {
    if (l.tx || !l.text) return;
    const s = rttyShape(l.text, i !== lastRead);
    if (!s) return;
    out.push({ id: out.length, periodMs: Math.round(l.atMs), mode: 'ft8', rtty: true, snr: l.snr ?? NaN, dt: 0, freq: Math.round(l.hz ?? 0), dialHz: l.freqHz, message: s.shape, shown: shownFrom(l.text, s.at), lowConfidence: false, ap: 0 });
  });
  return out;
}

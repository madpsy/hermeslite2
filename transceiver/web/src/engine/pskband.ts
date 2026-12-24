// Who a PSK signal is, from its text as read: PSK31 says it as RTTY and CW do ("CQ CQ de M0ABC M0ABC pse k",
// "K1ABC de M0ABC ..."), in any case. The last of these in the text is who's sending now; a call half received is
// never taken for one (only finished words count).

import type { FtDecode } from './decoders/ft';
import { finishedWords } from './jttyqsos';
import { isStandardCall } from './jtty';
import { rttyShape, shownFrom } from './rttyqsos';

export interface Who {
  call: string;
  /** Calling CQ (their last over). */
  cq: boolean;
  /** Who they're calling, if anyone. */
  to: string;
}

const CQ_WORDS = new Set(['CQ', 'TEST', 'DX', 'DE', 'CONTEST', 'PSK', 'PSK31', 'QRP', 'EU', 'NA', 'POTA', 'SOTA']);

export function whoIs(text: string): Who | null {
  const f = finishedWords(text, false).map((w) => w.toUpperCase().replace(/^[^A-Z0-9/]+|[^A-Z0-9/]+$/g, ''));
  let who = null as Who | null;
  for (let i = 0; i < f.length; i++) {
    if (f[i] === 'CQ') {
      let j = i + 1;
      while (j < f.length && CQ_WORDS.has(f[j]!)) j++;
      if (f[j] && isStandardCall(f[j]!)) {
        who = { call: f[j]!, cq: true, to: '' };
        i = j;
      }
    } else if (f[i] === 'DE' && f[i + 1] && isStandardCall(f[i + 1]!)) {
      const to = i > 0 && isStandardCall(f[i - 1]!) ? f[i - 1]! : '';
      const call = f[i + 1]!;
      // ("de M0ABC" at a CQ's end, the call again: still that CQ)
      who = { call, cq: !to && who?.call === call && who.cq, to: to === call ? '' : to };
      i++;
    }
  }
  return who;
}

/** A signal's text for one line of a list: its last characters, line ends as spaces; and which of `sure` they are. */
export function lastOf(text: string, sure: string, chars: number): { text: string; sure: string } {
  let t = '';
  let s = '';
  const from = Math.max(0, text.length - chars * 2);
  for (let i = from; i < text.length; i++) {
    const c = /\s/.test(text[i]!) ? ' ' : text[i]!;
    if (c === ' ' && (t === '' || t.endsWith(' '))) continue;
    t += c;
    s += sure[i] ?? '9';
  }
  if (t.length <= chars) return { text: t, sure: s };
  // (from a word's start)
  const at = t.indexOf(' ', t.length - chars);
  const cut = at >= 0 && at < t.length - 1 ? at + 1 : t.length - chars;
  return { text: t.slice(cut), sure: s.slice(cut) };
}

/** What a signal's third-order products say of it, in words. */
export function imdSays(db: number): 'clean' | 'fair' | 'distorted' {
  return db <= -24 ? 'clean' : db <= -18 ? 'fair' : 'distorted';
}

/** The list's rows: by frequency; but `held` (the pointer over it) no row moves: those gone stay where they were
 * (`gone`), the new ones go under them. */
export function rowsOf<T extends { id: number }>(had: readonly (T & { gone?: boolean })[], now: readonly T[], held: boolean): (T & { gone?: boolean })[] {
  if (!held) return now.slice();
  const byId = new Map(now.map((s) => [s.id, s]));
  const rows = had.map((h) => byId.get(h.id) ?? { ...h, gone: true });
  const ids = new Set(had.map((h) => h.id));
  return [...rows, ...now.filter((s) => !ids.has(s.id))];
}

/** Overs of the last this long between the same two (in either's text again) are one, still coming in. */
const SAME_OVER_MS = 60_000;
const MAX_OVERS = 2000;

/** The overs heard in the passband, for the QSO window: in FT's shape, as RTTY's are (engine/rttyqsos.ts). A signal's
 * newest line that names its stations is its over; more of the same over changes it where it is. */
export function oversWith(
  had: readonly FtDecode[],
  s: { id: number; hz: number; snrDb: number; text: string },
  dialHz: number,
  now: number,
  newest: Map<number, FtDecode>,
): readonly FtDecode[] {
  const lines = s.text.split('\n');
  for (let i = lines.length - 1; i >= 0; i--) {
    const l = lines[i]!;
    const f = l && rttyShape(l, i < lines.length - 1);
    if (!f) continue;
    const pair = f.shape.split(' ').slice(0, 2).join(' ');
    const was = newest.get(s.id);
    const same = was && was.message.startsWith(pair) && (now - was.periodMs < SAME_OVER_MS || was.shown === shownFrom(l, f.at));
    const shown = shownFrom(l, f.at);
    if (same && was.message === f.shape && was.shown === shown) return had;
    const d: FtDecode = {
      id: same ? was.id : (had.at(-1)?.id ?? -1) + 1,
      periodMs: same ? was.periodMs : Math.round(now),
      mode: 'ft8',
      rtty: true,
      snr: s.snrDb,
      dt: 0,
      freq: Math.round(s.hz),
      dialHz,
      message: f.shape,
      shown,
      lowConfidence: false,
      ap: 0,
    };
    newest.set(s.id, d);
    return same ? had.map((x) => (x === was ? d : x)) : [...had.slice(-MAX_OVERS + 1), d];
  }
  return had;
}

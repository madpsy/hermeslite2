// The recogniser's results as the transcript's segments, ported from the receiver project's speech-to-text (its localSegments.js).
// It reports interim results (the utterance so far, revised as more arrives) and a final one when the speaker pauses.
// What it doesn't say is supplied here: times (from the utterance's first interim to its latest result, seconds from
// the session's start), a sentence's end where it left none, and the final that never came of an utterance cut off.

import { extractSentences } from './speech';
import type { Segment } from './frames';

export interface Utterance {
  start: number | null;
  text: string;
}
export const LOCAL_EMPTY: Utterance = { start: null, text: '' };

export interface Result {
  text: string;
  final: boolean;
}

// The full stop in the scripts that have their own; Thai has none.
const STOPS: Record<string, string> = { zh: '。', ja: '。', hi: '।', bn: '।', ur: '۔', hy: '։', am: '።', my: '။', th: '' };

const primary = (lang: string | undefined) => String(lang || '').toLowerCase().split(/[-_]/)[0]!;

/** `text` ending in a terminator, the language's own added if it has none. */
export function finishSentence(text: string, lang?: string): string {
  const s = String(text ?? '').trim();
  if (!s) return s;
  // (a closing quote or bracket after the stop still ends the sentence)
  if (!extractSentences(s.replace(/["'”’»)\]]+$/, '')).remainder) return s;
  const stop = STOPS[primary(lang)] ?? '.';
  return stop ? s + stop : s;
}

const clean = (t: unknown) => String(t ?? '').replace(/\s+/g, ' ').trim();

/** One result into the utterance in progress, at `t` seconds: what to give applySegments. Nothing for an empty
 * interim (it's the same utterance: the line stays as it was); an empty final settles what was pending. */
export function foldResult(state: Utterance | null, result: Partial<Result> | null, t: number, { lang }: { lang?: string } = {}): { state: Utterance; segments: Segment[] } {
  const st = state || LOCAL_EMPTY;
  const text = clean(result?.text);
  const at = Number.isFinite(t) ? t : 0;
  const start = st.start ?? at;
  if (!result?.final) {
    if (!text) return { state: st, segments: [] };
    return { state: { start, text }, segments: [{ text, start, end: at, completed: false }] };
  }
  const said = text || st.text;
  if (!said) return { state: LOCAL_EMPTY, segments: [] };
  return { state: LOCAL_EMPTY, segments: [{ text: finishSentence(said, lang), start, end: at, completed: true }] };
}

/** The interim outstanding settled as it stands: its final is never coming. */
export function flushLocal(state: Utterance | null, t: number, opts?: { lang?: string }): { state: Utterance; segments: Segment[] } {
  const st = state || LOCAL_EMPTY;
  if (!st.text) return { state: LOCAL_EMPTY, segments: [] };
  return foldResult(st, { text: '', final: true }, t, opts);
}

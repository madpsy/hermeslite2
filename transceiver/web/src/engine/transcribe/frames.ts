// A transcription's transcript, ported from the receiver project's speech-to-text (its frames.js): the settled lines, and the one
// still being spoken. The last segment is provisional: the recogniser hears the utterance again as more of it arrives,
// so its words change until it settles. So a transcript isn't a list to append to, but settled lines and one live line
// rewritten in place.
//
// Ours besides: the operator's own transmissions, recognised apart (transcriber.ts), their lines among the received
// ones by when they were said, each marked (`tx`), with a live line of their own.

/** What the recogniser gives: times in seconds from the session's start. */
export interface Segment {
  text: string;
  start: number | null;
  end: number | null;
  completed: boolean;
}

export interface Line extends Segment {
  id: number;
  /** When it was spoken (ms since the epoch). */
  at: number;
  /** The operator's own (transmitted). */
  tx?: boolean;
}

export interface Transcript {
  done: Line[];
  live: Line | null;
  /** The transmission being spoken. */
  liveTx: Line | null;
  nextId: number;
}

/** Settled lines kept in memory: at one every few seconds, most of a day. */
export const MAX_SEGMENTS = 5000;

/** How many settled lines to draw (0: all of them). */
export const LINE_LIMITS = [
  { value: 10, label: '10 lines' },
  { value: 20, label: '20 lines' },
  { value: 50, label: '50 lines' },
  { value: 100, label: '100 lines' },
  { value: 250, label: '250 lines' },
  { value: 0, label: 'All lines' },
];

export type View = 'all' | 'done' | 'live';
export const VIEWS: { value: View; label: string; title: string }[] = [
  { value: 'all', label: 'All', title: 'Settled lines and the one still being heard' },
  { value: 'done', label: 'Settled', title: 'Only lines that are finished: nothing on screen will change' },
  { value: 'live', label: 'Live', title: 'Only the line being spoken now, rewritten as it’s heard' },
];

/** The live lines' ids: never a settled one's, and always the same, so each is rewritten in place on the page. */
export const LIVE_ID = -1;
export const LIVE_TX_ID = -2;

export const EMPTY: Transcript = { done: [], live: null, liveTx: null, nextId: 0 };

const num = (v: unknown): number | null => {
  const n = typeof v === 'number' ? v : parseFloat(String(v));
  return Number.isFinite(n) ? n : null;
};

/** A segment as it's kept, or null with nothing in it. Its time is worked out once, as it arrives, from the session
 * it was heard in: a new session's clock doesn't move the lines of the last. */
function normalise(raw: Partial<Segment> | null | undefined, id: number, base: number | null, now: number, tx: boolean): Line | null {
  if (!raw || typeof raw !== 'object') return null;
  const text = String(raw.text ?? '').trim();
  if (!text) return null;
  const start = num(raw.start);
  return { id, text, start, end: num(raw.end), completed: !!raw.completed, at: base !== null && start !== null ? base + start * 1000 : now, ...(tx ? { tx } : {}) };
}

/** A batch of segments into the transcript: the new state, and the lines that just settled (what is read aloud: the
 * live line isn't, or every correction would be heard twice). A batch that settles something without a new
 * provisional segment clears the live line: it became one of those settled. `tx`: what the operator transmitted. */
export function applySegments(state: Transcript, segments: Partial<Segment>[], base: number | null, now = Date.now(), tx = false): { state: Transcript; settled: Line[] } {
  if (!Array.isArray(segments) || segments.length === 0) return { state, settled: [] };
  let nextId = state.nextId;
  const settled: Line[] = [];
  let live = tx ? state.liveTx : state.live;
  let sawProvisional = false;
  for (let i = 0; i < segments.length; i++) {
    const raw = segments[i];
    if (raw?.completed) {
      const seg = normalise(raw, nextId, base, now, tx);
      if (seg) {
        settled.push(seg);
        nextId += 1;
      }
    } else if (i === segments.length - 1) {
      // (only the last may be provisional: one unfinished in the middle has been superseded by what follows)
      const seg = normalise(raw, tx ? LIVE_TX_ID : LIVE_ID, base, now, tx);
      if (seg) {
        live = seg;
        sawProvisional = true;
      }
    }
  }
  if (!settled.length && !sawProvisional) return { state, settled: [] };
  if (settled.length && !sawProvisional) live = null;
  let done = settled.length ? state.done.slice() : state.done;
  for (const s of settled) {
    // (after the others as they were said: the other side's, settled first, may have begun later)
    let i = done.length;
    while (i > 0 && !!done[i - 1]!.tx !== tx && done[i - 1]!.at > s.at) i--;
    done.splice(i, 0, s);
  }
  if (done.length > MAX_SEGMENTS) done = done.slice(done.length - MAX_SEGMENTS);
  return { state: { done, live: tx ? state.live : live, liveTx: tx ? live : state.liveTx, nextId }, settled };
}

/** The lines being spoken now, the earlier first. */
const lives = (s: Transcript): Line[] => (s.live && s.liveTx ? (s.live.at <= s.liveTx.at ? [s.live, s.liveTx] : [s.liveTx, s.live]) : s.live ? [s.live] : s.liveTx ? [s.liveTx] : []);

/** What was still being said, settled as it stands (the recogniser stopped). */
export function settleLive(s: Transcript): Transcript {
  const l = lives(s);
  if (!l.length) return s;
  return { done: s.done.concat(l.map((x, i) => ({ ...x, id: s.nextId + i, completed: true }))), live: null, liveTx: null, nextId: s.nextId + l.length };
}

/** What's drawn, given the view and the line limit (which counts settled lines: the live one is never trimmed). */
export function visibleSegments(state: Transcript, view: View, limit: number): Line[] {
  const now = lives(state);
  if (view === 'live') return now;
  const n = Number(limit) || 0;
  const done = n > 0 && state.done.length > n ? state.done.slice(state.done.length - n) : state.done;
  return view === 'done' || !now.length ? done : done.concat(now);
}

/** Everything transcribed: settled lines, then the live one. */
export function allSegments(state: Transcript): Line[] {
  const now = lives(state);
  return now.length ? state.done.concat(now) : state.done;
}

/** UTC clock time. */
export function formatClock(ms: number): string {
  const d = new Date(ms);
  return Number.isNaN(d.getTime()) ? '--:--:--' : d.toISOString().substring(11, 19);
}

/** A line as it's read: what was said, when, and by whom. */
export type Said = Pick<Line, 'at' | 'text' | 'tx'>;

/** The transcript as plain text, a line each, with the times if they're on screen; with the operator's own among them,
 * each line says which it is. */
export function toText(segments: Said[], timestamps: boolean): string {
  const marked = segments.some((s) => s.tx);
  return segments.map((s) => `${timestamps ? `[${formatClock(s.at)}] ` : ''}${marked ? (s.tx ? 'TX: ' : 'RX: ') : ''}${s.text}`).join('\n');
}

/** The saved file's name: who, where, in what mode, and over which span. */
export function saveFilename({ callsign, frequency, mode, from, to }: { callsign: string; frequency: number; mode: string; from: number; to: number }): string {
  const stamp = (ms: number) => {
    const d = new Date(ms);
    const iso = Number.isNaN(d.getTime()) ? new Date().toISOString() : d.toISOString();
    return iso.replace(/[:.]/g, '-').slice(0, -5);
  };
  const mhz = (Number(frequency) || 0) / 1e6;
  // (a portable call's "/" isn't allowed in a file's name)
  const call = String(callsign || '').trim().replace(/[^A-Za-z0-9_-]/g, '-') || 'UNKNOWN';
  return `${call}_${mhz.toFixed(3)}MHz_${String(mode || 'usb').toUpperCase()}_${stamp(from)}_to_${stamp(to)}.txt`;
}

/** How long since anything was heard: the only sign of life while nobody is speaking. */
export function formatSince(ms: number): string {
  const secs = Math.floor(Math.max(0, ms) / 1000);
  if (secs < 60) return `${secs}s`;
  return `${Math.floor(secs / 60)}m${String(secs % 60).padStart(2, '0')}s`;
}

// Whose turn it is on CW, read from the decoder's copy: a lamp for an operator who copies with the decoder, not by
// ear, and can't hear that an over has ended. It only says so: nothing here sends, or stops anything being sent.
//
// It's your turn when the other station has stopped AND said so: K, KN, BK, AGN, QRZ?, a "?", UP, a CQ ending on the
// caller's call, an answer to our CQ, or a report sent to us. Stopped without any of these, it's "not sure". An over
// for someone else is theirs: hold. The latest over is what counts: the text since we last sent, or since a long
// silence, split where an over ended.

import { wordKind } from './cwwords';
import type { Memory } from './cwmem';

/** What there is to send next: a memory of that kind is marked. */
export type Want = 'cq' | 'call' | 'exch' | 'tu' | 'again' | 'repeat' | 'type';

export type Turn =
  | { s: 'idle' }
  /** Someone is sending. */
  | { s: 'sending'; who: string }
  | { s: 'yours'; who: string; want: Want }
  /** Part of a call like yours, or yours with a letter wrong. */
  | { s: 'probably'; heard: string; want: Want }
  /** Not for you: for `who` ('' not known). */
  | { s: 'hold'; who: string }
  /** They listen up from their frequency, and you'd transmit on it. */
  | { s: 'up'; want: Want }
  /** Stopped, and nothing said whose turn it is. */
  | { s: 'unsure'; want: Want }
  | { s: 'bye'; who: string; want: Want }
  | { s: 'own' }
  /** Our over has ended: after a CQ or a call, how much of the wait is left (1 to 0). */
  | { s: 'waiting'; left: number }
  | { s: 'noreply'; want: Want };

/** Stopped: no keying for this long (and ten dits: a slow sender's gap between words is seven), or (keying not told: a weak note, noise) no new text for so long. The reader's
 * text comes every 2 s, so a shorter wait would call every reading's gap the end. */
export const QUIET_MS = 1000;
export const QUIET_TEXT_MS = 2600;
/** Stopped for this long with nothing said: not sure. */
export const UNSURE_MS = 4000;
/** An answer to a CQ or a call is waited for this long; then "no reply" shows this long. */
export const REPLY_MS = 8000;
const NOREPLY_MS = 20000;
/** Old news: whose turn it was isn't shown after this. */
export const STALE_MS = 45000;
/** Text after a silence this long is another over. */
const NEW_OVER_MS = 8000;
const KEEP_CHARS = 600;
/** Words under this sure ('0'..'9') throughout are noise. */
const SURE = '4';

/** What we last sent, as it matters to whoever answers. */
export type Ours = 'cq' | 'call' | 'over' | null;

export function oursOf(text: string, me: string): Ours {
  const w = text.toUpperCase().split(/\s+/).filter(Boolean);
  if (!w.length) return null;
  if (w.some((x) => x === 'CQ' || x === 'QRZ?' || x === 'QRZ')) return 'cq';
  // (just our call, or theirs and ours: a call to them)
  if (me && w.includes(me) && w.every((x) => x === 'DE' || x === 'K' || x === 'KN' || wordKind(x) === 'call')) return 'call';
  return 'over';
}

/** The words of the copy: prosigns as their letters (however the reader writes them), the stops of noise left out. */
export function wordsOf(text: string, sure = ''): string[] {
  const out: string[] = [];
  let at = 0;
  for (const raw of text.toUpperCase().split(' ')) {
    const s = sure.slice(at, at + raw.length);
    at += raw.length + 1;
    if (!raw) continue;
    if (s && [...s].every((d) => d < SURE)) continue;
    let w = raw.replace(/[<>.,;:!"]/g, '');
    if (w === '+') w = 'AR';
    else if (w === '=') w = 'BT';
    else if (w === '(') w = 'KN';
    // (a dit or two, a dah: static, and the "dit dit" after a 73)
    if (!w || /^[EIT]{1,2}$/.test(w)) continue;
    if (w === '?' && out.length && !out.at(-1)!.endsWith('?')) out[out.length - 1] += '?';
    else out.push(w);
  }
  return out;
}

const ENDS = new Set(['K', 'KN', 'BK', 'SK']);
const isCall = (w: string) => wordKind(w) === 'call';
/** A call without its /P, /QRP or DL/. */
const base = (c: string) =>
  c
    .split('/')
    .filter((p) => /\d/.test(p) && /[A-Z]/.test(p))
    .sort((a, b) => b.length - a.length)[0] ?? c;
const same = (a: string, b: string) => !!a && !!b && base(a) === base(b);

/** One letter wrong, missing or added. */
function near(a: string, b: string): boolean {
  if (Math.abs(a.length - b.length) > 1 || a === b) return false;
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  let j = 0;
  while (j < a.length - i && j < b.length - i && a[a.length - 1 - j] === b[b.length - 1 - j]) j++;
  return Math.max(a.length, b.length) - i - j <= 1;
}

/** A call asked for with a "?" ("M9P?", "M9?SY", "?PSY"): could it be ours. */
function partOf(asked: string, me: string): boolean {
  const parts = asked.split(/\?+/).filter(Boolean);
  if (!parts.length || parts.join('').length < 2) return false;
  let at = 0;
  for (const p of parts) {
    const i = me.indexOf(p, at);
    if (i < 0) return false;
    at = i + p.length;
  }
  return true;
}

/** The copy as overs: each ends with its K, KN, BK or SK (several together end one; the first may start with a BK; the
 * call after an SK is still of its over). */
export function overs(words: string[]): string[][] {
  const out: string[][] = [];
  let cur: string[] = [];
  for (const [i, w] of words.entries()) {
    if (ENDS.has(w)) {
      if (w === 'BK' && i === 0 && words.length > 1) cur.push(w);
      else if (w === 'SK' && words[i + 1] === 'DE') cur.push(w);
      else if (cur.length || !out.length) {
        cur.push(w);
        out.push(cur);
        cur = [];
      } else out.at(-1)!.push(w);
    } else cur.push(w);
  }
  if (cur.length) out.push(cur);
  return out;
}

export interface Reading {
  /** The over is over by its words: what the lamp is once they've stopped; null, nothing said. */
  turn: Turn | null;
  /** Who is sending ('' not known). */
  who: string;
  /** Meant for us, or anyone (a CQ): silence after it is worth a "not sure". */
  forUs: boolean;
}

/** The latest over read. `ours` is what we sent just before it (null: we haven't, on this copy). */
export function read(words: string[], at: { me: string; their: string; ours: Ours; split: boolean }): Reading {
  const { me, their, ours, split } = at;
  const all = overs(words);
  let who = '';
  let to = '';
  let mineBefore = false;
  let last: Reading = { turn: null, who: '', forUs: false };
  for (const [n, w] of all.entries()) {
    // (unnamed: to us if it follows our sending, or their over to us, which we haven't answered)
    const engaged: boolean = n === 0 ? ours !== null : mineBefore;
    const done = ENDS.has(w.at(-1)!);
    const de = w.lastIndexOf('DE');
    const calls = w.filter(isCall);
    const cqAt = w.findLastIndex((x) => x === 'CQ' || x === 'QRZ' || x === 'QRZ?');
    let from = de >= 0 && w[de + 1] && isCall(w[de + 1]!) ? w[de + 1]! : '';
    let dest = '';
    if (cqAt >= 0) from ||= w.slice(cqAt + 1).find(isCall) ?? w.slice(0, cqAt).findLast(isCall) ?? '';
    else dest = (de >= 0 ? w.slice(0, de).findLast(isCall) : w.find((x) => isCall(x) && !same(x, from))) ?? '';
    // (after our CQ, a call with nobody else's is the caller's)
    if (cqAt < 0 && ours === 'cq' && n === 0 && !from && dest && !same(dest, me) && calls.every((c) => same(c, dest))) [from, dest] = [dest, ''];
    // (their own call only: from them)
    if (cqAt < 0 && !from && dest && same(dest, their) && !same(dest, me)) [from, dest] = [dest, ''];
    const named = !!from || !!dest || cqAt >= 0;
    if (named) [who, to] = [from, dest];
    else if (n > 0 && !mineBefore) [who, to] = [to, who]; // (the other of the two)
    if (same(who, me)) who = '';

    const tail = w.filter((x) => !ENDS.has(x)).at(-1) ?? '';
    const reports = w.some((x) => wordKind(x) === 'report');
    const mine: boolean = same(to, me) || (!to && (engaged || (!!their && same(who, their) && cqAt < 0)));
    mineBefore = mine && cqAt < 0;
    const bye = w.includes('SK') || w.slice(-4).includes('73');
    const up = /^UP\d*$/.test(tail) || /^UP\d*$/.test(w.filter((x) => !ENDS.has(x)).at(-2) ?? '');
    const yours = (want: Want): Turn => (up && !split ? { s: 'up', want } : { s: 'yours', who, want });
    // (asked for with a "?": a call in part, ours or someone else's)
    const asked = w.find((x) => x.includes('?') && /^[A-Z0-9/?]*\d?[A-Z0-9/?]*$/.test(x) && !/^(QR[A-Z]|QS[A-Z]|AGN|HW|CPY|HWCPY|NAME|QTH|RST|NR|UR|OK|CFM|DE|PSE)?\?+$/.test(x) && !/^\?+$/.test(x));
    const garbled = calls.find((c) => !!me && near(base(c), me) && !same(c, their) && !same(c, from));

    let turn: Turn | null = null;
    let forUs = mine || cqAt >= 0;
    if (cqAt >= 0) {
      const ended = done || up || /\?$/.test(w[cqAt]!) || (!!tail && (isCall(tail) || tail === 'TEST' || tail === 'CQ') && !!who);
      if (ended && !(tail === 'DE')) turn = yours('call');
    } else if (same(to, me) || (mine && !asked)) {
      const again = /^(AGN|PSE)\??$/.test(tail) || (tail.endsWith('?') && !asked);
      if (bye) turn = { s: 'bye', who, want: 'tu' };
      else if (again) turn = { s: 'yours', who, want: ours === 'call' ? 'call' : 'repeat' };
      else if (ours === 'cq' && who && !reports && n === 0) {
        // (an answer to our CQ: a call, sent once or twice)
        turn = { s: 'yours', who, want: 'exch' };
      } else if (reports && (ours === 'over' || !done)) {
        // (a contest's exchange back: TU. A ragchew's report, among the rest of an over: whatever comes next)
        turn = { s: 'yours', who, want: ours !== 'over' ? 'exch' : w.length <= 7 ? 'tu' : 'type' };
      }
      else if (/^(TU|TNX|TKS)$/.test(tail) || (w[0] === 'TU' && ours === 'over' && w.length <= 3)) turn = { s: 'bye', who, want: 'tu' };
      else if (done) turn = { s: 'yours', who, want: ours === 'over' ? 'type' : 'exch' };
    } else if (asked && me) {
      if (partOf(asked, me)) turn = { s: 'probably', heard: asked, want: 'call' };
      else turn = { s: 'hold', who: asked };
      forUs = false;
    } else if (garbled && (done || reports)) {
      turn = { s: 'probably', heard: garbled, want: 'call' };
    } else if (to && (done || reports || tail === 'TU')) {
      turn = { s: 'hold', who: to };
    } else if (done && who) turn = { s: 'hold', who: '' };
    else if (up) turn = yours('call');
    last = { turn, who: named || engaged ? who : '', forUs };
  }
  return last;
}

/** What the copy and our sending come to, kept as they come (one for each CW decoder). */
export class CwOver {
  private text = '';
  private sure = '';
  private pend = '';
  private pendSure = '';
  private grewAt = -Infinity;
  /** Keying last heard, ms (−Infinity: none, or not told). */
  private keyAt = -Infinity;
  private need = QUIET_MS;
  /** What we sent last ('' by a paddle: not known); null: nothing. */
  private our: string | null = null;
  private ownUntil = -Infinity;
  private keyed = false;
  /** What was being read as we stopped sending: of before it, so not of their answer. */
  private skip = '';
  /** Characters let go of so far, ahead of `text`. */
  private gone = 0;

  constructor(private readonly now: () => number) {}

  /** A retune, or the text cleared: what was heard is of another station. */
  reset(): void {
    this.gone += this.text.length;
    this.text = this.sure = this.pend = this.pendSure = this.skip = '';
    this.grewAt = this.keyAt = -Infinity;
    this.our = null;
    if (!this.sending()) this.ownUntil = -Infinity;
  }

  /** The reader's text: what's settled since last time, and what may still change. */
  take(settled: string, sure: string, pending: string, pendingSure: string): void {
    if (this.sending()) {
      this.skip = pending;
      return;
    }
    if (this.skip.trim()) {
      const s = this.skip.trim();
      if (settled.trimStart().startsWith(s)) {
        const cut = settled.indexOf(s) + s.length;
        settled = settled.slice(cut);
        sure = sure.slice(cut);
        this.skip = '';
      } else if (pending.trimStart().startsWith(s) && !settled.trim()) {
        const cut = pending.indexOf(s) + s.length;
        pending = pending.slice(cut);
        pendingSure = pendingSure.slice(cut);
      } else this.skip = '';
    }
    const now = this.now();
    const was = (this.text + this.pend).trim();
    const next = (this.text + settled + pending).trim();
    if (next !== was) {
      if (wordsOf(settled + pending, sure + pendingSure).length) {
        if (now - this.grewAt > NEW_OVER_MS && this.text && !this.pend.trim()) {
          this.gone += this.text.length;
          this.text = this.sure = '';
        }
        this.grewAt = now;
      }
    }
    this.gone += Math.max(0, this.text.length + settled.length - KEEP_CHARS);
    this.text = (this.text + settled).slice(-KEEP_CHARS);
    this.sure = (this.sure + sure.padEnd(settled.length, '9')).slice(-KEEP_CHARS);
    this.pend = pending;
    this.pendSure = pendingSure;
  }

  /** What's heard since we last sent (or a long silence): settled, and what may still change; `from` counts on, so that
   * what was seen already can be told. */
  heard(): { text: string; sure: string; pending: string; pendingSure: string; from: number } {
    return { text: this.text, sure: this.sure, pending: this.pend, pendingSure: this.pendSure, from: this.gone };
  }

  /** The keying at the note heard: how long since its last dit or dah, ms (NaN: not told), and the dit's length. */
  keying(quietMs: number, ditMs = 0): void {
    this.need = Math.max(QUIET_MS, 10 * ditMs);
    if (Number.isFinite(quietMs) && !this.sending()) this.keyAt = this.now() - quietMs;
  }

  /** We send `text`, until `untilMs`. */
  sent(text: string, untilMs: number): void {
    // (typed on in the same over: "CQ CQ" then "DE M0ABC K" is still a CQ)
    const before = this.sending() ? (this.our ?? '') : '';
    this.begin();
    this.our = `${before} ${text}`.slice(-KEEP_CHARS);
    this.ownUntil = Math.max(untilMs, this.now());
  }

  /** Our sending was stopped short. */
  stopped(): void {
    this.ownUntil = Math.min(this.ownUntil, this.now());
  }

  /** The transmitter keyed by any means (a paddle: what it sends isn't known). */
  setKeyed(on: boolean): void {
    if (on === this.keyed) return;
    if (on) {
      if (!this.sending()) {
        this.begin();
        this.our = '';
      }
    } else this.ownUntil = Math.max(this.ownUntil, this.now());
    this.keyed = on;
  }

  private begin(): void {
    if (this.sending()) return;
    this.skip = this.pend;
    this.gone += this.text.length;
    this.text = this.sure = this.pend = this.pendSure = '';
    this.grewAt = this.keyAt = -Infinity;
  }

  private sending(): boolean {
    return this.keyed || this.now() < this.ownUntil;
  }

  turn(at: { me: string; their: string; split: boolean }): Turn {
    const now = this.now();
    if (this.sending()) return { s: 'own' };
    const me = at.me.toUpperCase();
    const ours: Ours = this.our === null ? null : (oursOf(this.our, me) ?? 'over');
    const words = wordsOf(this.text + this.pend, this.sure + this.pendSure);
    const keyed = now - this.keyAt;
    if (!words.length) {
      if (keyed < this.need && this.keyAt > this.ownUntil) return { s: 'sending', who: '' };
      const since = now - this.ownUntil;
      if (ours === null || since > REPLY_MS + NOREPLY_MS) return { s: 'idle' };
      if (since < REPLY_MS) return { s: 'waiting', left: 1 - since / REPLY_MS };
      return ours === 'over' ? { s: 'idle' } : { s: 'noreply', want: ours };
    }
    const r = read(words, { me, their: at.their.toUpperCase(), ours, split: at.split });
    const grew = now - this.grewAt;
    // (keying heard since the text last grew hasn't been read yet: they're still going)
    const quiet = this.keyAt > this.grewAt - 2000 ? (keyed >= this.need ? Math.max(keyed, 0) : 0) : grew >= QUIET_TEXT_MS ? grew : 0;
    const stopped = Math.max(quiet, grew >= QUIET_TEXT_MS && keyed >= this.need ? grew : 0);
    if (!stopped) {
      // (who, from what is settled: a call still being read changes as it comes)
      const settled = read(wordsOf(this.text.replace(/\S+$/, ''), this.sure), { me, their: at.their.toUpperCase(), ours, split: at.split });
      return { s: 'sending', who: settled.who };
    }
    if (stopped > STALE_MS) return { s: 'idle' };
    if (r.turn) return r.turn;
    if (stopped < UNSURE_MS) return { s: 'sending', who: r.who };
    return r.forUs ? { s: 'unsure', want: 'again' } : { s: 'idle' };
  }
}

/** The memory to send for it: what a message sends says what it is. −1: none. */
export function memoryFor(list: Memory[], want: Want): number {
  const has = (t: string, m: string) => new RegExp(`\\{${m}\\}`, 'i').test(t);
  const is: Record<Want, (t: string) => boolean> = {
    cq: (t) => /^\s*CQ\b/i.test(t),
    call: (t) => /^\s*((\{CALL\}\s+)?DE\s+)?\{MYCALL\}(\s+\{MYCALL\})*\s*K?\s*$/i.test(t),
    exch: (t) => has(t, 'CALL') && (has(t, 'RST') || has(t, 'AUTORST')),
    tu: (t) => /^\s*(\{CALL\}\s+)?(TU|TNX|73)\b/i.test(t) || /\b73\b/.test(t),
    again: (t) => /^\s*AGN\b/i.test(t),
    repeat: (t) => !has(t, 'CALL') && !/^\s*(TU|CQ)\b/i.test(t) && (has(t, 'RST') || has(t, 'AUTORST') || has(t, 'NR')),
    type: () => false,
  };
  return list.findIndex((m) => m.text.trim() !== '' && is[want](m.text));
}

/** The lamp's words, and what it means. `key`: the marked memory, its key and label ('' none). */
export function say(t: Turn, key: string): { mark: string; text: string; title: string } {
  const then = key ? ` · ${key}` : '';
  switch (t.s) {
    case 'idle':
      return { mark: '○', text: 'Listening', title: 'Nothing heard lately' };
    case 'sending':
      return { mark: '≋', text: t.who ? `${t.who} sending` : 'Sending', title: 'Someone is sending' };
    case 'yours':
      return { mark: '▶', text: `Your turn${then || ' · type'}`, title: `${t.who || 'They'} stopped, and it’s your turn to send` };
    case 'probably':
      return { mark: '▶', text: `You? ${t.heard}${then}`, title: `“${t.heard}” is like your call` };
    case 'hold':
      return { mark: '⏸', text: t.who ? `Hold · ${t.who}` : 'Hold', title: `Not your turn: the over was for ${t.who || 'another station'}` };
    case 'up':
      return { mark: '⇡', text: 'UP · no split', title: 'They listen above their frequency, and you’d transmit on it: turn on Split first' };
    case 'unsure':
      return { mark: '?', text: `Not sure${then}`, title: 'They’ve stopped, and nothing read said whose turn it is' };
    case 'bye':
      return { mark: '✓', text: `73 · log it${then}`, title: `${t.who || 'They'} signed off` };
    case 'own':
      return { mark: '●', text: 'You’re sending', title: 'Your over' };
    case 'waiting':
      return { mark: '◔', text: 'Listening for a reply', title: 'Your over has ended' };
    case 'noreply':
      return { mark: '○', text: `No reply${then}`, title: 'Nothing read since you called' };
  }
}

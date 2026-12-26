// The log's entry filled in from what's read (CW, RTTY, PSK), so that a QSO is logged with nothing typed: the call of
// who answers our CQ, or of who calls CQ; then the report and exchange they send us. It fills only what's empty, or
// what it filled itself: what the operator types stays. It never sends, and never logs: both stay a key pressed.

import { create } from 'zustand';
import * as ticker from './ticker';
import * as LB from './logbook';
import * as M from './cwmem';
import * as P from './prefs';
import * as cty from './cty';
import { loadStation } from './station';
import { near } from './rttyseq';
import { callersIn, exchangeIn, runnerIn, type Found, type Known, type Text } from './callerid';

export type Side = 'run' | 'answer';
/** A pause this long is an over's end (unless it stopped after a DE or a CQ). */
export const PAUSE_MS = 1000;
/** A word still being read counts once nothing has been added to it for so long (CW comes in lumps, two seconds apart). */
const SETTLED_MS = 700;
const SETTLED_CW_MS = 3000;
/** Tuned this far from a station being worked, it's given up. */
const LEFT_HZ = 500;
/** An over is read from its last so many characters. */
const OVER_CHARS = 600;
/** A call heard is offered for this long; so many of them. */
export const KEEP_MS = 180_000;
export const MOST = 5;

type Line = Text & { atMs: number; tx?: { sent: number } };
/** What it reads: a decoder's lines, ours among them. CW's text comes in lumps, late, and some of it on the line before
 * our own: `cw` has what's heard since we last sent (cwturn.ts). */
export interface Source {
  get(): { lines: readonly Line[] };
  /** Its digits for how sure, as the others' (RTTY's: a perfect signal's are 4). */
  sure?: (digits: string) => string;
  cw?: { heard(): { text: string; sure: string; pending: string; pendingSure: string; from: number } };
}
export type Field = 'RST_RCVD' | 'SRX_STRING' | 'NAME' | 'QTH';

export interface Env {
  now(): number;
  on(): boolean;
  side(): Side;
  me(): string;
  /** Where it listens: the dial and the place in the audio, Hz. A move by more than `sameHz` is to another station. */
  hz(): number;
  sameHz: number;
  /** Transmitting now (a paddle leaves no line of ours). */
  keyed(): boolean;
  known: Known;
  getCall(): string;
  setCall(c: string): void;
  /** `v` into the entry's field, where it's empty or still `was` (what was filled in before). */
  fill(f: Field, v: string, was: string): void;
  contest(): boolean;
}

export interface Seen extends Found {
  at: number;
}

/** An over, and when more of it last came. */
type Timed = Text & { at: number };

/** RTTY's digits for how sure: by what it reads right, at every level (2 and up: no call misread down to -6 dB). */
export const rttySure = (digits: string): string => digits.replace(/\d/g, (d) => '0368999999'[Number(d)]!);

/** What a line has that it hadn't: its end, whether or not its start was cut off since; '' if some was taken back. */
export function added(was: string, is: string): string {
  if (is.startsWith(was)) return is.slice(was.length);
  const tail = was.slice(-40);
  const i = tail.length === 40 ? is.lastIndexOf(tail) : -1;
  return i < 0 ? '' : is.slice(i + 40);
}

export class AutoFill {
  private overs: Timed[] = [];
  /** Each line as it was read (by when it started); CW's text: how far, what wasn't settled there, and as it was. */
  private read = new Map<number, string>();
  private cwFrom = 0;
  private cwSkip = '';
  private cwWas = '';
  private txKey: string;
  private grewAt = 0;
  private hz: number;
  /** We've sent since the call was filled in or typed; we've sent on this frequency (a call by itself is then an answer
   * to us). */
  private called = false;
  private sentHere = false;
  private wasKeyed = false;
  /** The call as it was last looked at; what was filled in, and where. */
  private call: string;
  private mine: Partial<Record<Field | 'CALL', string>> = {};
  private callHz = 0;
  /** The station last worked (or wiped) here: its next CQ isn't filled in again. */
  private done = '';
  private seen: Seen[] = [];
  private looked = '';
  private subs = new Set<() => void>();
  private off: () => void;

  constructor(
    private readonly src: Source,
    private readonly env: Env,
  ) {
    this.hz = env.hz();
    this.call = env.getCall();
    this.txKey = this.lastTx();
    this.forget();
    this.off = ticker.every(200, () => this.look());
  }

  /** The calls heard: those answering us, or calling CQ; the newest first. */
  get = (): Seen[] => this.seen;
  subscribe = (f: () => void): (() => void) => {
    this.subs.add(f);
    return () => void this.subs.delete(f);
  };
  /** One of them, clicked: the call box's, with its exchange to come. */
  pick(call: string): void {
    this.env.setCall(call);
    this.follow();
    this.mine.CALL = call;
    this.callHz = this.env.hz();
  }
  /** The other side of a QSO: who was heard as the one isn't the other. */
  sideChanged(): void {
    this.forget();
    this.show([]);
  }
  close(): void {
    this.off();
    this.subs.clear();
  }

  /** What's been read is of before: not read again. */
  private forget(): void {
    this.overs = [];
    for (const l of this.src.get().lines) this.read.set(l.atMs, l.text);
    const h = this.src.cw?.heard();
    if (h) [this.cwFrom, this.cwSkip] = [h.from + h.text.length, h.pending.trim()];
  }
  /** Our last over that went out (one refused didn't). */
  private lastTx(): string {
    const l = this.src.get().lines.findLast((x) => x.tx && x.tx.sent > 0);
    return l ? `${l.atMs}:${l.text.length}` : '';
  }
  private show(s: Seen[]): void {
    if (!s.length && !this.seen.length) return;
    this.seen = s;
    for (const f of this.subs) f();
  }

  look(): void {
    const { env } = this;
    const now = env.now();
    const hz = env.hz();
    if (Math.abs(hz - this.hz) > env.sameHz) {
      // (another station's place: those of this one gone, with the call it filled in, unless it's being worked close by)
      this.hz = hz;
      this.done = '';
      this.sentHere = false;
      this.forget();
      this.show([]);
      if (this.mine.CALL && env.getCall() === this.mine.CALL && (!this.called || Math.abs(hz - this.callHz) > LEFT_HZ)) {
        this.clear();
        env.setCall('');
      }
    }
    this.follow();
    this.take(now);
    if (this.seen.some((s) => now - s.at > KEEP_MS)) this.show(this.seen.filter((s) => now - s.at <= KEEP_MS));
    const text = this.words(now);
    const me = env.me();
    // (nothing new, nothing to look for)
    const key = JSON.stringify([text.map((o) => o.text), me, this.call, this.called, this.sentHere, env.on(), env.side(), env.contest()]);
    if (!text.length || key === this.looked) return;
    this.looked = key;
    this.calls(text, me);
    if (env.on() && this.call) this.exchange(text, me);
  }

  /** The call box: emptied (logged, wiped) or another's. */
  private follow(): void {
    const c = this.env.getCall();
    if (c === this.call) return;
    const was = this.call;
    this.call = c;
    // (a letter put right: the same station)
    if (c && was && near(c, was)) return;
    this.called = false;
    this.clear();
    if (!c) {
      this.done = was;
      this.mine = {};
      this.forget();
      if (this.seen.some((s) => s.call === was)) this.show(this.seen.filter((s) => s.call !== was));
    }
  }
  /** What was filled in of the last station, out again. */
  private clear(): void {
    for (const f of ['RST_RCVD', 'SRX_STRING', 'NAME', 'QTH'] as const) {
      const was = this.mine[f];
      if (was) this.env.fill(f, '', was);
      delete this.mine[f];
    }
  }

  /** The text read since our last over, by overs. */
  private take(now: number): void {
    const key = this.lastTx();
    const keyed = this.env.keyed();
    if ((key !== this.txKey && key) || (keyed && !this.wasKeyed)) {
      this.forget();
      this.sentHere = true;
      if (this.call) this.called = true;
    }
    this.txKey = key;
    this.wasKeyed = keyed;
    if (this.src.cw) return this.takeCw(this.src.cw.heard(), now);
    const { lines } = this.src.get();
    const from = lines.findLastIndex((l) => l.tx) + 1;
    for (const l of lines.slice(from)) {
      const was = this.read.get(l.atMs);
      if (l.text === was) continue;
      this.read.set(l.atMs, l.text);
      const more = added(was ?? '', l.text);
      if (!more) continue;
      const last = this.overs.at(-1);
      const cut = !last || was === undefined || (now - this.grewAt >= PAUSE_MS && !/\b(DE|CQ)\s*$/i.test(last.text));
      if (cut) this.overs.push({ text: '', sure: '', at: now });
      const o = this.overs.at(-1)!;
      o.sure = (o.sure + (this.src.sure ?? String)(l.sure.slice(-more.length).padEnd(more.length, '9'))).slice(-OVER_CHARS);
      o.text = (o.text + more).slice(-OVER_CHARS);
      this.grewAt = o.at = now;
    }
    if (this.overs.length > 12) this.overs.splice(0, this.overs.length - 12);
    if (this.read.size > 600) for (const k of [...this.read.keys()].slice(0, 300)) this.read.delete(k);
  }

  /** CW's: all since our last over as one (its lumps don't show where one ended). */
  private takeCw(h: { text: string; sure: string; pending: string; pendingSure: string; from: number }, now: number): void {
    const all = h.text + h.pending;
    // (from where it was last forgotten, without what wasn't settled there: if it has come to something else, or to
    // nothing, all of it is new)
    let i = Math.max(0, this.cwFrom - h.from);
    if (this.cwSkip) {
      const rest = all.slice(i);
      const lead = rest.length - rest.trimStart().length;
      if (rest.startsWith(this.cwSkip, lead)) {
        i += lead + this.cwSkip.length;
        while (i < all.length && all[i] !== ' ') i++;
      } else if (rest.trim()) this.cwSkip = '';
    }
    const text = all.slice(i);
    if (text !== this.cwWas) this.grewAt = now;
    this.cwWas = text;
    const sure = (h.sure.padEnd(h.text.length, '9') + h.pendingSure.padEnd(h.pending.length, '0')).slice(i);
    this.overs = text.trim() ? [{ text, sure, at: this.grewAt }] : [];
  }

  /** The overs with whole words only. */
  private words(now: number): Timed[] {
    const out = this.overs.map((o) => ({ ...o }));
    const l = out.at(-1);
    if (l && now - this.grewAt < (this.src.cw ? SETTLED_CW_MS : SETTLED_MS)) l.text = l.text.replace(/\S+$/, '');
    return out.filter((o) => o.text.trim() && now - o.at <= KEEP_MS);
  }

  private calls(text: Timed[], me: string): void {
    const { env } = this;
    const run = env.side() === 'run';
    const all: Seen[] = [];
    for (const t of text) {
      const r = run ? null : runnerIn(t, me, env.known);
      for (const f of run ? callersIn(t, me, env.known) : r ? [r] : []) {
        if (f.call !== me) all.push({ ...f, at: t.at });
      }
    }
    if (!all.length) return;
    // (to choose from: the newest first, a misread one replaced by its better reading)
    let seen = this.seen;
    for (const f of all) {
      const same = seen.find((s) => s.call === f.call);
      if (same && f.at <= same.at && (same.solid || !f.solid)) continue;
      if (!same && !f.solid && seen.some((s) => near(s.call, f.call) && s.solid)) continue;
      seen = [{ ...f, solid: f.solid || !!same?.solid }, ...seen.filter((s) => s.call !== f.call && !(near(s.call, f.call) && !s.solid))].slice(0, MOST);
    }
    if (seen !== this.seen) this.show(seen);
    if (!env.on() || (run && !this.sentHere)) return;
    const had = env.getCall();
    if (had && had !== this.mine.CALL) return;
    // Who's worked: the first to answer us; the last to call CQ. Once we've sent to them, only their call read better.
    const f = this.called ? all.findLast((x) => near(x.call, had) && x.listed && !env.known.listed(had)) : run ? all.find((x) => x.solid) : all.findLast((x) => x.solid && x.call !== this.done);
    if (!f?.solid || f.call === had) return;
    if (had && !near(had, f.call)) this.clear();
    this.mine.CALL = this.call = f.call;
    this.callHz = env.hz();
    env.setCall(f.call);
  }

  private exchange(text: Text[], me: string): void {
    const { env } = this;
    // (a runner's exchange before we've called is another's)
    if (env.side() === 'answer' && !this.called) return;
    // (the last that says whose it is; else the first: what follows may be anyone's)
    const all = text.flatMap((t) => exchangeIn(t, me, this.call) ?? []);
    const h = all.findLast((x) => x.named) ?? all[0];
    if (!h) return;
    // (a contest's "449" by itself: their number, the 599 before it missed)
    const lone = env.contest() && !h.exch && h.rst !== '599';
    if (!lone) this.put('RST_RCVD', h.rst);
    if (env.contest()) this.put('SRX_STRING', lone ? h.rst : h.exch);
    else {
      this.put('NAME', h.name);
      this.put('QTH', h.qth);
    }
  }
  /** Once for each reading: what the operator then changes or deletes isn't put back. */
  private put(f: Field, v: string): void {
    const was = this.mine[f] ?? '';
    if (!v || v === was) return;
    this.mine[f] = v;
    this.env.fill(f, v, was);
  }
}

// ---------------------------------------------------------------------------------------------------------------
// On the page

const prefSubs = new Set<() => void>();
/** A change of its settings, told to every place that shows them. */
export const onPrefs = (f: () => void): (() => void) => {
  prefSubs.add(f);
  return () => void prefSubs.delete(f);
};
export function prefsChanged(): void {
  for (const f of prefSubs) f();
}

/** What's received with "log here" on (the CW, RTTY or PSK window's own boxes, no log window). */
export interface Received {
  RST_RCVD: string;
  SRX_STRING: string;
}
const NOTHING: Received = { RST_RCVD: '', SRX_STRING: '' };
/** By call box (CW's, RTTY's, PSK's: M.ownerOf). */
export const useReceived = create<Record<string, Received>>(() => ({}));
export const receivedBy = (all: Record<string, Received>, owner: string): Received => all[owner] ?? NOTHING;
export const setReceived = (owner: string, p: Partial<Received>): void => useReceived.setState((s) => ({ [owner]: { ...receivedBy(s, owner), ...p } }));

let listed: { a: readonly string[]; b: readonly string[]; set: Set<string> } | null = null;
/** In the logs or the Super Check Partial list. */
function isListed(call: string): boolean {
  const s = LB.useLog.getState();
  if (listed?.a !== s.lookup.calls || listed.b !== s.scp) listed = { a: s.lookup.calls, b: s.scp, set: new Set([...s.lookup.calls, ...s.scp]) };
  return listed.set.has(call);
}

/** What it runs with on the page: `book`'s call box; `can`: this window is the one that transmits. */
export function pageEnv(at: { book: () => M.Book; hz: () => number; sameHz: number; keyed: () => boolean; can: () => boolean }): Env {
  const draft = () => LB.useLog.getState().draft;
  return {
    now: () => Date.now(),
    on: () => P.get('logFill') && at.can(),
    side: () => P.get('logSide'),
    me: () => (loadStation().call || (LB.activeBook(LB.useLog.getState())?.station_call ?? '')).toUpperCase(),
    hz: at.hz,
    sameHz: at.sameHz,
    keyed: at.keyed,
    known: { listed: isListed, country: (c) => (cty.lookup(c) ? true : cty.entities().length ? false : null) },
    getCall: () => M.getCall(at.book()),
    setCall: (c) => M.setCall(c, at.book()),
    // (the log's entry, and the window's own boxes for "log here": each where it's empty, or still as filled in)
    fill(f, v, was) {
      const open = (is: string) => is !== v && (is.trim() === '' || (was !== '' && is === was));
      if (!draft().editing && open(draft().f[f] ?? '')) LB.setField(f, v);
      if (f !== 'RST_RCVD' && f !== 'SRX_STRING') return;
      const owner = M.ownerOf(at.book());
      if (open(receivedBy(useReceived.getState(), owner)[f])) setReceived(owner, { [f]: v });
    },
    contest: () => LB.isContest(LB.activeBook(LB.useLog.getState())),
  };
}

/** The memory Enter sends in the log's entry (ESM): running, the first three (CQ, the exchange, TU); answering, our
 * call, then our exchange (with our call, as search and pounce has it, else the plain one). -1: there's none. */
export function esmSlot(list: readonly M.Memory[], side: Side, step: 'cq' | 'call' | 'exch'): number {
  if (side === 'run') return { cq: 0, call: 1, exch: 2 }[step];
  const has = (t: string, m: string) => t.toUpperCase().includes(`{${m}}`);
  const rst = (t: string) => has(t, 'RST') || has(t, 'AUTORST');
  if (step === 'cq') return -1;
  if (step === 'call') return list.findIndex((m) => has(m.text, 'MYCALL') && /^(DE|PSE|K|KN|\s)*$/i.test(m.text.replace(/\{(MYCALL|CALL|NL)\}/gi, ' ')));
  const i = list.findIndex((m) => rst(m.text) && has(m.text, 'MYCALL') && !/^\s*CQ\b/i.test(m.text));
  return i >= 0 ? i : list.findIndex((m) => rst(m.text) && has(m.text, 'CALL'));
}

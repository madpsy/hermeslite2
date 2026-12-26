// RTTY QSOs worked by themselves, on the clock: what a decoder reads put through rttyseq.ts over by over, and what it
// says sent, with the operator's own memories (their CQ, exchange, TU…). Nothing goes out until Run CQ or Answer is
// clicked; it stops when the operator sends, halts or retunes, when the window closes, when sending fails, and after a
// number of CQs or calls with no answer. One per decoder window.

import * as ticker from './ticker';
import * as LB from './logbook';
import * as LF from './logfields';
import * as M from './cwmem';
import { loadStation } from './station';
import { wordKind } from './cwwords';
import { SAME_HZ, type RttyInstance, type RttyLine, type RttyState } from './decoders/rtty';
import { near, RttySeq, readOver, wordsOf, type Act, type Got, type Kind, type Phase } from './rttyseq';

/** How long to wait for an answer, ms from the end of our over (or of the last one heard). */
export const WAIT_MS: Record<Exclude<Phase, 'idle'>, number> = { cq: 6000, calling: 7000, exchange: 9000, busy: 15000 };
/** An over has ended: the signal gone this long, or (still there) nothing more read for so long. */
export const GONE_MS = 700;
export const NO_MORE_MS = 3000;
/** A signal with nothing read of it (a carrier) holds the wait this long at most. */
const HOLD_MS = 20000;
/** A CQ heard is offered to answer for this long. */
export const CQ_FRESH_MS = 180_000;

export interface Cq {
  call: string;
  /** Its higher tone, Hz in the audio. */
  hz: number;
  at: number;
}

export interface AutoState {
  phase: Phase;
  running: boolean;
  their: string;
  other: string;
  got: Got;
  cqs: number;
  tries: number;
  /** QSOs logged since it was started. */
  done: number;
  /** Why it stopped, or what it last did. */
  note: string;
  /** A QSO sent and received but not confirmed: the operator's to log. */
  unconfirmed: { call: string; got: Got } | null;
  /** The newest CQ heard. */
  cq: Cq | null;
}

export interface Env {
  now(): number;
  me(): string;
  /** The logbook's contest wants more than a report. */
  needExch(): boolean;
  keepOn(): boolean;
  dialHz(): number;
  /** The message of a kind, for `call`: its text, or why there's none. */
  text(kind: Kind, call: string): { text: string } | { why: string };
  log(call: string, got: Got): Promise<boolean>;
}

const IDLE: AutoState = { phase: 'idle', running: false, their: '', other: '', got: { rst: '', exch: '', name: '', qth: '' }, cqs: 0, tries: 0, done: 0, note: '', unconfirmed: null, cq: null };

/** The newest CQ in what was read ("CQ TEST K1ABC", "TU K1ABC TEST"): its caller; null, none finished. */
export function lastCq(text: string): string | null {
  const f = wordsOf(text.replace(/\S+$/, '').slice(-240), '').map((x) => x.w);
  for (let i = f.length - 1; i >= 0; i--) {
    if (wordKind(f[i]!) !== 'call') continue;
    let j = i - 1;
    // (its repeats, and what stands between a CQ and the call: TEST, DX, DE, a continent)
    while (j >= 0 && (f[j] === f[i] || (/^(TEST|DX|DE|CONTEST|RTTY|[A-Z]{2})$/.test(f[j]!) && f[j] !== 'CQ' && f[j] !== 'TU'))) j--;
    if (j >= 0 && /^(CQ|QRZ\??)$/.test(f[j]!)) return f[i]!;
    if (j >= 0 && f[j] === 'TU' && /^(TEST|CQ|QRZ\??)$/.test(f[i + 1] ?? '')) return f[i]!;
  }
  return null;
}

export class RttyAuto {
  private st: AutoState = IDLE;
  private seq: RttySeq | null = null;
  private subs = new Set<() => void>();
  private offs: (() => void)[];
  /** Read so far: the line, and how much of it. */
  private mark = { atMs: 0, len: 0 };
  private seenText = '';
  private grewAt = 0;
  /** The signal last there, and the wait's start. */
  private lockAt = 0;
  private from = 0;
  /** Our over is going out. */
  private sending = false;
  private begun = false;
  private hz: number | undefined;
  private dial = 0;

  constructor(
    private readonly inst: Pick<RttyInstance, 'get' | 'subscribe' | 'send' | 'end' | 'halt'> & { opts: { markHz: number } },
    private readonly env: Env,
  ) {
    this.offs = [inst.subscribe(() => this.look()), ticker.every(200, () => this.look())];
  }

  get = (): AutoState => this.st;
  subscribe = (f: () => void): (() => void) => {
    this.subs.add(f);
    return () => this.subs.delete(f);
  };

  /** Call CQ, on the receiver's own tones whoever answers. */
  run(): void {
    this.start((q) => q.run(), this.inst.opts.markHz);
  }

  /** Answer a CQ, on the caller's tones if they're known. */
  answer(call: string, hz?: number): void {
    this.start((q) => q.answer(call), hz);
  }

  /** The operator's stop: what's still to go is dropped. */
  stop(why = 'stopped'): void {
    if (!this.seq) return;
    if (this.sending) this.inst.halt();
    this.over(why);
  }

  /** A QSO that wasn't confirmed, logged after all (or not). */
  settle(log: boolean): void {
    const u = this.st.unconfirmed;
    if (!u) return;
    this.put({ unconfirmed: null, note: log ? this.st.note : '' });
    if (log) void this.logged(u.call, u.got);
  }

  close(): void {
    this.stop();
    for (const f of this.offs) f();
    this.offs = [];
    this.subs.clear();
  }

  private start(first: (q: RttySeq) => Act[], hz: number | undefined): void {
    if (this.seq) return;
    const me = this.env.me();
    if (!me) return this.put({ note: 'your callsign isn’t set' });
    if (this.inst.get().tx !== 'idle') return this.put({ note: 'you’re sending: a moment' });
    this.hz = hz;
    this.dial = this.env.dialHz();
    this.markAll();
    this.seq = new RttySeq(me, this.env.needExch(), this.env.keepOn());
    this.st = { ...IDLE, cq: this.st.cq };
    this.act(first(this.seq));
  }

  private over(why: string, unconfirmed: AutoState['unconfirmed'] = null): void {
    const done = this.seq?.done ?? 0;
    this.seq = null;
    this.sending = this.begun = false;
    this.put({ phase: 'idle', running: false, their: '', other: '', done, note: why, unconfirmed });
  }

  private act(a: Act[]): void {
    const q = this.seq;
    if (!q) return;
    const say = a.filter((x) => x.do === 'say');
    for (const x of a) if (x.do === 'log') void this.logged(x.call, x.got);
    if (say.length) {
      const texts: string[] = [];
      // (a QSO done: its TU is to the station just logged)
      const to = q.their || (a.find((x) => x.do === 'log') as { call: string } | undefined)?.call || '';
      for (const x of say) {
        const t = this.env.text(x.kind, to);
        if ('why' in t) return this.over(t.why);
        texts.push(t.text);
      }
      // (first: the decoder tells us of it at once, and it's ours, not the operator's)
      this.sending = true;
      this.begun = false;
      const why = this.inst.send(texts.join('\n'), this.hz);
      if (why) return this.over(`not sent: ${why}`);
      // (its whole text is given: off when it has gone, though Hold is on)
      this.inst.end();
    }
    const stop = a.find((x) => x.do === 'stop');
    if (stop && stop.do === 'stop') return this.over(stop.why, stop.unconfirmed ?? null);
    this.from = this.env.now();
    this.show();
  }

  private async logged(call: string, got: Got): Promise<void> {
    const ok = await this.env.log(call, got);
    const what = [call, got.rst, got.exch].filter(Boolean).join(' ');
    if (ok) this.put({ note: `logged ${what}` });
    else if (this.seq) this.stop(`${what} wasn’t logged: stopped`);
    else this.put({ note: `${what} wasn’t logged` });
  }

  private show(): void {
    const q = this.seq;
    if (q) this.put({ phase: q.phase, running: q.running, their: q.their, other: q.other, got: q.got, cqs: q.cqs, tries: q.tries, done: q.done });
  }

  private put(p: Partial<AutoState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }

  private read(): RttyLine[] {
    return this.inst.get().lines.filter((l) => !l.tx);
  }

  /** What was read since the last over taken. */
  private since(): { text: string; sure: string } {
    let text = '';
    let sure = '';
    for (const l of this.read()) {
      if (l.atMs < this.mark.atMs) continue;
      const cut = l.atMs === this.mark.atMs ? this.mark.len : 0;
      text += `${l.text.slice(cut)} `;
      sure += `${l.sure.slice(cut)}0`;
    }
    return { text, sure };
  }

  private markAll(): void {
    const l = this.read().at(-1);
    this.mark = l ? { atMs: l.atMs, len: l.text.length } : { atMs: 0, len: 0 };
  }

  private look(): void {
    const s = this.inst.get();
    const now = this.env.now();
    if (s.rx.state === 2) this.lockAt = now;
    this.watchCqs(s, now);
    if (!this.seq) return;
    if (Math.abs(this.env.dialHz() - this.dial) > SAME_HZ) return this.stop('the receiver was retuned: stopped');
    if (this.sending) {
      if (s.tx !== 'idle') this.begun = true;
      else if (this.begun) {
        this.sending = this.begun = false;
        this.from = now;
        this.markAll();
        const l = s.lines.findLast((x) => x.tx);
        if (s.txError) return this.over(`not sent: ${s.txError}`);
        if (l?.tx?.stopped) return this.over('stopped');
      }
      return;
    }
    // (the operator sends something: theirs from here)
    if (s.tx !== 'idle') return this.over('you’re sending: over to you');
    const { text, sure } = this.since();
    const quietFor = now - Math.max(this.lockAt, 0);
    if (text.trim()) {
      const ended = (s.rx.state !== 2 && quietFor >= GONE_MS && now - this.grewAt >= GONE_MS) || now - this.grewAt >= NO_MORE_MS;
      if (!ended) return;
      this.markAll();
      this.from = now;
      this.seq.keepOn = this.env.keepOn();
      const a = this.seq.heard(readOver(text, sure, this.seq.me));
      this.act(a);
      return;
    }
    const phase = this.seq.phase;
    if (phase === 'idle') return;
    // (someone there, not read yet: waited for, but not for ever)
    const from = now - this.from > HOLD_MS ? this.from : Math.max(this.from, this.lockAt);
    if (now - from >= WAIT_MS[phase]) this.act(this.seq.silence());
  }

  /** The newest CQ, and when text last came. */
  private watchCqs(s: RttyState, now: number): void {
    const l = s.lines.findLast((x) => !x.tx);
    const t = l ? `${l.atMs}:${l.text}` : '';
    if (t !== this.seenText) {
      const fresh = l && this.seenText !== '' && t.startsWith(this.seenText) ? l.text.slice(Math.max(0, this.seenText.length - `${l.atMs}:`.length - 80)) : (l?.text ?? '');
      this.seenText = t;
      this.grewAt = now;
      const call = fresh ? lastCq(fresh) : null;
      if (call && call !== this.env.me()) this.put({ cq: { call, hz: l!.hz ?? this.inst.opts.markHz, at: now } });
    }
    const c = this.st.cq;
    if (c && now - c.at > CQ_FRESH_MS) this.put({ cq: null });
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The page's: its memories, station and logbook

/** The message of a kind among the memories, by what it sends. */
export function rttyMemory(list: M.Memory[], kind: Kind): string {
  const has = (t: string, m: string) => new RegExp(`\\{${m}\\}`, 'i').test(t);
  const rst = (t: string) => has(t, 'RST') || has(t, 'AUTORST');
  const is: Record<Kind, (t: string) => boolean> = {
    cq: (t) => /^\s*CQ\b/i.test(t) && has(t, 'MYCALL'),
    call: (t) => /^\s*((\{CALL\}\s+)?DE\s+)?\{MYCALL\}(\s+\{MYCALL\})*\s*K?\s*(\{NL\})?\s*$/i.test(t),
    exch: (t) => has(t, 'CALL') && rst(t) && !has(t, 'MYCALL'),
    spexch: (t) => rst(t) && has(t, 'MYCALL') && !/^\s*CQ\b/i.test(t),
    tu: (t) => /^\s*(\{CALL\}\s+)?(TU|QSL|TNX)\b/i.test(t) && !rst(t),
    agn: (t) => /^\s*AGN\b/i.test(t),
    repeat: (t) => rst(t) && !has(t, 'CALL') && !has(t, 'MYCALL'),
  };
  const find = (l: M.Memory[]) => l.find((m) => m.text.trim() && is[kind](m.text))?.text;
  return find(list) ?? find(M.RTTY_MEMORIES)!;
}

/** What it runs with on the page. */
export function pageEnv(dialHz: () => number, keepOn: () => boolean): Env {
  /** The serial for the station being worked, held for its repeats and its log entry. */
  let held: { call: string; nr: number } | null = null;
  let last = { book: 0, nr: 0 };
  const book = () => LB.activeBook(LB.useLog.getState());
  const bookSerial = () => {
    const b = book();
    if (!b || !(LB.settingsOf(b).exch ?? '').includes('#')) return 0;
    // (the QSO just logged may not be back from the server yet)
    return Math.max(LF.nextSerial(LB.useLog.getState().lookup.idx, b.id), last.book === b.id ? last.nr : 0);
  };
  const me = () => loadStation().call || (book()?.station_call ?? '');
  return {
    now: () => Date.now(),
    me,
    needExch: () => LB.isContest(book()),
    keepOn,
    dialHz,
    text(kind, call) {
      const mem = M.load(M.RTTY_BOOK);
      const t = rttyMemory(mem.list, kind);
      const exch = LB.settingsOf(book()).exch ?? '';
      if (M.usesSerial(t, exch) && held?.call !== call) held = { call, nr: bookSerial() || mem.nr };
      const e = M.expand(t, { myCall: me(), myLoc: loadStation().locator || (book()?.my_grid ?? ''), heardRst: mem.rst || '599', call, rst: mem.rst || '599', nr: held?.nr ?? mem.nr, exch, cut: mem.cut, lines: true });
      if (e.missing.length) return { why: `the message “${t}” needs ${e.missing.map((x) => `{${x}}`).join(', ')}` };
      return { text: e.text };
    },
    async log(call, got) {
      const mem = M.load(M.RTTY_BOOK);
      const nr = held && (held.call === call || near(held.call, call)) ? held.nr : null;
      const own = nr !== null && !bookSerial();
      const ok = await LB.logFromKeyer({ call, mode: 'RTTY', rstSent: mem.rst || '599', rstRcvd: got.rst, srx: got.exch, serial: nr, extra: { ...(got.name ? { NAME: got.name } : {}), ...(got.qth ? { QTH: got.qth } : {}) } });
      if (ok && nr !== null) {
        held = null;
        last = { book: book()?.id ?? 0, nr: nr + 1 };
        if (own) M.save({ ...M.load(M.RTTY_BOOK), nr: nr + 1 }, M.RTTY_BOOK);
      }
      return ok;
    },
  };
}

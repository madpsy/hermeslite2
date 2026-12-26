// An RTTY QSO worked by itself once the operator starts it: calling CQ and working who answers, or answering a CQ.
// What comes next from what was read: pure steps, no clock and no transmitter (rttyauto.ts has both). It never starts
// anything: only `run` and `answer`, each a click, do.

import { unshifted } from './rttywords';
import { wordKind } from './cwwords';

/** A message to send: the memory of that kind (rttyauto.ts finds it), or its default. */
export type Kind = 'cq' | 'call' | 'exch' | 'spexch' | 'tu' | 'agn' | 'repeat';

export interface Got {
  rst: string;
  /** The rest of the exchange (a serial, a zone, a state), '' none. */
  exch: string;
  name: string;
  qth: string;
}

export type Act = { do: 'say'; kind: Kind } | { do: 'log'; call: string; got: Got } | { do: 'stop'; why: string; unconfirmed?: { call: string; got: Got } };

/** A word read, and how sure its least sure character is ('0'..'9'). */
export interface W {
  w: string;
  sure: string;
}

export interface Over {
  words: W[];
  cq: boolean;
  /** Who it's for and from ('' not said), and how sure that is. */
  to: W | null;
  from: W | null;
  rst: string;
  exch: string;
  name: string;
  qth: string;
  /** Asked for a repeat. */
  again: boolean;
  /** TU, QSL, R, 73, SK. */
  ok: boolean;
}

/** Under this a character may be wrong. */
export const DOUBT = '6';
const NOT_EXCHANGE = new Set(['DE', 'K', 'KN', 'BK', 'SK', 'TU', 'TNX', 'TKS', 'QSL', 'R', 'RR', 'UR', 'RST', 'IS', 'NR', 'AGN', 'PSE', 'CQ', 'TEST', 'QRZ', '73', 'GL', 'HW', 'CPY', 'NAME', 'OP', 'QTH', 'CONFIRM', 'ES', 'FER', 'CALL', 'EE', 'LOC', 'GM', 'GA', 'GE', 'DR', 'OM', 'THE']);
const OK = new Set(['TU', 'QSL', 'R', 'RR', 'RRR', 'CFM', '73', 'SK', 'TNX', 'TKS', 'QRZ']);

/** One letter wrong, missing or added. */
export function near(a: string, b: string): boolean {
  if (a === b || Math.abs(a.length - b.length) > 1) return false;
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  let j = 0;
  while (j < a.length - i && j < b.length - i && a[a.length - 1 - j] === b[b.length - 1 - j]) j++;
  return Math.max(a.length, b.length) - i - j <= 1;
}
/** The call `is`, allowing a letter wrong only where the reading was doubtful. */
export const isCall = (w: W | null, is: string): boolean => !!w && !!is && (w.w === is || (w.sure < DOUBT && near(w.w, is)));

export function wordsOf(text: string, sure: string): W[] {
  const out: W[] = [];
  for (const m of text.toUpperCase().matchAll(/\S+/g)) {
    const lead = /^[^A-Z0-9/?]*/.exec(m[0])![0].length;
    const w = m[0].slice(lead).replace(/[^A-Z0-9/?]+$/, '');
    if (!w) continue;
    const s = sure.slice(m.index + lead, m.index + lead + w.length);
    out.push({ w, sure: [...s].sort()[0] ?? '9' });
  }
  return out;
}

/** The surest of what was sent more than once (the first, if they're the same). */
const best = (ws: W[]): W | null => ws.reduce<W | null>((b, w) => (!b || w.sure > b.sure ? w : b), null);

/** A report as sent: 599, 5NN, or either with its figures shift lost (TOO). */
function report(w: string): { rst: string; shiftLost: boolean } | null {
  const n = w.replace(/N/g, '9');
  if (/^[1-5][1-9]9$/.test(n)) return { rst: n, shiftLost: false };
  const u = unshifted(w);
  return u && /^5[1-9]9$/.test(u) ? { rst: u, shiftLost: true } : null;
}

/** A call (a report isn't: 5NN is call-shaped; nor is a serial). */
const callLike = (w: string) => wordKind(w) === 'call' && !report(w);

/** An over read: who, for whom, and the exchange in it. */
export function readOver(text: string, sure: string, me: string): Over {
  const words = wordsOf(text, sure);
  const f = words.map((x) => x.w);
  const call = (i: number) => (callLike(f[i] ?? '') ? words[i]! : null);
  const cqAt = f.findLastIndex((w) => w === 'CQ' || w === 'QRZ' || w === 'QRZ?');
  const deAt = f.findLastIndex((w, i) => w === 'DE' && !!call(i + 1));
  let to: W | null = null;
  let from: W | null = null;
  const calls = words.filter((w) => callLike(w.w));
  const run = (i: number) => {
    // (a call and its repeats: the surest)
    const r: W[] = [];
    for (; call(i) && (r.length === 0 || call(i)!.w === r[0]!.w || near(call(i)!.w, r[0]!.w)); i++) r.push(call(i)!);
    return best(r);
  };
  if (deAt >= 0) {
    from = run(deAt + 1);
    to = best(calls.filter((c) => words.indexOf(c) < deAt));
  } else if (cqAt >= 0) from = best(words.slice(cqAt + 1).filter((w) => callLike(w.w)).slice(0, 2)) ?? best(calls);
  else if (calls.length) {
    // (no DE: "ME 599 001", "K1ABC TU 599 001 001 ME", or a caller's own call by itself)
    const mine = calls.find((c) => isCall(c, me));
    const others = calls.filter((c) => !isCall(c, me));
    if (mine) to = mine;
    if (words.length === calls.length || mine) from = best(others);
    else to = best(others);
  }
  if (cqAt >= 0 && deAt < cqAt) to = null;

  let rst = '';
  let exch = '';
  let at = -1;
  let lost = false;
  f.forEach((w, i) => {
    if (at >= 0) return;
    const r = report(w);
    if (r) [rst, at, lost] = [r.rst, i, r.shiftLost];
    // (its start missed, before a number: "OO 231", "LAOO 1091", figures sent as letters; "59 009")
    else if (/^([A-Z]{0,3}OO|59)$/.test(w) && /^\d{1,4}$/.test(f[i + 1] ?? '')) [rst, at] = ['599', i];
  });
  // (what follows the report up to a call or a word that isn't part of it; each part sent twice, the surest copy)
  const parts: W[][] = [];
  // (the report sent again, "589 589"; three of it: a serial with its figures. "599 449 449": a serial too)
  const same = f.filter((w) => report(w)?.rst === rst).length;
  const repeated = (i: number) => report(f[i]!)?.rst === rst && (same !== 3 || parts.length > 0 || f.slice(i + 1).some((w) => /\d/.test(w) && report(w)?.rst !== rst && !callLike(w)));
  const from1 = at < 0 ? 0 : at + 1;
  for (let i = from1; at >= 0 && i < f.length; i++) {
    if (repeated(i)) continue;
    if (NOT_EXCHANGE.has(f[i]!) && f[i] !== 'NR') {
      if (parts.length) break;
      if (f[i] === 'NAME' || f[i] === 'OP' || f[i] === 'QTH') break;
      continue;
    }
    if (f[i] === 'NR' || f[i]!.includes('?')) continue;
    if (call(i)) break;
    const w = { ...words[i]!, w: lost ? (unshifted(f[i]!) ?? f[i]!) : f[i]! };
    const last = parts.at(-1);
    if (last && (last[0]!.w === w.w || (near(last[0]!.w, w.w) && last[0]!.w.length === w.w.length && w.w.length > 1 && (last[0]!.sure < DOUBT || w.sure < DOUBT)))) last.push(w);
    else parts.push([w]);
  }
  // ("001 MA 001 MA": the whole of it twice)
  const p = parts.map((x) => best(x)!.w);
  const half = p.length / 2;
  exch = (p.length > 1 && p.length % 2 === 0 && p.slice(0, half).join() === p.slice(half).join() ? p.slice(0, half) : p).slice(0, 4).join(' ');
  const after = (...keys: string[]) => {
    let i = f.findIndex((w) => keys.includes(w));
    if (i < 0) return '';
    if (f[i + 1] === 'IS') i++;
    const w = f[i + 1] ?? '';
    return /^[A-Z]{2,12}$/.test(w) && !NOT_EXCHANGE.has(w) ? w : '';
  };
  const again = f.some((w) => /^AGN\??$/.test(w) || w === '?' || w === 'NR?' || w === 'RPT' || w === 'RPT?') || (f.length <= 2 && !!f.at(-1)?.endsWith('?'));
  return { words, cq: cqAt >= 0, to, from, rst, exch, name: after('NAME', 'OP'), qth: after('QTH'), again, ok: f.some((w) => OK.has(w)) };
}

export type Phase = 'idle' | 'cq' | 'calling' | 'busy' | 'exchange';

/** The CQs with no answer it stops after, the calls to a station, and the tries at an exchange. */
export const MAX_CQS = 10;
export const MAX_CALLS = 5;
export const MAX_TRIES = 3;

const NONE: Got = { rst: '', exch: '', name: '', qth: '' };

export class RttySeq {
  phase: Phase = 'idle';
  running = false;
  their = '';
  /** Who they're working instead of us (`busy`). */
  other = '';
  got: Got = NONE;
  cqs = 0;
  tries = 0;
  /** The logged QSOs of this run. */
  done = 0;
  private asked = false;

  constructor(
    readonly me: string,
    /** The contest's exchange has more than a report: a QSO isn't complete without it. */
    readonly needExch: boolean,
    /** CQ again after each QSO. */
    public keepOn: boolean,
  ) {}

  /** Call CQ, and work who answers. */
  run(): Act[] {
    this.running = true;
    return this.cq();
  }

  /** Answer a station's CQ. */
  answer(call: string): Act[] {
    this.running = false;
    this.their = call;
    this.got = NONE;
    this.phase = 'calling';
    this.tries = 1;
    return [{ do: 'say', kind: 'call' }];
  }

  stop(why: string): Act[] {
    this.phase = 'idle';
    return [{ do: 'stop', why }];
  }

  private cq(): Act[] {
    if (this.cqs >= MAX_CQS) return this.stop(`no answer to ${MAX_CQS} CQs`);
    this.cqs++;
    this.listen();
    return [{ do: 'say', kind: 'cq' }];
  }

  private listen(): void {
    this.phase = 'cq';
    this.their = '';
    this.got = NONE;
    this.tries = 0;
    this.asked = false;
  }

  private complete(g = this.got): boolean {
    return !!g.rst && (!this.needExch || !!g.exch);
  }

  private take(o: Over): void {
    this.got = { rst: o.rst || this.got.rst, exch: o.exch || this.got.exch, name: o.name || this.got.name, qth: o.qth || this.got.qth };
  }

  private log(): Act {
    this.done++;
    return { do: 'log', call: this.their, got: this.got };
  }

  /** An over has ended. */
  heard(o: Over): Act[] {
    if (this.phase === 'idle' || !o.words.length) return [];
    return this.running ? this.heardRunning(o) : this.heardAnswering(o);
  }

  private forMe(o: Over): boolean {
    return isCall(o.to, this.me);
  }

  private heardRunning(o: Over): Act[] {
    if (this.phase === 'cq') {
      if (o.cq || (o.to && !this.forMe(o))) return []; // (others, on the frequency)
      const c = o.from;
      if (isCall(c, this.me)) return [];
      if (c) {
        this.their = c.w;
        this.phase = 'exchange';
        this.tries = 1;
        this.cqs = 0;
        this.take(o);
        return [{ do: 'say', kind: 'exch' }];
      }
      // (someone, not read: asked once, then the CQ goes on)
      if (this.asked || !o.words.some((w) => w.w.length >= 3)) return [];
      this.asked = true;
      return [{ do: 'say', kind: 'agn' }];
    }
    // Their exchange, or not.
    if (o.to && !this.forMe(o) && !isCall(o.to, this.their)) return [];
    const c = o.from;
    if (c && c.w !== this.their && !isCall(c, this.me)) {
      // (their call, corrected: they sent it again, plainly)
      if (near(c.w, this.their) && c.sure >= DOUBT) this.their = c.w;
      else if (!near(c.w, this.their)) return [];
    }
    if (o.again) return [{ do: 'say', kind: 'repeat' }];
    this.take(o);
    if (this.complete()) return this.finishRunning();
    return this.tryAgain([{ do: 'say', kind: 'agn' }]);
  }

  private finishRunning(): Act[] {
    const log = this.log();
    const tu: Act = { do: 'say', kind: 'tu' };
    if (!this.keepOn) {
      const s = `${this.their} worked`;
      this.phase = 'idle';
      return [log, tu, { do: 'stop', why: s }];
    }
    // (TU with our call is the next CQ)
    this.listen();
    this.cqs = 1;
    return [log, tu];
  }

  private tryAgain(then: Act[]): Act[] {
    if (this.tries >= MAX_TRIES) {
      if (this.running && this.keepOn) return this.cq();
      return this.stop(`${this.their} lost: no exchange`);
    }
    this.tries++;
    return then;
  }

  private callAgain(): Act[] {
    if (this.tries >= MAX_CALLS) return this.stop(`${this.their} didn’t answer ${MAX_CALLS} calls`);
    this.phase = 'calling';
    this.other = '';
    this.tries++;
    return [{ do: 'say', kind: 'call' }];
  }

  private heardAnswering(o: Over): Act[] {
    const theirs = !o.from || isCall(o.from, this.their) || near(o.from.w, this.their);
    const other = !!o.to && !this.forMe(o) && !isCall(o.to, this.their);
    if (this.phase === 'exchange') {
      if (!theirs && !o.cq && !this.forMe(o)) return [];
      if (o.again && !other && !o.cq) return [{ do: 'say', kind: 'spexch' }];
      const had = this.complete();
      if (!other && !o.cq) this.take(o);
      if (had) {
        // (they go on: TU, a CQ, the next station: they have ours)
        const log = this.log();
        return [log, ...this.stop(`${this.their} worked`)];
      }
      if (this.complete()) {
        const log = this.log();
        return [log, { do: 'say', kind: 'tu' }, ...this.stop(`${this.their} worked`)];
      }
      if (other || o.cq) return this.stop(`${this.their} went on without your exchange`);
      return this.tryAgain([{ do: 'say', kind: 'agn' }]);
    }
    // Calling, or waiting while they work another.
    if (!theirs) return [];
    if (this.forMe(o) || (!o.to && !o.cq && !!o.rst && this.phase === 'calling')) {
      if (o.again && !o.rst) return this.callAgain();
      this.take(o);
      this.phase = 'exchange';
      this.tries = 1;
      return [{ do: 'say', kind: 'spexch' }];
    }
    if (other) {
      this.phase = 'busy';
      this.other = o.to!.w;
      return [];
    }
    if (o.cq || o.again || (this.phase === 'busy' && o.ok && !o.rst)) return this.callAgain();
    return [];
  }

  /** Nothing for the wait this phase has. */
  silence(): Act[] {
    switch (this.phase) {
      case 'idle':
        return [];
      case 'cq':
        return this.cq();
      case 'calling':
      case 'busy':
        return this.callAgain();
      case 'exchange': {
        if (!this.running && this.complete()) {
          // (ours sent, and nothing back: once more, then it's the operator's to say)
          if (this.tries >= 2) {
            const u = { call: this.their, got: this.got };
            this.phase = 'idle';
            return [{ do: 'stop', why: `${this.their} didn’t confirm`, unconfirmed: u }];
          }
          this.tries++;
          return [{ do: 'say', kind: 'spexch' }];
        }
        return this.tryAgain([{ do: 'say', kind: this.got.rst ? 'agn' : this.running ? 'exch' : 'agn' }]);
      }
    }
  }
}

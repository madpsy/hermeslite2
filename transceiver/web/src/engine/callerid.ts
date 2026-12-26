// Who is calling, and who is being called, in a contest's or a chat's text as a decoder reads it (CW, RTTY, PSK): the
// station running a frequency (its CQ), a station answering ours, and the exchange it sends. Pure steps over text;
// autofill.ts puts what they find into the log's entry. A CQ, TEST or QRZ is tied to the call next to it, over by over:
//   CQ TEST G3XYZ G3XYZ CQ / G3XYZ G3XYZ TEST / TU G3XYZ TEST / QRZ DE G3XYZ: G3XYZ runs
//   ... then G4ABC G4ABC: a caller, not another CQ, though the words "TEST G4ABC" stand together
// An over with a report in it is an exchange, whatever words follow it.

import { DOUBT, near, readOver, wordsOf, type Over, type W } from './rttyseq';
import { wordKind } from './cwwords';

export interface Text {
  text: string;
  /** A digit a character, how sure ('0'..'9'). */
  sure: string;
}

/** What's known of calls: in the logs or the Super Check Partial list; of a country (null: the table isn't in). */
export interface Known {
  listed: (call: string) => boolean;
  country: (call: string) => boolean | null;
}

/** Words that may stand between a CQ and the call, or after the call in place of one: contests' and programmes' names. */
const QUALIFIERS = new Set(
  ('TEST CONTEST DX RTTY PSK PSK31 PSK63 CW QRP QRPP QRS QRQ ALL ANY POTA SOTA WWFF WFF IOTA BOTA LOTA JOTA YOTA COTA GMA WWA CWT SST MST NAQP SKCC FISTS ARRL DXCC NRAU AWA AGCW MWC SES ' +
    'AFS RSGB IARU BARTG BG SARTG SCC RU RUWW RUDX WW CQWW WPX CQWPX MKR MAKROTHEN JARTS WAE WAG SPRINT UKR XE EA SP SPDX URC UBA PFX EPC SS FD NA SA EU AF AS OC JA UK VK ZL FIELD DAY').split(' '),
);
/** After a call these close a runner's over as TEST does ("VA3HY VA3HY MKR"). A country's or continent's letters don't:
 * they're as often part of an exchange. */
const CLOSERS = new Set(['TEST', 'CONTEST', 'CQ', 'QRZ', 'QRZ?', 'RTTY', 'BARTG', 'SARTG', 'WPX', 'CQWW', 'CQWPX', 'MKR', 'MAKROTHEN', 'JARTS', 'WAE', 'SPRINT', 'AFS', 'POTA', 'SOTA', 'WWFF', 'UP', 'PFX']);
const MARKS = new Set(['CQ', 'TEST', 'QRZ', 'QRZ?']);
/** What a caller may send besides the calls. */
const PLAIN = new Set(['DE', 'K', 'KN', 'PSE', 'BK', 'AR', 'TU', 'HI', 'GM', 'GA', 'GE']);

const CUT: Record<string, string> = { T: '0', O: '0', N: '9', A: '1' };
/** A number sent with cut figures, in full (TT1: 001, 5NN: 599, A4: 14); anything else as it is (TN: Tennessee). */
export function uncut(w: string): string {
  if (!/^[0-9TOAN]+$/.test(w) || /^\d+$/.test(w)) return w;
  // ("2A", "14A": a field day's class)
  if (/^\d+A$/.test(w)) return w;
  if (!/\d/.test(w) && !(w.length >= 3 && /^[TN]+$/.test(w))) return w;
  return w.replace(/[TOAN]/g, (c) => CUT[c]!);
}

/** The words of an over's text, as they were meant: CQ run together ("CQCQCQDE"), DE in two, a report run into its
 * serial (599012), prosigns' signs. `line`: a line starts with it. */
interface Word extends W {
  line: boolean;
}
export function tidy(t: Text): Word[] {
  const out: Word[] = [];
  let at = 0;
  for (const l of t.text.split('\n')) {
    let line = true;
    const put = (w: string, sure: string) => {
      out.push({ w, sure, line });
      line = false;
    };
    const ws = wordsOf(l.replace(/[<>+=(]/g, ' '), t.sure.slice(at, at + l.length));
    for (let i = 0; i < ws.length; i++) {
      const { w, sure } = ws[i]!;
      const cq = /^((?:CQ){2,}|CQ(?=DE$))(DE)?$/.exec(w);
      const run = /^(5[1-9N][9N])([0-9TN]{2,4})$/.exec(w);
      if (w === 'D' && ws[i + 1]?.w === 'E') {
        put('DE', sure);
        i++;
      } else if (cq) {
        put('CQ', sure);
        if (cq[2]) put('DE', sure);
      } else if (run) {
        put(run[1]!, sure);
        put(run[2]!, sure);
      } else put(w, sure);
    }
    at += l.length + 1;
  }
  if (startLost(out)) out.shift();
  return out;
}

const isReport = (w: string) => /^[1-5][1-9N][9N]$/.test(w);
/** A call: a prefix, a figure (or a special's few), letters; with what's after or before a "/" or not. */
const callLike = (w: string) => wordKind(w) === 'call' && !isReport(w) && w.split('/').some((p) => /^(?:[A-Z]{1,2}|\d[A-Z]{1,2})\d{1,4}[A-Z]{1,6}$/.test(p));
/** Like a call misread: a figure among letters, but no call. */
const garbled = (w: string) => /^[A-Z0-9]{3,7}$/.test(w) && w.replace(/\D/g, '').length === 1 && !callLike(w) && !isReport(w);
/** One call read twice: a letter wrong, or one of them cut short ("G4C G4CDN"). */
const alike = (a: string, b: string) => a === b || near(a, b) || (a.length >= 3 && b.startsWith(a)) || (b.length >= 3 && a.startsWith(b));

/** An over's first word, the end of the call sent again after it: its start was missed ("2WLG N2WLG", "R3Z NR3Z"), or
 * misread ("GQMM N1MM"). */
function startLost(ws: Word[]): boolean {
  const [a, b] = [ws[0]?.w ?? '', ws[1]?.w ?? ''];
  if (a === b || !callLike(b) || QUALIFIERS.has(a) || MARKS.has(a) || CLOSERS.has(a) || PLAIN.has(a)) return false;
  if (b.endsWith(a) && b.length - a.length <= 3) return true;
  return !callLike(a) && [1, 2].some((n) => a.length - n >= 2 && b.endsWith(a.slice(n)));
}

/** Of several readings of one call: the one that's listed, then the one read most, then the surest. */
export function bestOf(ws: W[], known: Known): W | null {
  const rank = (w: W) => [known.listed(w.w) ? 1 : 0, ws.filter((x) => x.w === w.w).length, Number(w.sure)] as const;
  let best: W | null = null;
  for (const w of ws) {
    if (!best) {
      best = w;
      continue;
    }
    const [a, b] = [rank(w), rank(best)];
    const d = a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
    // (cut short: the whole one; an E or T more is noise)
    const whole = !a[0] && !b[0] && (w.w.startsWith(best.w) ? !/^[ET]?$/.test(w.w.slice(best.w.length)) : false);
    if (d > 0 || whole) best = w;
  }
  return best;
}

/** Whether a call is worth filling in: of a country, and listed, or sent twice alike, or read well. */
export function solid(w: W, times: number, known: Known): boolean {
  if (known.listed(w.w)) return true;
  if (known.country(w.w) === false) return false;
  return times >= 2 || w.sure >= DOUBT;
}

export interface Found {
  call: string;
  solid: boolean;
  listed: boolean;
}
const found = (ws: W[], known: Known): Found | null => {
  const b = bestOf(ws, known);
  return b && { call: b.w, solid: solid(b, ws.filter((x) => x.w === b.w).length, known), listed: known.listed(b.w) };
};

/** The station calling CQ in an over, or null. The last there is. */
export function runnerIn(t: Text, me: string, known: Known): Found | null {
  const ws = tidy(t);
  /** The call and its repeats from i, going by `step`; stopped by a line's end. */
  const runFrom = (i: number, step: 1 | -1): W[] => {
    const r: W[] = [];
    for (let j = i; ws[j] && callLike(ws[j]!.w) && (!r.length || alike(ws[j]!.w, r[0]!.w)); j += step) {
      r.push(ws[j]!);
      if (step < 0 ? ws[j]!.line : ws[j + 1]?.line) break;
    }
    return r;
  };
  const after = (i: number): W[] => {
    let skipped = 0;
    /** Skipped after a TEST: what may be the runner's call misread. */
    let lost: string[] = [];
    for (let j = i + 1; j < ws.length && !ws[j]!.line; j++) {
      const w = ws[j]!.w;
      if (callLike(w)) return ws[i]!.w === 'TEST' && lost.join('').length >= 3 && !lost.some((x) => x.slice(0, 2) === w.slice(0, 2)) ? [] : runFrom(j, 1);
      if (w === 'DE' || MARKS.has(w)) {
        skipped = 0;
        lost = [];
        continue;
      }
      // (a word of no kind known: a call misread, and the call after it someone else's; a letter or two: noise)
      if (++skipped > 3 || (w.length >= 3 && !QUALIFIERS.has(w)) || isReport(w)) return [];
      if (!QUALIFIERS.has(w)) lost.push(w);
    }
    return [];
  };
  const before = (i: number): W[] => (!ws[i]!.line && ws[i - 1] && callLike(ws[i - 1]!.w) ? runFrom(i - 1, -1) : []);
  let last: Found | null = null;
  for (let i = 0; i < ws.length; i++) {
    const w = ws[i]!.w;
    if (!MARKS.has(w) && !CLOSERS.has(w) && !QUALIFIERS.has(w)) continue;
    // (a report just after: inside a QSO, not a CQ)
    if (ws.slice(i + 1, i + 4).some((x) => isReport(x.w))) continue;
    const prev = CLOSERS.has(w) ? before(i) : [];
    const next = MARKS.has(w) ? after(i) : [];
    let of: W[] = [];
    // ("TU 4DD CQ R7NA": the runner's call misread, then its caller)
    if (!prev.length && next.length && !ws[i]!.line && garbled(ws[i - 1]?.w ?? '') && !alike(ws[i - 1]!.w, next[0]!.w)) continue;
    if (prev.length && next.length && !alike(prev[0]!.w, next[0]!.w)) {
      // ("TU G3XYZ TEST" then its caller; "G4ABC CQ G3XYZ": the CQ's)
      const lead = ws[i - prev.length - 1]?.w ?? '';
      if (w === 'CQ' && !/^(TU|DE|CQ|TEST)$/.test(lead)) of = next;
      else if (/^(TU|DE|CQ|TEST)$/.test(lead) || prev.length > 1) of = prev;
    } else of = [...prev, ...next];
    // (the call a report went with is the other station's: "G4ABC 599 012 G4ABC TEST")
    if (!of.length || of.some((x) => x.w === me)) continue;
    if (prev.length && !next.length && ws.some((x) => isReport(x.w)) && !/^(TU|DE|CQ)$/.test(ws[i - prev.length - 1]?.w ?? '')) continue;
    last = found(of, known) ?? last;
  }
  return last;
}

/** The over, read with its cut figures in full. */
function overOf(t: Text, me: string): Over {
  const ws = tidy(t);
  return readOver(ws.map((w) => (isReport(w.w) ? uncut(w.w) : w.w)).join(' '), ws.map((w) => w.sure.repeat(isReport(w.w) ? 3 : w.w.length)).join('0'), me);
}

/** The stations answering our CQ in an over: as callerIn has it; or several calls by themselves, each (CW's overs run
 * together). */
export function callersIn(t: Text, me: string, known: Known): Found[] {
  const one = callerIn(t, me, known);
  if (one) return [one];
  const ws = tidy(t);
  if (!ws.every((w) => callLike(w.w) || PLAIN.has(w.w)) || ws.some((w, i) => w.w === 'DE' && callLike(ws[i - 1]?.w ?? ''))) return [];
  const sets: W[][] = [];
  for (const w of ws) {
    if (!callLike(w.w) || w.w === me) continue;
    const s = sets.find((x) => alike(x[0]!.w, w.w));
    if (s) s.push(w);
    else sets.push([w]);
  }
  return sets.flatMap((s) => found(s, known) ?? []);
}

/** The station answering our CQ in an over, or null: its call by itself, or with ours; not a CQ, nor a call to
 * another. */
export function callerIn(t: Text, me: string, known: Known): Found | null {
  if (runnerIn(t, '', known)) return null;
  const o = overOf(t, me);
  if (o.cq) return null;
  const mine = (w: W) => w.w === me || (!!me && w.sure < DOUBT && near(w.w, me));
  const calls = o.words.filter((w) => callLike(w.w) && !mine(w));
  if (!calls.length) return null;
  const forMe = o.words.some((w) => callLike(w.w) && mine(w));
  const de = o.words.findLastIndex((w, i) => w.w === 'DE' && callLike(o.words[i + 1]?.w ?? ''));
  const from = de >= 0 ? o.words[de + 1]! : calls[0]!;
  if (mine(from)) return null;
  // (two stations and neither is us: another QSO; so is a report to one we aren't)
  if (!forMe && calls.some((c) => !alike(c.w, from.w))) return null;
  // (other words: a chat; but beside a call sent twice, a word or two, and any not read well, are noise)
  const others = o.words.filter((w) => !callLike(w.w) && !PLAIN.has(w.w) && w.w.length > 2 && w.sure >= DOUBT);
  if (!forMe && (o.rst || others.length > (calls.length > 1 ? 2 : 0))) return null;
  return found(
    calls.filter((c) => alike(c.w, from.w)),
    known,
  );
}

export interface Heard {
  /** The over says it's to us, or from them. */
  named: boolean;
  rst: string;
  exch: string;
  name: string;
  qth: string;
}
/** What `their` sent us in an over (a report, the exchange, a name and QTH), or null: nothing, or not to us. */
export function exchangeIn(t: Text, me: string, their: string): Heard | null {
  const o = overOf(t, me);
  if (o.cq) return null;
  const is = (w: W | null, c: string) => !!w && (w.w === c || near(w.w, c));
  if (o.to && !is(o.to, me) && !is(o.to, their)) return null;
  if (o.from && !is(o.from, me) && !is(o.from, their)) return null;
  const nice = (s: string) => s.charAt(0) + s.slice(1).toLowerCase();
  // ("012 012 XQPZ": what was sent twice, then noise)
  const ex = o.exch.split(' ');
  const times = (x: string) => o.words.filter((w) => w.w === x).length;
  while (ex.length > 1 && times(ex.at(-1)!) === 1 && ex.slice(0, -1).some((x) => times(x) > 1)) ex.pop();
  // ("012 E", "589 t": noise after it)
  while (ex.length > 1 && /^[A-Z]$/.test(ex.at(-1)!) && /\d/.test(ex[0]!)) ex.pop();
  // (the report not read, the number sent twice: that much)
  if (!o.rst) {
    const n = o.words.findIndex((w, i) => /^\d{1,4}$/.test(w.w) && w.w === o.words[i + 1]?.w);
    if (n >= 0) ex.splice(0, ex.length, o.words[n]!.w);
  }
  const h = { named: is(o.to, me) || is(o.from, their) || is(o.to, their), rst: o.rst, exch: ex.map(uncut).join(' '), name: nice(o.name), qth: nice(o.qth) };
  return h.rst || h.exch || h.name || h.qth ? h : null;
}

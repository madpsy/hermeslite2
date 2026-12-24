// The QSOs the FT decoders hear going on, and the stations heard: from their decodes (each decoder keeps its last
// 5,000), worked out again as asked, so a window opened later has the history already. A QSO is two stations in turn
// (keyed by the pair and the band): how far it has got (calling, report, roger, ending, done), who of the two was
// heard, when it started and was last heard. The messages are read as the receiver project reads them (ftmsg.ts).

import type { FtDecode } from './decoders/ft';
import type { WsprDecode } from './decoders/wspr';
import { MODE_NAME, PERIOD_MS, recentMs, type FtMode } from './decoders/spec';
import { extractCallsignLocator, stepsOf, type Kind } from './ftmsg';

export type Stage = 'calling' | 'report' | 'roger' | 'ending' | 'done';
export const STAGES: Stage[] = ['calling', 'report', 'roger', 'ending', 'done'];
const STAGE_OF: Record<Kind, Stage | null> = { cq: null, grid: 'calling', other: 'calling', report: 'report', roger: 'roger', rrr: 'ending', rr73: 'ending', '73': 'done' };
/** How far before the span a QSO's start is looked for (a QSO going on in the span started before it): five minutes,
 * or a QSO's dozen periods. */
const leadMs = (m: FtMode) => Math.max(5 * 60_000, 12 * PERIOD_MS[m]);

export interface Qso {
  key: string;
  dialHz: number;
  /** The first to send to the other (usually the one answering a CQ), and the other. */
  a: string;
  b: string;
  /** Heard sending in it (not only sent to). */
  heardA: boolean;
  heardB: boolean;
  firstMs: number;
  lastMs: number;
  stage: Stage;
  /** The last message heard in it, its audio frequency and SNR. */
  last: string;
  freq: number;
  snr: number;
  /** Messages heard in it. */
  count: number;
  /** Their grids where known otherwise (one's own locator, the logbook's, QRZ.com's). */
  gridA?: string;
  gridB?: string;
  /** One of one's own: in hand now (the sequencer's), or earlier (logged). */
  mine?: 'now' | 'before';
  /** Its mode (FT8, JS8 …): its newest message's, or as logged for one's own logged. */
  mode?: string;
}

export interface Heard {
  call: string;
  /** The grid it sent in the span, or ''. */
  grid: string;
  dialHz: number;
  freq: number;
  /** The newest SNR, and the best. */
  snr: number;
  best: number;
  firstMs: number;
  lastMs: number;
  count: number;
  /** Its newest message. */
  last: string;
  /** WSPR: the power it sent (dBm), and its drift (Hz/min). */
  dbm?: number;
  drift?: number;
}

/** A message's mode, by name. */
const modeOf = (d: FtDecode) => (d.js8 ? 'JS8' : d.jtty ? 'JTTY' : d.rtty ? 'RTTY' : d.psk ? 'PSK' : MODE_NAME[d.mode]);

const bandKey = (dialHz: number) => Math.round(dialHz / 100_000);

/** The QSOs heard in the last `spanMs` before `nowMs` (newest first), and the stations heard sending then (newest
 * first). `decodes` in the order heard. */
export function track(decodes: readonly FtDecode[], nowMs: number, spanMs: number): { qsos: Qso[]; heard: Heard[] } {
  const from = nowMs - spanMs;
  const open = new Map<string, Qso>();
  const all: Qso[] = [];
  const heard = new Map<string, Heard>();
  for (const d of decodes) {
    if (d.periodMs < from - leadMs(d.mode)) continue;
    const t = d.periodMs;
    const [sender, grid] = extractCallsignLocator(d.message);
    if (sender && t >= from) {
      const h = heard.get(sender);
      if (h) {
        h.lastMs = t;
        h.snr = d.snr;
        h.best = Math.max(h.best, d.snr);
        h.freq = d.freq;
        h.dialHz = d.dialHz;
        h.count++;
        h.last = d.shown ?? d.message;
        if (grid) h.grid = grid;
      } else heard.set(sender, { call: sender, grid, dialHz: d.dialHz, freq: d.freq, snr: d.snr, best: d.snr, firstMs: t, lastMs: t, count: 1, last: d.shown ?? d.message });
    }
    for (const s of stepsOf(d.message)) {
      const pair = [s.from, s.to].sort();
      const key = `${bandKey(d.dialHz)}|${pair[0]}|${pair[1]}`;
      let q = open.get(key);
      // (done and quiet a while, and the same two again: a new one)
      if (q && q.stage === 'done' && t - q.lastMs > recentMs(d.mode)) q = undefined;
      if (!q) {
        q = { key: `${key}|${t}`, dialHz: d.dialHz, a: s.from, b: s.to, heardA: false, heardB: false, firstMs: t, lastMs: t, stage: 'calling', last: '', freq: d.freq, snr: d.snr, count: 0 };
        open.set(key, q);
        all.push(q);
      }
      if (s.from === q.a) q.heardA = true;
      else q.heardB = true;
      const st = STAGE_OF[s.kind];
      if (st && STAGES.indexOf(st) > STAGES.indexOf(q.stage)) q.stage = st;
      q.lastMs = t;
      q.mode = modeOf(d);
      q.last = d.shown ?? d.message;
      q.freq = d.freq;
      q.snr = d.snr;
      q.count++;
    }
  }
  return {
    qsos: all.filter((q) => q.lastMs >= from).sort((x, y) => y.lastMs - x.lastMs || y.firstMs - x.firstMs),
    heard: [...heard.values()].sort((x, y) => y.lastMs - x.lastMs),
  };
}

/** The stations a WSPR decoder heard in the last `spanMs` before `nowMs` (newest first): the newest of each call's
 * spots, its best SNR, how many; a type 3 message's unknown hash ("<...>") left out. */
export function heardWspr(decodes: readonly WsprDecode[], nowMs: number, spanMs: number): Heard[] {
  const from = nowMs - spanMs;
  const heard = new Map<string, Heard>();
  for (const d of decodes) {
    if (d.periodMs < from) continue;
    const call = d.call.replace(/^<|>$/g, '');
    if (!call || call === '...') continue;
    const t = d.periodMs;
    const freq = d.freqMhz * 1e6 - d.dialHz;
    const h = heard.get(call);
    if (h) {
      h.lastMs = t;
      h.snr = d.snr;
      h.best = Math.max(h.best, d.snr);
      h.freq = freq;
      h.dialHz = d.dialHz;
      h.count++;
      h.last = d.message;
      h.dbm = d.dbm;
      h.drift = d.drift;
      if (d.grid) h.grid = d.grid;
    } else heard.set(call, { call, grid: d.grid, dialHz: d.dialHz, freq, snr: d.snr, best: d.snr, firstMs: t, lastMs: t, count: 1, last: d.message, dbm: d.dbm, drift: d.drift });
  }
  return [...heard.values()].sort((x, y) => y.lastMs - x.lastMs);
}

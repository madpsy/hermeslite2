// One's own FT QSOs, for the QSO window: the one in hand now (each FT decoder's sequencer: a call being called or
// worked), with what was heard of it in the decodes; and those logged earlier (the active logbook's FT, JS8,
// JTTY, RTTY and PSK QSOs). Both as the tracker's QSOs (ftqsos.ts), so the window's table and map show them as they
// show the others: one's own station first, the other second.

import type { FtDecode } from './decoders/ft';
import type { Progress } from './ftseq';
import { stepsOf } from './ftmsg';
import type { Qso, Stage } from './ftqsos';
import * as LF from './logfields';

export type Whose = 'all' | 'now' | 'before' | 'both';
export const WHOSE: Whose[] = ['all', 'now', 'before', 'both'];

const STAGE_OF_PROGRESS: Record<Progress, Stage> = { CALLING: 'calling', REPLYING: 'calling', REPORT: 'report', ROGER_REPORT: 'roger', ROGERS: 'ending', SIGNOFF: 'ending' };

export interface InHand {
  call: string;
  grid: string;
  progress: Progress;
  dialHz: number;
  txFreq: number;
  startMs: number | null;
  rptSent: string;
  rptRcvd: string;
}

/** The QSO in hand as a QSO: what the other sent to me in the decodes (since it started, or the last 10 minutes)
 * is its count, last message and SNR; heard if they were. */
export function current(h: InHand, myCall: string, myGrid: string, decodes: FtDecode[], nowMs: number): Qso {
  const me = myCall.toUpperCase();
  const them = h.call.toUpperCase();
  const from = h.startMs ?? nowMs - 10 * 60_000;
  let count = 0;
  let last: FtDecode | null = null;
  for (const d of decodes) {
    if (d.periodMs < from) continue;
    if (stepsOf(d.message).some((s) => s.from === them && s.to === me)) {
      count++;
      last = d;
    }
  }
  const reports = [h.rptSent && `sent ${h.rptSent}`, h.rptRcvd && `rcvd ${h.rptRcvd}`].filter(Boolean).join(' · ');
  return {
    key: `mine|${them}`,
    dialHz: h.dialHz,
    a: me,
    b: them,
    heardA: true,
    heardB: !!last,
    firstMs: h.startMs ?? nowMs,
    lastMs: last ? Math.max(last.periodMs, h.startMs ?? 0) : nowMs,
    stage: STAGE_OF_PROGRESS[h.progress],
    last: last?.message ?? (reports || 'Calling'),
    freq: last?.freq ?? h.txFreq,
    snr: last?.snr ?? NaN,
    count,
    gridA: myGrid,
    gridB: h.grid,
    mine: 'now',
  };
}

const FT = /^(FT8|FT4|FT2|FST4|JS8|JTTY|RTTY|Q?PSK\d+)$/;

/** The logged FT8, FT4, FT2, FST4, JS8, JTTY, RTTY and PSK QSOs (newest first) begun in the last `spanMs`, as QSOs: their SNR the report sent. */
export function logged(rows: { id: number; fields: LF.Fields }[], myCall: string, myGrid: string, nowMs: number, spanMs: number): Qso[] {
  const out: Qso[] = [];
  for (const r of rows) {
    const f = r.fields;
    if (!FT.test(LF.modeOf(f))) continue;
    const on = LF.fromAdif(f.QSO_DATE ?? '', f.TIME_ON ?? '');
    if (!Number.isFinite(on) || on < nowMs - spanMs || on > nowMs + 60_000) continue;
    const off = LF.fromAdif(f.QSO_DATE_OFF || f.QSO_DATE || '', f.TIME_OFF ?? '');
    const sent = (f.RST_SENT ?? '').trim();
    const rcvd = (f.RST_RCVD ?? '').trim();
    out.push({
      key: `log|${r.id}`,
      dialHz: Math.round(Number(f.FREQ ?? '') * 1e6) || 0,
      a: (f.STATION_CALLSIGN || myCall).toUpperCase(),
      b: (f.CALL ?? '').toUpperCase(),
      heardA: true,
      heardB: true,
      firstMs: on,
      lastMs: Number.isFinite(off) && off >= on ? off : on,
      stage: 'done',
      last: ['Logged', sent && `sent ${sent}`, rcvd && `rcvd ${rcvd}`].filter(Boolean).join(' · '),
      freq: 0,
      snr: /^[+-]?\d+$/.test(sent) ? Number(sent) : NaN,
      count: 0,
      gridA: f.MY_GRIDSQUARE || myGrid,
      gridB: f.GRIDSQUARE ?? '',
      mine: 'before',
      mode: LF.modeOf(f),
    });
  }
  return out.sort((x, y) => y.firstMs - x.firstMs);
}

/** The QSOs to show for a choice of whose: everyone's (as tracked), mine now, mine earlier, or both of mine (now
 * first). A logged QSO with the one in hand's call, logged after it started, is that one: shown once, as now. */
export function chosen(whose: Whose, tracked: Qso[], now: Qso[], before: Qso[]): Qso[] {
  if (whose === 'all') return tracked;
  if (whose === 'now') return now;
  if (whose === 'before') return before;
  const dup = (b: Qso) => now.some((n) => n.b === b.b && b.firstMs >= n.firstMs - 60_000 && n.stage !== 'done');
  return [...now, ...before.filter((b) => !dup(b))];
}

/** The other station's grid for the map: as heard or logged, else QRZ.com's (`qrz`), else ''. */
export const gridOf = (q: Qso, qrz: (call: string) => string | undefined): string => q.gridB || qrz(q.b) || '';

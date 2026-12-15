// The TX log: every over this session sends, kept by the server (its database) with its readings, a step at a time,
// and the station and radio it went out as. The Transmit panel carries the messages on /ws/tx; the TX summary panel
// and the history window read them here.

import { create } from 'zustand';
import type { TxHistory, TxHistoryPage, TxOver } from '../wire/gen/control_pb';
import { loadStation, onStation } from './station';

type Send = (m: unknown) => number;

let send: Send | null = null;
const pending = new Map<number, { ok: (v: never) => void; fail: (e: Error) => void }>();

/** How many of the latest overs the summary panel lists a page at a time. */
export const RECENT = 10;

interface TxLogStore {
  connected: boolean;
  /** The newest over, whole (its steps and spectrum): null until one is known. */
  last: TxOver | null;
  /** Bumped at each over that ends (lists re-ask for their page). */
  version: number;
  /** The history window: open, and the over it shows (null: the list). */
  open: boolean;
  focus: bigint | null;
}

export const useTxLog = create<TxLogStore>(() => ({ connected: false, last: null, version: 0, open: false, focus: null }));

/** Open the history window (on an over: its details). */
export function openHistory(focus: bigint | null = null): void {
  useTxLog.setState({ open: true, focus });
}

/** The station this page transmits as: each over is logged with it. */
function sendStation(): void {
  const s = loadStation();
  send?.({ case: 'txStation', value: { call: s.call, locator: s.locator } });
}
onStation(sendStation);

/** The Transmit panel's socket (null: none). */
export function attach(s: Send | null): void {
  send = s;
  for (const p of pending.values()) p.fail(new Error('the connection to the server went'));
  pending.clear();
  useTxLog.setState({ connected: !!s });
  if (!s) return;
  sendStation();
  // (the newest over, whole, for the summary: if the log has one)
  void query({ limit: 1 })
    .then((p) => (p.overs[0] && p.overs[0].id !== useTxLog.getState().last?.id ? get(p.overs[0].id) : null))
    .then((o) => {
      if (o && !useTxLog.getState().last) useTxLog.setState({ last: o });
    })
    .catch(() => {});
}

function ask<T>(msg: unknown): Promise<T> {
  if (!send) return Promise.reject(new Error('not connected'));
  const req = send(msg);
  return new Promise<T>((ok, fail) => pending.set(req, { ok: ok as (v: never) => void, fail }));
}

/** From the server: an over (req 0: one of this session's just ended, already logged). */
export function receivedOver(o: TxOver, req: number): void {
  const p = pending.get(req);
  if (req && p) {
    pending.delete(req);
    p.ok(o as never);
    return;
  }
  if (req) return;
  useTxLog.setState((s) => ({ last: o, version: s.version + 1 }));
}

export function receivedPage(page: TxHistoryPage, req: number): void {
  const p = pending.get(req);
  if (!p) return;
  pending.delete(req);
  p.ok(page as never);
}

/** An error answering one of the log's requests: true if it was one (it's the asker's to show). */
export function receivedError(message: string, req: number): boolean {
  const p = pending.get(req);
  if (!p) return false;
  pending.delete(req);
  p.fail(new Error(message));
  return true;
}

export type Query = Partial<Omit<TxHistory, '$typeName' | '$unknown'>>;

/** A page of the session's log. */
export function query(q: Query): Promise<TxHistoryPage> {
  return ask({ case: 'txHistory', value: q });
}

/** One over, whole. */
export function get(id: bigint): Promise<TxOver> {
  return ask({ case: 'txOverGet', value: { id } });
}

/** Remove overs (`all`: the whole log); the first page after. */
export function remove(ids: bigint[], all = false): Promise<TxHistoryPage> {
  return ask({ case: 'txHistoryDelete', value: { ids, all } }).then((p) => {
    const last = useTxLog.getState().last;
    if (last && (all || ids.includes(last.id))) useTxLog.setState({ last: null });
    useTxLog.setState((s) => ({ version: s.version + 1 }));
    return p as TxHistoryPage;
  });
}

// ---------------------------------------------------------------------------------------------------------------
// Reading an over

/** The series a step chart can draw, as the over keeps them. */
export type SeriesKey = 'sFwdW' | 'sFwdAvgW' | 'sRevW' | 'sSwr' | 'sCurrentA' | 'sTempC' | 'sAmpTempC' | 'sBackoffDb' | 'sOutDbfs' | 'sMicDbfs' | 'sAlcDb';

/** Occupied bandwidth (the span holding 99% of the power) of a spectrum in dB across ±`hz`; and its edges. */
export function occupied(db: ArrayLike<number>, hz: number, share = 0.99): { bw: number; lo: number; hi: number } | null {
  const n = db.length;
  if (!n || !hz) return null;
  const p = Array.from({ length: n }, (_, i) => 10 ** (db[i]! / 10));
  const total = p.reduce((a, b) => a + b, 0);
  if (!(total > 0)) return null;
  const tail = (total * (1 - share)) / 2;
  let a = 0;
  let acc = 0;
  while (a < n - 1 && acc + p[a]! < tail) acc += p[a++]!;
  let b = n - 1;
  acc = 0;
  while (b > a && acc + p[b]! < tail) acc += p[b--]!;
  const at = (i: number) => -hz + ((i + 0.5) / n) * 2 * hz;
  const step = (2 * hz) / n;
  return { lo: at(a) - step / 2, hi: at(b) + step / 2, bw: (b - a + 1) * step };
}

/** The live as-sent spectrum from the status's bytes ((dB + 120) × 2). */
export function spectrumDb(b: Uint8Array): Float32Array {
  const out = new Float32Array(b.length);
  for (let i = 0; i < b.length; i++) out[i] = b[i]! / 2 - 120;
  return out;
}

/** The band of a frequency in a short form: "14.074 MHz". */
export function mhz(hz: number): string {
  return `${(hz / 1e6).toFixed(hz % 1000 === 0 ? 3 : 4)} MHz`;
}

export function duration(s: number): string {
  if (s < 60) return `${s.toFixed(1)} s`;
  const m = Math.floor(s / 60);
  return `${m}:${String(Math.round(s - m * 60)).padStart(2, '0')}`;
}

/** Total time on the air, as "1 h 04 m", "12 m 30 s", "45 s". */
export function airtime(s: number): string {
  if (s < 60) return `${Math.round(s)} s`;
  if (s < 3600) return `${Math.floor(s / 60)} m ${String(Math.round(s % 60)).padStart(2, '0')} s`;
  return `${Math.floor(s / 3600)} h ${String(Math.floor((s % 3600) / 60)).padStart(2, '0')} m`;
}

// (made once: a locale's formatter is slow to make, and the history's rows ask for one each)
let fmt: { time: Intl.DateTimeFormat; day: Intl.DateTimeFormat } | null = null;

/** An over's start, local time: "14:03:15" today, else "11 Dec 14:03:15". */
export function when(ms: bigint | number, now = Date.now()): string {
  fmt ??= { time: new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false }), day: new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short' }) };
  const d = new Date(Number(ms));
  const t = fmt.time.format(d);
  if (new Date(now).toDateString() === d.toDateString()) return t;
  return `${fmt.day.format(d)} ${t}`;
}

/** A CSV of overs (the history window's export). */
export function csv(overs: TxOver[]): string {
  const cols: [string, (o: TxOver) => string | number | boolean][] = [
    ['start_utc', (o) => new Date(Number(o.startMs)).toISOString()],
    ['duration_s', (o) => o.durationS.toFixed(2)],
    ['call', (o) => o.call],
    ['locator', (o) => o.locator],
    ['radio_name', (o) => o.radioName],
    ['radio_mac', (o) => o.radio],
    ['radio_ip', (o) => o.radioAddress],
    ['freq_hz', (o) => o.freqHz],
    ['band', (o) => o.band],
    ['mode', (o) => o.mode],
    ['text', (o) => o.text],
    ['result', (o) => o.result],
    ['cut', (o) => o.cut],
    ['peak_w', (o) => o.peakW.toFixed(2)],
    ['avg_w', (o) => o.avgW.toFixed(2)],
    ['rev_w', (o) => o.revW.toFixed(2)],
    ['swr_max', (o) => o.swrMax.toFixed(2)],
    ['swr_avg', (o) => o.swrAvg.toFixed(2)],
    ['drive', (o) => o.drive4],
    ['drive_db', (o) => o.driveDb.toFixed(1)],
    ['level_db', (o) => o.levelDb.toFixed(1)],
    ['backoff_db', (o) => o.backoffDb.toFixed(1)],
    ['pa_temp_c', (o) => o.tempC.toFixed(0)],
    ['pa_current_a', (o) => o.currentA.toFixed(2)],
    ['mic_min_dbfs', (o) => fin(o.micMin)],
    ['mic_avg_dbfs', (o) => fin(o.micAvg)],
    ['mic_max_dbfs', (o) => fin(o.micMax)],
    ['out_dbfs', (o) => fin(o.outDbfs)],
    ['alc_db', (o) => fin(o.alcDb)],
    ['puresignal', (o) => o.ps],
    ['faults', (o) => o.faults.join(' ')],
  ];
  const q = (v: string | number | boolean) => {
    const s = String(v);
    return /[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
  };
  return [cols.map((c) => c[0]).join(','), ...overs.map((o) => cols.map((c) => q(c[1](o))).join(','))].join('\n') + '\n';
}

function fin(v: number): string {
  return Number.isFinite(v) ? v.toFixed(1) : '';
}

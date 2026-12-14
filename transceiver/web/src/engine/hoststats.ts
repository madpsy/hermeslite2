// The server computer's own figures (processor, memory, network, load, disks), as the server sends them each second:
// the newest, how near its limit each is, and the past the graphs draw (the server keeps it: /api/host).

import { create } from 'zustand';
import type { HostStats } from '../wire/gen/control_pb';

export type Metric = 'cpu' | 'mem' | 'net' | 'load' | 'disk';
export type Level = 'ok' | 'warn' | 'crit';

/** The processor and the network are judged on this many seconds' mean: a moment's burst is no trouble. */
const JUDGED_OVER = 5;

/** The last few seconds' figures, oldest first. */
export const useHost = create<{ recent: HostStats[] }>(() => ({ recent: [] }));

/** The server's figures, come. */
export function push(s: HostStats): void {
  useHost.setState(({ recent }) => ({ recent: [...recent, s].slice(-JUDGED_OVER) }));
}

const at = (v: number, warn: number, crit: number): Level => (v >= crit ? 'crit' : v >= warn ? 'warn' : 'ok');
const mean = (v: number[]) => v.reduce((a, x) => a + x, 0) / Math.max(1, v.length);
export const worst = (l: Level[]): Level => (l.includes('crit') ? 'crit' : l.includes('warn') ? 'warn' : 'ok');

/** Where each metric turns amber and red, in its graph's units (% or, for the load, tasks a core). */
export const LIMITS = { cpu: [80, 95], mem: [85, 95], net: [70, 90], load: [1, 2] } as const;

const GB = 1e9;
/** A disk by the space left, as a small one and a huge one differ: under a tenth and 50 GB; under 3% and 10 GB. */
export function diskLevel(used: number, total: number): Level {
  const free = total - used;
  if (!total) return 'ok';
  if (free < 1 * GB || (free < 0.03 * total && free < 10 * GB)) return 'crit';
  return free < 0.1 * total && free < 50 * GB ? 'warn' : 'ok';
}

/** The busiest interface's busier direction, % of its link's rate; null: no link's rate known. */
export function linkUse(s: HostStats): number | null {
  const u = s.nets.filter((n) => n.linkBps > 0n).map((n) => (Math.max(n.rxBps, n.txBps) / Number(n.linkBps)) * 100);
  return u.length ? Math.max(...u) : null;
}

export const memUse = (s: HostStats): number | null => (s.memTotal > 0n ? (Number(s.memUsed) / Number(s.memTotal)) * 100 : null);
export const diskUse = (s: HostStats): number | null => (s.disks[0] && s.disks[0].total > 0n ? (Number(s.disks[0].used) / Number(s.disks[0].total)) * 100 : null);

/** How near its limit each is. */
export function levels(recent: HostStats[]): Record<Metric, Level> {
  const s = recent[recent.length - 1];
  if (!s) return { cpu: 'ok', mem: 'ok', net: 'ok', load: 'ok', disk: 'ok' };
  // (macOS keeps its memory full and says itself when it's short)
  const mem: Level = s.memPressure ? (s.memPressure >= 4 ? 'crit' : s.memPressure >= 2 ? 'warn' : 'ok') : at(memUse(s) ?? 0, ...LIMITS.mem);
  return {
    cpu: at(mean(recent.map((r) => r.cpu)), ...LIMITS.cpu),
    mem,
    net: at(mean(recent.map((r) => linkUse(r) ?? 0)), ...LIMITS.net),
    load: at((s.load[0] ?? 0) / Math.max(1, s.cores.length), ...LIMITS.load),
    disk: worst(s.disks.map((d) => diskLevel(Number(d.used), Number(d.total)))),
  };
}

// ---------------------------------------------------------------------------------------------------------------
// The past

type Col = (number | null)[];
/** The history's columns, as /api/host gives them (null: not known). */
export interface Past {
  step_s: number;
  t: number[];
  cpu: Col;
  cpu_max: Col;
  own: Col;
  rx: Col;
  rx_max: Col;
  tx: Col;
  tx_max: Col;
  mem: Col;
  load: Col;
  disk: Col;
}
export interface About {
  name: string;
  os: string;
  cpu: string;
  cores: number;
}

/** The spans to look back over, seconds. */
export const SPANS: [number, string][] = [
  [300, '5 min'],
  [3600, '1 hour'],
  [86400, '24 hours'],
];

export async function fetchPast(span: number): Promise<Past & { host: About | null; uptime_s: number | null }> {
  const r = await fetch(`/api/host?span=${span}`, { cache: 'no-store' });
  if (!r.ok) throw new Error(`${r.status}`);
  return (await r.json()) as Past & { host: About | null; uptime_s: number | null };
}

const COLS = ['cpu', 'cpu_max', 'own', 'rx', 'rx_max', 'tx', 'tx_max', 'mem', 'load', 'disk'] as const;

/** A second's figures put on the end of a second-by-second past (if they aren't in it already), the oldest dropped. */
export function append(p: Past, s: HostStats, span: number): Past {
  const t = Number(s.timeMs);
  if (p.t.length && t <= p.t[p.t.length - 1]!) return p;
  const v: Record<(typeof COLS)[number], number | null> = {
    cpu: s.cpu,
    cpu_max: s.cpu,
    own: s.ownCpu,
    rx: s.rxBps,
    rx_max: s.rxBps,
    tx: s.txBps,
    tx_max: s.txBps,
    mem: memUse(s),
    load: s.load[0] ?? null,
    disk: diskUse(s),
  };
  const from = p.t.findIndex((x) => x >= t - span * 1000);
  const cut = from < 0 ? p.t.length : from;
  const out = { step_s: p.step_s, t: [...p.t.slice(cut), t] } as Past;
  for (const c of COLS) out[c] = [...p[c].slice(cut), v[c]];
  return out;
}

/** The point nearest a time, or null when there's none within two steps. */
export function nearest(p: Past, t: number): number | null {
  let best = -1;
  for (let i = 0; i < p.t.length; i++) if (best < 0 || Math.abs(p.t[i]! - t) < Math.abs(p.t[best]! - t)) best = i;
  return best >= 0 && Math.abs(p.t[best]! - t) <= p.step_s * 2000 ? best : null;
}

/** A column drawn in a box `w` × `h`, time across from `t0` to `t1` and 0 to `max` up: its runs of points (a gap where
 * nothing was known or measured), each a list of x, y. */
export function runs(p: Past, col: Col, t0: number, t1: number, max: number, w: number, h: number): [number, number][][] {
  const out: [number, number][][] = [];
  let run: [number, number][] = [];
  let last = -Infinity;
  for (let i = 0; i < p.t.length; i++) {
    const v = col[i];
    const t = p.t[i]!;
    if (v === null || v === undefined || t - last > p.step_s * 3000) {
      if (run.length) out.push(run);
      run = [];
    }
    if (v === null || v === undefined) continue;
    last = t;
    run.push([((t - t0) / (t1 - t0)) * w, h - (Math.min(v, max) / max) * h]);
  }
  if (run.length) out.push(run);
  return out;
}

/** The top of a scale over `v`: 1, 2 or 5 times a power of ten. */
export function nice(v: number): number {
  if (!(v > 0)) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  return [1, 2, 5, 10].map((k) => k * p).find((k) => k >= v * 0.999)!;
}

// ---------------------------------------------------------------------------------------------------------------
// In words

/** A rate in Mb/s: 0.3, 4.2, 74, 940; Gb/s from 1000. */
export function rate(bps: number): string {
  const m = bps / 1e6;
  return m >= 999.5 ? `${(m / 1000).toFixed(1)}G` : m >= 9.95 ? m.toFixed(0) : m.toFixed(1);
}
/** A link's rate: "1 Gb/s", "866 Mb/s". */
export const link = (bps: number): string => (bps >= 1e9 ? `${+(bps / 1e9).toFixed(1)} Gb/s` : `${Math.round(bps / 1e6)} Mb/s`);
/** Memory, as systems count it (a GB of 1024³). */
export const mem = (b: number): string => {
  const g = b / 2 ** 30;
  return g >= 100 ? `${g.toFixed(0)} GB` : g >= 1 ? `${g.toFixed(1)} GB` : `${(b / 2 ** 20).toFixed(0)} MB`;
};
/** A disk's, as disks are sold (a GB of 1000³). */
export const disk = (b: number): string => (b >= 1e12 ? `${(b / 1e12).toFixed(2)} TB` : b >= 1e10 ? `${(b / 1e9).toFixed(0)} GB` : `${(b / 1e9).toFixed(1)} GB`);
export function uptime(s: number): string {
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  return d ? `${d} d ${h} h` : h ? `${h} h ${m} min` : `${m} min`;
}

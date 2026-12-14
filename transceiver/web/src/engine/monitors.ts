// Monitoring layouts: a named set of panes (their bands, zoom and display), the receivers in them (frequency, mode,
// passband) with their place in the mix. Kept in this browser.

import { type Layout, cleanLayout } from './panes';
import { STRIP, type Strip } from './mixer';

export interface MonitorRx {
  freq: number;
  mode: number;
  lowHz: number;
  highHz: number;
  strip: Strip;
}

export interface Monitor {
  name: string;
  layout: Layout;
  receivers: MonitorRx[];
}

const KEY = 'hl2trx.monitors';
export const MAX_RECEIVERS = 16;

interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
}

function cleanStrip(v: unknown): Strip {
  const s = (v ?? {}) as Partial<Strip>;
  const n = (x: unknown, lo: number, hi: number, d: number) => (typeof x === 'number' && Number.isFinite(x) ? Math.max(lo, Math.min(hi, x)) : d);
  return { level: n(s.level, 0, 1.5, STRIP.level), pan: n(s.pan, -1, 1, 0), mute: s.mute === true, solo: s.solo === true };
}

export function cleanMonitor(v: unknown): Monitor | null {
  const m = v as Partial<Monitor> | null;
  if (!m || typeof m.name !== 'string' || !m.name.trim()) return null;
  const layout = cleanLayout(m.layout);
  if (!layout) return null;
  const receivers = (Array.isArray(m.receivers) ? m.receivers : [])
    .filter((r) => r && Number.isFinite(r.freq) && r.freq > 0 && r.freq < 62e6 && Number.isInteger(r.mode) && Number.isFinite(r.lowHz) && Number.isFinite(r.highHz) && r.lowHz < r.highHz)
    .slice(0, MAX_RECEIVERS)
    .map((r) => ({ freq: r.freq, mode: r.mode, lowHz: r.lowHz, highHz: r.highHz, strip: cleanStrip(r.strip) }));
  return { name: m.name.trim().slice(0, 40), layout, receivers };
}

export function load(s: Store): Monitor[] {
  try {
    const v = JSON.parse(s.getItem(KEY) ?? '[]') as unknown;
    return Array.isArray(v) ? v.map(cleanMonitor).filter((m): m is Monitor => m !== null) : [];
  } catch {
    return [];
  }
}

/** Saved (replacing one of the same name), sorted by name. */
export function save(s: Store, m: Monitor): Monitor[] {
  const list = [...load(s).filter((x) => x.name !== m.name), m].sort((a, b) => a.name.localeCompare(b.name));
  s.setItem(KEY, JSON.stringify(list));
  return list;
}

export function remove(s: Store, name: string): Monitor[] {
  const list = load(s).filter((x) => x.name !== name);
  s.setItem(KEY, JSON.stringify(list));
  return list;
}

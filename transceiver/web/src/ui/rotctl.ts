// The antenna rotator from the page: the server talks to rotctld (server/src/rotator.rs) and says where it points
// (the store's `rotator`); signed-in pages point it at a heading, a place (a spot's country, a lookup, a map click:
// the bearing from the station's locator), stop it or park it.

import { notify, useStore } from '../store';
import * as MH from '../engine/maidenhead';
import { loadStation } from '../engine/station';

export interface Config {
  enabled: boolean;
  host: string;
  port: number;
  /** The antenna's beamwidth, degrees (10–180). */
  beam_deg: number;
  /** Where Park turns it; null: the rotator's own park position. */
  park_deg: number | null;
}

/** What the Test button found. */
export type Probe = { ok: true; model: string; min: number; max: number; azimuth: number | null; elevation: number | null } | { ok: false; error: string };

/** Try a rotctld at an address (saved or not). */
export async function probe(host: string, port: number): Promise<Probe> {
  try {
    const r = await fetch('/api/rotator/test', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ host, port }) });
    const j = (await r.json().catch(() => null)) as (Probe & { error?: string }) | null;
    if (!r.ok) return { ok: false, error: j?.error ?? `HTTP ${r.status}` };
    return j ?? { ok: false, error: 'no answer' };
  } catch (e) {
    return { ok: false, error: (e as Error).message };
  }
}

/** The connection as words: "Connected to host:port", "Retrying in 12 s (attempt 5): why", "Off". */
export function linkState(s: { enabled: boolean; connected: boolean; address: string; error: string; nextTryMs: number; tries: number } | null | undefined, now = Date.now()): { text: string; kind: 'ok' | 'warn' | 'off' } {
  if (!s || !s.enabled) return { text: 'Off', kind: 'off' };
  if (s.connected) return { text: `Connected to ${s.address}`, kind: 'ok' };
  if (s.nextTryMs > 0) {
    const secs = Math.max(0, Math.ceil((s.nextTryMs - now) / 1000));
    return { text: `${secs > 0 ? `Retrying in ${secs} s` : 'Retrying now'} (attempt ${s.tries + 1})${s.error ? `: ${s.error}` : ''}`, kind: 'warn' };
  }
  return { text: `Connecting to ${s.address}…`, kind: 'warn' };
}

/** Whether this page may move it now: signed in, and the server connected to it. */
export function canPoint(): boolean {
  const st = useStore.getState();
  return st.access === 'full' && !!st.rotator?.connected;
}

/** The bearing from this station to a place, or null (no locator set for the session). */
export function bearingTo(p: MH.LatLon): number | null {
  const me = MH.toLatLon(loadStation().locator);
  return me ? MH.between(me, p).deg : null;
}

async function send(body: object): Promise<boolean> {
  try {
    const r = await fetch('/api/rotator/move', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? `HTTP ${r.status}`);
    return true;
  } catch (e) {
    notify(`Rotator: ${(e as Error).message}`);
    return false;
  }
}

export const point = (az: number) => send({ what: 'point', az: ((az % 360) + 360) % 360 });
export const stop = () => send({ what: 'stop' });
export const park = () => send({ what: 'park' });

/** Point at a place, saying where (`what`: "JA1XYZ", "the map's point"). */
export async function pointAt(p: MH.LatLon, what: string): Promise<void> {
  const b = bearingTo(p);
  if (b === null) return notify('Set your locator (the station, in the top bar) to point the rotator at places');
  if (await point(b)) notify(`Rotator: turning to ${Math.round(b)}° for ${what}`);
}

export async function loadConfig(): Promise<Config> {
  const r = await fetch('/api/rotator', { cache: 'no-store' });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return (await r.json()) as Config;
}

export async function saveConfig(c: Config): Promise<Config> {
  const r = await fetch('/api/rotator', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(c) });
  const j = (await r.json().catch(() => null)) as (Config & { error?: string }) | null;
  if (!r.ok) throw new Error(j?.error ?? `HTTP ${r.status}`);
  return j!;
}

/** "62.9° · asked 64.3° · Δ1.4°": where it points, and what it was asked when it was. */
export function readout(s: { hasPosition: boolean; azimuth: number; targetAz?: number }): string {
  if (!s.hasPosition) return '—';
  const az = ((s.azimuth % 360) + 360) % 360;
  if (s.targetAz === undefined) return `${az.toFixed(1)}°`;
  const t = ((s.targetAz % 360) + 360) % 360;
  const d = Math.abs(((az - t + 540) % 360) - 180);
  return `${az.toFixed(1)}° · asked ${t.toFixed(1)}° · Δ${d.toFixed(1)}°`;
}

/** The heading a click on a compass rose of `size` (centre at size/2) asks: north up, clockwise. */
export function roseHeading(x: number, y: number, size: number): number {
  const dx = x - size / 2;
  const dy = size / 2 - y;
  return Math.round(((Math.atan2(dx, dy) * 180) / Math.PI + 360) % 360);
}

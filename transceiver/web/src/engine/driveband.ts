// Drive and level for all bands at once (the default), or remembered for each band: each radio's choice, and each
// band's values while it is per band. A band not set yet takes the values in use when it is first transmitted on.
// Under a transverter the band is the transverter (its IF is some HL2 band, shared with that band's own use).

import { bandName } from './oc';

export interface Drive {
  drive4: number;
  driveDb: number;
}

export interface DriveBands {
  perBand: boolean;
  bands: Record<string, Drive>;
}

interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
}

const key = (radio: string) => `hl2trx.driveband.${radio}`;

export const DEFAULT: DriveBands = { perBand: false, bands: {} };

/** A drive as the controls allow it, or null. */
export function clean(v: unknown): Drive | null {
  const x = (v && typeof v === 'object' ? v : {}) as Partial<Drive>;
  const d4 = Number(x.drive4);
  const db = Number(x.driveDb);
  if (!Number.isFinite(d4) || !Number.isFinite(db)) return null;
  return { drive4: Math.round(Math.max(0, Math.min(15, d4))), driveDb: Math.max(-40, Math.min(0, Math.round(db * 2) / 2)) };
}

export function load(st: Store, radio: string): DriveBands {
  try {
    const j = JSON.parse(st.getItem(key(radio)) ?? 'null') as { perBand?: unknown; bands?: Record<string, unknown> } | null;
    const bands: Record<string, Drive> = {};
    for (const [b, v] of Object.entries(j?.bands ?? {})) {
      const d = clean(v);
      if (d && b.length <= 40) bands[b] = d;
    }
    return { perBand: j?.perBand === true, bands };
  } catch {
    return DEFAULT;
  }
}

export function save(st: Store, radio: string, d: DriveBands): void {
  st.setItem(key(radio), JSON.stringify(d));
}

/** The band a transmit frequency (Hz) is on, for its drive: the transverter in use, else the HL2's band. */
export function bandKey(hz: number, xvtr: string): string {
  return xvtr ? `xvtr:${xvtr}` : bandName(hz);
}

/** `band`'s drive now `v` (kept only while per band). */
export function remember(d: DriveBands, band: string, v: Drive): DriveBands {
  const c = clean(v);
  if (!d.perBand || !c) return d;
  return { ...d, bands: { ...d.bands, [band]: c } };
}

/** What to transmit `band` at: its own drive while per band, if it has one (else: as now). */
export function recall(d: DriveBands, band: string): Drive | undefined {
  return d.perBand ? d.bands[band] : undefined;
}

/** Per band on (the band's drive starts as `now`) or off (all bands at the drive in use). */
export function setPerBand(d: DriveBands, on: boolean, band: string, now: Drive): DriveBands {
  if (!on) return { ...d, perBand: false };
  return remember({ ...d, perBand: true }, band, now);
}

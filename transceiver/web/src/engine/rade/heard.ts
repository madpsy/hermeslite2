// The callsigns RADE has heard (V1's read from the ends of overs, V2's from the stream through them), one row per
// callsign, newest first: kept in this browser.

/** A callsign heard: when it was last read (the SNR and offset then, the receiver's dial), in which RADE (RADEV1,
 * RADEV2), and in how many overs. */
export interface Heard {
  call: string;
  at: number;
  snr: number;
  offset: number;
  hz: number;
  overs: number;
  mode: string;
}

interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
  removeItem(k: string): void;
}

const KEY = 'hl2trx.rade.heard';
export const HEARD_MAX = 200;

/** A heard callsign into the list: its row moved to the top, its overs counted (`again`: read again in the same over,
 * as V2 reads it every few seconds: not counted), the list kept to HEARD_MAX. */
export function addHeard(list: Heard[], h: Omit<Heard, 'overs'>, again = false): Heard[] {
  const was = list.find((x) => x.call === h.call);
  const overs = (was?.overs ?? 0) + (again && was ? 0 : 1);
  return [{ ...h, overs }, ...list.filter((x) => x.call !== h.call)].slice(0, HEARD_MAX);
}

export function loadHeard(st: Store): Heard[] {
  try {
    const x = JSON.parse(st.getItem(KEY) ?? '[]') as unknown;
    if (!Array.isArray(x)) return [];
    const fin = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : NaN);
    return x
      .filter((h): h is Heard => !!h && typeof h === 'object' && typeof (h as Heard).call === 'string' && /^[A-Z0-9/]{1,32}$/.test((h as Heard).call) && Number.isFinite((h as Heard).at))
      .map((h) => ({
        call: h.call,
        at: h.at,
        snr: fin(h.snr),
        offset: fin(h.offset),
        hz: Number.isFinite(h.hz) ? h.hz : 0,
        overs: Math.max(1, Math.floor(Number(h.overs)) || 1),
        // (kept from before there was V2: V1's)
        mode: h.mode === 'RADEV2' ? 'RADEV2' : 'RADEV1',
      }))
      .slice(0, HEARD_MAX);
  } catch {
    return [];
  }
}

export function saveHeard(st: Store, list: Heard[]): void {
  try {
    if (list.length) st.setItem(KEY, JSON.stringify(list));
    else st.removeItem(KEY);
  } catch {
    /* (full: kept for this page) */
  }
}

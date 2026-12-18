// The callsigns RADE has heard (read from the ends of overs), one row per callsign, newest first: kept in this browser.

/** A callsign heard: its last end of over (when, the SNR and offset then, the receiver's dial) and how many. */
export interface Heard {
  call: string;
  at: number;
  snr: number;
  offset: number;
  hz: number;
  overs: number;
}

interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
  removeItem(k: string): void;
}

const KEY = 'hl2trx.rade.heard';
export const HEARD_MAX = 200;

/** A heard callsign into the list: its row moved to the top, its overs counted, the list kept to HEARD_MAX. */
export function addHeard(list: Heard[], h: Omit<Heard, 'overs'>): Heard[] {
  const was = list.find((x) => x.call === h.call);
  return [{ ...h, overs: (was?.overs ?? 0) + 1 }, ...list.filter((x) => x.call !== h.call)].slice(0, HEARD_MAX);
}

export function loadHeard(st: Store): Heard[] {
  try {
    const x = JSON.parse(st.getItem(KEY) ?? '[]') as unknown;
    if (!Array.isArray(x)) return [];
    const fin = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : NaN);
    return x
      .filter((h): h is Heard => !!h && typeof h === 'object' && typeof (h as Heard).call === 'string' && /^[A-Z0-9/]{1,8}$/.test((h as Heard).call) && Number.isFinite((h as Heard).at))
      .map((h) => ({ call: h.call, at: h.at, snr: fin(h.snr), offset: fin(h.offset), hz: Number.isFinite(h.hz) ? h.hz : 0, overs: Math.max(1, Math.floor(Number(h.overs)) || 1) }))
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

// The station: the operator's callsign and locator, kept in this browser (CW memories use the call; spots and
// reporting will use both).

export interface Station {
  call: string;
  locator: string;
}

const KEY = 'hl2trx.station';

/** A callsign as it can be sent: letters, digits and '/', upper case, at most 16. */
export function cleanCall(s: string): string {
  return s.toUpperCase().replace(/[^A-Z0-9/]/g, '').slice(0, 16);
}

/** A Maidenhead locator (4, 6 or 8 characters) or ''. */
export function cleanLocator(s: string): string {
  const t = s.trim();
  const m = /^([A-Ra-r]{2}[0-9]{2})([A-Xa-x]{2}([0-9]{2})?)?$/.exec(t);
  if (!m) return '';
  return m[1]!.toUpperCase() + (m[2] ? m[2].slice(0, 2).toLowerCase() + m[2].slice(2) : '');
}

export function loadStation(): Station {
  try {
    const j = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<Station> | null;
    return { call: cleanCall(String(j?.call ?? '')), locator: cleanLocator(String(j?.locator ?? '')) };
  } catch {
    return { call: '', locator: '' };
  }
}

export function saveStation(s: Station): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (storage blocked: kept for the page) */
  }
}

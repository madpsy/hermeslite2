// The station: the operator's callsign and locator, part of the saved session (every page on the session is the same
// station). Everything that needs them reads them here: CW memories, spots, the decoders and their transmitting.

import { useSyncExternalStore } from 'react';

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

/** A locator given for now by the program the session's WSJT-X UDP messages go to (a station on the move), and the
 *  station's own that it stands in for; never kept. */
let moved: { to: string; own: string } | null = null;

/** The program's locator ('' none): over the logbook's own too. */
export function movedTo(): string {
  return moved && keptStation().locator === moved.own ? moved.to : '';
}

/** Another locator for now ('': the station's own again). */
export function move(locator: string): void {
  const to = cleanLocator(locator);
  moved = to ? { to, own: keptStation().locator } : null;
  cached = null;
  for (const f of listeners) f();
}

/** The station as it goes out: with the program's locator, if it gave one. */
export function loadStation(): Station {
  const s = keptStation();
  return { ...s, locator: movedTo() || s.locator };
}

/** The station as kept (the editor's). */
export function keptStation(): Station {
  try {
    const j = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<Station> | null;
    return { call: cleanCall(String(j?.call ?? '')), locator: cleanLocator(String(j?.locator ?? '')) };
  } catch {
    return { call: '', locator: '' };
  }
}

/** The session's data key the station is kept under (the server reads it for the session list). */
export const STATION_KEY = KEY;

const listeners = new Set<() => void>();
let cached: Station | null = null;

export function saveStation(s: Station): void {
  const v = { call: cleanCall(s.call), locator: cleanLocator(s.locator) };
  try {
    localStorage.setItem(KEY, JSON.stringify(v));
  } catch {
    /* (storage blocked: kept for the page) */
  }
  cached = null;
  for (const f of listeners) f();
}

/** Called whenever the station changes; returns the unsubscribe. */
export function onStation(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

function snapshot(): Station {
  return (cached ??= loadStation());
}

/** The station, kept current. */
export function useStation(): Station {
  return useSyncExternalStore(onStation, snapshot, snapshot);
}

/** A call that can go in a standard FT8/FT4 message (as WSJT-X's standard calls: a prefix of 1–3 with a digit, a
 *  suffix of 1–3 letters), allowing a /P or /R or a compound prefix/suffix: enough to warn, not to refuse. */
export function callProblem(call: string): string | null {
  if (!call) return 'no callsign set';
  const base = call.split('/').sort((a, b) => b.length - a.length)[0] ?? '';
  if (!/^[A-Z0-9]{1,3}[0-9][A-Z]{1,4}$/.test(base) && !/^[A-Z][0-9]{2}[A-Z]{1,3}$/.test(base)) return `${call} doesn’t look like a callsign`;
  return null;
}

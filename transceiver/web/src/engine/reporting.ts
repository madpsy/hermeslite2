// Spots to PSK Reporter (FT8, FT4, FT2, FST4, WSPR, FST4W, JTTY, JS8) and WSPRnet (WSPR, FST4W), and decodes to the session's WSJT-X UDP listener: the
// server sends them, for the session's station, as the session's settings say. The decoders run here, so the page hands the server each cycle it decoded (every
// decode, as decoded: the server chooses what is reported, and never the station's own calls) and keeps it until the
// server has taken it: a cycle not taken (the connection dropped) is sent again when the page is back. The server
// takes a cycle once, however many pages send it.

import { useSyncExternalStore } from 'react';
import type { Fst4wPeriod } from './decoders/spec';

export interface Settings {
  /** Spots to PSK Reporter (FT8, FT4, FST4, WSPR and FST4W). */
  psk: boolean;
  /** WSPR and FST4W spots to WSPRnet. */
  wsprnet: boolean;
  /** This station on FreeDV Reporter's list while it receives RADE (off: the list only looked at). */
  freedv: boolean;
}

/** The session's data key (the server reads it too): {psk, wsprnet, freedv}, each on unless false. */
export const SETTINGS_KEY = 'hl2trx.reporting';

export function parseSettings(json: string | null | undefined): Settings {
  let v: Partial<Record<keyof Settings, unknown>> = {};
  try {
    const j = JSON.parse(json ?? '{}') as unknown;
    if (j && typeof j === 'object') v = j as typeof v;
  } catch {
    /* (unreadable: both on) */
  }
  return { psk: v.psk !== false, wsprnet: v.wsprnet !== false, freedv: v.freedv !== false };
}

const listeners = new Set<() => void>();
let cached: Settings | null = null;

// (the page's localStorage is its session's state, kept on the server)
export function loadSettings(): Settings {
  if (cached) return cached;
  let j: string | null = null;
  try {
    j = localStorage.getItem(SETTINGS_KEY);
  } catch {
    /* (no storage: both on) */
  }
  return (cached = parseSettings(j));
}

export function saveSettings(s: Settings): void {
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify({ psk: s.psk, wsprnet: s.wsprnet, freedv: s.freedv }));
  } catch {
    /* (storage blocked: kept for the page) */
  }
  cached = null;
  for (const f of listeners) f();
}

function onSettings(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

/** The session's settings, kept current. */
export function useSettings(): Settings {
  return useSyncExternalStore(onSettings, loadSettings);
}

/** A decoder's cycle, as the server takes it (DigiSpots). */
export interface Cycle {
  /** JTTY: a cycle is one message ended complete, its start the cycle's (WSJT-X spots no other). JS8: the stations a
   *  decode gave ("CALL: GRID"), its period's start and some ms (a period is decoded several times); and, with `psk`
   *  false, the messages whole ("CALL: TO TEXT"). */
  mode: 'FT8' | 'FT4' | 'FT2' | 'FST4' | `FST4W-${Fst4wPeriod}` | 'WSPR' | 'JTTY' | 'JS8';
  receiverId: number;
  /** The dial it was decoded on, Hz. */
  dialHz: number;
  /** Its start, ms since 1970. */
  periodMs: number;
  /** FT8, FT4, FT2, FST4 and FST4W: each decode's SNR, time offset (s), audio frequency (Hz), message, whether the decoder was unsure, and
   *  its a-priori type (0, or none given: none). */
  ft: { snr: number; dt: number; freq: number; message: string; lowConfidence: boolean; ap?: number }[];
  /** WSPR: each decode's ALL_WSPR.TXT line. */
  wspr: string[];
  /** The decoder's own choice (its window's checkboxes): its spots to PSK Reporter, and (WSPR, FST4W) to WSPRnet. The
   *  session's settings still decide first, here and on the server. */
  psk: boolean;
  wsprnet: boolean;
  /** The skimmer's (no receiver): not passed to the UDP listener, whose programs follow the radio's decoders. */
  skimmer?: true;
}

/** A cycle older than this is not sent (nor kept): the server takes none older. */
export const MAX_AGE_MS = 55 * 60 * 1000;
/** Cycles kept at most (an hour of FT4 on several receivers). */
export const MAX_KEPT = 4000;
/** A cycle sent but not taken this long after (connected all the while): sent again. */
export const RESEND_MS = 30_000;

interface Kept {
  c: Cycle;
  /** The request it went in, and when; null: not sent yet. */
  req: number | null;
  sentAt: number;
}

/** The cycles the server hasn't taken yet. `send` gives the request's id, or null when there's no connection. */
export class Outbox {
  private kept = new Map<string, Kept>();
  private byReq = new Map<number, string>();
  constructor(private send: (c: Cycle) => number | null) {}

  get size(): number {
    return this.kept.size;
  }

  /** A cycle decoded: sent now if it can be. */
  add(c: Cycle, now: number): void {
    const key = `${c.receiverId}|${c.mode}|${Math.round(c.dialHz)}|${c.periodMs}`;
    this.kept.set(key, { c, req: null, sentAt: 0 });
    while (this.kept.size > MAX_KEPT) this.forget(this.kept.keys().next().value as string);
    this.post(key, now);
  }

  /** The server took request `req`. */
  acked(req: number): void {
    const key = this.byReq.get(req);
    if (key === undefined) return;
    this.byReq.delete(req);
    if (this.kept.get(key)?.req === req) this.kept.delete(key);
  }

  /** A new connection (its hello sent): every cycle not taken, sent again. */
  connected(now: number): void {
    this.byReq.clear();
    for (const k of [...this.kept.keys()]) this.post(k, now);
  }

  /** Now and then: cycles too old forgotten, ones not taken for a while (or not sent) sent again. */
  tick(now: number): void {
    for (const [k, x] of [...this.kept]) if (x.req === null || now - x.sentAt >= RESEND_MS) this.post(k, now);
  }

  private post(key: string, now: number): void {
    const x = this.kept.get(key);
    if (!x) return;
    if (now - x.c.periodMs > MAX_AGE_MS) return this.forget(key);
    if (x.req !== null) this.byReq.delete(x.req);
    try {
      x.req = this.send(x.c);
    } catch {
      // (a cycle that can't be sent never will be: forgotten, and the decoders' other listeners still told)
      return this.forget(key);
    }
    x.sentAt = now;
    if (x.req !== null) this.byReq.set(x.req, key);
  }

  private forget(key: string): void {
    const x = this.kept.get(key);
    if (x?.req != null) this.byReq.delete(x.req);
    this.kept.delete(key);
  }
}

let outbox: Outbox | null = null;
let timer: ReturnType<typeof setInterval> | null = null;

/** The page's connection: how a cycle is sent (null: not connected). */
export function attach(send: (c: Cycle) => number | null): void {
  outbox = new Outbox(send);
  if (timer === null) timer = setInterval(() => outbox?.tick(Date.now()), 10_000);
}

/** The connection is new (its hello sent). */
export function connected(): void {
  outbox?.connected(Date.now());
}

/** The server took a request. */
export function acked(req: number): void {
  outbox?.acked(req);
}

/** A decoder's cycle: to the server, which decides where it goes (PSK Reporter, WSPRnet, the session's WSJT-X UDP
 *  listener, as the session's settings and the decoder's own choice say; nowhere, as often as not). Nothing decoded:
 *  nothing to send. */
export function cycle(c: Cycle): void {
  if (!outbox || (c.ft.length === 0 && c.wspr.length === 0) || !(c.dialHz > 0)) return;
  outbox.add(c, Date.now());
}

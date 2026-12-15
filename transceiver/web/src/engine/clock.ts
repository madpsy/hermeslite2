// The top bar's clock: UTC, the server computer's time and this browser's, one of them or two. UTC and the server's
// go by the server's clock (what the transmitter and the decoders' audio are timed by), as the pings tell it; the
// browser's by its own.

/** One clock, or two (the first above the second): a click steps on through them. */
export const CLOCKS = ['utc', 'server', 'browser', 'utc+server', 'utc+browser', 'server+browser'] as const;
export type ClockShown = (typeof CLOCKS)[number];
export type Which = 'utc' | 'server' | 'browser';

export const nextClock = (c: ClockShown): ClockShown => CLOCKS[(CLOCKS.indexOf(c) + 1) % CLOCKS.length]!;
export const clocksOf = (c: ClockShown): Which[] => c.split('+') as Which[];

export const NAMES: Record<Which, string> = { utc: 'UTC', server: 'Server', browser: 'Browser' };

/** Answers kept: the last half minute's, the quickest of them believed. */
const KEEP = 60;

/** How far the server's clock is ahead of this browser's. */
export class ServerClock {
  private seen: { off: number; trip: number }[] = [];

  /** A ping's answer: its round trip (ms), the server's clock in it and this one's on its arrival (ms since 1970). */
  pong(trip: number, server: number, here: number): void {
    if (!(trip >= 0) || !(server > 0)) return;
    const off = server - (here - trip / 2);
    const best = this.best();
    // (one of the clocks was set, or the computer slept: what was known of them is wrong now)
    if (best && Math.abs(off - best.off) > (trip + best.trip) / 2 + 20) this.seen = [];
    this.seen.push({ off, trip });
    if (this.seen.length > KEEP) this.seen.shift();
  }

  private best(): { off: number; trip: number } | null {
    return this.seen.reduce<{ off: number; trip: number } | null>((a, b) => (a && a.trip <= b.trip ? a : b), null);
  }

  /** The server's clock less this one, ms; null before the first answer. */
  offset(): number | null {
    return this.best()?.off ?? null;
  }
}

/** An error as the tooltips give it: "±20 µs", "±0.6 ms", "±12 ms". */
export function errText(ms: number): string {
  if (ms < 1) return `±${Math.max(1, Math.round(ms * 1000))} µs`;
  return `±${ms < 10 ? ms.toFixed(1) : Math.round(ms)} ms`;
}

/** The server computer's clock as its kernel reports it (absent: not known, as on Windows): the clock's line about
 *  it, and whether it's a warning (not synchronised, or out by more than 100 ms: FT8 starts to suffer). */
export function hostText(synced: boolean | undefined, errorMs: number | undefined): [string, boolean] {
  if (synced === undefined) return ['Server’s clock: its computer doesn’t say whether it’s synchronised', false];
  if (!synced) return ['Server’s clock: not synchronised: UTC, and the timing of FT8 and the other modes, may be off', true];
  if (errorMs === undefined) return ['Server’s clock: synchronised', false];
  return [`Server’s clock: synchronised, ${errText(errorMs)} (its computer’s estimate)`, errorMs > 100];
}

/** What places the radio's samples in time, for the status bar: the references seen lately. */
export function refsText(refs: string[]): string {
  const names: Record<string, string> = { window: 'stream frames', status: 'Tx status', snapshot: 'snapshots' };
  return refs.length ? `samples timed by ${refs.map((r) => names[r] ?? r).join(', ')}` : 'samples not timed (no references from the radio)';
}

/** The server's clock, as the pings on /ws/rx tell it. */
export const serverClock = new ServerClock();

/** Now by the server's clock (what the transmitter and the decoders' audio go by), ms since 1970; this browser's
 * until the first ping is answered. */
export const serverNow = (): number => Date.now() + (serverClock.offset() ?? 0);

const formats = new Map<string, Intl.DateTimeFormat>();

/** A format in a time zone ('': the browser's own); one this browser doesn't know: in UTC. */
function format(zone: string, opts: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const key = zone + JSON.stringify(opts);
  let f = formats.get(key);
  if (!f) {
    try {
      f = new Intl.DateTimeFormat('en-GB', { ...opts, ...(zone ? { timeZone: zone } : {}) });
    } catch {
      f = new Intl.DateTimeFormat('en-GB', { ...opts, timeZone: 'UTC' });
    }
    formats.set(key, f);
  }
  return f;
}

export const timeIn = (ms: number, zone: string): string => format(zone, { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' }).format(ms);
export const dateIn = (ms: number, zone: string): string => format(zone, { weekday: 'short', day: 'numeric', month: 'short' }).format(ms).replace(',', '');

/** A zone and how it stands to UTC then: "Europe/Paris, UTC+1". */
export function zoneText(ms: number, zone: string): string {
  const f = format(zone, { timeZoneName: 'shortOffset' });
  const off = (f.formatToParts(ms).find((p) => p.type === 'timeZoneName')?.value ?? '').replace('GMT', 'UTC');
  const name = f.resolvedOptions().timeZone;
  return !off || name === 'UTC' ? 'UTC' : `${name}, ${off}`;
}

export interface Reading {
  which: Which;
  name: string;
  time: string;
  date: string;
  zone: string;
}

/** All three, at `here` (this browser's clock, ms), the server's `offset` ahead of it and in `zone` ('': not told). */
export function readings(here: number, offset: number | null, zone: string): Reading[] {
  const there = here + (offset ?? 0);
  const at = (which: Which, ms: number, z: string, said?: string): Reading => ({ which, name: NAMES[which], time: timeIn(ms, z), date: dateIn(ms, z), zone: said ?? zoneText(ms, z) });
  return [at('utc', there, 'UTC', ''), at('server', there, zone || 'UTC', zone ? undefined : 'time zone not known: UTC'), at('browser', here, '')];
}

/** The browser's clock against the server's, where they're a second or more apart ("" else). */
export function apart(offset: number | null): string {
  if (offset === null || Math.abs(offset) < 1000) return '';
  const s = Math.abs(offset) / 1000;
  const by = s < 100 ? `${s.toFixed(1)} s` : s < 5400 ? `${Math.round(s / 60)} min` : `${Math.round(s / 3600)} h`;
  return `This browser’s clock is ${by} ${offset > 0 ? 'behind' : 'ahead of'} the server’s`;
}

/** Until a second next turns on either clock, ms. */
export const toNext = (here: number, offset: number | null): number => {
  const left = (ms: number) => 1000 - (((ms % 1000) + 1000) % 1000);
  return Math.ceil(Math.min(left(here), left(here + (offset ?? 0)))) + 2;
};

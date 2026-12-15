// The run's memory: who I called first (a CQ answered, a caller queued), who I gave up on and how often, what was
// logged, and every over sent to each station. Kept per band in localStorage, so loading the page again forgets
// nothing (a station given up on isn't called again a minute later because the page was reloaded).
//
// The run's states (FtQso drives them, the WSJT-X sequencer does each QSO's steps):
//   Off       Enable Tx off: nothing sent. Only the operator, the watchdog or "then stop" put it here.
//   CQ        my CQ each slot of mine.
//   QSO(x)    working station x.
// Each period of the other cycle heard:
//   CQ:      a station calling me → QSO(it) (the strongest: CQ: Max dB); else one who called me while I was busy
//            (the last 2 minutes, its latest message still to me) → QSO(it); else the best CQ heard → QSO(it); else
//            CQ, and 2 of them unanswered in a row: the Tx moved to the quietest spot.
//   QSO(x):  x's next message → the next step (logged at its RR73/73, then CQ's rules); x answering someone else →
//            x dropped, CQ's rules at once; x quiet before its roger and another calling me → QSO(that one).
// Each slot of mine in QSO(x): the same message to x already sent `maxCalls` times in a row, or HARD_CAP overs to x
// in WINDOW_MS whatever they said → x given up on, CQ.
// Never:
//   - my own call answered;
//   - a station I gave up on, or worked on this band and mode, called first by me (queue, CQ answered) within the
//     wait; a station given up on twice in it answered even when it calls me;
//   - more than HARD_CAP overs to one station in WINDOW_MS;
//   - Enable Tx switched off by the run.

/** Overs to one station, whatever they said, in WINDOW_MS: then it's given up on. A whole QSO is 4 of mine (call or
 *  report, roger, RR73, 73), with room for repeats. */
export const HARD_CAP = 8;
export const WINDOW_MS = 10 * 60_000;
/** Given up on this many times within the wait: not answered even when it calls me. */
export const GIVE_UPS = 2;

interface Stored {
  /** "band call" → when I last called it first. */
  tried: Record<string, number>;
  /** "band call" → my give-ups on it lately (their times). */
  gaveUp: Record<string, number[]>;
  /** "band call mode" → when logged. */
  logged: Record<string, number>;
  /** "band call" → my overs to it lately (their slots). */
  overs: Record<string, number[]>;
}

const empty = (): Stored => ({ tried: {}, gaveUp: {}, logged: {}, overs: {} });

export class RunMemory {
  private m: Stored;

  constructor(
    private readonly key: string,
    private readonly now: () => number,
    private readonly store: Pick<Storage, 'getItem' | 'setItem'> | null = typeof localStorage === 'undefined' ? null : localStorage,
  ) {
    let m = empty();
    try {
      const o = JSON.parse(this.store?.getItem(key) ?? 'null') as Partial<Stored> | null;
      if (o && typeof o === 'object') m = { ...m, ...o };
    } catch {
      // (unreadable: forgotten)
    }
    this.m = m;
    this.prune();
  }

  /** I called `call` first (a CQ answered, a caller queued). */
  initiated(band: string, call: string): void {
    this.m.tried[`${band} ${call}`] = this.now();
    this.save();
  }

  /** I gave up on `call`. */
  gaveUpOn(band: string, call: string): void {
    const k = `${band} ${call}`;
    (this.m.gaveUp[k] ??= []).push(this.now());
    this.m.tried[k] = this.now();
    this.save();
  }

  /** A QSO with `call` logged; false: it was already, lately (the same QSO's last message again). */
  logged(band: string, call: string, mode: string): boolean {
    const k = `${band} ${call} ${mode}`;
    const t = this.m.logged[k];
    if (t !== undefined && this.now() - t < WINDOW_MS) return false;
    this.m.logged[k] = this.now();
    this.m.tried[`${band} ${call}`] = this.now();
    this.save();
    return true;
  }

  /** An over to `call` went out in slot `slotMs`. */
  over(band: string, call: string, slotMs: number): void {
    const a = (this.m.overs[`${band} ${call}`] ??= []);
    if (!a.includes(slotMs)) a.push(slotMs);
    this.save();
  }

  /** My overs to `call` in the last WINDOW_MS. */
  oversTo(band: string, call: string): number {
    const t = this.now() - WINDOW_MS;
    return (this.m.overs[`${band} ${call}`] ?? []).filter((s) => s > t).length;
  }

  /** Whether I may call `call` first: not called first, given up on or worked by me within `waitMs`. */
  mayCall(band: string, call: string, waitMs: number): boolean {
    const t = this.m.tried[`${band} ${call}`];
    return t === undefined || this.now() - t >= waitMs;
  }

  /** Whether `call` is given up on GIVE_UPS times within `waitMs` (not answered even when it calls me). */
  blocked(band: string, call: string, waitMs: number): boolean {
    const t = this.now() - waitMs;
    return (this.m.gaveUp[`${band} ${call}`] ?? []).filter((x) => x > t).length >= GIVE_UPS;
  }

  /** Forget everything (tests, the operator). */
  clear(): void {
    this.m = empty();
    this.save();
  }

  private prune(): void {
    const t = this.now() - 60 * 60_000;
    const keep = <T>(o: Record<string, T>, f: (v: T) => T | null) => {
      for (const k of Object.keys(o)) {
        const v = f(o[k]!);
        if (v === null) delete o[k];
        else o[k] = v;
      }
    };
    keep(this.m.tried, (v) => (v > t ? v : null));
    keep(this.m.logged, (v) => (v > t ? v : null));
    keep(this.m.gaveUp, (v) => (v.some((x) => x > t) ? v.filter((x) => x > t) : null));
    keep(this.m.overs, (v) => (v.some((x) => x > t) ? v.filter((x) => x > t) : null));
  }

  private save(): void {
    this.prune();
    try {
      this.store?.setItem(this.key, JSON.stringify(this.m));
    } catch {
      // (storage full or off: kept for this page only)
    }
  }
}

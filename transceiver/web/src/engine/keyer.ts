// The paddle keyer, in the browser: paddle presses in, key edges out, each stamped with the time it should happen on
// this page's clock. The server plays edges at their spacing (a fixed lead behind), so an element's length is exact
// whatever the network or the timers do: both of an element's edges are sent when it starts.
//
// Timing is PARIS (a dit is 1.2 / wpm s). Weight moves time from the gaps to the marks (50: a dit's mark equals its
// gap). Modes:
// - straight: either paddle (or the space bar) is the key itself.
// - iambic A: at the end of each element the paddles are read: both held, the element opposite the last; one, its
//   element; none, stop. Squeeze and let go during an element: it ends there.
// - iambic B: as A, and a press during an element is remembered (paddle memory), as is the opposite paddle held when
//   an element starts: squeeze and let go, and one opposite element follows.
// Auto space: a pause of more than a dit after an element is taken for the end of a character, and the next element
// waits for a full letter space (three dits).

export type KeyerMode = 'straight' | 'iambicA' | 'iambicB';
export type Paddle = 'dit' | 'dah';

export interface KeyerSettings {
  mode: KeyerMode;
  /** 25..75; 50 normal. */
  weight: number;
  /** The paddles swapped (dit on the right). */
  reverse: boolean;
  autoSpace: boolean;
  /** The Ctrl keys as paddles (what USB paddle adapters send; off: Ctrl stays the browser's). */
  ctrlPaddles: boolean;
}

export const DEFAULT_KEYER: KeyerSettings = { mode: 'iambicB', weight: 50, reverse: false, autoSpace: false, ctrlPaddles: false };

export function clampSettings(s: Partial<KeyerSettings> | null | undefined): KeyerSettings {
  const d = DEFAULT_KEYER;
  const mode: KeyerMode = s?.mode === 'straight' || s?.mode === 'iambicA' || s?.mode === 'iambicB' ? s.mode : d.mode;
  const w = Number(s?.weight);
  return {
    mode,
    weight: Number.isFinite(w) ? Math.min(75, Math.max(25, Math.round(w))) : d.weight,
    reverse: typeof s?.reverse === 'boolean' ? s.reverse : d.reverse,
    autoSpace: typeof s?.autoSpace === 'boolean' ? s.autoSpace : d.autoSpace,
    ctrlPaddles: typeof s?.ctrlPaddles === 'boolean' ? s.ctrlPaddles : d.ctrlPaddles,
  };
}

const KEY = 'hl2trx.keyer';
export function loadSettings(): KeyerSettings {
  try {
    return clampSettings(JSON.parse(localStorage.getItem(KEY) ?? 'null'));
  } catch {
    return { ...DEFAULT_KEYER };
  }
}
export function saveSettings(s: KeyerSettings): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (storage full or blocked: the settings last for the page) */
  }
}

/** A dit's mark and gap, and a dah's mark, ms. */
export function elementMs(wpm: number, weight: number): { dit: number; gap: number; dah: number; unit: number } {
  const unit = 1200 / Math.min(60, Math.max(5, wpm));
  const delta = (unit * (Math.min(75, Math.max(25, weight)) - 50)) / 50;
  return { dit: unit + delta, gap: unit - delta, dah: 3 * unit + delta, unit };
}

/** How late a timer may fire and the next element still start on time (well inside the server's 60 ms lead). */
const LATE_OK_MS = 20;

type Timers = {
  now: () => number;
  setTimeout: (f: () => void, ms: number) => unknown;
  clearTimeout: (h: unknown) => void;
};

export class Keyer {
  settings: KeyerSettings = { ...DEFAULT_KEYER };
  wpm = 20;
  private held = { dit: false, dah: false };
  private mem = { dit: false, dah: false };
  private last: Paddle | null = null;
  /** The element in progress ends (gap included) at this time; null: idle. */
  private busyUntil: number | null = null;
  /** When the keyer last went idle (the end of an element's gap). */
  private idleAt = -Infinity;
  private timer: unknown = null;
  private waiting = false;
  private straightDown = false;
  private t: Timers;

  constructor(
    private out: (down: boolean, atMs: number) => void,
    timers?: Partial<Timers>,
  ) {
    this.t = {
      now: timers?.now ?? (() => performance.now()),
      setTimeout: timers?.setTimeout ?? ((f, ms) => setTimeout(f, ms)),
      clearTimeout: timers?.clearTimeout ?? ((h) => clearTimeout(h as number)),
    };
  }

  /** A physical paddle (before reversal). */
  paddle(which: Paddle, down: boolean): void {
    const p: Paddle = this.settings.reverse ? (which === 'dit' ? 'dah' : 'dit') : which;
    if (this.held[p] === down) return;
    this.held[p] = down;
    if (this.settings.mode === 'straight') {
      const k = this.held.dit || this.held.dah;
      if (k !== this.straightDown) {
        this.straightDown = k;
        this.out(k, this.t.now());
      }
      return;
    }
    if (!down) return;
    if (this.waiting) {
      // A letter space being waited out: the press counts in either mode, however short.
      this.mem[p] = true;
      return;
    }
    if (this.busyUntil !== null) {
      // During an element: B remembers it; A reads the paddles at the end.
      if (this.settings.mode === 'iambicB') this.mem[p] = true;
      return;
    }
    const now = this.t.now();
    const { unit } = elementMs(this.wpm, this.settings.weight);
    const pause = now - this.idleAt;
    if (this.settings.autoSpace && pause > unit && pause < 2 * unit) {
      // A letter space: the gap already had one dit, two more.
      this.mem[p] = true;
      this.wait(this.idleAt + 2 * unit);
      return;
    }
    this.element(now);
  }

  /** Both paddles up and anything queued dropped (an element already sent still plays). */
  stop(): void {
    this.held = { dit: false, dah: false };
    this.mem = { dit: false, dah: false };
    if (this.timer !== null) this.t.clearTimeout(this.timer);
    this.timer = null;
    this.waiting = false;
    this.busyUntil = null;
    if (this.straightDown) {
      this.straightDown = false;
      this.out(false, this.t.now());
    }
  }

  /** Whether the keyer is sending (an element or its gap). */
  get busy(): boolean {
    return this.busyUntil !== null;
  }

  private wait(at: number): void {
    this.waiting = true;
    this.timer = this.t.setTimeout(
      () => {
        this.timer = null;
        this.waiting = false;
        this.element(Math.max(at, this.t.now()));
      },
      Math.max(0, at - this.t.now()),
    );
  }

  /** Decide and send the next element at `t0`, or go idle. */
  private element(t0: number): void {
    const dit = this.held.dit || this.mem.dit;
    const dah = this.held.dah || this.mem.dah;
    this.mem = { dit: false, dah: false };
    const next: Paddle | null = dit && dah ? (this.last === 'dit' ? 'dah' : 'dit') : dit ? 'dit' : dah ? 'dah' : null;
    if (next === null) {
      this.busyUntil = null;
      this.idleAt = t0;
      this.last = null;
      return;
    }
    const e = elementMs(this.wpm, this.settings.weight);
    const mark = next === 'dit' ? e.dit : e.dah;
    this.out(true, t0);
    this.out(false, t0 + mark);
    this.last = next;
    // Mode B: the opposite paddle held as the element starts is a squeeze, and counts if let go before the end.
    if (this.settings.mode === 'iambicB') {
      const opp: Paddle = next === 'dit' ? 'dah' : 'dit';
      if (this.held[opp]) this.mem[opp] = true;
    }
    const end = t0 + mark + e.gap;
    this.busyUntil = end;
    this.timer = this.t.setTimeout(
      () => {
        this.timer = null;
        // A timer a little late (as browsers' are) keeps the schedule: the edges carry their times and the server
        // plays them a lead behind. Much later (a tab in the background), the gap stretches instead.
        const now = this.t.now();
        this.element(now - end < LATE_OK_MS ? end : now);
      },
      Math.max(0, end - this.t.now()),
    );
  }
}

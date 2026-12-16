// A button's presses told apart: a tap does its action; held past HOLD_MS it does its second action instead (from
// that moment until it's let go); pressed twice within DOUBLE_MS, its double-press action. Without a second or a
// double action a press is passed on as it happens (down at once, up at once: PTT can't wait). With a double action
// a single tap waits DOUBLE_MS to be sure it isn't the first of two, so that is optional, per binding. Pure, with
// the clock passed in (the tests' seam).

export const HOLD_MS = 600;
export const DOUBLE_MS = 300;

export type Which = 'main' | 'second' | 'double';

export interface Clock {
  now(): number;
  setTimeout(f: () => void, ms: number): unknown;
  clearTimeout(h: unknown): void;
}

export const realClock: Clock = {
  now: () => performance.now(),
  setTimeout: (f, ms) => setTimeout(f, ms),
  clearTimeout: (h) => clearTimeout(h as ReturnType<typeof setTimeout>),
};

export class Presser {
  private timer: unknown = null;
  private wait: unknown = null;
  /** What the press now down is doing (null: deciding). */
  private doing: Which | null = null;
  private down_ = false;

  constructor(
    private o: { second: boolean; double: boolean },
    private emit: (w: Which, down: boolean) => void,
    private clock: Clock = realClock,
  ) {}

  /** The options changed (its binding was edited): anything in hand let go first. */
  set(o: { second: boolean; double: boolean }): void {
    if (o.second !== this.o.second || o.double !== this.o.double) this.cancel();
    this.o = o;
  }

  down(): void {
    if (this.down_) return;
    this.down_ = true;
    if (!this.o.second && !this.o.double) {
      this.doing = 'main';
      this.emit('main', true);
      return;
    }
    if (this.wait !== null) {
      // (the second press within the window: the double)
      this.clock.clearTimeout(this.wait);
      this.wait = null;
      this.doing = 'double';
      this.emit('double', true);
      return;
    }
    this.doing = null;
    if (this.o.second)
      this.timer = this.clock.setTimeout(() => {
        this.timer = null;
        if (!this.down_ || this.doing) return;
        this.doing = 'second';
        this.emit('second', true);
      }, HOLD_MS);
  }

  up(): void {
    if (!this.down_) return;
    this.down_ = false;
    if (this.timer !== null) {
      this.clock.clearTimeout(this.timer);
      this.timer = null;
    }
    const was = this.doing;
    this.doing = null;
    if (was) {
      this.emit(was, false);
      return;
    }
    // A tap: at once, or once it's clear no second press follows.
    if (!this.o.double) {
      this.emit('main', true);
      this.emit('main', false);
      return;
    }
    this.wait = this.clock.setTimeout(() => {
      this.wait = null;
      this.emit('main', true);
      this.emit('main', false);
    }, DOUBLE_MS);
  }

  /** Let go (the device went, the page hid): whatever is down goes up; a waiting tap is dropped. */
  cancel(): void {
    if (this.timer !== null) this.clock.clearTimeout(this.timer);
    if (this.wait !== null) this.clock.clearTimeout(this.wait);
    this.timer = this.wait = null;
    const was = this.doing;
    this.doing = null;
    this.down_ = false;
    if (was) this.emit(was, false);
  }

  get held(): boolean {
    return this.down_;
  }
}

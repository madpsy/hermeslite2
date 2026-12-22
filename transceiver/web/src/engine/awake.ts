// The screen kept on while something is decoding: a phone that goes to sleep stops the page, its decoders and its
// transmitting with it. The browser lets go of the lock whenever the page is hidden, so it's asked for again each time
// it's back. (Only on a page that came over https; where there's none to be had, the screen sleeps as it's set to.)

interface Lock {
  release(): Promise<void>;
  addEventListener(type: 'release', f: () => void): void;
}
export interface Env {
  request: () => Promise<Lock>;
  visible: () => boolean;
}

export class Awake {
  private want = false;
  private lock: Lock | null = null;
  private asking = false;
  constructor(private env: Env) {}

  set(on: boolean): void {
    this.want = on;
    this.look();
  }

  get held(): boolean {
    return this.lock !== null;
  }

  /** Asked for, or let go of, as things are now (called again when the page comes back into view). */
  look(): void {
    if (!this.want) {
      const l = this.lock;
      this.lock = null;
      void l?.release().catch(() => {});
      return;
    }
    if (this.lock || this.asking || !this.env.visible()) return;
    this.asking = true;
    this.env
      .request()
      .then(
        (l) => {
          this.lock = l;
          l.addEventListener('release', () => {
            if (this.lock === l) this.lock = null;
          });
        },
        () => {},
      )
      .finally(() => {
        this.asking = false;
        if (!this.want) this.look();
      });
  }
}

type Nav = Navigator & { wakeLock?: { request(kind: 'screen'): Promise<Lock> } };

/** This page's; null where the browser has no such thing. */
export function pageAwake(): Awake | null {
  const w = (navigator as Nav).wakeLock;
  return w ? new Awake({ request: () => w.request('screen'), visible: () => document.visibilityState === 'visible' }) : null;
}

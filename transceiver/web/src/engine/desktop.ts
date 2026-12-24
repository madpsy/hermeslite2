// The page in the desktop app (transceiver/desktop) rather than a browser: what the app adds, window.hl2trxDesktop.
//
// The app doesn't slow a covered window down, for which Chromium has to be told that the page is always visible. So
// whether the operator can see it comes from the app instead, and document.visibilityState is made to say so: all that
// goes by it (transmit is kept up only while the page is showing, what controllers hold is let go of when it isn't)
// goes on as in a browser. A window behind another counts as showing; a minimised one, or a locked screen, doesn't.
//
// And its push-to-talk key, which works while another program is in front: as a controller's PTT button here. While
// it's held the app says so again and again; no word of it for LOST_MS, and it's let go of.

export interface Bridge {
  showing(): boolean;
  onShowing(f: (v: boolean) => void): void;
  onPtt(f: (what: string) => void): void;
  ready(): void;
  turn(v: string): void;
  focus(): void;
}

/** The app's words come every 100 ms while the key is held. */
export const LOST_MS = 500;

export const bridge = (w: unknown = typeof window === 'undefined' ? undefined : window): Bridge | null => (w as { hl2trxDesktop?: Bridge } | undefined)?.hl2trxDesktop ?? null;

/** The page's visibility from the app, from here on. For each of our windows, before anything asks. */
export function follow(b: Bridge | null = bridge(), doc: Document = document): void {
  if (!b) return;
  // (Chromium's own word still counts, where it says hidden)
  const real = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(doc), 'visibilityState')?.get;
  let showing = b.showing();
  const state = (): DocumentVisibilityState => (showing && (real ? real.call(doc) : 'visible') !== 'hidden' ? 'visible' : 'hidden');
  Object.defineProperty(doc, 'visibilityState', { configurable: true, get: state });
  Object.defineProperty(doc, 'hidden', { configurable: true, get: () => state() === 'hidden' });
  b.onShowing((v) => {
    if (v === showing) return;
    showing = v;
    doc.dispatchEvent(new Event('visibilitychange'));
  });
  b.ready();
}

/** What the app is told of SO2R, for its key to go to the window whose radio may transmit. */
export const turn = (s: { enabled: boolean; me: number; txFocus: number } | null | undefined): string => (!s?.enabled || (s.me !== 1 && s.me !== 2) ? '' : s.txFocus === s.me ? 'mine' : 'other');

/** The app's push-to-talk key: `press(toggle)` it, `release()` all it holds; while `may()` (the page is showing). */
export function key(b: Bridge | null, k: { press: (toggle: boolean) => void; release: () => void; may: () => boolean }, timer: Pick<typeof globalThis, 'setTimeout' | 'clearTimeout'> = globalThis): void {
  if (!b) return;
  let lost: ReturnType<typeof setTimeout> | null = null;
  const up = () => {
    if (lost !== null) timer.clearTimeout(lost);
    lost = null;
    k.release();
  };
  b.onPtt((what) => {
    if (what === 'toggle') {
      if (k.may()) k.press(true);
      return;
    }
    if (what !== 'down' || !k.may()) return up();
    if (lost === null) k.press(false);
    else timer.clearTimeout(lost);
    lost = timer.setTimeout(up, LOST_MS);
  });
}

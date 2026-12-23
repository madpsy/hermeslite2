// Which widget the pointer is holding open, and when it opens and closes. (One clicked open is the layout's:
// engine/dock.ts; this is forgotten once the pointer has gone.)

/** The pointer rests this long on an icon before its panel opens (crossing the rail does nothing). */
export const OPEN_MS = 260;
/** How long after the pointer has left it closes. */
export const CLOSE_MS = 320;
/** From one icon to the next with a panel open already: keeping up with the hand, but the way from an icon into its
 * panel may clip the next icon's corner. */
export const SWITCH_MS = 110;
/** It opened away from its icon (its place there taken): time to see where, and get there. */
export const FAR_MS = 650;
/** The pointer left the page (the rail is at its edge; a list's menu is a window of its own). */
export const AWAY_MS = 1200;

export interface Timers {
  set: (f: () => void, ms: number) => unknown;
  clear: (t: never) => void;
}

export function createPeek(t: Timers = { set: (f, ms) => setTimeout(f, ms), clear: (x) => clearTimeout(x) }) {
  let id: string | null = null;
  let timer: unknown = null;
  /** Clicked shut with the pointer still on its icon: not to open again until it has left. */
  let muted: string | null = null;
  let busy: () => boolean = () => false;
  let closeMs = CLOSE_MS;
  const subs = new Set<() => void>();
  const cancel = () => {
    if (timer !== null) t.clear(timer as never);
    timer = null;
  };
  const after = (ms: number, f: () => void) => {
    cancel();
    timer = t.set(() => {
      timer = null;
      f();
    }, ms);
  };
  const change = (next: string | null) => {
    if (next === id) return;
    id = next;
    subs.forEach((f) => f());
  };
  // (asks first, and again: a slider dragged past its edge, or a field being typed in, isn't finished with)
  const closeAfter = (ms: number) => after(ms, () => (busy() ? closeAfter(closeMs) : change(null)));
  return {
    get: () => id,
    subscribe(f: () => void) {
      subs.add(f);
      return () => void subs.delete(f);
    },
    /** What isn't finished with. */
    setBusy: (f: (() => boolean) | null) => void (busy = f ?? (() => false)),
    setFar: (far: boolean) => void (closeMs = far ? FAR_MS : CLOSE_MS),
    /** The pointer has come onto an icon. */
    enter(next: string) {
      if (next === muted) return;
      muted = null;
      cancel();
      if (next === id) return;
      after(id === null ? OPEN_MS : SWITCH_MS, () => {
        if (id === null || !busy()) change(next);
      });
    },
    /** It's in the panel. */
    hold: cancel,
    /** It has left the icon or the panel (`away`: the page). */
    leave(away = false) {
      muted = null;
      cancel();
      if (id !== null) closeAfter(away ? AWAY_MS : closeMs);
    },
    /** Moving elsewhere, perhaps without having left (a dialog closed under it): one already closing is let. */
    stray() {
      if (id !== null && timer === null) closeAfter(closeMs);
    },
    /** On its way to the panel: not closed while it keeps coming. */
    coming() {
      if (id !== null) closeAfter(closeMs);
    },
    /** Open at once (let go of with the pointer in it). */
    show(next: string) {
      cancel();
      muted = null;
      change(next);
    },
    /** Shut at once; `mute`: that one not to open until the pointer has left its icon. */
    drop(mute: string | null = null) {
      cancel();
      muted = mute;
      change(null);
    },
  };
}

export const peek = createPeek();

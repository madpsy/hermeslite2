// Receivers in windows of their own: a pane (its spectrum and waterfall), bound to one receiver, with a compact bar of
// that receiver's controls. The window loads the page itself (?popout=<pane key>), which starts nothing of its own:
// it asks the main window (its opener) to draw the pane into it, as a React portal. So it shares everything the main
// window has (its connection, its store, every receiver's audio through rxtap) and nothing is passed between
// windows. Its keys are handed to the main window's handlers (Space is the PTT there too).
//
// Decoders' windows (ui/decwin.ts) are made the same way, by the same window core (openWindow), with ids
// "d<receiver id>".
//
// Closing it docks the pane back. Which panes are out, and where their windows were, is kept in the layout: a
// restore opens them again, unless the browser won't open a window without a click (the usual case), when they stay
// in the main window, each with its pop-out button.

import { notify, useStore } from '../store';
import * as panes from '../engine/panes';
import * as K from '../engine/keys';

interface Pop {
  win: Window;
  timer: number;
  /** Where the window was last seen (to keep it when it moves or resizes). */
  at: string;
  /** Its element to draw into (null: none now, while it loads or reloads). */
  onEl: (el: HTMLElement | null) => void;
  onMoved: (g: panes.WinGeom) => void;
  /** It closed (not by the main window going). */
  onClosed: () => void;
}

/** Every window open now, by id: a pane's key ("3"), or a decoder's ("d<receiver id>"). */
const open = new Map<string, Pop>();
/** The main window is going (a reload, or closed): its windows close with it, but stay "out" for the restore. */
let unloading = false;

/** What a window's frame adds to the page in it (the title bar, a popup's address bar; the borders), px. */
export const FRAME = { w: 16, h: 80 };

export interface Screen {
  availLeft: number;
  availTop: number;
  availWidth: number;
  availHeight: number;
}

/** A window's page size and place, fitted to the screen (its frame included): no bigger than the screen, moved in
 * where it would run off. A place on another screen (a second monitor) is kept as it was. */
export function fitToScreen(g: { x: number; y: number; w: number; h: number }, scr: Screen): { x: number; y: number; w: number; h: number } {
  const { availLeft: l, availTop: t, availWidth: sw, availHeight: sh } = scr;
  if (!(sw > 0 && sh > 0)) return g;
  const onIt = g.x + g.w / 2 >= l && g.x + g.w / 2 < l + sw && g.y + g.h / 2 >= t && g.y + g.h / 2 < t + sh;
  if (!onIt && (g.x < l || g.x >= l + sw || g.y < t || g.y >= t + sh)) return g;
  const w = Math.max(200, Math.min(g.w, sw - FRAME.w));
  const h = Math.max(150, Math.min(g.h, sh - FRAME.h));
  const x = Math.max(l, Math.min(g.x, l + sw - w - FRAME.w));
  const y = Math.max(t, Math.min(g.y, t + sh - h - FRAME.h));
  return { x: Math.round(x), y: Math.round(y), w: Math.round(w), h: Math.round(h) };
}

/** The screen the main window is on. */
export function screenNow(): Screen {
  const s = window.screen as Partial<Screen> & { width?: number; height?: number };
  return { availLeft: s?.availLeft ?? 0, availTop: s?.availTop ?? 0, availWidth: s?.availWidth ?? s?.width ?? 0, availHeight: s?.availHeight ?? s?.height ?? 0 };
}

/** A window of ours: `?popout=<id>`, at `g` (or near the main window, w × h), fitted to the screen. Null when the
 * browser refused it. */
export function openWindow(id: string, g: panes.WinGeom | undefined, size: { w: number; h: number }, hooks: Omit<Pop, 'win' | 'timer' | 'at'>): Window | null {
  const have = open.get(id);
  if (have && !have.win.closed) {
    have.win.focus();
    return have.win;
  }
  const { x, y, w, h } = fitToScreen({ x: g?.x ?? window.screenX + 80, y: g?.y ?? window.screenY + 80, w: g?.w ?? size.w, h: g?.h ?? size.h }, screenNow());
  const win = window.open(`${location.pathname}?popout=${id}`, `hl2trx-${id}`, `popup=yes,width=${w},height=${h},left=${x},top=${y}`);
  if (!win) return null;
  open.set(id, { win, at: '', timer: window.setInterval(() => watch(id), 1000), ...hooks });
  return win;
}

/** Closes a window of ours (its hooks aren't told). */
export function closeWindow(id: string): void {
  const p = open.get(id);
  open.delete(id);
  if (!p) return;
  window.clearInterval(p.timer);
  if (!p.win.closed) p.win.close();
}

export function isOpen(id: string): boolean {
  const p = open.get(id);
  return !!p && !p.win.closed;
}

/** Brings a window of ours forward; false if it isn't open. */
export function focusWindow(id: string): boolean {
  const p = open.get(id);
  if (!p || p.win.closed) return false;
  p.win.focus();
  return true;
}

function setLayout(f: (l: panes.Layout) => panes.Layout): void {
  const l = f(useStore.getState().layout);
  panes.saveLayout(l);
  useStore.getState().set({ layout: l });
}

function setPop(key: number, p: { el: HTMLElement | null; rx: number | null } | null): void {
  const pops = { ...useStore.getState().pops };
  if (p) pops[key] = p;
  else delete pops[key];
  useStore.getState().set({ pops });
}

/** The receiver a pane's window is for, if it's out. */
export function receiverOf(key: number): number | null {
  return useStore.getState().pops[key]?.rx ?? null;
}

export function bind(key: number, rx: number | null): void {
  const p = useStore.getState().pops[key];
  if (p && p.rx !== rx) setPop(key, { ...p, rx });
}

/** Whether pop-out windows can be used here (a desktop browser). */
export function available(): boolean {
  return typeof window !== 'undefined' && !matchMedia('(max-width: 720px)').matches; // (App's PHONE: no windows)
}

/** A pane into its own window, for receiver `rx`. False when the browser refused the window (no click behind it,
 * or pop-ups blocked). */
export function popOut(key: number, rx: number | null): boolean {
  const st = useStore.getState();
  const spec = st.layout.panes.find((p) => p.key === key);
  if (!spec) return false;
  const have = open.get(String(key));
  if (have && !have.win.closed) {
    have.win.focus();
    return true;
  }
  const win = openWindow(String(key), spec.win, { w: 760, h: 440 }, {
    onEl: (el) => setPop(key, { el, rx: useStore.getState().pops[key]?.rx ?? null }),
    onMoved: (g) => setLayout((l) => panes.setOut(l, key, true, g)),
    onClosed: () => dock(key),
  });
  if (!win) return false;
  setPop(key, { el: null, rx });
  setLayout((l) => panes.setOut(l, key, true));
  return true;
}

/** Back into the main window (its window closes). */
export function dock(key: number): void {
  closeWindow(String(key));
  setPop(key, null);
  setLayout((l) => panes.setOut(l, key, false));
}

/** Its window closed (or lost); else where it is now, if it moved. */
function watch(id: string): void {
  const p = open.get(id);
  if (!p) return;
  if (p.win.closed) {
    if (!unloading) {
      closeWindow(id);
      p.onClosed();
    }
    return;
  }
  let at = '';
  try {
    at = `${p.win.screenX},${p.win.screenY},${p.win.innerWidth},${p.win.innerHeight}`;
  } catch {
    return;
  }
  if (at === p.at) return;
  p.at = at;
  const [x, y, w, h] = at.split(',').map(Number) as [number, number, number, number];
  const g = panes.cleanWin({ x, y, w, h });
  if (g) p.onMoved(g);
}

/** The window asks to be drawn into (when it has loaded, and again after a reload of it). */
function attach(id: string, win: Window): boolean {
  const p = open.get(String(id));
  if (!p || p.win !== win || unloading) return false;
  const el = win.document.getElementById('popout');
  if (!el) return false;
  // Its keys to the main window's handlers (the shortcuts; Space for the PTT), except while typing in it.
  const fwd = (e: KeyboardEvent) => {
    if (K.typingIn(e.target)) return;
    const c = new KeyboardEvent(e.type, {
      key: e.key,
      code: e.code,
      repeat: e.repeat,
      ctrlKey: e.ctrlKey,
      shiftKey: e.shiftKey,
      altKey: e.altKey,
      metaKey: e.metaKey,
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(c);
    if (c.defaultPrevented) e.preventDefault();
  };
  win.addEventListener('keydown', fwd);
  win.addEventListener('keyup', fwd);
  // (leaving it lets go of the PTT, as leaving the main window does)
  win.addEventListener('blur', () => window.dispatchEvent(new Event('blur')));
  // A reload of it: drawn again when it asks; closed: its owner told (by watch).
  win.addEventListener('pagehide', () => {
    if (open.get(String(id))?.win === win) p.onEl(null);
  });
  p.onEl(el);
  return true;
}

/** The main window's part: answer its windows, close them when it goes, and open the ones a restore left out. */
export function start(): () => void {
  unloading = false;
  (window as unknown as { hl2trxPopout?: typeof attach }).hl2trxPopout = attach;
  const going = () => {
    unloading = true;
    for (const p of open.values()) if (!p.win.closed) p.win.close();
  };
  window.addEventListener('pagehide', going);
  // The restore: each pane that was out, in its window again if the browser lets it open one now.
  const out = useStore.getState().layout.panes.filter((p) => p.out);
  let refused = 0;
  for (const p of out) {
    if (!available() || !popOut(p.key, null)) {
      refused++;
      setLayout((l) => panes.setOut(l, p.key, false));
    }
  }
  if (refused)
    notify(
      `${refused === 1 ? 'A receiver window is' : `${refused} receiver windows are`} back in the main window: the browser opens windows only on a click (↗ on a pane pops it out again; allowing pop-ups for this page reopens them by themselves)`,
    );
  return () => {
    window.removeEventListener('pagehide', going);
    going();
    for (const p of open.values()) window.clearInterval(p.timer);
    open.clear();
    delete (window as unknown as { hl2trxPopout?: unknown }).hl2trxPopout;
  };
}

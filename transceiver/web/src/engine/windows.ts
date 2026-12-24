// Windows of our own: everything the page can show in a window besides the main one (a pane, a panel, a decoder, the
// lookup, the log, the maps) is opened, drawn, followed and closed through here.
//
// The window loads the page itself (?popout=<id>), which starts nothing of its own: it asks the main window (its
// opener) to draw into it (attach), as a React portal (ui/InWindow.tsx). So it shares everything the main window has
// (its connection, its store, every receiver's audio) and nothing is passed between windows. Its keys are handed to
// the main window's handlers (Space is the PTT there too).
//
// What owns a window says how big it starts, where it was last, and what to do when it moves and closes; the ids:
// a pane's key ("3"), "p-<panel>", "d<receiver id>" (a decoder), "s<receiver id>" (a transcription), "qrz", "log",
// "ftqsos", "wsprmap".
//
// On a phone there are no windows (its browser blocks them, or makes each a tab that hides the page): each is a screen
// over the page instead (`screens`, drawn by ui/PhoneScreens.tsx), one on another, closed with its ✕ or the phone's Back.
//
// It also answers for all of them whether the operator can see any (alive): transmit is kept up only while one is
// showing and drawing, whichever it is.

import { PHONE } from './phone';
import { create } from 'zustand';
import * as K from './keys';
import { cleanWin, type WinGeom } from './panes';
import { dress } from './theme';

export interface WinDef {
  /** Its page's size when it has no place kept, and where on the screen it goes then (else near the main window's
   * corner, each a step from the last). */
  size: { w: number; h: number };
  near?: { x: number; y: number };
  /** Where it was last. */
  at?: WinGeom | null;
  /** It moved or was resized: to keep. */
  onMoved?: (g: WinGeom) => void;
  /** It was closed (by the operator, or lost; not by close(), nor by the main window going). */
  onClosed?: () => void;
  /** Its page went, however it did (closed, docked, reloaded): at once, before onClosed. */
  onGone?: () => void;
}

/** A window shown inside the main page, where the browser won't open one (pop-ups blocked): its page in a frame. */
export interface InPage {
  win: Window;
  /** Takes it away (its page goes with it: `win.closed`). */
  remove: () => void;
  /** Brings it to the front. */
  raise: () => void;
}

/** Makes one (`inPageFrame`; replaceable for tests): null where it can't. */
let makeInPage: (id: string, url: string, g: { w: number; h: number }) => InPage | null = (id, url, g) => inPageFrame(id, url, g);
export function setInPage(f: typeof makeInPage): void {
  makeInPage = f;
}

interface Win {
  win: Window;
  /** Shown inside the main page (pop-ups blocked), not a window of its own. */
  frame?: InPage;
  timer: number;
  /** Where the window was last seen (to keep it when it moves or resizes). */
  at: string;
  /** Its page went, and what was held in it was let go of (until it loads again). */
  gone: boolean;
  def: WinDef;
}

/** Each window open now: the element to draw into (null while it loads or reloads); none: not open. */
export const useWindows = create<{ els: Record<string, HTMLElement | null>; /** A phone's: open ones, the front one last. */ screens: string[] }>(() => ({ els: {}, screens: [] }));

const open_ = new Map<string, Win>();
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

/** Whether windows of our own can be used here (a desktop browser): for a pane or a panel, which has its place in the
 * page as well. (What's only ever in a window opens on a phone too, as a screen over the page.) */
export function available(): boolean {
  return typeof window !== 'undefined' && !(typeof matchMedia === 'function' && matchMedia(PHONE).matches); // (a phone: no windows)
}

/** A phone's: `id` as a screen over the page. */
function screenOf(id: string): InPage {
  const put = (f: (s: string[]) => string[]) => useWindows.setState((s) => ({ screens: f(s.screens.filter((x) => x !== id)) }));
  put((s) => [...s, id]);
  return { win: window, remove: () => put((s) => s), raise: () => put((s) => [...s, id]) };
}

/** Where a screen is drawn (its place in the page is there, or gone). */
export function screenAt(id: string, el: HTMLElement | null): void {
  if (open_.has(id) && useWindows.getState().els[id] !== el) setEl(id, el);
}

/** Whether the operator is in this window now (a phone's screen: it's the one shown). */
export function inFront(id: string): boolean {
  const { els, screens } = useWindows.getState();
  const doc = els[id]?.ownerDocument;
  return !!doc?.hasFocus() && (doc !== document || screens.at(-1) === id);
}

/** The operator puts a screen away: as closing a window does. */
export function dismiss(id: string): void {
  const p = open_.get(id);
  if (!p) return;
  close(id);
  p.def.onClosed?.();
}

/** A window's title: nothing for a page drawn in the main window itself (a phone's screens), whose title is its own. */
export function entitle(doc: Document | null | undefined, title: string): void {
  if (!doc || doc === document) return;
  doc.title = title;
  // (shown inside the page: on its bar too)
  const name = doc.defaultView?.frameElement?.previousElementSibling?.querySelector('span');
  if (name) name.textContent = title;
}

function setEl(id: string, el: HTMLElement | null | undefined): void {
  const els = { ...useWindows.getState().els };
  if (el === undefined) delete els[id];
  else els[id] = el;
  useWindows.setState({ els });
}

/** Open (its window may still be loading). */
export const isOpen = (id: string): boolean => useWindows.getState().els[id] !== undefined;

/** Opens a window of ours, or brings it forward. False when the browser refused it (no click behind it, or pop-ups
 * blocked for the page). */
export function open(id: string, def: WinDef): boolean {
  if (focus(id)) return true;
  if (open_.has(id)) close(id); // (closed, not noticed yet)
  if (!available()) {
    open_.set(id, { win: window, frame: screenOf(id), at: '', gone: false, timer: 0, def });
    setEl(id, null);
    return true;
  }
  const g = def.at;
  const step = 80 + 28 * (open_.size % 8);
  const { x, y, w, h } = fitToScreen({ x: g?.x ?? def.near?.x ?? window.screenX + step, y: g?.y ?? def.near?.y ?? window.screenY + step, w: g?.w ?? def.size.w, h: g?.h ?? def.size.h }, screenNow());
  const url = `${location.pathname}?popout=${id}`;
  // (asked from a click in another of our windows, a decoder's: the browser lets only the window clicked open one,
  // so that one opens it; the main window draws into it all the same)
  const popup = clickedIn().open(url, `hl2trx-${id}`, `popup=yes,width=${w},height=${h},left=${x},top=${y}`);
  // (pop-ups blocked: inside the page instead, so it opens all the same)
  const frame = popup ? undefined : (makeInPage(id, url, { w, h }) ?? undefined);
  const win = popup ?? frame?.win;
  if (!win) return false;
  open_.set(id, { win, frame, at: '', gone: false, timer: window.setInterval(() => watch(id), 1000), def });
  setEl(id, null);
  return true;
}

/** The window the operator has just clicked or typed in (the browser's user activation): the main one, or one of
 * ours; the main one when none says. */
export function clickedIn(): Window {
  const active = (w: Window) => {
    try {
      return (w.navigator as Navigator & { userActivation?: { isActive: boolean } }).userActivation?.isActive === true;
    } catch {
      return false;
    }
  };
  if (active(window)) return window;
  for (const p of open_.values()) if (!p.frame && !p.win.closed && active(p.win)) return p.win;
  return window;
}

/** Closes a window of ours (onClosed isn't called: whoever closes it knows). */
export function close(id: string): void {
  const p = open_.get(id);
  if (p) {
    open_.delete(id);
    window.clearInterval(p.timer);
    letGo(p);
    if (p.frame) p.frame.remove();
    else if (!p.win.closed) p.win.close();
  }
  if (isOpen(id)) setEl(id, undefined);
}

/** Brings a window of ours forward; false if it isn't open. */
export function focus(id: string): boolean {
  const p = open_.get(id);
  if (!p || p.win.closed) return false;
  if (p.frame) p.frame.raise();
  else bringForward(p.win);
  return true;
}

type Focuser = Window & { hl2trxFocus?: (w: Window) => void };

/** A window of ours to the front. The browser lets a window raise another only if it opened it (or was just clicked),
 * judged by whose code asks: so its opener's own helper asks (the main window's, or a decoder window's for a window
 * opened from a click there); its opener gone, the window clicked asks. */
function bringForward(w: Window): void {
  const helper = (x: Window | null | undefined) => {
    try {
      return x && !x.closed ? (x as Focuser).hl2trxFocus : undefined;
    } catch {
      return undefined;
    }
  };
  let opener: Window | null = null;
  try {
    opener = w.opener as Window | null;
  } catch {
    /* (gone) */
  }
  const f = helper(opener) ?? helper(clickedIn());
  if (f) f(w);
  else w.focus();
}

/** This window's helper for that (in its own code: the browser goes by whose code asks). */
export function offerFocus(w: Window): void {
  (w as Focuser).hl2trxFocus = (x: Window) => x.focus();
}

/** A window's page going takes what was held in it along (a key or a button whose release will never come): let go
 * of, as leaving the main window does. */
function letGo(p: Win): void {
  if (p.gone) return;
  p.gone = true;
  window.dispatchEvent(new Event('blur'));
  p.def.onGone?.();
}

/** Closed (or lost): its owner told; else where it is now, if it moved. */
function watch(id: string): void {
  const p = open_.get(id);
  if (!p) return;
  if (p.win.closed) {
    if (!unloading) {
      close(id);
      p.def.onClosed?.();
    }
    return;
  }
  // (inside the page: no place on the screen to keep)
  if (p.frame) return;
  let at = '';
  try {
    at = `${p.win.screenX},${p.win.screenY},${p.win.innerWidth},${p.win.innerHeight}`;
  } catch {
    return;
  }
  if (at === p.at) return;
  p.at = at;
  const [x, y, w, h] = at.split(',').map(Number) as [number, number, number, number];
  const g = cleanWin({ x, y, w, h });
  if (g) p.def.onMoved?.(g);
}

/** When any of our windows last drew a frame. */
let lastFrame = -Infinity;

/** A window's frames, for as long as it's there. */
function beat(win: Window): () => void {
  let raf = 0;
  const f = () => {
    lastFrame = performance.now();
    raf = win.requestAnimationFrame(f);
  };
  raf = win.requestAnimationFrame(f);
  return () => win.cancelAnimationFrame(raf);
}

/** The main window or one of ours is showing (not minimised, covered or in a tab behind). */
export function showing(): boolean {
  if (document.visibilityState === 'visible') return true;
  for (const p of open_.values()) {
    try {
      if (!p.win.closed && p.win.document.visibilityState === 'visible') return true;
    } catch {
      /* (gone between the two) */
    }
  }
  return false;
}

/** The operator can see the page, and it's really running: one of its windows is showing, and drew a frame in the
 * last half second. Transmit is kept up only while this holds. */
export const alive = (): boolean => showing() && performance.now() - lastFrame < 500;

const operatorFns = new Set<() => void>();
const operated = () => operatorFns.forEach((f) => f());
let mainHooked = false;
/** Told of each click and key press in any of the page's windows, the main one or a popout (the operator is there:
 *  the FT Tx watchdog). Gives a function that stops it. */
export function onOperator(f: () => void): () => void {
  if (!mainHooked && typeof document !== 'undefined') {
    mainHooked = true;
    document.addEventListener('pointerdown', operated, true);
    document.addEventListener('keydown', operated, true);
  }
  operatorFns.add(f);
  return () => void operatorFns.delete(f);
}

/** The page of each of our windows, the main one's first. */
export function documents(): Document[] {
  const out = [document];
  for (const p of open_.values()) {
    try {
      if (!p.win.closed && p.win.document && p.win !== window) out.push(p.win.document);
    } catch {
      /* (gone between the two) */
    }
  }
  return out;
}

/** The window asks to be drawn into (when it has loaded, and again after a reload of it). */
function attach(id: string, win: Window): boolean {
  const p = open_.get(id);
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
  // (the operator's there: clicks and keys in it count, as in the main window)
  win.document.addEventListener('pointerdown', operated, true);
  win.document.addEventListener('keydown', operated, true);
  // (leaving it lets go of the PTT, as leaving the main window does)
  win.addEventListener('blur', () => window.dispatchEvent(new Event('blur')));
  // A reload of it: drawn again when it asks; closed: its owner told (by watch, soon).
  win.addEventListener('pagehide', () => {
    if (open_.get(id) !== p) return;
    setEl(id, null);
    letGo(p);
    for (const ms of [50, 300]) window.setTimeout(() => open_.get(id) === p && p.win.closed && watch(id), ms);
  });
  p.gone = false;
  dress(win.document);
  beat(win);
  setEl(id, el);
  return true;
}

/** The main window's part: answer its windows, and close them when it goes. Returns the end of it. */
export function start(): () => void {
  unloading = false;
  const w = window as unknown as { hl2trxPopout?: typeof attach };
  w.hl2trxPopout = attach;
  offerFocus(window);
  const going = () => {
    unloading = true;
    for (const p of open_.values()) if (p.frame) p.frame.remove();
    else if (!p.win.closed) p.win.close();
  };
  window.addEventListener('pagehide', going);
  const still = beat(window);
  return () => {
    still();
    window.removeEventListener('pagehide', going);
    going();
    for (const p of open_.values()) window.clearInterval(p.timer);
    open_.clear();
    useWindows.setState({ els: {}, screens: [] });
    delete w.hl2trxPopout;
  };
}

/** Inside the page: its page in a frame, with a bar to drag it by and close it; on top of what's there. */
let topZ = 9000;
function inPageFrame(id: string, url: string, g: { w: number; h: number }): InPage | null {
  if (typeof document === 'undefined' || typeof document.createElement !== 'function') return null;
  const box = document.createElement('div');
  box.className = 'inpage-win';
  const vw = window.innerWidth || 1200;
  const vh = window.innerHeight || 800;
  const w = Math.min(g.w, vw - 20);
  const h = Math.min(g.h, vh - 20);
  const step = 24 * (document.querySelectorAll('.inpage-win').length % 6);
  Object.assign(box.style, { left: `${Math.max(10, (vw - w) / 2 + step)}px`, top: `${Math.max(10, (vh - h) / 2 + step)}px`, width: `${w}px`, height: `${h}px`, zIndex: String(++topZ) });
  const bar = document.createElement('div');
  bar.className = 'inpage-bar';
  bar.title = 'Pop-ups are blocked for this page: shown inside it (allow pop-ups for a window of its own). Drag to move';
  const name = document.createElement('span');
  name.textContent = id.startsWith('d') ? 'Decoder' : id.startsWith('s') ? 'Transcription' : id.startsWith('p-') ? id.slice(2) : id;
  const x = document.createElement('button');
  x.className = 'btn';
  x.textContent = '✕';
  x.title = 'Close';
  bar.append(name, x);
  const f = document.createElement('iframe');
  f.src = url;
  f.title = name.textContent;
  box.append(bar, f);
  document.body.append(box);
  const raise = () => void (box.style.zIndex = String(++topZ));
  box.addEventListener('pointerdown', raise, true);
  // (dragged by its bar)
  bar.addEventListener('pointerdown', (e) => {
    if (e.target === x) return;
    const r = box.getBoundingClientRect();
    const dx = e.clientX - r.left;
    const dy = e.clientY - r.top;
    bar.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => {
      box.style.left = `${Math.max(0, Math.min(window.innerWidth - 60, m.clientX - dx))}px`;
      box.style.top = `${Math.max(0, Math.min(window.innerHeight - 30, m.clientY - dy))}px`;
    };
    const up = () => {
      bar.removeEventListener('pointermove', move);
      bar.removeEventListener('pointerup', up);
    };
    bar.addEventListener('pointermove', move);
    bar.addEventListener('pointerup', up);
  });
  const remove = () => box.remove();
  x.addEventListener('click', remove);
  const win = f.contentWindow;
  if (!win) {
    box.remove();
    return null;
  }
  return { win, remove, raise };
}

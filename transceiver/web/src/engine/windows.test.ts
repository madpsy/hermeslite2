import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as W from './windows';
import { FRAME, fitToScreen } from './windows';

const laptop = { availLeft: 0, availTop: 25, availWidth: 1440, availHeight: 875 };

describe('pop-out windows fit the screen', () => {
  it('a window taller than the screen is cut to it, frame included, and moved up to fit', () => {
    const g = fitToScreen({ x: 100, y: 105, w: 1100, h: 1000 }, laptop);
    expect(g.h).toBe(875 - FRAME.h);
    expect(g.y).toBe(25);
    expect(g.y + g.h + FRAME.h).toBeLessThanOrEqual(25 + 875);
  });

  it('one that fits stays as it is; one running off the right is moved in', () => {
    expect(fitToScreen({ x: 100, y: 100, w: 800, h: 500 }, laptop)).toEqual({ x: 100, y: 100, w: 800, h: 500 });
    expect(fitToScreen({ x: 1000, y: 100, w: 800, h: 500 }, laptop).x).toBe(1440 - 800 - FRAME.w);
  });

  it('a window kept on another screen (a second monitor) is left where it was', () => {
    const g = { x: 2000, y: 100, w: 1100, h: 1200 };
    expect(fitToScreen(g, laptop)).toEqual(g);
  });

  it('a screen not known: as asked', () => {
    const g = { x: 10, y: 10, w: 5000, h: 5000 };
    expect(fitToScreen(g, { availLeft: 0, availTop: 0, availWidth: 0, availHeight: 0 })).toEqual(g);
  });
});

/** A window as far as the core uses one: events, frames (run by hand), a document with the element to draw into. */
class FakeWin extends EventTarget {
  closed = false;
  focused = 0;
  screenX = 10;
  screenY = 20;
  innerWidth = 640;
  innerHeight = 480;
  el = { id: 'popout' } as unknown as HTMLElement;
  document = Object.assign(new EventTarget(), { visibilityState: 'visible' as string, getElementById: (id: string) => (id === 'popout' ? this.el : null) });
  private frames: (() => void)[] = [];
  requestAnimationFrame(f: () => void) {
    return this.frames.push(f);
  }
  cancelAnimationFrame() {
    this.frames = [];
  }
  frame() {
    const f = this.frames;
    this.frames = [];
    for (const x of f) x();
  }
  focus() {
    this.focused++;
  }
  close() {
    if (this.closed) return;
    this.closed = true;
    this.dispatchEvent(new Event('pagehide'));
  }
}

describe('windows of our own', () => {
  let main: FakeWin & Record<string, unknown>;
  let opened: { url: string; name: string; feat: string; win: FakeWin }[];
  let refuse: boolean;
  let end: () => void;
  const attach = (id: string, w: FakeWin) => (main.hl2trxPopout as (id: string, w: unknown) => boolean)(id, w);
  const size = { w: 400, h: 300 };

  beforeEach(() => {
    vi.useFakeTimers();
    opened = [];
    refuse = false;
    main = Object.assign(new FakeWin(), {
      screen: { availLeft: 0, availTop: 0, availWidth: 1600, availHeight: 1000 },
      open: (url: string, name: string, feat: string) => {
        if (refuse) return null;
        const win = new FakeWin();
        opened.push({ url, name, feat, win });
        return win;
      },
      setInterval: (f: () => void, ms: number) => setInterval(f, ms),
      clearInterval: (h: ReturnType<typeof setInterval>) => clearInterval(h),
      setTimeout: (f: () => void, ms: number) => setTimeout(f, ms),
    }) as unknown as typeof main;
    vi.stubGlobal('window', main);
    vi.stubGlobal('document', main.document);
    vi.stubGlobal('location', { pathname: '/' });
    end = W.start();
  });
  afterEach(() => {
    end();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it('opens once, draws when its page asks, brings forward after', () => {
    expect(W.open('p-key', { size })).toBe(true);
    expect(opened[0]!.url).toBe('/?popout=p-key');
    expect(W.useWindows.getState().els['p-key']).toBeNull(); // (loading)
    expect(W.isOpen('p-key')).toBe(true);
    expect(attach('p-key', opened[0]!.win)).toBe(true);
    expect(W.useWindows.getState().els['p-key']).toBe(opened[0]!.win.el);
    expect(W.open('p-key', { size })).toBe(true);
    expect(opened).toHaveLength(1);
    expect(opened[0]!.win.focused).toBe(1);
    // (another page asking in its name, or for one not open: no)
    expect(attach('p-key', new FakeWin())).toBe(false);
    expect(attach('p-vox', new FakeWin())).toBe(false);
  });

  it('opens from the window clicked: a decoder window’s button opens its window there, not blocked in the main one', () => {
    expect(W.open('d1', { size })).toBe(true);
    const dec = opened[0]!.win as FakeWin & Record<string, unknown>;
    expect(attach('d1', dec)).toBe(true);
    // (the click was in the decoder's window: only it may open one)
    const fromDec: FakeWin[] = [];
    Object.assign(dec, {
      navigator: { userActivation: { isActive: true } },
      open: () => {
        const w = new FakeWin();
        fromDec.push(w);
        return w;
      },
    });
    main.navigator = { userActivation: { isActive: false } };
    refuse = true; // (the main window, unclicked, is refused)
    expect(W.clickedIn()).toBe(dec);
    expect(W.open('ftrun', { size })).toBe(true);
    expect(fromDec).toHaveLength(1);
    // Its page finds the main window through the decoder's, and is drawn by it.
    expect(attach('ftrun', fromDec[0]!)).toBe(true);
    expect(W.useWindows.getState().els.ftrun).toBe(fromDec[0]!.el);
    // Brought forward by its opener's own helper (the browser lets only the opener raise it).
    const raised: unknown[] = [];
    Object.assign(fromDec[0]!, { opener: dec });
    dec.hl2trxFocus = (w: unknown) => raised.push(w);
    main.navigator = { userActivation: { isActive: false } };
    expect(W.open('ftrun', { size })).toBe(true);
    expect(raised).toEqual([fromDec[0]]);
    expect(fromDec).toHaveLength(1);
    // A click in the main window: it opens there.
    main.navigator = { userActivation: { isActive: true } };
    refuse = false;
    expect(W.clickedIn()).toBe(main);
    expect(W.open('log', { size })).toBe(true);
    expect(opened.map((o) => o.url)).toEqual(['/?popout=d1', '/?popout=log']);
  });

  it('the operator: a click or key in the main window or a popout told (the FT Tx watchdog)', () => {
    let n = 0;
    const off = W.onOperator(() => n++);
    main.document.dispatchEvent(new Event('pointerdown'));
    expect(W.open('p-op', { size })).toBe(true);
    const w = opened[0]!.win;
    expect(attach('p-op', w)).toBe(true);
    w.document.dispatchEvent(new Event('pointerdown'));
    w.document.dispatchEvent(new Event('keydown'));
    expect(n).toBe(3);
    off();
    w.document.dispatchEvent(new Event('pointerdown'));
    expect(n).toBe(3);
  });

  it('pop-ups blocked: shown inside the page instead, drawn, raised, removed', () => {
    refuse = true;
    const made: { id: string; url: string; win: FakeWin; raised: number; removed: boolean }[] = [];
    W.setInPage((id, url) => {
      const m = { id, url, win: new FakeWin(), raised: 0, removed: false };
      made.push(m);
      return { win: m.win as unknown as Window, raise: () => void m.raised++, remove: () => ((m.removed = true), m.win.close()) };
    });
    expect(W.open('d10', { size })).toBe(true);
    expect(made.map((m) => [m.id, m.url])).toEqual([['d10', '/?popout=d10']]);
    expect(attach('d10', made[0]!.win)).toBe(true);
    expect(W.useWindows.getState().els['d10']).toBe(made[0]!.win.el);
    expect(W.open('d10', { size })).toBe(true);
    expect([made.length, made[0]!.raised]).toEqual([1, 1]);
    W.close('d10');
    expect(made[0]!.removed).toBe(true);
    expect(W.isOpen('d10')).toBe(false);
    // (nowhere to show it at all: no)
    W.setInPage(() => null);
    expect(W.open('d11', { size })).toBe(false);
  });

  it('goes where it was last; else where it’s asked to be; else a step from the one before', () => {
    const at = (i: number) => opened[i]!.feat.replace(/^popup=yes,/, '');
    W.open('a', { size, at: { x: 500, y: 300, w: 600, h: 500 }, near: { x: 1, y: 1 } });
    W.open('b', { size, at: null, near: { x: 700, y: 200 } });
    W.open('c', { size });
    W.open('d', { size });
    expect(at(0)).toBe('width=600,height=500,left=500,top=300');
    expect(at(1)).toBe('width=400,height=300,left=700,top=200');
    expect(at(2)).toBe('width=400,height=300,left=146,top=156');
    expect(at(3)).toBe('width=400,height=300,left=174,top=184');
  });

  it('refused by the browser: false, and nothing is open', () => {
    refuse = true;
    expect(W.open('p-key', { size })).toBe(false);
    expect(W.isOpen('p-key')).toBe(false);
  });

  it('closed by the operator: what was held in it let go of at once, then its owner told, once each', () => {
    const on: string[] = [];
    main.addEventListener('blur', () => on.push('blur'));
    W.open('p-key', { size, onClosed: () => on.push('closed'), onGone: () => on.push('gone') });
    const w = opened[0]!.win;
    attach('p-key', w);
    w.close();
    expect(on).toEqual(['blur', 'gone']);
    vi.advanceTimersByTime(2000);
    expect(on).toEqual(['blur', 'gone', 'closed']);
    expect(W.isOpen('p-key')).toBe(false);
    expect(W.open('p-key', { size })).toBe(true); // (and opens again)
    expect(opened).toHaveLength(2);
  });

  it('closed from here (docked): let go of too, the owner not told it closed', () => {
    const on: string[] = [];
    W.open('p-key', { size, onClosed: () => on.push('closed'), onGone: () => on.push('gone') });
    attach('p-key', opened[0]!.win);
    W.close('p-key');
    vi.advanceTimersByTime(2000);
    expect(on).toEqual(['gone']);
    expect(opened[0]!.win.closed).toBe(true);
  });

  it('a reload of it: let go of, and drawn again when it asks', () => {
    const on: string[] = [];
    W.open('3', { size, onClosed: () => on.push('closed'), onGone: () => on.push('gone') });
    const w = opened[0]!.win;
    attach('3', w);
    w.dispatchEvent(new Event('pagehide'));
    expect(W.useWindows.getState().els['3']).toBeNull();
    vi.advanceTimersByTime(2000);
    expect(attach('3', w)).toBe(true);
    expect(on).toEqual(['gone']);
    w.close();
    vi.advanceTimersByTime(2000);
    expect(on).toEqual(['gone', 'gone', 'closed']);
  });

  it('where it is is kept as it moves', () => {
    const at: unknown[] = [];
    W.open('3', { size, onMoved: (g) => at.push(g) });
    const w = opened[0]!.win;
    attach('3', w);
    vi.advanceTimersByTime(3000);
    w.screenX = 300;
    vi.advanceTimersByTime(3000);
    expect(at).toEqual([
      { x: 10, y: 20, w: 640, h: 480 },
      { x: 300, y: 20, w: 640, h: 480 },
    ]);
  });

  it('the main window going closes them, their owners not told (they come back with a restore)', () => {
    const closed = vi.fn();
    W.open('3', { size, onClosed: closed });
    attach('3', opened[0]!.win);
    main.dispatchEvent(new Event('pagehide'));
    vi.advanceTimersByTime(2000);
    expect(opened[0]!.win.closed).toBe(true);
    expect(closed).not.toHaveBeenCalled();
  });

  it('transmit stays up only while one of the windows is showing and drawing', () => {
    main.frame();
    expect(W.alive()).toBe(true);
    W.open('p-key', { size });
    const w = opened[0]!.win;
    attach('p-key', w);
    // the main one behind: the panel's keeps it
    main.document.visibilityState = 'hidden';
    vi.advanceTimersByTime(400);
    w.frame();
    vi.advanceTimersByTime(400);
    expect(W.alive()).toBe(true);
    // showing, but not drawing (hung)
    vi.advanceTimersByTime(200);
    expect(W.alive()).toBe(false);
    w.frame();
    expect(W.alive()).toBe(true);
    // neither showing
    w.document.visibilityState = 'hidden';
    expect(W.alive()).toBe(false);
    w.document.visibilityState = 'visible';
    w.frame();
    expect(W.alive()).toBe(true);
    // the window closed: only the main one is left, and it isn't showing
    w.close();
    expect(W.alive()).toBe(false);
  });
});

describe('every window goes through here, and what may be in one goes by its own', () => {
  const FILES = import.meta.glob<string>(['../**/*.ts', '../**/*.tsx', '!../**/*.test.ts'], { query: '?raw', import: 'default', eager: true });

  it('nothing else opens a window of ours', () => {
    const others = Object.entries(FILES).filter(([f, s]) => !f.endsWith('/windows.ts') && /window\.open\(.*popout/.test(s));
    expect(others.map(([f]) => f)).toEqual([]);
  });

  it('what the panels draw uses their window’s frames, pixels and sizes (ui/winof.ts), not the main one’s', () => {
    const PANELS = ['EqEditor', 'PureSignal', 'TxCharts', 'TxChain', 'TxPassband', 'Vox', 'Transmit', 'Cfc', 'VoiceKeyer', 'Receiver', 'Mixer', 'CwMemories', 'Gain', 'MeterPanel', 'AnalogMeters', 'RxAudio', 'RxFilter', 'TxMeters', 'TxLog', 'Offset', 'FilterGraph', 'controls', 'DivView'];
    for (const p of PANELS) {
      const s = Object.entries(FILES).find(([f]) => f.endsWith(`/ui/${p}.tsx`))?.[1];
      expect(s, `ui/${p}.tsx: gone? take it out of this list`).toBeDefined();
      expect(s!.match(/(?<![.\w])(?:window\.)?(?:requestAnimationFrame|devicePixelRatio)\b|new ResizeObserver|document\.querySelector/g), `ui/${p}.tsx`).toBeNull();
    }
  });
});

describe('on a phone: screens over the page', () => {
  const page = { visibilityState: 'visible', title: 'hl2trx' };
  const opened = vi.fn();
  beforeEach(() => {
    opened.mockClear();
    vi.stubGlobal('window', Object.assign(new EventTarget(), { open: opened, closed: false, document: page, setInterval, clearInterval }));
    vi.stubGlobal('document', page);
    vi.stubGlobal('matchMedia', () => ({ matches: true }));
  });
  afterEach(() => {
    for (const id of [...W.useWindows.getState().screens]) W.close(id);
    vi.unstubAllGlobals();
  });
  const { size } = { size: { w: 900, h: 700 } };
  const els = () => W.useWindows.getState().els;
  const screens = () => W.useWindows.getState().screens;

  it('nothing is popped up: the newest is in front, one asked for again comes forward', () => {
    expect(W.available()).toBe(false);
    expect(W.open('log', { size })).toBe(true);
    expect(W.open('qrz', { size })).toBe(true);
    expect(opened).not.toHaveBeenCalled();
    expect(screens()).toEqual(['log', 'qrz']);
    expect(W.open('log', { size })).toBe(true);
    expect(screens()).toEqual(['qrz', 'log']);
    expect(W.focus('qrz')).toBe(true);
    expect(screens()).toEqual(['log', 'qrz']);
    expect(W.isOpen('log')).toBe(true);
  });

  it('is drawn where the page puts it, and only while it’s open', () => {
    const el = {} as HTMLElement;
    W.screenAt('log', el);
    expect(els().log).toBeUndefined();
    W.open('log', { size });
    expect(els().log).toBeNull();
    W.screenAt('log', el);
    expect(els().log).toBe(el);
    W.close('log');
    W.screenAt('log', null);
    expect('log' in els()).toBe(false);
  });

  it('in front: the screen shown, while the page has the keyboard; a window of its own, while it has', () => {
    const doc = (focused: boolean, d: object = {}) => ({ ownerDocument: Object.assign(d, { hasFocus: () => focused }) }) as unknown as HTMLElement;
    W.open('log', { size });
    W.open('qrz', { size });
    expect(W.inFront('qrz')).toBe(false); // (not drawn yet)
    W.screenAt('log', doc(true, page));
    W.screenAt('qrz', doc(true, page));
    expect([W.inFront('qrz'), W.inFront('log'), W.inFront('none')]).toEqual([true, false, false]);
    W.screenAt('log', doc(true));
    expect(W.inFront('log')).toBe(true);
    W.screenAt('log', doc(false));
    expect(W.inFront('log')).toBe(false);
  });

  it('put away by the operator, its owner is told; closed from here, not', () => {
    const onClosed = vi.fn();
    W.open('log', { size, onClosed });
    W.dismiss('log');
    expect(onClosed).toHaveBeenCalledTimes(1);
    expect(screens()).toEqual([]);
    W.dismiss('log');
    W.open('log', { size, onClosed });
    W.close('log');
    expect(onClosed).toHaveBeenCalledTimes(1);
    expect(W.isOpen('log')).toBe(false);
  });

  it('doesn’t count as another page, nor give the page its title', () => {
    W.open('log', { size });
    expect(W.documents()).toEqual([page]);
    W.entitle(page as unknown as Document, 'Log');
    expect(page.title).toBe('hl2trx');
    const other = { title: '' } as Document;
    W.entitle(other, 'Log');
    expect(other.title).toBe('Log');
    // shown inside the page (pop-ups blocked): its bar says it too
    const bar = { textContent: 'log' };
    W.entitle({ title: '', defaultView: { frameElement: { previousElementSibling: { querySelector: () => bar } } } } as unknown as Document, 'Logbook');
    expect(bar.textContent).toBe('Logbook');
  });
});

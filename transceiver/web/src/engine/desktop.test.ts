// The page in the desktop app: visible as the app says, and its push-to-talk key let go of whenever it's in doubt.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { bridge, follow, key, LOST_MS, turn, type Bridge } from './desktop';

class Doc extends EventTarget {
  real = 'visible';
  get visibilityState() {
    return this.real;
  }
}
const app = (showing = true) => {
  const b = { showing: () => showing, onShowing: (f: (v: boolean) => void) => void (b.show = f), onPtt: (f: (w: string) => void) => void (b.ptt = f), ready: vi.fn(), turn: vi.fn(), focus: vi.fn(), show: (_v: boolean) => {}, ptt: (_w: string) => {} };
  return b;
};

describe('in a browser', () => {
  it('there’s no app, and nothing changes', () => {
    expect(bridge({})).toBeNull();
    expect(bridge(undefined)).toBeNull();
    const d = new Doc();
    follow(null, d as unknown as Document);
    expect(Object.getOwnPropertyNames(d)).toEqual(['real']);
    key(null, { press: () => {}, release: () => {}, may: () => true });
  });
});

describe('visible, as the app says', () => {
  it('minimised is hidden, and each change is told once', () => {
    const b = app();
    const d = new Doc() as unknown as Document & Doc;
    const said: string[] = [];
    d.addEventListener('visibilitychange', () => said.push(`${d.visibilityState} ${d.hidden}`));
    follow(b as Bridge, d);
    expect(b.ready).toHaveBeenCalledOnce();
    expect(d.visibilityState).toBe('visible');
    b.show(true);
    b.show(false);
    b.show(false);
    b.show(true);
    expect(said).toEqual(['hidden true', 'visible false']);
  });

  it('starts hidden where it is, and Chromium’s hidden still counts', () => {
    const d = new Doc() as unknown as Document & Doc;
    follow(app(false) as Bridge, d);
    expect(d.hidden).toBe(true);
    const e = new Doc() as unknown as Document & Doc;
    follow(app() as Bridge, e);
    e.real = 'hidden';
    expect(e.visibilityState).toBe('hidden');
  });
});

describe('whose turn it is to transmit', () => {
  it('SO2R’s, or nobody’s in particular', () => {
    expect(turn(null)).toBe('');
    expect(turn({ enabled: false, me: 1, txFocus: 1 })).toBe('');
    expect(turn({ enabled: true, me: 0, txFocus: 1 })).toBe('');
    expect(turn({ enabled: true, me: 1, txFocus: 1 })).toBe('mine');
    expect(turn({ enabled: true, me: 2, txFocus: 1 })).toBe('other');
  });
});

describe('its push-to-talk key', () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());
  const wired = () => {
    const b = app();
    const got: string[] = [];
    const at = { may: true };
    key(b as Bridge, { press: (toggle) => got.push(toggle ? 'toggle' : 'down'), release: () => got.push('up'), may: () => at.may });
    return { b, got, at };
  };

  it('is held for as long as the app says so', () => {
    const { b, got } = wired();
    for (let i = 0; i < 50; i++) {
      b.ptt('down');
      vi.advanceTimersByTime(100);
    }
    expect(got).toEqual(['down']);
    b.ptt('up');
    vi.advanceTimersByTime(5000);
    expect(got).toEqual(['down', 'up']);
  });

  it('is let go of when the app goes quiet', () => {
    const { b, got } = wired();
    b.ptt('down');
    vi.advanceTimersByTime(LOST_MS - 1);
    expect(got).toEqual(['down']);
    vi.advanceTimersByTime(1);
    expect(got).toEqual(['down', 'up']);
  });

  it('does nothing in a window that can’t be seen, and lets go when it goes', () => {
    const { b, got, at } = wired();
    at.may = false;
    b.ptt('down');
    b.ptt('toggle');
    expect(got).toEqual(['up']);
    got.length = 0;
    at.may = true;
    b.ptt('down');
    at.may = false;
    b.ptt('down');
    expect(got).toEqual(['down', 'up']);
  });

  it('pressed once and again: the page’s own on and off, and off when the app says', () => {
    const { b, got } = wired();
    b.ptt('toggle');
    vi.advanceTimersByTime(5000);
    b.ptt('toggle');
    expect(got).toEqual(['toggle', 'toggle']);
    b.ptt('toggle');
    b.ptt('up');
    expect(got).toEqual(['toggle', 'toggle', 'toggle', 'up']);
  });
});

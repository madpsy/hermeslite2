import { describe, expect, it } from 'vitest';
import { DOUBLE_MS, HOLD_MS, Presser, type Clock, type Which } from './press';

function clock() {
  let now = 0;
  let seq = 0;
  const timers = new Map<number, { f: () => void; at: number }>();
  const c: Clock & { run: (ms: number) => void } = {
    now: () => now,
    setTimeout: (f, ms) => (timers.set(++seq, { f, at: now + ms }), seq),
    clearTimeout: (h) => void timers.delete(h as number),
    run: (ms) => {
      const end = now + ms;
      for (;;) {
        const next = [...timers].sort((a, b) => a[1].at - b[1].at)[0];
        if (!next || next[1].at > end) break;
        now = next[1].at;
        timers.delete(next[0]);
        next[1].f();
      }
      now = end;
    },
  };
  return c;
}

const rec = () => {
  const ev: string[] = [];
  return { ev, emit: (w: Which, d: boolean) => void ev.push(`${w} ${d ? 'down' : 'up'}`) };
};

describe('a button’s presses', () => {
  it('pass straight through without a second or double action (PTT can’t wait)', () => {
    const c = clock();
    const r = rec();
    const p = new Presser({ second: false, double: false }, r.emit, c);
    p.down();
    expect(r.ev).toEqual(['main down']);
    c.run(2000);
    p.up();
    expect(r.ev).toEqual(['main down', 'main up']);
  });

  it('a tap does the main action on release; held past 600 ms, the second from then until let go', () => {
    const c = clock();
    const r = rec();
    const p = new Presser({ second: true, double: false }, r.emit, c);
    p.down();
    c.run(HOLD_MS - 10);
    p.up();
    expect(r.ev).toEqual(['main down', 'main up']);
    p.down();
    c.run(HOLD_MS);
    expect(r.ev.slice(2)).toEqual(['second down']);
    c.run(1000);
    p.up();
    expect(r.ev.slice(2)).toEqual(['second down', 'second up']);
  });

  it('two presses within 300 ms are the double; a single one waits 300 ms to be sure', () => {
    const c = clock();
    const r = rec();
    const p = new Presser({ second: false, double: true }, r.emit, c);
    p.down();
    p.up();
    expect(r.ev).toEqual([]);
    c.run(DOUBLE_MS - 50);
    p.down();
    expect(r.ev).toEqual(['double down']);
    p.up();
    expect(r.ev).toEqual(['double down', 'double up']);
    p.down();
    p.up();
    c.run(DOUBLE_MS);
    expect(r.ev.slice(2)).toEqual(['main down', 'main up']);
  });

  it('let go when its device goes: what is down goes up, a waiting tap is dropped', () => {
    const c = clock();
    const r = rec();
    const p = new Presser({ second: true, double: true }, r.emit, c);
    p.down();
    c.run(HOLD_MS);
    p.cancel();
    expect(r.ev).toEqual(['second down', 'second up']);
    p.down();
    p.up();
    p.cancel();
    c.run(1000);
    expect(r.ev).toEqual(['second down', 'second up']);
    expect(p.held).toBe(false);
  });
});

import { describe, expect, it } from 'vitest';
import { fmtMs, Latency, LOST_MS, PING_MS } from './latency';

describe('the latency to the server', () => {
  it('is half the round trip, the middle one of the last few', () => {
    const l = new Latency();
    expect(l.read(0)).toBeNull();
    let t = 0;
    for (const rtt of [40, 42, 300, 38, 44]) {
      l.sent(t);
      l.pong(t, t + rtt);
      t += PING_MS;
    }
    expect(l.read(t)).toEqual({ ms: 21, lo: 19, hi: 150 });
    // an even number: between the two in the middle
    l.sent(t);
    l.pong(t, t + 46);
    expect(l.read(t + 50)!.ms).toBe(21.5);
  });

  it('follows a change within a couple of seconds, the old times gone', () => {
    const l = new Latency();
    let t = 0;
    const go = (rtt: number, n: number) => {
      for (let i = 0; i < n; i++, t += PING_MS) {
        l.sent(t);
        l.pong(t, t + rtt);
      }
    };
    go(20, 10);
    go(200, 4);
    expect(l.read(t)!.ms).toBe(100);
    go(200, 2);
    expect(l.read(t)!.lo).toBe(100);
  });

  it('more than one on its way at once (a long path)', () => {
    const l = new Latency();
    l.sent(0);
    l.sent(500);
    l.sent(1000);
    l.pong(0, 1200);
    l.pong(500, 1700);
    expect(l.read(1700)!.ms).toBe(600);
    expect(l.read(1000 + LOST_MS)!.ms).toBe(600);
    expect(l.read(1000 + LOST_MS + 1)!.ms).toBeNull();
  });

  it('no answer: said so, until one comes; a new connection starts afresh', () => {
    const l = new Latency();
    l.sent(0);
    expect(l.read(LOST_MS)).toBeNull();
    expect(l.read(LOST_MS + 1)!.ms).toBeNull();
    l.pong(0, 3000);
    expect(l.read(3000)!.ms).toBe(1500);
    l.sent(3500);
    expect(l.read(3500 + LOST_MS + 1)!.ms).toBeNull();
    l.reset();
    expect(l.read(9000)).toBeNull();
  });

  it('is shown in tenths while short', () => {
    expect([0.07, 3.21, 9.94, 9.96, 45.4].map(fmtMs)).toEqual(['0.1', '3.2', '9.9', '10', '45']);
  });
});

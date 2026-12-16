import { describe, expect, it } from 'vitest';
import * as Cat from './catalogue';

const P = (o: Partial<Cat.Param> = {}): Cat.Param => ({ min: 0, max: 100, step: 5, unit: '', ...o });

describe('adjusting', () => {
  it('a value by its step within its range; a list by its entries; a log value by halves', () => {
    expect(Cat.adjusted(P(), 50, 2, 5)).toBe(60);
    expect(Cat.adjusted(P(), 98, 3, 5)).toBe(100);
    expect(Cat.adjusted(P({ step: 0.05, min: 0, max: 1 }), 0.1, 1, 0.05)).toBe(0.15);
    expect(Cat.adjusted(P({ list: [1, 10, 100, 1000] }), 10, 1, 1)).toBe(100);
    expect(Cat.adjusted(P({ list: [1, 10, 100, 1000] }), 1000, 3, 1)).toBe(1000);
    expect(Cat.adjusted(P({ min: 1e3, max: 1e6, log: true, unit: 'Hz', step: 1 }), 8e3, 1, 1)).toBe(4e3);
  });

  it('accelerates a fast turn (none, low, high)', () => {
    expect(Cat.accelFactor(50, 'off')).toBe(1);
    expect(Cat.accelFactor(4, 'low')).toBe(1);
    expect(Cat.accelFactor(16, 'low')).toBe(2);
    expect(Cat.accelFactor(999, 'low')).toBe(4);
    expect(Cat.accelFactor(999, 'high')).toBe(10);
    const r = new Cat.Rate();
    r.feed(1, 0);
    let v = 0;
    for (let t = 10; t <= 200; t += 10) v = r.feed(1, t);
    expect(v).toBeGreaterThan(50);
    expect(r.feed(1, 1000)).toBe(0);
  });

  it('a fader across a range, linear or log, and back', () => {
    const p = P({ step: 1 });
    expect(Cat.faderValue(p, {}, 0.5)).toBe(50);
    expect(Cat.faderValue(p, { min: 20, max: 40 }, 0.5)).toBe(30);
    expect(Cat.faderValue(P({ min: 1, max: 1000, step: 0 }), { curve: 'log' }, 0.5)).toBeCloseTo(Math.sqrt(1000));
    expect(Cat.faderPlace(p, { min: 20, max: 40 }, 30)).toBe(0.5);
    expect(Cat.faderPlace(P({ min: 1, max: 1000, step: 0 }), { curve: 'log' }, Math.sqrt(1000))).toBeCloseTo(0.5);
    expect(Cat.faderValue(P({ list: [1, 2, 3] }), {}, 1)).toBe(3);
  });

  it('soft takeover: nothing until the fader reaches (or crosses) the value; picked up again after a change elsewhere', () => {
    const t = new Cat.Takeover();
    expect(t.offer(0.9, 0.2)).toBe(false);
    expect(t.offer(0.5, 0.2)).toBe(false);
    expect(t.offer(0.1, 0.2)).toBe(true);
    t.set(0.1);
    expect(t.offer(0.3, 0.1)).toBe(true);
    t.set(0.3);
    // (the value was changed by something else)
    expect(t.offer(0.35, 0.8)).toBe(false);
    expect(t.offer(0.79, 0.8)).toBe(true);
  });

  it('steps, cycles and sets through choices', () => {
    const all: Cat.Choice[] = ['a', 'b', 'c', 'd'].map((v) => ({ v, label: v.toUpperCase() }));
    expect(Cat.cycled(all, undefined, 'd')).toBe('a');
    expect(Cat.cycled(all, ['b', 'd'], 'b')).toBe('d');
    expect(Cat.cycled(all, ['b', 'd'], 'd')).toBe('b');
    expect(Cat.cycled(all, ['b', 'd'], 'a')).toBe('b');
    expect(Cat.cycled(all, undefined, 'a', -1)).toBe('d');
    expect(Cat.stepped(all, 'd', 1)).toBe('d');
    expect(Cat.stepped(all, 'b', -3)).toBe('a');
    expect(Cat.velocityScaled(10, 127)).toBe(10);
    expect(Cat.velocityScaled(10, 1)).toBe(1);
  });
});

describe('bindings', () => {
  it('each entry has its usual mapping for each kind it takes, and its forms', () => {
    expect(Cat.bound('tune.vfo', 'fader')).toEqual({ fn: 'tune.vfo', map: { m: 'set', min: 14.0e6, max: 14.35e6, takeover: false } });
    expect(Cat.bound('audio.volume', 'button')).toEqual({ fn: 'audio.volume', map: { m: 'step', by: 0.02 } });
    expect(Cat.bound('tune.step', 'button')).toEqual({ fn: 'tune.step', map: { m: 'step', by: 1 } });
    expect(Cat.bound('rx.mode', 'button')).toEqual({ fn: 'rx.mode', map: { m: 'cycle' } });
    expect(Cat.bound('tx.ptt', 'button')).toEqual({ fn: 'tx.ptt', map: { m: 'hold' } });
    expect(Cat.bound('tx.ptt', 'knob')).toBeNull();
    expect(Cat.bound('tune.shuttle', 'fader')).toEqual({ fn: 'tune.shuttle', map: { m: 'set', takeover: false } });
  });

  it('reads the targets kept before the catalogue', () => {
    expect(Cat.migrate({ t: 'vfo' }, 'knob')).toEqual({ fn: 'tune.vfo', map: { m: 'adjust' } });
    expect(Cat.migrate({ t: 'volume' }, 'fader')).toEqual({ fn: 'audio.volume', map: { m: 'set', takeover: false } });
    expect(Cat.migrate({ t: 'knob', id: 'cwspeed' }, 'knob')).toEqual({ fn: 'cw.wpm', map: { m: 'adjust' } });
    expect(Cat.migrate({ t: 'ptt' }, 'button')).toEqual({ fn: 'tx.ptt', map: { m: 'hold' } });
    expect(Cat.migrate({ t: 'pttToggle' }, 'button')).toEqual({ fn: 'tx.ptt', map: { m: 'toggle' } });
    expect(Cat.migrate({ t: 'action', id: 'agc.next' }, 'button')).toEqual({ fn: 'agc.next', map: { m: 'press' } });
    expect(Cat.migrate({ t: 'action', id: 'mute' }, 'button')).toEqual({ fn: 'mute', map: { m: 'toggle' } });
    expect(Cat.migrate({ t: 'ptt' }, 'knob')).toBeNull();
    expect(Cat.migrate({ t: 'volume' }, 'button')).toBeNull();
    expect(Cat.migrate({ fn: 'nope', map: { m: 'press' } }, 'button')).toBeNull();
    expect(Cat.migrate('junk', 'button')).toBeNull();
  });

  it('names a binding in full and short', () => {
    expect(Cat.boundLabel({ fn: 'audio.volume', map: { m: 'step', by: -0.1 } })).toContain('Volume');
    expect(Cat.shortLabel({ fn: 'tx.ptt', map: { m: 'hold' } })).toBeTruthy();
    expect(Cat.fmtValue(Cat.fnOf('audio.volume')!.param!, 0.45)).toBe('45%');
    expect(Cat.fmtValue(Cat.fnOf('tx.drive')!.param!, -4.5)).toBe('−4.5 dB');
  });
});

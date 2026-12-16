import { beforeEach, describe, expect, it, vi } from 'vitest';
import * as E from './ecoder';
import VECTORS from './ecoder.vectors.json';

const mem = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
});
beforeEach(() => mem.clear());

const bytes = (hex: string) => Uint8Array.from(hex.match(/../g)!.map((h) => parseInt(h, 16)));
const rep = (o: { b1?: number; b2?: number; b3?: number; dial?: number; knobs?: number[] } = {}) => {
  const b = new Uint8Array(17);
  b[0] = 0xff;
  b[1] = o.b1 ?? 0;
  b[2] = o.b2 ?? 0;
  b[3] = o.b3 ?? 0;
  b[13] = (o.dial ?? 0) & 0xff;
  (o.knobs ?? [0, 0, 0]).forEach((k, i) => (b[14 + i] = k & 0xff));
  return b;
};

describe('E-Coder reports', () => {
  it.each(VECTORS)('reads $name (the vectors the server reads too)', (v) => {
    expect(E.parse(bytes(v.hex))).toEqual({ word: v.word, dial: v.dial, knobs: v.knobs });
  });

  it('refuses what is not one of its reports', () => {
    expect(E.parse(new Uint8Array(16))).toBeNull();
  });

  it('turns reports into events: each control, signed values, several at once', () => {
    expect(E.events(E.parse(rep())!, 0)).toEqual([]);
    expect(E.events(E.parse(rep({ dial: 0x0d }))!, 0)).toEqual([{ c: 'dial', delta: 13 }]);
    expect(E.events(E.parse(rep({ dial: -20 }))!, 0)).toEqual([{ c: 'dial', delta: -20 }]);
    expect(E.events(E.parse(rep({ knobs: [1, -1, 0] }))!, 0)).toEqual([
      { c: 'knob', i: 0, delta: 1 },
      { c: 'knob', i: 1, delta: -1 },
    ]);
    expect(E.events(E.parse(rep({ b1: 0x02 }))!, 0)).toEqual([{ c: 'key', n: 1, down: true }]);
    // Held: nothing new; let go: up.
    expect(E.events(E.parse(rep({ b1: 0x02 }))!, 0x2)).toEqual([]);
    expect(E.events(E.parse(rep())!, 0x2)).toEqual([{ c: 'key', n: 1, down: false }]);
    expect(E.events(E.parse(rep({ b3: 0x08 }))!, 0)).toEqual([{ c: 'foot', down: true }]);
    expect(E.events(E.parse(rep({ b3: 0x20 }))!, 0)).toEqual([{ c: 'paddle', p: 'dot', down: true }]);
    expect(E.events(E.parse(rep({ b3: 0x10 }))!, 0)).toEqual([{ c: 'paddle', p: 'dash', down: true }]);
    expect(E.events(E.parse(rep({ b3: 0x02 }))!, 0)).toEqual([{ c: 'push', i: 1, down: true }]);
    // Key 14, a push and the dot together, with the dial.
    expect(E.events(E.parse(rep({ b2: 0x40, b3: 0x21, dial: 3 }))!, 0)).toEqual([
      { c: 'dial', delta: 3 },
      { c: 'key', n: 14, down: true },
      { c: 'push', i: 0, down: true },
      { c: 'paddle', p: 'dot', down: true },
    ]);
  });
});

describe('E-Coder settings', () => {
  it('starts from the defaults with nothing saved, and keeps what is saved', () => {
    expect(E.load()).toEqual(E.defaults());
    const s = E.defaults();
    s.dial = { rate: 'step', hz: 10, pulses: 16, accel: 'high', invert: true };
    s.knobs[0] = { a: { fn: 'cw.wpm', map: { m: 'adjust', step: 2, accel: 'low' } }, b: { fn: 'band', map: { m: 'adjust' } }, switches: false, push: { fn: 'nr', map: { m: 'toggle' } }, invert: true };
    s.keys[4] = { a: null, b: { fn: 'split', map: { m: 'toggle' } }, hold: { fn: 'rx.mode', map: { m: 'setTo', v: 'CWU', hold: true } }, label: 'MY KEY' };
    s.shift = 14;
    s.leds.red = { what: 'vox', blink: true };
    s.backlight = 'visible';
    s.foot = { fn: 'tx.ptt', map: { m: 'toggle' } };
    s.paddle = { mode: 'straight', swap: true };
    E.save(s);
    expect(E.load()).toEqual(s);
  });

  it("reads today's saved bindings (before the catalogue) as the same bindings", () => {
    const c = E.clean({
      knobs: [{ a: { t: 'knob', id: 'cwspeed' }, b: { t: 'band' }, switches: false, push: { t: 'action', id: 'nr' }, invert: true }, { a: { t: 'filter' }, b: { t: 'knob', id: 'rit' } }],
      keys: [{ a: { t: 'lock' }, b: { t: 'action', id: 'split' }, label: 'K' }, { a: { t: 'tune' } }, { a: { t: 'ptt' } }],
      foot: { t: 'pttToggle' },
    });
    expect(c.knobs[0]).toEqual({ a: { fn: 'cw.wpm', map: { m: 'adjust' } }, b: { fn: 'band', map: { m: 'adjust' } }, switches: false, push: { fn: 'nr', map: { m: 'toggle' } }, invert: true });
    expect([c.knobs[1]!.a.fn, c.knobs[1]!.b.fn]).toEqual(['rx.width', 'rx.rit']);
    expect(c.keys[0]).toEqual({ a: { fn: 'rx.lock', map: { m: 'toggle' } }, b: { fn: 'split', map: { m: 'toggle' } }, label: 'K' });
    expect([c.keys[1]!.a, c.keys[2]!.a]).toEqual([{ fn: 'tx.tune', map: { m: 'toggle' } }, { fn: 'tx.ptt', map: { m: 'hold' } }]);
    expect(c.foot).toEqual({ fn: 'tx.ptt', map: { m: 'toggle' } });
  });

  it('cleans what is wrong in saved settings', () => {
    const c = E.clean({
      dial: { rate: 'warp', hz: 1e9, pulses: -3, accel: 'max', invert: 'yes' },
      knobs: [{ a: { t: 'ptt' }, b: { t: 'knob', id: 'nope' }, push: { t: 'volume' } }],
      keys: [{ a: { t: 'action', id: 'no.such' }, label: 'A VERY LONG LABEL INDEED' }],
      shift: 99,
      leds: { green: { what: 'disco' } },
      backlight: 'dim',
      foot: { t: 'vfo' },
      paddle: { mode: 'bug' },
    });
    const d = E.defaults();
    expect(c.dial).toEqual({ ...d.dial, hz: 1000, pulses: 1 });
    expect(c.knobs[0]).toEqual(d.knobs[0]);
    expect(c.keys[0]).toEqual({ a: d.keys[0]!.a, b: null, label: 'A VERY LONG ' });
    expect(c.shift).toBe(14);
    expect(c.leds.green).toEqual(d.leds.green);
    expect([c.backlight, c.foot, c.paddle]).toEqual([d.backlight, d.foot, d.paddle]);
    expect(E.clean(null)).toEqual(d);
    expect(E.clean('junk')).toEqual(d);
    // (nothing bound is kept as nothing)
    expect(E.clean({ foot: null, keys: [{ a: null }] }).foot).toBeNull();
    expect(E.clean({ keys: [{ a: null }] }).keys[0]!.a).toBeNull();
  });

  it('tells the server how to key from the footswitch', () => {
    expect([E.footCode({ fn: 'tx.ptt', map: { m: 'hold' } }), E.footCode({ fn: 'tx.ptt', map: { m: 'toggle' } }), E.footCode({ fn: 'split', map: { m: 'toggle' } }), E.footCode(null)]).toEqual([1, 2, 0, 0]);
  });
});

describe('the dial', () => {
  const cfg = (p: Partial<E.DialCfg> = {}): E.DialCfg => ({ rate: 'auto', hz: 4, pulses: 8, accel: 'off', invert: false, ...p });

  it('tunes about 1 kHz a turn on SSB, a quarter of that on CW, by default', () => {
    const d = new E.Dial();
    let hz = 0;
    for (let i = 0; i < 64; i++) hz += (d.turn(4, i * 200, cfg(), 'ssb') as { hz: number }).hz;
    expect(hz).toBe(1024);
    expect(new E.Dial().turn(256, 0, cfg(), 'cw')).toEqual({ hz: 256 });
  });

  it('tunes Hz a pulse, or the step every so many pulses, keeping fractions', () => {
    expect(new E.Dial().turn(3, 0, cfg({ rate: 'hz', hz: 10 }), 'ssb')).toEqual({ hz: 30 });
    const d = new E.Dial();
    const steps = [3, 3, 3, -1].map((p, i) => (d.turn(p, i * 500, cfg({ rate: 'step', pulses: 4 }), 'ssb') as { steps: number }).steps);
    expect(steps).toEqual([0, 1, 1, 0]);
    expect(new E.Dial().turn(5, 0, cfg({ rate: 'hz', hz: 10, invert: true }), 'ssb')).toEqual({ hz: -50 });
  });

  it('tunes further for a fast spin with acceleration on', () => {
    expect(E.accelFactor(100, 'off')).toBe(1);
    expect(E.accelFactor(150, 'low')).toBe(1);
    expect(E.accelFactor(400, 'low')).toBe(2);
    expect(E.accelFactor(10_000, 'low')).toBe(4);
    expect(E.accelFactor(300, 'high')).toBe(3);
    expect(E.accelFactor(1e6, 'high')).toBe(10);
    // Slow: as without; fast (20 pulses every 38 ms, ≈500 a second): further.
    const slow = new E.Dial();
    expect(slow.turn(1, 0, cfg({ accel: 'high', rate: 'hz', hz: 1 }), 'ssb')).toEqual({ hz: 1 });
    expect(slow.turn(1, 200, cfg({ accel: 'high', rate: 'hz', hz: 1 }), 'ssb')).toEqual({ hz: 1 });
    const fast = new E.Dial();
    let hz = 0;
    for (let i = 0; i < 10; i++) hz += (fast.turn(20, i * 38, cfg({ accel: 'high', rate: 'hz', hz: 1 }), 'ssb') as { hz: number }).hz;
    expect(hz).toBeGreaterThan(400);
  });
});

describe('the LEDs and the backlight', () => {
  const lit = (p: Partial<E.Lit> = {}): E.Lit => ({ ...E.UNLIT, ...p });

  it('shows the defaults: green receiving, red transmitting, orange split or RIT, the dial and backlight connected', () => {
    const d = E.defaults();
    expect(E.outBits(d, lit(), true)).toBe(0);
    expect(E.outBits(d, lit({ connected: true }), true)).toBe(E.OUT.green | E.OUT.dial | E.OUT.backlight);
    expect(E.outBits(d, lit({ connected: true, tx: true, rit: true }), true)).toBe(0x1f);
    expect(E.outBits(d, lit({ split: true }), true)).toBe(E.OUT.orange);
  });

  it('blinks only in the lit half, and says when a blink is due', () => {
    const s = E.defaults();
    s.leds.red = { what: 'tx', blink: true };
    expect(E.outBits(s, lit({ tx: true }), true)).toBe(E.OUT.red);
    expect(E.outBits(s, lit({ tx: true }), false)).toBe(0);
    expect(E.blinking(s, lit({ tx: true }))).toBe(true);
    expect(E.blinking(s, lit())).toBe(false);
  });

  it('composes each state, the second functions and the backlight choices', () => {
    const s = E.defaults();
    s.leds.green = { what: 'second2', blink: false };
    s.leds.orange = { what: 'on', blink: false };
    s.leds.dial = { what: 'off', blink: false };
    s.backlight = 'visible';
    expect(E.outBits(s, lit({ second: [false, true, false], visible: true }), true)).toBe(E.OUT.green | E.OUT.orange | E.OUT.backlight);
    s.backlight = 'off';
    expect(E.outBits(s, lit({ connected: true, visible: true }), true)).toBe(E.OUT.orange);
    for (const w of E.LED_WHATS) expect(typeof E.shows(w.v, lit())).toBe('boolean');
  });

  it('coalesces output reports: only changes, at most one every 50 ms, the last change kept', () => {
    const q = new E.OutQueue(50);
    expect(q.offer(1, 0)).toBe(1);
    expect(q.offer(1, 10)).toBeNull();
    expect(q.offer(3, 20)).toBeNull();
    expect(q.offer(7, 30)).toBeNull();
    expect(q.wait(30)).toBe(20);
    expect(q.due(50)).toBe(7);
    expect(q.wait(60)).toBeNull();
    // Back to what was sent before its turn: nothing goes.
    expect(q.offer(1, 70)).toBeNull();
    expect(q.offer(7, 80)).toBeNull();
    expect(q.due(200)).toBeNull();
    q.reset();
    expect(q.offer(7, 201)).toBe(7);
  });
});

describe('the drawing', () => {
  it('lights each key, push, the footswitch and the paddle from its bit', () => {
    for (let n = 1; n <= 14; n++) {
      const w = E.BIT.key(n);
      expect(E.pressed({ k: 'key', n }, w)).toBe(true);
      expect([...Array(14)].filter((_, i) => E.pressed({ k: 'key', n: i + 1 }, w)).length).toBe(1);
    }
    expect(E.pressed({ k: 'knob', i: 2 }, E.parse(rep({ b3: 0x04 }))!.word)).toBe(true);
    expect(E.pressed({ k: 'foot' }, E.parse(rep({ b3: 0x08 }))!.word)).toBe(true);
    expect(E.pressed({ k: 'paddle' }, E.parse(rep({ b3: 0x20 }))!.word)).toBe(true);
    expect(E.pressed({ k: 'paddle' }, E.parse(rep({ b3: 0x10 }))!.word)).toBe(true);
    expect(E.lightOn({ k: 'led', l: 'red' }, E.OUT.red)).toBe(true);
    expect(E.lightOn({ k: 'led', l: 'orange' }, E.OUT.red)).toBe(false);
    expect(E.lightOn({ k: 'dial' }, E.OUT.dial)).toBe(true);
    expect(E.lightOn({ k: 'backlight' }, E.OUT.backlight)).toBe(true);
  });

  it('places keys 1–5, 6–10 in rows, 11 and 12 under them, the dial between, 13 below left of it under 11 and 14 right of it under 12', () => {
    const at = E.KEY_AT;
    expect([1, 2, 3, 4, 5].every((n) => at[n]!.y === at[1]!.y && (n === 1 || at[n]!.x > at[n - 1]!.x))).toBe(true);
    expect([6, 7, 8, 9, 10].every((n) => at[n]!.y > at[1]!.y && at[n]!.x === at[n - 5]!.x)).toBe(true);
    expect(at[11]!.x < E.DIAL_AT.x && at[12]!.x > E.DIAL_AT.x && at[11]!.y > at[6]!.y).toBe(true);
    expect(at[13]!.x === at[11]!.x && at[14]!.x === at[12]!.x && at[13]!.y > E.DIAL_AT.y && at[13]!.y === at[14]!.y).toBe(true);
    // Each LED right above its knob.
    (['green', 'red', 'orange'] as const).forEach((l, i) => expect(E.LED_AT[l].x === E.KNOB_AT[i]!.x && E.LED_AT[l].y < E.KNOB_AT[i]!.y).toBe(true));
    expect(new Set(Object.values(at).map((p) => `${p.x},${p.y}`)).size).toBe(14);
    expect(E.partId({ k: 'key', n: 3 })).toBe('key3');
  });

  it('follows what comes in, and tells whoever watches', () => {
    const l = new E.Live();
    let n = 0;
    const off = l.subscribe(() => n++);
    const r = E.parse(rep({ b1: 0x02, knobs: [1, 0, 0], dial: 8 }))!;
    l.feed(r.word, E.events(r, 0), 'browser', 0);
    expect(l.s).toMatchObject({ word: 2, knobs: [1, 0, 0], dial: 8, last: { i: 0, delta: 1 }, source: 'browser' });
    l.feed(r.word, E.events(E.parse(rep({ b1: 0x02, knobs: [1, 0, 0] }))!, 2), 'browser', 100);
    expect(l.s.last).toEqual({ i: 0, delta: 2, at: 100 });
    // (an idle report changes nothing and draws nothing)
    const before = n;
    l.feed(2, [], 'browser', 200);
    expect(n).toBe(before);
    l.tune(40, 200);
    l.tune(-10, 300);
    expect(l.s.tuned).toEqual({ hz: 30, at: 300 });
    l.output(0x11);
    expect(l.s.out).toBe(0x11);
    l.gone();
    expect([l.s.word, l.s.out, l.s.source]).toEqual([0, 0, null]);
    off();
    expect(l.watched).toBe(false);
  });
});

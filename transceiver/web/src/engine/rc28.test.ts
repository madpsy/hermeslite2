import { describe, expect, it } from 'vitest';
import raw from './rc28.vectors.json?raw';
import * as R from './rc28';

const V = JSON.parse(raw) as {
  inputs: { name: string; hex: string; speed: number; direction: number; buttons: number }[];
  firmware: { hex: string; text: string };
  leds: { name: string; lit: (keyof R.Lights)[]; byte: number }[];
};
const fromHex = (s: string) => s.split(' ').map((h) => parseInt(h, 16));

describe('the RC-28 reports', () => {
  for (const v of V.inputs)
    it(`reads "${v.name}", numbered or not`, () => {
      const b = fromHex(v.hex);
      const want = { speed: v.speed, direction: v.direction, buttons: v.buttons };
      expect(R.parseReport(b)).toEqual(want);
      expect(R.parseReport(b.slice(1), 1)).toEqual(want);
    });

  it('refuses what is not a state report; reads the firmware answer', () => {
    const b = fromHex(V.inputs[1]!.hex);
    b[0] = 2;
    expect(R.parseReport(b)).toBeNull();
    expect(R.parseReport([1, 3, 0, 1])).toBeNull();
    expect(R.parseReport(null)).toBeNull();
    expect(R.parseFirmware(fromHex(V.firmware.hex))).toBe(V.firmware.text);
    expect(R.parseFirmware(fromHex(V.firmware.hex).slice(1), 2)).toBe(V.firmware.text);
    expect(R.parseFirmware(fromHex(V.inputs[1]!.hex))).toBeNull();
  });

  for (const l of V.leds)
    it(`the LED byte "${l.name}" is FlexRC-28's`, () => {
      expect(R.ledByte(Object.fromEntries(l.lit.map((k) => [k, true])))).toBe(l.byte);
      expect(Array.from(R.ledReport(l.byte).subarray(0, 3))).toEqual([1, l.byte, 0]);
    });

  it('the output reports are 32 bytes', () => {
    expect(R.ledReport(0).length).toBe(32);
    expect(Array.from(R.queryReport().subarray(0, 2))).toEqual([2, 0]);
  });
});

describe('the RC-28 dial and buttons', () => {
  it('ten counts a detent, the rest carried; a turn back spends the carry', () => {
    expect(R.takeDetents(23)).toEqual({ detents: 2, carry: 3 });
    expect(R.takeDetents(-23)).toEqual({ detents: -2, carry: -3 });
    const d = new R.Dial();
    d.feed({ speed: 7, direction: 1, buttons: 7 });
    expect(d.take()).toBe(0);
    d.feed({ speed: 5, direction: 1, buttons: 7 });
    expect(d.take()).toBe(1);
    d.feed({ speed: 4, direction: -1, buttons: 7 });
    expect(d.take()).toBe(0);
    expect(d.counts).toBe(-2);
  });

  it('button changes come out as downs and ups', () => {
    expect(R.buttonEvents(0x07, 0x06)).toEqual([{ c: 'btn', b: 'ptt', down: true }]);
    expect(R.buttonEvents(0x06, 0x03)).toEqual([
      { c: 'btn', b: 'ptt', down: false },
      { c: 'btn', b: 'f2', down: true },
    ]);
  });

  it('lights TX while keyed, Link as chosen (blinking while down), a held press flipping its LED', () => {
    const s = R.clean(null);
    const st = { keyed: true, connected: false, f1: true, f2: false, held: new Set<R.Button>(['f2']), blinkOn: false };
    expect(R.lights(s, st)).toEqual({ ptt: true, f1: true, f2: true, link: false });
    expect(R.lights(s, { ...st, blinkOn: true }).link).toBe(true);
    expect(R.lights({ ...s, link: 'connected' }, { ...st, blinkOn: true }).link).toBe(false);
    expect(R.lights({ ...s, holdFlash: false }, st).f2).toBe(false);
  });

  it('settings: defaults for nothing saved, kept bindings, nonsense refused', () => {
    expect(R.clean(null)).toEqual(R.DEFAULTS);
    const c = R.clean({ ptt: 'toggle', f1: null, f2: { t: 'action', id: 'mute' }, f1Led: 'tx', link: 'x', dial: { t: 'volume' } });
    expect([c.ptt, c.f1, c.f2?.fn, c.f1Led, c.link, c.dial.fn]).toEqual(['toggle', null, 'mute', 'tx', 'blinkdown', 'audio.volume']);
  });
});

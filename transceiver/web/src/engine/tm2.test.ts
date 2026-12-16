import { describe, expect, it } from 'vitest';
import raw from './tm2.vectors.json?raw';
import * as F from './tm2';
import * as D from './tm2display';

// Reports and frames produced by Tmate2_C's own code (its bitfields, fonts and functions), not restated from it.
const REF = JSON.parse(raw) as { outputs: { name: string; hex: string }[]; inputs: { name: string; hex: string; main: number; e1: number; e2: number; pressed: number[] }[] };
const hex = (b: ArrayLike<number>) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join(' ');
const fromHex = (s: string) => s.split(' ').map((h) => parseInt(h, 16));
const ref = (name: string) => {
  const v = REF.outputs.find((o) => o.name === name);
  if (!v) throw new Error(`no reference frame "${name}"`);
  return v.hex;
};
// Tmate2_C writes 44 bytes: the frame without its unsent trans_time.
const wire = (f: F.Frame) => hex(f.subarray(0, 44));
const built = (fn: (f: F.Frame) => void) => {
  const f = F.newFrame();
  fn(f);
  return f;
};

describe('the TM-2 frame, byte for byte against Tmate2_C', () => {
  it('has the reference frames', () => expect(REF.outputs.length).toBeGreaterThanOrEqual(20));

  it('starts blank, as Tmate2_C does', () => expect(wire(F.newFrame())).toBe(ref('blank')));

  it("builds init_tmate2()'s first frame", () => {
    const f = built((x) => {
      F.setRgb(x, 0xff, 0xff, 0xff);
      F.displayMainNumber(x, 0);
      F.encoderSetup(x, 1, 100, 1000, 32, 64, 10);
      F.setField(x, 'hz', 1);
    });
    expect(wire(f)).toBe(ref('init'));
  });

  for (const n of [7074000, 14074000, 29999999, 198000, 500, -1234])
    it(`display_main_number(${n})`, () => expect(wire(built((x) => F.displayMainNumber(x, n)))).toBe(ref(`main ${n}`)));

  it('blanks past nine digits; 1 MHz keeps its dot', () => {
    expect(wire(built((x) => F.displayMainNumber(x, 1000000000)))).toBe(ref('main blank'));
    const f = built((x) => F.displayMainNumber(x, 1000000));
    expect([F.getField(f, 'dot1'), F.getField(f, 'dot2')]).toEqual([1, 1]);
  });

  for (const n of [-107, 42, 5]) it(`display_smeter_number(${n})`, () => expect(wire(built((x) => F.displaySmeterNumber(x, n)))).toBe(ref(`smeter ${n}`)));
  it('1000 blanks the S-meter digits', () => expect(wire(built((x) => F.displaySmeterNumber(x, 1000)))).toBe(ref('smeter blank')));

  for (const s of ['VOL   100', 'STEP 1K', 'HI  -2700', 'ABCDEFGHI', 'JKLMNOPQR', 'STUVWXYZ0'])
    it(`text "${s}" through the font table`, () => expect(wire(built((x) => F.displayMainText(x, s)))).toBe(ref(`text ${s}`)));

  it('sets the S-meter scale and S/W both ways', () => {
    expect(wire(built((x) => F.setSmeterGraph(x, true)))).toBe(ref('smeter graph'));
    expect(wire(built((x) => F.setSmeterS(x, true)))).toBe(ref('smeter s on'));
    expect(wire(built((x) => F.setSmeterS(x, false)))).toBe(ref('smeter s off'));
  });

  it('puts backlight, contrast, encoder speeds, click and the LEDs where Tmate2_C does', () => {
    expect(wire(built((x) => (F.setRgb(x, 0x12, 0x34, 0x56), F.setField(x, 'contrast', 77))))).toBe(ref('rgb 123456 contrast 77'));
    expect(wire(built((x) => F.encoderSetup(x, 1, 2, 5, 32, 64, 10)))).toBe(ref('encoder 1 2 5 32 64'));
    expect(wire(built((x) => F.setField(x, 'click', 1)))).toBe(ref('click'));
    expect(wire(built((x) => F.setField(x, 'usb_led', 1)))).toBe(ref('usb led'));
    expect(wire(built((x) => F.setField(x, 'lock_led', 1)))).toBe(ref('lock led'));
  });

  it('sends the 43 bytes after the report ID, padded to a longer declared report', () => {
    const f = built((x) => F.displayMainNumber(x, 7074000));
    expect(hex(F.payload(f))).toBe(ref('main 7074000').split(' ').slice(1).join(' '));
    expect(F.payload(f, 64).length).toBe(64);
  });

  it('fills the bar from the left, clamped; refuses unknown fields', () => {
    const f = built((x) => F.setBars(x, 4));
    expect(F.BAR_FIELDS.map((b) => F.getField(f, b))).toEqual([1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    F.setBars(f, 99);
    expect(F.BAR_FIELDS.every((b) => F.getField(f, b) === 1)).toBe(true);
    expect(() => F.setField(F.newFrame(), 'nope', 1)).toThrow();
  });
});

describe('the TM-2 input report', () => {
  const ORDER: F.Button[] = ['f1', 'f2', 'f3', 'f4', 'f5', 'f6', 'main', 'e1', 'e2'];
  for (const v of REF.inputs)
    it(`reads "${v.name}" as Tmate2_C laid it out, numbered or not`, () => {
      const b = fromHex(v.hex);
      for (const r of [F.parseInput(b, 0), F.parseInput(b.slice(1), 1)]) {
        expect(r).not.toBeNull();
        expect([r!.main, r!.e1, r!.e2]).toEqual([v.main, v.e1, v.e2]);
        expect(ORDER.map((n) => (F.isDown(r!.buttons, n) ? 1 : 0))).toEqual(v.pressed);
      }
    });

  it('refuses what is not one; wraps positions the short way', () => {
    expect(F.parseInput(null)).toBeNull();
    expect(F.parseInput([1, 2, 3])).toBeNull();
    expect(F.parseInput([2, 0, 0, 0, 0, 0, 0, 0xff, 1])).toBeNull();
    expect(F.encoderDelta(65535, 1)).toBe(2);
    expect(F.encoderDelta(1, 65535)).toBe(-2);
  });

  it('turns reports into events: the main knob clockwise positive (it counts up anticlockwise)', () => {
    const idle = { main: 100, e1: 0, e2: 0, buttons: F.BUTTONS_IDLE };
    expect(F.events({ ...idle, main: 97 }, idle)).toEqual([{ c: 'turn', knob: 'main', delta: 3 }]);
    expect(F.events({ ...idle, e1: 2 }, idle)).toEqual([{ c: 'turn', knob: 'e1', delta: 2 }]);
    expect(F.events({ ...idle, buttons: F.BUTTONS_IDLE & ~(1 << 8) }, idle)).toEqual([{ c: 'btn', b: 'e1', down: true }]);
  });
});

describe('what the TM-2 shows', () => {
  const rx: D.View = { up: true, hz: 14074000, mode: 'USB', stepHz: 1000, dbm: -73, snr: 20, squelchOn: false, squelchOpen: false, muted: false, locked: false, vfo: 'A', nr: true, nb: false, anf: false, rit: false, xit: false, split: false, tx: null };
  const ui: D.Ui = { e1: 'vol', e2: 'high' };
  const s = D.clean(null);

  it('receiving: frequency with the step digit underlined, mode, S9 on the bar, dBm, RX, VFO A, E1 VOL and E2 HIGH, green', () => {
    const f = D.render(rx, s, ui);
    const main = F.newFrame();
    F.displayMainNumber(main, 14074000);
    for (let p = 1; p <= 9; p++) expect([F.getField(f, `main_${p}l`), F.getField(f, `main_${p}r`)]).toEqual([F.getField(main, `main_${p}l`), F.getField(main, `main_${p}r`)]);
    expect(F.getField(f, 'underline_4')).toBe(1);
    expect(F.getField(f, 'usb')).toBe(1);
    expect(F.BAR_FIELDS.filter((b) => F.getField(f, b)).length).toBe(9);
    expect(F.getField(f, 'dbm')).toBe(1);
    expect(F.getField(f, 'smeter_db_minus')).toBe(1);
    expect(['rx', 'tx', 'vfo', 'a', 'b', 'nr2', 'e1', 'e2', 'vol', 'high', 's', 'w'].map((n) => F.getField(f, n))).toEqual([1, 0, 1, 1, 0, 1, 1, 1, 1, 1, 1, 0]);
    expect([F.getField(f, 'rgb_red'), F.getField(f, 'rgb_green'), F.getField(f, 'rgb_blue')]).toEqual(D.COLOURS.green);
  });

  it('transmitting: TX, the bar as power (W lit), watts in the digits, the TX frequency in split, red; amber over the SWR limit', () => {
    const t: D.TxView = { fwdW: 2.5, swr: 1.3, fullW: 5, tune: false, txHz: 14076000 };
    const f = D.render({ ...rx, split: true, tx: t }, s, ui);
    expect([F.getField(f, 'tx'), F.getField(f, 'rx'), F.getField(f, 'w'), F.getField(f, 's'), F.getField(f, 'xit')]).toEqual([1, 0, 1, 0, 1]);
    expect(F.BAR_FIELDS.filter((b) => F.getField(f, b)).length).toBe(8);
    const want = F.newFrame();
    F.displaySmeterNumber(want, 3);
    expect(F.getField(f, 'smeter_1l')).toBe(F.getField(want, 'smeter_1l'));
    const m = F.newFrame();
    F.displayMainNumber(m, 14076000);
    expect(F.getField(f, 'main_4l')).toBe(F.getField(m, 'main_4l'));
    expect(F.getField(f, 'underline_4')).toBe(0);
    expect(D.backlight({ ...rx, tx: t }, s)).toEqual(D.COLOURS.red);
    expect(D.backlight({ ...rx, tx: { ...t, swr: 3 } }, s)).toEqual(D.COLOURS.amber);
    expect(D.backlight({ ...rx, tx: { ...t, tune: true } }, s)).toEqual(D.COLOURS.blue);
    expect(D.txText({ ...t, show: 'swr' })).toBe('SWR   1.3');
    expect(D.txText(t)).toBe('PWR  2.5W');
  });

  it('a popup takes the main display; TUNE LOCK lights the red LED; down: ERR, the green LED blinks, the backlight dims', () => {
    const f = D.render({ ...rx, locked: true }, s, { ...ui, popup: 'VOL    45' });
    expect(F.getField(f, 'lock_led')).toBe(1);
    expect(F.getField(f, 'hz')).toBe(0);
    const d0 = D.render({ ...rx, up: false }, s, { ...ui, blinkOn: false });
    expect([F.getField(d0, 'err'), F.getField(d0, 'usb_led'), F.getField(d0, 'rgb_green')]).toEqual([1, 0, 64]);
  });

  it('keeps settings in range and pages known', () => {
    const c = D.clean({ rx: 'pink', contrast: 900, e1: ['nope', 'drv', 'drv'], swrWarn: 'x' });
    expect([c.rx, c.contrast, c.e1, c.swrWarn]).toEqual(['green', 255, ['drv'], D.DEFAULTS.swrWarn]);
    expect(D.stepDigit(500)).toBe(3);
    expect(D.stepDigit(1000)).toBe(4);
    expect(D.bars(-73, 14e6)).toBe(9);
    expect(D.bars(-13, 14e6)).toBe(15);
    expect(D.bars(-93, 50e6)).toBe(9);
  });

  it("each page's function is in the catalogue", async () => {
    const Cat = await import('./catalogue');
    for (const p of [...D.E1_PAGES, ...D.E2_PAGES]) expect(Cat.fnOf(p.fn)?.param, p.fn).toBeTruthy();
  });

  it('the Display test steps through every group, the transmit ones among them', () => {
    expect(D.TEST_GROUPS.some((g) => g.fields.includes('mw_w') && g.fields.includes('drv'))).toBe(true);
    const f = D.testFrame(D.TEST_GROUPS.findIndex((g) => g.fields.includes('mw_w')));
    expect(['tx', 'drv', 'w', 'mw_w', 'mw_m', 'xit'].every((n) => F.getField(f, n) === 1)).toBe(true);
    const red = D.testFrame(D.TEST_GROUPS.findIndex((g) => g.name === 'Backlight red'));
    expect(F.getField(red, 'rgb_red')).toBe(255);
    expect(F.getField(red, 'rgb_green')).toBe(0);
  });
});

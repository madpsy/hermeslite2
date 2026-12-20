// USB SDRs, the page's side: a device's options read (its controls drawn without knowing its kind), which are shown
// (`when`), its settings read and written with their types kept, its name and state in words, where a new receiver
// starts, what its badge says, and what's kept of a receiver on one.

import { describe, expect, it } from 'vitest';
import { create } from '@bufbuild/protobuf';
import { Mode, ReceiverParamsSchema, UsbCheckStep_State as Step, UsbDeviceSchema, UsbRxState_Phase as Phase, UsbRxStateSchema } from '../wire/gen/control_pb';
import * as U from './usbsdr';

/** An Airspy HF+'s options, as the server writes them. */
const HFPLUS = JSON.stringify({
  controls: [
    { id: 'agc', label: 'AGC', kind: 'toggle', default: true, help: "The HF+'s own gain control" },
    { id: 'low_threshold', label: 'AGC threshold', kind: 'select', choices: [{ value: false, label: 'High' }, { value: true, label: 'Low' }], default: false, when: ['agc', true] },
    { id: 'att_db', label: 'Attenuator', kind: 'select', choices: [0, 6, 12, 18, 24, 30, 36, 42, 48].map((d) => ({ value: d, label: `${d} dB` })), default: 0, when: ['agc', false] },
    { id: 'preamp', label: 'Preamp', kind: 'toggle', default: false, help: '+6 dB ahead of the ADC' },
  ],
  lo_hz: 9000,
  hi_hz: 260e6,
  max_span_hz: 912000,
  note: 'Its firmware is older than R6: R6 takes it to 1180 kHz at once',
});

describe('a device’s options', () => {
  it('read as its kind describes them: each control, its range, its widest span, its note', () => {
    const o = U.optionsOf(HFPLUS)!;
    expect(o.controls.map((c) => [c.id, c.kind, c.default])).toEqual([
      ['agc', 'toggle', true],
      ['low_threshold', 'select', false],
      ['att_db', 'select', 0],
      ['preamp', 'toggle', false],
    ]);
    expect(o.controls[1]!.when).toEqual(['agc', true]);
    expect(o.controls[2]!.choices.slice(0, 2)).toEqual([
      { value: 0, label: '0 dB' },
      { value: 6, label: '6 dB' },
    ]);
    expect([o.loHz, o.hiHz, o.maxSpanHz]).toEqual([9000, 260e6, 912000]);
    expect(o.note).toContain('R6');
    expect(o.controls[0]!.help).toBe("The HF+'s own gain control");
  });
  it('a range with its limits, step and unit; what isn’t understood left out', () => {
    const o = U.optionsOf(
      JSON.stringify({
        controls: [
          { id: 'if_gain', label: 'IF gain', kind: 'range', min: 20, max: 59, step: 1, unit: 'dB', default: 40 },
          { id: 'x', kind: 'dial' },
          { label: 'no id', kind: 'toggle' },
          { id: 'empty', kind: 'select', choices: [] },
          { id: 'antenna', label: 'Antenna', kind: 'select', choices: [{ value: 'A', label: 'A' }, { value: 'B', label: 'B' }, { value: { no: 1 } }], default: 'A' },
        ],
        lo_hz: 1000,
        hi_hz: 2e9,
        max_span_hz: 6.5e6,
      }),
    )!;
    expect(o.controls.map((c) => c.id)).toEqual(['if_gain', 'antenna']);
    expect(o.controls[0]).toMatchObject({ min: 20, max: 59, step: 1, unit: 'dB', default: 40 });
    expect(o.controls[1]!.choices).toHaveLength(2);
    expect(o.note).toBe('');
  });
  it('none for an unplugged one (no options), or what isn’t JSON', () => {
    expect(U.optionsOf('')).toBeNull();
    expect(U.optionsOf('{')).toBeNull();
    expect(U.optionsOf('[1]')).toBeNull();
  });
});

describe('its settings', () => {
  const o = U.optionsOf(HFPLUS)!;
  it('shown by `when`: the AGC threshold with the AGC on, the attenuator with it off', () => {
    expect(U.shownControls(o.controls, {}).map((c) => c.id)).toEqual(['agc', 'low_threshold', 'preamp']);
    expect(U.shownControls(o.controls, { agc: false }).map((c) => c.id)).toEqual(['agc', 'att_db', 'preamp']);
    // (strict: a string "false" isn't false)
    expect(U.shownControls(o.controls, { agc: 'false' }).map((c) => c.id)).toEqual(['agc', 'preamp']);
  });
  it('read: as set, else the default; only scalars', () => {
    const s = U.settingsOf('{"agc":false,"att_db":12,"junk":{"a":1},"list":[1]}');
    expect(s).toEqual({ agc: false, att_db: 12 });
    expect(U.valueOf(s, o.controls[2]!)).toBe(12);
    expect(U.valueOf(s, o.controls[3]!)).toBe(false);
    expect(U.settingsOf('')).toEqual({});
    expect(U.settingsOf('nope')).toEqual({});
    expect(U.settingsOf('[true]')).toEqual({});
  });
  it('written whole: every control’s value (the controls’ ids only), each with its type', () => {
    const json = U.settingsJson(o.controls, { agc: false, att_db: 18, stale: 'x' });
    expect(json).toBe('{"agc":false,"low_threshold":false,"att_db":18,"preamp":false}');
    // (a round trip keeps them: numbers numbers, booleans booleans)
    const back = U.settingsOf(json);
    expect(typeof back.att_db).toBe('number');
    expect(typeof back.low_threshold).toBe('boolean');
    expect(U.settingsJson(o.controls, back)).toBe(json);
    const ant = U.optionsOf(JSON.stringify({ controls: [{ id: 'antenna', kind: 'select', choices: [{ value: 'A', label: 'A' }, { value: 'B', label: 'B' }], default: 'A' }] }))!;
    expect(U.settingsJson(ant.controls, { antenna: 'B' })).toBe('{"antenna":"B"}');
  });
  it('a select’s choice found by its value, its type and all', () => {
    expect(U.choiceIndex(o.controls[2]!, 12)).toBe(2);
    expect(U.choiceIndex(o.controls[2]!, '12')).toBe(-1);
    expect(U.choiceIndex(o.controls[1]!, true)).toBe(1);
  });
  it('a range’s value held to its limits and step', () => {
    const c = { id: 'g', label: 'g', kind: 'range' as const, choices: [], min: 20, max: 59, step: 1, unit: 'dB', default: 40, help: '' };
    expect([U.rangeValue(c, '33.4'), U.rangeValue(c, '70'), U.rangeValue(c, '3'), U.rangeValue(c, 'x')]).toEqual([33, 59, 20, 40]);
    expect(U.rangeValue({ ...c, min: 0, max: 1, step: 0.1 }, '0.33')).toBe(0.3);
  });
});

describe('a device in words', () => {
  const d = (o: Parameters<typeof create<typeof UsbDeviceSchema>>[1] = {}) => create(UsbDeviceSchema, { key: 'sdrplay:223408D934:1', kind: 'sdrplay', model: 'RSPduo', serial: '223408D934', tuner: 1, present: true, ...o });
  it('its name: as saved, else its model and serial (and an RSPduo’s tuner)', () => {
    expect(U.nameOf(d())).toBe('RSPduo 223408D934 tuner 1');
    expect(U.nameOf(d({ tuner: 0 }))).toBe('RSPduo 223408D934');
    expect(U.nameOf(d({ label: '  Loft  ' }))).toBe('Loft');
    expect(U.modelLine(d())).toBe('SDRplay RSPduo · 223408D934 · tuner 1');
    expect(U.modelLine(d({ kind: 'airspyhf', model: 'Airspy HF+', serial: '3b52', tuner: 0 }))).toBe('Airspy HF+ · 3b52');
  });
  it('its state: open here, plugged in, in use by another program, not plugged in; why it can’t be listened on', () => {
    expect([d(), d({ inUse: true }), d({ ours: true, inUse: true }), d({ present: false })].map((x) => U.STATE_TEXT[U.stateOf(x)])).toEqual([
      'plugged in',
      'in use by another program',
      'open here',
      'not plugged in',
    ]);
    expect(U.listenReason(d())).toBe('');
    expect(U.listenReason(d({ ours: true }))).toBe('');
    expect(U.listenReason(d({ inUse: true }))).toBe('In use by another program: close that first');
    expect(U.listenReason(d({ present: false }))).toBe('Not plugged in');
  });
  it('those to choose for a new receiver: plugged in, in use elsewhere last', () => {
    const l = U.listable([d({ key: 'a', inUse: true }), d({ key: 'b', present: false }), d({ key: 'c' }), d({ key: 'e', ours: true })]);
    expect(l.map((x) => x.key)).toEqual(['c', 'e', 'a']);
  });
  it('a check step in a word; a kind’s name', () => {
    expect([Step.OK, Step.FAIL, Step.SKIP, Step.WARN].map((s) => U.STEP_TEXT[s])).toEqual(['ok', 'failed', 'skipped', 'warning']);
    expect([U.kindName('sdrplay'), U.kindName('airspyhf'), U.kindName('other')]).toEqual(['SDRplay', 'Airspy HF+', 'other']);
  });
});

describe('a new receiver on one', () => {
  const hf = U.optionsOf(HFPLUS);
  it('on the selected receiver’s tuning when the device reaches it, else 20 m FT8, else its middle', () => {
    expect(U.startAt({ hz: 7.1e6, mode: Mode.LSB }, hf)).toEqual({ hz: 7.1e6, mode: Mode.LSB, same: true });
    expect(U.startAt({ hz: 430e6, mode: Mode.FM }, hf)).toEqual({ hz: 14.074e6, mode: Mode.USB, same: false });
    expect(U.startAt(null, hf)).toEqual({ hz: 14.074e6, mode: Mode.USB, same: false });
    expect(U.startAt(null, { controls: [], loHz: 60e6, hiHz: 260e6, maxSpanHz: 0, note: '' })).toEqual({ hz: 160e6, mode: Mode.USB, same: false });
    // (its range not known: anything)
    expect(U.startAt({ hz: 430e6, mode: Mode.FM }, null).same).toBe(true);
  });
});

describe('the receiver’s badge', () => {
  const st = (o: Parameters<typeof create<typeof UsbRxStateSchema>>[1] = {}) =>
    create(UsbRxStateSchema, { key: 'airspyhf:3b52', label: 'HF+', phase: Phase.LIVE, centerHz: 14.1e6, rate: 912e3, loHz: 13.7e6, hiHz: 14.5e6, gainDb: 32, receivers: 1, ...o });
  it('its state: opening, live, outside its window, trying again with a countdown, ended', () => {
    expect(U.phaseText(st({ phase: Phase.CONNECTING }), 0)).toBe('opening…');
    expect(U.phaseText(st(), 0)).toBe('live');
    expect(U.phaseText(st({ outside: true, message: 'outside 13.700–14.500 MHz: following B' }), 0)).toBe('outside its window');
    expect(U.phaseText(st({ phase: Phase.RETRYING, retryMs: 5000n, message: 'not plugged in' }), 1200)).toBe('trying again in 4 s: not plugged in');
    expect(U.phaseText(st({ phase: Phase.RETRYING, retryMs: 0n }), 1200)).toBe('trying again…');
    expect(U.phaseText(st({ phase: Phase.ENDED, message: 'unplugged' }), 0)).toBe('ended: unplugged');
    expect(['ok', 'warn', 'warn', 'wait', 'bad']).toEqual([st(), st({ overload: true }), st({ outside: true }), st({ phase: Phase.RETRYING }), st({ phase: Phase.ENDED })].map(U.phaseClass));
  });
  it('its window, gain, losses, who shares it; outside it, the server’s words', () => {
    expect(U.windowText(st())).toBe('14.100 MHz · 13.700–14.500 MHz · 912 kS/s');
    expect(U.windowText(st({ rate: 2e6 }))).toBe('14.100 MHz · 13.700–14.500 MHz · 2 MS/s');
    expect(U.windowText(st({ rate: 0 }))).toBe('');
    expect(U.gainText(31.96)).toBe('32.0 dB');
    expect([U.droppedText(0n), U.droppedText(1n), U.droppedText(12345n)]).toEqual(['', '1 sample dropped', '12,345 samples dropped']);
    expect([U.sharedText(1), U.sharedText(3)]).toEqual(['', 'shared by 3 receivers on this server']);
    expect(U.outsideText(st({ outside: true, message: 'outside its window: following B' }))).toBe('outside its window: following B');
    expect(U.outsideText(st({ outside: true }))).toContain('silent until tuned back into it');
    expect(U.outsideText(st())).toBe('');
  });
  it('its tooltip: all of it, a line each', () => {
    expect(U.badgeTitle(st({ overload: true, dropped: 40n, receivers: 2 }), 0).split('\n')).toEqual([
      'USB SDR: HF+',
      'live',
      'Window: 14.100 MHz · 13.700–14.500 MHz · 912 kS/s',
      'Gain: 32.0 dB',
      'Overload in the last second',
      '40 samples dropped',
      'shared by 2 receivers on this server',
      'Click for its details',
    ]);
  });
});

describe('kept for a reload', () => {
  const params = create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800, keepDuringTx: true });
  it('the device and every setting, back as they were', () => {
    const k = U.keptOf(create(UsbRxStateSchema, { key: 'sdrplay:223408D934:2', label: 'Duo 2' }), params);
    expect(k).toMatchObject({ key: 'sdrplay:223408D934:2', label: 'Duo 2' });
    expect(U.paramsOf(k)).toEqual(params);
    expect(U.cleanKept([k])).toEqual([k]);
  });
  it('what doesn’t make sense left out', () => {
    expect(U.cleanKept('x')).toBeUndefined();
    const ok = { key: 'airspyhf:3b52', label: 'HF+', params: 'CICAoKcE' };
    expect(U.cleanKept([ok, { ...ok, key: 'no key' }, { ...ok, key: '' }, { ...ok, params: '' }, null, { ...ok, label: 'x'.repeat(80) }])).toEqual([ok, { ...ok, label: 'x'.repeat(60) }]);
    expect(U.paramsOf({ ...ok, params: '!!' })).toBeNull();
    expect(U.paramsOf({ ...ok, params: U.keptOf(create(UsbRxStateSchema, {}), create(ReceiverParamsSchema, { freqMhz: 0n, mode: Mode.USB })).params })).toBeNull();
  });
});

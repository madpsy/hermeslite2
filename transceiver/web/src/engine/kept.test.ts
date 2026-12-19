import { at, filled, leaves } from '../test/fill';
import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { DivAuto, DivRef, DivSource, Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';
import * as S from './kept';
import * as D from './diversity';

const mem = () => {
  const m = new Map<string, string>();
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), m };
};

const none: S.Now = { receivers: {}, mix: {}, locked: {}, selectedRx: null, txRx: null, track: null, rxGain: null };

const rx = (hz: number, mode: Mode, extra = {}) => ({ params: create(ReceiverParamsSchema, { freqMhz: BigInt(hz * 1000), mode, lowHz: 100, highHz: 2800, ...extra }) });

describe('the station kept between visits', () => {
  it('keeps every receiver setting, the mix, locks, the selection and the transmitter', () => {
    const s = mem();
    const receivers = {
      7: rx(7_074_000, Mode.USB),
      3: rx(14_230_000, Mode.USB, { agc: { speed: 2, hangMs: 400 }, nb: { kind: 1, level: 60 }, squelch: { on: true, snrDb: 12 } }),
    };
    const snap = S.snapshot({ receivers, mix: { 7: { level: 0.5, pan: -1, mute: true, solo: false } }, locked: { 3: true }, selectedRx: 7, txRx: 3, track: null, rxGain: null }, 42);
    S.save(s, 'aa:bb', snap);
    const back = S.load(s, 'aa:bb')!;
    expect(back.receivers).toHaveLength(2);
    // in id order: A is 3, B is 7
    const a = S.paramsOf(back.receivers[0]!)!;
    expect(Number(a.freqMhz) / 1000).toBe(14_230_000);
    expect([a.agc?.speed, a.agc?.hangMs]).toEqual([2, 400]);
    expect([a.nb?.kind, a.nb?.level]).toEqual([1, 60]);
    expect([a.squelch?.on, a.squelch?.snrDb]).toEqual([true, 12]);
    expect(back.receivers[0]!.locked).toBe(true);
    expect(back.receivers[1]!.strip).toEqual({ level: 0.5, pan: -1, mute: true, solo: false });
    expect(back.selected).toBe(1);
    expect(back.tx).toBe(0);
    expect(S.load(s, 'cc:dd')).toBeNull();
  });

  it('never saves an empty station over a kept one, and drops what is broken', () => {
    const s = mem();
    S.save(s, 'r', S.snapshot({ ...none, receivers: { 1: rx(14_074_000, Mode.USB) }, selectedRx: 1 }, 1));
    S.save(s, 'r', S.snapshot(none, 2));
    expect(S.load(s, 'r')?.receivers).toHaveLength(1);
    s.setItem('hl2trx.rxs.r', JSON.stringify({ receivers: [{ params: '!!!' }, { params: 5 }], selected: 9 }));
    expect(S.load(s, 'r')).toBeNull();
    s.setItem('hl2trx.rxs.r', '{nope');
    expect(S.load(s, 'r')).toBeNull();
  });
});

describe('every receiver setting is remembered', () => {
  // Every field of ReceiverParams, nested ones too, set to something other than its default, through a save and
  // a load: a field added to the schema later is covered without any change here.
  it('each field comes back as it was saved', () => {
    const s = mem();
    const params = filled(ReceiverParamsSchema);
    S.save(s, 'r', S.snapshot({ ...none, receivers: { 1: { params } }, selectedRx: 1 }, 1));
    const back = S.paramsOf(S.load(s, 'r')!.receivers[0]!)!;
    let checked = 0;
    for (const p of leaves(ReceiverParamsSchema)) {
      expect(at(back, p), `${p} wasn't remembered`).toEqual(at(params, p));
      checked++;
    }
    expect(checked).toBeGreaterThan(30);
  });
});

describe('a receiver’s diversity settings are remembered', () => {
  it('kept with the receiver and restored with it, each setting as it was (explicit zeros too)', () => {
    const s = mem();
    const diversity = D.divParams(undefined, {
      on: true,
      source: DivSource.DIV_SELECT,
      auto: DivAuto.DIV_OFF,
      manual: true,
      manualGainDb: -4.5,
      manualPhaseDeg: 135,
      averagingS: 0.75, // (float32 on the wire: exact values here)
      reference: DivRef.B,
      targetOn: true,
      targetLowHz: 300,
      targetHighHz: 900,
      selectMarginDb: 5,
      selectHoldS: 1.5,
      selectDwellS: 0,
    });
    S.save(s, 'r', S.snapshot({ ...none, receivers: { 1: rx(7_074_000, Mode.USB, { diversity }) }, selectedRx: 1 }, 1));
    const back = S.paramsOf(S.load(s, 'r')!.receivers[0]!)!;
    expect(D.settingsOf(back.diversity)).toEqual(diversity);
    // (a receiver without them: off, the defaults)
    S.save(s, 'q', S.snapshot({ ...none, receivers: { 1: rx(7_074_000, Mode.USB) }, selectedRx: 1 }, 1));
    expect(D.settingsOf(S.paramsOf(S.load(s, 'q')!.receivers[0]!)!.diversity)).toEqual(D.DEFAULTS);
  });
});

describe('everything a snapshot holds comes back', () => {
  // A snapshot with every field set away from nothing: a load must give back the same, whole. A field added to
  // Saved later is covered without any change here.
  it('a full snapshot round-trips', () => {
    const s = mem();
    const snap = S.snapshot(
      {
        receivers: { 4: rx(7_074_000, Mode.USB), 9: rx(14_074_000, Mode.LSB), 12: rx(21_074_000, Mode.CWU) },
        mix: { 4: { level: 0.3, pan: 0.5, mute: true, solo: false }, 9: { level: 1.2, pan: -0.5, mute: false, solo: true }, 12: { level: 0.9, pan: 0, mute: false, solo: false } },
        locked: { 9: true },
        selectedRx: 12,
        txRx: 9,
        track: { a: 4, b: 12, offset: 1500 },
        rxGain: { mode: 2, gainDb: 22 },
        decoders: { 9: { kind: 'ft', opts: { mode: 'ft4', depth: 3 }, lossless: false, shown: true, win: { x: 10, y: 20, w: 600, h: 500 } } },
        transcribe: { 12: { on: true, lang: 'de', shown: true, win: { x: 30, y: 40, w: 500, h: 400 } } },
      },
      77,
    );
    for (const [k, v] of Object.entries(snap)) expect(v, `${k} is empty in the snapshot: give it a value`).not.toBeNull();
    const dec = snap.receivers[1]!.decoder;
    expect(dec?.kind === 'ft' && dec.opts.mode).toBe('ft4');
    expect(snap.receivers[2]!.stt?.lang).toBe('de');
    S.save(s, 'r', snap);
    expect(S.load(s, 'r')).toEqual(snap);
  });
});

import { describe, expect, it } from 'vitest';
import { create } from '@bufbuild/protobuf';
import { Mode, UbersdrDescriptionSchema, UbersdrPublicSchema, UbersdrRxStateSchema, UbersdrRxState_Phase as Phase } from '../wire/gen/control_pb';
import * as U from './ubersdr';

const pub = (o: Record<string, unknown>) => create(UbersdrPublicSchema, { id: 'x', name: 'X', url: 'http://x', maxClients: 10, availableClients: 5, ...o } as never);

describe('the instance lists', () => {
  const home = U.here('IO91wm')!;
  it('measures from the locator, else takes the list’s estimate', () => {
    const r = U.fromPublic(pub({ lat: 48.85, lon: 2.35 }), home);
    expect(r.path!.km).toBeGreaterThan(300);
    expect(r.path!.km).toBeLessThan(400);
    expect(r.path!.deg).toBeGreaterThan(100);
    expect(r.path!.deg).toBeLessThan(160);
    expect(U.fromPublic(pub({ distanceKm: 1234, bearingDeg: 90 }), null).path).toEqual({ km: 1234, deg: 90 });
    // (no position at all, or 0,0: none)
    expect(U.fromPublic(pub({ lat: 0, lon: 0 }), home).path).toBeNull();
  });

  it('sorts best first, the unknown last either way', () => {
    const rows = [
      U.fromPublic(pub({ id: 'a', name: 'Alpha', snrDb: 20, lat: 51.5, lon: -1 }), home),
      U.fromPublic(pub({ id: 'b', name: 'bravo', snrDb: 35, lat: 40, lon: -74 }), home),
      U.fromPublic(pub({ id: 'c', name: 'Charlie' }), home),
    ];
    expect(U.sortRows(rows, { key: 'dist', desc: false }).map((r) => r.name)).toEqual(['Alpha', 'bravo', 'Charlie']);
    expect(U.sortRows(rows, { key: 'dist', desc: true }).map((r) => r.name)).toEqual(['bravo', 'Alpha', 'Charlie']);
    expect(U.sortRows(rows, { key: 'snr', desc: true }).map((r) => r.name)).toEqual(['bravo', 'Alpha', 'Charlie']);
    expect(U.sortRows(rows, { key: 'name', desc: false }).map((r) => r.name)).toEqual(['Alpha', 'bravo', 'Charlie']);
    expect(U.nextSort({ key: 'dist', desc: false }, 'free')).toEqual({ key: 'free', desc: true });
    expect(U.nextSort({ key: 'free', desc: true }, 'free')).toEqual({ key: 'free', desc: false });
    // unlimited sessions are the longest
    const s = [U.fromPublic(pub({ id: 'p', name: 'P', maxSessionTimeS: 3600 }), null), U.fromPublic(pub({ id: 'q', name: 'Q', maxSessionTimeS: 0 }), null)];
    expect(U.sortRows(s, { key: 'session', desc: true })[0]!.name).toBe('Q');
  });

  it('filters', () => {
    const rows = [
      U.fromPublic(pub({ id: 'a', name: 'Full one', availableClients: 0, country: 'Germany' }), null),
      U.fromPublic(pub({ id: 'b', name: 'Locked', passwordOnly: true, callsign: 'G4ABC' }), null),
      U.fromPublic(pub({ id: 'c', name: 'VHF', minHz: 50e6, maxHz: 54e6, gps: true }), null),
    ];
    const f = (x: Partial<U.Filter>) => U.filterRows(rows, { ...U.NO_FILTER, ...x }).map((r) => r.name);
    expect(f({ free: true })).toEqual(['Locked', 'VHF']);
    expect(f({ open: true })).toEqual(['Full one', 'VHF']);
    expect(f({ gps: true })).toEqual(['VHF']);
    expect(f({ text: 'g4abc' })).toEqual(['Locked']);
    expect(f({ text: 'germ one' })).toEqual(['Full one']);
    // a password-only one whose password is saved here is open to us
    expect(U.filterRows([{ ...rows[1]!, savedPassword: true }], { ...U.NO_FILTER, open: true })).toHaveLength(1);
  });
});

describe('a new receiver on an instance', () => {
  const d = create(UbersdrDescriptionSchema, { defaultFrequencyHz: 7.1e6, defaultMode: 'lsb', minHz: 10e3, maxHz: 30e6 });
  it('starts where the selected receiver is, when the instance tunes there', () => {
    expect(U.startAt({ hz: 14.074e6, mode: Mode.USB }, { minHz: 10e3, maxHz: 30e6 }, d)).toEqual({ hz: 14.074e6, mode: Mode.USB, same: true });
    expect(U.startAt({ hz: 144.3e6, mode: Mode.USB }, { minHz: 10e3, maxHz: 30e6 }, d)).toEqual({ hz: 7.1e6, mode: Mode.LSB, same: false });
    // (not I/Q: that's asked for on its own)
    expect(U.startAt({ hz: 7e6, mode: Mode.IQ }, { minHz: 10e3, maxHz: 30e6 }, d).same).toBe(false);
    expect(U.startAt(null, { minHz: 10e3, maxHz: 30e6 }, undefined)).toEqual({ hz: 14.074e6, mode: Mode.USB, same: false });
    expect(U.modeOf('CWL')).toBe(Mode.CWL);
    expect(U.modeOf('nfm')).toBe(Mode.FM);
  });
});

describe('a receiver’s state', () => {
  const st = (o: Record<string, unknown>) => create(UbersdrRxStateSchema, { phase: Phase.LIVE, label: 'X', ...o } as never);
  it('counts down to the first limit', () => {
    expect(U.nextEnd(st({ endsMs: 5000n, dailyEndsMs: 9000n }))).toEqual({ at: 5000, what: 'session' });
    expect(U.nextEnd(st({ endsMs: 9000n, dailyEndsMs: 5000n }))).toEqual({ at: 5000, what: 'daily' });
    expect(U.nextEnd(st({}))).toBeNull();
    expect(U.nextEnd(st({ endsMs: 5000n, phase: Phase.ENDED }))).toBeNull();
    expect(U.phaseText(st({ endsMs: BigInt(60_000 + 125_000), latencyMs: 40 }), 60_000)).toBe('live · 40 ms · 2 min 5 s left');
    expect(U.phaseText(st({ dailyEndsMs: BigInt(3_600_000 + 4_000_000) }), 3_600_000)).toBe('live · 1 h 06 min left today');
    expect(U.phaseText(st({ bypassed: true, iq: true }), 0)).toBe('I/Q · no limits');
    expect(U.phaseText(st({ phase: Phase.RETRYING, message: 'connection reset', retryMs: 7000n }), 2000)).toBe('trying again in 5 s: connection reset');
    expect(U.phaseText(st({ phase: Phase.ENDED, message: 'its session time ran out (60 min a session)' }), 0)).toBe('its session time ran out (60 min a session)');
    expect(U.phaseText(st({ phase: Phase.CHECK, message: 'wants a quick human check first' }), 0)).toBe('wants a quick human check first');
    expect(U.checkUrl(st({ phase: Phase.CHECK, checkUrl: 'https://sdr.example/human?c=x' }))).toBe('https://sdr.example/human?c=x');
    expect(U.checkUrl(st({ phase: Phase.CHECK, checkUrl: 'javascript:alert(1)' }))).toBeNull();
    expect(U.checkUrl(st({ checkUrl: 'https://sdr.example/human?c=x' }))).toBeNull();
  });

  it('warns before the idle limit', () => {
    expect(U.idleWarning(st({ sessionTimeoutS: 300, idleEndsMs: 100_000n }), 50_000)).toBeNull();
    expect(U.idleWarning(st({ sessionTimeoutS: 300, idleEndsMs: 100_000n }), 75_500)).toBe(25);
    expect(U.idleWarning(st({ sessionTimeoutS: 0, idleEndsMs: 100_000n }), 99_000)).toBeNull();
  });
});

describe('what’s kept', () => {
  it('cleans what comes back', () => {
    expect(U.cleanKept('x')).toBeUndefined();
    const k = U.cleanKept([
      { instanceId: 3, hz: 7074000, mode: 1, lowHz: 100, highHz: 2800, margin: 99 },
      { instanceId: 0, url: 'javascript:alert(1)', hz: 7074000 },
      { instanceId: 0, url: 'http://sdr.example', hz: 0 },
      { instanceId: 0, url: 'https://sdr.example', hz: 14e6, mode: 42, label: 'x'.repeat(100) },
    ])!;
    expect(k).toHaveLength(2);
    expect(k[0]!.margin).toBe(60);
    expect(k[1]!.mode).toBe(Mode.USB);
    expect(k[1]!.label).toHaveLength(60);
    // a receiver kept in RADE comes back in RADE
    expect(U.cleanKept([{ instanceId: 3, hz: 14236000, mode: Mode.RADE }])![0]!.mode).toBe(Mode.RADE);
  });

  it('maps the I/Q quality slider, lossless past its end', () => {
    expect(U.marginOfSlider(61)).toBe(0);
    expect(U.marginOfSlider(15)).toBe(15);
    expect(U.sliderOfMargin(0)).toBe(61);
    expect(U.marginText(0)).toBe('lossless');
  });
});

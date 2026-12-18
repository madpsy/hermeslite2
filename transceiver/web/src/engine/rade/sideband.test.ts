import { describe, expect, it } from 'vitest';
import { follow, lsbFor, onSide, radeLsb, sided } from './sideband';
import { Mode, type ClientMessage, type ReceiverParams } from '../../wire/gen/control_pb';

const mhz = (hz: number) => BigInt(hz * 1000);
const upd = (receiverId: number, params: Partial<ReceiverParams>) => ({ case: 'receiverUpdate', value: { receiverId, params } }) as unknown as ClientMessage['msg'];
const pb = (m: ClientMessage['msg']) => (m.value as { params: ReceiverParams }).params;

describe('RADE’s sideband', () => {
  it('is FreeDV’s: LSB below 10 MHz but 60 m, USB above', () => {
    for (const hz of [1_870_000, 3_643_000, 7_177_000, 5_249_000, 5_451_000, 9_999_999]) expect(radeLsb(hz), `${hz}`).toBe(true);
    for (const hz of [5_250_000, 5_403_500, 5_450_000, 10_000_000, 14_236_000, 28_330_000, 10_489_640_000]) expect(radeLsb(hz), `${hz}`).toBe(false);
    expect(onSide(100, 3000, true)).toEqual([-3000, -100]);
    expect(onSide(-3000, -100, false)).toEqual([100, 3000]);
    expect(onSide(-3000, -100, true)).toEqual([-3000, -100]);
    expect(onSide(1050, 1950, false)).toEqual([1050, 1950]);
  });

  it('puts a RADE receiver’s passband on its side in every change, and leaves the rest alone', () => {
    const rx: Record<number, Partial<ReceiverParams>> = { 0: { mode: Mode.RADE, freqMhz: mhz(14_236_000), lowHz: 100, highHz: 3000 }, 1: { mode: Mode.USB, freqMhz: mhz(7_074_000), lowHz: 100, highHz: 3000 } };
    const cur = (id: number) => rx[id] as ReceiverParams | undefined;
    const same = (h: number) => h;
    // tuned down to 40 m: the passband goes with the frequency, in the one update
    expect(pb(sided(upd(0, { freqMhz: mhz(7_177_000) }), cur, same))).toMatchObject({ freqMhz: mhz(7_177_000), lowHz: -3000, highHz: -100 });
    // on its side already: the message itself
    const m = upd(0, { freqMhz: mhz(14_240_000) });
    expect(sided(m, cur, same)).toBe(m);
    // a width chosen (built for USB) at 40 m
    rx[0] = { ...rx[0], freqMhz: mhz(7_177_000), lowHz: -3000, highHz: -100 };
    expect(pb(sided(upd(0, { lowHz: 1050, highHz: 1950 }), cur, same))).toMatchObject({ lowHz: -1950, highHz: -1050 });
    // into RADE from USB at 40 m (modeParams' passband is USB's)
    expect(pb(sided(upd(1, { mode: Mode.RADE, lowHz: 100, highHz: 3000 }), cur, same))).toMatchObject({ mode: Mode.RADE, lowHz: -3000, highHz: -100 });
    // other modes, other messages: untouched
    const u = upd(1, { lowHz: -2800, highHz: -100 });
    expect(sided(u, cur, same)).toBe(u);
    const d = { case: 'receiverDelete', value: { receiverId: 0 } } as unknown as ClientMessage['msg'];
    expect(sided(d, cur, same)).toBe(d);
    // a new receiver in RADE at 80 m
    const c = { case: 'receiverCreate', value: { clientRef: 1n, params: { mode: Mode.RADE, freqMhz: mhz(3_643_000), lowHz: 100, highHz: 3000 } } } as unknown as ClientMessage['msg'];
    expect(pb(sided(c, cur, same))).toMatchObject({ lowHz: -3000, highHz: -100 });
    // the RF dial decides: a 2 m transverter's 28 MHz IF is USB, and so is 144 MHz
    expect(pb(sided(upd(0, { freqMhz: mhz(28_300_000) }), cur, (h) => h + 116e6))).toMatchObject({ lowHz: 100, highHz: 3000 });
  });

  it('a station gone to on the side it says, while the receiver stays near it', () => {
    const rx: Record<number, Partial<ReceiverParams>> = { 0: { mode: Mode.RADE, freqMhz: mhz(7_177_000), lowHz: -3000, highHz: -100 } };
    const cur = (id: number) => rx[id] as ReceiverParams | undefined;
    // a FreeDV 3 station on USB at 7177 in V1, where V1's rule is LSB
    follow(0, 7_177_000, 'USB');
    expect(pb(sided(upd(0, { freqMhz: mhz(7_177_000) }), cur, (h) => h, 1))).toMatchObject({ lowHz: 100, highHz: 3000 });
    // (another receiver keeps the rule)
    expect(lsbFor(1, 7_177_000, 1)).toBe(true);
    // centring its offset keeps it
    rx[0] = { ...rx[0], lowHz: 100, highHz: 3000 };
    const near = upd(0, { freqMhz: mhz(7_177_040) });
    expect(sided(near, cur, (h) => h, 1)).toBe(near);
    // tuned away: the rule again, and back on the station too
    expect(pb(sided(upd(0, { freqMhz: mhz(7_180_000) }), cur, (h) => h, 1))).toMatchObject({ lowHz: -3000, highHz: -100 });
    expect(lsbFor(0, 7_177_000, 1)).toBe(true);
    // LSB said in V2; nothing said: the rule
    follow(0, 7_177_000, 'LSB');
    expect(lsbFor(0, 7_177_000, 2)).toBe(true);
    follow(0, 7_177_000, '');
    expect(lsbFor(0, 7_177_000, 2)).toBe(false);
  });

  it('the operator’s side over the rule and over a station’s', () => {
    const rx: Record<number, Partial<ReceiverParams>> = { 0: { mode: Mode.RADE, freqMhz: mhz(14_236_000), lowHz: 100, highHz: 3000 } };
    const cur = (id: number) => rx[id] as ReceiverParams | undefined;
    expect(pb(sided(upd(0, { freqMhz: mhz(14_240_000) }), cur, (h) => h, 2, 'lsb'))).toMatchObject({ lowHz: -3000, highHz: -100 });
    follow(0, 7_177_000, 'LSB');
    expect(lsbFor(0, 7_177_000, 1, 'usb')).toBe(false);
    expect(lsbFor(0, 7_177_000, 1, 'auto')).toBe(true);
    follow(0, 0, '');
    expect([lsbFor(0, 3_643_000, 1, 'auto'), lsbFor(0, 3_643_000, 2, 'auto'), lsbFor(0, 3_643_000, 2, 'lsb')]).toEqual([true, false, true]);
  });

  it('V2 is USB everywhere, as FreeDV 3 sends it', () => {
    for (const hz of [1_867_000, 3_640_000, 5_403_500, 7_174_000, 14_236_000]) expect(radeLsb(hz, 2), `${hz}`).toBe(false);
    const rx: Record<number, Partial<ReceiverParams>> = { 0: { mode: Mode.RADE, freqMhz: mhz(7_177_000), lowHz: -3000, highHz: -100 } };
    const cur = (id: number) => rx[id] as ReceiverParams | undefined;
    // a V1 receiver on 40 m's LSB: in V2, the same message puts it on USB
    expect(pb(sided(upd(0, { freqMhz: mhz(7_174_000) }), cur, (h) => h, 2))).toMatchObject({ lowHz: 100, highHz: 3000 });
    rx[0] = { ...rx[0], lowHz: 100, highHz: 3000 };
    const m = upd(0, { freqMhz: mhz(3_640_000) });
    expect(sided(m, cur, (h) => h, 2)).toBe(m);
    expect(pb(sided(m, cur, (h) => h, 1))).toMatchObject({ lowHz: -3000, highHz: -100 });
  });
});

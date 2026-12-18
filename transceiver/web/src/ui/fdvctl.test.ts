import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});
const h = vi.hoisted(() => ({ dials: {} as Record<number, number>, calls: [] as ((rx: number, call: string, snr: number, mode: string) => void)[] }));
vi.mock('./tunectl', () => ({ dialOf: (rx: number) => h.dials[rx] ?? 0 }));
vi.mock('../engine/rade/runs', async () => {
  const { create } = await import('zustand');
  return {
    onCall: (f: (rx: number, call: string, snr: number, mode: string) => void) => (h.calls.push(f), () => {}),
    useRade: create(() => ({ status: {}, version: 1 as 1 | 2 })),
    modeName: (v: 1 | 2) => (v === 2 ? 'RADEV2' : 'RADEV1'),
  };
});

import * as F from './fdvctl';
import * as R from '../engine/rade/runs';
import { useStore } from '../store';
import { Mode, type ClientMessage } from '../wire/gen/control_pb';

type Sent = Extract<ClientMessage['msg'], { case: 'freedvState' | 'freedvHeard' }>;

describe('FreeDV Reporter in the page', () => {
  it('watches while a receiver is in RADE, reports its dial, shown or hidden, and only what changed', () => {
    const sent: Sent[] = [];
    const rx = (mode: Mode, highHz = 3000) => ({ params: { mode, highHz } }) as never;
    useStore.setState({ connected: false, receivers: {}, selectedRx: null, send: (m: ClientMessage['msg']) => (sent.push(m as Sent), 1) } as never);
    F.start();
    const states = () => sent.filter((m) => m.case === 'freedvState').map((m) => m.value as { watch: boolean; shown: boolean; freqHz: bigint; message: string; mode: string; sideband: string });
    // (not connected: nothing; connected with no receiver in RADE and the panel hidden: nothing)
    useStore.setState({ receivers: { 0: rx(Mode.USB) } } as never);
    useStore.setState({ connected: true } as never);
    expect(sent).toEqual([]);
    // a receiver into RADE
    h.dials[0] = 7_177_000;
    useStore.setState({ receivers: { 0: rx(Mode.RADE) } } as never);
    expect(states()).toMatchObject([{ watch: true, shown: true, freqHz: 7_177_000n, transmitting: false, message: '', mode: 'RADEV1', sideband: 'USB' }]);
    // (its passband below the carrier: LSB, said with the frequency)
    useStore.setState({ receivers: { 0: rx(Mode.RADE, -100) } } as never);
    expect(states().at(-1)).toMatchObject({ freqHz: 7_177_000n, sideband: 'LSB' });
    useStore.setState({ receivers: { 0: rx(Mode.RADE) } } as never);
    expect(states().at(-1)).toMatchObject({ sideband: 'USB' });
    F.sync();
    expect(states()).toHaveLength(3);
    // the selected receiver's, when it's in RADE; the first in RADE else
    h.dials[1] = 14_236_000;
    useStore.setState({ receivers: { 0: rx(Mode.RADE), 1: rx(Mode.RADE) }, selectedRx: 1 } as never);
    expect(states().at(-1)!.freqHz).toBe(14_236_000n);
    useStore.setState({ receivers: { 0: rx(Mode.RADE), 1: rx(Mode.USB) } } as never);
    expect(states().at(-1)!.freqHz).toBe(7_177_000n);
    // hidden, a message, shown again
    F.setShowUs(false);
    expect(states().at(-1)).toMatchObject({ watch: true, shown: false });
    F.setMessage('Listening');
    expect(states().at(-1)).toMatchObject({ shown: false, message: 'Listening' });
    F.setShowUs(true);
    expect(states().at(-1)).toMatchObject({ shown: true, message: 'Listening' });
    // a callsign read, and an empty one (in sync): to the server while watching
    h.calls.forEach((f) => f(0, 'F5NPK', 4, 'RADEV1'));
    expect(sent.at(-1)).toMatchObject({ case: 'freedvHeard', value: { callsign: 'F5NPK', snr: 4, mode: 'RADEV1' } });
    // V2: the station's mode said; what its decoder reads reported as V2's
    R.useRade.setState({ version: 2 });
    expect(states().at(-1)).toMatchObject({ shown: true, mode: 'RADEV2' });
    h.calls.forEach((f) => f(0, 'VE3/KG6AOV/MM', 2, 'RADEV2'));
    expect(sent.at(-1)).toMatchObject({ case: 'freedvHeard', value: { callsign: 'VE3/KG6AOV/MM', mode: 'RADEV2' } });
    R.useRade.setState({ version: 1 });
    expect(states().at(-1)).toMatchObject({ mode: 'RADEV1' });
    // reconnected: said again
    const n = states().length;
    useStore.setState({ connected: false } as never);
    useStore.setState({ connected: true } as never);
    expect(states()).toHaveLength(n + 1);
    // RADE left, the panel hidden: done, once, the list forgotten
    F.take({ connected: true, reporting: false, error: '', stations: [] } as never);
    useStore.setState({ receivers: { 0: rx(Mode.USB), 1: rx(Mode.USB) } } as never);
    expect(states().at(-1)).toMatchObject({ watch: false });
    expect(F.useFdv.getState().list).toBeNull();
    const m = sent.length;
    F.sync();
    h.calls.forEach((f) => f(0, 'DL6YJB', 2, 'RADEV1'));
    expect(sent).toHaveLength(m);
  });

  it('watches while its spots are on too', () => {
    expect([F.wanted(false, false, false), F.wanted(true, false, false), F.wanted(false, true, false), F.wanted(false, false, true)]).toEqual([false, true, true, true]);
    const sent: Sent[] = [];
    useStore.setState({ connected: true, receivers: {}, selectedRx: null, send: (m: ClientMessage['msg']) => (sent.push(m as Sent), 1) } as never);
    F.sync();
    useStore.setState({ spotCfg: { ...useStore.getState().spotCfg, freedv: true } } as never);
    expect(sent.at(-1)).toMatchObject({ case: 'freedvState', value: { watch: true, shown: false } });
    useStore.setState({ spotCfg: { ...useStore.getState().spotCfg, freedv: false } } as never);
    expect(sent.at(-1)).toMatchObject({ case: 'freedvState', value: { watch: false } });
  });

  it("the spots follow the list: every station with the source on, else those transmitting while in RADE, live", () => {
    const rx = (mode: Mode) => ({ params: { mode } }) as never;
    const st = (call: string, khz: number, transmitting: boolean) =>
      ({ callsign: call, grid: 'IO91', freqHz: BigInt(khz * 1000), mode: 'RADEV1', transmitting, lastTx: '', lastUpdate: '', message: '', rxCallsign: '', rxSnr: NaN, version: '' }) as never;
    const list = (...stations: never[]) => F.take({ connected: true, reporting: false, error: '', stations } as never);
    const fdv = () =>
      useStore
        .getState()
        .spots.filter((s) => s.source === 'freedv')
        .map((s) => `${s.call}@${s.hz / 1000}${s.argb ? ' tx' : ''}`)
        .sort();
    useStore.setState({ connected: true, spots: [], receivers: { 0: rx(Mode.USB) }, spotCfg: { ...useStore.getState().spotCfg, freedv: false } } as never);
    list(st('G4ABC', 7177, false), st('VK5DGR', 14236, true));
    // (neither on nor in RADE: none)
    expect(fdv()).toEqual([]);
    // in RADE: those transmitting
    useStore.setState({ receivers: { 0: rx(Mode.RADE) } } as never);
    expect(fdv()).toEqual(['VK5DGR@14236 tx']);
    // one starts, one stops, at once
    list(st('G4ABC', 7177, true), st('VK5DGR', 14236, false));
    expect(fdv()).toEqual(['G4ABC@7177 tx']);
    // moved
    list(st('G4ABC', 7178.5, true), st('VK5DGR', 14236, false));
    expect(fdv()).toEqual(['G4ABC@7178.5 tx']);
    // RADE left with the source off: its markers taken away (and the list let go, nothing wanting it); back in
    // RADE, the server's list again and they're there
    useStore.setState({ receivers: { 0: rx(Mode.USB) } } as never);
    expect(fdv()).toEqual([]);
    expect(F.useFdv.getState().list).toBeNull();
    useStore.setState({ receivers: { 0: rx(Mode.RADE) } } as never);
    list(st('G4ABC', 7178.5, true), st('VK5DGR', 14236, false));
    expect(fdv()).toEqual(['G4ABC@7178.5 tx']);
    // gone
    list(st('VK5DGR', 14236, false));
    expect(fdv()).toEqual([]);
    // the source on: every station, transmitting or not; cleared, filled again
    list(st('G4ABC', 7177, true), st('VK5DGR', 14236, false), st('NOFREQ', 0, true));
    useStore.setState({ spotCfg: { ...useStore.getState().spotCfg, freedv: true } } as never);
    expect(fdv()).toEqual(['G4ABC@7177 tx', 'VK5DGR@14236']);
    useStore.setState({ spots: [] } as never);
    expect(fdv()).toEqual(['G4ABC@7177 tx', 'VK5DGR@14236']);
    // off again and RADE left: none
    useStore.setState({ spotCfg: { ...useStore.getState().spotCfg, freedv: false }, receivers: { 0: rx(Mode.USB) } } as never);
    expect(fdv()).toEqual([]);
  });
});

describe('transmittingRade', () => {
  it('is keyed in RADE only', async () => {
    const { transmittingRade } = await import('./fdvctl');
    const st = (keyed: boolean, rade: boolean) => ({ keyed, ptt: false, settings: { rade } }) as never;
    expect(transmittingRade(st(true, true))).toBe(true);
    expect(transmittingRade(st(true, false))).toBe(false);
    expect(transmittingRade(st(false, true))).toBe(false);
    expect(transmittingRade({ keyed: false, ptt: true, settings: { rade: true } } as never)).toBe(true);
    expect(transmittingRade(null)).toBe(false);
  });
});

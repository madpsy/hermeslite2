import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});
import { matches } from './Rade';
import type { FreedvStation } from '../wire/gen/control_pb';

describe('the on-air list’s search', () => {
  it('finds a station by anything the list shows of it', () => {
    const s = { callsign: 'JH1BBS', grid: 'QM06eg', freqHz: 3_579_000n, mode: 'RADEV1', message: 'Raspberry Pi4 TS-680V', version: 'FreeDV 2.0.1', rxCallsign: 'vk3tpm' } as FreedvStation;
    for (const q of ['JH1', 'QM06', '3579', '3579.0', 'RADEV1', 'RASPBERRY', 'FREEDV 2', 'VK3TPM']) expect(matches(s, q), q).toBe(true);
    for (const q of ['M9PSY', '7177', 'ANALOG']) expect(matches(s, q), q).toBe(false);
    expect(matches({ ...s, freqHz: 0n } as FreedvStation, '0.0')).toBe(false);
  });
});

import { describe, expect, it } from 'vitest';
import { create } from '@bufbuild/protobuf';
import { TxOverSchema } from '../wire/gen/control_pb';
import { airtime, csv, occupied, spectrumDb } from './txlog';
import { ticks } from '../ui/TxCharts';

describe('the TX log', () => {
  it('measures the occupied bandwidth: the span with 99% of the power', () => {
    // 512 points across ±6 kHz (23.4 Hz each): a flat 50 Hz-wide signal (two points) at +1.5 kHz, the rest 80 dB down
    const db = new Array(512).fill(-100);
    const at = Math.floor(((1500 + 6000) / 12000) * 512);
    db[at] = -20;
    db[at + 1] = -20;
    const o = occupied(db, 6000)!;
    expect(o.bw).toBeCloseTo(2 * (12000 / 512), 1);
    expect(o.lo).toBeGreaterThan(1450);
    expect(o.hi).toBeLessThan(1560);
    expect(occupied([], 6000)).toBeNull();
  });

  it('reads the live spectrum’s bytes as dB', () => {
    expect(Array.from(spectrumDb(new Uint8Array([0, 240, 255])))).toEqual([-120, 0, 7.5]);
  });

  it('exports overs as CSV, quoting what needs it', () => {
    const o = create(TxOverSchema, { startMs: 1_765_400_000_000n, mode: 'RTTY', text: 'CQ, "TEST"\nK', call: 'M9PSY', freqHz: 14_080_000, micAvg: Number.NaN });
    const [head, row] = csv([o]).split('\n');
    expect(head!.split(',')[0]).toBe('start_utc');
    expect(row).toContain('"CQ, ""TEST""');
    expect(row!.startsWith('2025-12-10T')).toBe(true);
    expect(row).toContain(',M9PSY,');
    // (NaN: blank, not "NaN")
    expect(csv([o])).not.toContain('NaN');
  });

  it('says time on the air shortly', () => {
    expect([airtime(12.4), airtime(750), airtime(3840)]).toEqual(['12 s', '12 m 30 s', '1 h 04 m']);
  });

  it('puts round ticks on the charts’ axes', () => {
    expect(ticks(0, 12.6, 6)).toEqual([0, 2.5, 5, 7.5, 10, 12.5]);
    expect(ticks(0, 12.6, 5)).toEqual([0, 5, 10]);
    expect(ticks(-100, 0, 4)).toEqual([-100, -75, -50, -25, 0]);
    expect(ticks(1, 1, 3)).toEqual([1]);
  });
});

describe('an over’s start as the history shows it', () => {
  it('the same text as the locale’s own time and date formats', async () => {
    const { when } = await import('./txlog');
    const now = new Date(2026, 11, 15, 19, 30, 0).getTime();
    for (const t of [new Date(2026, 11, 15, 9, 5, 7), new Date(2026, 11, 15, 23, 59, 59), new Date(2026, 11, 14, 0, 0, 1), new Date(2025, 0, 3, 12, 0, 0)]) {
      const time = t.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
      const want = t.toDateString() === new Date(now).toDateString() ? time : `${t.toLocaleDateString([], { day: 'numeric', month: 'short' })} ${time}`;
      expect(when(t.getTime(), now)).toBe(want);
      expect(when(BigInt(t.getTime()), now)).toBe(want);
    }
  });
});

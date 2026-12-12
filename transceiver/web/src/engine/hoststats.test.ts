import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { HostStatsSchema, type HostStats } from '../wire/gen/control_pb';
import * as H from './hoststats';

const G = 1_000_000_000;
const s = (o: Partial<HostStats> = {}): HostStats =>
  create(HostStatsSchema, { timeMs: 1000n, cpu: 10, cores: [10, 10, 10, 10], memUsed: 40n, memTotal: 100n, load: [1, 1, 1], ...o } as never);
const disk = (free: number, total: number) => H.diskLevel((total - free) * G, total * G);

describe('how near the limits', () => {
  it('the processor over five seconds, not a moment', () => {
    expect(H.levels([s(), s(), s(), s(), s({ cpu: 100 })]).cpu).toBe('ok');
    expect(H.levels([85, 85, 85, 85, 85].map((cpu) => s({ cpu }))).cpu).toBe('warn');
    expect(H.levels([96, 97, 98, 99, 100].map((cpu) => s({ cpu }))).cpu).toBe('crit');
  });
  it('the memory by its use, or by macOS’s own word', () => {
    expect(H.levels([s({ memUsed: 90n })]).mem).toBe('warn');
    expect(H.levels([s({ memUsed: 96n })]).mem).toBe('crit');
    expect(H.levels([s({ memUsed: 96n, memPressure: 1 })]).mem).toBe('ok');
    expect(H.levels([s({ memUsed: 50n, memPressure: 2 })]).mem).toBe('warn');
    expect(H.levels([s({ memUsed: 50n, memPressure: 4 })]).mem).toBe('crit');
  });
  it('the load by the cores', () => {
    expect(H.levels([s({ load: [3.9, 9, 9] })]).load).toBe('ok');
    expect(H.levels([s({ load: [4, 1, 1] })]).load).toBe('warn');
    expect(H.levels([s({ load: [8, 1, 1] })]).load).toBe('crit');
    expect(H.levels([s({ load: [] })]).load).toBe('ok');
  });
  it('the network by the busiest link’s busier way; not known, not judged', () => {
    const net = (rxBps: number, txBps: number, linkBps: bigint) => ({ name: 'e', rxBps, txBps, linkBps });
    expect(H.linkUse(s({ nets: [net(74e6, 2e6, 100_000_000n), net(80e6, 0, 1_000_000_000n)] as never }))).toBeCloseTo(74);
    expect(H.levels([s({ nets: [net(74e6, 2e6, 100_000_000n)] as never })]).net).toBe('warn');
    expect(H.linkUse(s({ nets: [net(74e6, 2e6, 0n)] as never }))).toBeNull();
    expect(H.levels([s({ nets: [net(74e9, 2e6, 0n)] as never })]).net).toBe('ok');
  });
  it('a disk by the space left: a tenth of a big one is plenty', () => {
    expect(disk(400, 4000)).toBe('ok');
    expect(disk(60, 1000)).toBe('ok');
    expect(disk(40, 500)).toBe('warn');
    expect(disk(9, 500)).toBe('crit');
    expect(disk(2, 16)).toBe('ok');
    expect(disk(1.5, 16)).toBe('warn');
    expect(disk(0.9, 16)).toBe('crit');
    expect(H.diskLevel(0, 0)).toBe('ok');
  });
  it('nothing heard: nothing wrong', () => expect(new Set(Object.values(H.levels([])))).toEqual(new Set(['ok'])));
});

describe('the past', () => {
  const past = (t: number[], v: (number | null)[]): H.Past => ({ step_s: 1, t, cpu: v, cpu_max: v, own: v, rx: v, rx_max: v, tx: v, tx_max: v, mem: v, load: v, disk: v });
  it('goes on with each second, once, the oldest dropped', () => {
    const p = past([1000, 2000, 3000], [1, 2, 3]);
    expect(H.append(p, s({ timeMs: 3000n }), 300)).toBe(p);
    const q = H.append(p, s({ timeMs: 4000n, cpu: 7, load: [] }), 2);
    expect(q.t).toEqual([2000, 3000, 4000]);
    expect(q.cpu).toEqual([2, 3, 7]);
    expect(q.load).toEqual([2, 3, null]);
    expect(q.mem[2]).toBe(40);
    expect(H.append(p, s({ timeMs: 900_000n }), 300).t).toEqual([900_000]);
  });
  it('a gap is a gap', () => {
    const p = past([0, 1000, 2000, 3000, 10_000], [0, 50, null, 100, 200]);
    expect(H.runs(p, p.cpu, 0, 10_000, 100, 100, 40)).toEqual([[[0, 40], [10, 20]], [[30, 0]], [[100, 0]]]);
  });
  it('the point under the pointer', () => {
    const p = past([1000, 2000, 3000], [1, 2, 3]);
    expect(H.nearest(p, 2400)).toBe(1);
    expect(H.nearest(p, 9000)).toBeNull();
    expect(H.nearest(past([], []), 0)).toBeNull();
  });
  it('round scales', () => expect([0, 0.3, 1, 12, 74, 100, 501].map(H.nice)).toEqual([1, 0.5, 1, 20, 100, 100, 1000]));
});

describe('in words', () => {
  it('rates, sizes, times', () => {
    expect([2e5, 4.21e6, 9.97e6, 73.6e6, 1.25e9].map(H.rate)).toEqual(['0.2', '4.2', '10', '74', '1.3G']);
    expect([1e9, 2.5e9, 866e6].map(H.link)).toEqual(['1 Gb/s', '2.5 Gb/s', '866 Mb/s']);
    expect([17179869184, 5e8].map(H.mem)).toEqual(['16.0 GB', '477 MB']);
    expect([4.2e9, 494e9, 2e12].map(H.disk)).toEqual(['4.2 GB', '494 GB', '2.00 TB']);
    expect([59, 3700, 200_000].map(H.uptime)).toEqual(['0 min', '1 h 1 min', '2 d 7 h']);
  });
});

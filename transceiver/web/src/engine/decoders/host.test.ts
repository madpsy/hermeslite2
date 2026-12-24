// A receiver's decoder follows what's chosen for it: FT2 has a decoder of its own, FT8 and FT4 share theirs.

import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const cycles: { mode: string; ft: { message: string }[]; psk?: boolean }[] = [];
vi.mock('../reporting', () => ({ cycle: (c: (typeof cycles)[number]) => void cycles.push(c) }));
vi.mock('../rxtap', () => ({ listen: () => () => {} }));

class FakeWorker {
  static made: FakeWorker[] = [];
  on: Record<string, (e: unknown) => void> = {};
  gone = false;
  sent: { type: string; job?: number }[] = [];
  constructor(
    readonly url: URL,
    readonly o: { name: string },
  ) {
    FakeWorker.made.push(this);
  }
  addEventListener(k: string, f: (e: unknown) => void) {
    this.on[k] = f;
  }
  postMessage(m: { type: string }) {
    this.sent.push(m);
  }
  terminate() {
    this.gone = true;
  }
}

beforeEach(() => {
  vi.stubGlobal('Worker', FakeWorker);
  vi.stubGlobal('location', { href: 'https://hl2trx.local/' });
  vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {} });
  FakeWorker.made = [];
  cycles.length = 0;
});
afterEach(() => vi.unstubAllGlobals());

it('FT8 to FT2 and back: another decoder each way, one worker a receiver for FT2', async () => {
  const host = await import('./host');
  const { ftSpec } = await import('./spec');
  const { FtInstance } = await import('./ft');
  let changes = 0;
  const off = host.onChange(() => changes++);
  const dial = () => 14_084_000;
  host.sync({ 1: ftSpec('ft8') }, dial);
  expect(host.instance(1)).toBeInstanceOf(FtInstance);
  host.sync({ 1: ftSpec('ft2'), 2: ftSpec('ft2') }, dial);
  const a = host.instance(1)!;
  expect([a.mode, host.instance(2)!.mode, host.ftInstances().length, changes]).toEqual(['ft2', 'ft2', 2, 2]);
  const own = FakeWorker.made.filter((w) => w.o.name === 'ft2-decoder');
  expect(own).toHaveLength(2);
  // another depth: the same decoder goes on
  host.sync({ 1: { ...ftSpec('ft2'), opts: { mode: 'ft2', depth: 1 } }, 2: ftSpec('ft2') }, dial);
  expect(host.instance(1)).toBe(a);
  host.sync({ 1: ftSpec('ft4') }, dial);
  expect(host.instance(1)).toBeInstanceOf(FtInstance);
  expect(host.instance(1)!.mode).toBe('ft4');
  expect(own.map((w) => w.gone)).toEqual([true, true]);
  host.sync({}, dial);
  off();
});

it('gives FT2’s decodes to be reported, by its name, unless its window says not', async () => {
  const host = await import('./host');
  const { ftSpec } = await import('./spec');
  const go = (o: object) => {
    host.sync({ 3: { ...ftSpec('ft2'), ...o } }, () => 14_084_000);
    const i = host.instance(3)!;
    const w = FakeWorker.made.at(-1)!;
    const t0 = Math.ceil(Date.now() / 3750) * 3750;
    for (let t = 0; t < 7000; t += 100) i.feed(new Float32Array(4800), 1, t0 + t, false);
    const j = w.sent.find((m) => m.type === 'decode')!;
    w.on.message!({ data: { type: 'result', job: j.job, ms: 100, decodes: [{ snr: -9.4, dt: 0, freq: 1500, message: 'CQ K1ABC FN42', lowConfidence: false, ap: 0 }] } });
    host.sync({}, () => 0);
  };
  go({});
  expect(cycles).toHaveLength(1);
  expect(cycles[0]).toMatchObject({ mode: 'FT2', receiverId: 3, dialHz: 14_084_000, psk: true, ft: [{ snr: -9, freq: 1500, message: 'CQ K1ABC FN42' }] });
  go({ noPsk: true });
  expect(cycles[1]).toMatchObject({ mode: 'FT2', psk: false });
});

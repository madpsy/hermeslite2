import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage ??= { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
});

import { useStore } from '../store';
import * as sg from './sgctl';
import type { SpectrogramImage } from '../wire/gen/control_pb';

type Sent = { case: string; value: Record<string, unknown> };
let sent: Sent[] = [];
const now = 1_800_000_000;
const want = (width: number, t1 = now): sg.Want => ({ f0: 0, f1: 30.72e6, width, height: 300, t0: t1 - 60, t1, stat: 0 });
const settle = () => vi.advanceTimersByTime(200);
const kinds = () => sent.map((m) => `${m.case}:${m.value.width ?? ''}${m.case === 'spectrogramLive' ? (m.value.on ? '+' : '-') : ''}`);

async function deflate(b: Uint8Array): Promise<Uint8Array> {
  return new Uint8Array(await new Response(new Blob([b as BlobPart]).stream().pipeThrough(new CompressionStream('deflate-raw'))).arrayBuffer());
}

/** The server's answer to the last Get: one row of `cols` columns. */
async function answer(cols: number): Promise<void> {
  const g = [...sent].reverse().find((m) => m.case === 'spectrogramGet')!;
  sg.onImage({
    seq: g.value.seq as number,
    live: false,
    state: { kept: true, generation: 0n, oldest: BigInt(now - 60), newest: BigInt(now - 1) },
    stat: 0,
    t0: BigInt(now - 1),
    secsPerRow: 1,
    rows: 1,
    firstBin: 0,
    binsPerCol: Math.ceil(6554 / cols),
    cols,
    binHz: 4687.5,
    dbMin: -155,
    dbStep: 0.5,
    data: await deflate(new Uint8Array(cols).fill(0)),
    counts: new Uint8Array([100]),
    flags: new Uint8Array([0]),
  } as unknown as SpectrogramImage);
  // (decoded in a promise chain: let it run)
  for (let i = 0; i < 20; i++) await Promise.resolve();
  await vi.waitFor(() => expect(sent.some((m) => m.case === 'spectrogramLive' && m.value.width === cols && m.value.on)).toBe(true));
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  sent = [];
  useStore.setState({ bound: 1 as never, send: ((m: Sent) => void sent.push(m)) as never });
});
afterEach(() => {
  sg.hide(1);
  sg.hide(2);
  useStore.setState({ bound: null as never });
  vi.useRealTimers();
});

describe('sgctl', () => {
  it('serves the viewer that began showing last, whatever the one before keeps asking', async () => {
    sg.show(1, want(272));
    settle();
    expect(kinds()).toEqual(['spectrogramGet:272']);
    await answer(272);
    sent = [];

    // The dialog opens over the preview.
    sg.show(2, want(1295));
    settle();
    expect(kinds()).toEqual(['spectrogramGet:1295']);
    await answer(1295);
    sent = [];

    // The preview, following now, wants a second later each second: it isn't served, so nothing is asked for it.
    for (let i = 1; i <= 5; i++) {
      sg.show(1, want(272, now + i));
      settle();
    }
    sg.show(2, want(1295, now + 5));
    settle();
    expect(kinds()).toEqual([]);

    // The dialog closes: the preview is served again, its ring kept, its live rows asked for again.
    sg.hide(2);
    settle();
    expect(kinds()).toEqual(['spectrogramGet:272']);
    await answer(272);
    expect(kinds()).toEqual(['spectrogramGet:272', 'spectrogramLive:272+']);
  });

  it('turns live rows off once nothing shows', async () => {
    sg.show(1, want(400));
    settle();
    await answer(400);
    sent = [];
    sg.hide(1);
    expect(kinds()).toEqual(['spectrogramLive:-']);
  });

  it("a viewer not served stopping changes nothing for the one served", async () => {
    sg.show(1, want(272));
    sg.show(2, want(900));
    settle();
    await answer(900);
    sent = [];
    sg.hide(1);
    settle();
    expect(kinds()).toEqual([]);
  });
});

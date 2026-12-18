import { beforeEach, describe, expect, it, vi } from 'vitest';

const mem = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
});

const pool = vi.hoisted(() => ({
  readers: new Map<string, (m: unknown) => void>(),
  opened: [] as { key: string; bwe: boolean }[],
  audio: [] as { key: string; gen: number; n: number }[],
  closed: [] as string[],
  bwe: [] as [string, boolean][],
}));
vi.mock('./radepool', () => ({
  poolState: () => ({ state: 'ready' }),
  onPoolState: () => () => {},
  open: (key: string, bwe: boolean, fn: (m: unknown) => void) => {
    pool.readers.set(key, fn);
    pool.opened.push({ key, bwe });
  },
  setBwe: (key: string, on: boolean) => pool.bwe.push([key, on]),
  audio: (key: string, gen: number, x: Float32Array) => pool.audio.push({ key, gen, n: x.length }),
  close: (key: string) => {
    pool.readers.delete(key);
    pool.closed.push(key);
  },
}));

const R = await import('./runs');
const rxtap = await import('../rxtap');

describe('the RADE receivers', () => {
  beforeEach(() => {
    R.sync([], () => 0);
    pool.opened.length = pool.audio.length = pool.closed.length = pool.bwe.length = 0;
    R.clearHeard();
  });

  it('one per receiver in RADE, fed its audio at 8 kHz, stopped when it leaves', () => {
    let dial = 14_236_000;
    let synced = 0;
    const off = R.onSync(() => synced++);
    R.sync([3], () => dial);
    expect(pool.opened).toHaveLength(1);
    expect(R.running(3) && rxtap.wanted(3)).toBe(true);
    expect(synced).toBe(1);
    const key = pool.opened[0]!.key;
    // 20 ms of stereo at 48 kHz: 160 samples at 8
    rxtap.emit(3, new Float32Array(960 * 2), 2, false);
    expect(pool.audio.at(-1)).toEqual({ key, gen: 0, n: 160 });
    // a small retune (zeroing it): the same signal; a far one: looking afresh
    dial += 40;
    rxtap.emit(3, new Float32Array(960), 1, false);
    expect(pool.audio.at(-1)!.gen).toBe(0);
    dial += 1000;
    rxtap.emit(3, new Float32Array(960), 1, false);
    expect(pool.audio.at(-1)!.gen).toBe(1);
    // the same list again: nothing new
    R.sync([3], () => dial);
    expect(pool.opened).toHaveLength(1);
    R.sync([], () => dial);
    expect(pool.closed).toEqual([key]);
    expect(R.running(3) || rxtap.wanted(3)).toBe(false);
    expect(R.useRade.getState().status[3]).toBeUndefined();
    expect(synced).toBe(2);
    off();
  });

  it('speech to the player (a discontinuity after each loss of sync); sync, SNR and offset; callsigns heard', () => {
    const played: [number, number, boolean][] = [];
    R.setPlayer((rx, x, d) => played.push([rx, x.length, d]));
    let synced = 0;
    const off = R.onSync(() => synced++);
    R.sync([5], () => 7_177_000);
    const take = pool.readers.get(pool.opened[0]!.key)!;
    take({ type: 'status', sync: true, snr: 12, offset: 18.5 });
    expect(R.inSync(5)).toBe(true);
    expect(R.useRade.getState().status[5]).toMatchObject({ sync: true, snr: 12, offset: 18.5 });
    take({ type: 'speech', x: new Float32Array(5760) });
    take({ type: 'speech', x: new Float32Array(5760) });
    take({ type: 'status', sync: true, snr: 13, offset: 18 });
    take({ type: 'status', sync: false, snr: NaN, offset: NaN });
    take({ type: 'speech', x: new Float32Array(5760) });
    expect(played).toEqual([
      [5, 5760, true],
      [5, 5760, false],
      [5, 5760, true],
    ]);
    // (the mix follows each change of sync, not each status)
    expect(synced).toBe(1 + 2);
    take({ type: 'call', call: 'VK5KVA', snr: 11, offset: 2 });
    take({ type: 'call', call: 'VK5KVA', snr: 9, offset: 1 });
    expect(R.useRade.getState().status[5]!.call).toBe('VK5KVA');
    expect(R.useRade.getState().heard).toMatchObject([{ call: 'VK5KVA', overs: 2, snr: 9, hz: 7_177_000 }]);
    expect(mem.get('hl2trx.rade.heard')).toContain('VK5KVA');
    R.setBwe(false);
    expect(pool.bwe).toEqual([[pool.opened[0]!.key, false]]);
    expect(R.useRade.getState().bwe).toBe(false);
    R.setBwe(true);
    off();
    R.setPlayer(() => {});
  });

  it('its speech plays as a stream of its own', () => {
    expect(R.speechId(3)).not.toBe(3);
    expect(R.speechId(3)).not.toBe(R.speechId(4));
  });
});

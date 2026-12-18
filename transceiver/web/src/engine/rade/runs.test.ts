import { beforeEach, describe, expect, it, vi } from 'vitest';

const mem = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
});

const pool = vi.hoisted(() => ({
  readers: new Map<string, (m: unknown) => void>(),
  opened: [] as { key: string; bwe: boolean; version: number }[],
  audio: [] as { key: string; gen: number; n: number }[],
  closed: [] as string[],
  bwe: [] as [string, boolean][],
}));
vi.mock('./radepool', () => ({
  poolState: () => ({ state: 'ready' }),
  onPoolState: () => () => {},
  open: (key: string, bwe: boolean, fn: (m: unknown) => void, version = 1) => {
    pool.readers.set(key, fn);
    pool.opened.push({ key, bwe, version });
  },
  setBwe: (key: string, on: boolean) => pool.bwe.push([key, on]),
  audio: (key: string, gen: number, x: Float32Array) => pool.audio.push({ key, gen, n: x.length }),
  close: (key: string) => {
    pool.readers.delete(key);
    pool.closed.push(key);
  },
}));

// (one version at a time to begin with: decoding both has its own test)
mem.set('hl2trx.rade.both', 'false');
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
    expect(R.useRade.getState().heard).toMatchObject([{ call: 'VK5KVA', overs: 2, snr: 9, hz: 7_177_000, mode: 'RADEV1' }]);
    expect(mem.get('hl2trx.rade.heard')).toContain('VK5KVA');
    R.setBwe(false);
    expect(pool.bwe).toEqual([[pool.opened[0]!.key, false]]);
    expect(R.useRade.getState().bwe).toBe(false);
    R.setBwe(true);
    off();
    R.setPlayer(() => {});
  });

  it('V2: the version changed reopens its receivers; mistune and clock; a callsign read again in an over counts once', () => {
    const calls: [number, string, string][] = [];
    const offCall = R.onCall((rx, call, _snr, mode) => calls.push([rx, call, mode]));
    R.sync([2], () => 14_236_000);
    expect(pool.opened.at(-1)).toMatchObject({ version: 1 });
    const was = pool.opened.at(-1)!.key;
    R.setVersion(2);
    expect(R.useRade.getState().version).toBe(2);
    expect(mem.get('hl2trx.rade.version')).toBe('2');
    // (V1's decoder closed, V2's opened in its place)
    expect(pool.closed).toEqual([was]);
    expect(pool.opened.at(-1)).toMatchObject({ bwe: true, version: 2 });
    const key = pool.opened.at(-1)!.key;
    // (the same again: nothing)
    R.setVersion(2);
    expect(pool.opened).toHaveLength(2);
    const take = pool.readers.get(key)!;
    take({ type: 'status', sync: true, snr: 5, offset: 3, mistune: 1, ppm: -12 });
    expect(R.useRade.getState().status[2]).toMatchObject({ sync: true, mistune: 1, ppm: -12 });
    take({ type: 'call', call: 'VE3/KG6AOV/MM', snr: 4, offset: 3 });
    take({ type: 'call', call: 'VE3/KG6AOV/MM', snr: 6, offset: 3 });
    expect(R.useRade.getState().heard).toMatchObject([{ call: 'VE3/KG6AOV/MM', overs: 1, snr: 6, mode: 'RADEV2' }]);
    // (sync lost and found again: another over)
    take({ type: 'status', sync: false, snr: NaN, offset: NaN, mistune: 0, ppm: NaN });
    take({ type: 'status', sync: true, snr: 5, offset: 3, mistune: 0, ppm: -12 });
    take({ type: 'call', call: 'VE3/KG6AOV/MM', snr: 5, offset: 3 });
    expect(R.useRade.getState().heard[0]!.overs).toBe(2);
    expect(calls).toEqual([
      [2, 'VE3/KG6AOV/MM', 'RADEV2'],
      [2, 'VE3/KG6AOV/MM', 'RADEV2'],
      [2, 'VE3/KG6AOV/MM', 'RADEV2'],
    ]);
    // a receiver into RADE now opens as V2
    R.sync([2, 4], () => 14_236_000);
    expect(pool.opened.at(-1)).toMatchObject({ version: 2 });
    // changed for the operator (going to a station in V1): it pulses; changed by them, or not changed, it doesn't
    const pulses = R.useRade.getState().versionPulse;
    expect(R.setVersion(1, true)).toBe(true);
    expect(R.useRade.getState().versionPulse).toBe(pulses + 1);
    expect(R.setVersion(1, true)).toBe(false);
    expect(R.setVersion(2)).toBe(true);
    expect(R.setVersion(1)).toBe(true);
    expect(R.useRade.getState().versionPulse).toBe(pulses + 1);
    expect(R.modeName(1)).toBe('RADEV1');
    R.setSide('lsb');
    expect([R.useRade.getState().side, mem.get('hl2trx.rade.side')]).toEqual(['lsb', '"lsb"']);
    R.setSide('auto');
    expect([R.versionOf('RADEV2'), R.versionOf(' radev1 '), R.versionOf(''), R.versionOf('700D')]).toEqual([2, 1, null, null]);
    offCall();
  });

  it('both versions at once: a decoder each, the one locked heard, the other’s speech unplayed', () => {
    const played: string[] = [];
    R.setPlayer((_rx, x, d) => played.push(`${x.length}${d ? '!' : ''}`));
    const heardIn: [number, number][] = [];
    const offHeard = R.onHeardIn((rx, v) => heardIn.push([rx, v]));
    R.setVersion(1);
    R.setBoth(true);
    expect(mem.get('hl2trx.rade.both')).toBe('true');
    R.sync([7], () => 7_177_000);
    expect(pool.opened.map((o) => o.version)).toEqual([1, 2]);
    const [k1, k2] = pool.opened.map((o) => o.key) as [string, string];
    // the same audio to each
    rxtap.emit(7, new Float32Array(960), 1, false);
    expect(pool.audio.map((a) => a.key)).toEqual([k1, k2]);
    const t1 = pool.readers.get(k1)!;
    const t2 = pool.readers.get(k2)!;
    // looking: V2's mistune shown; the station's version
    t2({ type: 'status', sync: false, snr: NaN, offset: NaN, mistune: -1, ppm: NaN });
    expect(R.useRade.getState().status[7]).toMatchObject({ sync: false, mistune: -1, version: 1 });
    // V2 locks: heard in V2, its speech plays, V1's (noise it might make) doesn't
    t2({ type: 'status', sync: true, snr: 9, offset: 4, mistune: 0, ppm: 3 });
    expect(R.useRade.getState().status[7]).toMatchObject({ sync: true, snr: 9, version: 2, ppm: 3 });
    expect(heardIn).toEqual([[7, 2]]);
    t2({ type: 'speech', x: new Float32Array(5760) });
    t1({ type: 'speech', x: new Float32Array(10) });
    t2({ type: 'speech', x: new Float32Array(5760) });
    expect(played).toEqual(['5760!', '5760']);
    // V1 locking too changes nothing while V2 holds; V2 lost: V1 heard from now, afresh
    t1({ type: 'status', sync: true, snr: 5, offset: 1, mistune: 0, ppm: NaN });
    expect(R.useRade.getState().status[7]!.version).toBe(2);
    t2({ type: 'status', sync: false, snr: NaN, offset: NaN, mistune: 0, ppm: NaN });
    expect(R.useRade.getState().status[7]).toMatchObject({ sync: true, snr: 5, version: 1 });
    expect(heardIn).toEqual([[7, 2], [7, 1]]);
    t1({ type: 'speech', x: new Float32Array(5760) });
    expect(played.at(-1)).toBe('5760!');
    // a callsign from either, in its mode
    t2({ type: 'call', call: 'DL5AI', snr: 6, offset: 1 });
    expect(R.useRade.getState().heard[0]).toMatchObject({ call: 'DL5AI', mode: 'RADEV2' });
    // the transmitter's version changing reopens nothing while both are decoded
    const n = pool.opened.length;
    R.setVersion(2);
    expect(pool.opened).toHaveLength(n);
    // both off: only the station's (V2), V1's closed
    R.setBoth(false);
    expect(pool.closed).toEqual([k1]);
    expect(R.useRade.getState().status[7]).toMatchObject({ sync: false, version: 2 });
    R.setVersion(1);
    offHeard();
    R.setPlayer(() => {});
  });

  it('its speech plays as a stream of its own', () => {
    expect(R.speechId(3)).not.toBe(3);
    expect(R.speechId(3)).not.toBe(R.speechId(4));
  });
});

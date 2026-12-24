import { describe, expect, it } from 'vitest';
import { autoRecorder, duration, extension, fileName, forQso, idleS, pickMime, size, type Rec } from './recorder';

describe('recorder', () => {
  it('records in what the browser can', () => {
    expect(pickMime((m) => m === 'audio/webm;codecs=opus')).toBe('audio/webm;codecs=opus');
    expect(pickMime((m) => m.startsWith('audio/mp4'))).toBe('audio/mp4;codecs=mp4a.40.2');
    expect(pickMime(() => false)).toBeNull();
    expect([extension('audio/webm;codecs=opus'), extension('audio/ogg;codecs=opus'), extension('audio/mp4')]).toEqual(['webm', 'ogg', 'm4a']);
  });
  it('names files by when and where', () => {
    expect(fileName({ startedMs: Date.UTC(2026, 11, 10, 2, 15), label: '14.074 MHz USB', mime: 'audio/webm;codecs=opus' })).toBe('hl2trx-20261210-0215Z-14.074MHz-USB.webm');
    expect(fileName({ startedMs: Date.UTC(2026, 0, 2, 3, 4), label: '', mime: 'audio/mp4' })).toBe('hl2trx-20260102-0304Z.m4a');
  });
  it('says how long and how big', () => {
    expect([duration(42_000), duration(723_000), duration(3_723_000)]).toEqual(['0:42', '12:03', '1:02:03']);
    expect([size(500), size(48_000), size(12_345_678)]).toEqual(['1 kB', '48 kB', '12.3 MB']);
  });
});

describe('a QSO’s recording', () => {
  const T = 1_800_000_000_000;
  const rec = (id: number, startedMs: number, durationMs: number, ...q: [string, number, number][]): Rec => ({ id, startedMs, durationMs, mime: '', label: '', size: 1, ...(q.length ? { qsos: q.map(([call, qsoMs, atMs]) => ({ call, qsoMs, atMs })) } : {}) });
  it('found by its call and time, and played from a little before it was logged', () => {
    const recs = [rec(1, T, 600_000), rec(2, T, 600_000, ['K1ABC', T + 300_000, T + 330_000], ['N1XX', T + 400_000, T + 400_000])];
    expect(forQso(recs, { call: 'K1ABC', atMs: T + 300_000 })).toEqual({ rec: recs[1], fromS: 240 });
    expect(forQso(recs, { call: 'N1XX', atMs: T + 400_000 })?.fromS).toBe(310);
    // (another day's QSO with them; one not recorded)
    expect(forQso(recs, { call: 'K1ABC', atMs: T + 86_400_000 })).toBeNull();
    expect(forQso(recs, { call: 'W9XYZ', atMs: T + 300_000 })).toBeNull();
    expect(forQso([], { call: 'K1ABC', atMs: NaN })).toBeNull();
  });
  it('never from outside the recording', () => {
    const at = (qsoMs: number, atMs: number) => forQso([rec(1, T, 60_000, ['K1ABC', qsoMs, atMs])], { call: 'K1ABC', atMs: qsoMs })?.fromS;
    expect(at(T + 5000, T + 5000)).toBe(0);
    expect(at(T - 3_600_000, T + 30_000)).toBe(0);
    expect(at(T + 900_000, T + 900_000)).toBe(50);
  });
});

describe('recording on its own', () => {
  const rig = (auto = true, idle = 120) => {
    const log: string[] = [];
    let rec = false;
    let refuse: string | null = null;
    const timers = new Map<number, { f: () => void; ms: number }>();
    let n = 0;
    const a = autoRecorder({
      auto: () => auto,
      idleS: () => idle,
      recording: () => rec,
      start: () => {
        if (refuse) return refuse;
        rec = true;
        log.push('start');
        return null;
      },
      stop: () => {
        rec = false;
        log.push('stop');
      },
      refused: (why) => log.push(`refused: ${why}`),
      setTimer: (f, ms) => (timers.set(++n, { f, ms }), n),
      clearTimer: (id) => void timers.delete(id),
    });
    const fire = () => {
      const t = [...timers.entries()];
      timers.clear();
      for (const [, x] of t) x.f();
      return t.map(([, x]) => x.ms);
    };
    return { a, log, timers, fire, set: (p: { rec?: boolean; refuse?: string | null; auto?: boolean }) => ((rec = p.rec ?? rec), (refuse = p.refuse === undefined ? refuse : p.refuse), (auto = p.auto ?? auto)) };
  };

  it('starts at the first key-down and stops after the idle time with nothing keyed', () => {
    const r = rig();
    r.a.keyed(true);
    expect(r.log).toEqual(['start']);
    expect(r.timers.size).toBe(0);
    r.a.keyed(false);
    expect([...r.timers.values()].map((t) => t.ms)).toEqual([120_000]);
    // (another over before it runs out: counted again from its end)
    r.a.keyed(true);
    expect(r.timers.size).toBe(0);
    expect(r.log).toEqual(['start']);
    r.a.keyed(false);
    expect(r.fire()).toEqual([120_000]);
    expect(r.log).toEqual(['start', 'stop']);
  });
  it('is off unless chosen, but stops any recording once an over has ended', () => {
    const r = rig(false, 30);
    r.a.keyed(true);
    expect(r.log).toEqual([]);
    r.a.keyed(false);
    expect(r.timers.size).toBe(0);
    // (one started by hand: the idle time stops it after an over)
    r.set({ rec: true });
    r.a.keyed(true);
    r.a.keyed(false);
    expect(r.fire()).toEqual([30_000]);
    expect(r.log).toEqual(['stop']);
  });
  it('keeps the idle time between 10 s and an hour (2 minutes if it isn’t a number)', () => {
    expect([5, 10, 61.4, 3600, 9999, NaN].map(idleS)).toEqual([10, 10, 61, 3600, 3600, 120]);
    const r = rig(true, 1);
    r.a.keyed(true);
    r.a.keyed(false);
    expect(r.fire()).toEqual([10_000]);
  });
  it('says a refusal once for a run of it, and again when it changes', () => {
    const r = rig();
    r.set({ refuse: 'Start the audio first' });
    r.a.keyed(true);
    r.a.keyed(false);
    r.a.keyed(true);
    r.a.keyed(false);
    expect(r.log).toEqual(['refused: Start the audio first']);
    r.set({ refuse: 'This browser can’t record' });
    r.a.keyed(true);
    r.a.keyed(false);
    r.set({ refuse: null });
    r.a.keyed(true);
    r.a.keyed(false);
    r.set({ refuse: 'Start the audio first' });
    r.fire();
    r.a.keyed(true);
    expect(r.log).toEqual(['refused: Start the audio first', 'refused: This browser can’t record', 'start', 'stop', 'refused: Start the audio first']);
  });
  it('ignores the same state twice, and lets a pending stop go when disposed', () => {
    const r = rig();
    r.a.keyed(false);
    r.a.keyed(true);
    r.a.keyed(true);
    expect(r.log).toEqual(['start']);
    r.a.keyed(false);
    r.a.dispose();
    expect(r.timers.size).toBe(0);
  });
});

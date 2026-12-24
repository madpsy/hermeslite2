import { describe, expect, it } from 'vitest';
import { AGAIN_MS, answerTo, HB_AGAIN_MS, Js8Auto, ON_MS, PER_HOUR } from './js8auto';
import type { Msg, Speed, Station } from './js8';

const T0 = 1_791_417_600_000;
const st = (call: string, lastMs: number) => ({ call, lastMs }) as Station;
const msg = (p: Partial<Msg>): Msg => ({ id: 1, speed: 'normal', freq: 900, dialHz: 7_078_000, atMs: T0, snr: -7, from: 'K1ABC', to: 'W9XYZ', cmd: 'SNR?', num: '', text: '', grid: '', toMe: true, sum: true, unsure: false, relay: '', missed: 0, cut: false, ...p });
const me = { me: 'W9XYZ', grid: 'EN61', info: 'HL2 5W', status: 'HERE', stations: [st('K1ABC', 9), st('G4ABC', 5), st('DL1ABC', 8), st('W9XYZ', 9)] };

describe('what is answered, and how', () => {
  it('each question, a heartbeat, a message', () => {
    expect(answerTo(msg({}), me)).toBe('SNR -07');
    expect(answerTo(msg({ cmd: '?' }), me)).toBe('SNR -07');
    expect(answerTo(msg({ cmd: 'GRID?' }), me)).toBe('GRID EN61');
    expect(answerTo(msg({ cmd: 'INFO?' }), me)).toBe('INFO HL2 5W');
    expect(answerTo(msg({ cmd: 'STATUS?' }), me)).toBe('STATUS HERE');
    expect(answerTo(msg({ cmd: 'HEARING?' }), me)).toBe('HEARING DL1ABC G4ABC');
    expect(answerTo(msg({ cmd: 'MSG', text: 'HI' }), me)).toBe('ACK');
    expect(answerTo(msg({ cmd: 'HEARTBEAT', to: '@HB', toMe: false }), me)).toBe('HEARTBEAT SNR -07');
  });
  it('nothing else, and nothing not certain', () => {
    const no: Partial<Msg>[] = [
      { cmd: '', text: 'HELLO' },
      { cmd: 'ACK' },
      { cmd: 'SNR', num: '-05' },
      { cmd: 'HEARTBEAT SNR', num: '-05' },
      { cmd: 'CQ', to: '@ALLCALL', toMe: false },
      { toMe: false, to: 'G4ABC' },
      { unsure: true },
      { missed: 1 },
      { relay: 'G4ABC>' },
      { cmd: 'MSG', sum: false },
      { from: '<....>' },
      { from: 'W9XYZ' },
      { tx: { sent: 1, frames: 1, auto: false, state: 'done', why: '' } },
      { cmd: 'HEARTBEAT', speed: 'turbo' },
    ];
    for (const p of no) expect(answerTo(msg(p), me), JSON.stringify(p)).toBeNull();
    expect(answerTo(msg({ cmd: 'INFO?' }), { ...me, info: '' })).toBeNull();
    expect(answerTo(msg({ cmd: 'STATUS?' }), { ...me, status: '' })).toBeNull();
    expect(answerTo(msg({ cmd: 'GRID?' }), { ...me, grid: '' })).toBeNull();
    expect(answerTo(msg({ cmd: 'HEARING?' }), { ...me, stations: [] })).toBeNull();
    expect(answerTo(msg({}), { ...me, me: '' })).toBeNull();
  });
});

function rig() {
  const s = { now: T0, dial: 7_078_000, away: 0, busy: false, speed: 'normal' as Speed, why: '' };
  const sent: string[] = [];
  const dropped: string[] = [];
  const auto = new Js8Auto({
    now: () => s.now,
    me: () => ({ call: 'W9XYZ', grid: 'EN61' }),
    info: () => '',
    status: () => '',
    stations: () => [],
    speed: () => s.speed,
    dialHz: () => s.dial,
    awayMs: () => s.away,
    awayMaxMs: () => 6 * 60_000,
    busy: () => s.busy,
    send: (t, to) => (sent.push(`${to} ${t}`), Promise.resolve(s.why)),
    drop: (w) => void dropped.push(w),
    changed: () => {},
  });
  return { s, auto, sent, dropped };
}

/** A message comes, and the clock goes on. */
async function hear(r: ReturnType<typeof rig>, m: Msg): Promise<void> {
  r.auto.message(m);
  r.auto.tick();
  await Promise.resolve();
  await Promise.resolve();
}

describe('the switch and its limits', () => {
  it('off until it’s turned on', async () => {
    const r = rig();
    await hear(r, msg({}));
    r.auto.tick();
    expect(r.sent).toEqual([]);
    r.auto.set(true);
    // (nor is what came before)
    r.auto.tick();
    expect(r.sent).toEqual([]);
    await hear(r, msg({}));
    expect(r.sent).toEqual(['K1ABC SNR -07']);
    expect(r.auto.get()).toMatchObject({ on: true, sent: 1 });
  });
  it('the same question isn’t answered again for a while; a heartbeat longer; another station’s is', async () => {
    const r = rig();
    r.auto.set(true);
    const hb = msg({ cmd: 'HEARTBEAT', to: '@HB', toMe: false });
    for (const m of [msg({}), msg({}), hb, hb, msg({ from: 'G4ABC' })]) await hear(r, m);
    expect(r.sent).toEqual(['K1ABC SNR -07', 'K1ABC HEARTBEAT SNR -07', 'G4ABC SNR -07']);
    r.s.now += AGAIN_MS;
    await hear(r, msg({}));
    await hear(r, hb);
    expect(r.sent).toHaveLength(4);
    r.s.now += HB_AGAIN_MS;
    await hear(r, hb);
    expect(r.sent).toHaveLength(5);
  });
  it('so many an hour', async () => {
    const r = rig();
    r.auto.set(true);
    for (let i = 0; i < PER_HOUR + 5; i++) await hear(r, msg({ from: `K1${String.fromCharCode(65 + i)}BC` }));
    expect(r.sent).toHaveLength(PER_HOUR);
    expect(r.auto.get().paused).toMatch(/no more for now/);
  });
  it('an hour, then off', async () => {
    const r = rig();
    r.auto.set(true);
    r.s.now += ON_MS;
    r.auto.tick();
    expect(r.auto.get()).toMatchObject({ on: false, note: 'Automatic answers went off after an hour' });
    await hear(r, msg({}));
    expect(r.sent).toEqual([]);
  });
  it('on another dial: off, what waited dropped', async () => {
    const r = rig();
    r.auto.set(true);
    r.s.busy = true;
    await hear(r, msg({}));
    r.s.dial += 1000;
    r.s.busy = false;
    r.auto.tick();
    expect(r.auto.get().on).toBe(false);
    expect(r.sent).toEqual([]);
    expect(r.dropped).toHaveLength(1);
  });
  it('nobody here: nothing, and on again as they come back', async () => {
    const r = rig();
    r.auto.set(true);
    r.s.away = 6 * 60_000 + 1;
    await hear(r, msg({}));
    r.auto.tick();
    expect(r.sent).toEqual([]);
    expect(r.auto.get().paused).toMatch(/Nobody here for 6 min/);
    r.s.away = 0;
    r.auto.tick();
    expect(r.auto.get()).toMatchObject({ on: true, paused: '' });
    // (what came meanwhile isn't answered)
    expect(r.sent).toEqual([]);
  });
  it('not over somebody on our frequency, and not at all once it’s too late', async () => {
    const r = rig();
    r.auto.set(true);
    r.s.busy = true;
    await hear(r, msg({}));
    r.s.now += 30_000;
    r.auto.tick();
    expect(r.sent).toEqual([]);
    r.s.busy = false;
    r.auto.tick();
    expect(r.sent).toHaveLength(1);
    r.s.busy = true;
    await hear(r, msg({ from: 'G4ABC' }));
    r.s.now += 61_000;
    r.auto.tick();
    r.s.busy = false;
    r.auto.tick();
    expect(r.sent).toHaveLength(1);
  });
  it('heartbeats aren’t answered at the speeds that have none', async () => {
    const r = rig();
    r.s.speed = 'turbo';
    r.auto.set(true);
    await hear(r, msg({ cmd: 'HEARTBEAT', to: '@HB', toMe: false }));
    expect(r.sent).toEqual([]);
  });
  it('one that can’t be sent turns it off, with why', async () => {
    const r = rig();
    r.auto.set(true);
    r.s.why = 'transmitting is locked';
    await hear(r, msg({}));
    expect(r.auto.get()).toMatchObject({ on: false, note: 'Automatic answers went off: transmitting is locked' });
  });
  it('off by hand says nothing', async () => {
    const r = rig();
    r.auto.set(true);
    r.auto.set(false);
    expect(r.auto.get()).toMatchObject({ on: false, note: '' });
  });
  it('several at once: one after another, the shortest first', async () => {
    const r = rig();
    r.auto.set(true);
    r.s.busy = true;
    for (const m of [msg({ cmd: 'HEARTBEAT', to: '@HB', toMe: false }), msg({ from: 'G4ABC', cmd: 'GRID?' }), msg({ from: 'DL1ABC', cmd: 'MSG' })]) r.auto.message(m);
    r.s.busy = false;
    // (while one is being handed over, no other is)
    r.auto.tick();
    r.auto.tick();
    expect(r.sent).toEqual(['DL1ABC ACK']);
    for (let i = 0; i < 2; i++) {
      await Promise.resolve();
      await Promise.resolve();
      r.auto.tick();
    }
    expect(r.sent).toEqual(['DL1ABC ACK', 'G4ABC GRID EN61', 'K1ABC HEARTBEAT SNR -07']);
  });
});

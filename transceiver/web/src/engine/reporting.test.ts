import { describe, expect, it } from 'vitest';
import { MAX_AGE_MS, MAX_KEPT, Outbox, RESEND_MS, parseSettings, wanted, type Cycle } from './reporting';

const T = Date.UTC(2026, 11, 11, 12, 0, 0);
const cyc = (periodMs: number, rx = 1, mode: Cycle['mode'] = 'FT8'): Cycle => ({
  mode,
  receiverId: rx,
  dialHz: 14_074_000,
  periodMs,
  ft: [{ snr: -10, freq: 1200.4, message: 'CQ DL1ABC JO62' }],
  wspr: [],
  psk: true,
  wsprnet: true,
});

/** A connection: each send a request id (null while it's down), what was sent kept. */
function wire() {
  const w = { up: true, next: 1, sent: [] as { req: number; c: Cycle }[] };
  const send = (c: Cycle) => {
    if (!w.up) return null;
    const req = w.next++;
    w.sent.push({ req, c });
    return req;
  };
  return { w, send };
}

describe('the session’s settings', () => {
  it('are both on unless turned off', () => {
    expect(parseSettings(null)).toEqual({ psk: true, wsprnet: true });
    expect(parseSettings('{"psk":false}')).toEqual({ psk: false, wsprnet: true });
    expect(parseSettings('{"psk":true,"wsprnet":false}')).toEqual({ psk: true, wsprnet: false });
    expect(parseSettings('nonsense')).toEqual({ psk: true, wsprnet: true });
    expect(parseSettings('[]')).toEqual({ psk: true, wsprnet: true });
  });

  it('decide what goes to the server: a station, reporting where the mode goes', () => {
    const st = { call: 'M9PSY', locator: 'IO86ha' };
    const on = { psk: true, wsprnet: true };
    expect(wanted('FT8', on, st)).toBe(true);
    expect(wanted('FT8', on, { call: '', locator: 'IO86' })).toBe(false);
    expect(wanted('FT8', on, { call: 'M9PSY', locator: '' })).toBe(false);
    expect(wanted('FT4', { psk: false, wsprnet: true }, st)).toBe(false);
    expect(wanted('WSPR', { psk: false, wsprnet: true }, st)).toBe(true);
    expect(wanted('WSPR', { psk: true, wsprnet: false }, st)).toBe(true);
    expect(wanted('WSPR', { psk: false, wsprnet: false }, st)).toBe(false);
  });

  it('and the decoder’s own choice, where the session reports', () => {
    const st = { call: 'M9PSY', locator: 'IO86ha' };
    const on = { psk: true, wsprnet: true };
    expect(wanted('FT8', on, st, { psk: false, wsprnet: true })).toBe(false);
    expect(wanted('FT8', on, st, { psk: true, wsprnet: false })).toBe(true);
    expect(wanted('WSPR', on, st, { psk: false, wsprnet: true })).toBe(true);
    expect(wanted('WSPR', on, st, { psk: true, wsprnet: false })).toBe(true);
    expect(wanted('WSPR', on, st, { psk: false, wsprnet: false })).toBe(false);
    // (the decoder's yes doesn't outvote the session's no)
    expect(wanted('WSPR', { psk: false, wsprnet: true }, st, { psk: true, wsprnet: false })).toBe(false);
    expect(wanted('FT4', { psk: false, wsprnet: true }, st, { psk: true, wsprnet: true })).toBe(false);
  });
});

describe('the outbox', () => {
  it('keeps a cycle until the server takes it', () => {
    const { w, send } = wire();
    const o = new Outbox(send);
    o.add(cyc(T), T + 13_000);
    expect(w.sent.length).toBe(1);
    expect(o.size).toBe(1);
    o.acked(w.sent[0]!.req);
    expect(o.size).toBe(0);
    o.acked(w.sent[0]!.req); // (twice: nothing)
    o.acked(999);
    expect(o.size).toBe(0);
  });

  it('sends again what a dropped connection lost, once it is back', () => {
    const { w, send } = wire();
    const o = new Outbox(send);
    o.add(cyc(T), T + 13_000);
    w.up = false;
    o.add(cyc(T + 15_000), T + 28_000); // (not sent: no connection)
    expect(w.sent.length).toBe(1);
    expect(o.size).toBe(2);
    w.up = true;
    o.connected(T + 40_000);
    expect(w.sent.slice(1).map((x) => x.c.periodMs)).toEqual([T, T + 15_000]);
    // An ack for the old connection's request: not taken as either.
    o.acked(w.sent[0]!.req);
    expect(o.size).toBe(2);
    for (const x of w.sent.slice(1)) o.acked(x.req);
    expect(o.size).toBe(0);
  });

  it('sends again a cycle not taken after a while, and forgets cycles the server would not take', () => {
    const { w, send } = wire();
    const o = new Outbox(send);
    o.add(cyc(T), T + 13_000);
    o.tick(T + 13_000 + RESEND_MS - 1);
    expect(w.sent.length).toBe(1);
    o.tick(T + 13_000 + RESEND_MS);
    expect(w.sent.length).toBe(2);
    // The first request's ack, late: the cycle was sent again since; the later one's is what takes it.
    o.acked(w.sent[0]!.req);
    expect(o.size).toBe(1);
    o.acked(w.sent[1]!.req);
    expect(o.size).toBe(0);
    w.up = false;
    o.add(cyc(T + 15_000), T + 28_000);
    o.tick(T + 15_000 + MAX_AGE_MS + 1);
    expect(o.size).toBe(0);
  });

  it('keeps one of each receiver’s cycles, and no more than it may', () => {
    const { w, send } = wire();
    w.up = false;
    const o = new Outbox(send);
    o.add(cyc(T), T);
    o.add(cyc(T), T); // (the same cycle again: one kept)
    o.add(cyc(T, 2), T);
    o.add(cyc(T, 1, 'WSPR'), T);
    expect(o.size).toBe(3);
    for (let i = 0; i < MAX_KEPT + 10; i++) o.add(cyc(T + i * 7500, 3, 'FT4'), T);
    expect(o.size).toBe(MAX_KEPT);
    w.up = true;
    o.connected(T + 1000);
    // (the oldest went first)
    expect(w.sent[0]!.c.periodMs).toBe(T + 10 * 7500);
  });

  it('never throws: a cycle that cannot be sent is forgotten', () => {
    const o = new Outbox(() => {
      throw new Error('cannot encode');
    });
    expect(() => o.add(cyc(T), T)).not.toThrow();
    expect(o.size).toBe(0);
  });
});

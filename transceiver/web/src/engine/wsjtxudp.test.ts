import { describe, expect, it } from 'vitest';
import { UDP_DEFAULT, cleanUdp, sameUdp, udpLine } from './wsjtxudp';

describe('the WSJT-X UDP setting', () => {
  it('is off, to 127.0.0.1:2237, unless the server says otherwise', () => {
    expect(cleanUdp(undefined)).toEqual(UDP_DEFAULT);
    expect(cleanUdp({ on: true, host: '239.255.0.1', port: 2238, id: 'HL2TRX-test' })).toEqual({ on: true, host: '239.255.0.1', port: 2238, id: 'HL2TRX-test', accept: false, transmit: false });
    expect(cleanUdp({ on: 'yes', host: '', port: 70000, id: 5 })).toEqual(UDP_DEFAULT);
  });
  it('is the same with spaces aside', () => {
    expect(sameUdp({ ...UDP_DEFAULT, id: ' x ' }, { ...UDP_DEFAULT, id: 'x' })).toBe(true);
    expect(sameUdp({ ...UDP_DEFAULT, on: true }, UDP_DEFAULT)).toBe(false);
    expect(sameUdp({ ...UDP_DEFAULT, port: 2238 }, UDP_DEFAULT)).toBe(false);
  });
  it('takes no requests unless told to, and lets none transmit without taking them', () => {
    expect([UDP_DEFAULT.accept, UDP_DEFAULT.transmit]).toEqual([false, false]);
    expect(cleanUdp({ accept: true, transmit: true })).toMatchObject({ accept: true, transmit: true });
    expect(cleanUdp({ accept: false, transmit: true })).toMatchObject({ accept: false, transmit: false });
    expect(cleanUdp({ accept: 1, transmit: 'yes' })).toMatchObject({ accept: false, transmit: false });
    expect(sameUdp({ ...UDP_DEFAULT, accept: true }, UDP_DEFAULT)).toBe(false);
    expect(sameUdp({ ...UDP_DEFAULT, transmit: true }, UDP_DEFAULT)).toBe(false);
  });
  it('says in a line which programs talk to it', () => {
    const now = 1_000_000_000;
    const c = { ...UDP_DEFAULT, on: true };
    const st = { to: '127.0.0.1:2237', sent: 12, errors: 0, last_error: '', hears: false, taken: 0, refused: 0, last_refused: '', heard: [] };
    expect(udpLine(c, st, now)).toBe('12 messages sent to 127.0.0.1:2237. No program has sent anything back yet');
    const p = { from: '127.0.0.1', says: '', at_ms: now - 5000, asked: 'answer CQ K1ABC' };
    expect(udpLine(c, { ...st, heard: [p] }, now)).toBe('A program talking to it: 127.0.0.1, last asked “answer CQ K1ABC” 5 s ago (not done: its requests are off)');
    const on = { ...c, accept: true };
    expect(udpLine(on, { ...st, hears: true, heard: [p, { ...p, from: '10.0.0.2', says: '1.2', asked: '' }] }, now)).toBe('2 programs talking to it: 127.0.0.1, 10.0.0.2 (1.2), last asked “answer CQ K1ABC” 5 s ago');
    expect(udpLine(on, st, now)).toContain('A group address takes no requests');
    expect(udpLine(on, { ...st, hears: true, refused: 2, last_refused: 'for the id "X"' }, now)).toContain('Requests refused: for the id "X"');
    expect(udpLine(c, { ...st, sent: 0, last_error: 'no such host' }, now)).toBe('Can’t send to 127.0.0.1:2237: no such host');
  });
});

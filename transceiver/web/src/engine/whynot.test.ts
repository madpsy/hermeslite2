import { describe, expect, it } from 'vitest';
import * as W from './whynot';

const f = (more: Record<string, string> = {}) => ({ CALL: 'K1ABC', QSO_DATE: '20261210', TIME_ON: '1430', BAND: '20m', MODE: 'CW', STATION_CALLSIGN: 'M0ABC', ...more });
const T = Date.UTC(2026, 11, 10, 14, 30);
const DAY = 86_400_000;
const facts = (p: Partial<W.Facts> = {}): W.Facts => ({ fields: f(), lotwLast: undefined, unmatched: [], ...p });
const lotw = (p: Partial<W.Facts>) => W.whyNot(facts(p)).find((r) => r.service === 'lotw');
const sent = { up: { lotw: { state: 'sent' as const, at: T } } };

describe("why a QSO isn't confirmed, from what is known", () => {
  it('LoTW: not sent, waiting, stopped, failed, not set up', () => {
    expect(lotw({ lotwLast: T + DAY })).toMatchObject({ why: 'Not sent to LoTW. K1ABC uses LoTW (last sent there 2026-12-11)', todo: 'Uploads… → send those not sent yet', uploads: true });
    expect(lotw({ sends: { lotw: false } })?.why).toBe('Not sent: this logbook doesn’t send to LoTW');
    expect(lotw({ up: { lotw: { state: 'pending' } } })).toMatchObject({ why: 'Waiting to go to LoTW', uploads: false });
    expect(lotw({ up: { lotw: { state: 'failed', error: 'no certificate' } } })).toMatchObject({ why: 'Not sent to LoTW: no certificate', uploads: true });
    expect(lotw({ up: { lotw: { state: 'stopped', error: 'LoTW: expired: stopped' } } })?.why).toBe('Waiting, but uploads to LoTW are stopped: expired');
  });
  it('LoTW: sent, and they are no user, haven’t sent since, have but not this one, or it isn’t known', () => {
    expect(lotw({ ...sent, lotwLast: null })).toMatchObject({ why: 'Sent, but K1ABC isn’t in LoTW’s list of users', todo: 'A QSL card is likelier' });
    expect(lotw({ ...sent, lotwLast: T - 5 * DAY })?.why).toBe('Sent; K1ABC last sent to LoTW on 2026-12-05, before this QSO');
    expect(lotw({ ...sent, lotwLast: T + DAY })?.why).toMatch(/^Sent; K1ABC has sent to LoTW since \(2026-12-11\), but not this QSO, or with another band, mode or time/);
    expect(lotw({ ...sent, lotwLast: undefined })?.why).toBe('Sent; they haven’t confirmed it there');
    // (sent by the program it came from)
    expect(lotw({ fields: f({ LOTW_QSL_SENT: 'Y' }), lotwLast: null })?.why).toMatch(/^Sent, but/);
  });
  it('a confirmation that came and fits otherwise: what differs; not one of another call, service or day', () => {
    const u = { service: 'lotw', call: 'K1ABC', station: 'M0ABC', band: '40m', mode: 'CW', time_s: (T + 65 * 60_000) / 1000 };
    expect(lotw({ ...sent, lotwLast: T + DAY, unmatched: [u] })).toMatchObject({ why: 'K1ABC has it at LoTW otherwise: 40m, not 20m; 15:35, not 14:30', rank: 100 });
    expect(lotw({ ...sent, unmatched: [{ ...u, band: '20m', mode: 'SSB', time_s: T / 1000 }] })?.why).toBe('K1ABC has it at LoTW otherwise: SSB, not CW');
    expect(lotw({ ...sent, unmatched: [{ ...u, band: '20m', station: 'M0ABC/P', time_s: T / 1000 }] })?.why).toBe('K1ABC has it at LoTW otherwise: with M0ABC/P, not M0ABC');
    expect(lotw({ ...sent, unmatched: [{ ...u, band: '20m', time_s: T / 1000 + 600 }] })).toMatchObject({ why: 'It’s confirmed at LoTW, and fits now that this QSO was changed', uploads: true });
    // (LoTW's word for a data mode it has no name for)
    expect(lotw({ ...sent, fields: f({ MODE: 'MFSK', SUBMODE: 'JS8' }), unmatched: [{ ...u, mode: 'DATA', time_s: T / 1000 }] })?.why).toBe('K1ABC has it at LoTW otherwise: 40m, not 20m');
    for (const x of [{ ...u, call: 'K1ABD' }, { ...u, service: 'eqsl' }, { ...u, time_s: u.time_s + 200_000 }]) expect(lotw({ ...sent, unmatched: [x] })?.why).toBe('Sent; they haven’t confirmed it there');
  });
  it('a card: none sent, sent, asked for, not wanted; its manager named', () => {
    const card = (more: Record<string, string>) => W.whyNot(facts({ fields: f(more) })).find((r) => r.service === 'card');
    expect(card({ QSL_VIA: 'W1XX' })).toMatchObject({ why: 'No card sent', todo: 'Send one via W1XX, then mark it sent' });
    expect(card({ QSL_SENT: 'Y', QSLSDATE: '20261212' })?.why).toBe('Your card went 2026-12-12; none has come back');
    expect(card({ QSL_SENT: 'R' })?.why).toBe('A card is to be sent');
    expect(card({ QSL_RCVD: 'I' })).toMatchObject({ why: 'Marked as not wanted', rank: 0 });
    expect(card({ QSL_RCVD: 'Y' })).toBeUndefined();
  });
  it('eQSL never guesses whether they use it; Club Log and QRZ.com only where this logbook sends', () => {
    const r = (p: Partial<W.Facts>) => W.whyNot(facts(p)).map((x) => x.service);
    expect(W.whyNot(facts({ up: { eqsl: { state: 'sent' } } })).find((x) => x.service === 'eqsl')?.why).toMatch(/isn’t known here/);
    expect(r({})).toEqual(['lotw', 'card', 'eqsl']);
    expect(r({ sends: { clublog: true } })).toContain('clublog');
    expect(r({ up: { qrz: { state: 'sent' } } })).toContain('qrz');
    expect(r({ fields: f({ LOTW_QSL_RCVD: 'Y', EQSL_QSL_RCVD: 'Y', QSL_RCVD: 'Y' }) })).toEqual([]);
  });
  it('the best way: LoTW for its users, a card for others, and only what the award takes', () => {
    const best = (p: Partial<W.Facts>, by: ('card' | 'lotw')[] = ['card', 'lotw']) => W.bestWay(facts(p), by)?.service;
    expect(best({ lotwLast: T + DAY })).toBe('lotw');
    expect(best({ lotwLast: null })).toBe('card');
    expect(best({ lotwLast: T + DAY }, ['card'])).toBe('card');
    expect(best({ lotwLast: null, fields: f({ QSL_RCVD: 'I' }) })).toBe('lotw');
    expect([W.likely(T, T + 1), W.likely(T, T - 1), W.likely(T, undefined), W.likely(T, null)]).toEqual([3, 2, 1, 0]);
  });
});

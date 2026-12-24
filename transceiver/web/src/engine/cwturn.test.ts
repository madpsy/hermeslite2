import { describe, expect, it } from 'vitest';
import { CwOver, QUIET_MS, QUIET_TEXT_MS, REPLY_MS, STALE_MS, UNSURE_MS, memoryFor, overs, oursOf, read, say, wordsOf, type Ours, type Turn } from './cwturn';
import { DEFAULT_MEMORIES } from './cwmem';

const ME = 'M0ABC';
/** The latest over's turn. */
const turn = (text: string, o: { ours?: Ours; their?: string; split?: boolean; me?: string } = {}) =>
  read(wordsOf(text), { me: o.me ?? ME, their: o.their ?? '', ours: o.ours ?? null, split: o.split ?? false });
const short = (t: Turn | null) => (t ? [t.s, 'who' in t ? t.who : 'heard' in t ? t.heard : '', 'want' in t ? t.want : ''].filter(Boolean).join(' ') : null);
const t = (...a: Parameters<typeof turn>) => short(turn(...a).turn);

describe('whose turn, from what was read', () => {
  it('a CQ, once it has ended', () => {
    expect(t('CQ CQ DE K1ABC K1ABC K')).toBe('yours K1ABC call');
    expect(t('CQ CQ DE K1ABC K1ABC')).toBe('yours K1ABC call');
    expect(t('CQ TEST K1ABC K1ABC TEST')).toBe('yours K1ABC call');
    expect(t('CQ TEST K1ABC')).toBe('yours K1ABC call');
    expect(t('CQ DX DE JA1XYZ/P <KN>')).toBe('yours JA1XYZ/P call');
    expect(t('TU K1ABC QRZ?')).toBe('yours K1ABC call');
    // (still going, or no one named yet)
    expect(t('CQ CQ CQ')).toBeNull();
    expect(t('CQ CQ DE')).toBeNull();
    expect(turn('CQ CQ DE').forUs).toBe(true);
  });

  it('UP: only with a split', () => {
    expect(t('CQ DE K1ABC UP')).toBe('up call');
    expect(t('CQ DE K1ABC UP 2')).toBe('up call');
    expect(t('TU K1ABC QRZ UP5')).toBe('up call');
    expect(t('CQ DE K1ABC UP', { split: true })).toBe('yours K1ABC call');
  });

  it('an answer to our CQ', () => {
    for (const s of ['K1ABC', 'K1ABC K1ABC', 'DE K1ABC K1ABC K', 'M0ABC DE K1ABC K1ABC KN', 'M0ABC DE K1ABC']) expect(t(s, { ours: 'cq' }), s).toBe('yours K1ABC exch');
    // (not for us)
    expect(t('N1XX DE K1ABC K', { ours: 'cq' })).toBe('hold N1XX');
  });

  it('an answer to our call', () => {
    expect(t('M0ABC 5NN', { ours: 'call' })).toBe('yours exch');
    expect(t('M0ABC 5NN 123', { ours: 'call', their: 'K1ABC' })).toBe('yours exch');
    expect(t('M0ABC DE K1ABC UR 599 599 K', { ours: 'call', their: 'K1ABC' })).toBe('yours K1ABC exch');
    expect(t('N1XX 5NN', { ours: 'call', their: 'K1ABC' })).toBe('hold N1XX');
    expect(t('AGN?', { ours: 'call' })).toBe('yours call');
    expect(t('AGN AGN', { ours: 'over' })).toBe('yours repeat');
  });

  it('part of a call', () => {
    for (const s of ['M0A?', 'M0A ?', 'ABC?', 'M0?BC']) expect(t(s, { ours: 'call' }), s).toMatch(/^probably .* call$/);
    expect(t('K1A?', { ours: 'call' })).toBe('hold K1A?');
    expect(t('W9? W9?', { ours: 'call' })).toBe('hold W9?');
    // (a letter wrong)
    expect(t('M0ABD DE K1XYZ KN', { their: 'K1XYZ' })).toBe('probably M0ABD call');
    expect(t('N1XX DE K1ABC KN')).toBe('hold N1XX');
  });

  it('a ragchew: our over, theirs, prosigns however they are read', () => {
    for (const end of ['K', 'KN', 'BK', '<BK>', '<KN>', '(']) expect(t(`R TNX FER CALL NAME BOB BOB HW CPY ${end}`, { ours: 'over', their: 'K1ABC' }), end).toBe('yours type');
    expect(t('BK FB OM WX SUNNY BK', { ours: 'over' })).toBe('yours type');
    expect(t('M0ABC DE K1ABC R R SOLID CPY K', { ours: 'over' })).toBe('yours K1ABC type');
    expect(t('HW CPY?', { ours: 'over' })).toBe('yours repeat');
    // (nothing said)
    expect(t('R TNX FER CALL NAME', { ours: 'over' })).toBeNull();
    expect(turn('R TNX FER CALL NAME', { ours: 'over' }).forUs).toBe(true);
  });

  it('a contest exchange, and the end', () => {
    expect(t('TU 5NN 123', { ours: 'over' })).toBe('yours tu');
    expect(t('TU', { ours: 'over' })).toBe('bye tu');
    expect(t('M0ABC DE K1ABC TU 73 <SK>', { ours: 'over' })).toBe('bye K1ABC tu');
    expect(t('TNX QSO 73 E E', { ours: 'over' })).toBe('bye tu');
    expect(t('73 SK DE K1ABC K', { ours: 'over', their: 'K1ABC' })).toMatch(/^bye/);
  });

  it('others’ QSOs: hold, never your turn', () => {
    expect(t('N1XX DE K1ABC UR 599 K')).toBe('hold N1XX');
    expect(t('N1XX DE K1ABC UR 599 K K1ABC DE N1XX TNX')).toBeNull();
    expect(t('N1XX DE K1ABC UR 599 K R R 599 K')).toBe('hold K1ABC');
    expect(t('N1XX DE K1ABC TU 73 SK')).toBe('hold N1XX');
    expect(t('R R FB K')).toBeNull();
    expect(turn('R R FB').forUs).toBe(false);
  });

  it('the latest over is the one that counts', () => {
    expect(t('N1XX DE K1ABC TU 73 SK CQ CQ DE K1ABC K')).toBe('yours K1ABC call');
    expect(t('CQ CQ DE K1ABC K N1XX N1XX')).toBeNull();
    // (two overs to us, not answered between)
    expect(t('M0ABC DE K1ABC HW CPY? K R UR 599 K', { ours: 'over' })).toBe('yours K1ABC tu');
    expect(t('M0ABC DE K1ABC GM BOB UR 599 599 QTH OHIO OHIO K', { ours: 'over' })).toBe('yours K1ABC type');
  });

  it('our own call with /P, theirs too; no call set: still a CQ, never "yours" by name', () => {
    expect(t('M0ABC/P DE K1ABC KN', { their: 'K1ABC/4' })).toBe('yours K1ABC exch');
    expect(t('M0ABC DE K1ABC KN', { me: '' })).toBe('hold M0ABC');
    expect(t('CQ DE K1ABC K', { me: '' })).toBe('yours K1ABC call');
    expect(t('K1A?', { me: '' })).toBeNull();
  });
});

describe('reading the copy', () => {
  it('words: prosigns, static and unsure words', () => {
    expect(wordsOf('E T CQ  DE k1abc <AR> + ( E E')).toEqual(['CQ', 'DE', 'K1ABC', 'AR', 'AR', 'KN']);
    expect(wordsOf('ABC K', '11199')).toEqual(['K']);
    expect(wordsOf('ABC K', '12999')).toEqual(['ABC', 'K']);
    expect(wordsOf('')).toEqual([]);
  });
  it('overs', () => {
    expect(overs(['A', 'K', 'B', 'SK', 'K', 'C'])).toEqual([['A', 'K'], ['B', 'SK', 'K'], ['C']]);
    expect(overs(['BK', 'A', 'BK'])).toEqual([['BK', 'A', 'BK']]);
    expect(overs(['BK'])).toEqual([['BK']]);
    expect(overs(['73', 'SK', 'DE', 'X', 'K', 'B'])).toEqual([['73', 'SK', 'DE', 'X', 'K'], ['B']]);
    expect(overs([])).toEqual([]);
  });
  it('what we sent', () => {
    expect(oursOf('CQ TEST M0ABC', ME)).toBe('cq');
    expect(oursOf('M0ABC', ME)).toBe('call');
    expect(oursOf('K1ABC DE M0ABC K', ME)).toBe('call');
    expect(oursOf('K1ABC 5NN TT1', ME)).toBe('over');
    expect(oursOf('  ', ME)).toBeNull();
  });
});

describe('over time', () => {
  const at = { me: ME, their: '', split: false };
  const make = () => {
    const c = { now: 100_000 };
    const o = new CwOver(() => c.now);
    const nines = (s: string) => '9'.repeat(s.length);
    return { c, o, hear: (settled: string, pending = '') => o.take(settled, nines(settled), pending, nines(pending)), turn: (p = {}) => short(o.turn({ ...at, ...p })) };
  };

  it('needs silence and the end: told of the keying, as soon as it has stopped', () => {
    const { c, o, hear, turn } = make();
    expect(turn()).toBe('idle');
    // (a call half read isn't shown)
    hear('CQ CQ DE K1A');
    o.keying(0);
    expect(turn()).toBe('sending');
    hear('BC ', 'K');
    o.keying(0);
    expect(turn()).toBe('sending K1ABC');
    c.now += QUIET_MS - 1;
    o.keying(QUIET_MS - 1);
    expect(turn()).toBe('sending K1ABC');
    c.now += 1;
    o.keying(QUIET_MS);
    expect(turn()).toBe('yours K1ABC call');
    // (a slow sender: ten dits)
    o.keying(QUIET_MS, 150);
    expect(turn()).toBe('sending K1ABC');
    o.keying(1500, 150);
    expect(turn()).toBe('yours K1ABC call');
    // (heard again: not your turn)
    c.now += 200;
    o.keying(0);
    expect(turn()).toBe('sending K1ABC');
  });

  it('the keying not told: when no more is read', () => {
    const { c, o, hear, turn } = make();
    hear('CQ CQ DE K1ABC ', 'K');
    o.keying(NaN);
    c.now += QUIET_TEXT_MS - 1;
    expect(turn()).toBe('sending K1ABC');
    c.now += 1;
    expect(turn()).toBe('yours K1ABC call');
    // (static read as dits isn't more)
    hear(' E ', 'T');
    expect(turn()).toBe('yours K1ABC call');
    c.now += STALE_MS;
    expect(turn()).toBe('idle');
  });

  it('nothing said: not sure if it’s for us, nothing if it isn’t', () => {
    const a = make();
    a.o.sent('K1ABC UR 599 K', a.c.now + 1000);
    a.c.now += 1500;
    a.hear('R TNX FER RPRT');
    a.c.now += UNSURE_MS - 100;
    expect(a.turn()).toBe('sending');
    a.c.now += 100;
    expect(a.turn()).toBe('unsure again');
    const b = make();
    b.hear('R TNX FER RPRT');
    b.c.now += UNSURE_MS;
    expect(b.turn()).toBe('idle');
  });

  it('our CQ: sending, waiting, no reply, then nothing; an answer is an answer', () => {
    const { c, o, hear, turn } = make();
    hear('N1XX DE K1ABC TU 73 SK ', 'K');
    o.sent('CQ CQ ', c.now + 1000);
    o.sent('DE M0ABC K ', c.now + 3000);
    expect(turn()).toBe('own');
    // (read while we send: a sidetone, not them)
    hear('CQ CQ DE M0ABC K');
    c.now += 3000;
    expect(o.turn(at)).toEqual({ s: 'waiting', left: 1 });
    c.now += REPLY_MS / 2;
    expect(o.turn(at)).toEqual({ s: 'waiting', left: 0.5 });
    c.now += REPLY_MS / 2;
    expect(turn()).toBe('noreply cq');
    hear('K1ABC K1ABC ');
    expect(turn()).toBe('sending K1ABC');
    c.now += QUIET_TEXT_MS;
    expect(turn()).toBe('yours K1ABC exch');
    const z = make();
    z.o.sent('CQ', z.c.now + 1000);
    z.c.now += 60_000;
    expect(z.turn()).toBe('idle');
  });

  it('what was still being read as we started isn’t their answer', () => {
    const { c, o, hear, turn } = make();
    hear('CQ DE ', 'K1ABC K');
    o.sent('M0ABC', c.now + 2000);
    hear('', 'K1ABC K');
    c.now += 2100;
    hear('K1ABC K', '');
    expect(turn()).toBe('waiting');
    hear(' M0ABC 5NN');
    c.now += QUIET_TEXT_MS;
    expect(turn()).toBe('yours exch');
  });

  it('stopped short, a paddle, a retune', () => {
    const { c, o, hear, turn } = make();
    o.sent('CQ CQ CQ', c.now + 20_000);
    c.now += 1000;
    o.stopped();
    expect(turn()).toBe('waiting');
    o.setKeyed(true);
    expect(turn()).toBe('own');
    c.now += 60_000;
    expect(turn()).toBe('own');
    o.setKeyed(false);
    expect(turn()).toBe('waiting');
    hear('FB OM K');
    c.now += QUIET_TEXT_MS;
    expect(turn()).toBe('yours type');
    o.reset();
    expect(turn()).toBe('idle');
  });

  it('a silence, then another over: the old one doesn’t colour it', () => {
    const { c, hear, turn } = make();
    hear('CQ DE K1ABC K');
    c.now += 20_000;
    hear('R R FB');
    c.now += QUIET_TEXT_MS;
    expect(turn()).toBe('sending');
  });

  it('hours of text are not kept, and an over is still found', () => {
    const { c, hear, turn } = make();
    for (let i = 0; i < 2000; i++) hear('N1XX DE K1ABC FB K ');
    hear('CQ CQ DE W9XYZ W9XYZ K');
    c.now += QUIET_TEXT_MS;
    expect(turn()).toBe('yours W9XYZ call');
  });
});

describe('the lamp', () => {
  it('marks the memory that fits, by what it sends', () => {
    const m = (text: string) => ({ label: '', text, key: '' });
    expect((['cq', 'call', 'exch', 'tu', 'again', 'repeat', 'type'] as const).map((w) => memoryFor(DEFAULT_MEMORIES, w))).toEqual([0, 3, 1, 2, 6, 5, -1]);
    expect(memoryFor([m(''), m('{CALL} DE {MYCALL} K')], 'call')).toBe(1);
    expect(memoryFor([m('TNX {CALL} 73 <SK>')], 'tu')).toBe(0);
    expect(memoryFor([], 'cq')).toBe(-1);
  });
  it('says each state', () => {
    expect(say({ s: 'yours', who: 'K1ABC', want: 'exch' }, '2').text).toBe('Your turn · 2');
    expect(say({ s: 'yours', who: '', want: 'type' }, '').text).toBe('Your turn · type');
    expect(say({ s: 'hold', who: '' }, '').text).toBe('Hold');
    expect(say({ s: 'sending', who: '' }, '').text).toBe('Sending');
    expect(say({ s: 'bye', who: '', want: 'tu' }, '3').text).toBe('73 · log it · 3');
  });
});

import { describe, expect, it } from 'vitest';
import * as W from './watch';

const heard = (p: Partial<W.Heard> = {}): W.Heard => ({ call: '3D2AG', band: '20m', mode: 'FT8', hz: 14_074_000, snr: -12, at: 0, source: 'skimmer', cq: true, cqTo: '', grid: 'RH91', text: 'CQ 3D2AG RH91', ...p });
const fiji = { name: 'Fiji', continent: 'OC' };
const ctx = (p: Partial<W.WantedCtx> = {}): W.WantedCtx => ({ entity: fiji, myContinent: 'EU', slot: { worked: 'dxcc', confirmed: 'dxcc' }, evidence: () => null, ...p });
const want = (p: Partial<W.Wanted> = {}): W.Wanted => ({ ...W.newWanted('a'), entities: ['Fiji'], ...p });

describe('FT messages', () => {
  it('reads the sender, its CQ and direction, and a message to me', () => {
    expect(W.fromFt('CQ 3D2AG RH91', 'M9PSY')).toEqual({ call: '3D2AG', grid: 'RH91', cq: true, cqTo: '', toMe: false });
    expect(W.fromFt('CQ DX 3D2AG RH91', 'M9PSY')).toMatchObject({ call: '3D2AG', cq: true, cqTo: 'DX' });
    expect(W.fromFt('CQ POTA K1ABC FN42', 'M9PSY')).toMatchObject({ call: 'K1ABC', cq: true, cqTo: 'POTA' });
    expect(W.fromFt('M9PSY 3D2AG -15', 'M9PSY')).toMatchObject({ call: '3D2AG', cq: false, toMe: true });
    expect(W.fromFt('M9PSY/P 3D2AG RR73', 'M9PSY')).toMatchObject({ toMe: true });
    expect(W.fromFt('G4ABC 3D2AG -15', 'M9PSY')).toMatchObject({ toMe: false });
    // a fox's: RR73 to one, a report to me
    expect(W.fromFt('K1ABC RR73; M9PSY <3D2AG> -08', 'M9PSY')).toMatchObject({ call: '3D2AG', toMe: true });
    expect(W.fromFt('<...> 3D2AG RH91', 'M9PSY')).toMatchObject({ call: '3D2AG', toMe: false });
    expect(W.fromFt('TNX 73 GL', 'M9PSY')).toBeNull();
  });
});

describe('calls', () => {
  it('tells calls from reports and words', () => {
    for (const c of ['G4ABC', '3D2AG', 'M9PSY', 'VK9/G4ABC', 'G4ABC/P', 'K1A', '9A1A']) expect(W.isCallWord(c)).toBe(true);
    for (const c of ['5NN', '599', 'TEST', 'CQ', 'DE', 'TU', 'K', 'RST', 'R5', '73']) expect(W.isCallWord(c)).toBe(false);
    expect(W.sameStation('G4ABC/P', 'G4ABC')).toBe(true);
    expect(W.sameStation('G4ABC', 'G4ABD')).toBe(false);
  });
});

describe('CW and RTTY copy', () => {
  it('finds a CQ with the call sent twice, and its direction', () => {
    expect(W.textCqs('CQ CQ DE 3D2AG 3D2AG K')).toEqual([{ call: '3D2AG', to: '' }]);
    expect(W.textCqs('cq cq cq de g4abc g4abc g4abc pse k')).toEqual([{ call: 'G4ABC', to: '' }]);
    expect(W.textCqs('CQ DX 3D2AG 3D2AG')).toEqual([{ call: '3D2AG', to: 'DX' }]);
    expect(W.textCqs('CQ TEST K1ABC K1ABC')).toEqual([{ call: 'K1ABC', to: 'TEST' }]);
    expect(W.textCqs('CQ POTA DE K1ABC K1ABC K')).toEqual([{ call: 'K1ABC', to: 'POTA' }]);
  });
  it("doesn't take a call read once, a report, or a call from another CQ", () => {
    expect(W.textCqs('CQ CQ DE 3D2AG K')).toEqual([]);
    expect(W.textCqs('CQ CQ DE 3D2AG 3D2AE K')).toEqual([]); // two readings that disagree
    expect(W.textCqs('CQ 5NN 5NN TU')).toEqual([]);
    expect(W.textCqs('CQ DE G4ABC CQ DE G4ABC')).toEqual([]); // once in each CQ is not twice in one
    expect(W.textCqs('CQ CQ DE 3D2AG 3D2AG K   CQ CQ DE 3D2AG 3D2AG K')).toEqual([{ call: '3D2AG', to: '' }]); // once each
    expect(W.textCqs('G4ABC DE 3D2AG 3D2AG')).toEqual([]); // no CQ
  });
  it('finds who calls me', () => {
    expect(W.textToMe('M9PSY DE 3D2AG K', 'M9PSY')).toEqual(['3D2AG']);
    expect(W.textToMe('M9PSY M9PSY DE G4ABC G4ABC KN', 'M9PSY')).toEqual(['G4ABC']);
    expect(W.textToMe('M9PSY/P DE G4ABC', 'M9PSY')).toEqual(['G4ABC']);
    expect(W.textToMe('G4ABC DE M9PSY K', 'M9PSY')).toEqual([]); // me calling
    expect(W.textToMe('M9PSY 5NN', 'M9PSY')).toEqual([]);
    expect(W.textToMe('M9PSY DE G4ABC', '')).toEqual([]);
  });
});

describe('my call said', () => {
  it('as written, spelled or in phonetics', () => {
    expect(W.saysCall('M9PSY this is 3D2AG', 'M9PSY')).toBe(true);
    expect(W.saysCall('mike nine papa sierra yankee you are five nine', 'M9PSY')).toBe(true);
    expect(W.saysCall('Mike 9 Papa Sierra Yankee', 'M9PSY')).toBe(true);
    expect(W.saysCall('M 9 P S Y', 'M9PSY')).toBe(true);
    expect(W.saysCall('Mike Niner Papa Sierra Yankee', 'M9PSY/P')).toBe(true);
  });
  it('not part of it, not broken by a word', () => {
    expect(W.saysCall('mike nine papa sierra', 'M9PSY')).toBe(false);
    expect(W.saysCall('mike nine papa the sierra yankee', 'M9PSY')).toBe(false);
    expect(W.saysCall('my name is Mike, nice day', 'M9PSY')).toBe(false);
    expect(W.saysCall('anything', '')).toBe(false);
  });
});

describe('the wanted list', () => {
  it('matches the entity calling CQ, with the level of what is new', () => {
    const m = W.matchWanted(heard(), [want()], ctx());
    expect(m).toMatchObject({ level: 'alarm', news: 'dxcc' });
    expect(W.matchWanted(heard(), [want()], ctx({ slot: { worked: 'band', confirmed: 'dxcc' } }))).toMatchObject({ level: 'warn', news: 'band' });
    expect(W.matchWanted(heard(), [want()], ctx({ slot: { worked: 'mode', confirmed: 'dxcc' } }))).toMatchObject({ level: 'warn', news: 'mode' });
  });
  it('another entity, band, mode, or no CQ: no', () => {
    // (PSK: any of its modes)
    for (const mode of ['PSK31', 'PSK63', 'QPSK31']) expect(W.matchWanted(heard({ mode }), [want({ modes: ['PSK'] })], ctx())).not.toBeNull();
    expect(W.matchWanted(heard(), [want({ modes: ['PSK'] })], ctx())).toBeNull();
    expect(W.matchWanted(heard(), [want({ entities: ['Tonga'] })], ctx())).toBeNull();
    expect(W.matchWanted(heard(), [want({ bands: ['40m', '15m'] })], ctx())).toBeNull();
    expect(W.matchWanted(heard(), [want({ bands: ['20m'] })], ctx())).not.toBeNull();
    expect(W.matchWanted(heard(), [want({ modes: ['CW'] })], ctx())).toBeNull();
    expect(W.matchWanted(heard({ cq: false }), [want()], ctx())).toBeNull();
    expect(W.matchWanted(heard({ cq: false }), [want({ trigger: 'heard' })], ctx())).not.toBeNull();
    expect(W.matchWanted(heard(), [want({ on: false })], ctx())).toBeNull();
    expect(W.matchWanted(heard(), [want()], ctx({ entity: null }))).toBeNull();
    expect(W.matchWanted(heard({ lowConfidence: true }), [want()], ctx())).toBeNull();
  });
  it('the minimum SNR', () => {
    expect(W.matchWanted(heard({ snr: -20 }), [want({ minSnr: -15 })], ctx())).toBeNull();
    expect(W.matchWanted(heard({ snr: -15 }), [want({ minSnr: -15 })], ctx())).not.toBeNull();
    expect(W.matchWanted(heard({ snr: null }), [want({ minSnr: -15 })], ctx())).not.toBeNull();
  });
  it('directed CQs that leave me out are skipped, unless asked', () => {
    expect(W.matchWanted(heard({ cqTo: 'NA' }), [want()], ctx())).toBeNull();
    expect(W.matchWanted(heard({ cqTo: 'EU' }), [want()], ctx())).not.toBeNull();
    expect(W.matchWanted(heard({ cqTo: 'DX' }), [want()], ctx())).not.toBeNull();
    expect(W.matchWanted(heard({ cqTo: 'DX' }), [want()], ctx({ myContinent: 'OC' }))).toBeNull();
    expect(W.matchWanted(heard({ cqTo: 'POTA' }), [want()], ctx())).not.toBeNull();
    expect(W.matchWanted(heard({ cqTo: 'NA' }), [want({ directed: true })], ctx())).not.toBeNull();
  });
  it('while needed: always, until worked, until confirmed', () => {
    const worked: W.Slot = { worked: 'worked', confirmed: 'dxcc' };
    const confirmed: W.Slot = { worked: 'worked', confirmed: 'worked' };
    expect(W.matchWanted(heard(), [want()], ctx({ slot: worked }))).toBeNull();
    expect(W.matchWanted(heard(), [want({ need: 'confirmed' })], ctx({ slot: worked }))).toMatchObject({ level: 'info', news: 'unconfirmed' });
    expect(W.matchWanted(heard(), [want({ need: 'confirmed' })], ctx({ slot: confirmed }))).toBeNull();
    expect(W.matchWanted(heard(), [want({ need: 'always' })], ctx({ slot: confirmed }))).toMatchObject({ level: 'info', news: '' });
    // no logbook: needed
    expect(W.matchWanted(heard(), [want()], ctx({ slot: { worked: null, confirmed: null } }))).toMatchObject({ level: 'info' });
  });
  it('any entity still needed', () => {
    const any = want({ entities: [], any: true });
    expect(W.matchWanted(heard(), [any], ctx())).not.toBeNull();
    expect(W.matchWanted(heard(), [{ ...any, need: 'always' }], ctx({ slot: { worked: 'worked', confirmed: 'worked' } }))).toBeNull();
  });
  it('heard me: strict takes sent or reported, nearby takes a neighbour too, none none', () => {
    let asked = 0;
    const sent: W.HeardEvidence = { kind: 'sent', ageMs: 60_000 };
    const near: W.HeardEvidence = { kind: 'nearby', by: '3D2XX', snr: -18, ageMs: 600_000 };
    const ev = (e: W.HeardEvidence | null) => () => (asked++, e);
    expect(W.matchWanted(heard(), [want({ heardMe: 'strict' })], ctx({ evidence: ev(sent) }))).toMatchObject({ evidence: sent });
    expect(W.matchWanted(heard(), [want({ heardMe: 'strict' })], ctx({ evidence: ev(near) }))).toBeNull();
    expect(W.matchWanted(heard(), [want({ heardMe: 'nearby' })], ctx({ evidence: ev(near) }))).toMatchObject({ evidence: near });
    expect(W.matchWanted(heard(), [want({ heardMe: 'nearby' })], ctx({ evidence: ev(null) }))).toBeNull();
    asked = 0;
    W.matchWanted(heard(), [want()], ctx({ evidence: ev(sent) }));
    expect(asked).toBe(0);
  });
  it('the first entry that matches, in order', () => {
    const a = want({ id: 'a', modes: ['CW'] });
    const b = want({ id: 'b', note: 'any mode' });
    expect(W.matchWanted(heard(), [a, b], ctx())?.entry.id).toBe('b');
  });
  it('a saved list cleaned', () => {
    const l = W.cleanWanted([{ id: 'x', entities: ['Fiji', 'Fiji', 3], bands: ['20m', 'bogus'], modes: ['FT8', 'NOSUCH'], trigger: 'heard', heardMe: 'nearby', need: 'confirmed', minSnr: -99, note: 'n' }, { id: 'empty' }, null, 'x']);
    expect(l).toEqual([{ ...W.newWanted('x'), entities: ['Fiji'], bands: ['20m'], modes: ['FT8'], trigger: 'heard', heardMe: 'nearby', need: 'confirmed', minSnr: -40, note: 'n' }, W.newWanted('empty')]);
    expect(W.matchWanted(heard(), [W.newWanted('empty')], ctx())).toBeNull(); // (one naming none matches nothing)
    expect(W.cleanWanted('nonsense')).toEqual([]);
    expect(W.cleanWanted([{ any: true }])[0]).toMatchObject({ any: true, on: true, need: 'worked', trigger: 'cq' });
  });
  it('evidence in words', () => {
    expect(W.evidenceText({ kind: 'hears', snr: -15, ageMs: 4 * 60_000 })).toBe('heard you at −15 dB, 4 min ago');
    expect(W.evidenceText({ kind: 'sent', ageMs: 30_000 })).toBe('sent your call just now');
    expect(W.evidenceText({ kind: 'nearby', by: 'VK2XX', snr: null, ageMs: 10 * 60_000 })).toBe('you were heard nearby by VK2XX, 10 min ago');
  });
  it('nearby: the latest reporter in the entity on the band', () => {
    const of = (c: string) => (c.startsWith('3D2') ? 'Fiji' : 'England');
    const spots: W.MySpot[] = [
      { rx: 'G4ABC', band: '20m', snr: -3, tMs: 900 },
      { rx: '3D2XX', band: '20m', snr: -18, tMs: 500 },
      { rx: '3D2YY', band: '20m', snr: -10, tMs: 700 },
      { rx: '3D2ZZ', band: '40m', snr: -1, tMs: 950 },
    ];
    expect(W.nearbyOf(spots, 'Fiji', '20m', 1000, 600, of)).toEqual({ kind: 'nearby', by: '3D2YY', snr: -10, ageMs: 300 });
    expect(W.nearbyOf(spots, 'Fiji', '20m', 1000, 200, of)).toBeNull();
  });
});

describe('the watchlist', () => {
  it('calls, prefixes and grids', () => {
    const words = W.cleanWatch('g4abc, VK9* jo01  RH91ab 5NN junk G4ABC');
    expect(words).toEqual(['G4ABC', 'VK9*', 'JO01', 'RH91AB']);
    expect(W.watchMatch({ call: 'G4ABC/P', grid: '' }, words)).toBe('G4ABC');
    expect(W.watchMatch({ call: 'VK9XX', grid: '' }, words)).toBe('VK9*');
    expect(W.watchMatch({ call: 'G0XYZ', grid: 'JO01' }, words)).toBe('JO01');
    expect(W.watchMatch({ call: 'G0XYZ', grid: 'JO01AB' }, words)).toBe('JO01');
    expect(W.watchMatch({ call: '3D2AG', grid: 'RH91' }, words)).toBe('RH91AB'); // a 4-character grid within a 6
    expect(W.watchMatch({ call: '3D2AG', grid: 'RH92' }, words)).toBeNull();
    expect(W.watchMatch({ call: 'G4ABD', grid: '' }, words)).toBeNull();
  });
});

describe('DXpeditions', () => {
  const day = 86_400_000;
  const d: W.Dx = { call: '3Y0J', prefixOnly: false, entity: 'Bouvet', startUnix: (10 * day) / 1000, endUnix: (20 * day - 1000) / 1000, operatingCalls: ['3Y0K'] };
  it('the operation a call is, while it runs', () => {
    expect(W.dxpedOf('3Y0J', [d], 15 * day)).toBe(d);
    expect(W.dxpedOf('3Y0K', [d], 15 * day)).toBe(d);
    expect(W.dxpedOf('3Y0J/P', [d], 15 * day)).toBe(d);
    expect(W.dxpedOf('3Y0J', [d], 5 * day)).toBeNull();
    expect(W.dxpedOf('3Y0J', [d], 25 * day)).toBeNull();
    expect(W.dxpedOf('3Y0J', [{ ...d, prefixOnly: true }], 15 * day)).toBeNull();
  });
  it('its last day, and QRT', () => {
    expect(W.lastDay(d, 19.5 * day)).toBe(true);
    expect(W.lastDay(d, 18.5 * day)).toBe(false);
    expect(W.lastDay(d, 20.5 * day)).toBe(false);
    expect(W.saysQrt('qrt now tnx all')).toBe(true);
    expect(W.saysQrt('QRV 14025')).toBe(false);
  });
});

describe('band openings', () => {
  const min = 60_000;
  const listen = (o: W.Openings, from: number, to: number) => {
    for (let t = from; t <= to; t += 15_000) o.cycle('6m', t);
  };
  it('a continent filling a band listened to for the hour, once', () => {
    const o = new W.Openings();
    listen(o, 0, 75 * min);
    o.add('6m', 'EU', 'G4ABC', 20 * min, -10);
    for (let i = 0; i < 7; i++) o.add('6m', 'EU', `G${i}AA`, 70 * min + i * 1000, -20 + i);
    o.add('6m', 'EU', 'G0AA', 71 * min, -2);
    const got = o.check(75 * min);
    expect(got).toHaveLength(1);
    expect(got[0]).toMatchObject({ band: '6m', continent: 'EU', stations: 7, before: 0.2 });
    expect(got[0]!.calls[0]).toBe('G0AA');
    expect(o.check(76 * min)).toEqual([]); // said once
  });
  it('not a band always busy, not too few, not one just tuned to', () => {
    const busy = new W.Openings();
    listen(busy, 0, 75 * min);
    for (let t = 0; t <= 75 * min; t += min) busy.add('6m', 'EU', `G${t / min}AA`, t, -10);
    expect(busy.check(75 * min)).toEqual([]);
    const few = new W.Openings();
    listen(few, 0, 75 * min);
    for (let i = 0; i < 5; i++) few.add('6m', 'EU', `G${i}AA`, 70 * min, -10);
    expect(few.check(75 * min)).toEqual([]);
    const fresh = new W.Openings();
    listen(fresh, 60 * min, 75 * min);
    for (let i = 0; i < 9; i++) fresh.add('6m', 'EU', `G${i}AA`, 70 * min, -10);
    expect(fresh.check(75 * min)).toEqual([]); // no hour to compare with
  });
});

describe('new confirmations', () => {
  const ent = (c: string) => (c.startsWith('3D2') ? 'Fiji' : c.startsWith('G') ? 'England' : c.startsWith('3Y') ? 'Bouvet' : null);
  const grp = (m: string) => (m === 'CW' ? 'CW' : m === 'SSB' ? 'PHONE' : 'DATA');
  const idx = (rows: [number, string, string, string, number][], book = 1): W.ConfIndex => ({ id: rows.map((r) => r[0]), book: rows.map(() => book), call: rows.map((r) => r[1]), band: rows.map((r) => r[2]), mode: rows.map((r) => r[3]), conf: rows.map((r) => r[4]) });
  it('the slots they fill, against what was confirmed before', () => {
    const before = idx([[1, 'G4ABC', '20m', 'FT8', 1], [2, '3D2AG', '20m', 'FT8', 0], [3, 'G4XYZ', '40m', 'CW', 0], [4, 'G4QQQ', '20m', 'FT8', 0], [5, '3Y0J', '20m', 'CW', 0], [6, '3Y0J', '15m', 'CW', 0]]);
    const after = idx([[1, 'G4ABC', '20m', 'FT8', 1], [2, '3D2AG', '20m', 'FT8', 1], [3, 'G4XYZ', '40m', 'CW', 1], [4, 'G4QQQ', '20m', 'FT8', 1], [5, '3Y0J', '20m', 'CW', 1], [6, '3Y0J', '15m', 'CW', 1], [7, 'G0NEW', '10m', 'FT8', 1]]);
    const r = W.newConfirmations(before, after, 1, ent, grp);
    expect(r.list.map((x) => [x.call, x.news])).toEqual([['3D2AG', 'dxcc'], ['G4XYZ', 'band'], ['G4QQQ', ''], ['3Y0J', 'dxcc'], ['3Y0J', 'band']]);
    expect(r.entities).toBe(3);
    const n = W.confirmationNote(r)!;
    expect(n.level).toBe('alarm');
    expect(n.title).toBe('4 needed confirmations: 2 new entities, 2 band slots');
    expect(n.body).toBe('3D2AG (Fiji, 20m FT8) · 3Y0J (Bouvet, 20m CW) · G4XYZ (England, 40m CW) · 3Y0J (Bouvet, 15m CW) · DXCC 3 confirmed');
  });
  it('one, and none needed, and another book, and an index from an older server', () => {
    const before = idx([[1, 'G4ABC', '20m', 'FT8', 1], [2, '3Y0J', '20m', 'CW', 0]]);
    const after = idx([[1, 'G4ABC', '20m', 'FT8', 1], [2, '3Y0J', '20m', 'CW', 1]]);
    expect(W.confirmationNote(W.newConfirmations(before, after, 1, ent, grp))).toEqual({ level: 'alarm', title: '3Y0J confirmed: Bouvet, DXCC 2', body: '20m CW · a new entity confirmed' });
    expect(W.newConfirmations(before, after, 2, ent, grp).list).toEqual([]);
    const dup = idx([[1, 'G4ABC', '20m', 'FT8', 1], [2, 'G4XYZ', '20m', 'FT8', 0]]);
    expect(W.confirmationNote(W.newConfirmations(dup, idx([[1, 'G4ABC', '20m', 'FT8', 1], [2, 'G4XYZ', '20m', 'FT8', 1]]), 1, ent, grp))).toBeNull();
    expect(W.newConfirmations({ ...before, conf: undefined }, after, 1, ent, grp).list).toEqual([]); // from an index without the column
  });
});

describe('coverage', () => {
  const run = (modes: string[], spots = false): W.Running => ({ modes: new Set(modes), spots });
  const e = (p: Partial<W.Wanted> = {}) => ({ ...W.newWanted('a'), entities: ['Fiji'], ...p });
  it('an entry something running can match', () => {
    expect(W.coverage(e(), run(['FT8']), false)).toBeNull();
    expect(W.coverage(e({ modes: ['FT8', 'CW'] }), run(['CW']), false)).toBeNull();
    expect(W.coverage(e({ modes: ['SSB'] }), run([], true), true)).toBeNull();
    expect(W.coverage(e({ modes: ['CW'] }), run([]), false, )).toBe('Nothing running hears CW now: start the skimmer or a decoder, or let spots count');
    expect(W.coverage(e(), run([]), false)).toBe('Nothing running hears anything now: start the skimmer or a decoder, or let spots count');
    expect(W.coverage(e({ modes: ['FT4'] }), run(['FT8'], true), false)).toBe('Nothing running hears FT4 now: start the skimmer or an FT decoder, or let spots count');
    expect(W.coverage(e({ modes: ['SSB'] }), run(['FT8']), false)).toBe('SSB is heard only in spots: let spots count, below');
    expect(W.coverage(e({ modes: ['WSPR'] }), run(['WSPR']), false)).toBe("WSPR stations don't call CQ: set it to “heard at all”");
    expect(W.coverage(e({ modes: ['WSPR'], trigger: 'heard' }), run(['WSPR']), false)).toBeNull();
    expect(W.coverage(e({ on: false }), run([]), false)).toBeNull();
  });
});

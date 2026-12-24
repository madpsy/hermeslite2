import { describe, expect, it } from 'vitest';
import * as J from './js8';

const T0 = 1_791_417_600_000;
const none = (): J.News => ({ frames: [], messages: [], rows: [], gone: [], calls: [], spots: [], runs: [] });
const frame = (p: Partial<J.News['frames'][number]>): J.News['frames'][number] => ({ utc: T0, submode: 0, snr: -10, dt: 0, freq: 900, kind: 0, quality: 1, unsure: false, frame: '------------', from: '', to: '', text: '', ...p });
const message = (p: Partial<J.News['messages'][number]>): J.News['messages'][number] => ({ utc: T0, heard: T0 + 13_000, submode: 0, snr: -10, freq: 900, from: 'K1ABC', to: 'W9XYZ', cmd: '', num: '', grid: '', text: '', relay: '', toMe: true, sum: true, ...p });
const call = (p: Partial<J.News['calls'][number]>): J.News['calls'][number] => ({ call: 'K1ABC', utc: T0, submode: 0, snr: -10, freq: 900, grid: '', cq: 0, ...p });
const row = (p: Partial<J.Row>): J.Row => ({ freq: 900, utc: T0, snr: '-10 dB', speed: 'N', cq: false, toMe: false, end: false, text: '', ...p });

describe('the speeds', () => {
  it('are JS8Call’s: periods, starts, widths, the receiver’s bits', () => {
    expect(J.SPEED_IDS.map((s) => [J.SPEEDS[s].submode, J.SPEEDS[s].bit, J.SPEEDS[s].periodMs, J.SPEEDS[s].startMs, J.SPEEDS[s].lengthMs, J.SPEEDS[s].widthHz])).toEqual([
      [4, 8, 30_000, 500, 25_280, 25],
      [0, 1, 15_000, 500, 12_640, 50],
      [1, 2, 10_000, 200, 7_900, 80],
      [2, 4, 6_000, 100, 3_950, 160],
      [8, 16, 4_000, 100, 2_528, 250],
    ]);
    expect(J.setOf(['normal', 'fast', 'slow', 'turbo'])).toBe(15);
    expect(J.setOf([])).toBe(0);
    expect(J.SPEED_IDS.filter(J.hasHeartbeat)).toEqual(['slow', 'normal', 'fast']);
    expect(J.isSpeed('toString')).toBe(false);
  });
  it('says how long frames take', () => {
    expect(J.takes(1, 'normal')).toBe('15 s');
    expect(J.takes(9, 'normal')).toBe('2 min 15 s');
    expect(J.takes(4, 'slow')).toBe('2 min');
  });
});

it('tells a callsign from a word, a group or a grid', () => {
  for (const c of ['K1ABC', 'W9XYZ', 'F/G4ABC', 'EA8/DL1AB', '2E0XYZ', 'K1ABC/P', 'KA1ABC']) expect(J.isCall(c), c).toBe(true);
  for (const c of ['', 'HELLO', '@ALLCALL', 'FN42', 'RR73', '<....>', '73', 'K1', '12345']) expect(J.isCall(c), c).toBe(false);
});

describe('what is heard', () => {
  it('a station: its grid kept, a longer one not undone; the last heard last; CQ and heartbeat and how it hears us', () => {
    const b = new J.Inbox();
    b.take({ ...none(), calls: [call({ grid: 'FN42AB' }), call({ call: 'W9XYZ', freq: 1500, submode: 1 })] }, 7_078_000);
    b.take({ ...none(), calls: [call({ grid: 'FN42', utc: T0 + 15_000, snr: -5, cq: T0 + 15_000 })], messages: [message({ cmd: 'HEARTBEAT', to: '@HB', toMe: false }), message({ cmd: 'SNR', num: '-12' })] }, 7_078_000);
    expect([...b.stations.keys()]).toEqual(['W9XYZ', 'K1ABC']);
    expect(b.stations.get('K1ABC')).toMatchObject({ grid: 'FN42AB', snr: -5, lastMs: T0 + 15_000, cqMs: T0 + 15_000, hbMs: T0, hearsMe: { snr: -12, atMs: T0 } });
    expect(b.stations.get('W9XYZ')!.speed).toBe('fast');
  });
  it('nothing that isn’t a callsign is a station', () => {
    const b = new J.Inbox();
    b.take({ ...none(), calls: [call({ call: '<....>' }), call({ call: '@ALLCALL' })] }, 0);
    expect(b.stations.size).toBe(0);
  });
  it('no more than 500 stations, the longest unheard gone; no more than 1000 messages', () => {
    const b = new J.Inbox();
    const name = (i: number) => `K${i % 10}${String.fromCharCode(65 + ((i / 10) % 26), 65 + ((i / 260) % 26), 65)}`;
    for (let i = 0; i < 520; i++) b.take({ ...none(), calls: [call({ call: name(i) })], messages: [message({ from: name(i), utc: T0 + i })] }, 0);
    expect(b.stations.size).toBe(500);
    expect(b.stations.has(name(0))).toBe(false);
    for (let i = 520; i < 1100; i++) b.take({ ...none(), messages: [message({ utc: T0 + i })] }, 0);
    expect(b.msgs.length).toBe(1000);
  });
  it('a frequency’s line as it grows, and goes', () => {
    const b = new J.Inbox();
    b.take({ ...none(), rows: [row({ text: 'K1ABC: HE' })] }, 0);
    b.take({ ...none(), rows: [row({ text: 'K1ABC: HELLO', end: true })] }, 0);
    expect(b.rows.get(900)!.text).toBe('K1ABC: HELLO');
    b.take({ ...none(), gone: [900] }, 0);
    expect(b.rows.size).toBe(0);
  });
  it('the station of a line: within its signal, the last heard', () => {
    const b = new J.Inbox();
    b.take({ ...none(), calls: [call({ freq: 900 }), call({ call: 'W9XYZ', freq: 910, utc: T0 + 60_000 })] }, 0);
    expect(J.stationAt(b.stations.values(), 895)?.call).toBe('W9XYZ');
    expect(J.stationAt(b.stations.values(), 1000)).toBeUndefined();
  });
});

describe('messages', () => {
  it('once, however often they come', () => {
    const b = new J.Inbox();
    expect(b.take({ ...none(), messages: [message({ text: 'HI' })] }, 7_078_000)).toHaveLength(1);
    expect(b.take({ ...none(), messages: [message({ text: 'HI' })] }, 7_078_000)).toHaveLength(0);
    // (said again later: that's another)
    expect(b.take({ ...none(), messages: [message({ text: 'HI', utc: T0 + 60_000 })] }, 7_078_000)).toHaveLength(1);
    expect(b.msgs[0]).toMatchObject({ from: 'K1ABC', dialHz: 7_078_000, speed: 'normal', missed: 0, cut: false, text: 'HI' });
  });
  it('a CQ as it’s called, its line’s head off', () => {
    const b = new J.Inbox();
    const cq = { ...none(), messages: [message({ cmd: 'CQ', to: '@ALLCALL', toMe: false, text: 'K1ABC: @ALLCALL CQ DX FN42' })] };
    expect(J.says(b.take(cq, 0)[0]!)).toBe('CQ DX FN42');
    expect(b.take(cq, 0)).toEqual([]);
  });
  it('one with a part not heard: marked where it was', () => {
    const b = new J.Inbox();
    const f = [
      frame({ from: 'K1ABC', text: 'K1ABC:', kind: 1 }),
      frame({ utc: T0 + 15_000, to: 'W9XYZ', text: 'W9XYZ' }),
      frame({ utc: T0 + 30_000, text: 'HELLO, GOOD ' }),
      frame({ utc: T0 + 60_000, text: 'AND THE ANTENNA' }),
      frame({ utc: T0 + 75_000, text: 'IS A DIPOLE', kind: 2 }),
      // (somebody else's, elsewhere)
      frame({ utc: T0 + 45_000, freq: 1500, text: 'OTHER' }),
    ];
    for (const x of f) b.take({ ...none(), frames: [x] }, 0);
    const [m] = b.take({ ...none(), messages: [message({ text: 'HELLO, GOOD AND THE ANTENNA IS A DIPOLE' })] }, 0);
    expect(m).toMatchObject({ missed: 1, text: 'HELLO, GOOD … AND THE ANTENNA IS A DIPOLE' });
    // (and the same come again is still the same)
    expect(b.take({ ...none(), messages: [message({ text: 'HELLO, GOOD AND THE ANTENNA IS A DIPOLE' })] }, 0)).toHaveLength(0);
  });
  it('one whose end never came, to me: kept as far as it goes, once, when it can’t come any more', () => {
    const b = new J.Inbox();
    b.take({ ...none(), frames: [frame({ from: 'K1ABC', to: 'W9XYZ', text: 'K1ABC: W9XYZ MSG', kind: 1 }), frame({ utc: T0 + 15_000, text: 'MEET AT ' })] }, 0);
    expect(b.tick(T0 + 60_000, 'W9XYZ', 7_078_000)).toEqual([]);
    const got = b.tick(T0 + 70_000, 'W9XYZ', 7_078_000);
    expect(got).toHaveLength(1);
    expect(got[0]).toMatchObject({ from: 'K1ABC', to: 'W9XYZ', toMe: true, cut: true, missed: 1, text: 'MSG MEET AT …', atMs: T0 });
    expect(b.tick(T0 + 80_000, 'W9XYZ', 7_078_000)).toEqual([]);
    expect(b.msgs).toHaveLength(1);
  });
  it('…to somebody else, from nobody known, or whole: nothing', () => {
    const b = new J.Inbox();
    b.take({ ...none(), frames: [frame({ from: 'K1ABC', to: 'G4ABC', text: 'K1ABC: G4ABC', kind: 1 }), frame({ freq: 1500, text: 'THE END OF IT', kind: 1 }), frame({ freq: 2000, from: 'K1ABC', to: 'W9XYZ', text: 'K1ABC: W9XYZ ACK', kind: 3 })] }, 0);
    expect(b.tick(T0 + 600_000, 'W9XYZ', 0)).toEqual([]);
    expect(b.tick(T0 + 600_000, '', 0)).toEqual([]);
  });
  it('one after another on a frequency aren’t taken for one', () => {
    const b = new J.Inbox();
    b.take({ ...none(), frames: [frame({ from: 'K1ABC', to: 'W9XYZ', text: 'K1ABC: W9XYZ', kind: 1 }), frame({ utc: T0 + 60_000, from: 'G4ABC', to: 'W9XYZ', text: 'G4ABC: W9XYZ SNR?', kind: 3 })] }, 0);
    const got = b.tick(T0 + 120_000, 'W9XYZ', 0);
    expect(got.map((m) => [m.from, m.text])).toEqual([['K1ABC', '…']]);
  });
  it('a retune forgets who’s where, not what was said', () => {
    const b = new J.Inbox();
    b.take({ ...none(), calls: [call({})], rows: [row({})], messages: [message({})], frames: [frame({ from: 'K1ABC', to: 'W9XYZ', kind: 1 })] }, 0);
    b.retuned();
    expect([b.stations.size, b.rows.size, b.msgs.length]).toEqual([0, 0, 1]);
    expect(b.tick(T0 + 600_000, 'W9XYZ', 0)).toEqual([]);
    b.clear();
    expect(b.msgs).toEqual([]);
  });
  it('a conversation: what’s between us, and what they say to all', () => {
    const m = (p: Partial<J.Msg>) => ({ from: 'K1ABC', to: 'W9XYZ', toMe: true, ...p }) as J.Msg;
    expect(J.inTalk(m({}), 'K1ABC')).toBe(true);
    expect(J.inTalk(m({ to: '@ALLCALL', toMe: false }), 'K1ABC')).toBe(true);
    expect(J.inTalk(m({ to: 'G4ABC', toMe: false }), 'K1ABC')).toBe(false);
    expect(J.inTalk(m({ from: 'W9XYZ', to: 'K1ABC', toMe: false, tx: {} as never }), 'K1ABC')).toBe(true);
    expect(J.inTalk(m({ from: 'W9XYZ', to: 'G4ABC', toMe: false, tx: {} as never }), 'K1ABC')).toBe(false);
  });
  it('what one says', () => {
    expect(J.says({ cmd: 'SNR', num: '-05', text: '' })).toBe('SNR -05');
    expect(J.says({ cmd: '', num: '', text: 'HELLO' })).toBe('HELLO');
  });
});

describe('the operator’s own messages', () => {
  it('have their blanks filled in, or say which can’t be', () => {
    const x = { call: 'K1ABC', myCall: 'W9XYZ', grid: 'EN61', snr: -7.4 };
    expect(J.expand('HI {CALL} UR {snr} IN {GRID} DE {MYCALL}', x)).toEqual({ text: 'HI K1ABC UR -07 IN EN61 DE W9XYZ', missing: [] });
    expect(J.expand('{CALL} {SNR}', { ...x, call: '', snr: null }).missing).toEqual(['CALL', 'SNR']);
  });
  it('are made sane as they’re read', () => {
    expect(J.cleanMemories('x')).toBeUndefined();
    expect(J.cleanMemories([{ label: 'A', text: 'B', more: 1 }, null, { label: 1, text: 'x' }, { label: ' ', text: '' }])).toEqual([{ label: 'A', text: 'B' }]);
    expect(J.cleanMemories(Array.from({ length: 20 }, () => ({ label: 'A', text: 'B' })))).toHaveLength(J.MAX_MEMORIES);
  });
  it('reports are JS8’s', () => expect([J.report(5.4), J.report(-12), J.report(0), J.report(99), J.report(-40)]).toEqual(['+05', '-12', '+00', '+31', '-30']));

  it('what a station is sending now: the last said on its frequency, if it’s his', () => {
    expect(J.sending('G4ABC: K1ABC QSL  F/G4ABC: K1ABC HELLO THERE', 'F/G4ABC')).toBe('K1ABC HELLO THERE');
    expect(J.sending('G4ABC: K1ABC QSL  F/G4ABC: K1ABC HELLO THERE', 'G4ABC')).toBeNull();
    expect(J.sending('G4ABC: K1ABC ……WELL', 'G4ABC')).toBe('K1ABC …WELL');
    expect(J.sending('THE END OF SOMETHING', 'G4ABC')).toBeNull();
    expect(J.sending('', 'G4ABC')).toBeNull();
  });

  it('the list keeps its order while it’s held: who’s new goes last', () => {
    const l = ['C', 'A', 'B'].map((call) => ({ call }));
    expect(J.inOrder(l, null)).toBe(l);
    expect(J.inOrder(l, ['A', 'B']).map((s) => s.call)).toEqual(['A', 'B', 'C']);
  });
});

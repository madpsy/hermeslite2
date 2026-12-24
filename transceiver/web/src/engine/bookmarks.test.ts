import { describe, expect, it } from 'vitest';
import * as B from './bookmarks';
import { Mode } from '../wire/gen/control_pb';

const bm = (p: Partial<B.Bookmark>): B.Bookmark => ({ ...B.blank({ name: 'x', hz: 7e6 }), id: 1, created_ms: 0, updated_ms: 0, used_ms: 0, ...p });
const band = (m: Mode, w: number): [number, number] => (m === Mode.USB ? [100, 100 + w] : m === Mode.LSB ? [-100 - w, -100] : [-w / 2, w / 2]);
const names = (l: { name: string }[]) => l.map((b) => b.name);

describe('a frequency', () => {
  it('reads as the dial does', () => {
    expect([14.074e6, 7.1001e6, 7_100_125, 144.3e6, 198e3, 5e6].map(B.fmt)).toEqual(['14.074.00', '7.100.10', '7.100.125', '144.300.00', '0.198.00', '5.000.00']);
  });
  it.each([
    ['14.074', 14.074e6],
    ['14.074.00', 14.074e6],
    ['7.100.125', 7_100_125],
    ['7,074', 7.074e6],
    ['7074', 7.074e6],
    ['14074.5', 14_074_500],
    ['14,074.5', 14_074_500],
    ['14,074,000', 14.074e6],
    ['14074000', 14.074e6],
    ['144.3', 144.3e6],
    ['198 kHz', 198e3],
    ['198k', 198e3],
    ['10.489 GHz', 10.489e9],
    ['7074000 Hz', 7.074e6],
    [' 3.7 MHz ', 3.7e6],
  ])('typed as %s', (t, hz) => expect(B.parseHz(t)).toBe(hz));
  it.each(['', 'abc', '14.074 USB', '0', '-7', '1.2.3.4', '14.74.0', '999999999 MHz', '.'])('%s isn’t one', (t) => expect(B.parseHz(t)).toBeNull());
  it('what the dial shows is read back as it was', () => {
    for (const hz of [14.074e6, 7_100_125, 1_840_000, 198_000, 144_300_010]) expect(B.parseHz(B.fmt(hz))).toBe(hz);
  });
});

describe('an edit', () => {
  const was = B.blank({ name: 'A', hz: 7.1e6, mode: 'LSB', low: -2800, high: -100, set: { anf: true, step: 100 } });
  it('sends what changed and nothing else', () => {
    expect(B.patchOf(was, was)).toEqual({});
    expect(B.patchOf(was, { ...was, notes: 'n' })).toEqual({ notes: 'n' });
    // (a filter's edges go with their mode, all three)
    expect(B.patchOf(was, { ...was, high: -200 })).toEqual({ mode: 'LSB', low: -2800, high: -200 });
    expect(B.patchOf(was, { ...was, set: { step: 500, pitch: 600 } })).toEqual({ set: { anf: null, step: 500, pitch: 600 } });
  });
  it('is checked as the server checks it', () => {
    expect(B.problems(was)).toEqual({});
    expect(Object.keys(B.problems({ ...was, name: ' ', hz: 0, low: 5, high: 5 }))).toEqual(['name', 'hz', 'filter']);
    expect(B.problems({ ...was, low: NaN }).filter).toBeTruthy();
    expect(B.problems({ ...was, low: -30_000 }).filter).toBeTruthy();
    expect(B.problems({ ...was, mode: '', low: 5, high: 1 })).toEqual({});
  });
});

describe('the lists', () => {
  const l = [
    bm({ id: 1, name: 'Net 10', hz: 7.1e6, group: 'Nets', created_ms: 5 }),
    bm({ id: 2, name: 'net 2', hz: 3.7e6, group: '', used_ms: 9, notes: 'Sunday' }),
    bm({ id: 3, name: 'WWV', hz: 10e6, group: 'Beacons', mode: 'AM', created_ms: 7 }),
    bm({ id: 4, name: 'Other', hz: 7.1e6, group: 'Nets' }),
  ];
  it('in order of frequency, name (numbers as numbers) or last use', () => {
    expect(B.sorted(l, 'freq').map((b) => b.id)).toEqual([2, 1, 4, 3]);
    expect(names(B.sorted(l, 'name'))).toEqual(['net 2', 'Net 10', 'Other', 'WWV']);
    expect(B.sorted(l, 'recent').map((b) => b.id)).toEqual([2, 3, 1, 4]);
  });
  it('searched by any of its words', () => {
    const q = (s: string) => l.filter((b) => B.matches(b, s)).map((b) => b.id);
    expect([q(''), q('net'), q('nets 7.1'), q('sunday'), q('10000'), q('am'), q('zzz')]).toEqual([[1, 2, 3, 4], [1, 2, 4], [1, 4], [2], [3], [3], []]);
  });
  it('in groups, those in none last', () => {
    expect(B.groupsOf(l)).toEqual([{ name: 'Beacons', count: 1 }, { name: 'Nets', count: 2 }, { name: '', count: 1 }]);
  });
  it('the next up and down, round at the ends, and through those on one frequency', () => {
    const next = (hz: number, d: number, last: number | null = null) => B.nextOf(l, hz, d, last)?.id;
    expect([next(5e6, 1), next(5e6, -1), next(10e6, 1), next(1e6, -1)]).toEqual([1, 2, 2, 3]);
    expect([next(7.1e6, 1, 1), next(7.1e6, 1, 4), next(7.1e6, -1, 4), next(7.1e6, -1, 1)]).toEqual([4, 3, 1, 2]);
    // (tuned away since: from where it is)
    expect(next(8e6, 1, 1)).toBe(3);
    expect(B.nextOf([], 1, 1)).toBeNull();
  });
  it('one from the server with things missing or odd is made whole or left out', () => {
    expect(B.fromServer({ id: 3, name: 'x', hz: 5 })).toMatchObject({ mode: '', low: null, set: {}, shown: true, used_ms: 0 });
    expect(B.fromServer({ id: 3, hz: 5, mode: 'PKT', set: null })!.mode).toBe('');
    for (const v of [null, 5, {}, { id: 'a', hz: 5 }, { id: 1, hz: 0 }]) expect(B.fromServer(v)).toBeNull();
  });
});

describe('the markers', () => {
  const mk = (id: number, hz: number, rank = 0): B.Mark => ({ id, name: `m${id}`, hz, band: null, colour: '#fff', rank, title: '' });
  const width = () => 40;
  it('each at its frequency’s pixel, only those in view', () => {
    const p = B.layoutMarks([mk(1, 900), mk(2, 1000), mk(3, 1500), mk(4, 2100)], 1000, 10, 100, 2, width);
    expect(p.map((x) => [x.mark.id, x.at])).toEqual([[2, 0.5], [3, 50.5]]);
  });
  it('labels never touch; those with no room are ticks, the latest used keeping theirs', () => {
    const marks = Array.from({ length: 30 }, (_, i) => mk(i + 1, 1000 + i * 100, i === 17 ? 9 : 0));
    const p = B.layoutMarks(marks, 1000, 10, 300, 2, width);
    expect(p).toHaveLength(30);
    const labelled = p.filter((x) => x.label);
    expect(p.find((x) => x.mark.id === 18)!.label!.row).toBe(0);
    for (const a of labelled) for (const b of labelled) if (a !== b && a.label!.row === b.label!.row) expect(a.label!.x + 40 <= b.label!.x || b.label!.x + 40 <= a.label!.x).toBe(true);
    for (const a of labelled) expect(a.label!.x >= 0 && a.label!.x + 40 <= 300).toBe(true);
    expect(labelled.length).toBeGreaterThan(8);
    expect(B.layoutMarks(marks, 1000, 10, 300, 0, width).some((x) => x.label)).toBe(false);
  });
  it('the same ones keep their labels as the pane pans', () => {
    const marks = Array.from({ length: 200 }, (_, i) => mk(i + 1, i * 100, (i * 7919) % 211));
    const ids = (f0: number) => new Set(B.layoutMarks(marks, f0, 10, 1000, 1, width).filter((x) => x.label && x.at > 150 && x.at < 850).map((x) => x.mark.id));
    const [a, b] = [ids(2000), ids(2030)];
    const kept = [...a].filter((x) => b.has(x)).length;
    expect(kept / a.size).toBeGreaterThan(0.85);
  });
  it('under the pointer: a label’s own, on the line the nearest first', () => {
    const p = B.layoutMarks([mk(1, 1500), mk(2, 1520), mk(3, 1900)], 1000, 10, 100, 1, width);
    const at = (x: number, y: number, slop = 4) => B.marksAt(p, x, y, () => 50, 15, 70, 80, slop).map((m) => m.id);
    expect(at(p[0]!.label!.x + 5, 55)).toEqual([1]);
    expect(at(52, 75)).toEqual([2, 1]);
    expect(at(50, 75)).toEqual([1, 2]);
    expect([at(70, 75), at(50, 90), at(50, 20)]).toEqual([[], [], []]);
  });
  it('thousands are placed in a moment', () => {
    const marks = Array.from({ length: 5000 }, (_, i) => mk(i + 1, i * 6000, i % 97));
    const t = performance.now();
    for (let i = 0; i < 20; i++) B.layoutMarks(marks, i * 1000, 25_000, 1500, 3, width);
    expect((performance.now() - t) / 20).toBeLessThan(25);
  });
  it('a long name is cut', () => {
    expect(B.labelOf('Short')).toBe('Short');
    expect(B.labelOf('A very long name for a bookmark')).toBe('A very long name…');
  });
});

describe('files', () => {
  const list = [
    bm({ name: 'Net, "the" one', hz: 7_100_125, mode: 'LSB', low: -2800, high: -100, group: 'Nets', colour: '#ff7a70', notes: 'two\nlines', shown: false, set: { split: 5000, agc: { speed: 4 } } }),
    bm({ id: 2, name: 'WWV', hz: 10e6 }),
  ];
  it('ours come back as they went, as JSON and as CSV', () => {
    for (const text of [B.toJson(list, 'now'), B.toCsv(list)]) {
      const r = B.parseFile(text, band);
      expect(r.error).toBe('');
      expect(r.unit).toBeNull();
      expect(r.rows.map((x) => x.draft)).toEqual(list.map(B.draftOf));
      expect(r.rows.every((x) => !x.problem && !x.note)).toBe(true);
    }
  });
  it('another program’s, whatever its headings, order and separators', () => {
    const r = B.parseFile('\uFEFFMode;Freq (kHz);Description;Station;Bandwidth\r\nssb;7100;evening;"Net; one";2400\r\nCW;14025,5;;DX;\r\nFT8;14074;;;\r\nPACTOR;3600;;P;500\r\n', band);
    expect(r.unit).toBeNull();
    expect(r.rows.map((x) => [x.draft.name, x.draft.hz, x.draft.mode, x.draft.low, x.draft.high, x.draft.notes])).toEqual([
      ['Net; one', 7.1e6, 'LSB', -2500, -100, 'evening'],
      ['DX', 14_025_500, 'CWU', null, null, ''],
      ['14.074.00', 14.074e6, 'USB', null, null, ''],
      ['P', 3.6e6, '', null, null, ''],
    ]);
    expect(r.rows[3]!.note).toContain('PACTOR');
  });
  it('frequencies in Hz, kHz or MHz told by their size, or as said', () => {
    const unit = (col: string, u?: B.Unit) => {
      const r = B.parseFile(`Name,Frequency\n${col.split(' ').map((v, i) => `n${i},${v}`).join('\n')}\n`, band, u);
      return [r.unit, r.rows[0]!.draft.hz];
    };
    expect(unit('7074000 14074000')).toEqual(['Hz', 7.074e6]);
    expect(unit('198000 909000')).toEqual(['Hz', 198e3]);
    expect(unit('198 7074')).toEqual(['kHz', 198e3]);
    expect(unit('145500 7074')).toEqual(['kHz', 145.5e6]);
    expect(unit('7.074 144.3')).toEqual(['MHz', 7.074e6]);
    expect(unit('198 252')).toEqual(['MHz', 198e6]);
    expect(unit('198 252', 'kHz')).toEqual(['kHz', 198e3]);
    // (each saying its own: nothing to guess)
    const r = B.parseFile('Name,Freq\na,7.1 MHz\nb,198 kHz\n', band);
    expect([r.unit, r.rows.map((x) => x.draft.hz)]).toEqual([null, [7.1e6, 198e3]]);
  });
  it('without headings: by what’s in the columns', () => {
    const r = B.parseFile('7074,Digital,USB\n10000,WWV,AM\n', band);
    expect(r.rows.map((x) => [x.draft.name, x.draft.hz, x.draft.mode])).toEqual([['Digital', 7.074e6, 'USB'], ['WWV', 10e6, 'AM']]);
  });
  it('a bad line is said, by its place in the file, and the rest come in', () => {
    const r = B.parseFile('Name,Frequency\nA,7.1\nB,none\nC,\nD,14.2\n', band);
    expect(r.rows.map((x) => [x.line, x.problem !== ''])).toEqual([[2, false], [3, true], [4, true], [5, false]]);
    expect(r.rows[1]!.problem).toContain('none');
  });
  it.each([['', 'empty'], ['  \n', 'empty'], ['{"bookmarks": [', 'JSON'], ['{"nets": []}', 'no bookmarks'], ['[]', 'no bookmarks'], ['hello there', 'No frequencies'], ['Name,Mode\nA,USB\n', 'no frequency column'], ['Name,Frequency\n', 'no bookmarks']])('%j can’t be read, and says why', (text, why) => {
    const r = B.parseFile(text, band);
    expect(r.rows).toEqual([]);
    expect(r.error).toContain(why);
  });
  it('JSON with odd things in it doesn’t let them through', () => {
    const r = B.parseFile(JSON.stringify([{ name: 'A', hz: 7e6, mode: 'USB', low: 9, high: 1, colour: 'red', set: { ptt: true, anf: true } }, { name: 'B', hz: 'x' }, null, 7]), band);
    expect(r.rows[0]).toMatchObject({ problem: expect.stringContaining('low edge') as string, draft: { colour: '', set: { anf: true } } });
    expect(r.rows.slice(1).every((x) => x.problem)).toBe(true);
  });
  it('those here already, and twice in the file, are pointed out', () => {
    const r = B.parseFile('Name,Frequency,Mode\nA,10000,\nB,7100,LSB\nC,7100,USB\nD,7100,LSB\nE,bad,LSB\n', band);
    const d = B.duplicates(r.rows, list);
    expect(d[0]).toContain('WWV');
    expect([d[1], d[2], d[4]]).toEqual([null, null, null]);
    expect(d[3]).toContain('line 3');
  });
});

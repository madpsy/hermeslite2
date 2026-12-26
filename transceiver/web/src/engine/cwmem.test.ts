import { describe, expect, it } from 'vitest';
import { claim, clamp, cleanRst, empty, expand, getCall, save, setCall, setKey, slotForKey, SLOTS, subscribe, subscribeCall, typesText, usesSerial, ownerOf, CW_BOOK, PSK_BOOK, PSK_CONTEST_BOOK, RTTY_BOOK } from './cwmem';
import { cleanCall, cleanLocator } from './station';

const ctx = { myCall: 'M9PSY', call: 'G4ABC', rst: '599', nr: 7, cut: false };

describe('CW memories', () => {
  it('expands the macros', () => {
    expect(expand('CQ DE {MYCALL} {mycall} K', ctx)).toEqual({ text: 'CQ DE M9PSY M9PSY K', inc: false, missing: [] });
    expect(expand('{CALL} {RST} {NR} {INC}', ctx)).toEqual({ text: 'G4ABC 599 007', inc: true, missing: [] });
    expect(expand('{NR}', { ...ctx, nr: 1234 }).text).toBe('1234');
  });

  it('cut numbers: 0 as T and 9 as N in the report and serial only', () => {
    expect(expand('{CALL} {RST} {NR}', { ...ctx, cut: true, call: 'W9XYZ', nr: 90 }).text).toBe('W9XYZ 5NN TNT');
  });

  it('reports what it could not fill in', () => {
    const e = expand('{CALL} DE {MYCALL} {QTH}', { ...ctx, call: '', myCall: '' });
    expect(e.missing).toEqual(['CALL', 'MYCALL', 'QTH']);
    expect(e.text).toBe('DE');
  });

  it('keys: each memory its own, 1–8 to start with; a key that types is left to a box being typed in', () => {
    const list = empty().list;
    expect(list.map((m) => m.key)).toEqual(['1', '2', '3', '4', '5', '6', '7', '8']);
    expect(slotForKey(list, '1', false)).toBe(0);
    expect(slotForKey(list, '8', false)).toBe(7);
    expect(slotForKey(list, '9', false)).toBe(-1);
    expect(slotForKey(list, null, false)).toBe(-1);
    // typing "5NN" in the message box sends nothing
    expect(slotForKey(list, '5', true)).toBe(-1);
    // F-keys and keys with Ctrl/Alt/Meta send even from a box
    const f = setKey(list, 2, 'F3').list;
    expect(slotForKey(f, 'F3', true)).toBe(2);
    expect(slotForKey(setKey(list, 0, 'alt+q').list, 'Alt+q', true)).toBe(0);
    expect([typesText('5'), typesText('Shift+Q'), typesText('+'), typesText('F1'), typesText('Alt+1'), typesText('Ctrl+k')]).toEqual([true, true, true, false, false, false]);
  });

  it('a key set on one memory is taken from another that had it', () => {
    const { list, took } = setKey(empty().list, 0, '2');
    expect(took).toBe(1);
    expect([list[0]!.key, list[1]!.key]).toEqual(['2', '']);
    expect(setKey(list, 0, '').list[0]!.key).toBe('');
    expect(setKey(empty().list, 4, 'F9').took).toBe(-1);
  });

  it('contest messages to start with, in cut numbers', () => {
    const d = empty();
    expect(d.cut).toBe(true);
    expect(d.list[0]!.text).toMatch(/^CQ TEST \{MYCALL\}/);
    const at = (i: number) => expand(d.list[i]!.text, { myCall: 'M9PSY', call: 'G4ABC', rst: '599', nr: 9, cut: d.cut });
    expect(at(1).text).toBe('G4ABC 5NN TTN');
    expect(at(2)).toEqual({ text: 'TU M9PSY', inc: true, missing: [] });
    expect(empty(RTTY_BOOK).cut).toBe(false);
  });

  it('stored settings are limited, missing ones filled', () => {
    const m = clamp({ list: [{ label: 'A very long label here', text: 'X' }, null], nr: -4, rst: '5nn!', cut: 'y' });
    expect(m.list.length).toBe(SLOTS);
    // (kept from before keys could be set: the default key)
    expect(m.list[0]).toEqual({ label: 'A very long ', text: 'X', key: '1' });
    expect(m.list[1]).toEqual(empty().list[1]);
    expect([m.nr, m.rst, m.cut]).toEqual([1, '5NN', true]);
    // one key, one memory (the first keeps it); Space is the PTT's
    const k = clamp({ list: [{ label: 'a', text: 'A', key: 'q' }, { label: 'b', text: 'B', key: 'shift+q' }, { label: 'c', text: 'C', key: 'Space' }, { label: 'd', text: 'D', key: '' }] });
    expect(k.list.slice(0, 4).map((x) => x.key)).toEqual(['q', 'Shift+Q', '', '']);
    const dup = clamp({ list: [{ label: 'a', text: 'A', key: 'q' }, { label: 'b', text: 'B', key: 'q' }] });
    expect([dup.list[0]!.key, dup.list[1]!.key]).toEqual(['q', '']);
    expect(cleanRst('59+')).toBe('59');
  });

  it('station call and locator are cleaned', () => {
    expect(cleanCall(' m9psy/p ')).toBe('M9PSY/P');
    expect(cleanLocator('io75tv')).toBe('IO75tv');
    expect(cleanLocator('IO75')).toBe('IO75');
    expect(cleanLocator('ZZ99')).toBe('');
  });
});

describe('memories shared and sent once', () => {
  it('fills in the locator, and says so when there is none', () => {
    const c = { myCall: 'M9PSY', myLoc: 'IO75', call: 'G4ABC', rst: '599', nr: 1, cut: false };
    expect(expand('{CALL} DE {MYCALL} LOC {MYLOC} K', c)).toEqual({ text: 'G4ABC DE M9PSY LOC IO75 K', inc: false, missing: [] });
    expect(expand('LOC {MYLOC}', { ...c, myLoc: '' }).missing).toEqual(['MYLOC']);
    expect(expand('LOC {myloc}', { ...c, myLoc: undefined }).missing).toEqual(['MYLOC']);
  });
  it('every one showing a book hears its saves (and only its own book)', () => {
    const seen: string[] = [];
    const off = subscribe((key, m) => seen.push(`${key}:${m.nr}`));
    save({ ...empty(), nr: 42 }, CW_BOOK);
    save({ ...empty(RTTY_BOOK), nr: 3 }, RTTY_BOOK);
    off();
    save({ ...empty(), nr: 43 }, CW_BOOK);
    expect(seen).toEqual([`${CW_BOOK.key}:42`, `${RTTY_BOOK.key}:3`]);
  });
  it('a key press is acted on once, however many listen', () => {
    const e = {};
    expect([claim(e), claim(e), claim({})]).toEqual([true, false, true]);
  });
});

describe('their call', () => {
  it('one box a book, wherever shown: a clicked call fills it', () => {
    let told = 0;
    const off = subscribeCall(() => told++);
    setCall('G4ABC');
    setCall('G4ABC');
    setCall('DL1XYZ', RTTY_BOOK);
    off();
    expect([getCall(), getCall(CW_BOOK), getCall(RTTY_BOOK), told]).toEqual(['G4ABC', 'G4ABC', 'DL1XYZ', 2]);
  });
});

describe('the report heard', () => {
  it('{AUTORST} is the report worked out, cut as {RST} is; missing when nothing was heard', () => {
    const c = { myCall: 'M9PSY', call: 'G4ABC', rst: '599', nr: 1, cut: false, heardRst: '579' };
    expect(expand('{CALL} {AUTORST}', c).text).toBe('G4ABC 579');
    expect(expand('{AUTORST}', { ...c, heardRst: '599', cut: true }).text).toBe('5NN');
    expect(expand('{AUTORST}', { ...c, heardRst: '' }).missing).toEqual(['AUTORST']);
    expect(expand('{autorst}', { ...c, heardRst: undefined }).missing).toEqual(['AUTORST']);
  });
});

describe('{EXCH}: the exchange as the logbook sends it', () => {
  const x = (exch: string | undefined, cut = false, nr = 9) => expand('{RST} {EXCH}', { myCall: 'M9PSY', call: '', rst: '599', nr, exch, cut }).text;
  it('the serial, a zone, a state, a locator; a report in it not twice', () => {
    expect([x(undefined), x(''), x('#'), x('599 #'), x('14'), x('599 14'), x('# io86'), x('IO90')]).toEqual(['599 009', '599 009', '599 009', '599 009', '599 14', '599 14', '599 009 IO86', '599 IO90']);
    // (59 alone is a zone, not a report)
    expect(x('59')).toBe('599 59');
  });
  it('cut numbers: the serial and numbers, nothing with a letter in it', () => {
    expect([x('#', true), x('05', true), x('IO90', true), x('# IO90', true)]).toEqual(['5NN TTN', '5NN T5', '5NN IO90', '5NN TTN IO90']);
  });
  it('whether a serial is in it', () => {
    expect([usesSerial('{NR}', '14'), usesSerial('{exch}', '14'), usesSerial('{EXCH}', '599 #'), usesSerial('{EXCH}'), usesSerial('TU')]).toEqual([true, false, true, true, false]);
  });
  it('a default kept from before it becomes the new one; anything edited stays', () => {
    const kept = clamp({ list: [{}, { text: '{CALL} {RST} {NR} {NR} {CALL}{NL}' }, { text: 'TU {NR}' }] }, RTTY_BOOK);
    expect(kept.list[1]!.text).toBe('{CALL} {RST} {EXCH} {EXCH} {CALL}{NL}');
    expect(kept.list[2]!.text).toBe('TU {NR}');
  });
});

it('PSK’s contest messages: RTTY’s, a set of their own, with the chat’s call box', () => {
  const d = empty(PSK_CONTEST_BOOK);
  expect(expand(d.list[1]!.text, { myCall: 'M9PSY', call: 'G4ABC', rst: d.rst, nr: 3, exch: '#', cut: d.cut, lines: true }).text).toBe('G4ABC 599 003 003 G4ABC\n');
  expect(PSK_CONTEST_BOOK.key).not.toBe(PSK_BOOK.key);
  expect(ownerOf(PSK_CONTEST_BOOK)).toBe(PSK_BOOK.key);
  setCall('G4XYZ', PSK_CONTEST_BOOK);
  expect(getCall(PSK_BOOK)).toBe('G4XYZ');
  setCall('', PSK_BOOK);
});

describe('RTTY contest messages', () => {
  it('a line each, the exchange twice, the report in full', () => {
    const d = empty(RTTY_BOOK);
    const at = (i: number) => expand(d.list[i]!.text, { myCall: 'M9PSY', call: 'G4ABC', rst: d.rst, nr: 9, cut: d.cut, lines: true });
    expect(at(0).text).toBe('CQ TEST M9PSY M9PSY CQ\n');
    expect(at(1).text).toBe('G4ABC 599 009 009 G4ABC\n');
    expect(at(2)).toEqual({ text: 'TU M9PSY TEST\n', inc: true, missing: [] });
    expect(at(4).text).toBe('G4ABC TU 599 009 009 M9PSY\n');
    expect(d.list.map((m) => m.key)).toEqual(['1', '2', '3', '4', '5', '6', '7', '8']);
  });
});

describe('PSK messages', () => {
  const about = { name: 'Ann', qth: 'Leeds', rig: 'HL2, 5 W' };
  const d = empty(PSK_BOOK);
  const at = (i: number, ch = {}) => expand(d.list[i]!.text, { myCall: 'M9ZZZ', myLoc: 'IO93', call: 'K1ABC', rst: '599', nr: 1, cut: false, lines: true, name: 'Bob', about, ...ch });
  it('a chat’s overs, in small letters, its lines kept, ending with an end', () => {
    expect(at(0).text).toBe('CQ CQ CQ de M9ZZZ M9ZZZ M9ZZZ\nCQ CQ CQ de M9ZZZ M9ZZZ M9ZZZ pse k\n');
    expect(at(1).text).toBe('K1ABC K1ABC de M9ZZZ M9ZZZ M9ZZZ pse k\n');
    expect(at(2).text).toBe('K1ABC de M9ZZZ\nTnx for the call Bob. Ur RST 599 599. My name is Ann Ann, QTH Leeds, loc IO93. How copy?\nK1ABC de M9ZZZ k\n');
    expect(at(5).text).toMatch(/73 es gd dx\.\nK1ABC de M9ZZZ sk\n$/);
    expect(d.list.every((_, i) => at(i).missing.length === 0)).toBe(true);
  });
  it('his name not known: said without, no gap left', () => {
    expect(at(2, { name: '' }).text).toContain('Tnx for the call. Ur RST');
    expect(at(5, { name: '' }).text).toContain('Tnx for a nice QSO, 73');
  });
  it('what’s ours and isn’t set is asked for, never sent as a gap', () => {
    expect(at(2, { about: { name: '', qth: '', rig: '' } }).missing).toEqual(['MYNAME', 'MYNAME', 'MYQTH']);
    expect(at(3, { about: { ...about, rig: '' } }).missing).toEqual(['MYRIG']);
    expect(at(0, { myCall: '' }).missing[0]).toBe('MYCALL');
    // (the other books have none of it)
    expect(expand('{NAME} {MYNAME}', { myCall: 'M9ZZZ', call: '', rst: '599', nr: 1, cut: false }).missing).toEqual(['NAME', 'MYNAME']);
  });
  it('ours is kept with them, and only with them', () => {
    expect(clamp({ ...d, about: { name: 'Ann', qth: 5, rig: 'x'.repeat(900) } }, PSK_BOOK).about).toEqual({ name: 'Ann', qth: '', rig: 'x'.repeat(200) });
    expect(clamp({}, PSK_BOOK).about).toEqual({ name: '', qth: '', rig: '' });
    expect('about' in clamp({ about }, CW_BOOK)).toBe(false);
  });
});

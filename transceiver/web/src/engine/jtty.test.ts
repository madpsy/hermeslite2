// JTTY's window logic against WSJT-X 3.3.0-beta13: the literal macro expansion against WSJT-X's own answers (the
// oracle's M lines, jtty.macros.json), and WSJT-X's unit tests case for case (tests/unit/jtty: test_jtty_filler,
// test_jtty_live_entry, test_jtty_macro_sets, test_jtty_key_router, test_jtty_receive_results' report syntax).

import { describe, expect, it } from 'vitest';
import * as J from './jtty';
import fixture from './jtty.macros.json';

const PROFILES: J.Profile[] = ['none', 'fd', 'rtty'];

describe('the literal macro expansion', () => {
  it('is WSJT-X’s, for every case of the oracle', () => {
    expect(fixture.cases.length).toBe(184);
    for (const c of fixture.cases) {
      const ctx = J.macroContext(c.my, c.his, c.serial, c.grid, c.snr, PROFILES[c.profile]!, c.exch);
      expect(J.expandMacro(c.t, ctx), JSON.stringify(c)).toBe(c.want);
    }
  });

  it('formats serials and SNRs as sprintf does', () => {
    expect(J.formatSerial(1)).toBe('001');
    expect(J.formatSerial(1234)).toBe('1234');
    expect(J.formatSnr(-7)).toBe('-07');
    expect(J.formatSnr(5)).toBe('+05');
    expect(J.formatSnr(0)).toBe('+00');
    expect(J.formatSnr(-30)).toBe('-30');
  });

  it('normalises a Field Day exchange', () => {
    expect(J.normalizedFieldDayExchange(' 1aema ')).toBe('1A EMA');
    expect(J.normalizedFieldDayExchange('2D WMA')).toBe('2D WMA');
    expect(J.normalizedFieldDayExchange('12G')).toBe('12G');
  });
});

describe('the filler (test_jtty_filler)', () => {
  const rows: [string, string][] = [
    ['', ''],
    ['CQ CQ DE K1ABC', 'CQ CQ DE K1ABC'],
    ['OVER<<<<THE', 'OVER<<<<THE'],
    ['OVER<<<<<THE', 'OVER THE'],
    ['OVER<<<<<<THE', 'OVER <THE'],
    ['OVER<<<<<<<<<<THE', 'OVER THE'],
    ['OVER<<<<<<<<<<<<THE', 'OVER <<THE'],
    ['OVER <<<<< <<<<< THE', 'OVER THE'],
    ['OVER<<<<< <<<<<THE', 'OVER THE'],
    ['OVER  <<<<<   <<<<<\t THE', 'OVER THE'],
    ['<<<<< <<<<< OVER', 'OVER'],
    ['OVER <<<<< <<<<<', 'OVER'],
    ['OVER <<<<<', 'OVER'],
    ['<<<<< <<<<<', ''],
    ['<<<<<', ''],
    ['     ', ''],
    ['A < B << C <<<< D', 'A < B << C <<<< D'],
    ['A <<<<<<<<< B', 'A <<<< B'],
    ['CQ  CQ   DE', 'CQ CQ DE'],
    [' CQ DE K1ABC ', 'CQ DE K1ABC'],
    ['\tCQ\nDE\rK1ABC\v\f', 'CQ DE K1ABC'],
    ['A<<<<<B <<<<< C', 'A B C'],
    ['HI ... THE<<<<< ... X', 'HI ... THE ... X'],
    ['CQ\xa0<<<<<\xa0DE', 'CQ DE'],
    ['\x85CQ\x85\x85DE\x85', 'CQ DE'],
  ];
  it('is stripped as WSJT-X strips it', () => {
    for (const [t, want] of rows) expect(J.stripFiller(J.trimmed(t)), JSON.stringify(t)).toBe(want);
  });
  it('is recognised as filler only when it is nothing else', () => {
    expect(J.isFiller('<<<<<')).toBe(true);
    expect(J.isFiller(' <<<<< <<<<< ')).toBe(true);
    expect(J.isFiller('   ')).toBe(false);
    expect(J.isFiller('<<<<<A')).toBe(false);
  });
});

describe('live typing (test_jtty_live_entry)', () => {
  it('commits as WSJT-X does', () => {
    expect(J.planCommit('')).toEqual({ text: '', length: 0 });
    expect(J.planCommit('CQ K1ABC CQ ').text).toBe('');
    expect(J.planCommit('CQ ').text).toBe('');
    expect(J.planCommit('CQ K1ABC ').text).toBe('');
    expect(J.planCommit('CQ K1ABC CQ DE ')).toEqual({ text: 'CQ ', length: 3 });
    expect(J.planCommit('FIRST SECOND THIRD FOURTH FIFTH ').text).toBe('FIRST SECOND ');
    expect(J.planCommit('FIRST SECOND THIRD FOURTH FIF').text).toBe('FIRST ');
    expect(J.planCommit('CQ K1ABC', true)).toEqual({ text: 'CQ K1ABC', length: 8 });
    expect(J.planCommit('', true)).toEqual({ text: '', length: 0 });
    expect(J.planCommit('ONE TWO THREE ', false, 1).text).toBe('ONE TWO ');
    expect(J.planCommit('CQ CQ DE K1A', false, 0)).toEqual({ text: 'CQ CQ DE ', length: 9 });
    expect(J.planCommit('K1A', false, 0)).toEqual({ text: '', length: 0 });
  });
  it('commits once less than a frame is queued', () => {
    expect(J.shouldCommit(J.SAMPLES_PER_FRAME * 3)).toBe(false);
    expect(J.shouldCommit(J.SAMPLES_PER_FRAME)).toBe(false);
    expect(J.shouldCommit(J.SAMPLES_PER_FRAME - 1)).toBe(true);
    expect(J.shouldCommit(0)).toBe(true);
    expect(J.SAMPLES_PER_FRAME / 48000).toBe(1.888);
  });
});

describe('the macro sets (test_jtty_macro_sets)', () => {
  it('has WSJT-X’s three built-ins', () => {
    const sets = J.defaultMacroSets();
    expect(sets.map((s) => s.name)).toEqual(['Run', 'S&P', 'Chat']);
    for (const s of sets) {
      expect(s.builtIn).toBe(s.name);
      expect(s.macros.length).toBe(16);
    }
    const run = sets[0]!;
    for (let key = 1; key <= 8; key++) {
      const c = J.parseMacroControl(run.macros[key - 1]!.text);
      expect(c.pttOn && c.pttOff).toBe(true);
      expect(c.logQso).toBe(key === 3 || key === 6);
      expect(J.startsNextQso(c)).toBe(key === 6);
      expect(run.macros[key - 1]!.label).not.toBe('');
    }
    for (let key = 9; key <= 16; key++) expect(run.macros[key - 1]!.text).toBe('');
    const chat = sets[2]!;
    const open = J.parseMacroControl(chat.macros[1]!.text);
    expect([open.pttOn, open.pttOff]).toEqual([true, false]);
    const over = J.parseMacroControl(chat.macros[2]!.text);
    expect([over.pttOn, over.pttOff]).toEqual([false, true]);
    expect(chat.macros[0]!.text).toBe('%[CQ CQ CQ DE %M %M K%]');
    expect(chat.macros[4]!.label).toBe('CQ grid');
    expect(J.parseMacroControl(chat.macros[4]!.text)).toEqual({ text: 'CQ %M %G', pttOn: true, pttOff: true, logQso: false });
    expect(sets.map((s) => s.enter)).toEqual(['run', 'sp', 'off']);
  });

  it('reads a macro typed in lower case as its token', () => {
    expect(J.parseMacroControl('%[tu %m%l%]')).toEqual({ text: 'tu %M', pttOn: true, pttOff: true, logQso: true });
    expect(J.normalizeMacroTokens('%x %h')).toBe('%x %H');
  });

  it('prefixes my call as WSJT-X does', () => {
    expect(J.withMyCallPrefix('HELLO JOE', 'DL3WDG')).toBe('DL3WDG: HELLO JOE');
    expect(J.withMyCallPrefix('hello joe de dl3wdg', 'DL3WDG')).toBe('hello joe de dl3wdg');
    expect(J.withMyCallPrefix('K1JT DE <DL3WDG> K', 'DL3WDG')).toBe('K1JT DE <DL3WDG> K');
    expect(J.withMyCallPrefix('TNX DL3WDG.', 'DL3WDG')).toBe('TNX DL3WDG.');
    expect(J.withMyCallPrefix('DL3WDG: HELLO', 'DL3WDG')).toBe('DL3WDG: HELLO');
    expect(J.withMyCallPrefix('HELLO DL3WDG/P', 'DL3WDG')).toBe('HELLO DL3WDG/P');
    expect(J.withMyCallPrefix('HELLO DL3WDG', 'DL3WDG/P')).toBe('HELLO DL3WDG');
    expect(J.withMyCallPrefix('HELLO EA8/DL3WDG', 'DL3WDG')).toBe('HELLO EA8/DL3WDG');
    expect(J.withMyCallPrefix('HELLO DL3WDGX', 'DL3WDG')).toBe('DL3WDG: HELLO DL3WDGX');
    expect(J.withMyCallPrefix('  HI ', ' dl3wdg/p ')).toBe('DL3WDG/P: HI');
    expect(J.withMyCallPrefix('HELLO', '')).toBe('HELLO');
    expect(J.withMyCallPrefix('  ', 'DL3WDG')).toBe('  ');
    expect(J.textHasCall('DL3WDG', '')).toBe(false);
  });

  it('decides the over’s prefix as WSJT-X does', () => {
    expect(J.overPrefixDue(true, true, 0, true, false, true, false)).toBe(true);
    expect(J.overPrefixDue(true, true, 0, true, true, true, false)).toBe(false);
    expect(J.overPrefixDue(true, true, 0, true, true, false, false)).toBe(true);
    expect(J.overPrefixDue(true, true, 0, true, false, false, false)).toBe(true);
    expect(J.overPrefixDue(false, true, 0, true, false, false, false)).toBe(false);
    expect(J.overPrefixDue(true, false, 0, true, false, false, false)).toBe(false);
    expect(J.overPrefixDue(true, true, 12, true, false, false, false)).toBe(false);
    expect(J.overPrefixDue(true, true, 0, false, false, false, false)).toBe(false);
    expect(J.overPrefixDue(true, true, 0, true, false, false, true)).toBe(false);
  });

  it('steps Enter through a QSO as WSJT-X does', () => {
    expect(J.enterSendsKey('run', 'idle', false)).toBe(1);
    expect(J.stepAfterKey('run', 1, 'idle')).toBe('idle');
    expect(J.enterSendsKey('run', 'idle', true)).toBe(2);
    expect(J.stepAfterKey('run', 2, 'idle')).toBe('exchangeSent');
    expect(J.enterSendsKey('run', 'exchangeSent', true)).toBe(3);
    expect(J.stepAfterKey('run', 3, 'exchangeSent')).toBe('done');
    expect(J.enterSendsKey('run', 'done', true)).toBe(1);
    expect(J.stepAfterKey('run', 7, 'exchangeSent')).toBe('exchangeSent');
    expect(J.stepAfterKey('run', 4, 'exchangeSent')).toBe('exchangeSent');
    expect(J.enterSendsKey('sp', 'idle', false)).toBe(0);
    expect(J.enterSendsKey('sp', 'idle', true)).toBe(4);
    expect(J.stepAfterKey('sp', 4, 'idle')).toBe('callSent');
    expect(J.enterSendsKey('sp', 'callSent', true)).toBe(2);
    expect(J.stepAfterKey('sp', 2, 'callSent')).toBe('exchangeSent');
    expect(J.enterSendsKey('sp', 'exchangeSent', true)).toBe(3);
    expect(J.stepAfterKey('sp', 3, 'exchangeSent')).toBe('done');
    expect(J.enterSendsKey('sp', 'done', true)).toBe(0);
    expect(J.stepAfterKey('sp', 1, 'callSent')).toBe('callSent');
    for (const have of [false, true]) expect(J.enterSendsKey('off', 'idle', have)).toBe(0);
    expect(J.stepAfterKey('off', 2, 'idle')).toBe('idle');
  });

  it('loads sets as WSJT-X does: built-ins first, theirs after, names once', () => {
    const mine = { name: ' My  set ', builtIn: '', enter: 'sp', macros: [{ label: 'A', text: 'B' }] };
    const chat = { ...J.defaultMacroSet('Chat')!, macros: [{ label: 'X', text: 'Y' }] };
    const sets = J.cleanMacroSets([mine, chat, { name: 'my SET', builtIn: '' }, { name: 'Bad', builtIn: 'Nope' }]);
    expect(sets.map((s) => s.name)).toEqual(['Run', 'S&P', 'Chat', 'My set']);
    expect(sets[2]!.macros[0]).toEqual({ label: 'X', text: 'Y' });
    expect(sets[3]!.enter).toBe('sp');
    expect(sets[3]!.macros.length).toBe(16);
    expect(J.cleanMacroSets(null).map((s) => s.name)).toEqual(['Run', 'S&P', 'Chat']);
  });

  it('adds, renames, removes and restores as WSJT-X does', () => {
    let sets = J.defaultMacroSets();
    sets = J.addUserSet(sets, 'Run', 0);
    expect(sets[3]!.name).toBe('Run 2');
    expect(sets[3]!.builtIn).toBe('');
    expect(sets[3]!.enter).toBe('run');
    expect(J.renameSet(sets, 0, 'X')).toBeNull();
    expect(J.renameSet(sets, 3, 's&p')).toBeNull();
    sets = J.renameSet(sets, 3, ' Contest ')!;
    expect(sets[3]!.name).toBe('Contest');
    expect(J.removeSet(sets, 1)).toBeNull();
    const edited = sets.map((s, i) => (i === 1 ? { ...s, macros: s.macros.map(() => ({ label: '', text: '' })), enter: 'off' as const } : s));
    expect(J.restoreDefaults(edited, 1)![1]).toEqual(J.defaultMacroSet('S&P'));
    expect(J.restoreDefaults(sets, 3)).toBeNull();
    expect(J.removeSet(sets, 3)!.length).toBe(3);
    expect(J.uniqueName(sets, '  ')).toBe('My set');
  });
});

describe('the keys (test_jtty_key_router)', () => {
  const k = (key: string, m: Partial<J.KeyIn> = {}): J.KeyIn => ({ key, shift: false, ctrl: false, alt: false, meta: false, ...m });
  it('routes as WSJT-X does', () => {
    expect(J.routeKey(k('Escape'), 'txBox', true)).toEqual({ action: 'abort' });
    expect(J.routeKey(k('F9'), 'qsoField', true)).toEqual({ action: 'ptt' });
    expect(J.routeKey(k('F10'), 'other', true)).toEqual({ action: 'dxCall' });
    expect(J.routeKey(k('F3'), 'txBox', true)).toEqual({ action: 'macro', key: 3 });
    expect(J.routeKey(k('F8', { shift: true }), 'txBox', true)).toEqual({ action: 'macro', key: 16 });
    expect(J.routeKey(k('F11', { shift: true }), 'other', true)).toEqual({ action: 'txStep', hz: -150 });
    expect(J.routeKey(k('F12', { shift: true }), 'other', true)).toEqual({ action: 'txStep', hz: 150 });
    expect(J.routeKey(k('F11'), 'other', true)).toEqual({ action: 'none' });
    expect(J.routeKey(k('=', { ctrl: true }), 'txBox', true)).toEqual({ action: 'zoom', step: 1 });
    expect(J.routeKey(k('+', { ctrl: true, shift: true }), 'txBox', true)).toEqual({ action: 'zoom', step: 1 });
    expect(J.routeKey(k('-', { ctrl: true }), 'txBox', true)).toEqual({ action: 'zoom', step: -1 });
    expect(J.routeKey(k('0', { ctrl: true }), 'txBox', true)).toEqual({ action: 'zoom', step: 0 });
    expect(J.routeKey(k('Enter'), 'txBox', true)).toEqual({ action: 'enter' });
    expect(J.routeKey(k('Enter'), 'qsoField', true)).toEqual({ action: 'enter' });
    expect(J.routeKey(k('Enter'), 'textEntry', true)).toEqual({ action: 'none' });
    expect(J.routeKey(k('Enter'), 'txBox', false)).toEqual({ action: 'none' });
    expect(J.routeKey(k('ArrowUp', { ctrl: true }), 'txBox', true)).toEqual({ action: 'recall', step: -1 });
    expect(J.routeKey(k('ArrowDown', { ctrl: true }), 'other', true)).toEqual({ action: 'recall', step: 1 });
    expect(J.routeKey(k('ArrowUp', { ctrl: true }), 'qsoField', true)).toEqual({ action: 'none' });
    expect(J.routeKey(k('a'), 'other', true)).toEqual({ action: 'append', text: 'a' });
    expect(J.routeKey(k('a'), 'txBox', true)).toEqual({ action: 'none' });
    expect(J.routeKey(k('Backspace'), 'other', true)).toEqual({ action: 'backspace' });
    expect(J.routeKey(k('a', { ctrl: true }), 'other', true)).toEqual({ action: 'none' });
    expect(J.routeKey(k('@', { ctrl: true, alt: true }), 'other', true)).toEqual({ action: 'append', text: '@' });
    expect(J.routeKey(k('a', { meta: true }), 'other', true)).toEqual({ action: 'none' });
  });
});

describe('PSK Reporter (test_jtty_receive_results report syntax)', () => {
  const rows: [string, boolean, string][] = [
    ['cq  k1abc fn42ab', true, 'fn42ab'],
    ['De K1ABC', true, ''],
    ['W9XYZ K1ABC FN42', true, 'FN42'],
    ['CQ K1ABC/P FN42', true, 'FN42'],
    ['CQ K1ABC ZZ99', true, ''],
    ['CQ K1ABC RR73', true, ''],
    ['HELLO K1ABC FN42', false, ''],
    ['CQ EA8/K1ABC FN42', false, ''],
    ['CQ n0me FN42', false, ''],
    ['CQ', false, ''],
  ];
  it('spots the messages WSJT-X spots', () => {
    for (const [text, ok, grid] of rows) {
      const s = J.spotOf(text, 'N0ME');
      expect(s !== null, text).toBe(ok);
      if (s) expect(s.grid, text).toBe(grid);
    }
  });
  it('admits a message to the QSO frequency as WSJT-X does', () => {
    expect(J.onQsoFrequency(false, 1519.9, 1500, 20)).toBe(true);
    expect(J.onQsoFrequency(false, 1520, 1500, 20)).toBe(false);
    expect(J.onQsoFrequency(true, 1800, 1500, 20)).toBe(true);
  });
});

describe('the rest', () => {
  it('formats a line as WSJT-X does', () => {
    expect(J.decodeLine(1500.4, -7, 'CQ K1ABC')).toBe('1500  -7  CQ K1ABC');
    expect(J.decodeLine(987, 12, '')).toBe(' 987');
    expect(J.txLine(1500, 'CQ')).toBe('1500      CQ');
  });
  it('logs the exchanges as WSJT-X does', () => {
    expect(J.loggedExchange(' 005 ', 'none')).toBe('599 005');
    expect(J.loggedExchange('599 MA', 'rtty')).toBe('599 MA');
    expect(J.loggedExchange('1a ema', 'fd')).toBe('1A EMA');
    expect(J.loggedExchange('', 'none')).toBe('');
  });
  it('recalls overs as WSJT-X does', () => {
    const h = new J.TxHistory();
    expect(h.recall(-1, 'draft')).toBeNull();
    h.add(' ONE  ');
    h.add('ONE');
    h.add('TWO');
    expect(h.overs).toEqual(['ONE', 'TWO']);
    expect(h.recall(1, 'draft')).toBeNull();
    expect(h.recall(-1, 'draft')).toBe('TWO');
    expect(h.recall(-1, 'x')).toBe('ONE');
    expect(h.recall(-1, 'x')).toBeNull();
    expect(h.recall(1, 'x')).toBe('TWO');
    expect(h.recall(1, 'x')).toBe('draft');
    for (let i = 0; i < 30; i++) h.add(`O${i}`);
    expect(h.overs.length).toBe(20);
  });
  it('has WSJT-X’s JTTY dials', () => {
    expect(J.DIALS.map((d) => d / 1e6)).toEqual([1.839, 3.572, 7.078, 10.14, 14.09, 18.104, 21.09, 24.92, 28.09, 50.16, 144.16]);
  });
});

describe('planCommit with spaces out of place', () => {
  it('a leading or doubled space goes with its word (WSJT-X would send the bare space, holding the rest)', () => {
    expect(J.planCommit(' WORLD ', false, 0)).toEqual({ text: ' WORLD ', length: 7 });
    expect(J.planCommit(' WORLD NEX', false, 0)).toEqual({ text: ' WORLD ', length: 7 });
    expect(J.planCommit('HELLO  WORLD ', false, 0)).toEqual({ text: 'HELLO  WORLD ', length: 13 });
    expect(J.planCommit('HELLO  WORLD ', false, 1)).toEqual({ text: 'HELLO  ', length: 7 });
    expect(J.planCommit('  ', false, 0)).toEqual({ text: '', length: 0 });
    // (single-spaced, as WSJT-X)
    expect(J.planCommit('A B C ', false, 1)).toEqual({ text: 'A B ', length: 4 });
  });
});

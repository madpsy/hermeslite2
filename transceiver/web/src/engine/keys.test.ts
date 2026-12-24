import { describe, expect, it } from 'vitest';
import * as K from './keys';

const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage ??= {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
};

const ev = (key: string, m: Partial<{ ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }> = {}) => ({
  key,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...m,
});

describe('keys', () => {
  it('has no default bound twice, and none reserved', () => {
    const keys = K.ACTIONS.map((a) => K.normalise(a.key));
    expect(new Set(keys).size).toBe(keys.length);
    for (const k of keys) expect(K.RESERVED).not.toContain(k);
    // Every default is what a key press makes.
    for (const a of K.ACTIONS) expect(K.normalise(a.key)).toBe(a.key);
  });

  it('reads key presses as bindings', () => {
    expect(K.chord(ev('m'))).toBe('m');
    expect(K.chord(ev('M', { shiftKey: true }))).toBe('Shift+M');
    expect(K.chord(ev('m', { shiftKey: true }))).toBe('Shift+M'); // caps lock, or a layout's quirk
    expect(K.chord(ev('?', { shiftKey: true }))).toBe('?');
    expect(K.chord(ev('ArrowUp', { shiftKey: true }))).toBe('Shift+ArrowUp');
    expect(K.chord(ev('k', { ctrlKey: true, altKey: true }))).toBe('Ctrl+Alt+k');
    expect(K.chord(ev('Shift', { shiftKey: true }))).toBeNull();
    expect(K.chord(ev(' '))).toBe('Space');
    const d = K.defaults();
    expect(K.actionFor(d, K.chord(ev('PageUp'))!)).toBe('band.up');
    expect(K.actionFor(d, K.chord(ev('3'))!)).toBeNull();
    // Receivers on Shift+digit, read by the key's place whatever the layout types (US "#", UK "£")
    expect(K.chord({ ...ev('#', { shiftKey: true }), code: 'Digit3' })).toBe('Shift+3');
    expect(K.chord({ ...ev('£', { shiftKey: true }), code: 'Digit3' })).toBe('Shift+3');
    expect(K.actionFor(d, K.chord({ ...ev('#', { shiftKey: true }), code: 'Digit3' })!)).toBe('rx.3');
    expect(K.chord({ ...ev('¡', { altKey: true }), code: 'Digit1' })).toBe('Alt+1');
    expect(K.chord({ ...ev('1'), code: 'Digit1' })).toBe('1');
    // (a "?" is still a "?", whatever makes it)
    expect(K.chord({ ...ev('?', { shiftKey: true }), code: 'Slash' })).toBe('?');
    expect(K.actionFor(d, K.chord(ev('R', { shiftKey: true }))!)).toBe('rit.clear');
    expect(K.label('Shift+ArrowUp')).toBe('Shift+↑');
    expect(K.label('m')).toBe('M');
  });

  it('rebinds: a taken key moves, reserved keys are refused, and only changes are kept', () => {
    let { map, took } = K.bind(K.defaults(), 'nr', 'b');
    expect(took).toBe('nb');
    expect(map.nr).toBe('b');
    expect(map.nb).toBe('');
    expect(K.bind(map, 'nr', 'Space').map.nr).toBe('b');
    ({ map } = K.bind(map, 'nb', 'shift+j'));
    expect(map.nb).toBe('Shift+J');
    K.save(map);
    expect(JSON.parse(localStorage.getItem('hl2trx.keys')!)).toEqual({ nr: 'b', nb: 'Shift+J' });
    const back = K.load();
    expect(back.nr).toBe('b');
    expect(back.nb).toBe('Shift+J');
    expect(back.sql).toBe('q');
  });

  it('a new action’s default never takes a key the operator had given to another, or to an entry', () => {
    localStorage.setItem('hl2trx.keys', JSON.stringify({ nb: 'Shift+B' }));
    localStorage.setItem('hl2trx.keys.extra', JSON.stringify([{ key: 'Shift+K', fn: 'mute', map: { m: 'toggle' } }]));
    const m = K.load();
    expect([m.nb, m['bm.add'], m['bm.open']]).toEqual(['Shift+B', '', '']);
    expect(K.loadExtra().map((x) => x.key)).toEqual(['Shift+K']);
    expect(m['bm.next']).toBe('Shift+PageUp');
    localStorage.setItem('hl2trx.keys.extra', '[]');
  });

  it('a stored clash keeps the first and frees the other', () => {
    localStorage.setItem('hl2trx.keys', JSON.stringify({ nr: 'q' }));
    const m = K.load();
    expect(m.nr).toBe('q');
    expect(m.sql).toBe('');
  });

  it('leaves typing alone', () => {
    const t = (tagName: string, type?: string) => ({ target: { tagName, type } as unknown as EventTarget, defaultPrevented: false });
    expect(K.ignore(t('INPUT', 'text'))).toBe(true);
    expect(K.ignore(t('INPUT', 'range'))).toBe(true); // a slider's arrows are its own
    expect(K.ignore(t('INPUT', 'checkbox'))).toBe(false);
    expect(K.ignore(t('BUTTON'))).toBe(false);
    expect(K.ignore(t('SELECT'))).toBe(true);
    // Space: a character only while typing; on a button, slider or checkbox it's the PTT
    expect(K.typingIn(t('INPUT', 'text').target)).toBe(true);
    expect(K.typingIn(t('INPUT', 'number').target)).toBe(true);
    expect(K.typingIn(t('TEXTAREA').target)).toBe(true);
    expect(K.typingIn(t('SELECT').target)).toBe(true);
    expect(K.typingIn(t('INPUT', 'range').target)).toBe(false);
    expect(K.typingIn(t('INPUT', 'checkbox').target)).toBe(false);
    expect(K.typingIn(t('BUTTON').target)).toBe(false);
    expect(K.typingIn(null)).toBe(false);
    expect(K.ignore({ target: null, defaultPrevented: true })).toBe(true);
  });
});

describe('more shortcuts', () => {
  it('none kept to begin with; kept and read back; nonsense, reserved keys and duplicates dropped', () => {
    expect(K.loadExtra()).toEqual([]);
    const l: K.Extra[] = [
      { key: 'F5', fn: 'tx.tune', map: { m: 'toggle' } },
      { key: 'Ctrl+m', fn: 'rx.mode', map: { m: 'setTo', v: 'CWU' } },
    ];
    K.saveExtra(l);
    expect(K.loadExtra()).toEqual(l);
    expect(K.cleanExtra([{ key: 'Space', fn: 'mute', map: { m: 'toggle' } }, { key: 'q', fn: 'nope', map: { m: 'press' } }, { key: 'F5', fn: 'mute', map: { m: 'toggle' } }, { key: 'F5', fn: 'nr', map: { m: 'toggle' } }])).toEqual([{ key: 'F5', fn: 'mute', map: { m: 'toggle' } }]);
    expect(K.cleanExtra('junk')).toEqual([]);
  });

  it('a key is an action’s or an entry’s, never both', () => {
    const map = K.defaults();
    const r = K.bindExtra(map, [], 'm', { fn: 'tx.tune', map: { m: 'hold' } });
    expect(r.map['mode.next']).toBe('');
    expect(r.list).toEqual([{ key: 'm', fn: 'tx.tune', map: { m: 'hold' } }]);
    expect(K.extraFor(r.list, 'm')?.fn).toBe('tx.tune');
    const back = K.bind(r.map, 'mode.next', 'm', r.list);
    expect(back.map['mode.next']).toBe('m');
    expect(back.extra).toEqual([]);
    expect(K.bindExtra(map, [], 'Space', { fn: 'mute', map: { m: 'toggle' } }).list).toEqual([]);
  });
});

import { beforeEach, describe, expect, it, vi } from 'vitest';
import * as N from './notify';

const note = (o: Partial<N.Note> = {}): N.Note => ({ id: 'n1', category: 'test', level: 'info', title: 'T', time: 0, actions: [], count: 1, read: false, ...o });
const S = (o: Partial<N.Settings> = {}): N.Settings => ({ ...N.DEFAULT_SETTINGS, ...o });
const at = (h: number, m = 0) => new Date(2026, 11, 16, h, m);

describe('notifications: the model', () => {
  beforeEach(() => N.useNotify.setState({ history: [], toasts: [], settings: N.DEFAULT_SETTINGS }));

  it('repeats coalesce: the same id, counted, unread, to the top; the history kept to 200', () => {
    let h: N.Note[] = [];
    const a = N.coalesce(h, note({ id: 'a', coalesce: 'k' }));
    h = N.putNote(h, a);
    h = N.putNote(h, N.coalesce(h, note({ id: 'b' })));
    h = N.markRead(h, ['a'], false);
    expect(h.find((n) => n.id === 'a')!.read).toBe(true);
    const again = N.coalesce(h, note({ id: 'c', coalesce: 'k', title: 'again' }));
    expect(again).toMatchObject({ id: 'a', count: 2, read: false, title: 'again' });
    h = N.putNote(h, again);
    expect(h.map((n) => n.id)).toEqual(['a', 'b']);
    expect(N.coalesce(h, note({ id: 'd', category: 'other', coalesce: 'k' })).count).toBe(1);
    for (let i = 0; i < 250; i++) h = N.putNote(h, note({ id: `x${i}` }));
    expect(h.length).toBe(N.HISTORY);
    expect(N.unread(N.markRead(h, [], true))).toBe(0);
  });

  it('expiry and how long a toast stays', () => {
    expect(N.expired(note({ expires: 1000 }), 1001)).toBe(true);
    expect(N.expired(note({ expires: 1000 }), 999)).toBe(false);
    expect(N.expired(note(), 9e12)).toBe(false);
    const s = { durationS: 6 };
    expect(N.timeoutOf(note(), s)).toBe(6000);
    expect(N.timeoutOf(note({ level: 'success', timeoutMs: 2500 }), s)).toBe(2500);
    expect(N.timeoutOf(note({ level: 'warn' }), s)).toBeNull();
    expect(N.timeoutOf(note({ level: 'alarm' }), s)).toBeNull();
    expect(N.timeoutOf(note({ sticky: true, timeoutMs: 100 }), s)).toBeNull();
  });

  it('a category’s own time: before the poster’s and the general one, until dismissed too; never shortening a warning', () => {
    const s = { durationS: 6, cats: { test: { delivery: 'toast' as const, sound: true, stayS: 20 }, held: { delivery: 'toast' as const, sound: true, stayS: 0 } } };
    expect(N.timeoutOf(note(), s)).toBe(20_000);
    expect(N.timeoutOf(note({ timeoutMs: 2500 }), s)).toBe(20_000);
    expect(N.timeoutOf(note({ category: 'held' }), s)).toBeNull();
    // (a category without one: the poster's, else the general)
    expect(N.timeoutOf(note({ category: 'other' }), s)).toBe(6000);
    expect(N.timeoutOf(note({ category: 'other', timeoutMs: 2500 }), s)).toBe(2500);
    // (warnings and alarms still stay, sticky still sticks)
    expect(N.timeoutOf(note({ level: 'warn' }), s)).toBeNull();
    expect(N.timeoutOf(note({ level: 'alarm' }), s)).toBeNull();
    expect(N.timeoutOf(note({ sticky: true }), s)).toBeNull();
  });

  it('a category’s time kept only when it is one offered', () => {
    const c = N.cleanSettings({ cats: { a: { delivery: 'toast', sound: true, stayS: 15 }, b: { delivery: 'toast', sound: true, stayS: 0 }, c: { delivery: 'toast', sound: true, stayS: 7 }, d: { delivery: 'toast', sound: true, stayS: '15' }, e: { delivery: 'toast', sound: true } } });
    expect(c.cats).toEqual({
      a: { delivery: 'toast', sound: true, stayS: 15 },
      b: { delivery: 'toast', sound: true, stayS: 0 },
      c: { delivery: 'toast', sound: true },
      d: { delivery: 'toast', sound: true },
      e: { delivery: 'toast', sound: true },
    });
    expect(N.choiceOf(c, 'a').stayS).toBe(15);
    expect(N.choiceOf(c, 'zzz').stayS).toBeUndefined();
  });

  it('at most 4 toasts on screen, the first to arrive, newest on top; the rest wait', () => {
    let t: N.Toast[] = [];
    for (let i = 1; i <= 6; i++) t = N.putToast(t, note({ id: `t${i}` }));
    const s = N.onScreen(t);
    expect(s.shown.map((x) => x.note.id)).toEqual(['t4', 't3', 't2', 't1']);
    expect(s.waiting).toBe(2);
    // a repeat updates where it is (its timer again)
    t = N.putToast(t, note({ id: 't2', count: 2 }));
    expect(t[1]).toMatchObject({ v: 1, note: { count: 2 } });
    expect(t.length).toBe(6);
    // one dismissed: the next waiting comes on
    N.useNotify.setState({ toasts: t });
    N.dismissToast('t1');
    expect(N.onScreen(N.useNotify.getState().toasts).shown.map((x) => x.note.id)).toEqual(['t5', 't4', 't3', 't2']);
  });

  it('passing chatter: a toast, not kept, a repeat counted', () => {
    N.chatter('Hello');
    N.chatter('Hello');
    N.chatter('Other');
    const t = N.useNotify.getState().toasts;
    expect(t.map((x) => [x.note.title, x.note.count, x.note.chatter])).toEqual([
      ['Hello', 2, true],
      ['Other', 1, true],
    ]);
    expect(N.useNotify.getState().history).toEqual([]);
  });

  it('quiet hours, across midnight or not', () => {
    const q = { on: true, from: '22:00', to: '07:00' };
    expect([at(21, 59), at(22), at(3), at(6, 59), at(7)].map((d) => N.inQuiet(q, d))).toEqual([false, true, true, true, false]);
    const day = { on: true, from: '12:00', to: '13:30' };
    expect([at(11, 59), at(12), at(13, 29), at(13, 30)].map((d) => N.inQuiet(day, d))).toEqual([false, true, true, false]);
    expect(N.inQuiet({ ...q, on: false }, at(23))).toBe(false);
    expect(N.inQuiet({ on: true, from: '10:00', to: '10:00' }, at(10))).toBe(false);
  });

  it('delivery: in view or hidden, the chosen page, permission, per category, quiet hours, the master switch', () => {
    const d = (o: Partial<Parameters<typeof N.deliver>[0]> = {}) => N.deliver({ settings: S(), note: note(), visible: true, chosen: true, permission: 'granted', now: at(12), ...o });
    // auto: a toast in view, a system notification hidden (the chosen page only); the sound from the chosen page
    expect(d()).toEqual({ toast: true, system: false, sound: true });
    expect(d({ visible: false })).toEqual({ toast: false, system: true, sound: true });
    expect(d({ visible: false, chosen: false })).toEqual({ toast: false, system: false, sound: false });
    expect(d({ chosen: false })).toEqual({ toast: true, system: false, sound: false });
    // no permission: a toast where in view, nothing hidden
    expect(d({ visible: false, permission: 'default' })).toEqual({ toast: false, system: false, sound: false });
    expect(d({ permission: 'unsupported' }).toast).toBe(true);
    // per category
    const cat = (delivery: N.Delivery, sound = true) => S({ cats: { test: { delivery, sound } } });
    expect(d({ settings: cat('off') })).toEqual({ toast: false, system: false, sound: false });
    expect(d({ settings: cat('toast'), visible: false })).toEqual({ toast: false, system: false, sound: false });
    expect(d({ settings: cat('system') })).toEqual({ toast: false, system: true, sound: true });
    expect(d({ settings: cat('system'), permission: 'denied' })).toEqual({ toast: true, system: false, sound: true });
    expect(d({ settings: cat('system'), chosen: false })).toEqual({ toast: true, system: false, sound: false });
    expect(d({ settings: cat('auto', false) }).sound).toBe(false);
    expect(d({ settings: S({ sound: false }) }).sound).toBe(false);
    // quiet hours: no sound, no system notification; an alarm still does
    const quiet = S({ quiet: { on: true, from: '11:00', to: '13:00' } });
    expect(d({ settings: quiet })).toEqual({ toast: true, system: false, sound: false });
    expect(d({ settings: quiet, visible: false })).toEqual({ toast: false, system: false, sound: false });
    expect(d({ settings: quiet, visible: false, note: note({ level: 'alarm' }) })).toEqual({ toast: false, system: true, sound: true });
    // off: nothing; chatter: a toast whatever the settings say
    expect(d({ settings: S({ on: false }) })).toEqual({ toast: false, system: false, sound: false });
    expect(d({ settings: S({ on: false }), note: note({ chatter: true }) })).toEqual({ toast: true, system: false, sound: false });
    expect(d({ note: note({ chatter: true }), visible: false })).toEqual({ toast: false, system: false, sound: false });
  });

  it('categories: registered, their defaults, an unknown one auto', () => {
    N.registerCategory({ key: 'x.decode', name: 'Decodes', description: 'd', delivery: 'toast', sound: false });
    expect(N.categories().some((c) => c.key === 'test')).toBe(true);
    expect(N.choiceOf(S(), 'x.decode')).toEqual({ delivery: 'toast', sound: false });
    expect(N.choiceOf(S({ cats: { 'x.decode': { delivery: 'off', sound: true } } }), 'x.decode')).toEqual({ delivery: 'off', sound: true });
    expect(N.category('nobody')).toMatchObject({ name: 'nobody', delivery: 'auto' });
  });

  it('saved settings are cleaned', () => {
    expect(N.cleanSettings(null)).toEqual(N.DEFAULT_SETTINGS);
    expect(N.cleanSettings('junk')).toEqual(N.DEFAULT_SETTINGS);
    const c = N.cleanSettings({ on: false, quiet: { on: true, from: '25:00', to: '06:15' }, position: 'middle', phone: 'bottom', durationS: 999, sound: 'yes', cats: { ok: { delivery: 'system', sound: false }, 'bad key!': { delivery: 'toast' }, bad: { delivery: 'loud' }, x: null } });
    expect(c).toEqual({ on: false, quiet: { on: true, from: '22:00', to: '06:15' }, position: 'bottom-right', phone: 'bottom', durationS: 60, sound: true, cats: { ok: { delivery: 'system', sound: false } } });
    expect(N.cleanSettings({ durationS: 0.4 }).durationS).toBe(2);
    expect(N.cleanSettings({ position: 'top-centre' }).position).toBe('top-centre');
  });

  it('placement: each corner and centre, clear of the bars, growing away from its edge; the phone across', () => {
    const clear = { top: 52, bottom: 24 };
    expect(N.placement({ position: 'bottom-right', phone: 'top' }, false, clear)).toEqual({ bottom: 32, right: 16, centre: false, full: false, grow: 'up' });
    expect(N.placement({ position: 'top-left', phone: 'top' }, false, clear)).toEqual({ top: 60, left: 16, centre: false, full: false, grow: 'down' });
    expect(N.placement({ position: 'top-centre', phone: 'top' }, false, clear)).toEqual({ top: 60, centre: true, full: false, grow: 'down' });
    expect(N.placement({ position: 'bottom-centre', phone: 'top' }, false, clear)).toMatchObject({ bottom: 32, centre: true, grow: 'up' });
    expect(N.placement({ position: 'top-right', phone: 'top' }, false, clear)).toMatchObject({ top: 60, right: 16 });
    expect(N.placement({ position: 'bottom-left', phone: 'top' }, false, clear)).toMatchObject({ bottom: 32, left: 16 });
    expect(N.placement({ position: 'bottom-left', phone: 'top' }, true, clear)).toEqual({ top: 60, left: 8, right: 8, centre: false, full: true, grow: 'down' });
    expect(N.placement({ position: 'top-left', phone: 'bottom' }, true, clear)).toEqual({ bottom: 32, left: 8, right: 8, centre: false, full: true, grow: 'up' });
  });

  it('the bars kept clear of: the top ones above, the bottom ones below, hidden ones left out', () => {
    const r = (top: number, bottom: number) => ({ top, bottom });
    // the top bar (0–44), the update bar below it (52–86); the status bar (776–800), the phone's PTT row (700–760)
    expect(N.clearOf([r(0, 44), r(52, 86)], [r(776, 800), r(700, 760)], 800)).toEqual({ top: 86, bottom: 100 });
    // the update bar not shown (no height), a PTT row in the upper half (the desktop's panel): not counted
    expect(N.clearOf([r(0, 44), r(0, 0)], [r(776, 800), r(120, 200)], 800)).toEqual({ top: 44, bottom: 24 });
    expect(N.clearOf([], [], 800)).toEqual({ top: 0, bottom: 0 });
  });
});

describe('notifications: actions', () => {
  const env = (o: Partial<{ full: boolean; now: number; ask: (q: string) => boolean }> = {}) => ({ full: true, now: 0, ask: () => true, ...o });

  it('run by name from a click: unknown refused, expired refused, signed-in only, asked first, dismiss', async () => {
    const h = vi.fn();
    const off = N.registerAction('t.do', h);
    const n = note({ expires: 100 });
    expect(await N.runAction({ label: 'X', run: 'nobody' }, n, env())).toEqual({ ok: false, why: 'nothing does "nobody" in this page' });
    expect(await N.runAction({ label: 'X', run: 't.do' }, n, env({ now: 101 }))).toEqual({ ok: false, why: 'too late: that has expired' });
    expect(await N.runAction({ label: 'X', run: 't.do', needsFull: true }, n, env({ full: false }))).toEqual({ ok: false, why: 'sign in to do that' });
    const ask = vi.fn(() => false);
    expect(await N.runAction({ label: 'X', run: 't.do', confirm: 'Sure?' }, n, env({ ask }))).toEqual({ ok: false, why: 'cancelled' });
    expect(ask).toHaveBeenCalledWith('Sure?');
    expect(h).not.toHaveBeenCalled();
    const a = { label: 'X', run: 't.do', args: { hz: 7074000 }, dismiss: false };
    expect(await N.runAction(a, n, env())).toEqual({ ok: true, dismiss: false });
    expect(h).toHaveBeenCalledWith({ hz: 7074000 }, { note: n, action: a });
    expect(await N.runAction({ label: 'X', run: 't.do' }, n, env())).toEqual({ ok: true, dismiss: true });
    // a handler that throws: said, not dismissed
    N.registerAction('t.fail', () => {
      throw new Error('no radio');
    });
    expect(await N.runAction({ label: 'X', run: 't.fail' }, n, env())).toEqual({ ok: false, why: 'no radio' });
    off();
    expect(N.hasAction('t.do')).toBe(false);
  });

  it('to and from the wire', () => {
    const w = N.toWire({ category: 'test', level: 'warn', title: 'T', actions: [{ label: 'A', run: 'tune', args: { hz: 1 } }], click: { label: 'C', run: 'dismiss' }, expires: 5, coalesce: 'k' });
    const back = N.fromWire({ ...w, id: 'n9', time: 10n, count: 2, read: false });
    expect(back).toEqual({ id: 'n9', category: 'test', level: 'warn', title: 'T', time: 10, actions: [{ label: 'A', run: 'tune', args: { hz: 1 } }], click: { label: 'C', run: 'dismiss' }, coalesce: 'k', expires: 5, count: 2, read: false });
    const bad = N.fromWire({ ...w, id: 'x', level: 'loud', actionsJson: '[1,{"label":"ok","run":"x"}]', clickJson: '{', time: 0, count: 0, read: true });
    expect(bad).toMatchObject({ level: 'info', actions: [{ label: 'ok', run: 'x' }], count: 1 });
    expect(bad.click).toBeUndefined();
  });
});

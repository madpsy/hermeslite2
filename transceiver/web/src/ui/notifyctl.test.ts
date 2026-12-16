import { beforeEach, describe, expect, it, vi } from 'vitest';

// (Leaflet wants a browser to load in)
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, focus: () => {} });
});
import { notify, useStore } from '../store';
import * as N from '../engine/notify';
import * as P from '../engine/prefs';
import type { SysNotify } from '../engine/sysnotify';
import * as ctl from './notifyctl';

const sent: { case: string; value: unknown }[] = [];
const shown: string[] = [];
let perm: N.Permission = 'granted';
let clickBack: (id: string, a: number) => void = () => {};
const fake: SysNotify = {
  secure: () => true,
  permission: () => perm,
  request: async () => perm,
  maxActions: () => 2,
  show: async (n) => (shown.push(n.id), true),
  onClick: (f) => {
    clickBack = f;
  },
};
let inView = true;
ctl.setSystem(fake);
ctl.setVisibility(() => inView);
ctl.start();

const wire = (o: Partial<ReturnType<typeof N.toWire>> & { id: string; read?: boolean }) => ({ ...N.toWire({ category: 'test', level: 'info', title: 'T' }), time: 1n, count: 1, read: false, ...o });

describe('notifications in the page', () => {
  beforeEach(() => {
    sent.length = 0;
    shown.length = 0;
    perm = 'granted';
    inView = true;
    useStore.setState({ connected: true, access: 'full', send: ((m: { case: string; value: unknown }) => void sent.push(m)) as never, notifyOpen: false });
    N.useNotify.setState({ history: [], toasts: [], settings: N.DEFAULT_SETTINGS });
  });

  it('posts through the server; shows it alone when not connected', () => {
    ctl.post({ category: 'test', level: 'warn', title: 'Hello', actions: [{ label: 'A', run: 'dismiss' }] });
    expect(sent).toEqual([{ case: 'notifyPost', value: expect.objectContaining({ category: 'test', level: 'warn', title: 'Hello', actionsJson: '[{"label":"A","run":"dismiss"}]' }) }]);
    expect(N.useNotify.getState().history).toEqual([]);
    useStore.setState({ connected: false });
    ctl.post({ category: 'test', level: 'info', title: 'Alone', coalesce: 'k' });
    ctl.post({ category: 'test', level: 'info', title: 'Alone', coalesce: 'k' });
    const h = N.useNotify.getState().history;
    expect(h.map((n) => [n.title, n.count])).toEqual([['Alone', 2]]);
    expect(N.useNotify.getState().toasts.map((t) => t.note.count)).toEqual([2]);
  });

  it('what the server sends: the history, a new one (a toast in view; a system notification hidden on the chosen page), read', () => {
    ctl.fromServer({ case: 'notifyHistory', value: { notes: [wire({ id: 'n1', read: true }), wire({ id: 'n2' })] } });
    expect(N.unread(N.useNotify.getState().history)).toBe(1);
    ctl.fromServer({ case: 'notifyPosted', value: { note: wire({ id: 'n3', title: 'New' }), system: false } });
    expect(N.useNotify.getState().history[0]!.id).toBe('n3');
    expect(N.useNotify.getState().toasts.map((t) => t.note.id)).toEqual(['n3']);
    inView = false;
    ctl.fromServer({ case: 'notifyPosted', value: { note: wire({ id: 'n4' }), system: true } });
    ctl.fromServer({ case: 'notifyPosted', value: { note: wire({ id: 'n5' }), system: false } });
    expect(shown).toEqual(['n4']);
    expect(N.useNotify.getState().toasts.length).toBe(1);
    ctl.fromServer({ case: 'notifyRead', value: { ids: ['n2', 'n3'], all: false } });
    expect(N.useNotify.getState().history.filter((n) => !n.read).map((n) => n.id)).toEqual(['n5', 'n4']);
    // cleared (another page): the history and its toasts go, chatter stays
    notify('chatter');
    ctl.fromServer({ case: 'notifyHistory', value: { notes: [] } });
    expect(N.useNotify.getState().toasts.map((t) => t.note.title)).toEqual(['chatter']);
  });

  it('the old notify(text): an info toast, not in the history; still the store notice', () => {
    notify('Rotator: not connected');
    expect(useStore.getState().notice?.text).toBe('Rotator: not connected');
    expect(N.useNotify.getState().toasts[0]!.note).toMatchObject({ title: 'Rotator: not connected', level: 'info', chatter: true, actions: [] });
    expect(N.useNotify.getState().history).toEqual([]);
  });

  it('clicks: read and dismissed; a server action sent back with its place; signed-in only refused; a system notification click', async () => {
    const n = N.fromWire(wire({ id: 'n7', actionsJson: JSON.stringify([{ label: 'Focus', run: 'panel.open', args: { panel: 'notifications' } }, { label: 'Echo', run: 'server', args: { op: 'test.echo' } }, { label: 'Full', run: 'dismiss', needsFull: true }]) }));
    N.useNotify.setState({ history: [n], toasts: N.putToast([], n) });
    await ctl.click(n, n.actions[1]);
    expect(sent).toEqual([
      { case: 'notifyAct', value: { id: 'n7', action: 1 } },
      { case: 'notifyRead', value: { ids: ['n7'], all: false } },
    ]);
    expect(N.useNotify.getState().toasts).toEqual([]);
    // a system notification's button, as the service worker reports it: the panel opened
    clickBack('n7', 0);
    await new Promise((r) => setTimeout(r, 0));
    expect(useStore.getState().notifyOpen).toBe(true);
    useStore.setState({ access: 'listen' });
    await ctl.click(n, n.actions[2]);
    expect(N.useNotify.getState().toasts.at(-1)!.note.title).toBe('sign in to do that');
    // expired: refused, said
    await ctl.click({ ...n, expires: 1 }, n.actions[0]);
    expect(N.useNotify.getState().toasts.at(-1)!.note.title).toBe('too late: that has expired');
  });

  it('an action that asks first: asked in the page, run on Yes only', async () => {
    const n = N.fromWire(wire({ id: 'q1' }));
    const a: N.Action = { label: 'Open', run: 'panel.open', args: { panel: 'so2r' }, confirm: 'Open the SO2R window?' };
    useStore.setState({ so2rOpen: false });
    let p = ctl.click(n, a);
    await Promise.resolve();
    expect(ctl.useAsk.getState().q?.text).toBe('Open the SO2R window?');
    ctl.useAsk.getState().q!.done(false);
    await p;
    expect(useStore.getState().so2rOpen).toBe(false);
    expect(ctl.useAsk.getState().q).toBeNull();
    p = ctl.click(n, a);
    await Promise.resolve();
    ctl.useAsk.getState().q!.done(true);
    await p;
    expect(useStore.getState().so2rOpen).toBe(true);
  });

  it('snooze puts a category off; tune needs a frequency; the test posts two buttons', async () => {
    const n = N.fromWire(wire({ id: 's1', category: 'test' }));
    await ctl.click(n, { label: 'Quiet', run: 'snooze', args: { minutes: 10 } });
    ctl.fromServer({ case: 'notifyPosted', value: { note: wire({ id: 's2' }), system: true } });
    expect(N.useNotify.getState().toasts.some((t) => t.note.id === 's2')).toBe(false);
    ctl.fromServer({ case: 'notifyPosted', value: { note: wire({ id: 's3', category: 'other' }), system: true } });
    expect(N.useNotify.getState().toasts.some((t) => t.note.id === 's3')).toBe(true);
    await ctl.click(n, { label: 'Tune', run: 'tune', args: {} });
    expect(N.useNotify.getState().toasts.at(-1)!.note.title).toBe('no frequency to tune to');
    sent.length = 0;
    ctl.test();
    const v = sent[0]!.value as { actionsJson: string };
    expect(JSON.parse(v.actionsJson).map((a: N.Action) => a.run)).toEqual(['window.focus', 'server']);
  });

  it('settings kept (cleaned), the preview shown where toasts go', () => {
    ctl.setSettings({ position: 'top-centre', durationS: 500 });
    expect(P.get('notify')).toMatchObject({ position: 'top-centre', durationS: 60 });
    ctl.preview();
    ctl.preview();
    expect(N.useNotify.getState().toasts.filter((t) => t.note.id === 'preview').length).toBe(1);
    ctl.setSettings({ position: 'bottom-right', durationS: 6 });
  });
});

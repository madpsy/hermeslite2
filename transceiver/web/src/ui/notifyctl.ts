// Notifications from the page: post (to the server, which keeps the session's history and sends it to every page of
// the session, this one too), what the server sends (the history, a new one, read), and a notification shown: a toast
// in a page in view, a system notification from the page the server chose (focused most recently), its sound. The
// built-in actions: 'window.focus', 'panel.open', 'tune', 'server', 'dismiss', 'snooze'. An action runs only from a
// click (a toast's, the history's, a system notification's), through the page's own paths: tuning as a click on a
// spot tunes, anything that transmits through its own controls and their checks.

import { create } from 'zustand';
import * as N from '../engine/notify';
import * as P from '../engine/prefs';
import { browserNotify, type SysNotify } from '../engine/sysnotify';
import * as W from '../engine/windows';
import { useStore, type Store } from '../store';
import { decoderOf, showDigital } from './digictl';
import { tuneSelected } from './spotsctl';

let sys: SysNotify | null = null;
/** The browser's notifications (tests set their own). */
export function system(): SysNotify {
  return (sys ??= browserNotify());
}
export function setSystem(s: SysNotify): void {
  sys = s;
}

/** Categories put off ("snooze") until then (ms), in this page. */
const snoozed = new Map<string, number>();

const send = (m: { case: string; value: unknown }) => {
  const st = useStore.getState();
  if (!st.connected) return false;
  st.send(m as never);
  return true;
};

/** Post a notification: through the server (kept in the session's history, shown in all its pages); shown here
 *  alone when there's no connection (and kept in this page's list until there is). */
export function post(n: N.NoteIn): void {
  if (send({ case: 'notifyPost', value: N.toWire(n) })) return;
  const h = N.useNotify.getState().history;
  const note = N.coalesce(h, { ...n, id: n.id ?? `p${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`, time: n.time ?? Date.now(), actions: n.actions ?? [], count: 1, read: false });
  N.useNotify.setState({ history: N.putNote(h, note) });
  present(note, true);
}

/** What the server sent. */
export function fromServer(m: { case: 'notifyHistory'; value: { notes: Parameters<typeof N.fromWire>[0][] } } | { case: 'notifyPosted'; value: { note?: Parameters<typeof N.fromWire>[0]; system: boolean } } | { case: 'notifyRead'; value: { ids: string[]; all: boolean } }): void {
  const s = N.useNotify.getState();
  if (m.case === 'notifyHistory') {
    const notes = m.value.notes.map(N.fromWire);
    N.useNotify.setState({ history: notes, toasts: s.toasts.filter((t) => t.note.chatter || notes.some((n) => n.id === t.note.id)) });
  } else if (m.case === 'notifyPosted' && m.value.note) {
    const n = N.fromWire(m.value.note);
    N.useNotify.setState({ history: N.putNote(s.history, n) });
    present(n, m.value.system);
  } else if (m.case === 'notifyRead') {
    N.useNotify.setState({ history: N.markRead(s.history, m.value.ids, m.value.all) });
  }
}

/** The page in view: the main window or one of ours showing (tests set their own). */
let visible = () => (typeof document === 'undefined' ? false : W.showing());
export function setVisibility(f: () => boolean): void {
  visible = f;
}

/** A notification shown as its delivery says. */
export function present(n: N.Note, chosen: boolean, now = new Date()): N.Note {
  const s = N.useNotify.getState();
  const until = snoozed.get(n.category);
  if (until && now.getTime() < until) return n;
  const d = N.deliver({ settings: s.settings, note: n, visible: visible(), chosen, permission: system().permission(), now, shown: s.toasts.some((t) => t.note.id === n.id) });
  if (d.toast) N.useNotify.setState({ toasts: N.putToast(N.useNotify.getState().toasts, n) });
  if (d.system) void system().show(n);
  if (d.sound) chime(N.chimeOf(n));
  return n;
}

/** The notification sound (made by the server: the page only plays it). */
function chime(level: string): void {
  try {
    const a = new Audio(`/api/notify/chime.wav?level=${level}`);
    a.volume = 0.6;
    void a.play().catch(() => {});
  } catch {
    /* (no audio element) */
  }
}

/** Read: here and in every page of the session. */
export function markRead(ids: string[], all = false): void {
  const s = N.useNotify.getState();
  N.useNotify.setState({ history: N.markRead(s.history, ids, all) });
  send({ case: 'notifyRead', value: { ids, all } });
}

export function clearHistory(): void {
  N.useNotify.setState({ history: [] });
  send({ case: 'notifyClear', value: {} });
}

/** A toast closed (×, Esc): read. */
export function dismiss(n: N.Note): void {
  N.dismissToast(n.id);
  if (!n.chatter && !n.read) markRead([n.id]);
}

/** A click: on one of its buttons (`a`), or the notification itself (its click action, if any). */
export async function click(n: N.Note, a?: N.Action): Promise<void> {
  const act = a ?? n.click;
  if (!act) {
    if (!n.chatter && !n.read) markRead([n.id]);
    return;
  }
  const r = await N.runAction(act, n, { full: useStore.getState().access === 'full', now: Date.now(), ask: askInPage });
  if (!r.ok) {
    if (r.why !== 'cancelled') N.chatter(r.why);
    return;
  }
  if (!n.chatter && !n.read) markRead([n.id]);
  if (r.dismiss) N.dismissToast(n.id);
}

/** An action's question, asked in the page (ui/Notifications.tsx's NotifyAsk shows it): resolved Yes or No. */
export const useAsk = create<{ q: { text: string; done: (yes: boolean) => void } | null }>(() => ({ q: null }));
let asker: (q: string) => Promise<boolean> = (text) =>
  new Promise((done) => {
    useAsk.getState().q?.done(false);
    useAsk.setState({ q: { text, done: (yes) => (useAsk.setState({ q: null }), done(yes)) } });
  });
const askInPage = (q: string) => asker(q);
/** Tests answer for the operator. */
export function setAsker(f: (q: string) => Promise<boolean>): void {
  asker = f;
}

/** A system notification clicked (in this page). */
function sysClick(id: string, action: number): void {
  const n = N.useNotify.getState().history.find((x) => x.id === id);
  if (!n) return;
  void click(n, action >= 0 ? n.actions[action] : undefined);
}

// ---- settings

export function settings(): N.Settings {
  return N.useNotify.getState().settings;
}

export function setSettings(p: Partial<N.Settings>): void {
  const s = N.cleanSettings({ ...settings(), ...p });
  N.useNotify.setState({ settings: s });
  P.put('notify', s);
}

/** The panels 'panel.open' can open, by name (their store flags). */
export const PANELS: Record<string, keyof Store> = {
  notifications: 'notifyOpen',
  spots: 'spotsOpen',
  propagation: 'propOpen',
  nets: 'netsOpen',
  rotator: 'rotatorOpen',
  openings: 'openingsOpen',
  kiwi: 'kiwiOpen',
  usb: 'usbOpen',
  mqtt: 'mqttOpen',
  so2r: 'so2rOpen',
  controllers: 'ctlOpen',
  station: 'stationOpen',
  recordings: 'recOpen',
  transcripts: 'transcriptsOpen',
  keys: 'keysOpen',
  bandplan: 'bandPlanOpen',
};

function openPanel(name: string): void {
  const k = PANELS[name];
  if (!k) throw new Error(`there's no panel "${name}"`);
  useStore.getState().set({ [k]: true } as Partial<Store>);
}

const obj = (v: unknown) => (v && typeof v === 'object' ? (v as Record<string, unknown>) : {});

/** The built-in actions. */
export function registerBuiltins(): void {
  // A window of ours brought forward (a decoder's "d<receiver>", a pane's key, "p-<panel>", "qrz", "log"), else the
  // panel named (`panel`), else the main window.
  N.registerAction('window.focus', (args) => {
    const a = obj(args);
    if (typeof a.id === 'string' && W.focus(a.id)) return;
    // (on a phone a decoder is in the Digital view)
    const rx = decoderOf(a.id);
    if (rx !== null && !W.available() && useStore.getState().decoders[rx]) return showDigital(rx);
    if (typeof a.panel === 'string') return openPanel(a.panel);
    window.focus();
  });
  N.registerAction('panel.open', (args) => {
    const a = obj(args);
    window.focus();
    openPanel(String(a.panel ?? a.id ?? ''));
  });
  // The selected receiver to a frequency (Hz on the air), in a mode if given ("CW", "USB", "FT8"), as a spot's click.
  N.registerAction('tune', (args) => {
    const a = obj(args);
    const hz = Number(a.hz);
    if (!(hz > 0)) throw new Error('no frequency to tune to');
    tuneSelected(hz, typeof a.mode === 'string' ? a.mode : '');
  });
  // For the server to run (the notification's id and which action).
  N.registerAction('server', (_args, ctx) => {
    const i = ctx.note.actions.indexOf(ctx.action);
    if (!send({ case: 'notifyAct', value: { id: ctx.note.id, action: ctx.action === ctx.note.click ? -1 : i } })) throw new Error('not connected to the server');
  });
  N.registerAction('dismiss', () => {});
  // A category put off for some minutes (in this page).
  N.registerAction('snooze', (args, ctx) => {
    const a = obj(args);
    const min = Math.max(1, Math.min(24 * 60, Number(a.minutes) || 15));
    snoozed.set(typeof a.category === 'string' ? a.category : ctx.note.category, Date.now() + min * 60_000);
    N.chatter(`${N.category(typeof a.category === 'string' ? a.category : ctx.note.category).name}: quiet for ${min} min`);
  });
}

/** The panel's Test: through the server and back, with a button focusing a window and one the server runs. */
export function test(): void {
  post({
    category: 'test',
    level: 'info',
    title: 'A test notification',
    body: 'Its buttons: one opens a window (this panel), the other is run by the server, which answers with another.',
    glyph: '🔔',
    actions: [
      { label: 'Open the panel', run: 'window.focus', args: { id: 'p-notify', panel: 'notifications' } },
      { label: 'Ask the server', run: 'server', args: { op: 'test.echo', say: 'hello' } },
    ],
    click: { label: 'Open the panel', run: 'panel.open', args: { panel: 'notifications' } },
  });
}

/** A sample toast where they go (the panel's position changed). */
export function preview(): void {
  const s = N.useNotify.getState();
  const n: N.Note = { id: 'preview', category: 'chatter', level: 'info', title: 'Notifications appear here', time: Date.now(), actions: [], count: 1, read: true, chatter: true };
  N.useNotify.setState({ toasts: N.putToast(s.toasts.filter((t) => t.note.id !== 'preview'), n) });
}

/** From now on: settings loaded, the built-ins, system notification clicks. */
export function start(): void {
  N.useNotify.setState({ settings: P.get('notify') });
  registerBuiltins();
  system().onClick(sysClick);
}

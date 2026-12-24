// The browser's notifications behind a small interface (tests give their own): whether they can be used (a secure
// origin: https or this computer), the operator's permission (asked only from a click), and showing one: through the
// service worker (public/notify-sw.js) where it registers, so the browsers that have buttons on them (Chrome, Edge)
// show its actions; else a plain Notification, a click on it focusing the page. Either way a click comes back as
// (id, action), action -1 for the notification itself.

import { bridge } from './desktop';
import type { Note, Permission } from './notify';

export interface SysNotify {
  /** A secure origin (https, or localhost): without one the browser has no notifications. */
  secure(): boolean;
  permission(): Permission;
  /** Asks the operator (call only from a click). */
  request(): Promise<Permission>;
  /** How many buttons a notification may have here (0: none, the click only). */
  maxActions(): number;
  show(n: Note): Promise<boolean>;
  /** A click on one of this page's notifications. */
  onClick(f: (id: string, action: number) => void): void;
}

/** This page among the session's others, for the service worker's "yours?". */
const token = Math.random().toString(36).slice(2) + Date.now().toString(36);

export function browserNotify(): SysNotify {
  const has = typeof Notification !== 'undefined';
  let click: (id: string, action: number) => void = () => {};
  let reg: Promise<ServiceWorkerRegistration | null> | null = null;
  // (the desktop app shows no service worker's notifications: plain ones, and it brings its window forward)
  const app = bridge();
  const sw = !app && typeof navigator !== 'undefined' && 'serviceWorker' in navigator ? navigator.serviceWorker : null;
  if (sw) {
    sw.addEventListener('message', (e: MessageEvent) => {
      const d = e.data as { type?: string; token?: string; id?: string; action?: number } | null;
      if (d?.type === 'hl2trx-notify-yours') e.ports[0]?.postMessage(d.token === token);
      else if (d?.type === 'hl2trx-notify-click' && d.token === token && d.id) click(d.id, d.action ?? -1);
    });
    sw.startMessages();
  }
  const registration = () =>
    (reg ??= sw
      ? sw.register('/notify-sw.js', { scope: '/' }).then(
          () => sw.ready,
          () => null,
        )
      : Promise.resolve(null));
  const me: SysNotify = {
    secure: () => typeof window !== 'undefined' && window.isSecureContext,
    permission: () => (!has || !me.secure() ? 'unsupported' : (Notification.permission as Permission)),
    request: async () => {
      if (me.permission() === 'unsupported') return 'unsupported';
      const p = (await Notification.requestPermission()) as Permission;
      if (p === 'granted') void registration();
      return p;
    },
    maxActions: () => (has ? ((Notification as unknown as { maxActions?: number }).maxActions ?? 0) : 0),
    show: async (n) => {
      if (me.permission() !== 'granted') return false;
      const opts = { body: n.body ?? '', tag: n.coalesce || n.id, requireInteraction: n.level === 'alarm', icon: '/apple-touch-icon.png', data: { id: n.id, token } };
      const r = await registration();
      if (r) {
        const actions = n.actions.slice(0, me.maxActions()).map((a, i) => ({ action: String(i), title: a.label }));
        await r.showNotification(n.title, { ...opts, actions } as NotificationOptions);
        return true;
      }
      const x = new Notification(n.title, opts);
      x.onclick = () => {
        app ? app.focus() : window.focus();
        x.close();
        click(n.id, -1);
      };
      return true;
    },
    onClick: (f) => {
      click = f;
    },
  };
  // (registered already, if notifications were allowed before: the clicks of ones shown before a reload come back)
  if (me.permission() === 'granted') void registration();
  return me;
}

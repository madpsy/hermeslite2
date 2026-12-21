// Notifications: the bell in the top bar (the unread count) and the window: History (newest first, unread marked, its
// buttons usable until they expire; mark all read, clear), Settings (on, the browser's permission and a button to ask
// for it, Test, quiet hours, where toasts go, how long, sound), Watching (ui/Watching.tsx: the wanted list, the
// watchlist), Categories (each one's delivery and sound).

import { useEffect, useState } from 'react';
import * as N from '../engine/notify';
import { useStore } from '../store';
import * as ctl from './notifyctl';
import { Confirm } from './Confirm';
import { Watching } from './Watching';

export function NotifyButton() {
  const set = useStore((x) => x.set);
  const count = N.useNotify((s) => N.unread(s.history));
  const on = N.useNotify((s) => s.settings.on);
  return (
    <button className={`btn bell-btn ${on ? '' : 'off'}`} title={`Notifications${count ? `: ${count} unread` : ''}${on ? '' : ' (switched off)'}`} aria-label={`Notifications${count ? `, ${count} unread` : ''}`} onClick={() => set({ notifyOpen: true })}>
      <span aria-hidden>{on ? '🔔' : '🔕'}</span>
      {count > 0 && <span className="bell-count">{count > 99 ? '99+' : count}</span>}
    </button>
  );
}

export function NotifyDialog() {
  const open = useStore((s) => s.notifyOpen);
  const q = ctl.useAsk((s) => s.q);
  return (
    <>
      {open && <Dialog />}
      {q && (
        <Confirm title="Are you sure?" yes="Yes" onYes={() => q.done(true)} onNo={() => q.done(false)}>
          {q.text}
        </Confirm>
      )}
    </>
  );
}

type Tab = 'history' | 'settings' | 'watching' | 'categories';
const TAB_NAME: Record<Tab, string> = { history: 'History', settings: 'Settings', watching: 'Watching', categories: 'Categories' };

function Dialog() {
  const set = useStore((s) => s.set);
  const [tab, setTab] = useState<Tab>('history');
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ notifyOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ notifyOpen: false })}>
      <section className="picker notif" role="dialog" aria-label="Notifications">
        <header>
          <h2>Notifications</h2>
          <nav className="notif-tabs" role="tablist">
            {(['history', 'settings', 'watching', 'categories'] as const).map((t) => (
              <button key={t} role="tab" aria-selected={tab === t} className={`btn ${tab === t ? 'primary' : ''}`} onClick={() => setTab(t)}>
                {TAB_NAME[t]}
              </button>
            ))}
          </nav>
          <button className="btn" aria-label="Close" onClick={() => set({ notifyOpen: false })}>
            ✕
          </button>
        </header>
        <div className="notif-body">{tab === 'history' ? <History /> : tab === 'settings' ? <SettingsTab /> : tab === 'watching' ? <Watching /> : <Categories />}</div>
      </section>
    </div>
  );
}

const when = (t: number) => {
  const d = new Date(t);
  const today = new Date().toDateString() === d.toDateString();
  return today ? d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) : d.toLocaleString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
};

function History() {
  const history = N.useNotify((s) => s.history);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);
  const unread = N.unread(history);
  const [clearing, setClearing] = useState(false);
  return (
    <>
      <div className="notif-row">
        <span className="dim">{history.length ? `${history.length} kept, ${unread} unread` : 'Nothing yet'}</span>
        <span className="notif-grow" />
        <button className="btn" disabled={!unread} onClick={() => ctl.markRead([], true)}>
          Mark all read
        </button>
        <button className="btn" disabled={!history.length} onClick={() => setClearing(true)}>
          Clear
        </button>
      </div>
      {clearing && (
        <Confirm title="Clear the notifications?" yes="Clear" danger onYes={() => (setClearing(false), ctl.clearHistory())} onNo={() => setClearing(false)}>
          Every one, in every page of this session.
        </Confirm>
      )}
      <ul className="notif-list">
        {history.map((n) => {
          const gone = N.expired(n, now);
          return (
            <li key={n.id} className={`notif-item lvl-${n.level} ${n.read ? '' : 'unread'}`}>
              <button className="notif-main" title={n.click && !gone ? n.click.label : n.read ? '' : 'Mark read'} onClick={() => (n.click && !gone ? void ctl.click(n) : !n.read && ctl.markRead([n.id]))}>
                <span className="notif-glyph" aria-hidden>
                  {n.glyph || (n.level === 'alarm' ? '⛔' : n.level === 'warn' ? '⚠' : n.level === 'success' ? '✓' : 'ℹ')}
                </span>
                <span className="notif-text">
                  <span className="notif-title">
                    {!n.read && <span className="notif-dot" aria-label="unread" />}
                    {n.title}
                    {n.count > 1 && <span className="dim"> ×{n.count}</span>}
                  </span>
                  {n.body && <span className="notif-bodytext">{n.body}</span>}
                </span>
                <span className="dim notif-when">
                  {N.category(n.category).name} · {when(n.time)}
                </span>
              </button>
              {n.actions.length > 0 && (
                <div className="notif-actions">
                  {n.actions.map((a, i) => (
                    <button key={i} className="btn" disabled={gone} title={gone ? 'Too late: this has expired' : undefined} onClick={() => void ctl.click(n, a)}>
                      {a.label}
                    </button>
                  ))}
                  {gone && <span className="dim">expired</span>}
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </>
  );
}

const PERM_TEXT: Record<N.Permission, string> = {
  granted: 'allowed',
  denied: 'blocked (allow them in the browser’s site settings)',
  default: 'not asked yet',
  unsupported: 'not available',
};

function SettingsTab() {
  const s = N.useNotify((x) => x.settings);
  const sys = ctl.system();
  const [perm, setPerm] = useState<N.Permission>(() => sys.permission());
  const secure = sys.secure();
  const put = (p: Partial<N.Settings>, preview = false) => {
    ctl.setSettings(p);
    if (preview) ctl.preview();
  };
  return (
    <div className="notif-settings">
      <label className="notif-row">
        <input type="checkbox" checked={s.on} onChange={(e) => put({ on: e.target.checked })} />
        Notifications on (off: nothing shown or sounded; still kept here)
      </label>
      <div className="notif-row">
        <span className="notif-label">System notifications</span>
        <span>{secure ? PERM_TEXT[perm] : 'need a secure page (https, or this computer): shown as toasts'}</span>
        {secure && perm === 'default' && (
          <button className="btn" onClick={() => void sys.request().then(setPerm)}>
            Allow…
          </button>
        )}
      </div>
      {secure && perm === 'granted' && sys.maxActions() === 0 && <p className="dim notif-note">This browser shows no buttons on system notifications: a click on one opens the page and does what clicking it does.</p>}
      <div className="notif-row">
        <span className="notif-label">Test</span>
        <button className="btn" onClick={() => ctl.test()}>
          Send a test notification
        </button>
      </div>
      <div className="notif-row">
        <label>
          <input type="checkbox" checked={s.quiet.on} onChange={(e) => put({ quiet: { ...s.quiet, on: e.target.checked } })} /> Quiet hours
        </label>
        <input type="time" aria-label="Quiet from" value={s.quiet.from} disabled={!s.quiet.on} onChange={(e) => put({ quiet: { ...s.quiet, from: e.target.value } })} />
        to
        <input type="time" aria-label="Quiet to" value={s.quiet.to} disabled={!s.quiet.on} onChange={(e) => put({ quiet: { ...s.quiet, to: e.target.value } })} />
      </div>
      <p className="dim notif-note">Quiet hours: no sound and no system notifications (toasts still show); an alarm still sounds.</p>
      <div className="notif-row">
        <span className="notif-label">Toasts</span>
        <select aria-label="Where toasts go" value={s.position} onChange={(e) => put({ position: e.target.value as N.Position }, true)}>
          {N.POSITIONS.map((p) => (
            <option key={p} value={p}>
              {p.replace('-', ' ')}
            </option>
          ))}
        </select>
        <span className="dim">phone:</span>
        <select aria-label="Where toasts go on a phone" value={s.phone} onChange={(e) => put({ phone: e.target.value as 'top' | 'bottom' }, true)}>
          <option value="top">top</option>
          <option value="bottom">bottom</option>
        </select>
      </div>
      <div className="notif-row">
        <span className="notif-label">Stay for</span>
        <input type="number" min={2} max={60} value={s.durationS} aria-label="Seconds a toast stays" onChange={(e) => put({ durationS: Number(e.target.value) })} />
        s <span className="dim">(a category may have its own under Categories; warnings and alarms stay until dismissed)</span>
      </div>
      <label className="notif-row">
        <input type="checkbox" checked={s.sound} onChange={(e) => put({ sound: e.target.checked })} />
        Sound
      </label>
    </div>
  );
}

// (the dropdown's names short, what they mean under it: an option can't wrap, so a long one widened the table past the
// panel)
const DELIVERY_TEXT: Record<N.Delivery, string> = {
  auto: 'Auto',
  toast: 'Toast',
  system: 'System notification',
  off: 'Off',
};
const DELIVERY_NOTE: Partial<Record<N.Delivery, string>> = {
  auto: 'a toast in view, a system notification hidden',
  off: 'kept in the history only',
};

function Categories() {
  const s = N.useNotify((x) => x.settings);
  // (the history itself, mapped here: a selector making a new array each time renders for ever)
  const seen = N.useNotify((x) => x.history).map((n) => n.category);
  const keys = [...new Set([...N.categories().map((c) => c.key), ...seen])];
  return (
    <table className="notif-cats">
      <thead>
        <tr>
          <th>Category</th>
          <th>Delivery</th>
          <th>Sound</th>
          <th title="How long its toasts stay on screen (warnings and alarms stay until dismissed whatever is chosen)">Stay for</th>
        </tr>
      </thead>
      <tbody>
        {keys.map((k) => {
          const c = N.category(k);
          const ch = N.choiceOf(s, k);
          const put = (p: Partial<N.CatChoice>) => ctl.setSettings({ cats: { ...s.cats, [k]: { ...ch, ...p } } });
          return (
            <tr key={k}>
              <td title={c.description}>
                {c.name}
                <div className="dim notif-note">{c.description}</div>
              </td>
              <td>
                <select className="notif-delivery" aria-label={`${c.name}: delivery`} value={ch.delivery} onChange={(e) => put({ delivery: e.target.value as N.Delivery })}>
                  {N.DELIVERIES.map((d) => (
                    <option key={d} value={d}>
                      {DELIVERY_TEXT[d]}
                    </option>
                  ))}
                </select>
                {DELIVERY_NOTE[ch.delivery] && <div className="dim notif-note">({DELIVERY_NOTE[ch.delivery]})</div>}
              </td>
              <td>
                <input type="checkbox" aria-label={`${c.name}: sound`} checked={ch.sound} onChange={(e) => put({ sound: e.target.checked })} />
              </td>
              <td>
                <select
                  aria-label={`${c.name}: stay for`}
                  value={ch.stayS === undefined ? '' : String(ch.stayS)}
                  onChange={(e) => {
                    const { stayS: _, ...rest } = ch;
                    ctl.setSettings({ cats: { ...s.cats, [k]: e.target.value === '' ? rest : { ...rest, stayS: Number(e.target.value) } } });
                  }}
                >
                  <option value="">General ({s.durationS} s)</option>
                  {N.STAYS.map((t) => (
                    <option key={t} value={t}>
                      {t === 0 ? 'Until dismissed' : `${t} s`}
                    </option>
                  ))}
                </select>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}
